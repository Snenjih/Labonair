// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Session creation seam for the host server (ADR 0006, ADR 0007).
//!
//! [`TerminalRegistry`](crate::TerminalRegistry) asks a [`SessionHost`] to
//! create the backend of each new session. The daemon client implements the
//! trait and returns a [`HostedSession`], built on the
//! [`RemoteSession`](crate::RemoteSession) / [`RemoteFeed`](crate::RemoteFeed)
//! seam. This trait lives in `labonair-terminal` (not `labonair-terminal-core`)
//! because it returns the registry's [`HostedSession`].

use crate::problems;
use std::sync::Arc;

use labonair_commands_core::CommandId;
use tokio::sync::Notify;

use crate::command_ids;
use labonair_terminal_host::protocol::SkewDirection;

use crate::session::ForegroundProcess;
use crate::{RemoteSession, SessionOptions, TermDimensions, TerminalColors};

/// Creates the backend for a new terminal session in the host server.
pub trait SessionHost: Send + Sync {
    /// Create a session. `event_notify` is the registry slot's notifier and
    /// must be signalled whenever the session has new events.
    fn create_session(
        &self,
        colors: TerminalColors,
        dimensions: TermDimensions,
        options: SessionOptions,
        event_notify: Arc<Notify>,
    ) -> Result<HostedSession, String>;
}

/// Link between a hosted session's pane and the daemon (ADR 0006). Views
/// render it and offer [`Self::recovery`]; they derive nothing themselves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostedLink {
    /// Attached and streaming.
    Live,
    /// The link owner is restoring the connection.
    Reconnecting,
    /// A host process exists but this view is not attached: it does not answer.
    Detached,
    /// No host is running: the session ended with it.
    HostStopped,
    /// A host runs but no longer knows the session (it was restarted).
    SessionLost,
    /// The running host speaks another protocol (ADR 0006). Restarting an
    /// older host ends `sessions` sessions; a newer one is left alone.
    Incompatible {
        host_build: String,
        sessions: u32,
        direction: SkewDirection,
    },
    /// The SSH connection behind the session dropped.
    SshLost { reason: String },
}

/// Which kind of connection screen a pane shows (ADR 0004).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkPhase {
    /// The link is being (re)established.
    Connecting,
    /// No host is running.
    HostStopped,
    /// The host runs but the session is gone.
    SessionEnded,
    /// The host speaks another protocol.
    Incompatible,
}

/// Title and detail of the connection screen of one [`HostedLink`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkScreen {
    pub phase: LinkPhase,
    /// The registered problem; its title is the screen title.
    pub spec: &'static labonair_problems::ProblemSpec,
    pub detail: String,
}

impl HostedLink {
    /// The connection screen this state calls for. `None` for `Live`, and for
    /// `SshLost`, which has its own SSH card.
    pub fn screen(&self) -> Option<LinkScreen> {
        let (phase, spec, detail) = match self {
            Self::Live | Self::SshLost { .. } => return None,
            Self::Reconnecting => (
                LinkPhase::Connecting,
                &problems::HOST_RECONNECTING,
                "Waiting for the background host.".into(),
            ),
            Self::Detached => (
                LinkPhase::Connecting,
                &problems::HOST_DETACHED,
                "The host process does not answer. Restarting it ends its sessions.".into(),
            ),
            Self::HostStopped => (
                LinkPhase::HostStopped,
                &problems::HOST_STOPPED,
                "The session ended with it. The pane reattaches by itself when the host runs \
                 again."
                    .into(),
            ),
            Self::SessionLost => (
                LinkPhase::SessionEnded,
                &problems::SESSION_ENDED,
                "The background host no longer has this session. Resume to continue in a new shell with the previous scrollback.".into(),
            ),
            Self::Incompatible {
                host_build,
                sessions,
                direction,
            } => (
                LinkPhase::Incompatible,
                &problems::HOST_INCOMPATIBLE,
                format!(
                    "{} Host version {host_build}, app version {}.",
                    direction.notice(*sessions),
                    env!("CARGO_PKG_VERSION")
                ),
            ),
        };
        Some(LinkScreen {
            phase,
            spec,
            detail,
        })
    }

    /// The registered command that gets the pane out of this state, with its
    /// button label. `SshLost` is recovered by the SSH reconnect surface.
    pub fn recovery(&self) -> Option<(CommandId, &'static str)> {
        match self {
            Self::Live | Self::SshLost { .. } => None,
            Self::Reconnecting | Self::Detached => {
                Some((command_ids::RECONNECT_TO_HOST, "Reconnect"))
            }
            // The host is not running: starting it is part of the recovery.
            Self::HostStopped => Some((
                command_ids::START_HOST_NEW_SHELL,
                "Start host + resume session",
            )),
            // The host runs: only the shell is replaced, with the old
            // scrollback and directory (ADR 0004).
            Self::SessionLost => Some((command_ids::START_HOST_NEW_SHELL, "Resume session")),
            Self::Incompatible { direction, .. } if direction.can_restart() => {
                Some((command_ids::RESTART_BACKGROUND_HOST, "Restart host"))
            }
            // A newer server is never restarted from an older app.
            Self::Incompatible { .. } => None,
        }
    }
}

