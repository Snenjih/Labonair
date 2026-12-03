// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The detached session host: daemon logic as a library (ADR 0009).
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
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::io::AsRawFd;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use labonair_terminal_core::TerminalNotification;
use labonair_terminal_core::{
    resize_wiggle_sizes, scrollback, OutputTap, SessionOptions, SnapshotOptions, TermDimensions,
    TerminalColors, TerminalEmulator, TerminalEvent, TerminalSession,
};
use labonair_util::hash::fnv1a;
use labonair_util::sync::lock;
use tokio::io::{AsyncWriteExt, BufWriter};
use tokio::net::unix::OwnedWriteHalf;
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{watch, Notify};
use tokio::task::JoinSet;

use crate::protocol::{
    clamp_scrollback, control_frame, data_frame, decode_sequenced_input, read_frame, CreateOptions,
    DataKind, DetachReason, ErrorKind, Frame, Hello, HelloAck, Message, SessionEvent, SessionId,
    SessionInfo, SessionStatus, TerminalAttachmentId, WireColors, MAX_SCROLLBACK_LINES, MIN_COMPAT,
    PROTO_VERSION,
};

mod ssh_host;
pub use ssh_host::{HostServices, InstallHost};

/// `sun_path` is 104 bytes on macOS (108 on Linux), including the NUL.
const SUN_PATH_LIMIT: usize = 100;
const DEFAULT_SCROLLBACK_LINES: usize = 5000;
const DEFAULT_COLS: u16 = 80;
const DEFAULT_ROWS: u16 = 24;
const HELLO_TIMEOUT: Duration = Duration::from_secs(5);
const WIGGLE_PAUSE: Duration = Duration::from_millis(30);
const JOBS_POLL: Duration = Duration::from_secs(5);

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

/// Holds the `flock` for the daemon's lifetime (released on drop / exit).
struct InstanceLock(#[allow(dead_code)] std::fs::File);

impl InstanceLock {
    fn acquire(path: &Path) -> Result<Self, ServerError> {
        use std::io::Write;
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .mode(0o600)
            .open(path)?;
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            let error = io::Error::last_os_error();
            return Err(if error.kind() == io::ErrorKind::WouldBlock {
                ServerError::AlreadyRunning
            } else {
                error.into()
            });
        }
        let _ = file.set_len(0);
        let _ = write!(file, "{}", std::process::id());
        Ok(Self(file))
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
        self.state.stop_tx.send_if_modified(|current| {
            let first = current.is_none();
            if first {
                *current = Some(reason);
            }
            first
        });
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

struct QFrame {
    session: SessionId,
    /// Counts against the limit and is dropped on overflow.
    output: bool,
    bytes: Vec<u8>,
}

#[derive(Default)]
struct OutInner {
    frames: VecDeque<QFrame>,
    output_bytes: usize,
    resync: Vec<SessionId>,
    /// When the oldest pending resync was queued.
    resync_since: Option<Instant>,
    closed: bool,
}

/// A pending resync is handed out after at most this long even if the queue
/// never empties (another session keeps streaming). It only replaces the
/// dropped output of its own session, so it cannot reorder other sessions.
const RESYNC_MAX_DELAY: Duration = Duration::from_millis(200);

enum Taken {
    Frames(Vec<QFrame>),
    Resync(Vec<SessionId>),
    Closed,
    Empty,
}

/// Frames waiting for one client. Producers never block: control and snapshot
/// frames are always queued, live output is bounded by `limit`.
struct Outbox {
    inner: Mutex<OutInner>,
    notify: Notify,
    limit: usize,
}

impl Outbox {
    fn new(limit: usize) -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(OutInner::default()),
            notify: Notify::new(),
            limit,
        })
    }

    fn push_control(&self, message: &Message) {
        let Ok(bytes) = control_frame(message) else {
            return;
        };
        self.push(QFrame {
            session: 0,
            output: false,
            bytes,
        });
    }

    /// Queue a snapshot/resync frame unconditionally.
    fn push_data(&self, kind: DataKind, session: SessionId, data: &[u8]) {
        self.push(QFrame {
            session,
            output: false,
            bytes: data_frame(kind, session, data),
        });
    }

    fn push(&self, frame: QFrame) {
        let mut inner = lock(&self.inner);
        if inner.closed {
            return;
        }
        inner.frames.push_back(frame);
        drop(inner);
        self.notify.notify_one();
    }

    /// Queue live output. Returns `false` when the queue is full: the queued
    /// output of `session` has then been discarded and a resync is pending.
    fn push_output(&self, session: SessionId, bytes: &[u8]) -> bool {
        let mut inner = lock(&self.inner);
        if inner.closed {
            return true;
        }
        if inner.output_bytes + bytes.len() > self.limit {
            let mut dropped = 0;
            inner.frames.retain(|frame| {
                let drop_it = frame.output && frame.session == session;
                if drop_it {
                    dropped += frame.bytes.len();
                }
                !drop_it
            });
            inner.output_bytes -= dropped.min(inner.output_bytes);
            if !inner.resync.contains(&session) {
                inner.resync.push(session);
            }
            inner.resync_since.get_or_insert_with(Instant::now);
            drop(inner);
            self.notify.notify_one();
            return false;
        }
        inner.output_bytes += bytes.len();
        inner.frames.push_back(QFrame {
            session,
            output: true,
            bytes: data_frame(DataKind::Output, session, bytes),
        });
        drop(inner);
        self.notify.notify_one();
        true
    }

    /// Next unit of work for the writer. Resyncs are handed out once the
    /// queue is empty (the client has caught up) or after `RESYNC_MAX_DELAY`.
    fn take(&self) -> Taken {
        let mut inner = lock(&self.inner);
        let overdue = inner
            .resync_since
            .is_some_and(|since| since.elapsed() >= RESYNC_MAX_DELAY);
        if !inner.frames.is_empty() && !overdue {
            inner.output_bytes = 0;
            return Taken::Frames(inner.frames.drain(..).collect());
        }
        if !inner.resync.is_empty() {
            inner.resync_since = None;
            return Taken::Resync(std::mem::take(&mut inner.resync));
        }
        if inner.closed {
            Taken::Closed
        } else {
            Taken::Empty
        }
    }

    /// Stop accepting frames; the writer flushes what is queued, then ends.
    fn close(&self) {
        lock(&self.inner).closed = true;
        self.notify.notify_one();
    }
}

