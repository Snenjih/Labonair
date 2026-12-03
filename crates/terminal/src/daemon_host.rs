// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! [`DaemonHost`]: the [`SessionHost`] that puts terminal sessions into the
//! detached session host daemon (ADR 0009).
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
//! handle at app quit only detach (ADR 0010).

use std::path::Path;

use crate::host::BackgroundSession;

pub use imp::{DaemonHost, HostState};

#[cfg(unix)]
mod imp {
    use std::collections::BTreeMap;
    use std::sync::Arc;
    use std::time::Duration;

    use labonair_terminal_host::client::{HostClient, HostStatus};
    use labonair_terminal_host::protocol::{
        CreateOptions, SessionId, SessionInfo, SessionStatus, WireColors,
    };
    use labonair_terminal_host::spawn::shared_client;
    use tokio::sync::Notify;

    use super::{BackgroundSession, Path};
    use crate::host::SessionHost;
    use crate::hosted_pane::{Pane, PaneTransport};
    use crate::registry::SessionBackend;
    use crate::{SessionOptions, TermDimensions, TerminalColors};

    /// Connection state of the daemon, for the settings status UI.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum HostState {
        /// No daemon is running (or this app never connected to one).
        NotRunning,
        Running {
            sessions: usize,
        },
        /// Running, but speaking a protocol this build cannot use; stopping it
        /// ends `sessions` sessions.
        Incompatible {
            sessions: u32,
            build_id: String,
        },
    }

    /// Creates (or re-attaches) hosted sessions on the shared daemon connection.
    #[derive(Clone)]
    pub struct DaemonHost {
        client: HostClient,
        pane_tag: Option<String>,
        adopt: Option<SessionId>,
        /// `detachedScrollbackLines` at connect time, sent with every new session.
        scrollback: Option<u32>,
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
            })
        }

        /// A host on an existing client (tests, embedding).
        pub fn with_client(client: HostClient) -> Self {
            Self {
                client,
                pane_tag: None,
                adopt: None,
                scrollback: None,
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

        pub fn state(&self) -> HostState {
            match self.client.status() {
                HostStatus::Connected => HostState::Running {
                    sessions: self.client.list_sessions().map_or(0, |s| s.len()),
                },
                HostStatus::Incompatible { sessions, build_id } => {
                    HostState::Incompatible { sessions, build_id }
                }
                HostStatus::Disconnected => HostState::NotRunning,
            }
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
            attached_count: info.attached_count.max(u32::from(info.attached)),
            foreground: info.foreground.clone(),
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
        ) -> Result<SessionBackend, String> {
            let (cols, rows) = grid(dimensions);
            let emulator_config = options.emulator_config();
            let id = match self.adopt {
                Some(id) => id,
                None => {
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
                    self.client
                        .create_session(create, Some(WireColors::from(&colors)))
                        .map_err(|e| e.to_string())?
                }
            };

            let pane = Pane::new(
                LocalTransport {
                    client: self.client.clone(),
                    id,
                },
                colors,
                dimensions,
                (cols, rows),
                emulator_config,
                event_notify,
            );
            // Register before attaching: nothing can arrive unrouted.
            self.client.register(id, pane.sink());
            if let Err(error) = self.client.attach(id, cols, rows) {
                self.client.unregister(id);
                pane.shared.finish();
                if self.adopt.is_none() {
                    self.client.kill(id);
                }
                return Err(error.to_string());
            }
            Ok(SessionBackend::Hosted(pane.session()))
        }
    }

    /// A pane on the shared daemon connection.
    struct LocalTransport {
        client: HostClient,
        id: SessionId,
    }

    impl PaneTransport for LocalTransport {
        fn wire_id(&self) -> u64 {
            self.id
        }

        fn input(&self, bytes: &[u8]) {
            self.client.input(self.id, bytes);
        }

        fn resize(&self, cols: u16, rows: u16) {
            self.client.resize(self.id, cols, rows);
        }

        fn reattach(&self, (cols, rows): (u16, u16)) -> Result<(), String> {
            // Only an already running daemon: if it is gone so are the sessions.
            self.client.reconnect().map_err(|e| e.to_string())?;
            self.client
                .attach(self.id, cols, rows)
                .map_err(|e| e.to_string())
        }

        fn request_resize_control(&self) -> Result<(), String> {
            self.client
                .request_resize_control(self.id)
                .map_err(|e| e.to_string())
        }

        fn detach(&self) {
            self.client.unregister(self.id);
            self.client.detach(self.id);
        }

        fn kill(&self, exited: bool) {
            self.client.unregister(self.id);
            if exited {
                self.client.ack(self.id);
            } else {
                self.client.kill(self.id);
            }
        }

        fn host_forwards_notifications(&self) -> bool {
            self.client.forwards_notifications()
        }

        fn tracks_foreground(&self) -> bool {
            true
        }

        fn foreground_name(&self) -> Option<String> {
            self.client
                .list_sessions_cached(Duration::from_secs(1))
                .into_iter()
                .find(|info| info.id == self.id)
                .and_then(|info| info.foreground)
        }
    }
}

#[cfg(not(unix))]
mod imp {
    use std::sync::Arc;

    use tokio::sync::Notify;

    use super::{BackgroundSession, Path};
    use crate::host::SessionHost;
    use crate::registry::SessionBackend;
    use crate::{SessionOptions, TermDimensions, TerminalColors};

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum HostState {
        NotRunning,
    }

    /// The detached session host is Unix-only; every operation reports that.
    #[derive(Clone)]
    pub struct DaemonHost;

    const UNSUPPORTED: &str = "detached sessions are not supported on this platform";

    impl DaemonHost {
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
        pub fn state(&self) -> HostState {
            HostState::NotRunning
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
        ) -> Result<SessionBackend, String> {
            Err(UNSUPPORTED.to_string())
        }
    }
}
