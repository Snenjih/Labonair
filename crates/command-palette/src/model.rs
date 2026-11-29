// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Data the palette consumes and the event it emits. Everything here is plain
//! data (no view state), so row building and host composition can be tested
//! without a window.

use std::rc::Rc;

use gpui::App;
use labonair_command_palette_core::{
    CommandContext, CommandDescriptor, CommandIcon, CommandId, CommandSubmenu, PaletteAction,
    SubmenuItem, SubmenuRegistry,
};
use labonair_ui_kit::IconName;

/// The tab-kind surface [`context_of`] maps to a [`CommandContext`]. The
/// palette crate owns this enum so it never has to name `crates/ui`'s
/// `TabKind`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PaletteTabKind {
    Workspace,
    Editor,
    Diff,
    Sftp,
    Home,
    /// Any other tab kind — maps to no context.
    Other,
}

/// One open tab, as the host workspace exposes it.
#[derive(Clone, Debug)]
pub struct PaletteTabRow {
    pub id: u64,
    pub label: String,
    pub kind_title: String,
    pub is_ssh: bool,
}

/// The workspace surface the palette view reads.
pub trait PaletteWorkspace {
    /// The active tab's [`CommandContext`], if it maps to one.
    fn palette_active_context(&self, cx: &App) -> Option<CommandContext>;
    /// Every open tab.
    fn palette_tab_rows(&self, cx: &App) -> Vec<PaletteTabRow>;
}

/// Map the active palette tab to the registry context used for filtering.
pub fn context_of(kind: PaletteTabKind, is_ssh: bool) -> Option<CommandContext> {
    Some(match kind {
        PaletteTabKind::Workspace if is_ssh => CommandContext::SshTerminal,
        PaletteTabKind::Workspace => CommandContext::Terminal,
        PaletteTabKind::Editor => CommandContext::Editor,
        PaletteTabKind::Diff => CommandContext::Diff,
        PaletteTabKind::Sftp => CommandContext::Sftp,
        PaletteTabKind::Home => CommandContext::Home,
        PaletteTabKind::Other => return None,
    })
}

/// The palette's presentation model of a registered command.
#[derive(Clone, Debug)]
pub struct Command {
    pub id: CommandId,
    pub title: String,
    pub section: String,
    pub aliases: Vec<String>,
    pub search_terms: Vec<String>,
    /// Empty = always available; otherwise only when the active context is
    /// listed (reference `filterByContext`).
    pub contexts: Vec<CommandContext>,
    /// First owner-contributed default binding, used before the shell has
    /// published a runtime snapshot (for example in isolated palette tests).
    pub default_binding: Option<String>,
    /// Leading icon.
    pub icon: IconName,
    /// If set, picking this row navigates to a sub-page instead of running.
    pub sub_page: Option<CommandSubmenu>,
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
            sub_page: descriptor.submenu,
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
        CommandIcon::Close => IconName::X,
        CommandIcon::ChevronRight => IconName::ChevronRight,
        CommandIcon::ChevronDown => IconName::ChevronDown,
        CommandIcon::Trash => IconName::Trash,
        CommandIcon::Server => IconName::Server,
        CommandIcon::Folder => IconName::Folder,
        CommandIcon::Search => IconName::Search,
        CommandIcon::PanelLeft => IconName::PanelLeft,
        CommandIcon::Square => IconName::Square,
        CommandIcon::Sparkles => IconName::Sparkles,
        CommandIcon::Plus => IconName::Plus,
        CommandIcon::Minus => IconName::Minus,
        CommandIcon::Refresh => IconName::Refresh,
        CommandIcon::Command => IconName::Command,
        CommandIcon::GitBranch => IconName::GitBranch,
        CommandIcon::Edit => IconName::SquarePen,
        CommandIcon::FileCode => IconName::FileCode,
        CommandIcon::Eye => IconName::Eye,
        CommandIcon::Check => IconName::SquareCheck,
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
    Run(CommandId),
    /// A row action or a live-preview request. The palette does not interpret
    /// this value; the composition root routes it to the owner-registered
    /// handler by [`PaletteAction::owner`].
    Action(PaletteAction),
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
    /// `(submenu, carried previous pick, query) -> rows`.
    pub dynamic_rows: Option<DynamicRows>,
}

/// Shared handle of the dynamic-row hook (see [`PaletteData::dynamic_rows`]).
#[derive(Clone)]
pub struct DynamicRows(pub Rc<DynamicRowsFn>);

/// `(submenu, carried previous pick, query) -> rows`.
pub type DynamicRowsFn = dyn Fn(CommandSubmenu, &str, &str) -> Vec<SubmenuItem>;

impl std::fmt::Debug for DynamicRows {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DynamicRows")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn context_of_maps_tab_kinds() {
        assert_eq!(
            context_of(PaletteTabKind::Workspace, false),
            Some(CommandContext::Terminal)
        );
        assert_eq!(
            context_of(PaletteTabKind::Workspace, true),
            Some(CommandContext::SshTerminal)
        );
        assert_eq!(
            context_of(PaletteTabKind::Editor, false),
            Some(CommandContext::Editor)
        );
        assert_eq!(context_of(PaletteTabKind::Other, false), None);
    }

    #[test]
    fn descriptor_metadata_is_adapted_for_the_view() {
        let command = Command::from_descriptor(
            CommandDescriptor::new(CommandId::SplitRight, "Split Pane Right", "Layout")
                .with_contexts(&[CommandContext::Terminal]),
        );
        assert_eq!(command.title, "Split Pane Right");
        assert!(command.is_available_in(Some(CommandContext::Terminal)));
        assert!(!command.is_available_in(None));
        assert!(!command.is_available_in(Some(CommandContext::Editor)));
    }
}
