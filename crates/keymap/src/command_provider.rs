// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Keymap-owned command metadata.

use labonair_command_palette_core::{CommandDescriptor, CommandIcon, CommandId, CommandProvider};

/// The keymap capability owns the discoverable entry point for editing the
/// user's keymap. Opening the surface (a workspace tab) is an execution
/// concern of the tab owner (`labonair-workspace`); this crate only publishes
/// the command metadata. The command ID remains `CommandId::OpenKeymapJson`.
#[derive(Clone, Copy, Debug, Default)]
pub struct KeymapCommandProvider;

impl CommandProvider for KeymapCommandProvider {
    fn commands(&self) -> Vec<CommandDescriptor> {
        vec![
            CommandDescriptor::new(CommandId::OpenKeymapJson, "Open Keymap", "Keymap")
                .with_search_terms(&["keyboard shortcuts", "key bindings", "edit shortcuts"])
                .with_default_binding("cmd-shift-/", None)
                .with_icon(CommandIcon::Edit),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keymap_provider_owns_keymap_editor_entrypoint() {
        let command = KeymapCommandProvider.commands()[0].clone();
        assert_eq!(command.id, CommandId::OpenKeymapJson);
        assert_eq!(
            command
                .default_bindings
                .first()
                .map(|b| b.keystrokes.as_str()),
            Some("cmd-shift-/")
        );
    }
}
