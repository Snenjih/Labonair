// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Terminal session registry.
//!
//! Owns every live terminal session of the app and hands out cheap,
//! `Clone`able [`SessionHandle`]s keyed by a monotonic [`SessionId`]. Every
//! session lives in the host server (ADR 0006, ADR 0007): the registry holds
//! the pane's local emulator plus the control surface towards the host. Any
//! number of sessions can be alive at once and none is ever paused --
//! switching which tab is *visible* is purely a UI concern and never touches
//! this layer.
//!
//! # Interface for the tab system
//!
//! The tab system does **not** own terminal logic. It holds an
//! `Arc<TerminalRegistry>` plus, per terminal tab, a [`SessionId`]. It calls:
//!
//! * [`TerminalRegistry::create_with_host`] when a new terminal tab is
//!   opened, with the [`SessionHost`](crate::SessionHost) that creates the
//!   session in the host server.
//! * [`TerminalRegistry::handle`] to get a [`SessionHandle`] for writing input,
//!   resizing, rendering and draining events for the currently visible tab.
//! * [`SessionHandle::status`] / [`SessionHandle::has_foreground_job`] to render
//!   the "shell exited" state and the close-confirmation prompt (Labonair's
//!   KeepTerminal behaviour).
//! * [`TerminalRegistry::close`] when a tab view is closed: the host session
//!   is only detached, it keeps running in the host.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use crate::engine::{TermDimensions, TerminalEvent};
use crate::host::{HostedLink, HostedSession, SessionHost};
use crate::session::{ForegroundProcess, SessionAccess, SessionOptions};
use crate::TerminalColors;
use labonair_util::sync::lock;

impl HostedSession {
    fn write(&self, bytes: &[u8]) -> Result<(), String> {
        self.remote.write(bytes)
    }

    fn resize(&mut self, dimensions: TermDimensions) -> Result<(), String> {
        self.remote.resize(dimensions)
    }

    fn set_colors(&self, colors: TerminalColors) -> Result<(), String> {
        self.remote.set_colors(colors)
    }

    fn drain_events(&self) -> Vec<TerminalEvent> {
        self.remote.drain_events()
    }

    fn has_foreground_job(&self) -> bool {
        self.control.foreground().is_some()
    }

    fn foreground_process(&self) -> Option<ForegroundProcess> {
        self.control.foreground()
    }

    /// Explicitly terminate the host-wide session.
    fn terminate(&self) {
        self.control.kill();
    }

    /// Closing one Workspace view must not stop a session shared by another
    /// process or Space; neither must the app going away.
    fn detach(&self) {
        self.control.detach();
    }

    fn access(&self) -> &dyn SessionAccess {
        &self.remote
    }

    fn subscribe_agent_output(&self) -> tokio::sync::broadcast::Receiver<Vec<u8>> {
        self.remote.subscribe_agent_output()
    }
}

/// Opaque, process-unique identifier for a local terminal session. Starts at 1
/// (0 reads as "unset" in some call sites) and never reused.
pub type SessionId = u64;

/// Lifecycle state of a session's shell process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionStatus {
    /// The shell is alive.
    Running,
    /// The shell exited with this status code (0 when only a bare EOF was seen).
    Exited(i32),
}

struct Slot {
    /// The live session. Behind a `Mutex` because resizing needs `&mut`; all
    /// hot-path access (`write`, `render`) is `&self` on the inner session and
    /// never contends.
    session: Mutex<HostedSession>,
    status: Mutex<SessionStatus>,
    event_notify: Arc<tokio::sync::Notify>,
}

/// A cheap, `Clone`able reference to one registered session.
#[derive(Clone)]
pub struct SessionHandle {
    id: SessionId,
    slot: Arc<Slot>,
}

impl SessionHandle {
    /// This session's id.
    pub fn id(&self) -> SessionId {
        self.id
    }

    /// Write user input bytes to the shell.
    pub fn write(&self, bytes: &[u8]) -> Result<(), String> {
        lock(&self.slot.session).write(bytes)
    }

    /// Subscribe to raw output from this session without disturbing the
    /// terminal renderer.
    pub fn subscribe_agent_output(&self) -> tokio::sync::broadcast::Receiver<Vec<u8>> {
        lock(&self.slot.session).subscribe_agent_output()
    }

