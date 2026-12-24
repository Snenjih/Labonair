// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The detached session host: daemon logic as a library (ADR 0006).
//!
//! [`Server::bind`] takes the single-instance lock, listens on a private Unix
//! socket and [`Server::run`] serves clients until the daemon is idle, told to
//! shut down, or stopped by a signal ([`ServerHandle::stop`]). The
//! `labonair-host` binary is a thin wrapper; tests run the same code
//! in-process.
//!
//! ## Threads, locks, data flow
//!
//! Every session owns a PTY, a **shadow emulator** (inside the
//! [`TerminalSession`]) and a reader thread. The reader parses each chunk into
//! the shadow emulator and — still holding the emulator lock — runs the
//! [`OutputTap`](labonair_terminal_core::OutputTap), which copies the raw bytes
//! into the attached client's bounded [`Outbox`]. Because attach (resize +
//! snapshot + start of the live stream) happens under the same emulator lock,
//! snapshot and live bytes never gap or overlap. Lock order is always
//! session -> emulator -> sink -> outbox. The reader never waits on a client:
//! when a client's queue is full the live stream is dropped and a fresh
//! snapshot ([`DataKind::Resync`]) is sent once the client has drained.
//!
//! A session's byte source is either a local PTY or an SSH PTY channel
//! ([`Source`]); both feed the same shadow emulator and client queue, so
//! attach, snapshot, resync, steal and persistence are shared. The SSH side
//! (request/response RPC, events, transfers) lives in [`ssh_host`].

use std::collections::{HashMap, HashSet, VecDeque};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use labonair_layout::snapshot::PaneGroupSnapshot;
use labonair_layout::tree_intent::{apply_intent, TreeIntent, TreeOutcome};
use labonair_terminal_core::TerminalNotification;
use labonair_terminal_core::{
    resize_wiggle_sizes, scrollback, OutputTap, SessionOptions, SnapshotOptions, TermDimensions,
    TerminalColors, TerminalEmulator, TerminalEvent, TerminalSession,
};
use labonair_util::hash::fnv1a;
use labonair_util::sync::lock;
use labonair_workspace_storage::{
    LeaveOutcome, SpaceId, SpaceSummary, StoreError, TabId, WorkspaceChange, WorkspaceInstanceId,
    WorkspaceLease, WorkspaceStorage,
};
use tokio::io::{AsyncWriteExt, BufWriter};
use tokio::net::unix::OwnedWriteHalf;
use tokio::net::{UnixListener, UnixStream};

use crate::instance_lock::InstanceLock;
use crate::limits;
use tokio::sync::{watch, Notify};
use tokio::task::JoinSet;

use crate::protocol::{
    clamp_scrollback, control_frame, data_frame, decode_sequenced_input, read_frame, CreateOptions,
    DataKind, DetachReason, ErrorKind, Frame, Hello, HelloAck, Message, SessionEvent, SessionId,
    SessionInfo, SessionStatus, TerminalAttachmentId, WireColors, API_REVISION,
    MAX_SCROLLBACK_LINES,
};
use crate::session_snapshot;
mod conn;
mod outbox;
mod session;
mod ssh_host;
mod workspace_move_tab;
mod workspace_reorder_space;
use conn::*;
use outbox::*;
use session::*;
pub use ssh_host::{HostServices, InstallHost};

/// `sun_path` is 104 bytes on macOS (108 on Linux), including the NUL.
const SUN_PATH_LIMIT: usize = 100;
const DEFAULT_SCROLLBACK_LINES: usize = 5000;
const DEFAULT_COLS: u16 = 80;
const DEFAULT_ROWS: u16 = 24;
const HELLO_TIMEOUT: Duration = Duration::from_secs(5);
const WIGGLE_PAUSE: Duration = Duration::from_millis(30);
const JOBS_POLL: Duration = Duration::from_secs(5);
/// Changes to the session snapshot are written after this quiet time (ADR 0008).
const SNAPSHOT_DEBOUNCE: Duration = Duration::from_secs(1);
// Lease lifetime is connection-bound; this TTL is effectively unbounded.
const WORKSPACE_LEASE_TTL: Duration = Duration::from_secs(10 * 365 * 24 * 3600);

