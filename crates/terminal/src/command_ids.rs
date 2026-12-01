// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Terminal-owned command ids of the background host surface (ADR 0018,
//! ADR 0029). Defined here, not in `labonair-command-palette-core`.

use labonair_command_palette_core::CommandId;

pub const KILL_SESSION: CommandId = CommandId::new("terminal::KillSession");
pub const DETACH: CommandId = CommandId::new("terminal::Detach");
pub const TAKE_RESIZE_CONTROL: CommandId = CommandId::new("terminal::TakeResizeControl");
pub const RECONNECT_TO_HOST: CommandId = CommandId::new("terminal::ReconnectToHost");
pub const SHOW_HOST_STATUS: CommandId = CommandId::new("terminal::ShowHostStatus");
pub const REMOVE_EXITED_BACKGROUND_SESSIONS: CommandId =
    CommandId::new("terminal::RemoveExitedBackgroundSessions");
