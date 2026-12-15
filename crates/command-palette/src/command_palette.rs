// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! `labonair-command-palette` — the `Cmd+P` command palette plus the
//! command / keyboard-shortcut model shared with the (future) `keymap.json`.
//!
//! The view is generic over [`PaletteWorkspace`] / [`labonair_ui_kit::UiTheme`];
//! the concrete `Workspace` / `ThemeStore` impls live in `crates/shell`.
//!
//! The palette is presentation only (ADR 0005): commands and pages are
//! published by their owner crates through `labonair-command-palette-core`
//! registries, and every row action leaves as an opaque
//! registered command ids with their row-owned arguments.
//!
//! Layout:
//! * `model` — the data the palette consumes and the event it emits.
//! * `rows` — pure row building (filtering, ranking, grouping), unit-tested.
//! * `recent` — the persisted most-recently-used list.
//! * `settings_read` — the palette's slice of the layered settings.
//! * `view` — the modal overlay: navigation, keyboard, presentation.

mod learning;
mod model;
mod persistence;
mod recent;
mod rows;
mod settings_read;
mod smart_search;
mod view;

pub mod command_provider;

pub use labonair_command_palette_core::{
    CommandSubmenu, SubmenuAction, SubmenuDescriptor, SubmenuItem, SubmenuProvider,
    SubmenuRegistry, SubmenuSecondary, SubmenuSnapshot,
};
pub use labonair_commands_core::{
    CommandContext, CommandDescriptor, CommandIcon, CommandId, CommandRegistryError,
};

pub use model::{Command, DynamicRows, PaletteData, PaletteEvent};
pub use view::CommandPalette;