// ── Paths, lock, errors ──────────────────────────────────────────────────────

/// Where the host keeps its files. All of them live in `<data_dir>/host/`
/// (mode 0700) except a socket whose path would exceed `sun_path`, which falls
/// back to `/tmp/labonair-<uid>/`.
#[derive(Debug, Clone)]
pub struct HostPaths {
    pub dir: PathBuf,
    pub lock: PathBuf,
    pub log: PathBuf,
    pub socket: PathBuf,
}

/// `host.log` is rotated at daemon start once it exceeds this size (B-10).
pub const MAX_LOG_BYTES: u64 = 5 * 1024 * 1024;

/// Rename `log` to `<log>.1` (replacing the previous one) when it is larger
/// than `max_bytes`. Best effort; called once at daemon start.
pub fn rotate_log(log: &Path, max_bytes: u64) {
    if std::fs::metadata(log).is_ok_and(|m| m.len() > max_bytes) {
        let mut rotated = log.as_os_str().to_os_string();
        rotated.push(".1");
        let _ = std::fs::rename(log, rotated);
    }
}

impl HostPaths {
    pub fn new(data_dir: &Path) -> Self {
        let dir = data_dir.join("host");
        let mut socket = dir.join("host.sock");
        if socket.as_os_str().len() > SUN_PATH_LIMIT {
            let uid = unsafe { libc::getuid() };
            socket = PathBuf::from(format!("/tmp/labonair-{uid}")).join(format!(
                "host-{:016x}.sock",
                fnv1a(data_dir.as_os_str().as_bytes())
            ));
        }
        Self {
            lock: dir.join("host.lock"),
            log: dir.join("host.log"),
            dir,
            socket,
        }
    }
}

/// Create `dir` (and parents) with mode 0700 and refuse a directory that
/// belongs to someone else.
pub fn ensure_private_dir(dir: &Path) -> io::Result<()> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    let meta = std::fs::metadata(dir)?;
    if meta.uid() != unsafe { libc::getuid() } {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("{} is not owned by the current user", dir.display()),
        ));
    }
    if meta.mode() & 0o077 != 0 {
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

#[derive(Debug)]
pub enum ServerError {
    /// Another host process holds `host.lock`.
    AlreadyRunning,
    Io(io::Error),
}

impl std::fmt::Display for ServerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::AlreadyRunning => write!(f, "another labonair-host is already running"),
            Self::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for ServerError {}

impl From<io::Error> for ServerError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

// ── Configuration & handle ───────────────────────────────────────────────────

/// Why [`Server::run`] returned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExitReason {
    /// No sessions, jobs or clients for `idle_timeout`.
    Idle,
    /// A client sent [`Message::Shutdown`]; all sessions were killed.
    Shutdown,
    /// SIGTERM/SIGHUP: scrollbacks were persisted for restore-by-replay.
    Signal,
    /// The last client closed and had asked for `tiedToApp` (ADR 0007); all
    /// sessions were killed. With `sessionRestore` on the snapshot and the
    /// scrollbacks are kept like on `Signal` (ADR 0008); otherwise removed.
    AppClosed,
}

pub struct ServerConfig {
    /// Application data directory; the host lives in `<data_dir>/host`,
    /// scrollbacks persist under `<data_dir>/scrollback`.
    pub data_dir: PathBuf,
    /// Self-exit after this long without sessions, jobs and clients.
    pub idle_timeout: Duration,
    /// An exited session is forgotten after this long if nobody acks it.
    pub exited_ttl: Duration,
    /// Per-client bound on queued live output (bytes). Not the total memory
    /// per client: `Outbox::take` hands the whole queue to the writer and
    /// restarts the count, so up to ~2x this is in flight (queued + being written).
    pub queue_limit: usize,
    /// Default scrollback lines (overridden by `Hello`/`CreateOptions`).
    pub scrollback_lines: usize,
    pub build_id: String,
    /// Content hash of the running binary, set by `labonair-host` (ADR 0006).
    pub helper_hash: Option<String>,
    /// `true` while a background job keeps the daemon alive. It is ORed with
    /// the transfer jobs of [`ServerConfig::services`] (queued, running,
    /// paused or awaiting a conflict decision).
    pub jobs_active: Arc<dyn Fn() -> bool + Send + Sync>,
    /// The SSH / SFTP / transfer stack. `None` = those calls are refused (a
    /// terminal-only host).
    pub services: Option<HostServices>,
}

