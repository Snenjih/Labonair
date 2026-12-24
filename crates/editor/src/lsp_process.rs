// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Asynchronous local Language Server Protocol process integration.
//!
//! This module is the Editor-owned adapter for local JSON-RPC over stdio. The
//! command is executed directly with argv (never through a shell), configured
//! environment values are passed only to the child, and a project root must be
//! explicitly trusted by the caller. Neither command lines nor environment
//! values are included in events or errors. All process and pipe operations
//! run on Tokio tasks; the synchronous [`LocalLanguageService`] trait remains
//! available for the syntax provider and is not used to drive this adapter.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::{broadcast, oneshot, Mutex, Notify};
use tokio::time;

use crate::buffer::{BufferSnapshot, Edit};
use crate::language_services::{
    CallHierarchyCall, CallHierarchyItem, CancellationToken, CodeAction, CodeLens, CompletionItem,
    CompletionKind, CompletionList, CompletionTextFormat, Diagnostic, DiagnosticSeverity,
    DocumentColor, DocumentColorValue, DocumentLink, DocumentVersion, FoldingRange, HoverContent,
    InlayHint, InlayHintKind, LanguageId, LanguageServerId, LanguageServiceCapabilities,
    LanguageServiceCommand, LanguageServiceEditCapabilities, LanguageServiceEditRequest,
    LanguageServiceEditResponse, LanguageServiceError, LanguageServiceRequest,
    LanguageServiceResponse, LanguageServiceResult, LspPosition, LspRange, NavigationTarget,
    SemanticToken, SignatureHelp,
};
use crate::symbols::{DocumentSymbol, SymbolKind};

mod convert;

pub use crate::lsp_frame::{ContentLengthFramer, FrameError};
pub use convert::file_uri;
use convert::*;

/// Explicit policy for the local project root used as the server cwd and
/// `rootUri`. Untrusted roots are rejected before a process is spawned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProjectRootPolicy {
    Trusted,
    Untrusted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LanguageServerTimeoutPolicy {
    pub initialize: Duration,
    pub request: Duration,
    pub shutdown: Duration,
}

impl Default for LanguageServerTimeoutPolicy {
    fn default() -> Self {
        Self {
            initialize: Duration::from_secs(10),
            request: Duration::from_secs(5),
            shutdown: Duration::from_secs(2),
        }
    }
}

/// Safe, argv-based configuration for one local language-server process.
///
/// `command` and `args` are passed directly to the child.  No shell is
/// involved, so arguments remain unambiguous even when they contain spaces or
/// shell metacharacters.
#[derive(Clone, Debug)]
pub struct ProcessServerConfig {
    pub command: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub cwd: PathBuf,
    pub project_root_policy: ProjectRootPolicy,
    pub language: LanguageId,
    pub server: LanguageServerId,
    pub timeouts: LanguageServerTimeoutPolicy,
    pub max_frame_bytes: usize,
    /// Further languages the same process serves.
    pub additional_languages: Vec<LanguageId>,
    /// Server-specific `initializationOptions`; `Null` sends none.
    pub initialization_options: Value,
}

/// Compatibility name for the public local adapter handle.  The canonical
/// configuration contract is [`ProcessServerConfig`].
pub type LocalLanguageServerConfig = ProcessServerConfig;

impl ProcessServerConfig {
    pub fn validate(&self) -> Result<(), LanguageServiceError> {
        if self.command.trim().is_empty() {
            return Err(LanguageServiceError::InvalidConfiguration(
                "language-server program is empty".into(),
            ));
        }
        if self.command.contains('\0') || self.cwd.to_string_lossy().contains('\0') {
            return Err(LanguageServiceError::InvalidConfiguration(
                "language-server program or cwd contains a NUL byte".into(),
            ));
        }
        if !self.cwd.is_absolute() {
            return Err(LanguageServiceError::InvalidConfiguration(
                "language-server cwd must be absolute".into(),
            ));
        }
        if self.project_root_policy != ProjectRootPolicy::Trusted {
            return Err(LanguageServiceError::InvalidConfiguration(
                "language-server project root is not trusted".into(),
            ));
        }
        if self.args.iter().any(|arg| arg.contains('\0')) {
            return Err(LanguageServiceError::InvalidConfiguration(
                "language-server arguments must not contain NUL bytes".into(),
            ));
        }
        if self
            .env
            .iter()
            .any(|(key, value)| key.is_empty() || key.contains('\0') || value.contains('\0'))
        {
            return Err(LanguageServiceError::InvalidConfiguration(
                "language-server environment contains an invalid entry".into(),
            ));
        }
        if self.timeouts.initialize.is_zero()
            || self.timeouts.request.is_zero()
            || self.timeouts.shutdown.is_zero()
        {
            return Err(LanguageServiceError::InvalidConfiguration(
                "language-server timeouts must be non-zero".into(),
            ));
        }
        if self.max_frame_bytes == 0 {
            return Err(LanguageServiceError::InvalidConfiguration(
                "language-server frame limit must be non-zero".into(),
            ));
        }
        Ok(())
    }
}

