// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Local language servers, one per project root and server (ADR 0015).
//!
//! The server table is built in: neither user nor project files can name a
//! command. A server runs while at least one [`ServerLease`] is alive.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde_json::{json, Value};
use tokio::runtime::Handle;
use tokio::task::JoinHandle;

use crate::language::Language;
use crate::language_services::{default_registry, LanguageId, LanguageServerId};
use crate::lsp_process::{
    LanguageServerTimeoutPolicy, LocalLanguageServiceProcess, ProcessLifecycleState,
    ProcessServerConfig, ProjectRootPolicy,
};
use crate::runtime::{LanguageServiceRuntime, LanguageServiceRuntimePolicy};
use crate::trust::TrustStore;

/// Staging directory of remote files; their local copies get no server.
const REMOTE_STAGING_DIR: &str = "labonair_remote_edits";

/// How to start one language server.
#[derive(Clone, Debug)]
pub struct ServerSpec {
    pub program: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub languages: Vec<Language>,
    pub root_markers: Vec<&'static str>,
    pub initialization_options: Value,
    /// The server executes project code: it starts only inside a trusted
    /// project and is never rooted above it.
    pub requires_trust: bool,
}

impl ServerSpec {
    fn builtin() -> Vec<Self> {
        let spec = |program: &str, languages: &[Language], markers: &[&'static str]| Self {
            program: program.into(),
            args: Vec::new(),
            env: Vec::new(),
            languages: languages.to_vec(),
            root_markers: markers.to_vec(),
            initialization_options: Value::Null,
            requires_trust: false,
        };
        let env = |pairs: &[(&str, &str)]| {
            pairs
                .iter()
                .map(|(key, value)| ((*key).to_string(), (*value).to_string()))
                .collect()
        };
        vec![
            // Opening a file must not run code from the project: no build
            // scripts, proc macros, checks or project-chosen compiler.
            ServerSpec {
                env: env(&[
                    ("RUSTC", "rustc"),
                    ("RUSTC_WRAPPER", ""),
                    ("RUSTC_WORKSPACE_WRAPPER", ""),
                ]),
                initialization_options: json!({
                    "cargo": { "buildScripts": { "enable": false } },
                    "procMacro": { "enable": false },
                    "checkOnSave": false,
                }),
                ..spec("rust-analyzer", &[Language::Rust], &["Cargo.toml"])
            },
            spec(
                "clangd",
                &[Language::C, Language::Cpp],
                &["compile_commands.json", "compile_flags.txt", ".clangd"],
            ),
            ServerSpec {
                env: env(&[("GOTOOLCHAIN", "local")]),
                ..spec("gopls", &[Language::Go], &["go.work", "go.mod"])
            },
            ServerSpec {
                args: vec!["--stdio".into()],
                ..spec(
                    "pyright-langserver",
                    &[Language::Python],
                    &["pyproject.toml", "pyrightconfig.json", "setup.py"],
                )
            },
            ServerSpec {
                args: vec!["--stdio".into()],
                requires_trust: true,
                ..spec(
                    "typescript-language-server",
                    &[Language::TypeScript, Language::JavaScript],
                    &["tsconfig.json", "jsconfig.json", "package.json"],
                )
            },
        ]
    }
}

/// A server that exists but could not be started.
#[derive(Clone, Debug)]
pub struct ServerStartError {
    pub server: String,
    pub detail: String,
}

enum Slot {
    Idle,
    Running(
        Arc<LanguageServiceRuntime>,
        Arc<LocalLanguageServiceProcess>,
    ),
    /// Never started again, so a broken server cannot loop.
    Failed,
}

struct Entry {
    users: usize,
    slot: Arc<tokio::sync::Mutex<Slot>>,
}

type Key = (PathBuf, String);

struct Inner {
    tokio: Handle,
    specs: Vec<ServerSpec>,
    search_path: SearchPath,
    entries: Mutex<HashMap<Key, Entry>>,
    trust: TrustStore,
    open_projects: Mutex<Vec<PathBuf>>,
}

/// Where server binaries are looked up.
enum SearchPath {
    Fixed(Option<OsString>),
    /// The process `PATH` plus the login shell's, resolved once on first use.
    LoginShell(tokio::sync::OnceCell<Option<OsString>>),
}

impl SearchPath {
    async fn get(&self) -> Option<&OsString> {
        match self {
            Self::Fixed(path) => path.as_ref(),
            Self::LoginShell(cell) => cell
                .get_or_init(crate::login_path::search_path)
                .await
                .as_ref(),
        }
    }
}