/// Shared-view status for one hosted terminal attachment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HostedAttachmentStatus {
    pub attached_count: u32,
    pub controls_resize: bool,
}

/// A session living in the detached session host, as listed by the daemon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackgroundSession {
    pub id: u64,
    /// Tag the app set at creation (the pane's scrollback uuid).
    pub pane_tag: Option<String>,
    /// Key under which the detached host persists this session's scrollback.
    pub persist_key: String,
    pub label: Option<String>,
    pub cwd: Option<String>,
    pub title: Option<String>,
    pub exited: bool,
    /// Some client holds the session right now.
    pub attached: bool,
    /// Active terminal views on the host.
    pub attached_count: u32,
    /// Name of the foreground job when it is not the shell.
    pub foreground: Option<String>,
    /// The host recreated this session from its snapshot after a restart
    /// (ADR 0008); its wire id is new.
    pub restored: bool,
}

/// What the registry needs from the daemon connection of one hosted session.
pub trait HostedControl: Send + Sync {
    /// The daemon's id for the session (persisted for restore).
    fn host_session_id(&self) -> u64;
    fn link(&self) -> HostedLink;
    /// The pane's restore key (its scrollback uuid), when the session has one.
    fn restore_key(&self) -> Option<String> {
        None
    }
    fn attachment_status(&self) -> Option<HostedAttachmentStatus> {
        None
    }
    fn request_resize_control(&self) -> Result<(), String> {
        Err("terminal resize control is unavailable".into())
    }
    /// Refused-request messages (once each) the user should see; drained.
    fn take_notices(&self) -> Vec<String> {
        Vec::new()
    }
    /// Start reconnecting (without starting a host); progress shows in
    /// [`Self::link`].
    fn reattach(&self) -> Result<(), String>;
    /// The foreground job other than the shell (cached, no per-call IPC).
    fn foreground(&self) -> Option<ForegroundProcess>;
    /// An explicit global stop was requested for this hosted session.
    fn kill(&self);
    /// The local view was closed. The session remains in the detached host.
    fn detach(&self);
}

/// The backend of a hosted session: the local render emulator plus the
/// control surface towards the daemon.
pub struct HostedSession {
    pub(crate) remote: RemoteSession,
    pub(crate) control: Arc<dyn HostedControl>,
}

impl HostedSession {
    pub fn new(remote: RemoteSession, control: Arc<dyn HostedControl>) -> Self {
        Self { remote, control }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_link_state_maps_to_one_screen_phase() {
        let phase = |link: HostedLink| link.screen().map(|screen| screen.phase);
        assert_eq!(phase(HostedLink::Live), None);
        assert_eq!(phase(HostedLink::SshLost { reason: "x".into() }), None);
        assert_eq!(phase(HostedLink::Reconnecting), Some(LinkPhase::Connecting));
        assert_eq!(phase(HostedLink::Detached), Some(LinkPhase::Connecting));
        assert_eq!(phase(HostedLink::HostStopped), Some(LinkPhase::HostStopped));
        assert_eq!(
            phase(HostedLink::SessionLost),
            Some(LinkPhase::SessionEnded)
        );
        let incompatible = HostedLink::Incompatible {
            host_build: "0.9".into(),
            sessions: 3,
            direction: SkewDirection::HostOlder,
        };
        let screen = incompatible.screen().expect("screen");
        assert_eq!(screen.phase, LinkPhase::Incompatible);
        assert!(screen.detail.contains("0.9") && screen.detail.contains("3 sessions"));
        assert!(incompatible.recovery().is_some());
        let app_older = HostedLink::Incompatible {
            host_build: "9.9".into(),
            sessions: 3,
            direction: SkewDirection::AppOlder,
        };
        assert!(app_older
            .screen()
            .expect("screen")
            .detail
            .contains("Update Labonair."));
        assert!(
            app_older.recovery().is_none(),
            "no restart for a newer host"
        );
        assert!(HostedLink::Reconnecting
            .screen()
            .is_some_and(|screen| screen.detail.contains("Waiting for the background host")));
    }

    #[test]
    fn a_screen_always_offers_a_way_out_except_ssh_live_and_app_older() {
        for link in [
            HostedLink::Reconnecting,
            HostedLink::Detached,
            HostedLink::HostStopped,
            HostedLink::SessionLost,
            HostedLink::Incompatible {
                host_build: "x".into(),
                sessions: 0,
                direction: SkewDirection::HostOlder,
            },
        ] {
            assert!(
                link.screen().is_some() && link.recovery().is_some(),
                "{link:?}"
            );
        }
        assert!(HostedLink::Live.recovery().is_none());
    }
}