/// Operational and data events emitted by the Editor-owned process adapter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LanguageServiceEvent {
    Started {
        server: LanguageServerId,
        process_generation: u64,
    },
    Initialized {
        server: LanguageServerId,
        process_generation: u64,
        capabilities: LanguageServiceCapabilities,
    },
    Diagnostics {
        server: LanguageServerId,
        uri: String,
        version: DocumentVersion,
        generation: u64,
        diagnostics: Vec<Diagnostic>,
    },
    /// The server asks the client to pull diagnostics again.
    DiagnosticsRefresh { server: LanguageServerId },
    MalformedFrame {
        server: LanguageServerId,
        process_generation: u64,
        detail: String,
    },
    ProtocolEof {
        server: LanguageServerId,
        process_generation: u64,
    },
    Crashed {
        server: LanguageServerId,
        process_generation: u64,
        exit_code: Option<i32>,
    },
    Stopped {
        server: LanguageServerId,
        process_generation: u64,
    },
    Restarted {
        server: LanguageServerId,
        process_generation: u64,
    },
}

/// Lifecycle state of the process adapter, independent of the child process's
/// private implementation details.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcessLifecycleState {
    Stopped,
    Starting,
    Running,
    Stopping,
    Crashed,
}

pub struct LocalLanguageServiceRequest {
    pub uri: String,
    pub snapshot: BufferSnapshot,
    pub version: DocumentVersion,
    pub generation: u64,
    pub request: LanguageServiceRequest,
    pub cancellation: CancellationToken,
}

#[derive(Clone, Debug)]
pub struct LocalLanguageServiceEditRequest {
    pub uri: String,
    pub snapshot: BufferSnapshot,
    pub version: DocumentVersion,
    pub generation: u64,
    pub request: LanguageServiceEditRequest,
    pub cancellation: CancellationToken,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalLanguageServiceEditResult {
    pub server: LanguageServerId,
    pub version: DocumentVersion,
    pub generation: u64,
    pub response: Result<LanguageServiceEditResponse, LanguageServiceError>,
}

struct PendingRequest {
    sender: oneshot::Sender<Result<Value, LanguageServiceError>>,
}

struct DocumentState {
    language: LanguageId,
    version: DocumentVersion,
    generation: u64,
    text: String,
    diagnostics: Vec<Diagnostic>,
    diagnostic_result_id: Option<String>,
}

struct ProcessState {
    process_generation: u64,
    lifecycle: ProcessLifecycleState,
    writer: Option<Arc<Mutex<ChildStdin>>>,
    stop: Option<oneshot::Sender<()>>,
    ended: Option<Arc<Notify>>,
    pending: HashMap<u64, PendingRequest>,
    capabilities: LanguageServiceCapabilities,
    edit_capabilities: LanguageServiceEditCapabilities,
    pull_diagnostics: bool,
    semantic_token_types: Vec<String>,
    documents: HashMap<String, DocumentState>,
    stopping: bool,
}

struct ProcessInner {
    config: LocalLanguageServerConfig,
    events: broadcast::Sender<LanguageServiceEvent>,
    state: Mutex<ProcessState>,
    next_request_id: std::sync::atomic::AtomicU64,
}

impl ProcessInner {
    fn new(config: LocalLanguageServerConfig) -> Self {
        let (events, _) = broadcast::channel(128);
        Self {
            config,
            events,
            state: Mutex::new(ProcessState {
                process_generation: 0,
                lifecycle: ProcessLifecycleState::Stopped,
                writer: None,
                stop: None,
                ended: None,
                pending: HashMap::new(),
                capabilities: LanguageServiceCapabilities {
                    diagnostics: true,
                    completion: false,
                    signature_help: false,
                    hover: false,
                    definition: false,
                    declaration: false,
                    implementation: false,
                    type_definition: false,
                    references: false,
                    call_hierarchy: false,
                    code_lens: false,
                    code_lens_resolve: false,
                    execute_command: false,
                    document_links: false,
                    document_link_resolve: false,
                    rename: false,
                    code_actions: false,
                    semantic_tokens: false,
                    inlay_hints: false,
                    document_colors: false,
                    document_symbols: false,
                    workspace_symbols: false,
                    folding_ranges: false,
                    formatting: false,
                },
                edit_capabilities: LanguageServiceEditCapabilities::NONE,
                pull_diagnostics: false,
                semantic_token_types: Vec::new(),
                documents: HashMap::new(),
                stopping: false,
            }),
            next_request_id: std::sync::atomic::AtomicU64::new(1),
        }
    }
}

/// A running local language-server process. Clone handles refer to the same
/// Editor-owned lifecycle and request correlation state.
#[derive(Clone)]
pub struct LocalLanguageServiceProcess {
    inner: Arc<ProcessInner>,
}

impl LocalLanguageServiceProcess {
    pub async fn spawn(config: LocalLanguageServerConfig) -> Result<Self, LanguageServiceError> {
        config.validate()?;
        let process = Self {
            inner: Arc::new(ProcessInner::new(config)),
        };
        if let Err(error) = process.start_session(1).await {
            let _ = process.stop().await;
            return Err(error);
        }
        Ok(process)
    }

    pub fn subscribe(&self) -> broadcast::Receiver<LanguageServiceEvent> {
        self.inner.events.subscribe()
    }

    pub fn language(&self) -> LanguageId {
        self.inner.config.language
    }

    pub fn languages(&self) -> impl Iterator<Item = LanguageId> + '_ {
        std::iter::once(self.inner.config.language)
            .chain(self.inner.config.additional_languages.iter().copied())
    }

