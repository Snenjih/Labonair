// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The one hosted-pane implementation shared by [`DaemonHost`](crate::DaemonHost)
//! (local PTY in the daemon) and [`SshHostedHost`](crate::SshHostedHost) (SSH
//! session in the daemon): the pane-side state, the daemon -> pane
//! [`SessionSink`] and the registry -> daemon [`HostedControl`]. Only the
//! way requests reach the daemon differs; that is [`PaneTransport`].
//!
//! Resize lease (ADR 0006): a view that does not hold the lease scales locally
//! and does not send resizes; when it gains the lease it pushes its current
//! size once.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use labonair_terminal_core::TerminalNotification;
use labonair_terminal_host::client::ClientError;
use labonair_terminal_host::client::SessionSink;
use labonair_terminal_host::link::Link;
use labonair_terminal_host::protocol::{DetachReason, ErrorKind, ProgramResumeResult};
use labonair_util::sync::lock;
use tokio::sync::Notify;

use crate::host::{HostedAttachmentStatus, HostedControl, HostedLink, HostedSession};
use crate::session::{ForegroundProcess, RemoteFeed, RemoteSession};
use crate::{EmulatorConfig, TermDimensions, TerminalColors};

/// How long the foreground job of a hosted pane may be stale before a
/// background refresh is started.
const FOREGROUND_TTL: Duration = Duration::from_secs(3);

/// Cache of a hosted pane's foreground job. Reads never wait on the
/// daemon: they return the cached name and say when to refresh it in the
/// background.
#[derive(Default)]
pub(crate) struct ForegroundCache {
    name: Option<String>,
    at: Option<Instant>,
    refreshing: bool,
}

impl ForegroundCache {
    /// The cached name, and whether the caller must start a refresh now
    /// (stale and none in flight).
    pub(crate) fn read(&mut self, now: Instant, ttl: Duration) -> (Option<String>, bool) {
        let stale = self.at.is_none_or(|at| now.duration_since(at) >= ttl);
        let start = stale && !self.refreshing;
        self.refreshing |= start;
        (self.name.clone(), start)
    }

    pub(crate) fn store(&mut self, name: Option<String>, now: Instant) {
        self.name = name;
        self.at = Some(now);
        self.refreshing = false;
    }
}

/// How a hosted pane reaches its daemon session.
pub(crate) trait PaneTransport: Send + Sync + 'static {
    /// The daemon's id for the session (0 when not known yet).
    fn wire_id(&self) -> u64;
    fn input(&self, bytes: &[u8]);
    fn resize(&self, cols: u16, rows: u16);
    /// Connect to a running daemon if needed (never starting one) and attach at
    /// `dims`. Blocks.
    fn reattach(&self, dims: (u16, u16)) -> Result<(), ClientError>;
    fn request_resize_control(&self) -> Result<(), String>;
    /// Stop routing to this pane and leave the session running.
    fn detach(&self);
    /// End the session (`exited`: it already ended, only acknowledge it).
    fn kill(&self, exited: bool);
    /// Whether [`Self::foreground_name`] is meaningful.
    fn tracks_foreground(&self) -> bool {
        false
    }
    /// The foreground job other than the shell. May block on the daemon.
    fn foreground_name(&self) -> Option<String> {
        None
    }
    /// The key a restarted host's recreated session carries (ADR 0008).
    fn restore_key(&self) -> Option<String> {
        None
    }
    /// The host recreated the session under a new id.
    fn rebind(&self, _wire_id: u64) {}
}

/// What a pane did before its daemon session was ready for it.
#[derive(Default)]
pub(crate) struct Pending {
    pub(crate) input: Vec<u8>,
    pub(crate) size: Option<(u16, u16)>,
    /// The view left meanwhile.
    pub(crate) left: Option<Left>,
}

#[derive(Clone, Copy)]
pub(crate) enum Left {
    Detached,
    Killed { exited: bool },
}

/// Record on a not yet ready session; `false` once it is ready.
pub(crate) fn defer(pending: &Mutex<Option<Pending>>, record: impl FnOnce(&mut Pending)) -> bool {
    lock(pending).as_mut().map(record).is_some()
}

