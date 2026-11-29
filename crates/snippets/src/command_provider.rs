// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Snippets-owned command metadata.

use labonair_command_palette_core::{
    CommandDescriptor, CommandIcon, CommandId, CommandProvider, CommandSubmenu, PaletteAction,
    SubmenuAction, SubmenuDescriptor, SubmenuItem, SubmenuSnapshot,
};

/// Palette action owner name of the snippets capability.
pub const PALETTE_OWNER: &str = "snippets";
const RUN_SNIPPET: &str = "run-snippet";

/// Row action running the snippet `id` with its default execution mode.
pub fn run_snippet_action(id: &str) -> SubmenuAction {
    SubmenuAction::Owner(PaletteAction::new(PALETTE_OWNER, RUN_SNIPPET).with_arg(id))
}

/// Decode a [`run_snippet_action`] into the snippet id.
pub fn decode_run_snippet(action: &PaletteAction) -> Option<&str> {
    action
        .is(PALETTE_OWNER, RUN_SNIPPET)
        .then(|| action.arg(0))
        .flatten()
}

#[derive(Clone, Copy, Debug, Default)]
pub struct SnippetsCommandProvider;

pub fn snippets_submenu(
    rows: impl IntoIterator<Item = (String, String, String)>,
) -> SubmenuSnapshot {
    SubmenuSnapshot {
        descriptor: SubmenuDescriptor::new("snippets", "Snippets", CommandSubmenu::Snippets)
            .with_icon(CommandIcon::Command)
            .with_empty_hint("No snippets saved yet"),
        items: rows
            .into_iter()
            .map(|(id, title, mode)| {
                SubmenuItem::new(id.clone(), title, run_snippet_action(&id))
                    .with_subtitle(mode)
                    .with_search_terms(&["snippet", "code snippet"])
            })
            .collect(),
    }
}

impl CommandProvider for SnippetsCommandProvider {
    fn commands(&self) -> Vec<CommandDescriptor> {
        vec![
            CommandDescriptor::new(
                CommandId::OpenSnippetsPanel,
                "Open Snippets Panel",
                "Snippets",
            )
            .with_icon(CommandIcon::Command),
            CommandDescriptor::new(CommandId::RunSnippet, "Run Snippet…", "Snippets")
                .with_search_terms(&["insert snippet", "code snippet", "run code"])
                .with_icon(CommandIcon::Command)
                .with_submenu(CommandSubmenu::Snippets),
        ]
    }
}
