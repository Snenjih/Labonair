// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! [`SshHostedHost`]: the [`SessionHost`] of an SSH terminal pane whose
//! connection lives in the detached session host (ADR 0009).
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
    use std::path::Path;
    use std::sync::{Arc, Mutex};

    use labonair_terminal_host::protocol::WireColors;
    use labonair_terminal_host::proxy::DaemonServices;
    use labonair_util::sync::lock;
    use tokio::sync::Notify;

    use crate::host::SessionHost;
    use crate::hosted_pane::{Pane, PaneTransport};
    use crate::registry::SessionBackend;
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
        adopt: Option<u64>,
        feed: Mutex<Option<RemoteFeed>>,
    }

    impl SshHostedHost {
        /// On the shared daemon connection of `data_dir`. With `start` a
        /// missing daemon is started (new connection); without it only a
        /// running one is used (restore).
        pub fn connect(
            data_dir: &Path,
            scrollback_lines: u32,
            start: bool,
            ssh_id: impl Into<String>,
            pane_tag: impl Into<String>,
        ) -> Result<Self, String> {
            Ok(Self::with_services(
                DaemonServices::shared(data_dir, scrollback_lines, start)?,
                ssh_id,
                pane_tag,
            ))
        }

        pub fn with_services(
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

        /// Attach the live daemon session `wire` (session restore).
        pub fn adopting(mut self, wire: u64) -> Self {
            self.adopt = Some(wire);
            self
        }

        /// The feed of the created pane, for the connect flow's retry path.
        pub fn feed(&self) -> Option<RemoteFeed> {
            lock(&self.feed).clone()
        }

        /// Daemon SSH sessions that carry a pane tag (restore). Blocking.
        pub fn list_sessions(&self) -> Result<Vec<super::HostedSshSession>, String> {
            Ok(self
                .services
                .list_ssh_sessions_blocking()?
                .into_iter()
                .map(|info| super::HostedSshSession {
                    wire_id: info.session,
                    ssh_id: info.ssh_session_id,
                    host_id: info.host_id,
                    connected: info.connected,
                    pane_tag: info.pane_tag,
                })
                .collect())
        }
    }

    impl SessionHost for SshHostedHost {
        fn create_session(
            &self,
            colors: TerminalColors,
            dimensions: TermDimensions,
            options: SessionOptions,
            event_notify: Arc<Notify>,
        ) -> Result<SessionBackend, String> {
            let (cols, rows) = grid(dimensions);
            let pane = Pane::new(
                SshTransport {
                    services: self.services.clone(),
                    ssh_id: self.ssh_id.clone(),
                },
                colors,
                dimensions,
                (cols, rows),
                options.emulator_config(),
                event_notify,
            );
            *lock(&self.feed) = Some(pane.shared.feed.clone());
            let sink = pane.sink();
            match self.adopt {
                Some(wire) => {
                    self.services
                        .adopt(&self.ssh_id, wire, &self.pane_tag, (cols, rows), sink)?
                }
                None => self.services.bind_pane(
                    &self.ssh_id,
                    &self.pane_tag,
                    Some(WireColors::from(&colors)),
                    (cols, rows),
                    sink,
                ),
            }
            Ok(SessionBackend::Hosted(pane.session()))
        }
    }

    /// A pane whose session is the daemon-hosted SSH connection `ssh_id`.
    struct SshTransport {
        services: DaemonServices,
        ssh_id: String,
    }

    impl PaneTransport for SshTransport {
        fn wire_id(&self) -> u64 {
            self.services.wire_id(&self.ssh_id).unwrap_or(0)
        }

        fn input(&self, bytes: &[u8]) {
            self.services.input(&self.ssh_id, bytes);
        }

        fn resize(&self, cols: u16, rows: u16) {
            self.services.resize(&self.ssh_id, cols, rows);
        }

        fn reattach(&self, _: (u16, u16)) -> Result<(), String> {
            self.services.reattach(&self.ssh_id)
        }

        fn request_resize_control(&self) -> Result<(), String> {
            self.services.request_resize_control(&self.ssh_id)
        }

        fn detach(&self) {
            self.services.detach_pane(&self.ssh_id);
        }

        fn host_forwards_notifications(&self) -> bool {
            self.services.forwards_notifications()
        }

        fn kill(&self, _exited: bool) {
            // `close_pane` acknowledges a lost connection by itself.
            self.services.close_pane(&self.ssh_id);
        }
    }
}
