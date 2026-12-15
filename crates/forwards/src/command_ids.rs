// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Stable command identities for port forwards and jump routes.

use labonair_commands_core::CommandId;

pub const NEW: CommandId = CommandId::new("forwards::New");
pub const TOGGLE: CommandId = CommandId::new("forwards::Toggle");
pub const START: CommandId = CommandId::new("forwards::Start");
pub const START_SAVED: CommandId = CommandId::new("forwards::StartSaved");
pub const STOP: CommandId = CommandId::new("forwards::Stop");
pub const STOP_ALL: CommandId = CommandId::new("forwards::StopAll");
pub const MANAGE: CommandId = CommandId::new("forwards::Manage");
pub const DELETE: CommandId = CommandId::new("forwards::Delete");
pub const OPEN_IN_BROWSER: CommandId = CommandId::new("forwards::OpenInBrowser");
pub const COPY_ADDRESS: CommandId = CommandId::new("forwards::CopyAddress");
pub const EDIT_JUMP_ROUTE: CommandId = CommandId::new("connections::EditJumpRoute");
pub const OPEN_SSH_VIA: CommandId = CommandId::new("connections::OpenSshVia");