    pub fn server_id(&self) -> LanguageServerId {
        self.inner.config.server.clone()
    }

    pub async fn capabilities(&self) -> LanguageServiceCapabilities {
        self.inner.state.lock().await.capabilities
    }

    pub async fn edit_capabilities(&self) -> LanguageServiceEditCapabilities {
        self.inner.state.lock().await.edit_capabilities
    }

    pub async fn lifecycle(&self) -> ProcessLifecycleState {
        self.inner.state.lock().await.lifecycle
    }

    pub async fn did_open(
        &self,
        uri: String,
        language: LanguageId,
        text: String,
        version: DocumentVersion,
        generation: u64,
    ) -> Result<(), LanguageServiceError> {
        self.ensure_language(language)?;
        {
            let mut state = self.inner.state.lock().await;
            if state
                .documents
                .get(&uri)
                .is_some_and(|document| document.generation > generation)
            {
                return Ok(());
            }
            state.documents.insert(
                uri.clone(),
                DocumentState {
                    language,
                    version,
                    generation,
                    text: text.clone(),
                    diagnostics: Vec::new(),
                    diagnostic_result_id: None,
                },
            );
        }
        let language_id = language.language().lsp_id(&uri);
        self.send_notification(
            "textDocument/didOpen",
            json!({
                "textDocument": {
                    "uri": uri,
                    "languageId": language_id,
                    "version": version.value(),
                    "text": text,
                }
            }),
        )
        .await
    }

    pub async fn did_change(
        &self,
        uri: &str,
        text: String,
        version: DocumentVersion,
        generation: u64,
    ) -> Result<(), LanguageServiceError> {
        {
            let mut state = self.inner.state.lock().await;
            let pull_diagnostics = state.pull_diagnostics;
            let document = state.documents.get_mut(uri).ok_or_else(|| {
                LanguageServiceError::ProviderFailed("document was not opened".into())
            })?;
            if version <= document.version || generation <= document.generation {
                return Err(LanguageServiceError::StaleDocument {
                    expected: document.version,
                    received: version,
                });
            }
            document.version = version;
            document.generation = generation;
            document.text = text.clone();
            if !pull_diagnostics {
                document.diagnostics.clear();
                document.diagnostic_result_id = None;
            }
        }
        self.send_notification(
            "textDocument/didChange",
            json!({
                "textDocument": { "uri": uri, "version": version.value() },
                "contentChanges": [{ "text": text }],
            }),
        )
        .await
    }

    pub async fn did_close(&self, uri: &str) -> Result<(), LanguageServiceError> {
        self.inner.state.lock().await.documents.remove(uri);
        self.send_notification(
            "textDocument/didClose",
            json!({ "textDocument": { "uri": uri } }),
        )
        .await
    }

    pub async fn request(&self, input: LocalLanguageServiceRequest) -> LanguageServiceResult {
        let capability = input.request.capability();
        let current = self
            .inner
            .state
            .lock()
            .await
            .documents
            .get(&input.uri)
            .map(|document| (document.version, document.generation));
        let Some((version, generation)) = current else {
            return self.result(
                input.version,
                input.generation,
                Err(LanguageServiceError::ProviderFailed(
                    "document was not opened".into(),
                )),
            );
        };
        if version != input.version || generation != input.generation {
            return self.result(
                input.version,
                input.generation,
                Err(LanguageServiceError::StaleDocument {
                    expected: version,
                    received: input.version,
                }),
            );
        }
        if !self
            .inner
            .state
            .lock()
            .await
            .capabilities
            .supports(capability)
        {
            return self.result(
                input.version,
                input.generation,
                Err(LanguageServiceError::UnsupportedCapability(capability)),
            );
        }
        if input.cancellation.is_cancelled() {
            return self.result(
                input.version,
                input.generation,
                Err(LanguageServiceError::Cancelled),
            );
        }
        let (pull_diagnostics, cached_diagnostics, previous_diagnostic_result_id) = {
            let state = self.inner.state.lock().await;
            let document = state.documents.get(&input.uri);
            (
                state.pull_diagnostics,
                document
                    .map(|document| document.diagnostics.clone())
                    .unwrap_or_default(),
                document.and_then(|document| document.diagnostic_result_id.clone()),
            )
        };
        if matches!(input.request, LanguageServiceRequest::Diagnostics) && !pull_diagnostics {
            return self.result(
                input.version,
                input.generation,
                Ok(LanguageServiceResponse::Diagnostics(cached_diagnostics)),
            );
        }
        let (method, params) = if matches!(input.request, LanguageServiceRequest::Diagnostics) {
            (
                "textDocument/diagnostic",
                json!({
                    "textDocument": { "uri": input.uri },
                    "previousResultId": previous_diagnostic_result_id,
                }),
            )
        } else {
            request_parts(&input.uri, &input.request)
        };
        let response = match self
            .request_value(
                method,
                params,
                &input.cancellation,
                self.inner.config.timeouts.request,
            )
            .await
        {
            Ok(value) => {
                let current = self
                    .inner
                    .state
                    .lock()
                    .await
                    .documents
                    .get(&input.uri)
                    .map(|document| (document.version, document.generation));
                if current != Some((input.version, input.generation)) {
                    Err(LanguageServiceError::StaleDocument {
                        expected: current.map(|(version, _)| version).unwrap_or(input.version),
                        received: input.version,
                    })
                } else {
                    self.convert_response(
                        &input.uri,
                        &input.snapshot,
                        &input.request,
                        value,
                        &input.cancellation,
                    )
                    .await
                }
            }
            Err(error) => Err(error),
        };
        self.result(input.version, input.generation, response)
    }