impl ServerConfig {
    pub fn new(data_dir: impl Into<PathBuf>) -> Self {
        Self {
            data_dir: data_dir.into(),
            idle_timeout: Duration::from_secs(60),
            exited_ttl: Duration::from_secs(24 * 3600),
            queue_limit: 2 * 1024 * 1024,
            scrollback_lines: DEFAULT_SCROLLBACK_LINES,
            build_id: env!("CARGO_PKG_VERSION").to_string(),
            helper_hash: None,
            jobs_active: Arc::new(|| false),
            services: None,
        }
    }

    /// Host SSH sessions, SFTP and transfers with `services`.
    pub fn with_services(mut self, services: HostServices) -> Self {
        self.services = Some(services);
        self
    }
}

/// Cloneable remote control for a running [`Server`].
#[derive(Clone)]
pub struct ServerHandle {
    state: Arc<State>,
}

impl ServerHandle {
    /// Ask [`Server::run`] to finish with `reason`. `Signal` persists
    /// scrollbacks first; `Shutdown` just kills everything.
    pub fn stop(&self, reason: ExitReason) {
        self.state.stop(reason);
    }

    pub fn session_count(&self) -> usize {
        lock(&self.state.sessions).len()
    }

    /// Number of retained per-attachment input sequences (leak check).
    #[doc(hidden)]
    pub fn input_sequence_count(&self, session: SessionId) -> Option<usize> {
        let session = self.state.session(session)?;
        let count = lock(&session.attachments).input_sequences.len();
        Some(count)
    }
}

// ── Outbox: bounded per-client frame queue ───────────────────────────────────

// ── Session ──────────────────────────────────────────────────────────────────

// ── Server state ─────────────────────────────────────────────────────────────

struct HeldLease {
    lease: WorkspaceLease,
    restore: bool,
    outbox: Arc<Outbox>,
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

fn workspace_error(error: &StoreError) -> ErrorKind {
    match error {
        StoreError::StaleRevision { .. } => ErrorKind::WorkspaceConflict,
        StoreError::LeaseLost => ErrorKind::WorkspaceLeaseLost,
        StoreError::SpaceNotFound(_) => ErrorKind::WorkspaceSpaceNotFound,
        StoreError::SpaceOccupied(_) => ErrorKind::WorkspaceSpaceOccupied,
        _ => ErrorKind::Rejected,
    }
}

struct State {
    cfg: ServerConfig,
    paths: HostPaths,
    sessions: Mutex<HashMap<SessionId, Arc<Session>>>,
    next_id: AtomicU64,
    next_conn: AtomicU64,
    conns: AtomicUsize,
    /// Connections that sent a `Hello` -> whether they asked for `tiedToApp`.
    clients: Mutex<HashMap<u64, bool>>,
    /// Default scrollback for sessions that send none (see `Conn::hello`).
    scrollback_lines: AtomicUsize,
    /// Set once the first `Hello` that carried a scrollback has set the default.
    scrollback_default_set: AtomicBool,
    /// The SSH / SFTP / transfer stack, when the host was configured with one.
    ssh: Option<Arc<ssh_host::SshRuntime>>,
    /// Workspace Spaces (ADR 0007).
    workspace: WorkspaceStorage,
    /// Connection id -> the Workspace lease it holds. Dropped with the connection.
    workspace_leases: Mutex<HashMap<u64, HeldLease>>,
    /// Catalog last pushed as `WorkspaceSpacesChanged` (only changes are sent).
    workspace_catalog: Mutex<Vec<SpaceSummary>>,
    /// SSH session id (the app's tab id) -> wire id of its hosted session.
    ssh_index: Mutex<HashMap<String, SessionId>>,
    started_at: u64,
    /// The session snapshot changed (ADR 0008); the writer waits for quiet.
    snapshot_dirty: Notify,
    /// `sessionRestore` of the latest workspace claim; restored from the file.
    snapshot_restore: AtomicBool,
    /// A newer build wrote the snapshot: never overwrite or remove it.
    snapshot_frozen: AtomicBool,
    /// Bytes of the last write, to skip identical ones.
    snapshot_last: Mutex<Option<Vec<u8>>>,
    /// Pokes the idle/expiry loop when sessions, clients or jobs change.
    changed: Notify,
    stop_tx: watch::Sender<Option<ExitReason>>,
    /// Set after the final `Detached` frames are queued: connections flush
    /// their outbox and end.
    closing_tx: watch::Sender<bool>,
    /// The stop was requested: clients are told before their socket closes.
    announce_stop: AtomicBool,
}

impl State {
    /// The first reason wins.
    fn stop(&self, reason: ExitReason) {
        self.stop_tx.send_if_modified(|current| {
            let first = current.is_none();
            if first {
                *current = Some(reason);
            }
            first
        });
    }

