// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Stable ids for commands owned by the theme capability.

use labonair_commands_core::CommandId;

pub const INSTALL: CommandId = CommandId::new("theme::Install");
pub const UNINSTALL: CommandId = CommandId::new("theme::Uninstall");
pub const CREATE: CommandId = CommandId::new("theme::Create");
pub const RELOAD: CommandId = CommandId::new("theme::Reload");
