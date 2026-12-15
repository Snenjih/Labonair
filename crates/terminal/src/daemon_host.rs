// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! [`DaemonHost`]: the [`SessionHost`] that puts terminal sessions into the
//! detached session host daemon (ADR 0006).
//!
//! The pane keeps its own emulator as the render source (selection, search and
//! scroll stay local). Daemon output -- the attach snapshot, resyncs and live
//! bytes -- is fed through the [`RemoteFeed`](crate::RemoteFeed) of a
//! [`RemoteSession`](crate::RemoteSession), so the view layer does not learn
//! about the daemon. User input and resizes go out through the shared
//! [`HostClient`](labonair_terminal_host::client::HostClient).
//!
//! Lifecycle: the registry's `kill` ends the session (acknowledges it when it
//! already exited). `close` (a tab view closed), `close_all` and dropping the
//! handle at app quit only detach (ADR 0006).

use std::path::Path;

use crate::host::BackgroundSession;

pub use imp::DaemonHost;

#[cfg(unix)]
mod imp {
    use std::collections::BTreeMap;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use labonair_terminal_host::client::{ClientError, DaemonInfo, HostClient};
    use labonair_terminal_host::link::Link;
    use labonair_terminal_host::protocol::{
        CreateOptions, SessionId, SessionInfo, SessionStatus, WireColors,
    };
    use labonair_terminal_host::spawn::{shared_client, shared_handle};
    use labonair_util::sync::lock;
    use tokio::sync::{oneshot, Notify};

    use super::{BackgroundSession, Path};
    use crate::host::{HostedSession, SessionHost};
    use crate::hosted_pane::{defer, Left, Pane, PaneTransport, Pending};
    use crate::{SessionOptions, TermDimensions, TerminalColors};

    /// Creates (or re-attaches) hosted sessions on the shared daemon connection.
    #[derive(Clone)]
    pub struct DaemonHost {
        client: HostClient,
        pane_tag: Option<String>,
        adopt: Option<SessionId>,
        /// `detachedScrollbackLines` at connect time, sent with every new session.
        scrollback: Option<u32>,
        deferred: Option<Arc<Deferred>>,
    }

    /// Where a session that is created in the background reports its outcome.
    struct Deferred {
        data_dir: std::path::PathBuf,
        outcome: Mutex<Option<oneshot::Sender<Result<(), String>>>>,
    }

    impl DaemonHost {
        /// Connect to the daemon of `data_dir`. With `start` a missing daemon
        /// is started (setting `detached`); without it only a running one is
        /// used (restore, recovery).
        pub fn connect(
            data_dir: &Path,
            scrollback_lines: u32,
            start: bool,
        ) -> Result<Self, String> {
            let client = shared_client(data_dir, scrollback_lines, start)?;
            Ok(Self {
                client,
                pane_tag: None,
                adopt: None,
                scrollback: Some(scrollback_lines),
                deferred: None,
            })
        }

        /// A host whose sessions are created, and the daemon started if
        /// missing, on a worker thread: creating a session never blocks.
        /// Input and size are buffered until it exists; a view that leaves
        /// first ends it. The receiver yields the outcome of the first one.
        /// With [`Self::adopting`] the attach happens on the worker instead:
        /// only a running daemon is used, and a view that leaves first keeps
        /// its detach or kill meaning.
        pub fn deferred(
            data_dir: &Path,
            scrollback_lines: u32,
        ) -> (Self, oneshot::Receiver<Result<(), String>>) {
            let (outcome, receiver) = oneshot::channel();
            let host = Self {
                client: shared_handle(data_dir, scrollback_lines),
                pane_tag: None,
                adopt: None,
                scrollback: Some(scrollback_lines),
                deferred: Some(Arc::new(Deferred {
                    data_dir: data_dir.to_path_buf(),
                    outcome: Mutex::new(Some(outcome)),
                })),
            };
            (host, receiver)
        }

        /// A host on an existing client (tests, embedding).
        pub fn with_client(client: HostClient) -> Self {
            Self {
                client,
                pane_tag: None,
                adopt: None,
                scrollback: None,
                deferred: None,
            }
        }