    fn session(&self, id: SessionId) -> Option<Arc<Session>> {
        lock(&self.sessions).get(&id).cloned()
    }

    /// Scrollback of a new session: its own request, else the daemon default,
    /// clamped to `1..=MAX_SCROLLBACK_LINES`.
    pub(crate) fn session_scrollback(&self, requested: Option<u32>) -> usize {
        requested.map_or_else(
            || {
                self.scrollback_lines
                    .load(Ordering::SeqCst)
                    .clamp(1, MAX_SCROLLBACK_LINES as usize)
            },
            clamp_scrollback,
        )
    }

    fn create_session(
        self: &Arc<Self>,
        id: Option<SessionId>,
        options: CreateOptions,
        colors: Option<WireColors>,
        restored: bool,
    ) -> Result<SessionId, String> {
        let cols = if options.cols == 0 {
            DEFAULT_COLS
        } else {
            options.cols
        };
        let rows = if options.rows == 0 {
            DEFAULT_ROWS
        } else {
            options.rows
        };
        limits::check(cols, rows)?;
        let id = match id {
            Some(id) if lock(&self.sessions).contains_key(&id) => {
                return Err(format!("session {id} already exists"));
            }
            Some(id) => id,
            None => self.next_id.fetch_add(1, Ordering::SeqCst),
        };
        let scrollback_lines = self.session_scrollback(options.scrollback);
        let persist_key = options
            .persist_key
            .clone()
            .unwrap_or_else(untagged_persist_key);
        let colors = colors
            .as_ref()
            .map_or_else(TerminalColors::xterm_default, Into::into);

        let attachments = Arc::new(Mutex::new(Attachments::default()));
        let tap_attachments = Arc::clone(&attachments);
        let tap: OutputTap = Box::new(move |_emulator, bytes| {
            // Runs on the PTY reader thread under the emulator lock: copy and
            // queue, never wait. A panic here must not kill the reader.
            let _ = catch_unwind(AssertUnwindSafe(|| {
                mirror_output(&tap_attachments, id, bytes)
            }));
        });
        let notify = Arc::new(Notify::new());
        let launch = Launch {
            shell: options.shell.clone(),
            args: options.args.clone(),
            blocks: options.blocks,
        };
        let term = TerminalSession::spawn_with_tap(
            colors,
            TermDimensions::new(usize::from(cols), usize::from(rows)),
            SessionOptions {
                shell: options.shell,
                args: options.args,
                working_directory: options.cwd,
                env: options.env,
                clear_env: true,
                blocks: options.blocks,
                startup_command: options.startup_command,
                scrollback: Some(scrollback_lines),
                replay_scrollback: options.replay_scrollback,
                ..SessionOptions::default()
            },
            Arc::clone(&notify),
            Some(tap),
        )?;
        let input = spawn_input_thread(term.writer()).map_err(|e| e.to_string())?;
        let session = Arc::new(Session {
            id,
            pane_tag: options.pane_tag,
            label: options.label,
            persist_key,
            launch: Some(launch),
            restored,
            scrollback_lines,
            source: Source::Local {
                term: Mutex::new(term),
                input,
            },
            attachments,
            input_order: Mutex::new(()),
            status: Mutex::new(Status::Running),
            killed: AtomicBool::new(false),
            notify,
        });
        lock(&self.sessions).insert(id, Arc::clone(&session));
        tokio::spawn(session_task(Arc::clone(self), session));
        self.changed.notify_one();
        self.snapshot_dirty.notify_one();
        Ok(id)
    }

