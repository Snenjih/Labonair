// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Client side of the detached session host (ADR 0006): ONE socket connection
//! per app process, shared by every hosted session.
//!
//! The client is deliberately synchronous and GPUI-free: a reader thread and a
//! writer thread own the socket (idle = both blocked, zero wakeups), callers
//! never wait on the network except for the request/response calls
//! ([`HostClient::create_session`], [`HostClient::list_sessions`]) which are
//! bounded by [`REQUEST_TIMEOUT`]. Input, resize and detach are fire-and-forget
//! frames pushed onto the writer's queue.
//!
//! Output is routed per session to a [`SessionSink`] registered with
//! [`HostClient::register`]; the app wires the sink to a `RemoteFeed`. When the
//! connection drops every sink is told ([`SessionSink::disconnected`]); the
//! sinks stay registered so [`HostClient::reconnect`] can resume them.

use std::collections::{HashMap, VecDeque};
use std::io::{self, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use labonair_util::sync::lock;

use crate::link::{Launcher, Link, Restarts, Timing, Wake};
use crate::protocol::{
    control_frame, read_frame_blocking, sequenced_input_frame, CreateOptions, DataKind,
    DetachReason, ErrorKind, Frame, Hello, HelloAck, Message, ProgramResumeResult, RpcCall,
    RpcValue, SessionEvent, SessionId, SessionInfo, SkewDirection, TerminalAttachmentId,
    WireColors, WireError,
};
use crate::server::HostPaths;
use labonair_layout::tree_intent::TreeIntent;
use labonair_workspace_storage::{
    ChangeBatch, CommittedChange, LeaveOutcome, SpaceId, SpaceSummary, StoredSpace, TabId,
    WorkspaceChange, WorkspaceInstanceId,
};

/// Upper bound for one request/response round trip.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
const HELLO_TIMEOUT: Duration = Duration::from_secs(2);

/// Receives everything the daemon sends for one session. Called on the
/// client's reader thread: implementations must be quick and must not block.
pub trait SessionSink: Send + Sync {
    /// The daemon attached this client; the snapshot follows.
    fn attached(&self, cols: u16, rows: u16);
    /// Emulator state as escape sequences: after [`Self::attached`], or
    /// (`resync`) after the client fell behind and live output was dropped.
    fn snapshot(&self, data: &[u8], resync: bool);
    /// Live PTY output.
    fn output(&self, data: &[u8]);
    /// The child exited; the session stays until acknowledged.
    fn exited(&self, exit_code: Option<i32>);
    /// No usable host is reachable any more; `link` says why.
    fn unavailable(&self, _link: &Link) {}
    /// The daemon stopped sending output to this client.
    fn detached(&self, reason: DetachReason);
    /// The daemon (or this client) refused a request for this session.
    /// Only [`ErrorKind::Gone`] means the session no longer exists; other
    /// kinds leave it alive.
    fn error(&self, kind: ErrorKind, message: &str);
    /// The connection to the daemon was lost.
    fn disconnected(&self);
    /// Semantic event mirrored from the daemon's shadow emulator. The app's
    /// own emulator derives the same from the byte stream, so the default is
    /// to ignore it.
    fn event(&self, _event: SessionEvent) {}
    /// Private report lifecycle update. Implementations must not publish the
    /// accepted command in the public automation event catalog.
    fn program_resume_update(&self, _result: ProgramResumeResult) {}
    /// A program notification forwarded to this view as lease holder.
    fn notification(&self, _title: Option<String>, _body: String) {}
    /// Number of active views and whether this view owns the shared PTY's
    /// resize lease.
    fn attachment_state(&self, _attached_count: u32, _controls_resize: bool) {}
    /// The SSH connection behind a hosted SSH session dropped; `reason` is the
    /// humanized text. The session stays in the daemon until acknowledged.
    fn connection_lost(&self, _reason: &str) {}
    /// The key a restarted host's recreated session carries as `pane_tag`
    /// (ADR 0008). `None`: this session is never restored.
    fn restore_key(&self) -> Option<String> {
        None
    }
    /// The host restarted and recreated this session as `session`; the client
    /// attaches it right after this call.
    fn rebound(&self, _session: SessionId) {}
}

/// Receives the service events (`ssh_connect_log`, `transfer_progress`, ...)
/// of [`Message::BusEvent`]. Called on the reader thread: must not block.
pub type BusSink = Arc<dyn Fn(String, serde_json::Value) + Send + Sync>;

/// Receives [`Message::WorkspaceChanged`] pushes. Called on the reader thread:
/// must not block.
pub type WorkspaceSink = Arc<dyn Fn(SpaceId, ChangeBatch) + Send + Sync>;

/// Receives [`Message::WorkspaceSpacesChanged`] pushes. Called on the reader
/// thread: must not block.
pub type SpacesSink = Arc<dyn Fn(Vec<SpaceSummary>) + Send + Sync>;

/// Answer to one workspace request: the reply message, or the daemon's typed error.
type WorkspaceReply = Result<Message, (ErrorKind, String)>;

type RpcResult = Result<RpcValue, WireError>;

/// Where the answer of an outstanding call goes: an async caller or a
/// blocking one (restore on the UI thread).
enum RpcReply {
    Async(tokio::sync::oneshot::Sender<RpcResult>),
    Blocking(SyncSender<RpcResult>),
}

impl RpcReply {
    fn send(self, result: RpcResult) {
        match self {
            Self::Async(tx) => {
                let _ = tx.send(result);
            }
            Self::Blocking(tx) => {
                let _ = tx.send(result);
            }
        }
    }
}

fn not_connected(error: ClientError) -> WireError {
    WireError {
        code: Some("NotConnected".into()),
        message: error.to_string(),
    }
}

/// What the last handshake said about the daemon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DaemonInfo {
    pub revision: u32,
    pub pid: u32,
    pub build_id: String,
    /// Unix milliseconds.
    pub started_at: u64,
    pub helper_hash: Option<String>,
}

/// Why the open connection only allows recovery requests.
#[derive(Debug, Clone)]
struct Skew {
    sessions: u32,
    build_id: String,
    direction: SkewDirection,
}

#[derive(Debug)]
pub enum ClientError {
    NotConnected,
    Timeout,
    Incompatible {
        sessions: u32,
        build_id: String,
        direction: SkewDirection,
    },
    /// The session ended with an earlier daemon lifetime.
    SessionGone,
    /// The daemon answered with an error.
    Host(String),
    /// A workspace request failed; `kind` says how (conflict, lease lost, ...).
    Workspace {
        kind: ErrorKind,
        message: String,
    },
    Io(io::Error),
}

