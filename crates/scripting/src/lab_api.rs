// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The `lab` table exposed to user scripts, one module per capability group.

mod callbacks;
mod environment;
mod host;
mod staged;

use super::*;

pub(super) fn install(
    lua: &Lua,
    lab: &mlua::Table,
    host_sender: &SyncSender<ScriptHostRequest>,
    host_deadline: &Arc<Mutex<Option<Instant>>>,
    contribution: &Arc<Mutex<ScriptContribution>>,
    callback_table: &mlua::Table,
    active_callbacks: &Arc<Mutex<std::collections::BTreeSet<String>>>,
) -> Result<(), ScriptError> {
    host::install(lua, lab, host_sender, host_deadline)?;
    callbacks::install(lua, lab, contribution, callback_table, active_callbacks)?;
    environment::install(lua, lab)?;
    staged::install(lua, lab, contribution)
}