    pub async fn stop(&self) -> Result<(), LanguageServiceError> {
        let (stop, ended) = {
            let mut state = self.inner.state.lock().await;
            let Some(stop) = state.stop.take() else {
                return Ok(());
            };
            state.lifecycle = ProcessLifecycleState::Stopping;
            state.stopping = true;
            (stop, state.ended.clone())
        };
        let _ = stop.send(());
        if let Some(ended) = ended {
            time::timeout(self.inner.config.timeouts.shutdown, ended.notified())
                .await
                .map_err(|_| LanguageServiceError::RequestTimeout)?;
        }
        Ok(())
    }

    pub async fn restart(&self) -> Result<(), LanguageServiceError> {
        self.stop().await?;
        let generation = self
            .inner
            .state
            .lock()
            .await
            .process_generation
            .saturating_add(1);
        if let Err(error) = self.start_session(generation).await {
            let _ = self.stop().await;
            return Err(error);
        }
        let _ = self.inner.events.send(LanguageServiceEvent::Restarted {
            server: self.inner.config.server.clone(),
            process_generation: generation,
        });
        Ok(())
    }

    pub async fn shutdown(&self) -> Result<(), LanguageServiceError> {
        let token = CancellationToken::default();
        let should_shutdown = self.inner.state.lock().await.writer.is_some();
        if should_shutdown {
            let _ = self
                .request_value(
                    "shutdown",
                    Value::Null,
                    &token,
                    self.inner.config.timeouts.shutdown,
                )
                .await;
            let _ = self.send_notification("exit", Value::Null).await;
        }
        self.stop().await
    }

    fn result(
        &self,
        version: DocumentVersion,
        generation: u64,
        response: Result<LanguageServiceResponse, LanguageServiceError>,
    ) -> LanguageServiceResult {
        LanguageServiceResult {
            server: self.inner.config.server.clone(),
            version,
            generation,
            response,
        }
    }

    fn ensure_language(&self, language: LanguageId) -> Result<(), LanguageServiceError> {
        if self.languages().any(|served| served == language) {
            Ok(())
        } else {
            Err(LanguageServiceError::UnsupportedLanguage(language))
        }
    }

    async fn start_session(&self, process_generation: u64) -> Result<(), LanguageServiceError> {
        let config = &self.inner.config;
        let mut command = Command::new(&config.command);
        command
            .args(&config.args)
            .envs(config.env.iter().map(|(key, value)| (key, value)))
            .current_dir(&config.cwd)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true);
        let mut child = command.spawn().map_err(|error| {
            LanguageServiceError::ProviderFailed(format!(
                "failed to start language server: {error}"
            ))
        })?;
        let stdin = child.stdin.take().ok_or_else(|| {
            LanguageServiceError::ProviderFailed("language server stdin was not piped".into())
        })?;
        let stdout = child.stdout.take().ok_or_else(|| {
            LanguageServiceError::ProviderFailed("language server stdout was not piped".into())
        })?;
        let ended = Arc::new(Notify::new());
        let stop_rx = {
            let (stop_tx, stop_rx) = oneshot::channel();
            let mut state = self.inner.state.lock().await;
            state.process_generation = process_generation;
            state.lifecycle = ProcessLifecycleState::Starting;
            state.writer = Some(Arc::new(Mutex::new(stdin)));
            state.stop = Some(stop_tx);
            state.ended = Some(ended);
            state.pending.clear();
            state.capabilities = LanguageServiceCapabilities {
                diagnostics: true,
                completion: false,
                signature_help: false,
                hover: false,
                definition: false,
                declaration: false,
                implementation: false,
                type_definition: false,
                references: false,
                call_hierarchy: false,
                code_lens: false,
                code_lens_resolve: false,
                execute_command: false,
                document_links: false,
                document_link_resolve: false,
                rename: false,
                code_actions: false,
                semantic_tokens: false,
                inlay_hints: false,
                document_colors: false,
                document_symbols: false,
                workspace_symbols: false,
                folding_ranges: false,
                formatting: false,
            };
            state.edit_capabilities = LanguageServiceEditCapabilities::NONE;
            state.pull_diagnostics = false;
            state.semantic_token_types.clear();
            state.stopping = false;
            stop_rx
        };
        let _ = self.inner.events.send(LanguageServiceEvent::Started {
            server: self.inner.config.server.clone(),
            process_generation,
        });
        let reader_inner = self.inner.clone();
        tokio::spawn(
            async move { read_process_output(reader_inner, process_generation, stdout).await },
        );
        let waiter_inner = self.inner.clone();
        tokio::spawn(async move {
            watch_process(waiter_inner, process_generation, child, stop_rx).await
        });