impl std::fmt::Display for ClientError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotConnected => write!(f, "not connected to the background session host"),
            Self::Timeout => write!(f, "the background session host did not answer in time"),
            Self::Incompatible {
                sessions,
                direction,
                ..
            } => {
                write!(f, "{}", direction.notice(*sessions))?;
                if direction.can_restart() {
                    write!(f, " Restart it to continue.")?;
                }
                Ok(())
            }
            Self::SessionGone => write!(f, "the session no longer exists in the host"),
            Self::Host(message) | Self::Workspace { message, .. } => write!(f, "{message}"),
            Self::Io(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for ClientError {}

impl From<io::Error> for ClientError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

struct Conn {
    tx: Sender<Vec<u8>>,
    stream: UnixStream,
}

struct State {
    conn: Option<Conn>,
    skew: Option<Skew>,
    generation: u64,
    /// The host announced a requested stop on this connection.
    stopping: bool,
    sinks: HashMap<SessionId, Arc<dyn SessionSink>>,
    attachments: HashMap<SessionId, ClientAttachment>,
    creates: HashMap<u64, SyncSender<Result<SessionId, String>>>,
    /// Outstanding [`HostClient::list_sessions`] calls by request id.
    lists: VecDeque<(u64, SyncSender<Vec<SessionInfo>>)>,
    resume_lists: VecDeque<(
        u64,
        SyncSender<Vec<labonair_terminal_core::resume_protocol::ResumeReport>>,
    )>,
    resume_clears: VecDeque<(u64, SyncSender<()>)>,
    cached: Option<(Instant, Vec<SessionInfo>)>,
    /// Outstanding [`HostClient::rpc`] calls. Answers may arrive in any order.
    rpcs: HashMap<u64, RpcReply>,
    bus: Option<BusSink>,
    /// Outstanding workspace requests by request id.
    workspace_calls: HashMap<u64, SyncSender<WorkspaceReply>>,
    workspace_sink: Option<WorkspaceSink>,
    spaces_sink: Option<SpacesSink>,
    /// Re-subscribe to service events after every (re)connect.
    events_wanted: bool,
    /// Protocol version the daemon announced in its handshake (0 = none yet).
    daemon: Option<DaemonInfo>,
}

struct ClientAttachment {
    id: TerminalAttachmentId,
    cols: u16,
    rows: u16,
    active: bool,
    next_sequence: u64,
    acknowledged_sequence: u64,
    pending: VecDeque<(u64, Vec<u8>)>,
    pending_bytes: usize,
}

impl ClientAttachment {
    fn new(cols: u16, rows: u16) -> Self {
        Self {
            id: TerminalAttachmentId::new(),
            cols,
            rows,
            active: true,
            next_sequence: 1,
            acknowledged_sequence: 0,
            pending: VecDeque::new(),
            pending_bytes: 0,
        }
    }

    fn acknowledge(&mut self, sequence: u64) {
        self.acknowledged_sequence = self.acknowledged_sequence.max(sequence);
        while self
            .pending
            .front()
            .is_some_and(|(pending_sequence, _)| *pending_sequence <= sequence)
        {
            if let Some((_, bytes)) = self.pending.pop_front() {
                self.pending_bytes = self.pending_bytes.saturating_sub(bytes.len());
            }
        }
        self.next_sequence = self.next_sequence.max(sequence.saturating_add(1));
    }
}

pub(crate) struct Inner {
    pub(crate) paths: HostPaths,
    pub(crate) data_dir: PathBuf,
    hello: Hello,
    next_req: AtomicU64,
    state: Mutex<State>,
    /// Serializes [`HostClient::reconnect`]: several panes retry at once.
    connecting: Mutex<()>,
    pub(crate) link: tokio::sync::watch::Sender<Link>,
    /// Serializes the link operations (ensure, restart, recovery, ...).
    pub(crate) driving: Mutex<()>,
    /// A crashed host is to be started again.
    pub(crate) wanted: AtomicBool,
    /// [`HostClient::disconnect`] was called: nothing reconnects by itself.
    pub(crate) closed: AtomicBool,
    /// Last connection generation checked for replacement.
    pub(crate) checked: AtomicU64,
    pub(crate) restarts: Mutex<Restarts>,
    /// When the last frame arrived.
    pub(crate) heard: Mutex<Instant>,
    pub(crate) launcher: Mutex<Launcher>,
    on_connect: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    pub(crate) bundled_hash: Mutex<fn() -> Option<String>>,
    timing: Mutex<Timing>,
    pub(crate) wake: Sender<Wake>,
    pub(crate) wake_rx: Mutex<Option<Receiver<Wake>>>,
}

impl Inner {
    pub(crate) fn timing(&self) -> Timing {
        *lock(&self.timing)
    }
}

/// Handle to the daemon connection. Cheap to clone; all clones share one
/// socket.
#[derive(Clone)]
pub struct HostClient {
    pub(crate) inner: Arc<Inner>,
}

impl HostClient {
    /// A client for the daemon of `data_dir`. Does not connect; call
    /// [`Self::reconnect`].
    pub fn new(data_dir: PathBuf, hello: Hello) -> Self {
        let (wake, wake_rx) = mpsc::channel();
        Self {
            inner: Arc::new(Inner {
                paths: HostPaths::new(&data_dir),
                data_dir,
                hello,
                next_req: AtomicU64::new(1),
                connecting: Mutex::new(()),
                link: tokio::sync::watch::channel(Link::Absent).0,
                driving: Mutex::new(()),
                wanted: AtomicBool::new(false),
                closed: AtomicBool::new(false),
                checked: AtomicU64::new(0),
                restarts: Mutex::new(Restarts::new()),
                heard: Mutex::new(Instant::now()),
                launcher: Mutex::new(Arc::new(crate::spawn::launch)),
                on_connect: Mutex::new(None),
                bundled_hash: Mutex::new(crate::spawn::bundled_helper_hash),
                timing: Mutex::new(Timing::default()),
                wake,
                wake_rx: Mutex::new(Some(wake_rx)),
                state: Mutex::new(State {
                    conn: None,
                    skew: None,
                    generation: 0,
                    stopping: false,
                    sinks: HashMap::new(),
                    attachments: HashMap::new(),
                    creates: HashMap::new(),
                    lists: VecDeque::new(),
                    resume_lists: VecDeque::new(),
                    resume_clears: VecDeque::new(),
                    cached: None,
                    rpcs: HashMap::new(),
                    bus: None,
                    workspace_calls: HashMap::new(),
                    workspace_sink: None,
                    spaces_sink: None,
                    events_wanted: false,
                    daemon: None,
                }),
            }),
        }
    }

    pub fn data_dir(&self) -> &std::path::Path {
        &self.inner.data_dir
    }

    /// The daemon of the last handshake (`None` before one).
    pub fn daemon_info(&self) -> Option<DaemonInfo> {
        lock(&self.inner.state).daemon.clone()
    }

    /// Run `hook` after every connection to a compatible host, on the thread
    /// that connected. State that lives on the connection is sent again here.
    pub fn set_on_connect(&self, hook: Arc<dyn Fn() + Send + Sync>) {
        *lock(&self.inner.on_connect) = Some(hook);
    }

    /// Replace how a host process is started (tests, embedding).
    pub fn set_launcher(&self, launcher: Launcher) {
        *lock(&self.inner.launcher) = launcher;
    }

    /// Replace how the hash of the bundled helper is read (tests).
    #[doc(hidden)]
    pub fn set_bundled_hash(&self, read: fn() -> Option<String>) {
        *lock(&self.inner.bundled_hash) = read;
    }

    pub fn set_timing(&self, timing: Timing) {
        *lock(&self.inner.timing) = timing;
    }

    pub(crate) fn generation(&self) -> u64 {
        lock(&self.inner.state).generation
    }

    pub(crate) fn sinks(&self) -> Vec<Arc<dyn SessionSink>> {
        lock(&self.inner.state).sinks.values().cloned().collect()
    }

    pub(crate) fn send_control(&self, message: &Message) {
        let _ = self.send(message);
    }

    /// Drop the socket as a dying host would (tests).
    #[doc(hidden)]
    pub fn sever(&self) {
        if let Some(conn) = lock(&self.inner.state).conn.as_ref() {
            let _ = conn.stream.shutdown(std::net::Shutdown::Both);
        }
    }

    /// Whether a connection exists (a compatible one or an incompatible one).
    pub fn is_connected(&self) -> bool {
        lock(&self.inner.state).conn.is_some()
    }

    /// (Re)open the connection to an already running daemon and say hello.
    /// Registered sinks are kept. A no-op while connected. The bare primitive:
    /// callers want [`Self::ensure`] or [`Self::observe`].
    pub fn reconnect(&self) -> Result<(), ClientError> {
        let _connecting = lock(&self.inner.connecting);
        if self.is_connected() {
            return Ok(());
        }
        let mut stream = UnixStream::connect(&self.inner.paths.socket)?;
        stream.set_read_timeout(Some(HELLO_TIMEOUT))?;
        stream.write_all(
            &control_frame(&Message::Hello(self.inner.hello.clone()))
                .map_err(|e| ClientError::Host(e.to_string()))?,
        )?;
        let ack: HelloAck = match read_frame_blocking(&mut stream) {
            Ok(Some(Frame::Control(Message::HelloAck(ack)))) => ack,
            Ok(_) => return Err(ClientError::Host("unexpected handshake reply".into())),
            Err(error) => return Err(ClientError::Host(error.to_string())),
        };
        stream.set_read_timeout(None)?;

        let reader = stream.try_clone()?;
        let writer = stream.try_clone()?;
        let (tx, rx) = mpsc::channel::<Vec<u8>>();
        let mut gone: Vec<(Arc<dyn SessionSink>, (u16, u16))> = Vec::new();
        self.inner.closed.store(false, Ordering::SeqCst);
        *lock(&self.inner.heard) = Instant::now();
        let (generation, link) = {
            let mut state = lock(&self.inner.state);
            let daemon = DaemonInfo {
                revision: ack.revision,
                pid: ack.pid,
                build_id: ack.build_id.clone(),
                started_at: ack.started_at,
                helper_hash: ack.helper_hash.clone(),
            };
            // Another daemon lifetime: its ids start over, so nothing of the
            // old one may be attached or written to (ADR 0006).
            if state
                .daemon
                .as_ref()
                .is_some_and(|old| (old.pid, old.started_at) != (daemon.pid, daemon.started_at))
            {
                state.cached = None;
                let mut attachments = std::mem::take(&mut state.attachments);
                gone = state
                    .sinks
                    .drain()
                    .map(|(session, sink)| {
                        let size = attachments
                            .remove(&session)
                            .map_or((80, 24), |attachment| (attachment.cols, attachment.rows));
                        (sink, size)
                    })
                    .collect();
            }
            state.daemon = Some(daemon.clone());
            state.generation += 1;
            state.stopping = false;
            let direction = SkewDirection::between(ack.revision, self.inner.hello.revision);
            state.skew = (!ack.compatible).then(|| Skew {
                sessions: ack.session_count,
                build_id: ack.build_id.clone(),
                direction,
            });
            let link = if ack.compatible {
                Link::Connected {
                    host: daemon,
                    generation: state.generation,
                }
            } else {
                Link::Incompatible {
                    host: daemon,
                    sessions: ack.session_count,
                    direction,
                }
            };
            state.conn = Some(Conn { tx, stream });
            (state.generation, link)
        };
        let inner = Arc::clone(&self.inner);
        std::thread::Builder::new()
            .name("labonair-host-read".into())
            .spawn(move || reader_loop(inner, reader, generation))?;
        std::thread::Builder::new()
            .name("labonair-host-write".into())
            .spawn(move || writer_loop(writer, rx))?;
        self.supervise();
        if ack.compatible && lock(&self.inner.state).events_wanted {
            self.send_subscribe();
        }
        if ack.compatible {
            self.resume_attachments();
        }
        self.rebind_restored(gone, ack.compatible);
        self.publish(link);
        let hook = lock(&self.inner.on_connect).clone();
        if let Some(hook) = hook.filter(|_| ack.compatible) {
            hook();
        }
        Ok(())
    }

    /// The old sessions of a host that restarted: a pane whose restore key
    /// names a session the new host recreated attaches to it, every other
    /// session is gone (ADR 0006, ADR 0008).
    fn rebind_restored(&self, old: Vec<(Arc<dyn SessionSink>, (u16, u16))>, compatible: bool) {
        let mut restored = if compatible && old.iter().any(|(sink, _)| sink.restore_key().is_some())
        {
            self.list_sessions().unwrap_or_default()
        } else {
            Vec::new()
        };
        restored.retain(|session| session.restored);
        for (sink, (cols, rows)) in old {
            let found = sink.restore_key().and_then(|key| {
                let index = restored
                    .iter()
                    .position(|session| session.pane_tag.as_deref() == Some(key.as_str()))?;
                Some(restored.swap_remove(index).id)
            });
            let Some(session) = found else {
                sink.error(ErrorKind::Gone, "the background session host was restarted");
                continue;
            };
            sink.rebound(session);
            lock(&self.inner.state)
                .sinks
                .insert(session, Arc::clone(&sink));
            if let Err(error) = self.attach(session, cols, rows) {
                sink.error(ErrorKind::Rejected, &error.to_string());
            }
        }
    }

    fn resume_attachments(&self) {
        let attachments: Vec<_> = lock(&self.inner.state)
            .attachments
            .iter()
            .filter(|(_, attachment)| attachment.active)
            .map(|(session, attachment)| {
                (*session, attachment.id, attachment.cols, attachment.rows)
            })
            .collect();
        for (session, attachment_id, cols, rows) in attachments {
            if let Err(error) = self.send(&Message::Attach {
                session,
                cols,
                rows,
                attachment_id,
            }) {
                if let Some(sink) = sink_for(&self.inner, session) {
                    sink.error(ErrorKind::Rejected, &error.to_string());
                }
            }
        }
    }

    fn send_subscribe(&self) {
        // The answer is not awaited (the replay is the answer); an unmatched
        // `RpcOk` is ignored by the reader.
        let req_id = self.inner.next_req.fetch_add(1, Ordering::Relaxed);
        let _ = self.send(&Message::Rpc {
            req_id,
            call: RpcCall::SubscribeEvents,
        });
    }

    /// Route service events to `sink` and subscribe on the daemon (now, and
    /// again after every reconnect). The daemon replays its current state
    /// first. Without a subscriber every host-key prompt is rejected.
    pub fn subscribe_events(&self, sink: BusSink) {
        let connected = {
            let mut state = lock(&self.inner.state);
            state.bus = Some(sink);
            let already = state.events_wanted;
            state.events_wanted = true;
            !already && state.conn.is_some() && state.skew.is_none()
        };
        if connected {
            self.send_subscribe();
        }
    }

    /// Route [`Message::WorkspaceChanged`] pushes to `sink`.
    pub fn set_workspace_sink(&self, sink: WorkspaceSink) {
        lock(&self.inner.state).workspace_sink = Some(sink);
    }

    /// Route [`Message::WorkspaceSpacesChanged`] pushes to `sink`.
    pub fn set_spaces_sink(&self, sink: SpacesSink) {
        lock(&self.inner.state).spaces_sink = Some(sink);
    }

    fn workspace_call(&self, request: impl FnOnce(u64) -> Message) -> Result<Message, ClientError> {
        self.require_compatible()?;
        let req_id = self.inner.next_req.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::sync_channel(1);
        lock(&self.inner.state).workspace_calls.insert(req_id, tx);
        if let Err(error) = self.send(&request(req_id)) {
            lock(&self.inner.state).workspace_calls.remove(&req_id);
            return Err(error);
        }
        match rx.recv_timeout(REQUEST_TIMEOUT) {
            Ok(Ok(reply)) => Ok(reply),
            Ok(Err((kind, message))) => Err(ClientError::Workspace { kind, message }),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                lock(&self.inner.state).workspace_calls.remove(&req_id);
                Err(ClientError::Timeout)
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(ClientError::NotConnected),
        }
    }

    fn workspace_unexpected() -> ClientError {
        ClientError::Host("unexpected workspace reply".into())
    }

    /// Claim the startup Space; returns it with the lease generation.
    pub fn workspace_claim(
        &self,
        instance_id: WorkspaceInstanceId,
        restore: bool,
    ) -> Result<(StoredSpace, u64), ClientError> {
        match self.workspace_call(|req_id| Message::WorkspaceClaim {
            req_id,
            instance_id,
            restore,
        })? {
            Message::WorkspaceClaimed {
                space, generation, ..
            } => Ok((space, generation)),
            _ => Err(Self::workspace_unexpected()),
        }
    }

    /// Move the held lease to `space_id`.
    pub fn workspace_join(&self, space_id: SpaceId) -> Result<(StoredSpace, u64), ClientError> {
        match self.workspace_call(|req_id| Message::WorkspaceJoin { req_id, space_id })? {
            Message::WorkspaceClaimed {
                space, generation, ..
            } => Ok((space, generation)),
            _ => Err(Self::workspace_unexpected()),
        }
    }

    /// Create an empty Space and move the held lease to it.
    pub fn workspace_create_space(&self) -> Result<(StoredSpace, u64), ClientError> {
        match self.workspace_call(|req_id| Message::WorkspaceCreateSpace { req_id })? {
            Message::WorkspaceClaimed {
                space, generation, ..
            } => Ok((space, generation)),
            _ => Err(Self::workspace_unexpected()),
        }
    }

    pub fn workspace_list_spaces(&self) -> Result<Vec<SpaceSummary>, ClientError> {
        match self.workspace_call(|req_id| Message::WorkspaceListSpaces { req_id })? {
            Message::WorkspaceSpaces { spaces, .. } => Ok(spaces),
            _ => Err(Self::workspace_unexpected()),
        }
    }

    pub fn workspace_reorder_space(
        &self,
        space_id: SpaceId,
        position: u32,
    ) -> Result<Vec<SpaceSummary>, ClientError> {
        match self.workspace_call(|req_id| Message::WorkspaceReorderSpace {
            req_id,
            space_id,
            position,
        })? {
            Message::WorkspaceSpaces { spaces, .. } => Ok(spaces),
            _ => Err(Self::workspace_unexpected()),
        }
    }

    pub fn workspace_apply(
        &self,
        space_id: SpaceId,
        expected_revision: u64,
        change: WorkspaceChange,
    ) -> Result<CommittedChange, ClientError> {
        match self.workspace_call(|req_id| Message::WorkspaceApply {
            req_id,
            space_id,
            expected_revision,
            change,
        })? {
            Message::WorkspaceApplied { committed, .. } => Ok(committed),
            _ => Err(Self::workspace_unexpected()),
        }
    }

    pub fn workspace_move_tab(
        &self,
        source_space: SpaceId,
        expected_source_revision: u64,
        destination_space: SpaceId,
        tab_id: TabId,
        position: u32,
    ) -> Result<(CommittedChange, CommittedChange), ClientError> {
        match self.workspace_call(|req_id| Message::WorkspaceMoveTab {
            req_id,
            source_space,
            expected_source_revision,
            destination_space,
            tab_id,
            position,
        })? {
            Message::WorkspaceMovedTab {
                source,
                destination,
                ..
            } => Ok((source, destination)),
            _ => Err(Self::workspace_unexpected()),
        }
    }

    /// Ask the host to apply a pane-tree intent to `tab_id`.
    pub fn workspace_tree_intent(
        &self,
        space_id: SpaceId,
        tab_id: TabId,
        expected_revision: u64,
        intent: TreeIntent,
    ) -> Result<CommittedChange, ClientError> {
        match self.workspace_call(|req_id| Message::WorkspaceTreeIntent {
            req_id,
            space_id,
            tab_id,
            expected_revision,
            intent,
        })? {
            Message::WorkspaceApplied { committed, .. } => Ok(committed),
            _ => Err(Self::workspace_unexpected()),
        }
    }

    /// Read one Space without joining it (no lease, nothing changes).
    pub fn workspace_read_space(&self, space_id: SpaceId) -> Result<StoredSpace, ClientError> {
        match self.workspace_call(|req_id| Message::WorkspaceReadSpace { req_id, space_id })? {
            Message::WorkspaceClaimed { space, .. } => Ok(space),
            _ => Err(Self::workspace_unexpected()),
        }
    }

    /// Delete a Space this connection does not hold; a Space another window
    /// holds fails with `ErrorKind::WorkspaceSpaceOccupied`.
    pub fn workspace_delete_space(&self, space_id: SpaceId) -> Result<(), ClientError> {
        match self.workspace_call(|req_id| Message::WorkspaceDeleteSpace { req_id, space_id })? {
            Message::WorkspaceLeft { .. } => Ok(()),
            _ => Err(Self::workspace_unexpected()),
        }
    }

    pub fn workspace_leave(&self) -> Result<LeaveOutcome, ClientError> {
        match self.workspace_call(|req_id| Message::WorkspaceLeave { req_id })? {
            Message::WorkspaceLeft { outcome, .. } => Ok(outcome),
            _ => Err(Self::workspace_unexpected()),
        }
    }

    /// Scrollback keys referenced by persisted tabs of every Space, ignoring
    /// the tab `except` (space, tab) when given.
    pub fn workspace_scrollback_keys(
        &self,
        except: Option<(SpaceId, TabId)>,
    ) -> Result<Vec<String>, ClientError> {
        match self.workspace_call(|req_id| Message::WorkspaceScrollbackRefs { req_id, except })? {
            Message::WorkspaceScrollbackKeys { keys, .. } => Ok(keys),
            _ => Err(Self::workspace_unexpected()),
        }
    }

    /// Request/response call into the SSH, SFTP and transfer services. Does
    /// not block the reader: the answer is delivered whenever it arrives, so a
    /// connect waiting minutes for a host-key decision never holds anything up.
    /// A lost connection fails every outstanding call.
    pub async fn rpc(&self, call: RpcCall) -> RpcResult {
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.start_rpc(call, RpcReply::Async(tx))?;
        match rx.await {
            Ok(result) => result,
            Err(_) => Err(not_connected(ClientError::NotConnected)),
        }
    }

    /// The SSH sessions the daemon owns.
    pub fn list_ssh_sessions_blocking(
        &self,
    ) -> Result<Vec<crate::protocol::SshSessionInfo>, String> {
        match self.rpc_blocking(RpcCall::ListSshSessions, Duration::from_secs(5)) {
            Ok(crate::protocol::RpcValue::SshSessions(sessions)) => Ok(sessions),
            Ok(_) => Err("unexpected reply".into()),
            Err(error) => Err(error.message),
        }
    }

    /// [`Self::rpc`] for callers that are not async (session restore on the
    /// UI thread). Bounded by `timeout`.
    pub fn rpc_blocking(&self, call: RpcCall, timeout: Duration) -> RpcResult {
        let (tx, rx) = mpsc::sync_channel(1);
        let req_id = self.start_rpc(call, RpcReply::Blocking(tx))?;
        rx.recv_timeout(timeout).unwrap_or_else(|error| {
            lock(&self.inner.state).rpcs.remove(&req_id);
            Err(not_connected(match error {
                mpsc::RecvTimeoutError::Timeout => ClientError::Timeout,
                mpsc::RecvTimeoutError::Disconnected => ClientError::NotConnected,
            }))
        })
    }

    fn start_rpc(&self, call: RpcCall, reply: RpcReply) -> Result<u64, WireError> {
        self.require_compatible().map_err(not_connected)?;
        let req_id = self.inner.next_req.fetch_add(1, Ordering::Relaxed);
        lock(&self.inner.state).rpcs.insert(req_id, reply);
        if let Err(error) = self.send(&Message::Rpc { req_id, call }) {
            lock(&self.inner.state).rpcs.remove(&req_id);
            return Err(not_connected(error));
        }
        Ok(req_id)
    }

    fn send_raw(&self, frame: Vec<u8>) -> Result<(), ClientError> {
        let state = lock(&self.inner.state);
        let conn = state.conn.as_ref().ok_or(ClientError::NotConnected)?;
        conn.tx.send(frame).map_err(|_| ClientError::NotConnected)
    }

    fn send(&self, message: &Message) -> Result<(), ClientError> {
        let frame = control_frame(message).map_err(|e| ClientError::Host(e.to_string()))?;
        self.send_raw(frame)
    }

    fn require_compatible(&self) -> Result<(), ClientError> {
        let state = lock(&self.inner.state);
        match (&state.conn, &state.skew) {
            (None, _) => Err(ClientError::NotConnected),
            (Some(_), Some(skew)) => Err(ClientError::Incompatible {
                sessions: skew.sessions,
                build_id: skew.build_id.clone(),
                direction: skew.direction,
            }),
            (Some(_), None) => Ok(()),
        }
    }

    /// Spawn a session. The creating client is not attached yet: register a
    /// sink, then call [`Self::attach`].
    pub fn create_session(
        &self,
        options: CreateOptions,
        colors: Option<WireColors>,
    ) -> Result<SessionId, ClientError> {
        self.require_compatible()?;
        let req_id = self.inner.next_req.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::sync_channel(1);
        lock(&self.inner.state).creates.insert(req_id, tx);
        let sent = self.send(&Message::CreateSession {
            req_id,
            id: None,
            options,
            colors,
        });
        if let Err(error) = sent {
            lock(&self.inner.state).creates.remove(&req_id);
            return Err(error);
        }
        match rx.recv_timeout(REQUEST_TIMEOUT) {
            Ok(Ok(id)) => Ok(id),
            Ok(Err(message)) => Err(ClientError::Host(message)),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                lock(&self.inner.state).creates.remove(&req_id);
                Err(ClientError::Timeout)
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(ClientError::NotConnected),
        }
    }

    /// All sessions the daemon knows. Works against an incompatible daemon too
    /// (the app needs the count to offer a restart).
    pub fn list_sessions(&self) -> Result<Vec<SessionInfo>, ClientError> {
        let req_id = self.inner.next_req.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::sync_channel(1);
        lock(&self.inner.state).lists.push_back((req_id, tx));
        // Whatever happens, this call's waiter must not outlive it: a stale
        // one would take the next answer of a v<4 daemon (ADR 0006).
        let forget = |inner: &Inner| lock(&inner.state).lists.retain(|(id, _)| *id != req_id);
        if let Err(error) = self.send(&Message::ListSessions {
            req_id: Some(req_id),
        }) {
            forget(&self.inner);
            return Err(error);
        }
        match rx.recv_timeout(REQUEST_TIMEOUT) {
            Ok(sessions) => Ok(sessions),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                forget(&self.inner);
                Err(ClientError::Timeout)
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(ClientError::NotConnected),
        }
    }

    /// Sensitive OSC 7577 reports owned by one local session. The response is
    /// request-scoped and is never published to the public event bus.
    pub fn list_program_resume_reports(
        &self,
        session: SessionId,
    ) -> Result<Vec<labonair_terminal_core::resume_protocol::ResumeReport>, ClientError> {
        let req_id = self.inner.next_req.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::sync_channel(1);
        lock(&self.inner.state).resume_lists.push_back((req_id, tx));
        let forget = |inner: &Inner| {
            lock(&inner.state)
                .resume_lists
                .retain(|(id, _)| *id != req_id)
        };
        if let Err(error) = self.send(&Message::ListProgramResumeReports { req_id, session }) {
            forget(&self.inner);
            return Err(error);
        }
        match rx.recv_timeout(REQUEST_TIMEOUT) {
            Ok(reports) => Ok(reports),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                forget(&self.inner);
                Err(ClientError::Timeout)
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(ClientError::NotConnected),
        }
    }

    /// Remove one report owned by `owner_pid` in the selected local session.
    pub fn clear_program_resume_report(
        &self,
        session: SessionId,
        owner_pid: u32,
    ) -> Result<(), ClientError> {
        let req_id = self.inner.next_req.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::sync_channel(1);
        lock(&self.inner.state)
            .resume_clears
            .push_back((req_id, tx));
        let forget = |inner: &Inner| {
            lock(&inner.state)
                .resume_clears
                .retain(|(id, _)| *id != req_id)
        };
        if let Err(error) = self.send(&Message::ClearProgramResumeReport {
            req_id,
            session,
            owner_pid,
        }) {
            forget(&self.inner);
            return Err(error);
        }
        match rx.recv_timeout(REQUEST_TIMEOUT) {
            Ok(()) => Ok(()),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                forget(&self.inner);
                Err(ClientError::Timeout)
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(ClientError::NotConnected),
        }
    }

    /// [`Self::list_sessions`] answered from a cache no older than `max_age`;
    /// keeps per-pane polling (foreground process) to one round trip per
    /// interval for the whole app. Falls back to the stale cache on error.
    pub fn list_sessions_cached(&self, max_age: Duration) -> Vec<SessionInfo> {
        if let Some((at, sessions)) = &lock(&self.inner.state).cached {
            if at.elapsed() <= max_age {
                return sessions.clone();
            }
        }
        match self.list_sessions() {
            Ok(sessions) => sessions,
            Err(_) => lock(&self.inner.state)
                .cached
                .as_ref()
                .map(|(_, sessions)| sessions.clone())
                .unwrap_or_default(),
        }
    }

    /// Route daemon output for `session` to `sink`. Register before attaching.
    pub fn register(&self, session: SessionId, sink: Arc<dyn SessionSink>) {
        lock(&self.inner.state).sinks.insert(session, sink);
    }

    pub fn unregister(&self, session: SessionId) {
        let mut state = lock(&self.inner.state);
        state.sinks.remove(&session);
        state.attachments.remove(&session);
    }

    /// Attach without replacing other clients. The daemon answers with
    /// `attached`, a snapshot and then live output on the registered sink.
    pub fn attach(&self, session: SessionId, cols: u16, rows: u16) -> Result<(), ClientError> {
        self.require_compatible()?;
        let attachment_id = {
            let mut state = lock(&self.inner.state);
            let attachment = state
                .attachments
                .entry(session)
                .or_insert_with(|| ClientAttachment::new(cols, rows));
            attachment.cols = cols;
            attachment.rows = rows;
            attachment.active = true;
            attachment.id
        };
        self.send(&Message::Attach {
            session,
            cols,
            rows,
            attachment_id,
        })
    }

    /// [`Self::attach`] for a view that attached before: refused when the
    /// session ended with an earlier daemon lifetime.
    pub fn resume(&self, session: SessionId, cols: u16, rows: u16) -> Result<(), ClientError> {
        self.require_compatible()?;
        if !lock(&self.inner.state).sinks.contains_key(&session) {
            return Err(ClientError::SessionGone);
        }
        self.attach(session, cols, rows)
    }

    /// Stop receiving output; the session keeps running.
    pub fn detach(&self, session: SessionId) {
        if let Some(attachment) = lock(&self.inner.state).attachments.get_mut(&session) {
            attachment.active = false;
        }
        let _ = self.send(&Message::Detach { session });
    }

    /// Queue user input for the session's PTY. Unacknowledged frames remain in
    /// a bounded client buffer and are replayed in order after reconnect.
    pub fn input(&self, session: SessionId, bytes: &[u8]) {
        let frame = {
            let mut state = lock(&self.inner.state);
            let Some(attachment) = state
                .attachments
                .get_mut(&session)
                .filter(|attachment| attachment.active)
            else {
                drop(state);
                if let Some(sink) = sink_for(&self.inner, session) {
                    sink.error(
                        ErrorKind::Rejected,
                        "input was not sent because this view is detached",
                    );
                }
                return;
            };
            if attachment.pending_bytes.saturating_add(bytes.len()) > 1024 * 1024 {
                drop(state);
                if let Some(sink) = sink_for(&self.inner, session) {
                    sink.error(
                        ErrorKind::Rejected,
                        "input queue is full; reconnect before sending more input",
                    );
                }
                return;
            }
            let sequence = attachment.next_sequence;
            let Some(next) = sequence.checked_add(1) else {
                drop(state);
                if let Some(sink) = sink_for(&self.inner, session) {
                    sink.error(
                        ErrorKind::Rejected,
                        "input sequence exhausted; reconnect the terminal session",
                    );
                }
                return;
            };
            attachment.next_sequence = next;
            attachment.pending_bytes += bytes.len();
            attachment.pending.push_back((sequence, bytes.to_vec()));
            sequenced_input_frame(session, attachment.id, sequence, bytes)
        };
        if let Err(error) = self.send_raw(frame) {
            if let Some(sink) = sink_for(&self.inner, session) {
                sink.error(ErrorKind::Rejected, &error.to_string());
            }
        }
    }

    pub fn resize(&self, session: SessionId, cols: u16, rows: u16) {
        let _ = self.send(&Message::Resize {
            session,
            cols,
            rows,
        });
    }

    /// Request the explicit shared PTY resize lease for this view.
    pub fn request_resize_control(&self, session: SessionId) -> Result<(), ClientError> {
        self.require_compatible()?;
        self.send(&Message::RequestResizeControl { session })
    }

    /// Terminate the session and forget it (closing a tab).
    pub fn kill(&self, session: SessionId) {
        let _ = self.send(&Message::Kill { session });
    }

    /// Acknowledge an exited session so the daemon forgets it.
    pub fn ack(&self, session: SessionId) {
        let _ = self.send(&Message::Ack { session });
    }

    /// Kill every session and stop the daemon.
    pub fn shutdown(&self) {
        let _ = self.send(&Message::Shutdown);
    }

    /// Stop the daemon only if it holds nothing ([`Message::ShutdownIfIdle`]).
    pub fn shutdown_if_idle(&self) {
        let _ = self.send(&Message::ShutdownIfIdle);
    }

    /// Close the socket (the daemon detaches our sessions, which keep running).
    pub fn disconnect(&self) {
        self.inner.closed.store(true, Ordering::SeqCst);
        self.drop_connection();
        self.publish(Link::Absent);
    }

    /// Close the socket without telling anyone; the caller publishes why.
    pub(crate) fn drop_connection(&self) {
        let conn = lock(&self.inner.state).conn.take();
        if let Some(conn) = conn {
            let _ = conn.stream.shutdown(std::net::Shutdown::Both);
        }
    }
}

fn writer_loop(mut stream: UnixStream, rx: Receiver<Vec<u8>>) {
    while let Ok(mut buf) = rx.recv() {
        // Coalesce whatever queued up meanwhile into one write.
        while let Ok(more) = rx.try_recv() {
            buf.extend_from_slice(&more);
        }
        if stream
            .write_all(&buf)
            .and_then(|()| stream.flush())
            .is_err()
        {
            break;
        }
    }
    // Wakes the reader so the connection is torn down on either side's failure.
    let _ = stream.shutdown(std::net::Shutdown::Both);
}

fn reader_loop(inner: Arc<Inner>, mut stream: UnixStream, generation: u64) {
    loop {
        match read_frame_blocking(&mut stream) {
            Ok(Some(frame)) => {
                *lock(&inner.heard) = Instant::now();
                dispatch(&inner, frame);
            }
            Ok(None) => break,
            Err(error) => {
                tracing::debug!(%error, "host connection closed");
                break;
            }
        }
    }
    connection_lost(&inner, generation);
}

fn sink_for(inner: &Inner, session: SessionId) -> Option<Arc<dyn SessionSink>> {
    lock(&inner.state).sinks.get(&session).cloned()
}

fn send_inner(inner: &Inner, frame: Vec<u8>) -> Result<(), ClientError> {
    let state = lock(&inner.state);
    let conn = state.conn.as_ref().ok_or(ClientError::NotConnected)?;
    conn.tx.send(frame).map_err(|_| ClientError::NotConnected)
}

#[deny(clippy::wildcard_enum_match_arm)]
fn dispatch(inner: &Inner, frame: Frame) {
    match frame {
        Frame::Data {
            kind,
            session,
            data,
        } => {
            let Some(sink) = sink_for(inner, session) else {
                return;
            };
            match kind {
                DataKind::Output => sink.output(&data),
                DataKind::Snapshot => sink.snapshot(&data, false),
                DataKind::Resync => sink.snapshot(&data, true),
                DataKind::SequencedInput => {}
            }
        }
        Frame::Control(message) => match message {
            Message::Created { req_id, session } => {
                if let Some(tx) = lock(&inner.state).creates.remove(&req_id) {
                    let _ = tx.send(Ok(session));
                }
            }
            Message::Error {
                req_id: Some(req_id),
                kind,
                message,
                ..
            } => {
                let workspace = lock(&inner.state).workspace_calls.remove(&req_id);
                if let Some(tx) = workspace {
                    let _ = tx.send(Err((kind, message)));
                } else if let Some(tx) = lock(&inner.state).creates.remove(&req_id) {
                    let _ = tx.send(Err(message));
                }
            }
            Message::Error {
                session: Some(session),
                kind,
                message,
                ..
            } => {
                if let Some(sink) = sink_for(inner, session) {
                    sink.error(kind, &message);
                }
            }
            Message::Error { message, .. } => {
                tracing::warn!(%message, "background host reported an error");
            }
            reply @ (Message::WorkspaceClaimed { req_id, .. }
            | Message::WorkspaceSpaces { req_id, .. }
            | Message::WorkspaceApplied { req_id, .. }
            | Message::WorkspaceMovedTab { req_id, .. }
            | Message::WorkspaceLeft { req_id, .. }
            | Message::WorkspaceScrollbackKeys { req_id, .. }) => {
                if let Some(tx) = lock(&inner.state).workspace_calls.remove(&req_id) {
                    let _ = tx.send(Ok(reply));
                }
            }
            Message::WorkspaceSpacesChanged { spaces } => {
                let sink = lock(&inner.state).spaces_sink.clone();
                if let Some(sink) = sink {
                    sink(spaces);
                }
            }
            Message::WorkspaceChanged { space_id, batch } => {
                let sink = lock(&inner.state).workspace_sink.clone();
                if let Some(sink) = sink {
                    sink(space_id, batch);
                }
            }
            Message::Sessions { req_id, sessions } => {
                let waiter = {
                    let mut state = lock(&inner.state);
                    state.cached = Some((Instant::now(), sessions.clone()));
                    req_id.and_then(|id| {
                        let i = state.lists.iter().position(|(waiting, _)| *waiting == id)?;
                        state.lists.remove(i)
                    })
                };
                if let Some((_, tx)) = waiter {
                    let _ = tx.send(sessions);
                }
            }
            Message::ProgramResumeReports { req_id, reports } => {
                let waiter = {
                    let mut state = lock(&inner.state);
                    let index = state.resume_lists.iter().position(|(id, _)| *id == req_id);
                    index.and_then(|index| state.resume_lists.remove(index))
                };
                if let Some((_, waiter)) = waiter {
                    let _ = waiter.send(reports);
                }
            }
            Message::ProgramResumeCleared { req_id } => {
                let waiter = {
                    let mut state = lock(&inner.state);
                    let index = state.resume_clears.iter().position(|(id, _)| *id == req_id);
                    index.and_then(|index| state.resume_clears.remove(index))
                };
                if let Some((_, waiter)) = waiter {
                    let _ = waiter.send(());
                }
            }
            Message::Attached {
                session,
                cols,
                rows,
                attachment_id,
                attached_count,
                resize_controller,
                acknowledged_input_sequence,
            } => {
                let (local_attachment, pending) = {
                    let mut state = lock(&inner.state);
                    let Some(attachment) = state.attachments.get_mut(&session) else {
                        return;
                    };
                    if attachment_id != attachment.id {
                        return;
                    }
                    attachment.acknowledge(acknowledged_input_sequence);
                    let pending = attachment
                        .pending
                        .iter()
                        .map(|(sequence, bytes)| (*sequence, bytes.clone()))
                        .collect::<Vec<_>>();
                    (attachment.id, pending)
                };
                if let Some(sink) = sink_for(inner, session) {
                    sink.attached(cols, rows);
                    sink.attachment_state(
                        attached_count,
                        resize_controller == Some(local_attachment),
                    );
                }
                for (sequence, bytes) in pending {
                    let frame = sequenced_input_frame(session, local_attachment, sequence, &bytes);
                    if let Err(error) = send_inner(inner, frame) {
                        if let Some(sink) = sink_for(inner, session) {
                            sink.error(ErrorKind::Rejected, &error.to_string());
                        }
                        break;
                    }
                }
            }
            Message::AttachmentState {
                session,
                attached_count,
                resize_controller,
            } => {
                let controls_resize = lock(&inner.state)
                    .attachments
                    .get(&session)
                    .is_some_and(|attachment| Some(attachment.id) == resize_controller);
                if let Some(sink) = sink_for(inner, session) {
                    sink.attachment_state(attached_count, controls_resize);
                }
            }
            Message::InputAck {
                session,
                attachment_id,
                sequence,
            } => {
                if let Some(attachment) = lock(&inner.state).attachments.get_mut(&session) {
                    if attachment.id == attachment_id {
                        attachment.acknowledge(sequence);
                    }
                }
            }
            Message::InputRejected {
                session,
                attachment_id,
                sequence,
                reason,
            } => {
                let matches_attachment = lock(&inner.state)
                    .attachments
                    .get(&session)
                    .is_some_and(|attachment| attachment.id == attachment_id);
                if matches_attachment {
                    if let Some(sink) = sink_for(inner, session) {
                        sink.error(
                            ErrorKind::Rejected,
                            &format!("input {sequence} was rejected: {reason}"),
                        );
                    }
                }
            }
            Message::TerminalNotification {
                session,
                title,
                body,
            } => {
                if let Some(sink) = sink_for(inner, session) {
                    sink.notification(title, body);
                }
            }
            Message::Event { session, event } => {
                if let Some(sink) = sink_for(inner, session) {
                    sink.event(event);
                }
            }
            Message::ProgramResumeUpdate { session, result } => {
                if let Some(sink) = sink_for(inner, session) {
                    sink.program_resume_update(result);
                }
            }
            Message::RpcOk { req_id, value } => {
                let reply = lock(&inner.state).rpcs.remove(&req_id);
                if let Some(reply) = reply {
                    reply.send(Ok(value));
                }
            }
            Message::RpcErr { req_id, error } => {
                let reply = lock(&inner.state).rpcs.remove(&req_id);
                if let Some(reply) = reply {
                    reply.send(Err(error));
                }
            }
            Message::BusEvent { name, payload } => {
                let sink = lock(&inner.state).bus.clone();
                if let Some(sink) = sink {
                    sink(name, payload);
                }
            }
            Message::ConnectionLost { session, reason } => {
                if let Some(sink) = sink_for(inner, session) {
                    sink.connection_lost(&reason);
                }
            }
            Message::SessionExited { session, exit_code } => {
                if let Some(sink) = sink_for(inner, session) {
                    sink.exited(exit_code);
                }
            }
            Message::Detached { session, reason } => {
                if let Some(sink) = sink_for(inner, session) {
                    sink.detached(reason);
                }
            }
            Message::Stopping => lock(&inner.state).stopping = true,
            Message::Pong => {}
            Message::Ping
            | Message::Hello(_)
            | Message::CreateSession { .. }
            | Message::Attach { .. }
            | Message::Detach { .. }
            | Message::Resize { .. }
            | Message::RequestResizeControl { .. }
            | Message::Kill { .. }
            | Message::ListSessions { .. }
            | Message::ListProgramResumeReports { .. }
            | Message::ClearProgramResumeReport { .. }
            | Message::Ack { .. }
            | Message::Shutdown
            | Message::ShutdownIfIdle
            | Message::HelloAck(_)
            | Message::Rpc { .. }
            | Message::WorkspaceClaim { .. }
            | Message::WorkspaceJoin { .. }
            | Message::WorkspaceCreateSpace { .. }
            | Message::WorkspaceListSpaces { .. }
            | Message::WorkspaceReorderSpace { .. }
            | Message::WorkspaceReadSpace { .. }
            | Message::WorkspaceDeleteSpace { .. }
            | Message::WorkspaceApply { .. }
            | Message::WorkspaceMoveTab { .. }
            | Message::WorkspaceTreeIntent { .. }
            | Message::WorkspaceLeave { .. }
            | Message::WorkspaceScrollbackRefs { .. }
            | Message::Unknown => {}
        },
    }
}

fn connection_lost(inner: &Arc<Inner>, generation: u64) {
    let (sinks, requested, stopping) = {
        let mut state = lock(&inner.state);
        if state.generation != generation {
            return; // a newer connection already replaced this one
        }
        // `disconnect()` took the connection first: that end was requested.
        let requested = state.conn.is_none();
        state.conn = None;
        state.skew = None;
        // Dropping the senders fails every waiting request.
        state.creates.clear();
        state.lists.clear();
        state.rpcs.clear();
        state.workspace_calls.clear();
        (
            state.sinks.values().cloned().collect::<Vec<_>>(),
            requested,
            state.stopping,
        )
    };
    for sink in sinks {
        sink.disconnected();
    }
    if requested {
        return;
    }
    let client = HostClient {
        inner: Arc::clone(inner),
    };
    if stopping {
        client.publish(Link::Absent);
        return;
    }
    client.publish(if inner.wanted.load(Ordering::SeqCst) {
        Link::Starting
    } else {
        Link::Absent
    });
    let _ = inner.wake.send(Wake::Crashed);
}