async fn writer_loop(write_half: OwnedWriteHalf, outbox: Arc<Outbox>, state: Arc<State>) {
    let mut writer = BufWriter::with_capacity(64 * 1024, write_half);
    loop {
        match outbox.take() {
            Taken::Frames(frames) => {
                for frame in frames {
                    if writer.write_all(&frame.bytes).await.is_err() {
                        outbox.close();
                        return;
                    }
                }
                if writer.flush().await.is_err() {
                    outbox.close();
                    return;
                }
            }
            Taken::Resync(sessions) => {
                for id in sessions {
                    if let Some(session) = state.session(id) {
                        session.resync(&outbox);
                    }
                }
            }
            Taken::Closed => {
                let _ = writer.shutdown().await;
                return;
            }
            Taken::Empty => outbox.notify.notified().await,
        }
    }
}

// ── Session ──────────────────────────────────────────────────────────────────

#[derive(Clone)]
struct AttachmentTarget {
    conn: u64,
    id: TerminalAttachmentId,
    proto_version: u32,
    outbox: Arc<Outbox>,
    overflowed: bool,
    /// Per-session attach order; the lowest remaining one inherits resize control.
    seq: u64,
}

impl AttachmentTarget {
    fn push_control(&self, message: &Message) {
        // Protocol v1 clients cannot decode these new enum variants. The
        // fields added to `Attached` are optional, so that response remains
        // safe for older serde clients.
        if self.proto_version < 2
            && matches!(
                message,
                Message::AttachmentState { .. }
                    | Message::InputAck { .. }
                    | Message::InputRejected { .. }
            )
        {
            return;
        }
        self.outbox.push_control(message);
    }
}

#[derive(Default)]
struct Attachments {
    clients: HashMap<TerminalAttachmentId, AttachmentTarget>,
    /// Highest contiguous input frame accepted for each attachment. Retained
    /// after disconnect so reconnect retries can be deduplicated.
    input_sequences: HashMap<TerminalAttachmentId, u64>,
    resize_controller: Option<TerminalAttachmentId>,
    next_seq: u64,
    /// Detached attachments whose input sequence is still retained, oldest
    /// first. Bounded by `MAX_RETAINED_SEQUENCES`.
    retired: VecDeque<TerminalAttachmentId>,
}

/// ADR 0010 §8: an attachment id is stable across reconnects and the host
/// keeps its input sequence to dedupe retries, so a detached attachment's
/// entry must survive a socket drop. To stop the map growing for the session
/// lifetime, only this many detached entries are kept (oldest evicted).
const MAX_RETAINED_SEQUENCES: usize = 32;

enum Status {
    Running,
    Exited { code: Option<i32>, at: Instant },
}

/// Where a session's bytes come from. Everything else (shadow emulator
/// access, client queue, status) is shared.
enum Source {
    Local {
        term: Mutex<TerminalSession>,
        input: std::sync::mpsc::Sender<Vec<u8>>,
    },
    Ssh(Box<SshSource>),
}

/// Commands for the task that owns the SSH PTY write side.
enum SshCmd {
    Write(Vec<u8>),
    Resize(u16, u16),
}

/// A hosted SSH shell: the shadow emulator is fed by the transport's output
/// sink; input and resizes go through [`SshCmd`] to `SshPtyService`.
struct SshSource {
    emulator: Mutex<TerminalEmulator>,
    events: Mutex<std::sync::mpsc::Receiver<TerminalEvent>>,
    cmd: tokio::sync::mpsc::UnboundedSender<SshCmd>,
    ssh_id: String,
    host_id: String,
    connection: Arc<dyn labonair_ssh::SshConnectionService>,
    /// Humanized reason once the connection is gone.
    lost: Mutex<Option<String>>,
    connected: AtomicBool,
}

struct Session {
    id: SessionId,
    pane_tag: Option<String>,
    label: Option<String>,
    persist_key: String,
    scrollback_lines: usize,
    source: Source,
    attachments: Arc<Mutex<Attachments>>,
    input_order: Mutex<()>,
    status: Mutex<Status>,
    killed: AtomicBool,
    notify: Arc<Notify>,
}

/// Mirror raw output to the attached client's queue. Runs under the emulator
/// lock, on the thread that feeds the emulator: copy and queue, never wait.
fn mirror_output(attachments: &Mutex<Attachments>, id: SessionId, bytes: &[u8]) {
    let mut attachments = lock(attachments);
    for target in attachments.clients.values_mut() {
        if target.overflowed {
            continue;
        }
        if !target.outbox.push_output(id, bytes) {
            target.overflowed = true;
        }
    }
}

/// Persist key of a session created without a pane tag. Wire ids restart at 1
/// with every daemon lifetime, so an id-derived key would let a new lifetime
/// overwrite an older session's persisted scrollback (ADR 0024).
fn untagged_persist_key() -> String {
    uuid::Uuid::new_v4().to_string()
}

impl Session {
    fn snapshot_opts(&self) -> SnapshotOptions {
        SnapshotOptions {
            max_scrollback_lines: self.scrollback_lines,
        }
    }