    fn remove_session(&self, id: SessionId) -> Option<Arc<Session>> {
        let session = lock(&self.sessions).remove(&id);
        if let Some(session) = &session {
            if matches!(&session.source, Source::Local { .. }) {
                if let Err(error) =
                    super::resume_storage::remove_pane(&self.cfg.data_dir, &session.persist_key)
                {
                    tracing::warn!(session = id, %error, "clearing program resume reports failed");
                }
            }
        }
        if let Some(Source::Ssh(ssh)) = session.as_ref().map(|s| &s.source) {
            let mut index = lock(&self.ssh_index);
            if index.get(&ssh.ssh_id) == Some(&id) {
                index.remove(&ssh.ssh_id);
            }
            if let Some(runtime) = &self.ssh {
                runtime.forget_session(&ssh.ssh_id);
            }
        }
        self.changed.notify_one();
        self.snapshot_dirty.notify_one();
        session
    }

    /// `true` while a background job (including transfers) keeps us alive.
    /// Nothing a replacement of this daemon would end.
    fn holds_nothing(&self) -> bool {
        lock(&self.sessions).is_empty()
            && !self.jobs_active()
            && !self.ssh.as_ref().is_some_and(|ssh| ssh.has_connections())
    }

    /// Release the lease `conn` holds (connection closed). The Space and its
    /// tabs stay for the next claim.
    fn workspace_release(&self, conn: u64) {
        let Some(held) = lock(&self.workspace_leases).remove(&conn) else {
            return;
        };
        if let Err(error) = self
            .workspace
            .release(&held.lease, unix_now(), held.restore)
        {
            tracing::warn!(%error, "releasing a workspace lease failed");
        }
        self.workspace_broadcast();
    }

    /// Push the Space catalog to every lease holder when it differs from the
    /// last push. Called after each request or disconnect that can change it.
    fn workspace_broadcast(&self) {
        let spaces = match self.workspace.list_spaces(unix_now()) {
            Ok(spaces) => spaces,
            Err(error) => {
                tracing::warn!(%error, "listing Spaces for the catalog push failed");
                return;
            }
        };
        {
            let mut last = lock(&self.workspace_catalog);
            if *last == spaces {
                return;
            }
            last.clone_from(&spaces);
        }
        let push = Message::WorkspaceSpacesChanged { spaces };
        for held in lock(&self.workspace_leases).values() {
            held.outbox.push_control(&push);
        }
    }

    fn jobs_active(&self) -> bool {
        (self.cfg.jobs_active)() || self.ssh.as_ref().is_some_and(|ssh| ssh.jobs_active())
    }

    /// Stop everything: tell attached clients, kill the sessions.
    fn kill_all(&self, reason: DetachReason) {
        lock(&self.ssh_index).clear();
        let sessions: Vec<_> = lock(&self.sessions).drain().map(|(_, s)| s).collect();
        for session in sessions {
            session.send_control(&Message::Detached {
                session: session.id,
                reason,
            });
            retire(session);
        }
    }

    /// The current snapshot (ADR 0008), encoded.
    fn snapshot_bytes(&self) -> Vec<u8> {
        let mut sessions: Vec<_> = lock(&self.sessions).values().cloned().collect();
        sessions.sort_by_key(|s| s.id);
        session_snapshot::encode(&session_snapshot::Snapshot {
            schema: session_snapshot::SCHEMA,
            restore: self.snapshot_restore.load(Ordering::SeqCst),
            sessions: sessions.iter().filter_map(|s| s.snapshot_entry()).collect(),
        })
    }