        let root_uri = file_uri(&config.cwd);
        let initialized = self
            .request_value(
                "initialize",
                json!({
                    "processId": Value::Null,
                    "initializationOptions": config.initialization_options,
                    "rootUri": root_uri,
                    "capabilities": {
                        "textDocument": {
                            "completion": { "completionItem": { "snippetSupport": true } },
                            "hover": {},
                            "declaration": { "dynamicRegistration": false },
                            "implementation": { "dynamicRegistration": false },
                            "callHierarchy": { "dynamicRegistration": false },
                            "codeLens": { "dynamicRegistration": false },
                            "documentLink": { "dynamicRegistration": false },
                            "diagnostic": {
                                "dynamicRegistration": false,
                                "relatedDocumentSupport": false
                            },
                            "publishDiagnostics": {},
                            "synchronization": { "dynamicRegistration": false },
                        },
                        "workspace": {
                            "workspaceFolders": true,
                            "diagnostics": { "refreshSupport": true },
                        },
                    },
                    "workspaceFolders": [{ "uri": file_uri(&config.cwd), "name": config.language.language().label() }],
                }),
                &CancellationToken::default(),
                config.timeouts.initialize,
            )
            .await?;
        let (capabilities, token_types) = parse_server_capabilities(&initialized);
        let edit_capabilities = parse_server_edit_capabilities(&initialized);
        let pull_diagnostics = server_supports_pull_diagnostics(&initialized);
        {
            let mut state = self.inner.state.lock().await;
            state.capabilities = capabilities;
            state.edit_capabilities = edit_capabilities;
            state.pull_diagnostics = pull_diagnostics;
            state.semantic_token_types = token_types;
            state.lifecycle = ProcessLifecycleState::Running;
        }
        self.send_notification("initialized", json!({})).await?;
        let documents = self
            .inner
            .state
            .lock()
            .await
            .documents
            .iter()
            .map(|(uri, document)| {
                (
                    uri.clone(),
                    document.language,
                    document.version,
                    document.text.clone(),
                )
            })
            .collect::<Vec<_>>();
        for (uri, language, version, text) in documents {
            self.send_notification(
                "textDocument/didOpen",
                json!({
                    "textDocument": {
                        "uri": uri,
                        "languageId": language.language().lsp_id(&uri),
                        "version": version.value(),
                        "text": text,
                    }
                }),
            )
            .await?;
        }
        let _ = self.inner.events.send(LanguageServiceEvent::Initialized {
            server: self.inner.config.server.clone(),
            process_generation,
            capabilities,
        });
        Ok(())
    }

    pub async fn request_edit(
        &self,
        input: LocalLanguageServiceEditRequest,
    ) -> LocalLanguageServiceEditResult {
        let capability = input.request.capability();
        let current = self
            .inner
            .state
            .lock()
            .await
            .documents
            .get(&input.uri)
            .map(|document| (document.version, document.generation));
        let response = match current {
            None => Err(LanguageServiceError::ProviderFailed(
                "document was not opened".into(),
            )),
            Some((version, generation))
                if version != input.version || generation != input.generation =>
            {
                Err(LanguageServiceError::StaleDocument {
                    expected: version,
                    received: input.version,
                })
            }
            Some(_)
                if !self
                    .inner
                    .state
                    .lock()
                    .await
                    .edit_capabilities
                    .supports(capability) =>
            {
                Err(LanguageServiceError::UnsupportedEditCapability(capability))
            }
            Some(_) if input.cancellation.is_cancelled() => Err(LanguageServiceError::Cancelled),
            Some(_) => {
                let (method, params) =
                    edit_request_parts(&input.uri, &input.snapshot, &input.request);
                self.request_value(
                    method,
                    params,
                    &input.cancellation,
                    self.inner.config.timeouts.request,
                )
                .await
                .and_then(|value| {
                    self.convert_edit_response(&input.uri, &input.snapshot, &input.request, value)
                })
            }
        };
        let response = if response.is_ok() {
            let current = self
                .inner
                .state
                .lock()
                .await
                .documents
                .get(&input.uri)
                .map(|document| (document.version, document.generation));
            if current != Some((input.version, input.generation)) {
                Err(LanguageServiceError::StaleDocument {
                    expected: current.map(|(version, _)| version).unwrap_or(input.version),
                    received: input.version,
                })
            } else {
                response
            }
        } else {
            response
        };
        LocalLanguageServiceEditResult {
            server: self.inner.config.server.clone(),
            version: input.version,
            generation: input.generation,
            response,
        }
    }

    async fn request_value(
        &self,
        method: &str,
        params: Value,
        cancellation: &CancellationToken,
        timeout: Duration,
    ) -> Result<Value, LanguageServiceError> {
        let id = self
            .inner
            .next_request_id
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let (sender, receiver) = oneshot::channel();
        let writer = {
            let mut state = self.inner.state.lock().await;
            let writer = state
                .writer
                .clone()
                .ok_or(LanguageServiceError::ProcessNotRunning)?;
            state.pending.insert(id, PendingRequest { sender });
            writer
        };
        let message = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        if let Err(error) = write_message(&writer, &message).await {
            self.inner.state.lock().await.pending.remove(&id);
            return Err(error);
        }
        self.wait_for_response(id, receiver, cancellation, timeout)
            .await
    }

    async fn send_notification(
        &self,
        method: &str,
        params: Value,
    ) -> Result<(), LanguageServiceError> {
        let writer = self
            .inner
            .state
            .lock()
            .await
            .writer
            .clone()
            .ok_or(LanguageServiceError::ProcessNotRunning)?;
        write_message(
            &writer,
            &json!({ "jsonrpc": "2.0", "method": method, "params": params }),
        )
        .await
    }

    async fn wait_for_response(
        &self,
        id: u64,
        mut receiver: oneshot::Receiver<Result<Value, LanguageServiceError>>,
        cancellation: &CancellationToken,
        timeout: Duration,
    ) -> Result<Value, LanguageServiceError> {
        let deadline = Instant::now() + timeout;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                self.cancel_pending(id).await;
                return Err(LanguageServiceError::RequestTimeout);
            }
            let tick = remaining.min(Duration::from_millis(20));
            tokio::select! {
                result = &mut receiver => {
                    return result
                        .map_err(|_| LanguageServiceError::ProtocolEof)?;
                }
                _ = time::sleep(tick) => {
                    if cancellation.is_cancelled() {
                        self.cancel_pending(id).await;
                        return Err(LanguageServiceError::Cancelled);
                    }
                }
            }
        }
    }

    async fn cancel_pending(&self, id: u64) {
        let removed = self.inner.state.lock().await.pending.remove(&id).is_some();
        if removed {
            let _ = self
                .send_notification("$/cancelRequest", json!({ "id": id }))
                .await;
        }
    }

    async fn convert_response(
        &self,
        uri: &str,
        snapshot: &BufferSnapshot,
        request: &LanguageServiceRequest,
        value: Value,
        cancellation: &CancellationToken,
    ) -> Result<LanguageServiceResponse, LanguageServiceError> {
        let response = match request {
            LanguageServiceRequest::Completion { .. } => {
                LanguageServiceResponse::Completion(parse_completion(&value))
            }
            LanguageServiceRequest::SignatureHelp { .. } => {
                LanguageServiceResponse::SignatureHelp(parse_signature_help(&value))
            }
            LanguageServiceRequest::Hover { .. } => {
                LanguageServiceResponse::Hover(parse_hover(&value))
            }
            LanguageServiceRequest::Definition { .. } => {
                LanguageServiceResponse::Definition(parse_locations(&value))
            }
            LanguageServiceRequest::Declaration { .. } => {
                LanguageServiceResponse::Definition(parse_locations(&value))
            }
            LanguageServiceRequest::Implementation { .. } => {
                LanguageServiceResponse::Definition(parse_locations(&value))
            }
            LanguageServiceRequest::TypeDefinition { .. } => {
                LanguageServiceResponse::TypeDefinition(parse_locations(&value))
            }
            LanguageServiceRequest::References { .. } => {
                LanguageServiceResponse::References(parse_locations(&value))
            }
            LanguageServiceRequest::WorkspaceSymbols { .. } => {
                LanguageServiceResponse::WorkspaceSymbols(parse_workspace_symbols(&value))
            }
            LanguageServiceRequest::PrepareCallHierarchy { .. } => {
                LanguageServiceResponse::CallHierarchyItems(parse_call_hierarchy_items(&value))
            }
            LanguageServiceRequest::IncomingCalls { .. } => {
                LanguageServiceResponse::CallHierarchyCalls(parse_call_hierarchy_calls(
                    &value, "from",
                ))
            }
            LanguageServiceRequest::OutgoingCalls { .. } => {
                LanguageServiceResponse::CallHierarchyCalls(parse_call_hierarchy_calls(
                    &value, "to",
                ))
            }
            LanguageServiceRequest::CodeLenses => {
                let mut lenses = parse_code_lenses(&value);
                let resolve_supported =
                    self.inner.state.lock().await.capabilities.code_lens_resolve;
                if resolve_supported {
                    for lens in &mut lenses {
                        if lens.command.is_some() {
                            continue;
                        }
                        if cancellation.is_cancelled() {
                            return Err(LanguageServiceError::Cancelled);
                        }
                        let Ok(resolved) = self
                            .request_value(
                                "codeLens/resolve",
                                code_lens_value(lens),
                                cancellation,
                                self.inner.config.timeouts.request,
                            )
                            .await
                        else {
                            continue;
                        };
                        if let Some(resolved_lens) = parse_code_lens(&resolved) {
                            *lens = resolved_lens;
                        }
                    }
                }
                LanguageServiceResponse::CodeLenses(lenses)
            }
            LanguageServiceRequest::ResolveCodeLens { .. } => {
                LanguageServiceResponse::CodeLens(parse_code_lens(&value))
            }
            LanguageServiceRequest::ExecuteCommand { .. } => {
                LanguageServiceResponse::CommandResult((!value.is_null()).then_some(value))
            }
            LanguageServiceRequest::DocumentLinks => {
                let mut links = parse_document_links(&value);
                let resolve_supported = self
                    .inner
                    .state
                    .lock()
                    .await
                    .capabilities
                    .document_link_resolve;
                if resolve_supported {
                    for link in &mut links {
                        if link.target.is_some() {
                            continue;
                        }
                        if cancellation.is_cancelled() {
                            return Err(LanguageServiceError::Cancelled);
                        }
                        let Ok(resolved) = self
                            .request_value(
                                "documentLink/resolve",
                                document_link_value(link),
                                cancellation,
                                self.inner.config.timeouts.request,
                            )
                            .await
                        else {
                            continue;
                        };
                        if let Some(resolved_link) = parse_document_link(&resolved) {
                            *link = resolved_link;
                        }
                    }
                }
                LanguageServiceResponse::DocumentLinks(links)
            }
            LanguageServiceRequest::ResolveDocumentLink { .. } => {
                LanguageServiceResponse::DocumentLink(parse_document_link(&value))
            }
            LanguageServiceRequest::Rename { .. } => {
                LanguageServiceResponse::Rename(parse_workspace_edits(uri, snapshot, &value))
            }
            LanguageServiceRequest::CodeActions { .. } => {
                LanguageServiceResponse::CodeActions(parse_code_actions(uri, snapshot, &value))
            }
            LanguageServiceRequest::SemanticTokens => {
                let types = self.inner.state.lock().await.semantic_token_types.clone();
                LanguageServiceResponse::SemanticTokens(parse_semantic_tokens(
                    snapshot, &value, &types,
                ))
            }
            LanguageServiceRequest::InlayHints { .. } => {
                LanguageServiceResponse::InlayHints(parse_inlay_hints(snapshot, &value))
            }
            LanguageServiceRequest::DocumentColors => {
                LanguageServiceResponse::DocumentColors(parse_document_colors(snapshot, &value))
            }
            LanguageServiceRequest::DocumentSymbols => {
                LanguageServiceResponse::DocumentSymbols(parse_document_symbols(snapshot, &value))
            }
            LanguageServiceRequest::FoldingRanges => {
                LanguageServiceResponse::FoldingRanges(parse_folding_ranges(&value))
            }
            LanguageServiceRequest::Formatting => {
                LanguageServiceResponse::Formatting(parse_text_edits(uri, snapshot, &value))
            }
            LanguageServiceRequest::Diagnostics => {
                let report_kind = value.get("kind").and_then(Value::as_str);
                let diagnostics = match report_kind {
                    Some("unchanged") => {
                        let mut state = self.inner.state.lock().await;
                        if let Some(document) = state.documents.get_mut(uri) {
                            if let Some(result_id) = value
                                .get("resultId")
                                .and_then(Value::as_str)
                                .map(str::to_string)
                            {
                                document.diagnostic_result_id = Some(result_id);
                            }
                            document.diagnostics.clone()
                        } else {
                            Vec::new()
                        }
                    }
                    Some("full") => {
                        let diagnostics = parse_diagnostics(
                            &self.inner,
                            value.get("items").unwrap_or(&Value::Null),
                        );
                        let mut state = self.inner.state.lock().await;
                        if let Some(document) = state.documents.get_mut(uri) {
                            document.diagnostics = diagnostics.clone();
                            document.diagnostic_result_id = value
                                .get("resultId")
                                .and_then(Value::as_str)
                                .map(str::to_string);
                        }
                        diagnostics
                    }
                    _ => {
                        return Err(LanguageServiceError::ProviderFailed(
                            "language server returned an invalid diagnostic report".into(),
                        ));
                    }
                };
                LanguageServiceResponse::Diagnostics(diagnostics)
            }
        };
        Ok(response)
    }

    fn convert_edit_response(
        &self,
        uri: &str,
        snapshot: &BufferSnapshot,
        request: &LanguageServiceEditRequest,
        value: Value,
    ) -> Result<LanguageServiceEditResponse, LanguageServiceError> {
        Ok(match request {
            LanguageServiceEditRequest::FormatSelection { .. } => {
                LanguageServiceEditResponse::Formatting(parse_text_edits(uri, snapshot, &value))
            }
            LanguageServiceEditRequest::OrganizeImports => {
                LanguageServiceEditResponse::OrganizeImports(parse_organize_import_edits(
                    uri, snapshot, &value,
                )?)
            }
        })
    }
}