        /// Tag new sessions with the pane's scrollback uuid. The daemon matches
        /// sessions to panes by this tag on reconcile and persists their
        /// scrollback under it.
        pub fn for_pane(mut self, pane_tag: impl Into<String>) -> Self {
            self.pane_tag = Some(pane_tag.into());
            self
        }

        /// Attach the existing daemon session `id` instead of creating one.
        pub fn adopting(mut self, id: u64) -> Self {
            self.adopt = Some(id);
            self
        }

        /// Sessions currently known to the daemon (cached for a second).
        pub fn list_sessions(&self) -> Result<Vec<BackgroundSession>, String> {
            self.client
                .list_sessions()
                .map(|sessions| sessions.iter().map(background_session).collect())
                .map_err(|e| e.to_string())
        }

        /// Read private program-resume reports for a local pane session.
        pub fn list_program_resume_reports(
            &self,
            id: u64,
        ) -> Result<Vec<labonair_terminal_core::resume_protocol::ResumeReport>, String> {
            self.client
                .list_program_resume_reports(id)
                .map_err(|error| error.to_string())
        }

        /// Remove one private program-resume record from a local pane.
        pub fn clear_program_resume_report(&self, id: u64, owner_pid: u32) -> Result<(), String> {
            self.client
                .clear_program_resume_report(id, owner_pid)
                .map_err(|error| error.to_string())
        }

        /// What the link owner currently knows about the host.
        pub fn state(&self) -> Link {
            self.client.current_link()
        }

        /// Pid, build, start time and helper hash of the connected daemon.
        pub fn info(&self) -> Option<DaemonInfo> {
            self.client.daemon_info()
        }

        /// Kill one daemon session (settings session list).
        pub fn kill_session(&self, id: u64) {
            self.client.kill(id);
        }

        /// Acknowledge an exited session so the daemon forgets it.
        pub fn ack_session(&self, id: u64) {
            self.client.ack(id);
        }

        /// Kill every session and stop the daemon. Returns once the daemon
        /// closed the connection (or after a short bound), so the caller may
        /// quit right away.
        pub fn shutdown(&self) {
            self.client.shutdown();
            let deadline = std::time::Instant::now() + Duration::from_secs(2);
            while self.client.is_connected() && std::time::Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }

    fn background_session(info: &SessionInfo) -> BackgroundSession {
        BackgroundSession {
            id: info.id,
            pane_tag: info.pane_tag.clone(),
            persist_key: info.persist_key.clone(),
            label: info.label.clone(),
            cwd: info.cwd.clone(),
            title: info.title.clone(),
            exited: info.status == SessionStatus::Exited,
            attached: info.attached,
            attached_count: info.attached_count,
            foreground: info.foreground.clone(),
            restored: info.restored,
        }
    }

    /// The daemon never inherits an environment: send the app's complete one
    /// (PATH, HOME, SHELL, SSH_AUTH_SOCK, ...) with the session's extras on top.
    fn full_env(extra: Vec<(String, String)>) -> Vec<(String, String)> {
        let mut env: BTreeMap<String, String> = std::env::vars().collect();
        env.extend(extra);
        env.into_iter().collect()
    }

    fn grid(dimensions: TermDimensions) -> (u16, u16) {
        (
            u16::try_from(dimensions.columns).unwrap_or(u16::MAX),
            u16::try_from(dimensions.screen_lines).unwrap_or(u16::MAX),
        )
    }