    /// Write the snapshot unless it is unchanged or belongs to a newer build.
    fn write_snapshot(&self, bytes: Vec<u8>) {
        if self.snapshot_frozen.load(Ordering::SeqCst) {
            return;
        }
        let mut last = lock(&self.snapshot_last);
        if last.as_deref() == Some(bytes.as_slice()) {
            return;
        }
        match session_snapshot::write(&self.paths.dir, &bytes) {
            Ok(()) => *last = Some(bytes),
            Err(error) => tracing::warn!(%error, "writing the session snapshot failed"),
        }
    }

    /// Nothing is to be restored: `Shutdown` and idle exits.
    fn remove_snapshot(&self) {
        if self.snapshot_frozen.load(Ordering::SeqCst) {
            return;
        }
        let mut last = lock(&self.snapshot_last);
        match session_snapshot::remove(&self.paths.dir) {
            Ok(()) => *last = None,
            Err(error) => tracing::warn!(%error, "removing the session snapshot failed"),
        }
    }

    /// Recreate the sessions of the snapshot a previous host left (ADR 0008).
    fn restore_sessions(self: &Arc<Self>) {
        let bytes = match session_snapshot::read(&self.paths.dir) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => return,
            Err(error) => {
                tracing::warn!(%error, "reading the session snapshot failed");
                return;
            }
        };
        match session_snapshot::decode(&bytes) {
            session_snapshot::Loaded::Absent => {}
            session_snapshot::Loaded::Newer(schema) => {
                tracing::warn!(
                    schema,
                    "the session snapshot is from a newer build; leaving it"
                );
                self.snapshot_frozen.store(true, Ordering::SeqCst);
            }
            session_snapshot::Loaded::Snapshot(snapshot) => {
                self.snapshot_restore
                    .store(snapshot.restore, Ordering::SeqCst);
                if !snapshot.restore {
                    return;
                }
                for entry in snapshot.sessions {
                    self.restore_session(entry);
                }
            }
        }
    }

    fn restore_session(self: &Arc<Self>, entry: session_snapshot::Entry) {
        let home = std::env::var("HOME").ok();
        let options = |shell: Option<String>, args: Vec<String>| CreateOptions {
            shell,
            args,
            cwd: session_snapshot::restore_cwd(entry.cwd.as_deref(), home.as_deref()),
            env: session_snapshot::restore_env(std::env::vars()),
            cols: entry.cols,
            rows: entry.rows,
            pane_tag: Some(entry.key.clone()),
            label: entry.label.clone(),
            scrollback: Some(entry.scrollback_lines),
            blocks: entry.blocks,
            persist_key: Some(entry.key.clone()),
            replay_scrollback: scrollback::load(&self.cfg.data_dir, &entry.key, None),
            ..CreateOptions::default()
        };
        let created = self
            .create_session(None, options(entry.shell.clone(), entry.args.clone()), None, true)
            .or_else(|error| {
                if entry.shell.is_none() {
                    return Err(error);
                }
                tracing::warn!(%error, "restoring with the saved shell failed; using the login shell");
                self.create_session(None, options(None, Vec::new()), None, true)
            });
        if let Err(error) = created {
            tracing::warn!(%error, "restoring a session failed");
        }
    }
}

// ── Connections ──────────────────────────────────────────────────────────────

// ── Server ───────────────────────────────────────────────────────────────────

// `wait_for` (unlike `changed`) also sees a value set before we subscribed.
async fn wait_stop(rx: &mut watch::Receiver<Option<ExitReason>>) -> ExitReason {
    rx.wait_for(Option::is_some)
        .await
        .map_or(ExitReason::Shutdown, |reason| {
            reason.unwrap_or(ExitReason::Shutdown)
        })
}

async fn wait_closing(rx: &mut watch::Receiver<bool>) {
    let _ = rx.wait_for(|closing| *closing).await;
}

/// A bound, locked, not-yet-running host.
pub struct Server {
    state: Arc<State>,
    listener: UnixListener,
    _lock: InstanceLock,
}