    fn is_exited(&self) -> bool {
        matches!(*lock(&self.status), Status::Exited { .. })
    }

    fn attached_to(&self, conn: u64) -> bool {
        lock(&self.attachments)
            .clients
            .values()
            .any(|target| target.conn == conn)
    }

    fn attached_count_except(&self, conn: u64) -> usize {
        lock(&self.attachments)
            .clients
            .values()
            .filter(|target| target.conn != conn)
            .count()
    }

    fn send_control(&self, message: &Message) {
        for target in lock(&self.attachments).clients.values() {
            target.push_control(message);
        }
    }

    /// Forward a program notification to the resize-lease holder only, so
    /// several views never raise it twice (ADR 0031).
    fn send_notification(&self, notification: TerminalNotification) {
        let attachments = lock(&self.attachments);
        if let Some(target) = attachments
            .resize_controller
            .and_then(|id| attachments.clients.get(&id))
        {
            target.push_control(&Message::TerminalNotification {
                session: self.id,
                title: notification.title,
                body: notification.body,
            });
        }
    }

    /// Resize the PTY and the shadow emulator, send the snapshot and start the
    /// live stream, all under the emulator lock.
    fn attach(
        self: &Arc<Self>,
        conn: u64,
        outbox: &Arc<Outbox>,
        attachment_id: TerminalAttachmentId,
        proto_version: u32,
        cols: u16,
        rows: u16,
    ) -> Result<(), String> {
        let admission = lock(&self.input_order);
        let requested_dims =
            TermDimensions::new(usize::from(cols.max(1)), usize::from(rows.max(1)));
        self.with_emulator(|emulator, resize_pty| {
            let (count, controller, acknowledged_input_sequence) = {
                let mut attachments = lock(&self.attachments);
                if attachments.resize_controller.is_none() {
                    attachments.resize_controller = Some(attachment_id);
                }
                if attachments.resize_controller == Some(attachment_id) {
                    emulator.resize(requested_dims);
                    resize_pty(requested_dims);
                }
                attachments.retired.retain(|id| *id != attachment_id);
                attachments.next_seq += 1;
                let seq = attachments.next_seq;
                attachments.clients.insert(
                    attachment_id,
                    AttachmentTarget {
                        conn,
                        id: attachment_id,
                        proto_version,
                        outbox: Arc::clone(outbox),
                        overflowed: false,
                        seq,
                    },
                );
                (
                    attachments.clients.len() as u32,
                    attachments.resize_controller,
                    attachments
                        .input_sequences
                        .get(&attachment_id)
                        .copied()
                        .unwrap_or(0),
                )
            };
            let actual_dims = emulator.dimensions();
            let snapshot = emulator.snapshot(&self.snapshot_opts());
            outbox.push_control(&Message::Attached {
                session: self.id,
                cols: u16::try_from(actual_dims.columns).unwrap_or(u16::MAX),
                rows: u16::try_from(actual_dims.screen_lines).unwrap_or(u16::MAX),
                attachment_id: Some(attachment_id),
                attached_count: count,
                resize_controller: controller,
                acknowledged_input_sequence,
            });
            outbox.push_data(DataKind::Snapshot, self.id, &snapshot);
            if let Some(reason) = self.lost_reason() {
                outbox.push_control(&Message::ConnectionLost {
                    session: self.id,
                    reason,
                });
            } else if let Status::Exited { code, .. } = *lock(&self.status) {
                outbox.push_control(&Message::SessionExited {
                    session: self.id,
                    exit_code: code,
                });
            }
            let state = Message::AttachmentState {
                session: self.id,
                attached_count: count,
                resize_controller: controller,
            };
            for target in lock(&self.attachments).clients.values() {
                target.push_control(&state);
            }
        })?;
        drop(admission);
        if lock(&self.attachments).resize_controller == Some(attachment_id) && !self.is_exited() {
            let dims = self.with_emulator(|emulator, _| emulator.dimensions())?;
            self.wiggle(dims);
        }
        Ok(())
    }

    /// SIGWINCH safety net after a snapshot: shrink the PTY (not the
    /// emulator) by one row, then restore the real size a moment later.
    fn wiggle(self: &Arc<Self>, dims: TermDimensions) {
        let (small, _) = resize_wiggle_sizes(dims);
        if self.resize_pty(small).is_err() {
            return;
        }
        let session = Arc::clone(self);
        tokio::spawn(async move {
            tokio::time::sleep(WIGGLE_PAUSE).await;
            // Re-read the size: a Resize may have arrived in the meantime.
            let _ = session.with_emulator(|emulator, resize_pty| {
                resize_pty(emulator.dimensions());
            });
        });
    }

    /// Writer-side recovery after an overflow: a fresh snapshot replaces the
    /// dropped live output and the live stream restarts atomically.
    fn resync(&self, outbox: &Arc<Outbox>) {
        let _ = self.with_emulator(|emulator, _| {
            let mut attachments = lock(&self.attachments);
            let Some(target) = attachments
                .clients
                .values_mut()
                .find(|target| target.overflowed && Arc::ptr_eq(&target.outbox, outbox))
            else {
                return;
            };
            let snapshot = emulator.snapshot(&self.snapshot_opts());
            target
                .outbox
                .push_data(DataKind::Resync, self.id, &snapshot);
            target.overflowed = false;
        });
    }