    impl SessionHost for DaemonHost {
        fn create_session(
            &self,
            colors: TerminalColors,
            dimensions: TermDimensions,
            options: SessionOptions,
            event_notify: Arc<Notify>,
        ) -> Result<HostedSession, String> {
            let (cols, rows) = grid(dimensions);
            let emulator_config = options.emulator_config();
            let pane = |id: u64, pending: Option<Pending>| {
                Pane::new(
                    LocalTransport {
                        client: self.client.clone(),
                        id: AtomicU64::new(id),
                        pending: Mutex::new(pending),
                        adopted: self.adopt.is_some(),
                        restore_key: self.pane_tag.clone(),
                    },
                    colors,
                    dimensions,
                    (cols, rows),
                    emulator_config.clone(),
                    event_notify.clone(),
                )
            };
            if let Some(id) = self.adopt {
                if let Some(deferred) = self.deferred.clone() {
                    let pane = pane(id, Some(Pending::default()));
                    let worker = Pane {
                        remote: (),
                        shared: Arc::clone(&pane.shared),
                    };
                    let client = self.client.clone();
                    let lines = self.scrollback.unwrap_or_default();
                    std::thread::Builder::new()
                        .name("labonair-host-attach".into())
                        .spawn(move || {
                            let attached = shared_client(&deferred.data_dir, lines, false)
                                .and_then(|_| attach(&client, id, (cols, rows), &worker, false));
                            match &attached {
                                Ok(()) => worker.shared.transport.establish(id),
                                Err(_) => worker.shared.finish(),
                            }
                            if let Some(outcome) = lock(&deferred.outcome).take() {
                                let _ = outcome.send(attached);
                            }
                        })
                        .map_err(|e| e.to_string())?;
                    return Ok(pane.session());
                }
                let pane = pane(id, None);
                attach(&self.client, id, (cols, rows), &pane, false)?;
                return Ok(pane.session());
            }

            let shell = options
                .shell
                .or_else(|| std::env::var("SHELL").ok())
                .unwrap_or_else(|| "/bin/zsh".to_string());
            let create = CreateOptions {
                shell: Some(shell),
                args: options.args,
                cwd: options.working_directory,
                env: full_env(options.env),
                startup_command: options.startup_command,
                cols,
                rows,
                pane_tag: self.pane_tag.clone(),
                persist_key: self.pane_tag.clone(),
                blocks: options.blocks,
                scrollback: self.scrollback,
                replay_scrollback: options.replay_scrollback,
                ..CreateOptions::default()
            };
            let colors = WireColors::from(&colors);
            let Some(deferred) = self.deferred.clone() else {
                let id = self
                    .client
                    .create_session(create, Some(colors))
                    .map_err(|e| e.to_string())?;
                let pane = pane(id, None);
                attach(&self.client, id, (cols, rows), &pane, true)?;
                return Ok(pane.session());
            };

            let pane = pane(0, Some(Pending::default()));
            let worker = Pane {
                remote: (),
                shared: Arc::clone(&pane.shared),
            };
            let client = self.client.clone();
            let lines = self.scrollback.unwrap_or_default();
            std::thread::Builder::new()
                .name("labonair-host-create".into())
                .spawn(move || {
                    let created = shared_client(&deferred.data_dir, lines, true).and_then(|_| {
                        if lock(&worker.shared.transport.pending)
                            .as_ref()
                            .is_some_and(|p| p.left.is_some())
                        {
                            return Ok(());
                        }
                        let id = client
                            .create_session(create, Some(colors))
                            .map_err(|e| e.to_string())?;
                        attach(&client, id, (cols, rows), &worker, true)?;
                        worker.shared.transport.establish(id);
                        Ok(())
                    });
                    if let Err(error) = &created {
                        worker.shared.fail(error);
                    }
                    if let Some(outcome) = lock(&deferred.outcome).take() {
                        let _ = outcome.send(created);
                    }
                })
                .map_err(|e| e.to_string())?;
            Ok(pane.session())
        }
    }

    /// Register the pane before attaching, so nothing can arrive unrouted.
    fn attach<R>(
        client: &HostClient,
        id: SessionId,
        (cols, rows): (u16, u16),
        pane: &Pane<LocalTransport, R>,
        owned: bool,
    ) -> Result<(), String> {
        client.register(id, pane.sink());
        if let Err(error) = client.attach(id, cols, rows) {
            client.unregister(id);
            pane.shared.finish();
            if owned {
                client.kill(id);
            }
            return Err(error.to_string());
        }
        Ok(())
    }

    /// A pane on the shared daemon connection.
    struct LocalTransport {
        client: HostClient,
        /// Changes when a restarted host recreates the session (ADR 0008).
        id: AtomicU64,
        /// `Some` until the session exists.
        pending: Mutex<Option<Pending>>,
        /// The session existed before this view, which therefore does not own
        /// its life until attached.
        adopted: bool,
        restore_key: Option<String>,
    }

    impl LocalTransport {
        fn id(&self) -> SessionId {
            self.id.load(Ordering::SeqCst)
        }