    /// Resize the emulator grid and the underlying PTY.
    pub fn resize(&self, dimensions: TermDimensions) -> Result<(), String> {
        lock(&self.slot.session).resize(dimensions)
    }

    /// Swap the theme palette (light/dark switch).
    pub fn set_colors(&self, colors: TerminalColors) -> Result<(), String> {
        lock(&self.slot.session).set_colors(colors)
    }

    /// Run `f` with the locked session (advanced access: selection, scroll,
    /// metadata, `ai_context`, `render`, …).
    pub fn with<R>(&self, f: impl FnOnce(&dyn SessionAccess) -> R) -> R {
        let guard = lock(&self.slot.session);
        f(guard.access())
    }

    /// Drain pending terminal events. Exit events flip [`status`](Self::status)
    /// to [`SessionStatus::Exited`] as a side effect, so a UI poll loop that
    /// already drains events gets shell-exit tracking for free.
    pub fn drain_events(&self) -> Vec<TerminalEvent> {
        let events = lock(&self.slot.session).drain_events();
        for ev in &events {
            match ev {
                TerminalEvent::ChildExit(code) => {
                    *lock(&self.slot.status) = SessionStatus::Exited(*code);
                }
                TerminalEvent::Exit => {
                    let mut s = lock(&self.slot.status);
                    if *s == SessionStatus::Running {
                        *s = SessionStatus::Exited(0);
                    }
                }
                _ => {}
            }
        }
        events
    }

    /// Wait for a session event without polling. The notifier belongs to the
    /// registry slot rather than a concrete backend so it remains valid when a
    /// local terminal is restarted in place.
    pub async fn wait_for_events(&self) {
        self.slot.event_notify.notified().await;
    }

    /// Current lifecycle state of the shell.
    pub fn status(&self) -> SessionStatus {
        *lock(&self.slot.status)
    }

    /// Whether a foreground job other than the shell owns the tty (drives the
    /// close-confirmation prompt).
    pub fn has_foreground_job(&self) -> bool {
        lock(&self.slot.session).has_foreground_job()
    }

    /// The foreground job (other than the shell) and its process name.
    pub fn foreground_process(&self) -> Option<ForegroundProcess> {
        lock(&self.slot.session).foreground_process()
    }

    /// The host's id of this session.
    pub fn host_session_id(&self) -> u64 {
        lock(&self.slot.session).control.host_session_id()
    }

    /// Link state of the session towards the host.
    pub fn hosted_link(&self) -> HostedLink {
        lock(&self.slot.session).control.link()
    }

    /// The pane's restore key (its scrollback uuid) when the session is
    /// hosted under one.
    pub fn hosted_restore_key(&self) -> Option<String> {
        lock(&self.slot.session).control.restore_key()
    }

    /// Number of views attached to this session and whether this view owns its
    /// resize-control lease.
    pub fn hosted_attachment_status(&self) -> Option<crate::HostedAttachmentStatus> {
        lock(&self.slot.session).control.attachment_status()
    }

    /// Drain the user-visible notices of the session (refused requests).
    pub fn take_host_notices(&self) -> Vec<String> {
        lock(&self.slot.session).control.take_notices()
    }

    /// Ask the host to make this view the sole owner of PTY resize control.
    pub fn request_host_resize_control(&self) -> Result<(), String> {
        lock(&self.slot.session).control.request_resize_control()
    }

    /// Reattach the session after [`HostedLink::Detached`] and friends.
    pub fn reattach(&self) -> Result<(), String> {
        let control = Arc::clone(&lock(&self.slot.session).control);
        // Outside the slot lock: this may wait on the daemon.
        control.reattach()
    }
}

/// Thread-safe map of all live terminal sessions.
pub struct TerminalRegistry {
    sessions: RwLock<HashMap<SessionId, Arc<Slot>>>,
    next_id: AtomicU64,
}

impl Default for TerminalRegistry {
    fn default() -> Self {
        Self {
            sessions: RwLock::new(HashMap::new()),
            next_id: AtomicU64::new(1),
        }
    }
}