/// State shared between the pane (registry slot) and the daemon reader.
pub(crate) struct Shared<T: PaneTransport> {
    pub(crate) transport: T,
    pub(crate) feed: RemoteFeed,
    link: Mutex<HostedLink>,
    /// Size the pane wants right now.
    dims: Mutex<(u16, u16)>,
    /// Size the daemon attached us at (what the snapshot was rendered for).
    attach_dims: Mutex<(u16, u16)>,
    foreground: Mutex<ForegroundCache>,
    attached_count: AtomicU32,
    controls_resize: AtomicBool,
    /// The first `attachment_state` arrived; until then the view counts as
    /// the resize controller (the attach itself carried its size).
    state_known: AtomicBool,
    exited: AtomicBool,
    /// Killed, detached or gone: nothing more to tell the daemon.
    finished: AtomicBool,
    notices: Mutex<Notices>,
}

#[derive(Default)]
struct Notices {
    seen: HashSet<String>,
    pending: Vec<String>,
}

impl<T: PaneTransport> Shared<T> {
    fn set_link(&self, link: HostedLink) {
        *lock(&self.link) = link;
        self.feed.notify_changed();
    }

    fn link(&self) -> HostedLink {
        lock(&self.link).clone()
    }

    /// Set `link` only while still reconnecting: the daemon's own answer
    /// (attached, gone) wins over the link owner's.
    fn advance(&self, link: HostedLink) -> bool {
        {
            let mut current = lock(&self.link);
            if *current != HostedLink::Reconnecting {
                return false;
            }
            *current = link;
        }
        self.feed.notify_changed();
        true
    }

    /// Ask the link owner to connect to a running host again and attach this
    /// pane; what it finds becomes the link state. Never starts a host.
    fn reattach_now(self: &Arc<Self>) {
        if self.finished.load(Ordering::SeqCst) {
            return;
        }
        self.set_link(HostedLink::Reconnecting);
        let shared = Arc::clone(self);
        let spawned = std::thread::Builder::new()
            .name("labonair-host-reattach".into())
            .spawn(move || {
                let dims = *lock(&shared.dims);
                match shared.transport.reattach(dims) {
                    Ok(()) => {}
                    Err(ClientError::SessionGone) => {
                        shared.advance(HostedLink::SessionLost);
                    }
                    Err(ClientError::Incompatible {
                        sessions,
                        build_id,
                        direction,
                    }) => {
                        shared.advance(HostedLink::Incompatible {
                            host_build: build_id,
                            sessions,
                            direction,
                        });
                    }
                    Err(ClientError::NotConnected | ClientError::Io(_)) => {
                        shared.advance(HostedLink::HostStopped);
                    }
                    Err(error) => {
                        tracing::debug!(%error, "reattach failed");
                        shared.advance(HostedLink::Detached);
                    }
                }
            });
        if spawned.is_err() {
            self.set_link(HostedLink::Detached);
        }
    }

    /// Mark the pane as finished without telling the daemon (failed attach).
    pub(crate) fn finish(&self) {
        self.finished.store(true, Ordering::SeqCst);
    }

    /// The session could not be created: say why and show the pane as ended.
    pub(crate) fn fail(&self, error: &str) {
        self.finish();
        self.exited.store(true, Ordering::SeqCst);
        self.feed.feed_hosted(
            format!("\r\n\x1b[31mThe terminal could not be started: {error}\x1b[0m\r\n").as_bytes(),
            false,
        );
        self.feed.mark_exited(-1);
    }

    /// The pane resized: always remember the size; only the lease holder
    /// tells the host.
    fn resize(&self, cols: u16, rows: u16) {
        *lock(&self.dims) = (cols, rows);
        if self.finished.load(Ordering::SeqCst) {
            return;
        }
        if !self.state_known.load(Ordering::SeqCst) || self.controls_resize.load(Ordering::SeqCst) {
            self.transport.resize(cols, rows);
        }
    }

