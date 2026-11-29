// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! `labonair-command-palette` — the `Cmd+P` command palette plus the
//! command / keyboard-shortcut model shared with the (future) `keymap.json`.
//!
//! The view is generic over [`PaletteWorkspace`] / [`labonair_ui_kit::UiTheme`];
//! the concrete `Workspace` / `ThemeStore` impls live in `crates/shell`.
//!
//! The palette is presentation only (ADR 0018): commands and pages are
//! published by their owner crates through `labonair-command-palette-core`
//! registries, and every row action leaves as an opaque
//! [`PaletteAction`] routed to its owner.
//!
//! Layout:
//! * `model` — the data the palette consumes and the event it emits.
//! * `rows` — pure row building (filtering, ranking, grouping), unit-tested.
//! * `fuzzy` — the `SearchMode` matcher.
//! * `recent` — the persisted most-recently-used list.
//! * `settings_read` — the palette's slice of the layered settings.
//! * `view` — the modal overlay: navigation, keyboard, presentation.

mod fuzzy;
mod learning;
mod model;
mod persistence;
mod recent;
mod rows;
mod settings_read;
mod smart_search;
mod view;

pub mod command_provider;

pub use fuzzy::{match_score, SearchMode};
pub use labonair_command_palette_core::{
    canonical_action_name, compatibility_action_names, known_action_names, CommandContext,
    CommandDescriptor, CommandIcon, CommandId, CommandProvider, CommandRegistry,
    CommandRegistryError, CommandSubmenu, PaletteAction, SubmenuAction, SubmenuDescriptor,
    SubmenuItem, SubmenuProvider, SubmenuRegistry, SubmenuSecondary, SubmenuSnapshot,
};
pub use labonair_keymap::keystroke_tokens;

/// GPUI-facing publication of the effective keymap. The keymap domain stays
/// UI-free; this wrapper is an adapter consumed by palette/statusbar views.
#[derive(Debug, Clone, Default)]
pub struct KeybindDisplay {
    /// Canonical display lookup keyed by the command identity.
    pub by_command: std::collections::HashMap<CommandId, Option<String>>,
}

impl KeybindDisplay {
    /// Return display tokens for a command. `None` in the map means explicitly
    /// unbound; an absent entry uses the supplied descriptor fallback.
    pub fn keys_for(&self, command: CommandId, fallback: Option<&str>) -> Vec<String> {
        let binding = match self.by_command.get(&command) {
            Some(binding) => binding.as_deref(),
            None => fallback,
        };
        binding
            .map(labonair_keymap::keystroke_tokens)
            .unwrap_or_default()
    }
}

impl gpui::Global for KeybindDisplay {}
pub use model::{
    context_of, Command, DynamicRows, PaletteData, PaletteEvent, PaletteTabKind, PaletteTabRow,
    PaletteWorkspace,
};
pub use view::CommandPalette;
