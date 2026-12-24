// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The `SshUi` controller: the SSH-facing entities of the window (connect
//! prompts, port forwards) and the bridge that turns connection events into
//! typed `Workspace` calls.

use gpui::Entity;

use crate::port_forwards::PortForwards;
use crate::ssh_connect::SshConnect;
use crate::ssh_event_bridge::SshEventBridge;

pub(crate) struct SshUi {
    pub(crate) connect: Entity<SshConnect>,
    pub(crate) port_forwards: Entity<PortForwards>,
    /// The connect prompt was visible at the last render, so focus moves to it
    /// only when it appears.
    pub(crate) prompt_shown: bool,
    /// Injected SSH connection-event source → UI bridge. The source owns
    /// transport translation; Workspace receives typed events only.
    pub(crate) _event_bridge: Entity<SshEventBridge>,
}