    fn detach(&self, conn: u64) {
        let _admission = lock(&self.input_order);
        let state = {
            let mut attachments = lock(&self.attachments);
            let original_count = attachments.clients.len();
            let Attachments {
                clients, retired, ..
            } = &mut *attachments;
            clients.retain(|id, target| {
                let keep = target.conn != conn;
                if !keep {
                    retired.push_back(*id);
                }
                keep
            });
            if original_count == attachments.clients.len() {
                return;
            }
            while attachments.retired.len() > MAX_RETAINED_SEQUENCES {
                if let Some(old) = attachments.retired.pop_front() {
                    attachments.input_sequences.remove(&old);
                }
            }
            if attachments
                .resize_controller
                .is_some_and(|id| !attachments.clients.contains_key(&id))
            {
                attachments.resize_controller = attachments
                    .clients
                    .values()
                    .min_by_key(|target| target.seq)
                    .map(|target| target.id);
            }
            Message::AttachmentState {
                session: self.id,
                attached_count: attachments.clients.len() as u32,
                resize_controller: attachments.resize_controller,
            }
        };
        for target in lock(&self.attachments).clients.values() {
            target.push_control(&state);
        }
    }

    fn resize(&self, conn: u64, cols: u16, rows: u16) -> Result<(), String> {
        let _admission = lock(&self.input_order);
        let attachments = lock(&self.attachments);
        let controls_resize = attachments.resize_controller.is_some_and(|id| {
            attachments
                .clients
                .get(&id)
                .is_some_and(|target| target.conn == conn)
        });
        drop(attachments);
        if !controls_resize {
            return Err("this view does not hold terminal resize control".into());
        }
        self.apply_resize(cols, rows)
    }

    fn resize_external(&self, cols: u16, rows: u16) -> Result<(), String> {
        if !lock(&self.attachments).clients.is_empty() {
            return Err("attached terminal views own the shared resize control".into());
        }
        self.apply_resize(cols, rows)
    }

    fn apply_resize(&self, cols: u16, rows: u16) -> Result<(), String> {
        let dims = TermDimensions::new(usize::from(cols.max(1)), usize::from(rows.max(1)));
        self.with_emulator(|emulator, resize_pty| {
            emulator.resize(dims);
            resize_pty(dims);
        })?;
        Ok(())
    }

    fn request_resize_control(&self, conn: u64) -> Result<(), String> {
        let _admission = lock(&self.input_order);
        let state = {
            let mut attachments = lock(&self.attachments);
            let id = attachments
                .clients
                .values()
                .find(|target| target.conn == conn)
                .map(|target| target.id)
                .ok_or_else(|| "client is not attached to this session".to_string())?;
            attachments.resize_controller = Some(id);
            Message::AttachmentState {
                session: self.id,
                attached_count: attachments.clients.len() as u32,
                resize_controller: attachments.resize_controller,
            }
        };
        for target in lock(&self.attachments).clients.values() {
            target.push_control(&state);
        }
        Ok(())
    }

    fn send_legacy_input(&self, conn: u64, data: Vec<u8>) -> Result<(), String> {
        let _admission = lock(&self.input_order);
        if !self.attached_to(conn) {
            return Err("client is not attached to this session".into());
        }
        self.send_input(data)
    }

    fn send_external_input(&self, data: Vec<u8>) -> Result<(), String> {
        let _admission = lock(&self.input_order);
        self.send_input(data)
    }

    fn send_sequenced_input(
        &self,
        conn: u64,
        attachment_id: TerminalAttachmentId,
        sequence: u64,
        data: Vec<u8>,
    ) -> Result<u64, String> {
        let _admission = lock(&self.input_order);
        let mut attachments = lock(&self.attachments);
        if attachments
            .clients
            .get(&attachment_id)
            .is_none_or(|target| target.conn != conn)
        {
            return Err("client is not attached with this input identity".into());
        }
        let last = attachments
            .input_sequences
            .get(&attachment_id)
            .copied()
            .unwrap_or(0);
        if sequence <= last {
            return Ok(last);
        }
        let expected = last.saturating_add(1);
        if sequence != expected {
            return Err(format!("input sequence gap: expected {expected}"));
        }
        self.send_input(data)?;
        attachments.input_sequences.insert(attachment_id, sequence);
        Ok(sequence)
    }

    /// Run `f` under the shadow emulator's lock. `resize_pty` resizes the
    /// byte source (local PTY or SSH channel) without taking any other lock.
    fn with_emulator<R>(
        &self,
        f: impl FnOnce(&mut TerminalEmulator, &dyn Fn(TermDimensions)) -> R,
    ) -> Result<R, String> {
        match &self.source {
            Source::Local { term, .. } => {
                let term = lock(term);
                term.with_emulator(|emulator| {
                    f(emulator, &|dims| {
                        let _ = term.resize_pty(dims);
                    })
                })
            }
            Source::Ssh(ssh) => {
                let mut emulator = ssh.emulator.lock().map_err(|_| "emulator poisoned")?;
                Ok(f(&mut emulator, &|dims| {
                    let _ = ssh.cmd.send(SshCmd::Resize(
                        dims.columns as u16,
                        dims.screen_lines as u16,
                    ));
                }))
            }
        }
    }

    /// Resize only the byte source (not the emulator).
    fn resize_pty(&self, dims: TermDimensions) -> Result<(), String> {
        match &self.source {
            Source::Local { term, .. } => lock(term).resize_pty(dims),
            Source::Ssh(ssh) => ssh
                .cmd
                .send(SshCmd::Resize(
                    dims.columns as u16,
                    dims.screen_lines as u16,
                ))
                .map_err(|e| e.to_string()),
        }
    }

    /// Queue user input for the byte source.
    fn send_input(&self, data: Vec<u8>) -> Result<(), String> {
        match &self.source {
            Source::Local { input, .. } => input.send(data).map_err(|error| error.to_string()),
            Source::Ssh(ssh) => ssh
                .cmd
                .send(SshCmd::Write(data))
                .map_err(|error| error.to_string()),
        }
    }