    /// Surface a refused request once per distinct message.
    fn notice(&self, message: &str) {
        {
            let mut notices = lock(&self.notices);
            if !notices.seen.insert(message.to_string()) {
                return;
            }
            notices.pending.push(message.to_string());
        }
        self.feed.notify_changed();
    }
}

/// A freshly built pane: the render session, and the shared state to hand to
/// the daemon connection ([`Self::sink`]) and the registry ([`Self::session`]).
pub(crate) struct Pane<T: PaneTransport, R = RemoteSession> {
    pub(crate) remote: R,
    pub(crate) shared: Arc<Shared<T>>,
}

impl<T: PaneTransport> Pane<T> {
    pub(crate) fn new(
        transport: T,
        colors: TerminalColors,
        dimensions: TermDimensions,
        grid: (u16, u16),
        config: EmulatorConfig,
        event_notify: Arc<Notify>,
    ) -> Self {
        // The writer / resizer closures need the shared state, which needs
        // the feed that `RemoteSession` returns: tie the knot with a
        // late-bound cell.
        let late: Arc<Mutex<Option<Arc<Shared<T>>>>> = Arc::new(Mutex::new(None));
        let writer = {
            let late = Arc::clone(&late);
            Arc::new(move |bytes: Vec<u8>| {
                if let Some(shared) = lock(&late)
                    .as_ref()
                    .filter(|shared| !shared.finished.load(Ordering::SeqCst))
                {
                    shared.transport.input(&bytes);
                }
            })
        };
        let resizer = {
            let late = Arc::clone(&late);
            Arc::new(move |cols: u16, rows: u16| {
                if let Some(shared) = lock(&late).as_ref() {
                    shared.resize(cols, rows);
                }
            })
        };
        let (remote, feed) = RemoteSession::new_with_config(
            colors,
            dimensions,
            writer,
            resizer,
            event_notify,
            config,
        );
        let shared = Arc::new(Shared {
            transport,
            feed,
            link: Mutex::new(HostedLink::Live),
            dims: Mutex::new(grid),
            attach_dims: Mutex::new(grid),
            foreground: Mutex::new(ForegroundCache::default()),
            attached_count: AtomicU32::new(0),
            controls_resize: AtomicBool::new(false),
            state_known: AtomicBool::new(false),
            exited: AtomicBool::new(false),
            finished: AtomicBool::new(false),
            notices: Mutex::new(Notices::default()),
        });
        *lock(&late) = Some(Arc::clone(&shared));
        Self { remote, shared }
    }

    /// Registry -> daemon.
    pub(crate) fn session(self) -> HostedSession {
        HostedSession::new(self.remote, Arc::new(Control(self.shared)))
    }
}

impl<T: PaneTransport, R> Pane<T, R> {
    /// Daemon -> pane.
    pub(crate) fn sink(&self) -> Arc<dyn SessionSink> {
        Arc::new(Sink(Arc::clone(&self.shared)))
    }
}

struct Sink<T: PaneTransport>(Arc<Shared<T>>);

impl<T: PaneTransport> SessionSink for Sink<T> {
    fn attached(&self, cols: u16, rows: u16) {
        *lock(&self.0.attach_dims) = (cols, rows);
        self.0
            .feed
            .resize_emulator(TermDimensions::new(cols.into(), rows.into()));
        self.0.set_link(HostedLink::Live);
    }

    fn attachment_state(&self, attached_count: u32, controls_resize: bool) {
        let shared = &self.0;
        shared
            .attached_count
            .store(attached_count, Ordering::SeqCst);
        let known = shared.state_known.swap(true, Ordering::SeqCst);
        let was = shared
            .controls_resize
            .swap(controls_resize, Ordering::SeqCst);
        if controls_resize && known && !was {
            // The host does not apply a new controller's size on its own.
            let (cols, rows) = *lock(&shared.dims);
            shared.transport.resize(cols, rows);
        }
        shared.feed.notify_changed();
    }

    fn snapshot(&self, data: &[u8], resync: bool) {
        // History, not activity: no prompt/command events, no bell.
        self.0.feed.feed_hosted(data, true);
        if !resync {
            // The pane was resized while the attach was in flight; only the
            // local grid is behind.
            let want = *lock(&self.0.dims);
            if want != *lock(&self.0.attach_dims) {
                self.0
                    .feed
                    .resize_emulator(TermDimensions::new(want.0.into(), want.1.into()));
            }
        }
    }