impl Inner {
    fn entries(&self) -> MutexGuard<'_, HashMap<Key, Entry>> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Shared handle to all language servers of one application window.
#[derive(Clone)]
pub struct LanguageServers {
    inner: Arc<Inner>,
}

/// Keeps one server alive; the last drop shuts it down.
pub struct ServerLease {
    inner: Arc<Inner>,
    key: Key,
    runtime: Option<Arc<LanguageServiceRuntime>>,
}

impl ServerLease {
    pub fn runtime(&self) -> Arc<LanguageServiceRuntime> {
        self.runtime.clone().unwrap_or_default()
    }
}

impl Drop for ServerLease {
    fn drop(&mut self) {
        let slot = {
            let mut entries = self.inner.entries();
            let Some(entry) = entries.get_mut(&self.key) else {
                return;
            };
            entry.users = entry.users.saturating_sub(1);
            if entry.users > 0 {
                return;
            }
            entry.slot.clone()
        };
        let inner = self.inner.clone();
        let key = self.key.clone();
        self.inner.tokio.spawn(async move {
            let mut slot = slot.lock().await;
            if inner
                .entries()
                .get(&key)
                .is_some_and(|entry| entry.users > 0)
            {
                return;
            }
            stop(&mut slot).await;
        });
    }
}

async fn stop(slot: &mut Slot) {
    let Slot::Running(_, process) = slot else {
        return;
    };
    let crashed = process.lifecycle().await == ProcessLifecycleState::Crashed;
    if let Err(error) = process.shutdown().await {
        tracing::debug!(%error, "language server shutdown failed");
    }
    *slot = if crashed { Slot::Failed } else { Slot::Idle };
}

impl LanguageServers {
    /// The built-in servers, looked up on the process `PATH` and the login
    /// shell's, so a Dock launch finds what a terminal launch finds.
    pub fn system(tokio: Handle, trust_file: PathBuf) -> Self {
        let search_path = SearchPath::LoginShell(tokio::sync::OnceCell::new());
        Self::with_search_path(tokio, ServerSpec::builtin(), search_path, trust_file)
    }

    pub fn new(
        tokio: Handle,
        specs: Vec<ServerSpec>,
        search_path: Option<OsString>,
        trust_file: PathBuf,
    ) -> Self {
        Self::with_search_path(tokio, specs, SearchPath::Fixed(search_path), trust_file)
    }