    /// Why the SSH connection behind this session is gone, if it is.
    fn lost_reason(&self) -> Option<String> {
        match &self.source {
            Source::Ssh(ssh) => lock(&ssh.lost).clone(),
            Source::Local { .. } => None,
        }
    }

    /// SSH output arrived: parse it into the shadow emulator and mirror it to
    /// the attached client, exactly like the local PTY reader does.
    fn feed_ssh(&self, bytes: &[u8]) {
        let Source::Ssh(ssh) = &self.source else {
            return;
        };
        let mut emulator = lock(&ssh.emulator);
        let mut events = emulator.feed(bytes);
        let _ = catch_unwind(AssertUnwindSafe(|| {
            mirror_output(&self.attachments, self.id, bytes)
        }));
        // DA/DSR answers of the shadow emulator go back to the remote shell.
        let replies = emulator.take_pty_output();
        drop(emulator);
        if !replies.is_empty() {
            let _ = ssh.cmd.send(SshCmd::Write(replies));
        }
        // Drained right here: nothing else reads this channel, and a full one
        // would block the emulator (see `send_event`).
        events.extend(lock(&ssh.events).try_iter());
        for event in events {
            if let TerminalEvent::Notification(notification) = event {
                self.send_notification(notification);
            } else if let Some(event) = map_event(event) {
                self.send_control(&Message::Event {
                    session: self.id,
                    event,
                });
            }
        }
    }

    /// The SSH connection is gone: the session becomes `Exited`-like until a
    /// client acks it. Never reconnects.
    fn mark_ssh_lost(&self, reason: String) {
        let Source::Ssh(ssh) = &self.source else {
            return;
        };
        {
            let mut lost = lock(&ssh.lost);
            if lost.is_some() {
                return;
            }
            *lost = Some(reason.clone());
        }
        ssh.connected.store(false, Ordering::SeqCst);
        *lock(&self.status) = Status::Exited {
            code: None,
            at: Instant::now(),
        };
        self.send_control(&Message::ConnectionLost {
            session: self.id,
            reason,
        });
    }

    fn info(&self) -> SessionInfo {
        let (cols, rows, cwd, title) = self
            .with_emulator(|emulator, _| {
                let dims = emulator.dimensions();
                let meta = emulator.metadata();
                (
                    dims.columns as u16,
                    dims.screen_lines as u16,
                    meta.cwd.clone(),
                    meta.title.clone(),
                )
            })
            .unwrap_or((0, 0, None, None));
        let exited = self.is_exited();
        let foreground = match &self.source {
            Source::Local { term, .. } if !exited => {
                lock(term).foreground_process().map(|process| process.name)
            }
            _ => None,
        };
        let (status, exit_code) = match *lock(&self.status) {
            Status::Running => (SessionStatus::Running, None),
            Status::Exited { code, .. } => (SessionStatus::Exited, code),
        };
        let (attached_count, resize_controller) = {
            let attachments = lock(&self.attachments);
            (
                attachments.clients.len() as u32,
                attachments.resize_controller,
            )
        };
        SessionInfo {
            id: self.id,
            pane_tag: self.pane_tag.clone(),
            label: self.label.clone(),
            cwd,
            title,
            status,
            exit_code,
            attached: attached_count > 0,
            attached_count,
            resize_controller,
            cols,
            rows,
            foreground,
            persist_key: self.persist_key.clone(),
        }
    }

    /// Persist the scrollback so a reboot/logout falls back to replay.
    fn persist_scrollback(&self, data_dir: &Path) {
        let ansi = self
            .with_emulator(|emulator, _| emulator.serialize_scrollback(Some(self.scrollback_lines)))
            .unwrap_or_default();
        if let Err(error) = scrollback::save(data_dir, &self.persist_key, &ansi, None) {
            tracing::warn!(session = self.id, %error, "persisting scrollback failed");
        }
    }
}

