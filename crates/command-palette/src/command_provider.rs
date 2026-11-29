// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Executable command contributions owned by the command-palette module.
//!
//! The palette UI does not know how the application presents its modal. The
//! composition root injects that small host operation while this module keeps
//! ownership of the palette command identity and executable contribution.

use std::rc::Rc;

use gpui::{App, Window};
use labonair_command_palette_core::{CommandDescriptor, CommandIcon, CommandId, CommandProvider};
use labonair_command_palette_runtime::CommandHandlerRegistry;

/// Host operation used to show or hide the command-palette modal.
pub type ToggleHandler = Rc<dyn Fn(&mut Window, &mut App)>;
/// Host operation that clears both command-palette history files.
pub type ClearHistoryHandler = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(Clone)]
pub struct PaletteHandlers {
    pub toggle: ToggleHandler,
    pub clear_history: ClearHistoryHandler,
}

/// Stable palette-owned identity for the history-clear action.
pub const CLEAR_HISTORY_COMMAND_ID: CommandId = CommandId::new("command_palette::ClearHistory");

#[derive(Clone, Copy, Debug, Default)]
pub struct PaletteHistoryCommandProvider;

impl CommandProvider for PaletteHistoryCommandProvider {
    fn commands(&self) -> Vec<CommandDescriptor> {
        vec![CommandDescriptor::new(
            CLEAR_HISTORY_COMMAND_ID,
            "Clear Command Palette History",
            "Settings",
        )
        .with_search_terms(&["clear recent commands", "forget command history"])
        .with_icon(CommandIcon::Trash)]
    }
}

/// Register command-palette-owned executable handlers.
pub fn register_handlers(registry: &mut CommandHandlerRegistry, handlers: PaletteHandlers) {
    let PaletteHandlers {
        toggle,
        clear_history,
    } = handlers;
    registry
        .register(CommandId::OpenCommandPalette, move |window, cx| {
            toggle(window, cx);
        })
        .expect("command palette handler must have a unique id");
    registry
        .register(CLEAR_HISTORY_COMMAND_ID, move |window, cx| {
            clear_history(window, cx);
        })
        .expect("command palette history handler must have a unique id");
}