    fn output(&self, data: &[u8]) {
        self.0.feed.feed_hosted(data, false);
    }

    fn notification(&self, title: Option<String>, body: String) {
        if let Some(n) = TerminalNotification::new(title.as_deref(), &body) {
            self.0.feed.post_notification(n);
        }
    }

    fn program_resume_update(&self, result: ProgramResumeResult) {
        match result {
            ProgramResumeResult::Accepted { report } => {
                self.0.feed.post_program_resume_update(Ok(report));
            }
            ProgramResumeResult::Rejected { owner_pid } => {
                self.0.feed.post_program_resume_update(Err(owner_pid));
            }
        }
    }

    fn exited(&self, exit_code: Option<i32>) {
        self.0.exited.store(true, Ordering::SeqCst);
        // -1: exit status unavailable, must not read as success.
        self.0.feed.mark_exited(exit_code.unwrap_or(-1));
    }

    fn detached(&self, reason: DetachReason) {
        if reason == DetachReason::Shutdown {
            self.0.set_link(HostedLink::HostStopped);
        }
    }

    fn error(&self, kind: ErrorKind, message: &str) {
        if kind == ErrorKind::Gone {
            // The daemon no longer knows the session (e.g. it was restarted).
            // Its id must not be used again: a new daemon reuses ids.
            self.0.finished.store(true, Ordering::SeqCst);
            if !self.0.exited.swap(true, Ordering::SeqCst) {
                self.0.set_link(HostedLink::SessionLost);
                self.0.feed.mark_disconnected();
            }
        } else {
            // Refused request, the session is alive: tell the user, once.
            tracing::warn!(?kind, %message, "terminal host rejected a request");
            self.0.notice(message);
        }
    }

    fn restore_key(&self) -> Option<String> {
        self.0.transport.restore_key()
    }

    fn rebound(&self, session: u64) {
        let shared = &self.0;
        shared.transport.rebind(session);
        // The new session is attached afresh: its first state is the first one.
        shared.state_known.store(false, Ordering::SeqCst);
        shared.controls_resize.store(false, Ordering::SeqCst);
        shared.set_link(HostedLink::Reconnecting);
    }

    fn disconnected(&self) {
        // A host that announced its shutdown took the session with it.
        if self.0.link() != HostedLink::HostStopped && !self.0.finished.load(Ordering::SeqCst) {
            self.0.set_link(HostedLink::Reconnecting);
        }
    }

    fn unavailable(&self, link: &Link) {
        if self.0.finished.load(Ordering::SeqCst) {
            return;
        }
        self.0.set_link(match link {
            Link::Incompatible {
                host,
                sessions,
                direction,
            } => HostedLink::Incompatible {
                host_build: host.build_id.clone(),
                sessions: *sessions,
                direction: *direction,
            },
            Link::Unresponsive { .. } => HostedLink::Detached,
            Link::Absent | Link::Failed(_) | Link::Starting | Link::Connected { .. } => {
                HostedLink::HostStopped
            }
        });
    }

    fn connection_lost(&self, reason: &str) {
        // The pane's existing "connection lost" state, with the cause.
        self.0.feed.feed_hosted(
            format!("\r\n\x1b[31mConnection lost: {reason}\x1b[0m\r\n").as_bytes(),
            false,
        );
        self.0.set_link(HostedLink::SshLost {
            reason: reason.to_string(),
        });
        self.0.feed.mark_disconnected();
    }
}

struct Control<T: PaneTransport>(Arc<Shared<T>>);

impl<T: PaneTransport> HostedControl for Control<T> {
    fn host_session_id(&self) -> u64 {
        self.0.transport.wire_id()
    }

    fn link(&self) -> HostedLink {
        self.0.link()
    }

    fn restore_key(&self) -> Option<String> {
        self.0.transport.restore_key()
    }

