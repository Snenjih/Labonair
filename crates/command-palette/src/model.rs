// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Data the palette consumes and the event it emits. Everything here is plain
//! data (no view state), so row building and host composition can be tested
//! without a window.

use std::rc::Rc;

use labonair_command_palette_core::{CommandSubmenu, SubmenuItem, SubmenuRegistry};
use labonair_commands_core::{
    CommandContext, CommandDescriptor, CommandError, CommandIcon, CommandId, CommandTarget,
    PreviewRequest,
};
use labonair_ui_kit::IconName;
use serde_json::Value;

/// The palette's presentation model of a registered command.
#[derive(Clone, Debug)]
pub struct Command {
    pub id: CommandId,
    pub title: String,
    pub section: String,
    pub aliases: Vec<String>,
    pub search_terms: Vec<String>,
    /// Empty = always available; otherwise only when the active context is
    /// listed.
    pub contexts: Vec<CommandContext>,
    /// First owner-contributed default binding, used before the shell has
    /// published a runtime snapshot (for example in isolated palette tests).
    pub default_binding: Option<String>,
    /// Leading icon.
    pub icon: IconName,
}

impl Command {
    /// Adapt the UI-free descriptor into the palette's presentation model.
    pub fn from_descriptor(descriptor: CommandDescriptor) -> Self {
        Self {
            id: descriptor.id,
            title: descriptor.title,
            section: descriptor.section,
            aliases: descriptor.aliases,
            search_terms: descriptor.search_terms,
            contexts: descriptor.contexts,
            default_binding: descriptor
                .default_bindings
                .first()
                .map(|binding| binding.keystrokes.clone()),
            icon: icon_for(descriptor.icon),
        }
    }

    /// Whether the command is offered in `context` (`None` = no active tab
    /// context, so only context-free commands).
    pub fn is_available_in(&self, context: Option<CommandContext>) -> bool {
        match context {
            None => self.contexts.is_empty(),
            Some(active) => self.contexts.is_empty() || self.contexts.contains(&active),
        }
    }
}

/// Map the UI-free icon hint onto the ui-kit icon set.
pub(crate) fn icon_for(icon: CommandIcon) -> IconName {
    match icon {
        CommandIcon::Terminal => IconName::Terminal,
        CommandIcon::File => IconName::File,
        CommandIcon::Copy => IconName::Copy,
        CommandIcon::Close => IconName::Close,
        CommandIcon::ChevronRight => IconName::ChevronRight,
        CommandIcon::ChevronDown => IconName::ChevronDown,
        CommandIcon::Trash => IconName::Trash,
        CommandIcon::Server => IconName::Server,
        CommandIcon::Folder => IconName::Folder,
        CommandIcon::Search => IconName::MagnifyingGlass,
        CommandIcon::PanelLeft => IconName::PanelLeft,
        CommandIcon::Square => IconName::Square,
        CommandIcon::Sparkles => IconName::Sparkle,
        CommandIcon::Plus => IconName::Plus,
        CommandIcon::Minus => IconName::Dash,
        CommandIcon::Refresh => IconName::RotateCw,
        CommandIcon::Command => IconName::Command,
        CommandIcon::GitBranch => IconName::GitBranch,
        CommandIcon::Edit => IconName::Pencil,
        CommandIcon::FileCode => IconName::FileCode,
        CommandIcon::Eye => IconName::Eye,
        CommandIcon::Check => IconName::Check,
        CommandIcon::PanelTop => IconName::PanelTop,
        CommandIcon::PanelBottom => IconName::PanelBottom,
        CommandIcon::Download => IconName::Download,
        CommandIcon::Palette => IconName::Palette,
        CommandIcon::SplitRight => IconName::SplitRight,
        CommandIcon::SplitDown => IconName::SplitDown,
    }
}

/// Emitted when the user picks something in the palette. The host shell
/// handles it.
#[derive(Clone, Debug)]
pub enum PaletteEvent {
    Run {
        id: CommandId,
        args: Value,
        target: CommandTarget,
    },
    Preview(PreviewRequest),
    PreviewReset(PreviewRequest),
    /// Result of clearing local palette history; routed through Notifications.
    HistoryCleared(Result<(), String>),
}

/// Live application state the palette needs. The host builds this once when
/// the palette opens and hands it over via `CommandPalette::set_data`. Volatile
/// domain lists are immutable snapshots in [`SubmenuRegistry`]; the palette
/// does not read feature entities or assemble feature-specific rows.
#[derive(Clone, Debug, Default)]
pub struct PaletteData {
    /// Snapshot of the composition-root command registry.
    pub commands: Vec<Command>,
    /// Runtime-backed submenu snapshots supplied by the owning capabilities.
    pub submenus: SubmenuRegistry,
    /// Optional owner hook producing query-aware rows for multi-step pages:
    /// `(submenu, carried picks, query) -> rows`.
    pub dynamic_rows: Option<DynamicRows>,
}

impl PaletteData {
    pub fn resolve_page(&self, id: &str) -> Result<CommandSubmenu, CommandError> {
        self.submenus
            .iter()
            .find(|snapshot| snapshot.descriptor.id == id)
            .map(|snapshot| snapshot.descriptor.submenu)
            .ok_or_else(|| CommandError::bad_args(format!("unknown command-palette page `{id}`")))
    }
}

/// Shared handle of the dynamic-row hook (see [`PaletteData::dynamic_rows`]).
#[derive(Clone)]
pub struct DynamicRows(pub Rc<DynamicRowsFn>);

/// `(submenu, carried previous pick, query) -> rows`.
pub(crate) type DynamicRowsFn = dyn Fn(CommandSubmenu, &[String], &str) -> Vec<SubmenuItem>;

impl std::fmt::Debug for DynamicRows {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DynamicRows")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use labonair_command_palette_core::{SubmenuDescriptor, SubmenuSnapshot};
    use labonair_commands_core::CommandErrorCode;

    #[test]
    fn descriptor_metadata_is_adapted_for_the_view() {
        let command = Command::from_descriptor(
            CommandDescriptor::new(
                CommandId::new("pane::SplitRight"),
                "Split Pane Right",
                "Layout",
            )
            .with_contexts(&[CommandContext::Terminal]),
        );
        assert_eq!(command.title, "Split Pane Right");
        assert!(command.is_available_in(Some(CommandContext::Terminal)));
        assert!(!command.is_available_in(None));
        assert!(!command.is_available_in(Some(CommandContext::Editor)));
    }

    #[test]
    fn open_page_opens_the_named_page() {
        let mut submenus = SubmenuRegistry::default();
        assert!(submenus
            .register(SubmenuSnapshot {
                descriptor: SubmenuDescriptor::new(
                    "language",
                    "Language",
                    CommandSubmenu::EditorLanguage,
                ),
                items: Vec::new(),
            })
            .is_ok());
        let data = PaletteData {
            submenus,
            ..Default::default()
        };

        assert!(matches!(
            data.resolve_page("language"),
            Ok(CommandSubmenu::EditorLanguage)
        ));
    }

    #[test]
    fn open_page_with_unknown_page_is_bad_args() {
        let error = PaletteData::default()
            .resolve_page("missing")
            .expect_err("unknown palette page must be rejected");

        assert_eq!(error.code, CommandErrorCode::BadArgs);
    }
}