async fn write_message(
    writer: &Arc<Mutex<ChildStdin>>,
    message: &Value,
) -> Result<(), LanguageServiceError> {
    let body = serde_json::to_vec(message)
        .map_err(|error| LanguageServiceError::ProviderFailed(error.to_string()))?;
    let header = format!("Content-Length: {}\r\n\r\n", body.len());
    let mut writer = writer.lock().await;
    writer
        .write_all(header.as_bytes())
        .await
        .map_err(|_| LanguageServiceError::ProcessNotRunning)?;
    writer
        .write_all(&body)
        .await
        .map_err(|_| LanguageServiceError::ProcessNotRunning)?;
    writer
        .flush()
        .await
        .map_err(|_| LanguageServiceError::ProcessNotRunning)
}

async fn read_process_output(
    inner: Arc<ProcessInner>,
    process_generation: u64,
    mut stdout: ChildStdout,
) {
    let mut framer = ContentLengthFramer::new(inner.config.max_frame_bytes);
    let mut bytes = [0_u8; 8192];
    loop {
        let count = match stdout.read(&mut bytes).await {
            Ok(0) => {
                if let Some(error) = framer.finish() {
                    let _ = inner.events.send(LanguageServiceEvent::MalformedFrame {
                        server: inner.config.server.clone(),
                        process_generation,
                        detail: format!("{error:?}"),
                    });
                }
                let _ = inner.events.send(LanguageServiceEvent::ProtocolEof {
                    server: inner.config.server.clone(),
                    process_generation,
                });
                fail_pending(
                    &inner,
                    process_generation,
                    LanguageServiceError::ProtocolEof,
                )
                .await;
                return;
            }
            Ok(count) => count,
            Err(_) => {
                fail_pending(
                    &inner,
                    process_generation,
                    LanguageServiceError::ProtocolEof,
                )
                .await;
                return;
            }
        };
        for frame in framer.push(&bytes[..count]) {
            let body = match frame {
                Ok(body) => body,
                Err(error) => {
                    let detail = format!("{error:?}");
                    let _ = inner.events.send(LanguageServiceEvent::MalformedFrame {
                        server: inner.config.server.clone(),
                        process_generation,
                        detail,
                    });
                    continue;
                }
            };
            let message = match serde_json::from_slice::<Value>(&body) {
                Ok(message) => message,
                Err(error) => {
                    let _ = inner.events.send(LanguageServiceEvent::MalformedFrame {
                        server: inner.config.server.clone(),
                        process_generation,
                        detail: error.to_string(),
                    });
                    continue;
                }
            };
            handle_message(&inner, process_generation, message).await;
        }
    }
}