    fn attachment_status(&self) -> Option<HostedAttachmentStatus> {
        Some(HostedAttachmentStatus {
            attached_count: self.0.attached_count.load(Ordering::SeqCst),
            controls_resize: self.0.controls_resize.load(Ordering::SeqCst),
        })
    }

    fn request_resize_control(&self) -> Result<(), String> {
        self.0.transport.request_resize_control()
    }

    fn take_notices(&self) -> Vec<String> {
        std::mem::take(&mut lock(&self.0.notices).pending)
    }

    fn reattach(&self) -> Result<(), String> {
        if self.0.finished.load(Ordering::SeqCst) {
            return Err("the session no longer exists".into());
        }
        self.0.reattach_now();
        Ok(())
    }

    fn foreground(&self) -> Option<ForegroundProcess> {
        let shared = &self.0;
        if !shared.transport.tracks_foreground()
            || shared.exited.load(Ordering::SeqCst)
            || self.link() != HostedLink::Live
        {
            return None;
        }
        let (name, refresh) = lock(&shared.foreground).read(Instant::now(), FOREGROUND_TTL);
        if refresh {
            // A hung daemon must not stall the UI: ask on a thread and
            // keep answering from the cache meanwhile.
            let worker = Arc::clone(shared);
            let spawned = std::thread::Builder::new()
                .name("labonair-host-foreground".into())
                .spawn(move || {
                    let name = worker.transport.foreground_name();
                    lock(&worker.foreground).store(name, Instant::now());
                });
            if spawned.is_err() {
                lock(&shared.foreground).store(name.clone(), Instant::now());
            }
        }
        name.map(|name| ForegroundProcess { name, pid: 0 })
    }

    fn kill(&self) {
        if !self.0.finished.swap(true, Ordering::SeqCst) {
            self.0.transport.kill(self.0.exited.load(Ordering::SeqCst));
        }
    }

    fn detach(&self) {
        if !self.0.finished.swap(true, Ordering::SeqCst) {
            // An exited session nobody else views has nothing left to resume:
            // the last view leaving acknowledges it (ADR 0008).
            let exited = self.0.exited.load(Ordering::SeqCst);
            if exited && self.0.attached_count.load(Ordering::SeqCst) <= 1 {
                self.0.transport.kill(true);
            } else {
                self.0.transport.detach();
            }
        }
    }
}

