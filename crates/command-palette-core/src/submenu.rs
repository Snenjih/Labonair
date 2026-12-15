// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Owner-published palette pages and their executable rows.

use std::collections::HashMap;

use labonair_commands_core::{CommandIcon, CommandId, CommandTarget, PreviewRequest};
use serde_json::Value;

/// Identity of a palette page.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct CommandSubmenu(&'static str);

#[allow(
    non_upper_case_globals,
    reason = "built-in submenu ids are associated consts named after their CamelCase menus"
)]
impl CommandSubmenu {
    pub const fn new(id: &'static str) -> Self {
        Self(id)
    }
    pub const fn id(self) -> &'static str {
        self.0
    }
    pub const Tabs: Self = Self("tabs");
    pub const RecentHosts: Self = Self("recent-hosts");
    pub const SftpHosts: Self = Self("sftp-hosts");
    pub const ColorMode: Self = Self("color-mode");
    pub const EditorTheme: Self = Self("editor-theme");
    pub const Themes: Self = Self("themes");
    pub const IconThemes: Self = Self("icon-themes");
    pub const Hosts: Self = Self("hosts");
    pub const Snippets: Self = Self("snippets");
    pub const Outline: Self = Self("outline");
    pub const Diagnostics: Self = Self("diagnostics");
    pub const GitBranches: Self = Self("git-branches");
    pub const StatusBarHidden: Self = Self("status-bar-hidden");
    pub const UiDensity: Self = Self("ui-density");
    pub const TerminalCursorStyle: Self = Self("terminal-cursor-style");
    pub const EditorLanguage: Self = Self("editor-language");
    pub const Terminals: Self = Self("terminals");
    pub const ForwardsHosts: Self = Self("forwards-hosts");
    pub const ForwardsQuick: Self = Self("forwards-quick");
    pub const ForwardsSaved: Self = Self("forwards-saved");
    pub const ForwardsActive: Self = Self("forwards-active");
    pub const RouteHosts: Self = Self("route-hosts");
    pub const ViaTargets: Self = Self("via-targets");
    pub const ViaJumps: Self = Self("via-jumps");
}

/// What activating a submenu row does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SubmenuAction {
    /// Run a registered command with validated JSON arguments.
    Run {
        id: CommandId,
        args: Value,
        target: CommandTarget,
    },
    /// Navigate to `submenu` while carrying earlier picks for dynamic rows.
    Drill {
        submenu: CommandSubmenu,
        carry: Vec<String>,
    },
}

/// Presentation metadata and live-preview hooks of a submenu page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubmenuDescriptor {
    pub id: String,
    /// Breadcrumb label and section heading of the page.
    pub title: String,
    pub submenu: CommandSubmenu,
    pub section: String,
    pub aliases: Vec<String>,
    pub search_terms: Vec<String>,
    pub icon: CommandIcon,
    /// Search-input placeholder; defaults to `Search {title}…`.
    pub placeholder: Option<String>,
    /// Single line shown when the page has no rows.
    pub empty_hint: Option<String>,
    /// Emitted when the page is left or the palette closes while a row
    /// preview is active, so the owner can revert the preview.
    pub preview_reset: Option<PreviewRequest>,
    /// Noun shown on the root command that opens this page (`"3 open"`).
    pub count_label: Option<String>,
}

impl SubmenuDescriptor {
    pub fn new(id: impl Into<String>, title: impl Into<String>, submenu: CommandSubmenu) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            submenu,
            section: "Commands".to_string(),
            aliases: Vec::new(),
            search_terms: Vec::new(),
            icon: CommandIcon::Command,
            placeholder: None,
            empty_hint: None,
            preview_reset: None,
            count_label: None,
        }
    }

    pub fn with_icon(mut self, icon: CommandIcon) -> Self {
        self.icon = icon;
        self
    }

    pub fn with_section(mut self, section: impl Into<String>) -> Self {
        self.section = section.into();
        self
    }

    pub fn with_aliases(mut self, aliases: &[&str]) -> Self {
        self.aliases = aliases.iter().map(|alias| (*alias).to_string()).collect();
        self
    }

    pub fn with_search_terms(mut self, terms: &[&str]) -> Self {
        self.search_terms = terms.iter().map(|term| (*term).to_string()).collect();
        self
    }

    pub fn with_placeholder(mut self, placeholder: impl Into<String>) -> Self {
        self.placeholder = Some(placeholder.into());
        self
    }

    pub fn with_empty_hint(mut self, hint: impl Into<String>) -> Self {
        self.empty_hint = Some(hint.into());
        self
    }

    pub fn with_count_label(mut self, label: impl Into<String>) -> Self {
        self.count_label = Some(label.into());
        self
    }

    pub fn with_preview_reset(mut self, reset: PreviewRequest) -> Self {
        self.preview_reset = Some(reset);
        self
    }
}