async fn watch_process(
    inner: Arc<ProcessInner>,
    process_generation: u64,
    mut child: Child,
    mut stop_rx: oneshot::Receiver<()>,
) {
    let (stopped, status) = tokio::select! {
        status = child.wait() => (false, status.ok()),
        _ = &mut stop_rx => {
            let _ = child.kill().await;
            (true, child.wait().await.ok())
        }
    };
    let exit_code = status.and_then(|status| status.code());
    let (pending, ended, should_emit) = {
        let mut state = inner.state.lock().await;
        if state.process_generation != process_generation {
            return;
        }
        state.writer = None;
        state.stop = None;
        state.stopping = false;
        state.lifecycle = if stopped {
            ProcessLifecycleState::Stopped
        } else {
            ProcessLifecycleState::Crashed
        };
        let ended = state.ended.take();
        let pending = std::mem::take(&mut state.pending);
        (pending, ended, true)
    };
    for (_, pending) in pending {
        let error = if stopped {
            LanguageServiceError::ProcessNotRunning
        } else {
            LanguageServiceError::ProcessCrashed(exit_code)
        };
        let _ = pending.sender.send(Err(error));
    }
    if let Some(ended) = ended {
        ended.notify_one();
    }
    if should_emit {
        let event = if stopped {
            LanguageServiceEvent::Stopped {
                server: inner.config.server.clone(),
                process_generation,
            }
        } else {
            LanguageServiceEvent::Crashed {
                server: inner.config.server.clone(),
                process_generation,
                exit_code,
            }
        };
        let _ = inner.events.send(event);
    }
}

