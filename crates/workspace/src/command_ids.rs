// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Workspace-owned command ids for Spaces and session persistence (ADR 0018,
//! ADR 0029). The persisted names are the identity; they are defined here, not
//! in `labonair-command-palette-core`.

use labonair_command_palette_core::{CommandId, CommandSubmenu};

pub const SPACE_NEW: CommandId = CommandId::new("space::New");
pub const SPACE_SWITCH: CommandId = CommandId::new("space::Switch");
pub const SPACE_JOIN: CommandId = CommandId::new("space::Join");
pub const SPACE_RENAME: CommandId = CommandId::new("space::Rename");
pub const SPACE_CLOSE: CommandId = CommandId::new("space::Close");
pub const SESSION_SAVE_NOW: CommandId = CommandId::new("session::SaveNow");
pub const TOGGLE_SESSION_RESTORE: CommandId = CommandId::new("workspace::ToggleSessionRestore");

/// Pages of the Spaces pickers.
pub const SPACES_SWITCH_PAGE: CommandSubmenu = CommandSubmenu::new("spaces-switch");
pub const SPACES_JOIN_PAGE: CommandSubmenu = CommandSubmenu::new("spaces-join");
