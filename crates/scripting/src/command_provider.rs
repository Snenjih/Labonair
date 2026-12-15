// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Descriptors for scripting-owned commands.

use labonair_commands_core::{Access, CommandDescriptor, CommandId, Scope};

pub const OPEN_INIT_LUA: CommandId = CommandId::new("ext_labonair::OpenInitLua");

pub fn open_init_lua_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(OPEN_INIT_LUA, "Open init.lua", "Scripting")
        .with_search_terms(&["user script", "safe mode", "configuration"])
        .with_access(Access::Change)
        .with_scope(Scope::App)
}