impl Server {
    /// Take the single-instance lock, clean a stale socket and listen. Must be
    /// called inside a tokio runtime.
    pub fn bind(mut cfg: ServerConfig) -> Result<Self, ServerError> {
        let paths = HostPaths::new(&cfg.data_dir);
        let ssh = cfg
            .services
            .take()
            .map(|services| Arc::new(ssh_host::SshRuntime::new(services)));
        ensure_private_dir(&paths.dir)?;
        let lock = InstanceLock::acquire(&paths.lock)?;
        // We hold the lock, so any socket file left behind is stale.
        if let Some(parent) = paths.socket.parent() {
            ensure_private_dir(parent)?;
        }
        match std::fs::remove_file(&paths.socket) {
            Ok(()) => tracing::info!("removed stale socket"),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        let listener = UnixListener::bind(&paths.socket)?;
        std::fs::set_permissions(&paths.socket, std::fs::Permissions::from_mode(0o600))?;
        let workspace = WorkspaceStorage::open(paths.dir.join("workspace.db"))
            .map_err(|e| ServerError::Io(io::Error::other(e.to_string())))?;
        let (stop_tx, _) = watch::channel(None);
        let (closing_tx, _) = watch::channel(false);
        let state = Arc::new(State {
            scrollback_lines: AtomicUsize::new(cfg.scrollback_lines),
            scrollback_default_set: AtomicBool::new(false),
            ssh,
            workspace,
            workspace_leases: Mutex::new(HashMap::new()),
            workspace_catalog: Mutex::new(Vec::new()),
            ssh_index: Mutex::new(HashMap::new()),
            started_at: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX)),
            snapshot_dirty: Notify::new(),
            snapshot_restore: AtomicBool::new(true),
            snapshot_frozen: AtomicBool::new(false),
            snapshot_last: Mutex::new(None),
            cfg,
            paths,
            sessions: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(1),
            next_conn: AtomicU64::new(1),
            conns: AtomicUsize::new(0),
            clients: Mutex::new(HashMap::new()),
            changed: Notify::new(),
            stop_tx,
            closing_tx,
            announce_stop: AtomicBool::new(false),
        });
        if let Some(ssh) = &state.ssh {
            ssh.start(Arc::downgrade(&state));
        }
        state.restore_sessions();
        Ok(Self {
            state,
            listener,
            _lock: lock,
        })
    }

    pub fn paths(&self) -> &HostPaths {
        &self.state.paths
    }

    pub fn handle(&self) -> ServerHandle {
        ServerHandle {
            state: Arc::clone(&self.state),
        }
    }

    /// Serve until idle, shut down or signalled.
    pub async fn run(self) -> ExitReason {
        let state = Arc::clone(&self.state);
        let mut connections = JoinSet::new();
        let mut stop_rx = state.stop_tx.subscribe();
        let idle = idle_loop(Arc::clone(&state));
        tokio::pin!(idle);
        // Part of this future, so dropping `run` stops the writer too.
        let snapshots = snapshot_loop(Arc::clone(&state));
        tokio::pin!(snapshots);
        let reason = loop {
            tokio::select! {
                accepted = self.listener.accept() => match accepted {
                    Ok((stream, _)) => {
                        state.conns.fetch_add(1, Ordering::SeqCst);
                        let conn_state = Arc::clone(&state);
                        connections.spawn(async move {
                            serve_connection(Arc::clone(&conn_state), stream).await;
                            conn_state.conns.fetch_sub(1, Ordering::SeqCst);
                            conn_state.changed.notify_one();
                        });
                    }
                    Err(error) => {
                        tracing::warn!(%error, "accept failed");
                        tokio::time::sleep(Duration::from_millis(50)).await;
                    }
                },
                _ = &mut idle => break ExitReason::Idle,
                reason = &mut snapshots => break reason,
                reason = wait_stop(&mut stop_rx) => break reason,
            }
        };

        let keeps_sessions = reason == ExitReason::Signal
            || (reason == ExitReason::AppClosed && state.snapshot_restore.load(Ordering::SeqCst));
        if keeps_sessions {
            let sessions: Vec<_> = lock(&state.sessions).values().cloned().collect();
            for session in sessions {
                session.persist_scrollback(&state.cfg.data_dir);
            }
            // Logout, reboot, a plain `kill` or a tied-to-app quit with session
            // restore on: the sessions come back (ADR 0008).
            state.write_snapshot(state.snapshot_bytes());
        } else {
            state.remove_snapshot();
        }
        state.kill_all(DetachReason::Shutdown);
        // Connections see the stop flag, flush their queues and end.
        state.closing_tx.send_replace(true);
        let _ = tokio::time::timeout(Duration::from_secs(2), async {
            while connections.join_next().await.is_some() {}
        })
        .await;
        let _ = std::fs::remove_file(&state.paths.socket);
        reason
    }
}