/// A secondary action displayed as a `Shift+Enter` row affordance.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubmenuSecondary {
    pub label: String,
    pub action: SubmenuAction,
}

/// One immutable row returned by a dynamic submenu provider.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubmenuItem {
    pub id: String,
    pub title: String,
    pub subtitle: Option<String>,
    pub active: bool,
    pub action: SubmenuAction,
    pub secondary: Option<SubmenuSecondary>,
    /// Emitted while this row is highlighted (live preview).
    pub preview: Option<PreviewRequest>,
    /// Optional group heading overriding the page title for this row.
    pub section: Option<String>,
    /// Optional icon overriding the page icon for this row.
    pub icon: Option<CommandIcon>,
    /// Owner-provided vocabulary used by Smart palette search.
    pub search_terms: Vec<String>,
}

impl SubmenuItem {
    pub fn new(id: impl Into<String>, title: impl Into<String>, action: SubmenuAction) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            subtitle: None,
            active: false,
            action,
            secondary: None,
            preview: None,
            section: None,
            icon: None,
            search_terms: Vec::new(),
        }
    }

    pub fn with_subtitle(mut self, subtitle: impl Into<String>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }

    pub fn with_subtitle_opt(mut self, subtitle: Option<String>) -> Self {
        self.subtitle = subtitle;
        self
    }

    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    pub fn with_secondary(mut self, secondary: SubmenuSecondary) -> Self {
        self.secondary = Some(secondary);
        self
    }

    pub fn with_preview(mut self, preview: PreviewRequest) -> Self {
        self.preview = Some(preview);
        self
    }

    pub fn with_section(mut self, section: impl Into<String>) -> Self {
        self.section = Some(section.into());
        self
    }

    pub fn with_icon(mut self, icon: CommandIcon) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn with_search_terms(mut self, terms: &[&str]) -> Self {
        self.search_terms = terms.iter().map(|term| (*term).to_string()).collect();
        self
    }
}

/// A complete immutable submenu snapshot published by an owning module.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubmenuSnapshot {
    pub descriptor: SubmenuDescriptor,
    pub items: Vec<SubmenuItem>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubmenuRegistryError(String);

impl std::fmt::Display for SubmenuRegistryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "submenu {:?} was registered more than once", self.0)
    }
}

impl std::error::Error for SubmenuRegistryError {}

impl SubmenuRegistryError {
    pub fn id(&self) -> &str {
        &self.0
    }
}

/// Module-owned source for a dynamic submenu. The provider controls loading
/// and snapshots; the palette only renders and navigates the returned rows.
pub trait SubmenuProvider {
    fn snapshot(&self) -> SubmenuSnapshot;
}

/// Registry of all runtime-backed submenu rows. It is deliberately separate
/// from the command descriptor snapshot: commands describe the root palette, while
/// this registry owns the volatile rows shown after a command opens a submenu.
///
/// Lookups are O(1) by id and by submenu page.
#[derive(Clone, Debug, Default)]
pub struct SubmenuRegistry {
    snapshots: Vec<SubmenuSnapshot>,
    ids: HashMap<String, usize>,
    pages: HashMap<CommandSubmenu, usize>,
}

impl SubmenuRegistry {
    pub fn register(&mut self, snapshot: SubmenuSnapshot) -> Result<(), SubmenuRegistryError> {
        if self.ids.contains_key(&snapshot.descriptor.id) {
            return Err(SubmenuRegistryError(snapshot.descriptor.id));
        }
        let index = self.snapshots.len();
        self.ids.insert(snapshot.descriptor.id.clone(), index);
        // First registration wins a page, matching the previous linear scan.
        self.pages
            .entry(snapshot.descriptor.submenu)
            .or_insert(index);
        self.snapshots.push(snapshot);
        Ok(())
    }

    pub fn register_provider<P: SubmenuProvider>(
        &mut self,
        provider: &P,
    ) -> Result<(), SubmenuRegistryError> {
        self.register(provider.snapshot())
    }

    pub fn snapshot(&self) -> Vec<SubmenuSnapshot> {
        self.snapshots.clone()
    }

    pub fn iter(&self) -> impl Iterator<Item = &SubmenuSnapshot> {
        self.snapshots.iter()
    }

    pub fn get(&self, submenu: CommandSubmenu) -> Option<&SubmenuSnapshot> {
        self.pages
            .get(&submenu)
            .map(|index| &self.snapshots[*index])
    }
}