    fn with_search_path(
        tokio: Handle,
        specs: Vec<ServerSpec>,
        search_path: SearchPath,
        trust_file: PathBuf,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                tokio,
                specs,
                search_path,
                entries: Mutex::new(HashMap::new()),
                trust: TrustStore::new(trust_file),
                open_projects: Mutex::default(),
            }),
        }
    }

    /// The local project folders currently open. Until the user answers, files
    /// in them get no server.
    pub fn set_open_projects(&self, folders: Vec<PathBuf>) {
        *self
            .inner
            .open_projects
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = folders;
    }

    /// The canonical folder to ask about, if `folder` is a local directory
    /// without an answer. Blocks on the filesystem.
    pub fn undecided_project(&self, folder: &Path) -> Option<PathBuf> {
        self.inner.trust.undecided(folder)
    }

    /// Persist the answer for `folder`. Blocks on the filesystem.
    pub fn decide_project(&self, folder: &Path, trusted: bool) -> std::io::Result<()> {
        self.inner.trust.decide(folder, trusted)
    }

    /// Whether project trust permits a server for this file. Blocks on the
    /// filesystem.
    pub fn permits(&self, path: &Path, language: Language) -> bool {
        self.spec(language)
            .is_some_and(|spec| self.trusted_folder(spec, path).is_ok())
    }

    fn spec(&self, language: Language) -> Option<&ServerSpec> {
        self.inner
            .specs
            .iter()
            .find(|spec| spec.languages.contains(&language))
    }

    /// `Err` when trust forbids the server, else the trusted folder holding the
    /// file, if any. A symlink counts both where it lies and where it points.
    fn trusted_folder(&self, spec: &ServerSpec, path: &Path) -> Result<Option<PathBuf>, ()> {
        let open = self
            .inner
            .open_projects
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let canonical = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        let parent = canonical(path.parent().unwrap_or(path));
        let location = parent.join(path.file_name().unwrap_or_default());
        let mut folder = None;
        let target = path.canonicalize().unwrap_or_else(|_| location.clone());
        for candidate in [location, target] {
            match self.inner.trust.governing(&candidate, &open) {
                Ok(Some((trusted, Some(true)))) => folder = Some(trusted),
                Ok(None) if !spec.requires_trust => {}
                _ => return Err(()),
            }
        }
        Ok(folder)
    }

    /// Start or reuse the server for a local file, off the calling thread.
    /// `Ok(None)` means there is none to use.
    pub fn acquire(
        &self,
        path: PathBuf,
        language: Language,
    ) -> JoinHandle<Result<Option<ServerLease>, ServerStartError>> {
        let this = self.clone();
        self.inner
            .tokio
            .spawn(async move { this.lease(&path, language).await })
    }

    async fn lease(
        &self,
        path: &Path,
        language: Language,
    ) -> Result<Option<ServerLease>, ServerStartError> {
        let Some(spec) = self.spec(language) else {
            return Ok(None);
        };
        if !path.is_absolute()
            || path
                .components()
                .any(|c| c.as_os_str() == REMOTE_STAGING_DIR)
        {
            return Ok(None);
        }
        if let Err(error) = self.inner.trust.load() {
            return Err(ServerStartError {
                server: spec.program.clone(),
                detail: error.to_string(),
            });
        }
        let Ok(trusted) = self.trusted_folder(spec, path) else {
            return Ok(None);
        };
        let mut root = project_root(path, &spec.root_markers);
        if let Some(folder) = trusted.filter(|_| spec.requires_trust) {
            if !root.canonicalize().is_ok_and(|r| r.starts_with(&folder)) {
                root = folder;
            }
        }
        let Some(program) = find_program(&spec.program, self.inner.search_path.get().await, &root)
        else {
            return Ok(None);
        };
        let key = (root.clone(), spec.program.clone());
        let slot = {
            let mut entries = self.inner.entries();
            let entry = entries.entry(key.clone()).or_insert_with(|| Entry {
                users: 0,
                slot: Arc::new(tokio::sync::Mutex::new(Slot::Idle)),
            });
            entry.users += 1;
            entry.slot.clone()
        };
        let mut lease = ServerLease {
            inner: self.inner.clone(),
            key,
            runtime: None,
        };
        let mut slot = slot.lock().await;
        match &*slot {
            Slot::Running(runtime, _) => lease.runtime = Some(runtime.clone()),
            Slot::Failed => return Ok(None),
            Slot::Idle => {
                let runtime = Arc::new(LanguageServiceRuntime::new(
                    Arc::new(default_registry()),
                    LanguageServiceRuntimePolicy::default(),
                ));
                let mut languages = spec.languages.iter().copied().map(LanguageId::new);
                let config = ProcessServerConfig {
                    command: program,
                    args: spec.args.clone(),
                    env: spec.env.clone(),
                    cwd: root,
                    project_root_policy: ProjectRootPolicy::Trusted,
                    language: languages.next().unwrap_or(LanguageId::new(language)),
                    additional_languages: languages.collect(),
                    server: LanguageServerId::new(spec.program.clone()),
                    timeouts: LanguageServerTimeoutPolicy::default(),
                    max_frame_bytes: 16 * 1024 * 1024,
                    initialization_options: spec.initialization_options.clone(),
                };
                match runtime.spawn_process(config).await {
                    Ok(process) => {
                        *slot = Slot::Running(runtime.clone(), process);
                        lease.runtime = Some(runtime);
                    }
                    Err(error) => {
                        *slot = Slot::Failed;
                        return Err(ServerStartError {
                            server: spec.program.clone(),
                            detail: error.to_string(),
                        });
                    }
                }
            }
        }
        drop(slot);
        Ok(Some(lease))
    }

    /// Shut every server down.
    pub fn shutdown_all(&self) -> JoinHandle<()> {
        let slots = self
            .inner
            .entries()
            .values()
            .map(|entry| entry.slot.clone())
            .collect::<Vec<_>>();
        self.inner.tokio.spawn(async move {
            let stopping = slots
                .into_iter()
                .map(|slot| tokio::spawn(async move { stop(&mut *slot.lock().await).await }))
                .collect::<Vec<_>>();
            for task in stopping {
                let _ = task.await;
            }
        })
    }
}

/// Outermost directory with a marker inside the enclosing repository; without
/// a repository the nearest one, else the file's directory.
fn project_root(path: &Path, markers: &[&str]) -> PathBuf {
    let parent = path.parent().unwrap_or(path);
    let repository = parent.ancestors().find(|dir| dir.join(".git").exists());
    let marked = |dir: &&Path| markers.iter().any(|marker| dir.join(marker).is_file());
    let root = match repository {
        Some(repository) => parent
            .ancestors()
            .take_while(|dir| dir.starts_with(repository))
            .filter(marked)
            .last()
            .or(Some(repository)),
        None => parent.ancestors().find(marked),
    };
    root.unwrap_or(parent).to_path_buf()
}