/// Writes the session snapshot a quiet second after each change (ADR 0008).
/// Never resolves.
async fn snapshot_loop(state: Arc<State>) -> ExitReason {
    loop {
        state.snapshot_dirty.notified().await;
        tokio::time::sleep(SNAPSHOT_DEBOUNCE).await;
        let bytes = state.snapshot_bytes();
        let writer = Arc::clone(&state);
        // The write syncs to disk: keep it off the runtime thread.
        let _ = tokio::task::spawn_blocking(move || writer.write_snapshot(bytes)).await;
    }
}

/// Resolves when the daemon has been idle for `idle_timeout`; also forgets
/// exited sessions nobody acked within `exited_ttl`. Event driven: it sleeps
/// until the nearest deadline or the next state change, never polls (except
/// while the `jobs_active` hook reports work).
async fn idle_loop(state: Arc<State>) {
    let mut idle_since: Option<Instant> = None;
    loop {
        let now = Instant::now();
        let mut deadline: Option<Instant> = None;
        let mut soonest = |candidate: Instant| {
            deadline = Some(deadline.map_or(candidate, |d| d.min(candidate)));
        };

        let expired: Vec<_> = lock(&state.sessions)
            .values()
            .filter_map(|s| match *lock(&s.status) {
                Status::Exited { at, .. } => Some((s.id, at + state.cfg.exited_ttl)),
                Status::Running => None,
            })
            .collect();
        for (id, expiry) in expired {
            if expiry <= now {
                if let Some(session) = state.remove_session(id) {
                    retire(session);
                }
            } else {
                soonest(expiry);
            }
        }

        let jobs = state.jobs_active();
        let busy =
            !lock(&state.sessions).is_empty() || state.conns.load(Ordering::SeqCst) > 0 || jobs;
        if busy {
            idle_since = None;
            if jobs {
                soonest(now + JOBS_POLL.min(state.cfg.idle_timeout));
            }
        } else {
            let since = *idle_since.get_or_insert(now);
            let exit_at = since + state.cfg.idle_timeout;
            if now >= exit_at {
                return;
            }
            soonest(exit_at);
        }

        match deadline {
            Some(deadline) => {
                tokio::select! {
                    _ = tokio::time::sleep_until(deadline.into()) => {}
                    _ = state.changed.notified() => {}
                }
            }
            None => state.changed.notified().await,
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn rotate_log_moves_only_oversized_logs_replacing_the_old_rotation() {
        let dir = std::env::temp_dir().join(format!("labonair-log-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("host.log");
        let rotated = dir.join("host.log.1");
        std::fs::write(&log, b"small").unwrap();
        super::rotate_log(&log, 10);
        assert!(log.exists() && !rotated.exists());
        std::fs::write(&rotated, b"older").unwrap();
        std::fs::write(&log, b"this is over ten bytes").unwrap();
        super::rotate_log(&log, 10);
        assert!(!log.exists());
        assert_eq!(std::fs::read(&rotated).unwrap(), b"this is over ten bytes");
        let _ = std::fs::remove_dir_all(&dir);
    }

    use super::*;

    /// B-06: a client whose queue never drains (session Y keeps streaming)
    /// must still receive the pending resync of session X.
    #[test]
    fn resync_is_delivered_while_another_session_keeps_streaming() {
        let outbox = Outbox::new(100);
        assert!(outbox.push_output(1, &[0; 60]));
        assert!(!outbox.push_output(1, &[0; 60])); // X overflows
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            outbox.push_output(2, b"y"); // Y never lets the queue go empty
            match outbox.take() {
                Taken::Resync(sessions) => {
                    assert_eq!(sessions, [1]);
                    return;
                }
                Taken::Frames(_) => std::thread::sleep(Duration::from_millis(10)),
                _ => {}
            }
            assert!(Instant::now() < deadline, "resync starved");
        }
    }
}
