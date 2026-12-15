// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! [`SshHostedHost`]: the [`SessionHost`] of an SSH terminal pane whose
//! connection lives in the detached session host (ADR 0006).
//!
//! The SSH connect itself goes through the app's `SshConnectionService`
//! (routed to the daemon, see `labonair_terminal_host::proxy`); this host only
//! creates the pane's side: a local emulator fed by the daemon's attach
//! snapshot and live bytes, input and resizes towards the daemon, and the
//! lifecycle: closing the tab detaches that view, while an explicit stop ends
//! the session for every participant. Quitting the app also detaches. Host-lost notices use the same
//! [`HostedLink`] states as a local hosted pane.

#[cfg(unix)]
pub use imp::SshHostedHost;

/// An SSH session alive in the detached host (restore).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostedSshSession {
    /// The daemon's id (`hostSessionId` of the pane snapshot).
    pub wire_id: u64,
    /// The app-side SSH session id (the tab's id).
    pub ssh_id: String,
    pub host_id: String,
    /// `false` after the connection was lost.
    pub connected: bool,
    /// The pane's scrollback uuid the session was created with.
    pub pane_tag: Option<String>,
}

#[cfg(unix)]
mod imp {
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};

    use labonair_terminal_host::client::ClientError;
    use labonair_terminal_host::protocol::WireColors;
    use labonair_terminal_host::proxy::DaemonServices;
    use labonair_terminal_host::spawn::shared_client;
    use labonair_util::sync::lock;
    use tokio::sync::{oneshot, Notify};

    use crate::host::{HostedSession, SessionHost};
    use crate::hosted_pane::{defer, Left, Pane, PaneTransport, Pending};
    use crate::session::RemoteFeed;
    use crate::{SessionOptions, TermDimensions, TerminalColors};

    fn grid(dimensions: TermDimensions) -> (u16, u16) {
        (
            u16::try_from(dimensions.columns).unwrap_or(u16::MAX),
            u16::try_from(dimensions.screen_lines).unwrap_or(u16::MAX),
        )
    }

    /// Creates the hosted pane of the SSH session `ssh_id`. `pane_tag` (the
    /// pane's scrollback uuid) lets a restart find the session again.
    pub struct SshHostedHost {
        services: DaemonServices,
        ssh_id: String,
        pane_tag: String,
        /// Daemon session to show instead of waiting for a new connect.
        adopt: Option<Adopt>,
        feed: Mutex<Option<RemoteFeed>>,
    }

    struct Adopt {
        wire: u64,
        data_dir: PathBuf,
        scrollback_lines: u32,
        outcome: Mutex<Option<oneshot::Sender<Result<(), String>>>>,
    }

    impl SshHostedHost {
        /// A pane whose connection is opened later by the SSH service, which
        /// starts the daemon off the caller's thread. Never blocks.
        pub fn deferred(
            services: DaemonServices,
            ssh_id: impl Into<String>,
            pane_tag: impl Into<String>,
        ) -> Self {
            Self {
                services,
                ssh_id: ssh_id.into(),
                pane_tag: pane_tag.into(),
                adopt: None,
                feed: Mutex::new(None),
            }
        }

        /// Show the live daemon session `wire` (session restore). Creating the
        /// pane never blocks: a worker thread reaches the running daemon and
        /// attaches, and the receiver yields the outcome.
        pub fn adopting_deferred(
            services: DaemonServices,
            data_dir: &Path,
            scrollback_lines: u32,
            ssh_id: impl Into<String>,
            pane_tag: impl Into<String>,
            wire: u64,
        ) -> (Self, oneshot::Receiver<Result<(), String>>) {
            let mut host = Self::deferred(services, ssh_id, pane_tag);
            let (outcome, receiver) = oneshot::channel();
            host.adopt = Some(Adopt {
                wire,
                data_dir: data_dir.to_path_buf(),
                scrollback_lines,
                outcome: Mutex::new(Some(outcome)),
            });
            (host, receiver)
        }

        /// The feed of the created pane, for the connect flow's retry path.
        pub fn feed(&self) -> Option<RemoteFeed> {
            lock(&self.feed).clone()
        }
    }

    impl SessionHost for SshHostedHost {
        fn create_session(
            &self,
            colors: TerminalColors,
            dimensions: TermDimensions,
            options: SessionOptions,
            event_notify: Arc<Notify>,
        ) -> Result<HostedSession, String> {
            let (cols, rows) = grid(dimensions);
            let pane = Pane::new(
                SshTransport {
                    services: self.services.clone(),
                    ssh_id: self.ssh_id.clone(),
                    pending: Mutex::new(self.adopt.as_ref().map(|_| Pending::default())),
                },
                colors,
                dimensions,
                (cols, rows),
                options.emulator_config(),
                event_notify,
            );
            *lock(&self.feed) = Some(pane.shared.feed.clone());
            let sink = pane.sink();
            let Some(adopt) = &self.adopt else {
                self.services.bind_pane(
                    &self.ssh_id,
                    &self.pane_tag,
                    Some(WireColors::from(&colors)),
                    (cols, rows),
                    sink,
                );
                return Ok(pane.session());
            };
            let wire = adopt.wire;
            self.services
                .adopt(&self.ssh_id, wire, &self.pane_tag, (cols, rows), sink);
            let worker = Pane {
                remote: (),
                shared: Arc::clone(&pane.shared),
            };
            let services = self.services.clone();
            let ssh_id = self.ssh_id.clone();
            let data_dir = adopt.data_dir.clone();
            let lines = adopt.scrollback_lines;
            let outcome = lock(&adopt.outcome).take();
            std::thread::Builder::new()
                .name("labonair-host-attach".into())
                .spawn(move || {
                    let attached = shared_client(&data_dir, lines, false).and_then(|client| {
                        client.attach(wire, cols, rows).map_err(|e| e.to_string())
                    });
                    match &attached {
                        Ok(()) => worker.shared.transport.establish(),
                        Err(_) => {
                            worker.shared.finish();
                            services.forget_pane(&ssh_id);
                        }
                    }
                    if let Some(outcome) = outcome {
                        let _ = outcome.send(attached);
                    }
                })
                .map_err(|e| e.to_string())?;
            Ok(pane.session())
        }
    }

    /// A pane whose session is the daemon-hosted SSH connection `ssh_id`.
    struct SshTransport {
        services: DaemonServices,
        ssh_id: String,
        /// `Some` while an adopted session is not attached yet.
        pending: Mutex<Option<Pending>>,
    }

    impl SshTransport {
        fn establish(&self) {
            let mut pending = lock(&self.pending);
            let Some(state) = pending.take() else {
                return;
            };
            match state.left {
                Some(Left::Detached) => self.services.detach_pane(&self.ssh_id),
                Some(Left::Killed { .. }) => self.services.close_pane(&self.ssh_id),
                None => {
                    if let Some((cols, rows)) = state.size {
                        self.services.resize(&self.ssh_id, cols, rows);
                    }
                    if !state.input.is_empty() {
                        self.services.input(&self.ssh_id, &state.input);
                    }
                }
            }
        }
    }

    impl PaneTransport for SshTransport {
        fn wire_id(&self) -> u64 {
            self.services.wire_id(&self.ssh_id).unwrap_or(0)
        }

        fn input(&self, bytes: &[u8]) {
            if !defer(&self.pending, |p| p.input.extend_from_slice(bytes)) {
                self.services.input(&self.ssh_id, bytes);
            }
        }

        fn resize(&self, cols: u16, rows: u16) {
            if defer(&self.pending, |p| p.size = Some((cols, rows))) {
                return;
            }
            self.services.resize(&self.ssh_id, cols, rows);
        }

        fn reattach(&self, _: (u16, u16)) -> Result<(), ClientError> {
            if lock(&self.pending).is_some() {
                return Ok(());
            }
            self.services.reattach(&self.ssh_id)
        }

        fn request_resize_control(&self) -> Result<(), String> {
            self.services.request_resize_control(&self.ssh_id)
        }

        fn detach(&self) {
            if defer(&self.pending, |p| p.left = Some(Left::Detached)) {
                return;
            }
            self.services.detach_pane(&self.ssh_id);
        }

        fn kill(&self, exited: bool) {
            if defer(&self.pending, |p| p.left = Some(Left::Killed { exited })) {
                return;
            }
            // `close_pane` acknowledges a lost connection by itself.
            self.services.close_pane(&self.ssh_id);
        }
    }
}
