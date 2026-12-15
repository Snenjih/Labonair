// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Settings-UI-owned command execution contributions.

use std::rc::Rc;

use gpui::Task;
use labonair_commands::{Commands, Handler};
use labonair_commands_core::CommandRegistryError;
use serde_json::Value;

/// Register the settings window entry point owned by this UI sibling.
pub fn register_commands(commands: &mut Commands) -> Result<(), CommandRegistryError> {
    let open: Handler = Rc::new(|_call, cx| {
        super::open_settings_window(None, cx);
        Task::ready(Ok(Value::Null))
    });
    commands.register(labonair_settings::command_provider::open_descriptor(), open)
}
