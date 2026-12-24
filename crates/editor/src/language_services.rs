// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Editor-owned local language services.
//!
//! This module deliberately keeps the protocol boundary independent from
//! Workspace.  The bundled providers are syntax-derived and local: they give
//! useful diagnostics, completion, navigation, hover, rename, folding, and
//! formatting without pretending that a language server process is available.
//! A process adapter can implement [`LocalLanguageService`] later without
//! changing the editor-facing contract.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::thread::{self, JoinHandle};

use serde_json::Value;

use crate::buffer::{BufferSnapshot, Edit, Position, Revision, TextRange};
use crate::language::Language;
use crate::search::is_word_char as is_word;
use crate::symbols::{document_symbols, DocumentSymbol};
use crate::syntax::{HighlightKind, SyntaxHighlighter};

mod syntax_service;

pub use syntax_service::SyntaxLanguageService;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LanguageId(Language);

impl LanguageId {
    pub const fn new(language: Language) -> Self {
        Self(language)
    }
    pub const fn language(self) -> Language {
        self.0
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct LanguageServerId(String);

impl LanguageServerId {
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DocumentVersion(u64);

impl DocumentVersion {
    pub const fn new(value: u64) -> Self {
        Self(value)
    }
    pub const fn value(self) -> u64 {
        self.0
    }
    pub const fn from_revision(revision: Revision) -> Self {
        Self(revision.value())
    }
}

/// LSP positions use UTF-16 code units, unlike the editor's Unicode-scalar
/// columns.  Mapping is centralized here so providers cannot disagree.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LspPosition {
    pub line: usize,
    pub character: usize,
}

impl LspPosition {
    pub fn from_position(snapshot: &BufferSnapshot, position: Position) -> Self {
        let line = position.line.min(snapshot.line_count().saturating_sub(1));
        let text = snapshot.line(line);
        let character = text
            .chars()
            .take(position.column)
            .map(char::len_utf16)
            .sum();
        Self { line, character }
    }

    pub fn to_position(self, snapshot: &BufferSnapshot) -> Position {
        let line = self.line.min(snapshot.line_count().saturating_sub(1));
        let text = snapshot.line(line);
        let mut units: usize = 0;
        let mut column: usize = 0;
        for ch in text.chars() {
            let width = ch.len_utf16();
            if units.saturating_add(width) > self.character {
                break;
            }
            units += width;
            column += 1;
        }
        Position::new(line, column)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LspRange {
    pub start: LspPosition,
    pub end: LspPosition,
}

impl LspRange {
    pub fn from_text_range(snapshot: &BufferSnapshot, range: TextRange) -> Self {
        Self {
            start: LspPosition::from_position(snapshot, snapshot.byte_to_position(range.start)),
            end: LspPosition::from_position(snapshot, snapshot.byte_to_position(range.end)),
        }
    }

    pub fn to_text_range(self, snapshot: &BufferSnapshot) -> TextRange {
        TextRange::new(
            snapshot.position_to_byte(self.start.to_position(snapshot)),
            snapshot.position_to_byte(self.end.to_position(snapshot)),
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum DiagnosticSeverity {
    Error,
    Warning,
    Information,
    Hint,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub range: LspRange,
    pub severity: DiagnosticSeverity,
    pub message: String,
    pub source: LanguageServerId,
    pub code: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CompletionKind {
    Keyword,
    Function,
    Variable,
    Type,
    Field,
    Snippet,
    Text,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CompletionTextFormat {
    #[default]
    PlainText,
    Snippet,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompletionItem {
    pub label: String,
    pub kind: CompletionKind,
    pub text_format: CompletionTextFormat,
    pub detail: Option<String>,
    pub insert_text: String,
    pub text_edit_range: Option<LspRange>,
    pub filter_text: Option<String>,
    pub sort_text: Option<String>,
    pub documentation: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompletionList {
    pub items: Vec<CompletionItem>,
    pub is_incomplete: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HoverContent {
    pub contents: String,
    pub range: Option<LspRange>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NavigationTarget {
    pub name: String,
    /// LSP file URI for remote targets; syntax-derived results stay local and
    /// leave this empty because their provider does not own a file path.
    pub uri: Option<String>,
    pub range: LspRange,
    pub selection_range: LspRange,
}

/// One LSP call-hierarchy symbol. `data` is opaque server state that must be
/// returned unchanged when requesting incoming or outgoing calls.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallHierarchyItem {
    pub name: String,
    pub kind: u32,
    pub uri: String,
    pub range: LspRange,
    pub selection_range: LspRange,
    pub detail: Option<String>,
    pub tags: Vec<u32>,
    pub data: Option<Value>,
}

/// A caller/callee row and the source ranges that form the call site.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallHierarchyCall {
    pub item: CallHierarchyItem,
    pub ranges: Vec<LspRange>,
}

/// LSP command exposed by a code lens. Arguments and unresolved server data
/// stay opaque so the Editor can return them to the originating server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LanguageServiceCommand {
    pub title: String,
    pub command: String,
    pub arguments: Vec<Value>,
}

/// A Code Lens positioned on a document range. Servers may defer the command
/// until `codeLens/resolve` is requested.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodeLens {
    pub range: LspRange,
    pub command: Option<LanguageServiceCommand>,
    pub data: Option<Value>,
}

/// A server-provided link over a document range. Servers may defer the target
/// until `documentLink/resolve` is requested.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentLink {
    pub range: LspRange,
    pub target: Option<String>,
    pub tooltip: Option<String>,
    pub data: Option<Value>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodeAction {
    pub title: String,
    pub kind: String,
    pub edits: Vec<Edit>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SemanticToken {
    pub range: LspRange,
    pub token_type: String,
    pub modifiers: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InlayHintKind {
    Type,
    Parameter,
    Other,
}

/// A virtual inline annotation returned by an LSP provider. Its source
/// position is tied to the request snapshot and it never edits the buffer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InlayHint {
    pub position: LspPosition,
    pub label: String,
    pub kind: InlayHintKind,
    pub tooltip: Option<String>,
    pub padding_left: bool,
    pub padding_right: bool,
}

/// sRGB color channels returned by LSP `textDocument/documentColor`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DocumentColorValue {
    pub red: u8,
    pub green: u8,
    pub blue: u8,
    pub alpha: u8,
}

/// A source range associated with a color preview by a language server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DocumentColor {
    pub range: LspRange,
    pub color: DocumentColorValue,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoldingRange {
    pub start_line: usize,
    pub end_line: usize,
    pub kind: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignatureHelp {
    pub label: String,
    pub documentation: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LanguageServiceCapability {
    Diagnostics,
    Completion,
    SignatureHelp,
    Hover,
    Definition,
    Declaration,
    Implementation,
    TypeDefinition,
    References,
    CallHierarchy,
    CodeLens,
    CodeLensResolve,
    ExecuteCommand,
    DocumentLinks,
    DocumentLinkResolve,
    Rename,
    CodeActions,
    SemanticTokens,
    InlayHints,
    DocumentColors,
    DocumentSymbols,
    WorkspaceSymbols,
    FoldingRanges,
    Formatting,
}

/// Edit-oriented language-service capabilities that are intentionally kept
/// separate from the existing document-service protocol.  The latter is also
/// consumed by the stdio process adapter; this contract lets the local editor
/// provider grow without making an unsupported remote operation look like a
/// document-formatting request.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LanguageServiceEditCapability {
    FormatSelection,
    OrganizeImports,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LanguageServiceEditCapabilities {
    pub format_selection: bool,
    pub organize_imports: bool,
}

impl LanguageServiceEditCapabilities {
    pub const NONE: Self = Self {
        format_selection: false,
        organize_imports: false,
    };

    pub const SYNTAX_DERIVED: Self = Self {
        format_selection: true,
        organize_imports: false,
    };

    pub fn supports(self, capability: LanguageServiceEditCapability) -> bool {
        match capability {
            LanguageServiceEditCapability::FormatSelection => self.format_selection,
            LanguageServiceEditCapability::OrganizeImports => self.organize_imports,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LanguageServiceCapabilities {
    pub diagnostics: bool,
    pub completion: bool,
    pub signature_help: bool,
    pub hover: bool,
    pub definition: bool,
    pub declaration: bool,
    pub implementation: bool,
    pub type_definition: bool,
    pub references: bool,
    pub call_hierarchy: bool,
    pub code_lens: bool,
    pub code_lens_resolve: bool,
    pub execute_command: bool,
    pub document_links: bool,
    pub document_link_resolve: bool,
    pub rename: bool,
    pub code_actions: bool,
    pub semantic_tokens: bool,
    pub inlay_hints: bool,
    pub document_colors: bool,
    pub document_symbols: bool,
    pub workspace_symbols: bool,
    pub folding_ranges: bool,
    pub formatting: bool,
}

impl LanguageServiceCapabilities {
    pub const SYNTAX_DERIVED: Self = Self {
        diagnostics: true,
        completion: true,
        signature_help: false,
        hover: true,
        definition: true,
        declaration: false,
        implementation: false,
        type_definition: false,
        references: true,
        call_hierarchy: false,
        code_lens: false,
        code_lens_resolve: false,
        execute_command: false,
        document_links: false,
        document_link_resolve: false,
        rename: true,
        code_actions: true,
        semantic_tokens: true,
        inlay_hints: false,
        document_colors: false,
        document_symbols: true,
        workspace_symbols: false,
        folding_ranges: true,
        formatting: true,
    };

    pub fn supports(self, capability: LanguageServiceCapability) -> bool {
        match capability {
            LanguageServiceCapability::Diagnostics => self.diagnostics,
            LanguageServiceCapability::Completion => self.completion,
            LanguageServiceCapability::SignatureHelp => self.signature_help,
            LanguageServiceCapability::Hover => self.hover,
            LanguageServiceCapability::Definition => self.definition,
            LanguageServiceCapability::Declaration => self.declaration,
            LanguageServiceCapability::Implementation => self.implementation,
            LanguageServiceCapability::TypeDefinition => self.type_definition,
            LanguageServiceCapability::References => self.references,
            LanguageServiceCapability::CallHierarchy => self.call_hierarchy,
            LanguageServiceCapability::CodeLens => self.code_lens,
            LanguageServiceCapability::CodeLensResolve => self.code_lens_resolve,
            LanguageServiceCapability::ExecuteCommand => self.execute_command,
            LanguageServiceCapability::DocumentLinks => self.document_links,
            LanguageServiceCapability::DocumentLinkResolve => self.document_link_resolve,
            LanguageServiceCapability::Rename => self.rename,
            LanguageServiceCapability::CodeActions => self.code_actions,
            LanguageServiceCapability::SemanticTokens => self.semantic_tokens,
            LanguageServiceCapability::InlayHints => self.inlay_hints,
            LanguageServiceCapability::DocumentColors => self.document_colors,
            LanguageServiceCapability::DocumentSymbols => self.document_symbols,
            LanguageServiceCapability::WorkspaceSymbols => self.workspace_symbols,
            LanguageServiceCapability::FoldingRanges => self.folding_ranges,
            LanguageServiceCapability::Formatting => self.formatting,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LanguageServiceRequest {
    Diagnostics,
    Completion {
        position: LspPosition,
        trigger: Option<char>,
    },
    SignatureHelp {
        position: LspPosition,
        trigger: Option<char>,
    },
    Hover {
        position: LspPosition,
    },
    Definition {
        position: LspPosition,
    },
    Declaration {
        position: LspPosition,
    },
    Implementation {
        position: LspPosition,
    },
    TypeDefinition {
        position: LspPosition,
    },
    References {
        position: LspPosition,
    },
    PrepareCallHierarchy {
        position: LspPosition,
    },
    IncomingCalls {
        item: CallHierarchyItem,
    },
    OutgoingCalls {
        item: CallHierarchyItem,
    },
    CodeLenses,
    ResolveCodeLens {
        lens: CodeLens,
    },
    ExecuteCommand {
        command: String,
        arguments: Vec<Value>,
    },
    DocumentLinks,
    ResolveDocumentLink {
        link: DocumentLink,
    },
    Rename {
        position: LspPosition,
        new_name: String,
    },
    CodeActions {
        range: LspRange,
    },
    SemanticTokens,
    InlayHints {
        range: LspRange,
    },
    DocumentColors,
    DocumentSymbols,
    WorkspaceSymbols {
        query: String,
    },
    FoldingRanges,
    Formatting,
}

/// Typed local edit requests that return source edits against one immutable
/// buffer snapshot. The process adapter maps these operations to their own
/// LSP methods without folding them into [`LanguageServiceRequest`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LanguageServiceEditRequest {
    FormatSelection { range: LspRange },
    OrganizeImports,
}

impl LanguageServiceEditRequest {
    pub fn capability(&self) -> LanguageServiceEditCapability {
        match self {
            Self::FormatSelection { .. } => LanguageServiceEditCapability::FormatSelection,
            Self::OrganizeImports => LanguageServiceEditCapability::OrganizeImports,
        }
    }
}

impl LanguageServiceRequest {
    pub fn capability(&self) -> LanguageServiceCapability {
        match self {
            Self::Diagnostics => LanguageServiceCapability::Diagnostics,
            Self::Completion { .. } => LanguageServiceCapability::Completion,
            Self::SignatureHelp { .. } => LanguageServiceCapability::SignatureHelp,
            Self::Hover { .. } => LanguageServiceCapability::Hover,
            Self::Definition { .. } => LanguageServiceCapability::Definition,
            Self::Declaration { .. } => LanguageServiceCapability::Declaration,
            Self::Implementation { .. } => LanguageServiceCapability::Implementation,
            Self::TypeDefinition { .. } => LanguageServiceCapability::TypeDefinition,
            Self::References { .. } => LanguageServiceCapability::References,
            Self::PrepareCallHierarchy { .. }
            | Self::IncomingCalls { .. }
            | Self::OutgoingCalls { .. } => LanguageServiceCapability::CallHierarchy,
            Self::CodeLenses => LanguageServiceCapability::CodeLens,
            Self::ResolveCodeLens { .. } => LanguageServiceCapability::CodeLensResolve,
            Self::ExecuteCommand { .. } => LanguageServiceCapability::ExecuteCommand,
            Self::DocumentLinks => LanguageServiceCapability::DocumentLinks,
            Self::ResolveDocumentLink { .. } => LanguageServiceCapability::DocumentLinkResolve,
            Self::Rename { .. } => LanguageServiceCapability::Rename,
            Self::CodeActions { .. } => LanguageServiceCapability::CodeActions,
            Self::SemanticTokens => LanguageServiceCapability::SemanticTokens,
            Self::InlayHints { .. } => LanguageServiceCapability::InlayHints,
            Self::DocumentColors => LanguageServiceCapability::DocumentColors,
            Self::DocumentSymbols => LanguageServiceCapability::DocumentSymbols,
            Self::WorkspaceSymbols { .. } => LanguageServiceCapability::WorkspaceSymbols,
            Self::FoldingRanges => LanguageServiceCapability::FoldingRanges,
            Self::Formatting => LanguageServiceCapability::Formatting,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LanguageServiceResponse {
    Diagnostics(Vec<Diagnostic>),
    Completion(CompletionList),
    SignatureHelp(Option<SignatureHelp>),
    Hover(Option<HoverContent>),
    Definition(Vec<NavigationTarget>),
    TypeDefinition(Vec<NavigationTarget>),
    References(Vec<NavigationTarget>),
    CallHierarchyItems(Vec<CallHierarchyItem>),
    CallHierarchyCalls(Vec<CallHierarchyCall>),
    CodeLenses(Vec<CodeLens>),
    CodeLens(Option<CodeLens>),
    CommandResult(Option<Value>),
    DocumentLinks(Vec<DocumentLink>),
    DocumentLink(Option<DocumentLink>),
    Rename(Vec<Edit>),
    CodeActions(Vec<CodeAction>),
    SemanticTokens(Vec<SemanticToken>),
    InlayHints(Vec<InlayHint>),
    DocumentColors(Vec<DocumentColor>),
    DocumentSymbols(Vec<DocumentSymbol>),
    WorkspaceSymbols(Vec<NavigationTarget>),
    FoldingRanges(Vec<FoldingRange>),
    Formatting(Vec<Edit>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LanguageServiceEditResponse {
    Formatting(Vec<Edit>),
    OrganizeImports(Vec<Edit>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LanguageServiceError {
    UnsupportedLanguage(LanguageId),
    UnsupportedCapability(LanguageServiceCapability),
    UnsupportedEditCapability(LanguageServiceEditCapability),
    Cancelled,
    InvalidConfiguration(String),
    MalformedFrame(String),
    ProtocolEof,
    ProcessCrashed(Option<i32>),
    ProcessNotRunning,
    RequestTimeout,
    StaleDocument {
        expected: DocumentVersion,
        received: DocumentVersion,
    },
    ProviderFailed(String),
}

impl fmt::Display for LanguageServiceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedLanguage(language) => {
                write!(f, "unsupported language: {}", language.language().label())
            }
            Self::UnsupportedCapability(capability) => {
                write!(f, "unsupported language-service capability: {capability:?}")
            }
            Self::UnsupportedEditCapability(capability) => {
                write!(
                    f,
                    "unsupported language-service edit capability: {capability:?}"
                )
            }
            Self::Cancelled => f.write_str("language-service request cancelled"),
            Self::InvalidConfiguration(message)
            | Self::MalformedFrame(message)
            | Self::ProviderFailed(message) => f.write_str(message),
            Self::ProtocolEof => f.write_str("language-service protocol ended"),
            Self::ProcessCrashed(code) => write!(f, "language server crashed: exit code {code:?}"),
            Self::ProcessNotRunning => f.write_str("language server is not running"),
            Self::RequestTimeout => f.write_str("language-service request timed out"),
            Self::StaleDocument { expected, received } => {
                write!(
                    f,
                    "stale document version: expected {}, received {}",
                    expected.value(),
                    received.value()
                )
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LanguageServiceResult {
    pub server: LanguageServerId,
    pub version: DocumentVersion,
    pub generation: u64,
    pub response: Result<LanguageServiceResponse, LanguageServiceError>,
}

pub struct BackgroundRequest {
    pub language: LanguageId,
    pub snapshot: BufferSnapshot,
    pub version: DocumentVersion,
    pub generation: u64,
    pub request: LanguageServiceRequest,
    pub cancellation: CancellationToken,
}

pub trait LocalLanguageService: Send + Sync {
    fn id(&self) -> LanguageServerId;
    fn languages(&self) -> &[LanguageId];
    fn capabilities(&self) -> LanguageServiceCapabilities;
    fn request(
        &self,
        snapshot: &BufferSnapshot,
        version: DocumentVersion,
        request: LanguageServiceRequest,
        cancellation: &CancellationToken,
    ) -> Result<LanguageServiceResponse, LanguageServiceError>;

    fn edit_capabilities(&self) -> LanguageServiceEditCapabilities {
        LanguageServiceEditCapabilities::NONE
    }

    fn request_edit(
        &self,
        _snapshot: &BufferSnapshot,
        _version: DocumentVersion,
        request: LanguageServiceEditRequest,
        _cancellation: &CancellationToken,
    ) -> Result<LanguageServiceEditResponse, LanguageServiceError> {
        Err(LanguageServiceError::UnsupportedEditCapability(
            request.capability(),
        ))
    }
}

#[derive(Clone, Debug, Default)]
pub struct CancellationToken(Arc<AtomicBool>);

impl CancellationToken {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

#[derive(Default)]
pub struct LanguageServiceRegistry {
    providers: Vec<Arc<dyn LocalLanguageService>>,
}

impl LanguageServiceRegistry {
    pub fn register(&mut self, provider: Arc<dyn LocalLanguageService>) {
        self.providers.push(provider);
    }

    pub fn provider_for(&self, language: LanguageId) -> Option<Arc<dyn LocalLanguageService>> {
        self.providers
            .iter()
            .find(|provider| provider.languages().contains(&language))
            .cloned()
    }

    pub fn capabilities(&self, language: LanguageId) -> Option<LanguageServiceCapabilities> {
        self.provider_for(language)
            .map(|provider| provider.capabilities())
    }

    pub fn edit_capabilities(
        &self,
        language: LanguageId,
    ) -> Option<LanguageServiceEditCapabilities> {
        self.provider_for(language)
            .map(|provider| provider.edit_capabilities())
    }

    pub fn request(
        &self,
        language: LanguageId,
        snapshot: &BufferSnapshot,
        version: DocumentVersion,
        request: LanguageServiceRequest,
        cancellation: &CancellationToken,
    ) -> Result<LanguageServiceResponse, LanguageServiceError> {
        let provider = self
            .provider_for(language)
            .ok_or(LanguageServiceError::UnsupportedLanguage(language))?;
        if !provider.capabilities().supports(request.capability()) {
            return Err(LanguageServiceError::UnsupportedCapability(
                request.capability(),
            ));
        }
        provider.request(snapshot, version, request, cancellation)
    }

    pub fn request_edit(
        &self,
        language: LanguageId,
        snapshot: &BufferSnapshot,
        version: DocumentVersion,
        request: LanguageServiceEditRequest,
        cancellation: &CancellationToken,
    ) -> Result<LanguageServiceEditResponse, LanguageServiceError> {
        let provider = self
            .provider_for(language)
            .ok_or(LanguageServiceError::UnsupportedLanguage(language))?;
        let capability = request.capability();
        if !provider.edit_capabilities().supports(capability) {
            return Err(LanguageServiceError::UnsupportedEditCapability(capability));
        }
        if cancellation.is_cancelled() {
            return Err(LanguageServiceError::Cancelled);
        }
        provider.request_edit(snapshot, version, request, cancellation)
    }

    pub fn request_in_background(
        &self,
        input: BackgroundRequest,
        callback: impl FnOnce(LanguageServiceResult) + Send + 'static,
    ) -> Option<JoinHandle<()>> {
        let provider = self.provider_for(input.language)?;
        let server = provider.id();
        Some(thread::spawn(move || {
            let response = if !provider.capabilities().supports(input.request.capability()) {
                Err(LanguageServiceError::UnsupportedCapability(
                    input.request.capability(),
                ))
            } else if input.cancellation.is_cancelled() {
                Err(LanguageServiceError::Cancelled)
            } else {
                provider.request(
                    &input.snapshot,
                    input.version,
                    input.request,
                    &input.cancellation,
                )
            };
            callback(LanguageServiceResult {
                server,
                version: input.version,
                generation: input.generation,
                response,
            });
        }))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LanguageServiceSnapshot {
    pub version: DocumentVersion,
    pub generation: u64,
    pub diagnostics: Vec<Diagnostic>,
    pub semantic_tokens: Vec<SemanticToken>,
    pub inlay_hints: Vec<InlayHint>,
    pub document_colors: Vec<DocumentColor>,
    pub document_symbols: Option<Vec<DocumentSymbol>>,
    pub completion: Option<CompletionList>,
    pub signature_help: Option<SignatureHelp>,
    pub hover: Option<HoverContent>,
}

pub struct LanguageServiceState {
    version: DocumentVersion,
    generation: u64,
    diagnostics: Vec<Diagnostic>,
    semantic_tokens: Vec<SemanticToken>,
    inlay_hints: Vec<InlayHint>,
    document_colors: Vec<DocumentColor>,
    document_symbols: Option<Vec<DocumentSymbol>>,
    completion: Option<CompletionList>,
    signature_help: Option<SignatureHelp>,
    hover: Option<HoverContent>,
}

impl LanguageServiceState {
    pub fn new(version: DocumentVersion) -> Self {
        Self {
            version,
            generation: 0,
            diagnostics: Vec::new(),
            semantic_tokens: Vec::new(),
            inlay_hints: Vec::new(),
            document_colors: Vec::new(),
            document_symbols: None,
            completion: None,
            signature_help: None,
            hover: None,
        }
    }

    pub fn update_version(&mut self, version: DocumentVersion) {
        if version != self.version {
            self.version = version;
            self.generation = self.generation.saturating_add(1);
        }
    }

    /// Bind the result projection to the editor's current document
    /// generation. The editor allocates one generation per open/change, so
    /// every request for that immutable snapshot shares it.
    pub fn set_document_generation(&mut self, version: DocumentVersion, generation: u64) {
        self.version = version;
        self.generation = generation;
        self.diagnostics.clear();
        self.semantic_tokens.clear();
        self.inlay_hints.clear();
        self.document_colors.clear();
        self.document_symbols = None;
        self.completion = None;
        self.signature_help = None;
        self.hover = None;
    }

    pub fn begin_request(&mut self, version: DocumentVersion) -> (DocumentVersion, u64) {
        self.update_version(version);
        self.generation = self.generation.saturating_add(1);
        (self.version, self.generation)
    }

    pub fn apply(&mut self, result: LanguageServiceResult) -> bool {
        if result.version != self.version || result.generation != self.generation {
            return false;
        }
        let Ok(response) = result.response else {
            return false;
        };
        match response {
            LanguageServiceResponse::Diagnostics(value) => self.diagnostics = value,
            LanguageServiceResponse::SemanticTokens(value) => self.semantic_tokens = value,
            LanguageServiceResponse::InlayHints(value) => self.inlay_hints = value,
            LanguageServiceResponse::DocumentColors(value) => self.document_colors = value,
            LanguageServiceResponse::DocumentSymbols(value) => self.document_symbols = Some(value),
            LanguageServiceResponse::Completion(value) => self.completion = Some(value),
            LanguageServiceResponse::SignatureHelp(value) => self.signature_help = value,
            LanguageServiceResponse::Hover(value) => self.hover = value,
            _ => {}
        }
        true
    }

    pub fn snapshot(&self) -> LanguageServiceSnapshot {
        LanguageServiceSnapshot {
            version: self.version,
            generation: self.generation,
            diagnostics: self.diagnostics.clone(),
            semantic_tokens: self.semantic_tokens.clone(),
            inlay_hints: self.inlay_hints.clone(),
            document_colors: self.document_colors.clone(),
            document_symbols: self.document_symbols.clone(),
            completion: self.completion.clone(),
            signature_help: self.signature_help.clone(),
            hover: self.hover.clone(),
        }
    }

    /// Clear only the transient hover projection when the pointer moves. The
    /// document version and other language-service results remain intact.
    pub fn clear_hover(&mut self) {
        self.hover = None;
    }

    pub fn clear_signature_help(&mut self) {
        self.signature_help = None;
    }

    pub fn clear_inlay_hints(&mut self) {
        self.inlay_hints.clear();
    }

    pub fn clear_document_colors(&mut self) {
        self.document_colors.clear();
    }
}

/// Build the local syntax providers shipped by the editor.  Unsupported
/// languages intentionally have no provider and return a typed empty/error
/// state through the registry.
pub fn default_registry() -> LanguageServiceRegistry {
    let mut registry = LanguageServiceRegistry::default();
    for language in [Language::Rust, Language::Python, Language::Json] {
        registry.register(Arc::new(SyntaxLanguageService::for_language(language)));
    }
    registry
}

#[cfg(test)]
mod tests;