/// A bare name is searched in absolute `PATH` entries outside the project, so
/// a repository cannot supply its own server binary.
fn find_program(program: &str, search_path: Option<&OsString>, root: &Path) -> Option<String> {
    if Path::new(program).is_absolute() {
        return is_executable(Path::new(program)).then(|| program.to_string());
    }
    std::env::split_paths(search_path?)
        .filter(|dir| dir.is_absolute() && !dir.starts_with(root))
        .map(|dir| dir.join(program))
        .find(|candidate| is_executable(candidate))
        .map(|candidate| candidate.to_string_lossy().into_owned())
}

fn is_executable(path: &Path) -> bool {
    let Ok(metadata) = path.metadata() else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        metadata.is_file() && metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        metadata.is_file()
    }
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        reason = "test code: a panic is the failure signal"
    )]

    use super::*;

    #[test]
    fn a_program_inside_the_project_or_on_a_relative_path_entry_is_ignored() {
        let root = std::env::current_exe().unwrap();
        let bin = root.parent().unwrap();
        let name = root.file_name().unwrap().to_str().unwrap();
        let path = OsString::from(bin);
        assert!(find_program(name, Some(&path), Path::new("/nonexistent")).is_some());
        assert!(find_program(name, Some(&path), bin).is_none());
        assert!(find_program(name, Some(&OsString::from(".")), bin).is_none());
    }

    #[tokio::test]
    async fn remote_copies_and_missing_binaries_start_nothing() {
        let trust = PathBuf::from("/nonexistent/trusted_projects.json");
        let servers = LanguageServers::new(Handle::current(), ServerSpec::builtin(), None, trust);
        for path in ["/tmp/a.rs", "/tmp/labonair_remote_edits/a.rs"] {
            let lease = servers.acquire(path.into(), Language::Rust).await.unwrap();
            assert!(lease.unwrap().is_none());
        }
        assert!(servers.inner.entries().is_empty());
    }

    #[tokio::test]
    async fn a_corrupt_trust_file_permits_nothing_and_is_kept() {
        let base =
            std::env::temp_dir().join(format!("labonair-trust-corrupt-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        let trust = base.join("trusted_projects.json");
        std::fs::write(&trust, "{ not json").unwrap();
        let servers = LanguageServers::new(
            Handle::current(),
            ServerSpec::builtin(),
            None,
            trust.clone(),
        );

        assert!(!servers.permits(&base.join("a.rs"), Language::Rust));
        assert!(servers.undecided_project(&base).is_none());
        assert!(servers.decide_project(&base, true).is_err());
        let started = servers.acquire(base.join("a.rs"), Language::Rust).await;
        assert!(started.unwrap().is_err());
        assert_eq!(std::fs::read_to_string(&trust).unwrap(), "{ not json");
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn the_most_specific_folder_decides_and_typescript_needs_a_yes() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let base = std::env::temp_dir().join(format!("labonair-trust-{}", std::process::id()));
        let inner = base.join("outer/inner");
        std::fs::create_dir_all(&inner).unwrap();
        let outer = base.join("outer");
        let trust = base.join("data/trusted_projects.json");
        let servers = LanguageServers::new(
            runtime.handle().clone(),
            ServerSpec::builtin(),
            None,
            trust.clone(),
        );
        let permits = |dir: &Path, language| servers.permits(&dir.join("a"), language);

        assert!(permits(&outer, Language::Rust));
        assert!(!permits(&outer, Language::TypeScript));
        servers.set_open_projects(vec![outer.clone()]);
        assert!(!permits(&inner, Language::Rust));

        servers.decide_project(&outer, true).unwrap();
        assert!(permits(&inner, Language::JavaScript));
        servers.decide_project(&inner, false).unwrap();
        assert!(!permits(&inner, Language::Rust));
        assert!(permits(&outer, Language::TypeScript));

        #[cfg(unix)]
        {
            std::fs::write(base.join("loose.rs"), "").unwrap();
            std::os::unix::fs::symlink(base.join("loose.rs"), inner.join("link.rs")).unwrap();
            assert!(!servers.permits(&inner.join("link.rs"), Language::Rust));
        }
        assert!(servers.undecided_project(&inner).is_none());
        std::fs::remove_dir_all(base).unwrap();
    }
}