/// Fails the requests of one process generation. A reader of a replaced
/// process reaches EOF after its successor registered requests, which must
/// stay untouched.
async fn fail_pending(
    inner: &Arc<ProcessInner>,
    process_generation: u64,
    error: LanguageServiceError,
) {
    let pending = {
        let mut state = inner.state.lock().await;
        if state.process_generation != process_generation {
            return;
        }
        std::mem::take(&mut state.pending)
    };
    for (_, pending) in pending {
        let _ = pending.sender.send(Err(error.clone()));
    }
}

async fn handle_message(inner: &Arc<ProcessInner>, process_generation: u64, message: Value) {
    if inner.state.lock().await.process_generation != process_generation {
        return;
    }
    if let Some(id) = message.get("id").and_then(Value::as_u64) {
        if message.get("method").is_some() {
            if message.get("method").and_then(Value::as_str) == Some("workspace/diagnostic/refresh")
            {
                if let Some(writer) = inner.state.lock().await.writer.clone() {
                    let reply = json!({ "jsonrpc": "2.0", "id": id, "result": null });
                    let _ = write_message(&writer, &reply).await;
                }
                let _ = inner.events.send(LanguageServiceEvent::DiagnosticsRefresh {
                    server: inner.config.server.clone(),
                });
                return;
            }
            let error = json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32601, "message": "method not supported by Labonair" },
            });
            if let Some(writer) = inner.state.lock().await.writer.clone() {
                let _ = write_message(&writer, &error).await;
            }
            return;
        }
        let pending = inner.state.lock().await.pending.remove(&id);
        if let Some(pending) = pending {
            let response = if let Some(error) = message.get("error") {
                Err(LanguageServiceError::ProviderFailed(
                    error
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("language-server request failed")
                        .to_string(),
                ))
            } else {
                Ok(message.get("result").cloned().unwrap_or(Value::Null))
            };
            let _ = pending.sender.send(response);
        }
        return;
    }
    if message.get("method").and_then(Value::as_str) != Some("textDocument/publishDiagnostics") {
        return;
    }
    let Some(params) = message.get("params") else {
        return;
    };
    let Some(uri) = params.get("uri").and_then(Value::as_str) else {
        return;
    };
    if let Some(version) = params.get("version").and_then(Value::as_u64) {
        let current = inner
            .state
            .lock()
            .await
            .documents
            .get(uri)
            .map(|document| document.version.value());
        if current != Some(version) {
            return;
        }
    }
    let diagnostics = parse_diagnostics(inner, params.get("diagnostics").unwrap_or(&Value::Null));
    let mut state = inner.state.lock().await;
    let Some(document) = state.documents.get_mut(uri) else {
        return;
    };
    document.diagnostics = diagnostics.clone();
    let _ = inner.events.send(LanguageServiceEvent::Diagnostics {
        server: inner.config.server.clone(),
        uri: uri.to_string(),
        version: document.version,
        generation: document.generation,
        diagnostics,
    });
    let _ = process_generation;
}

#[cfg(test)]
mod tests;