        /// Flush what the pane did meanwhile, or let go of a session the view
        /// already left.
        fn establish(&self, id: SessionId) {
            let mut pending = lock(&self.pending);
            self.id.store(id, Ordering::SeqCst);
            let Some(state) = pending.take() else {
                return;
            };
            if let Some(left) = state.left {
                self.client.unregister(id);
                match left {
                    Left::Detached if self.adopted => self.client.detach(id),
                    Left::Killed { exited: true } if self.adopted => self.client.ack(id),
                    _ => self.client.kill(id),
                }
                return;
            }
            if let Some((cols, rows)) = state.size {
                self.client.resize(id, cols, rows);
            }
            if !state.input.is_empty() {
                self.client.input(id, &state.input);
            }
        }
    }

    impl PaneTransport for LocalTransport {
        fn wire_id(&self) -> u64 {
            self.id()
        }

        fn input(&self, bytes: &[u8]) {
            if !defer(&self.pending, |p| p.input.extend_from_slice(bytes)) {
                self.client.input(self.id(), bytes);
            }
        }

        fn resize(&self, cols: u16, rows: u16) {
            if defer(&self.pending, |p| p.size = Some((cols, rows))) {
                return;
            }
            self.client.resize(self.id(), cols, rows);
        }

        fn reattach(&self, (cols, rows): (u16, u16)) -> Result<(), ClientError> {
            if lock(&self.pending).is_some() {
                return Ok(());
            }
            // Only an already running daemon: if it is gone so are the sessions.
            let before = self.id();
            self.client.reach()?;
            let id = self.id();
            if id != before {
                // A restarted host recreated the session; the client attached it.
                return Ok(());
            }
            self.client.resume(id, cols, rows)
        }

        fn request_resize_control(&self) -> Result<(), String> {
            self.client
                .request_resize_control(self.id())
                .map_err(|e| e.to_string())
        }

        fn detach(&self) {
            if defer(&self.pending, |p| p.left = Some(Left::Detached)) {
                return;
            }
            self.client.unregister(self.id());
            self.client.detach(self.id());
        }

        fn kill(&self, exited: bool) {
            if defer(&self.pending, |p| p.left = Some(Left::Killed { exited })) {
                return;
            }
            self.client.unregister(self.id());
            if exited {
                self.client.ack(self.id());
            } else {
                self.client.kill(self.id());
            }
        }

        fn restore_key(&self) -> Option<String> {
            self.restore_key.clone()
        }

        fn rebind(&self, wire_id: u64) {
            self.id.store(wire_id, Ordering::SeqCst);
        }

        fn tracks_foreground(&self) -> bool {
            true
        }

        fn foreground_name(&self) -> Option<String> {
            self.client
                .list_sessions_cached(Duration::from_secs(1))
                .into_iter()
                .find(|info| info.id == self.id())
                .and_then(|info| info.foreground)
        }
    }
}

#[cfg(not(unix))]
mod imp {
    use std::sync::Arc;

    use tokio::sync::Notify;

    use super::{BackgroundSession, Path};
    use crate::host::{HostedSession, SessionHost};
    use crate::{SessionOptions, TermDimensions, TerminalColors};

    /// The detached session host is Unix-only; every operation reports that.
    #[derive(Clone)]
    pub struct DaemonHost;

    const UNSUPPORTED: &str = "detached sessions are not supported on this platform";

    impl DaemonHost {
        pub fn deferred(
            _: &Path,
            _: u32,
        ) -> (Self, tokio::sync::oneshot::Receiver<Result<(), String>>) {
            (Self, tokio::sync::oneshot::channel().1)
        }

        pub fn connect(_: &Path, _: u32, _: bool) -> Result<Self, String> {
            Err(UNSUPPORTED.to_string())
        }
        pub fn for_pane(self, _: impl Into<String>) -> Self {
            self
        }
        pub fn adopting(self, _: u64) -> Self {
            self
        }
        pub fn list_sessions(&self) -> Result<Vec<BackgroundSession>, String> {
            Err(UNSUPPORTED.to_string())
        }
        pub fn kill_session(&self, _: u64) {}
        pub fn ack_session(&self, _: u64) {}
        pub fn shutdown(&self) {}
    }

    impl SessionHost for DaemonHost {
        fn create_session(
            &self,
            _: TerminalColors,
            _: TermDimensions,
            _: SessionOptions,
            _: Arc<Notify>,
        ) -> Result<HostedSession, String> {
            Err(UNSUPPORTED.to_string())
        }
    }
}