impl TerminalRegistry {
    /// A fresh, empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// Create a session through `host` (the host server) and register it.
    /// Returns its id.
    pub fn create_with_host(
        &self,
        host: &dyn SessionHost,
        colors: TerminalColors,
        dimensions: TermDimensions,
        options: SessionOptions,
    ) -> Result<SessionId, String> {
        let event_notify = Arc::new(tokio::sync::Notify::new());
        let session =
            host.create_session(colors, dimensions, options, Arc::clone(&event_notify))?;
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let slot = Arc::new(Slot {
            session: Mutex::new(session),
            status: Mutex::new(SessionStatus::Running),
            event_notify,
        });
        self.sessions
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(id, slot);
        Ok(id)
    }

    /// A handle to a registered session, if `id` is known.
    pub fn handle(&self, id: SessionId) -> Option<SessionHandle> {
        self.sessions
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&id)
            .map(|slot| SessionHandle {
                id,
                slot: Arc::clone(slot),
            })
    }

    /// Ids of all live sessions, ascending.
    pub fn ids(&self) -> Vec<SessionId> {
        let mut ids: Vec<SessionId> = self
            .sessions
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .keys()
            .copied()
            .collect();
        ids.sort_unstable();
        ids
    }

    /// Number of registered sessions.
    pub fn len(&self) -> usize {
        self.sessions
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len()
    }

    /// Whether the registry has no sessions.
    pub fn is_empty(&self) -> bool {
        self.sessions
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_empty()
    }

    /// Close one tab view and unregister it. The host session is only
    /// detached: it keeps running in the host.
    pub fn close(&self, id: SessionId) {
        let slot = self
            .sessions
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&id);
        if let Some(slot) = slot {
            lock(&slot.session).detach();
        }
    }

    /// Explicitly kill and unregister a hosted session. Ordinary tab closure
    /// must use [`Self::close`] so other attached processes keep running.
    pub fn kill(&self, id: SessionId) {
        let slot = self
            .sessions
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&id);
        if let Some(slot) = slot {
            lock(&slot.session).terminate();
        }
    }

    /// Unregister every session. The host sessions are only detached: they
    /// keep running in the daemon.
    pub fn close_all(&self) {
        let slots: Vec<_> = self
            .sessions
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .drain()
            .map(|(_, slot)| slot)
            .collect();
        for slot in slots {
            lock(&slot.session).detach();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{RemoteFeed, RemoteResizer, RemoteSession, RemoteWriter};
    use std::sync::Mutex as StdMutex;
    use std::time::{Duration, Instant};

    fn colors() -> TerminalColors {
        TerminalColors::xterm_default()
    }

    fn dims() -> TermDimensions {
        TermDimensions::new(80, 24)
    }

    /// A hosted backend with no daemon behind it, counting what the registry
    /// asks of its control surface and recording what the session sends out.
    #[derive(Default)]
    struct CountingControl {
        kills: std::sync::atomic::AtomicUsize,
        detaches: std::sync::atomic::AtomicUsize,
    }

    impl crate::host::HostedControl for CountingControl {
        fn host_session_id(&self) -> u64 {
            42
        }
        fn link(&self) -> HostedLink {
            HostedLink::Live
        }
        fn reattach(&self) -> Result<(), String> {
            Ok(())
        }
        fn foreground(&self) -> Option<ForegroundProcess> {
            None
        }
        fn kill(&self) {
            self.kills.fetch_add(1, Ordering::SeqCst);
        }
        fn detach(&self) {
            self.detaches.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[derive(Default)]
    struct FakeHostedHost {
        control: Arc<CountingControl>,
        sent: Arc<StdMutex<Vec<u8>>>,
        resized: Arc<StdMutex<Vec<(u16, u16)>>>,
        feed: StdMutex<Option<RemoteFeed>>,
    }

    impl SessionHost for FakeHostedHost {
        fn create_session(
            &self,
            colors: TerminalColors,
            dimensions: TermDimensions,
            _options: SessionOptions,
            event_notify: Arc<tokio::sync::Notify>,
        ) -> Result<HostedSession, String> {
            let writer: RemoteWriter = {
                let sent = Arc::clone(&self.sent);
                Arc::new(move |b| sent.lock().unwrap().extend(b))
            };
            let resizer: RemoteResizer = {
                let resized = Arc::clone(&self.resized);
                Arc::new(move |c, r| resized.lock().unwrap().push((c, r)))
            };
            let (remote, feed) =
                RemoteSession::new_with_notifier(colors, dimensions, writer, resizer, event_notify);
            *self.feed.lock().unwrap() = Some(feed);
            Ok(HostedSession::new(remote, self.control.clone()))
        }
    }

    /// A host that cannot create sessions (no host server to talk to).
    struct UnreachableHost;

    impl SessionHost for UnreachableHost {
        fn create_session(
            &self,
            _colors: TerminalColors,
            _dimensions: TermDimensions,
            _options: SessionOptions,
            _event_notify: Arc<tokio::sync::Notify>,
        ) -> Result<HostedSession, String> {
            Err("host unreachable".to_string())
        }
    }

    #[test]
    fn a_failed_create_registers_nothing() {
        let reg = TerminalRegistry::new();
        let err = reg
            .create_with_host(
                &UnreachableHost,
                colors(),
                dims(),
                SessionOptions::default(),
            )
            .unwrap_err();
        assert_eq!(err, "host unreachable");
        assert!(reg.is_empty());
    }

    #[test]
    fn closing_a_view_detaches_but_explicit_kill_stops_a_hosted_session() {
        use std::sync::atomic::Ordering::SeqCst;

        let host = FakeHostedHost::default();
        let control = host.control.clone();
        let reg = TerminalRegistry::new();

        // Closing one tab view must not stop the shared daemon session.
        let id = reg
            .create_with_host(&host, colors(), dims(), SessionOptions::default())
            .unwrap();
        let handle = reg.handle(id).unwrap();
        assert_eq!(handle.host_session_id(), 42);
        assert_eq!(handle.hosted_link(), HostedLink::Live);
        reg.close(id);
        assert_eq!(
            (control.kills.load(SeqCst), control.detaches.load(SeqCst)),
            (0, 1)
        );

        let killed = reg
            .create_with_host(&host, colors(), dims(), SessionOptions::default())
            .unwrap();
        reg.kill(killed);
        assert_eq!(
            (control.kills.load(SeqCst), control.detaches.load(SeqCst)),
            (1, 1)
        );

        let hosted = reg
            .create_with_host(&host, colors(), dims(), SessionOptions::default())
            .unwrap();
        reg.close_all();
        assert!(reg.is_empty());
        assert!(reg.handle(hosted).is_none());
        assert_eq!(
            (control.kills.load(SeqCst), control.detaches.load(SeqCst)),
            (1, 2)
        );
    }

    #[test]
    fn hosted_session_feeds_output_and_forwards_input() {
        let host = FakeHostedHost::default();
        let reg = TerminalRegistry::new();
        let id = reg
            .create_with_host(&host, colors(), dims(), SessionOptions::default())
            .unwrap();
        let h = reg.handle(id).unwrap();
        let feed = host.feed.lock().unwrap().clone().unwrap();

        feed.feed(b"\x1b]0;remote title\x07\x1b]7;file:///tmp/remote\x07\x1b[?\x07\x1b]133;C\x07echo secret\x1b]133;D;0\x07REMOTE_HELLO\r\n");
        let events = h.drain_events();
        let public: Vec<_> = events
            .iter()
            .filter_map(crate::automation::event_kind)
            .map(|event| event.name())
            .collect();
        assert!(public.contains(&"terminal.title_changed"));
        assert!(public.contains(&"terminal.cwd_changed"));
        assert!(public.contains(&"terminal.command_started"));
        assert!(public.contains(&"terminal.command_finished"));
        assert!(public.contains(&"terminal.bell"));
        assert!(h
            .with(|s| s.render().unwrap().to_text())
            .contains("REMOTE_HELLO"));

        h.write(b"ls\n").unwrap();
        assert_eq!(&*host.sent.lock().unwrap(), b"ls\n");

        h.resize(TermDimensions::new(120, 40)).unwrap();
        assert_eq!(
            host.resized.lock().unwrap().last().copied(),
            Some((120, 40))
        );
        assert_eq!(h.with(|s| s.render().unwrap().columns), 120);

        // Transport loss surfaces as a shell exit.
        feed.mark_disconnected();
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(2) && h.status() == SessionStatus::Running {
            let _ = h.drain_events();
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(matches!(h.status(), SessionStatus::Exited(_)));
        reg.close(id);
    }
}
