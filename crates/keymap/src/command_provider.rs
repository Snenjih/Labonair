// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Keymap-owned command metadata.

use labonair_commands_core::{
    Access, CommandDescriptor, CommandIcon, CommandId, ResultSchema, Scope,
};
use serde_json::Value;

use crate::file::EffectiveBinding;

/// The keymap capability owns the discoverable entry point for editing the
/// user's keymap. The shell routes it to the Keymap page in Settings.
#[derive(Clone, Copy, Debug, Default)]
pub struct KeymapCommandProvider;

pub const LIST: CommandId = CommandId::new("keymap::List");

pub fn open_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(
        CommandId::new("keymap::OpenKeymap"),
        "Open Keymap",
        "Keymap",
    )
    .with_search_terms(&["keyboard shortcuts", "key bindings", "edit shortcuts"])
    .with_default_binding("cmd-shift-/", None)
    .with_icon(CommandIcon::Edit)
    .with_access(Access::Change)
    .with_scope(Scope::App)
    .with_result(ResultSchema::none())
}

pub fn list_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(LIST, "Keymap: List", "Automation")
        .without_palette_row()
        .with_access(Access::Read)
        .with_scope(Scope::App)
        .with_result(ResultSchema::array(ResultSchema::object([
            ("keystrokes", ResultSchema::string()),
            ("command", ResultSchema::string()),
            ("args", ResultSchema::any()),
            ("argument", ResultSchema::any()),
            ("context", ResultSchema::any()),
            ("mode", ResultSchema::any()),
            ("exclusive", ResultSchema::boolean()),
            ("source", ResultSchema::string()),
        ])))
}

pub fn binding_rows(bindings: Vec<EffectiveBinding>) -> Vec<Value> {
    bindings
        .into_iter()
        .map(|binding| {
            serde_json::json!({
                "keystrokes": binding.keystrokes,
                "command": binding.action,
                "args": binding.params,
                "argument": binding.arg,
                "context": binding.context,
                "mode": binding.mode,
                "exclusive": binding.exclusive,
                "source": format!("{:?}", binding.source)
            })
        })
        .collect()
}

impl KeymapCommandProvider {
    pub fn commands(&self) -> Vec<CommandDescriptor> {
        vec![open_descriptor()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keymap_list_descriptor_is_a_hidden_app_query() {
        let descriptor = list_descriptor();
        assert_eq!(descriptor.id, LIST);
        assert_eq!(descriptor.access, Access::Read);
        assert_eq!(descriptor.scope, Scope::App);
        assert!(descriptor.palette_hidden);
    }

    #[test]
    fn keymap_provider_owns_keymap_editor_entrypoint() {
        let command = KeymapCommandProvider.commands()[0].clone();
        assert_eq!(command.id, CommandId::new("keymap::OpenKeymap"));
        assert_eq!(
            command
                .default_bindings
                .first()
                .map(|b| b.keystrokes.as_str()),
            Some("cmd-shift-/")
        );
    }
}