impl<T: PaneTransport> Drop for Control<T> {
    /// Dropping a handle without closing the tab (app quit) only detaches.
    fn drop(&mut self) {
        self.detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use labonair_terminal_core::TerminalEvent;

    fn notification_count(pane: &Pane<Arc<Fake>>) -> usize {
        pane.remote
            .drain_events()
            .iter()
            .filter(|e| matches!(e, TerminalEvent::Notification(_)))
            .count()
    }

    #[test]
    fn the_host_forwards_notifications_not_the_byte_stream() {
        let (_, pane) = pane();
        let sink = pane.sink();
        sink.output(b"\x1b]9;live\x07");
        assert_eq!(notification_count(&pane), 0);
        sink.notification(None, "live".into());
        assert_eq!(notification_count(&pane), 1);
    }

    #[derive(Default)]
    struct Fake {
        unreachable: AtomicBool,
        resizes: Mutex<Vec<(u16, u16)>>,
        /// `detach` / `kill(exited)` calls, in order.
        calls: Mutex<Vec<&'static str>>,
        rebinds: Mutex<Vec<u64>>,
    }

    impl PaneTransport for Arc<Fake> {
        fn wire_id(&self) -> u64 {
            7
        }
        fn input(&self, _: &[u8]) {}
        fn resize(&self, cols: u16, rows: u16) {
            lock(&self.resizes).push((cols, rows));
        }
        fn reattach(&self, _: (u16, u16)) -> Result<(), ClientError> {
            if self.unreachable.load(Ordering::SeqCst) {
                return Err(ClientError::NotConnected);
            }
            lock(&self.calls).push("reattach");
            Ok(())
        }
        fn request_resize_control(&self) -> Result<(), String> {
            Ok(())
        }
        fn detach(&self) {
            lock(&self.calls).push("detach");
        }
        fn kill(&self, exited: bool) {
            lock(&self.calls).push(if exited { "ack" } else { "kill" });
        }
        fn restore_key(&self) -> Option<String> {
            Some("pane-key".into())
        }
        fn rebind(&self, wire_id: u64) {
            lock(&self.rebinds).push(wire_id);
        }
    }

    fn pane() -> (Arc<Fake>, Pane<Arc<Fake>>) {
        let fake = Arc::new(Fake::default());
        let pane = Pane::new(
            Arc::clone(&fake),
            TerminalColors::xterm_default(),
            TermDimensions::new(80, 24),
            (80, 24),
            EmulatorConfig::default(),
            Arc::new(Notify::new()),
        );
        (fake, pane)
    }

    fn resize(pane: &mut Pane<Arc<Fake>>, cols: u16, rows: u16) {
        pane.remote
            .resize(TermDimensions::new(cols.into(), rows.into()))
            .unwrap();
    }

    fn wait_for(pane: &Pane<Arc<Fake>>, wanted: HostedLink) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while pane.shared.link() != wanted {
            assert!(Instant::now() < deadline, "link: {:?}", pane.shared.link());
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_dropped_link_is_live_again_only_once_the_host_attached() {
        let (fake, pane) = pane();
        let sink = pane.sink();
        sink.disconnected();
        assert_eq!(pane.shared.link(), HostedLink::Reconnecting);
        assert!(
            lock(&fake.calls).is_empty(),
            "the link owner reconnects, not the pane"
        );
        sink.attached(80, 24);
        assert_eq!(pane.shared.link(), HostedLink::Live);
    }

    #[test]
    fn a_session_the_restarted_host_restored_is_attached_instead_of_lost() {
        let (fake, pane) = pane();
        let sink = pane.sink();
        pane.shared.set_link(HostedLink::HostStopped);
        assert_eq!(sink.restore_key().as_deref(), Some("pane-key"));
        sink.rebound(3);
        assert_eq!(*lock(&fake.rebinds), [3]);
        assert_eq!(pane.shared.link(), HostedLink::Reconnecting);
        sink.attached(80, 24);
        assert_eq!(pane.shared.link(), HostedLink::Live);
    }

    #[test]
    fn what_the_link_owner_reports_becomes_the_pane_state() {
        let (_, pane) = pane();
        let sink = pane.sink();
        sink.unavailable(&Link::Absent);
        assert_eq!(pane.shared.link(), HostedLink::HostStopped);
        sink.unavailable(&Link::Unresponsive { pid: 9 });
        assert_eq!(pane.shared.link(), HostedLink::Detached);
        sink.unavailable(&Link::Failed("x".into()));
        assert_eq!(pane.shared.link(), HostedLink::HostStopped);
    }

    #[test]
    fn a_pane_without_a_reachable_host_ends_in_host_stopped() {
        let (fake, pane) = pane();
        fake.unreachable.store(true, Ordering::SeqCst);
        pane.shared.set_link(HostedLink::Detached);
        Control(Arc::clone(&pane.shared)).reattach().unwrap();
        wait_for(&pane, HostedLink::HostStopped);
    }

    #[test]
    fn a_gone_session_is_never_addressed_again() {
        let (fake, mut pane) = pane();
        pane.sink().error(ErrorKind::Gone, "gone");
        assert_eq!(pane.shared.link(), HostedLink::SessionLost);
        resize(&mut pane, 100, 40);
        let control = Control(Arc::clone(&pane.shared));
        assert!(control.reattach().is_err());
        control.kill();
        assert!(lock(&fake.calls).is_empty() && lock(&fake.resizes).is_empty());
    }

    #[test]
    fn unknown_exit_status_is_not_reported_as_success() {
        let (_, pane) = pane();
        let sink = pane.sink();
        sink.exited(None);
        sink.exited(Some(7));
        let codes: Vec<i32> = pane
            .remote
            .drain_events()
            .into_iter()
            .filter_map(|e| match e {
                TerminalEvent::ChildExit(code) => Some(code),
                _ => None,
            })
            .collect();
        assert_eq!(codes, [-1, 7]);
    }

    #[test]
    fn detach_acknowledges_an_exited_session_only_when_it_is_the_last_view() {
        let calls = |attached: Option<u32>, exited: bool| {
            let (fake, pane) = pane();
            let sink = pane.sink();
            if let Some(n) = attached {
                sink.attachment_state(n, true);
            }
            if exited {
                sink.exited(Some(0));
            }
            Control(Arc::clone(&pane.shared)).detach();
            let calls = lock(&fake.calls).clone();
            calls
        };
        assert_eq!(calls(Some(1), true), ["ack"]);
        assert_eq!(calls(None, true), ["ack"]);
        assert_eq!(calls(Some(2), true), ["detach"]);
        assert_eq!(calls(Some(1), false), ["detach"]);
    }

    #[test]
    fn rejected_errors_notify_once_and_only_gone_kills() {
        let (_, pane) = pane();
        let sink = pane.sink();
        sink.error(ErrorKind::Rejected, "not the controller");
        sink.error(ErrorKind::Unknown, "not the controller");
        sink.error(ErrorKind::Rejected, "queue full");
        assert!(!pane.shared.exited.load(Ordering::SeqCst));
        let control = Control(Arc::clone(&pane.shared));
        assert_eq!(control.take_notices(), ["not the controller", "queue full"]);
        assert!(control.take_notices().is_empty());
        sink.error(ErrorKind::Gone, "no such session");
        assert!(pane.shared.exited.load(Ordering::SeqCst));
        std::mem::forget(control); // keep Drop from detaching a fake
    }

    #[test]
    fn non_controller_resizes_locally_without_telling_the_host() {
        let (fake, mut pane) = pane();
        let sink = pane.sink();
        // Before the first state the view counts as controller.
        resize(&mut pane, 90, 30);
        assert_eq!(*lock(&fake.resizes), [(90, 30)]);
        sink.attachment_state(2, false);
        resize(&mut pane, 100, 40);
        assert_eq!(*lock(&fake.resizes), [(90, 30)]);
        assert_eq!(*lock(&pane.shared.dims), (100, 40));
    }

    #[test]
    fn gaining_the_lease_sends_the_current_size() {
        let (fake, mut pane) = pane();
        let sink = pane.sink();
        sink.attachment_state(2, false);
        resize(&mut pane, 100, 40);
        sink.attachment_state(2, true);
        assert_eq!(*lock(&fake.resizes), [(100, 40)]);
        // Staying controller does not resend; a first state alone does not send.
        sink.attachment_state(2, true);
        assert_eq!(lock(&fake.resizes).len(), 1);
        let (fake, pane) = self::pane();
        pane.sink().attachment_state(1, true);
        assert!(lock(&fake.resizes).is_empty());
    }

    #[test]
    fn attachment_status_is_exposed_for_any_transport() {
        let (_, pane) = pane();
        pane.sink().attachment_state(3, false);
        let session = pane.session();
        assert_eq!(
            session.control.attachment_status(),
            Some(HostedAttachmentStatus {
                attached_count: 3,
                controls_resize: false
            })
        );
    }

    #[test]
    fn foreground_cache_refreshes_in_the_background_and_never_waits() {
        let t0 = Instant::now();
        let ttl = Duration::from_secs(3);
        let mut cache = ForegroundCache::default();
        // Cold: nothing cached, a refresh is requested once.
        assert_eq!(cache.read(t0, ttl), (None, true));
        assert_eq!(cache.read(t0, ttl), (None, false));
        cache.store(Some("claude".into()), t0);
        // Fresh: served from the cache, no refresh.
        assert_eq!(
            cache.read(t0 + Duration::from_secs(1), ttl),
            (Some("claude".into()), false)
        );
        // Stale: still served, one refresh requested.
        let late = t0 + Duration::from_secs(4);
        assert_eq!(cache.read(late, ttl), (Some("claude".into()), true));
        assert_eq!(cache.read(late, ttl), (Some("claude".into()), false));
        cache.store(None, late);
        assert_eq!(cache.read(late, ttl), (None, false));
    }
}