/// Drop a session off the async threads: `TerminalSession::drop` kills the
/// child and joins the reader.
fn retire(session: Arc<Session>) {
    session.killed.store(true, Ordering::SeqCst);
    session.notify.notify_one();
    if let Source::Ssh(ssh) = &session.source {
        // Closing the connection ends the remote shell; the session and its
        // emulator are dropped with the last reference.
        let connection = Arc::clone(&ssh.connection);
        let ssh_id = labonair_ssh::SshSessionId::new(ssh.ssh_id.clone());
        tokio::spawn(async move {
            let _ = connection.disconnect(ssh_id).await;
        });
        return;
    }
    tokio::task::spawn_blocking(move || {
        let Source::Local { term, .. } = &session.source else {
            return;
        };
        let pid = {
            let term = lock(term);
            term.terminate(); // SIGHUP, like closing a terminal window
            term.shell_pid()
        };
        // Grace period for the shell to hang up, then SIGKILL its group.
        let mut gone = false;
        for _ in 0..40 {
            if lock(term).try_exit_code().is_some() {
                gone = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        if let (false, Some(pid)) = (gone, pid) {
            unsafe {
                libc::kill(-(pid as libc::pid_t), libc::SIGKILL);
                libc::kill(pid as libc::pid_t, libc::SIGKILL);
            }
        }
        drop(session);
    });
}

fn map_event(event: TerminalEvent) -> Option<SessionEvent> {
    Some(match event {
        TerminalEvent::Title(title) => SessionEvent::Title { title: Some(title) },
        TerminalEvent::ResetTitle => SessionEvent::Title { title: None },
        TerminalEvent::Cwd(cwd) => SessionEvent::Cwd { cwd },
        TerminalEvent::PromptStart => SessionEvent::PromptStart,
        TerminalEvent::PromptEnd => SessionEvent::PromptEnd,
        TerminalEvent::CommandStart(command) => SessionEvent::CommandStart { command },
        TerminalEvent::CommandFinished(exit_code) => SessionEvent::CommandFinished { exit_code },
        TerminalEvent::Bell => SessionEvent::Bell,
        _ => return None,
    })
}

/// Max wait for the exit status after PTY EOF: 200 polls x 25 ms = 5 s.
const EXIT_STATUS_POLLS: u32 = 200;

/// Per-session task: drains the emulator's event channel (the reader blocks on
/// a full channel) and turns the end of the PTY into `Exited`.
async fn session_task(state: Arc<State>, session: Arc<Session>) {
    let Source::Local { term, .. } = &session.source else {
        return;
    };
    loop {
        session.notify.notified().await;
        if session.killed.load(Ordering::SeqCst) {
            return;
        }
        let events = lock(term).drain_events();
        let mut exited = false;
        for event in events {
            if matches!(event, TerminalEvent::Exit | TerminalEvent::ChildExit(_)) {
                exited = true;
            } else if let TerminalEvent::Notification(notification) = event {
                session.send_notification(notification);
            } else if let TerminalEvent::ProgramResume(report) = event {
                let result = if report.clear {
                    super::resume_storage::remove_owner(
                        &state.cfg.data_dir,
                        &session.persist_key,
                        report.pid,
                    )
                } else {
                    super::resume_storage::save(&state.cfg.data_dir, &session.persist_key, &report)
                };
                if let Err(error) = result {
                    tracing::warn!(session = session.id, %error, "saving program resume report failed");
                }
                session.send_control(&Message::ProgramResumeUpdate {
                    session: session.id,
                    result: super::protocol::ProgramResumeResult::Accepted { report },
                });
            } else if let TerminalEvent::ProgramResumeRejected { owner_pid } = event {
                if let Some(pid) = owner_pid {
                    if let Err(error) = super::resume_storage::remove_owner(
                        &state.cfg.data_dir,
                        &session.persist_key,
                        pid,
                    ) {
                        tracing::warn!(session = session.id, %error, "removing rejected program resume report failed");
                    }
                }
                session.send_control(&Message::ProgramResumeUpdate {
                    session: session.id,
                    result: super::protocol::ProgramResumeResult::Rejected { owner_pid },
                });
            } else if let Some(event) = map_event(event) {
                session.send_control(&Message::Event {
                    session: session.id,
                    event,
                });
            }
        }
        if !exited {
            continue;
        }
        // EOF can arrive a moment before the child is reapable; wait (async,
        // the runtime is never blocked) for the real status before giving up.
        let mut code = None;
        for _ in 0..EXIT_STATUS_POLLS {
            code = lock(term).try_exit_code();
            if code.is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        *lock(&session.status) = Status::Exited {
            code,
            at: Instant::now(),
        };
        session.send_control(&Message::SessionExited {
            session: session.id,
            exit_code: code,
        });
        state.changed.notify_one();
        return;
    }
}

/// Coalesce queued input and write it on a dedicated thread, so a child that
/// stops reading can only stall its own session.
fn spawn_input_thread(
    writer: Arc<Mutex<Box<dyn std::io::Write + Send>>>,
) -> std::io::Result<std::sync::mpsc::Sender<Vec<u8>>> {
    let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
    std::thread::Builder::new()
        .name("labonair-host-input".into())
        .stack_size(128 * 1024)
        .spawn(move || {
            while let Ok(mut bytes) = rx.recv() {
                while let Ok(more) = rx.try_recv() {
                    bytes.extend_from_slice(&more);
                }
                let mut writer = lock(&writer);
                if writer
                    .write_all(&bytes)
                    .and_then(|()| writer.flush())
                    .is_err()
                {
                    return;
                }
            }
        })?;
    Ok(tx)
}

// ── Server state ─────────────────────────────────────────────────────────────

struct State {
    cfg: ServerConfig,
    paths: HostPaths,
    sessions: Mutex<HashMap<SessionId, Arc<Session>>>,
    next_id: AtomicU64,
    next_conn: AtomicU64,
    conns: AtomicUsize,
    /// Default scrollback for sessions that send none (see `Conn::hello`).
    scrollback_lines: AtomicUsize,
    /// Set once the first `Hello` that carried a scrollback has set the default.
    scrollback_default_set: AtomicBool,
    /// The SSH / SFTP / transfer stack, when the host was configured with one.
    ssh: Option<Arc<ssh_host::SshRuntime>>,
    /// SSH session id (the app's tab id) -> wire id of its hosted session.
    ssh_index: Mutex<HashMap<String, SessionId>>,
    /// Pokes the idle/expiry loop when sessions, clients or jobs change.
    changed: Notify,
    stop_tx: watch::Sender<Option<ExitReason>>,
    /// Set after the final `Detached` frames are queued: connections flush
    /// their outbox and end.
    closing_tx: watch::Sender<bool>,
}

impl State {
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
        session
    }

    /// `true` while a background job (including transfers) keeps us alive.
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
}

// ── Connections ──────────────────────────────────────────────────────────────

struct Conn {
    id: u64,
    state: Arc<State>,
    outbox: Arc<Outbox>,
    compatible: bool,
    proto_version: u32,
    attached: HashSet<SessionId>,
}

impl Conn {
    fn error(
        &self,
        kind: ErrorKind,
        req_id: Option<u64>,
        session: Option<SessionId>,
        message: impl Into<String>,
    ) {
        self.outbox.push_control(&Message::Error {
            req_id,
            session,
            kind,
            message: message.into(),
        });
    }

    fn hello(&mut self, hello: Hello) {
        self.proto_version = hello.proto_version;
        self.compatible = hello.proto_version >= MIN_COMPAT && PROTO_VERSION >= hello.min_compat;
        // Only the first Hello sets the default; later connections must not
        // change what other clients' sessions get (ADR 0024).
        if let Some(lines) = hello.scrollback_lines {
            if !self
                .state
                .scrollback_default_set
                .swap(true, Ordering::SeqCst)
            {
                self.state
                    .scrollback_lines
                    .store(clamp_scrollback(lines), Ordering::SeqCst);
            }
        }
        self.outbox.push_control(&Message::HelloAck(HelloAck {
            proto_version: PROTO_VERSION,
            min_compat: MIN_COMPAT,
            build_id: self.state.cfg.build_id.clone(),
            pid: std::process::id(),
            compatible: self.compatible,
            session_count: lock(&self.state.sessions).len() as u32,
            terminal_notifications: true,
        }));
    }

    fn handle(&mut self, frame: Frame) {
        let outcome = catch_unwind(AssertUnwindSafe(|| match frame {
            Frame::Control(message) => self.handle_message(message),
            Frame::Data {
                kind: DataKind::Input,
                session,
                data,
            } => {
                if !self.compatible {
                    return;
                }
                if let Some(s) = self.state.session(session) {
                    if let Err(message) = s.send_legacy_input(self.id, data) {
                        self.error(ErrorKind::Rejected, None, Some(session), message);
                    }
                }
            }
            Frame::Data {
                kind: DataKind::SequencedInput,
                session,
                data,
            } => {
                if !self.compatible || self.proto_version < 2 {
                    return;
                }
                let Some((attachment_id, sequence, input)) = decode_sequenced_input(&data) else {
                    self.error(
                        ErrorKind::Rejected,
                        None,
                        Some(session),
                        "truncated sequenced input frame",
                    );
                    return;
                };
                let Some(s) = self.state.session(session) else {
                    self.outbox.push_control(&Message::InputRejected {
                        session,
                        attachment_id,
                        sequence,
                        reason: "no such session".into(),
                    });
                    return;
                };
                match s.send_sequenced_input(self.id, attachment_id, sequence, input.to_vec()) {
                    Ok(acknowledged) => self.outbox.push_control(&Message::InputAck {
                        session,
                        attachment_id,
                        sequence: acknowledged,
                    }),
                    Err(reason) => self.outbox.push_control(&Message::InputRejected {
                        session,
                        attachment_id,
                        sequence,
                        reason,
                    }),
                }
            }
            Frame::Data { .. } => {}
        }));
        if outcome.is_err() {
            tracing::error!("panic while handling a client frame");
            self.error(ErrorKind::Unknown, None, None, "internal error");
        }
    }

    fn handle_message(&mut self, message: Message) {
        if !self.compatible
            && !matches!(
                message,
                Message::ListSessions { .. }
                    | Message::ListProgramResumeReports { .. }
                    | Message::ClearProgramResumeReport { .. }
                    | Message::Kill { .. }
                    | Message::Shutdown
            )
        {
            self.error(
                ErrorKind::Rejected,
                None,
                None,
                "incompatible protocol version",
            );
            return;
        }
        match message {
            Message::CreateSession {
                req_id,
                id,
                options,
                colors,
            } => match self.state.create_session(id, options, colors) {
                Ok(session) => self
                    .outbox
                    .push_control(&Message::Created { req_id, session }),
                Err(message) => self.error(ErrorKind::Rejected, Some(req_id), id, message),
            },
            Message::Attach {
                session,
                cols,
                rows,
                attachment_id,
            } => match self.state.session(session) {
                None => self.error(ErrorKind::Gone, None, Some(session), "no such session"),
                Some(s) => match s.attach(
                    self.id,
                    &self.outbox,
                    attachment_id.unwrap_or_else(TerminalAttachmentId::new),
                    self.proto_version,
                    cols,
                    rows,
                ) {
                    Ok(()) => {
                        self.attached.insert(session);
                    }
                    Err(message) => self.error(ErrorKind::Rejected, None, Some(session), message),
                },
            },
            Message::Detach { session } => {
                if let Some(s) = self.state.session(session) {
                    s.detach(self.id);
                }
                self.attached.remove(&session);
            }
            Message::Resize {
                session,
                cols,
                rows,
            } => {
                if let Some(s) = self.state.session(session) {
                    if let Err(message) = s.resize(self.id, cols, rows) {
                        self.error(ErrorKind::Rejected, None, Some(session), message);
                    }
                }
            }
            Message::RequestResizeControl { session } => {
                if let Some(s) = self.state.session(session) {
                    if let Err(message) = s.request_resize_control(self.id) {
                        self.error(ErrorKind::Rejected, None, Some(session), message);
                    }
                }
            }
            Message::Kill { session } => {
                if let Some(s) = self.state.session(session) {
                    if self.proto_version < 2 && s.attached_count_except(self.id) > 0 {
                        s.detach(self.id);
                        self.attached.remove(&session);
                        self.error(
                            ErrorKind::Rejected,
                            None,
                            Some(session),
                            "session remains live because another view is attached",
                        );
                    } else if let Some(s) = self.state.remove_session(session) {
                        retire(s);
                    }
                } else {
                    self.error(ErrorKind::Gone, None, Some(session), "no such session");
                }
            }
            Message::Ack { session } => match self.state.session(session) {
                Some(s) if s.is_exited() => {
                    if let Some(s) = self.state.remove_session(session) {
                        retire(s);
                    }
                }
                Some(_) => self.error(
                    ErrorKind::Rejected,
                    None,
                    Some(session),
                    "session is still running",
                ),
                None => {}
            },
            Message::ListSessions { req_id } => {
                let mut sessions: Vec<_> = lock(&self.state.sessions).values().cloned().collect();
                // SSH connections no pane owns (SFTP browsers, agent-opened
                // tabs) are not terminals to offer for recovery; they are
                // listed by `RpcCall::ListSshSessions`.
                sessions.retain(|s| !matches!(s.source, Source::Ssh(_)) || s.pane_tag.is_some());
                sessions.sort_by_key(|s| s.id);
                self.outbox.push_control(&Message::Sessions {
                    req_id,
                    sessions: sessions.iter().map(|s| s.info()).collect(),
                });
            }
            Message::ListProgramResumeReports { req_id, session } => {
                let reports = match self.state.session(session) {
                    Some(session) if matches!(&session.source, Source::Local { .. }) => {
                        super::resume_storage::load_pane(
                            &self.state.cfg.data_dir,
                            &session.persist_key,
                        )
                        .map(|stored| stored.into_iter().map(|record| record.report).collect())
                    }
                    Some(_) => Err(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        "program resume reports are available only for local PTYs",
                    )),
                    None => Err(io::Error::new(io::ErrorKind::NotFound, "no such session")),
                };
                match reports {
                    Ok(reports) => self
                        .outbox
                        .push_control(&Message::ProgramResumeReports { req_id, reports }),
                    Err(error) => self.error(
                        ErrorKind::Rejected,
                        Some(req_id),
                        Some(session),
                        error.to_string(),
                    ),
                }
            }
            Message::ClearProgramResumeReport {
                req_id,
                session,
                owner_pid,
            } => {
                let result = match self.state.session(session) {
                    Some(session) if matches!(&session.source, Source::Local { .. }) => {
                        super::resume_storage::remove_owner(
                            &self.state.cfg.data_dir,
                            &session.persist_key,
                            owner_pid,
                        )
                    }
                    Some(_) => Err(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        "program resume reports are available only for local PTYs",
                    )),
                    None => Err(io::Error::new(io::ErrorKind::NotFound, "no such session")),
                };
                match result {
                    Ok(()) => self
                        .outbox
                        .push_control(&Message::ProgramResumeCleared { req_id }),
                    Err(error) => self.error(
                        ErrorKind::Rejected,
                        Some(req_id),
                        Some(session),
                        error.to_string(),
                    ),
                }
            }
            Message::Shutdown => {
                ServerHandle {
                    state: Arc::clone(&self.state),
                }
                .stop(ExitReason::Shutdown);
            }
            Message::Rpc { req_id, call } => ssh_host::spawn_rpc(
                &self.state,
                self.id,
                self.proto_version,
                &self.outbox,
                req_id,
                call,
            ),
            Message::Hello(_) => self.error(ErrorKind::Rejected, None, None, "duplicate hello"),
            // Daemon -> client messages and future variants: not ours to act on.
            _ => {}
        }
    }
}

async fn serve_connection(state: Arc<State>, stream: UnixStream) {
    let our_uid = unsafe { libc::getuid() };
    match stream.peer_cred() {
        Ok(cred) if cred.uid() == our_uid => {}
        other => {
            tracing::warn!(?other, "rejecting connection from a different user");
            return;
        }
    }
    let (mut read_half, write_half) = stream.into_split();
    let outbox = Outbox::new(state.cfg.queue_limit);
    let writer = tokio::spawn(writer_loop(
        write_half,
        Arc::clone(&outbox),
        Arc::clone(&state),
    ));
    let mut conn = Conn {
        id: state.next_conn.fetch_add(1, Ordering::SeqCst),
        state: Arc::clone(&state),
        outbox: Arc::clone(&outbox),
        compatible: false,
        proto_version: 0,
        attached: HashSet::new(),
    };
    let mut closing_rx = state.closing_tx.subscribe();

    let first = tokio::time::timeout(HELLO_TIMEOUT, read_frame(&mut read_half)).await;
    if let Ok(Ok(Some(Frame::Control(Message::Hello(hello))))) = first {
        conn.hello(hello);
        loop {
            tokio::select! {
                frame = read_frame(&mut read_half) => match frame {
                    Ok(Some(frame)) => conn.handle(frame),
                    Ok(None) => break,
                    Err(error) => {
                        tracing::debug!(%error, "closing connection");
                        break;
                    }
                },
                _ = wait_closing(&mut closing_rx) => break,
            }
        }
    } else {
        tracing::debug!("connection did not open with a valid hello");
    }

    for id in &conn.attached {
        if let Some(session) = state.session(*id) {
            session.detach(conn.id);
        }
    }
    if let Some(ssh) = &state.ssh {
        ssh.unsubscribe(conn.id);
    }
    outbox.close();
    let _ = writer.await;
}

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
        let (stop_tx, _) = watch::channel(None);
        let (closing_tx, _) = watch::channel(false);
        let state = Arc::new(State {
            scrollback_lines: AtomicUsize::new(cfg.scrollback_lines),
            scrollback_default_set: AtomicBool::new(false),
            ssh,
            ssh_index: Mutex::new(HashMap::new()),
            cfg,
            paths,
            sessions: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(1),
            next_conn: AtomicU64::new(1),
            conns: AtomicUsize::new(0),
            changed: Notify::new(),
            stop_tx,
            closing_tx,
        });
        if let Some(ssh) = &state.ssh {
            ssh.start(Arc::downgrade(&state));
        }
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
                reason = wait_stop(&mut stop_rx) => break reason,
            }
        };

        if reason == ExitReason::Signal {
            let sessions: Vec<_> = lock(&state.sessions).values().cloned().collect();
            for session in sessions {
                session.persist_scrollback(&state.cfg.data_dir);
            }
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
