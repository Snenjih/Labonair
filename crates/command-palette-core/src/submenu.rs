// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Open submenu model (ADR 0018).
//!
//! A submenu is a palette page whose rows an owner publishes as an immutable
//! [`SubmenuSnapshot`]. Everything the palette needs to *present* the page
//! (title, icon, placeholder, empty state, live-preview hooks) travels in the
//! [`SubmenuDescriptor`], and everything a row *does* travels as an opaque
//! [`PaletteAction`] the owning crate decodes. The palette therefore has no
//! per-page or per-action knowledge: adding a picker never touches this crate
//! or the palette view.

use std::collections::HashMap;

use crate::{CommandIcon, CommandId, CommandRegistryError};

/// Identity of a submenu page. Open like [`CommandId`]: owners may define their
/// own with [`CommandSubmenu::new`]; the constants are the pre-ADR-0018
/// built-ins (removal: when the owning crate defines its own constant).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct CommandSubmenu(&'static str);

#[allow(non_upper_case_globals)]
impl CommandSubmenu {
    pub const fn new(id: &'static str) -> Self {
        Self(id)
    }

    pub const fn id(self) -> &'static str {
        self.0
    }

    pub const Tabs: Self = Self("tabs");
    /// Hosts group embedded in the root list (never a page of its own).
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
    /// Host picker of `Port Forwards: New…`; drills into [`Self::ForwardsQuick`].
    pub const ForwardsHosts: Self = Self("forwards-hosts");
    /// Second step of `Port Forwards: New…`: rows come from the dynamic-row
    /// hook (editor row + parsed quick spec), keyed by the carried host id.
    pub const ForwardsQuick: Self = Self("forwards-quick");
    pub const ForwardsSaved: Self = Self("forwards-saved");
    pub const ForwardsActive: Self = Self("forwards-active");
    /// Host picker of `Jump Hosts: Edit Route…`.
    pub const RouteHosts: Self = Self("route-hosts");
    /// Target picker of `Open SSH via…`; drills into [`Self::ViaJumps`].
    pub const ViaTargets: Self = Self("via-targets");
    /// Jump picker of `Open SSH via…` (rows keyed by the carried target id).
    pub const ViaJumps: Self = Self("via-jumps");
}

/// An action addressed to the capability that owns it. The palette never
/// interprets it: it closes (or previews) and hands the value to the
/// composition root, which routes it by [`PaletteAction::owner`].
///
/// `kind` names the operation inside the owner and `args` carries its string
/// payload; the owner crate exposes typed constructors/decoders so call sites
/// stay checked (see `labonair-forwards::palette`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaletteAction {
    owner: &'static str,
    kind: &'static str,
    args: Vec<String>,
}

impl PaletteAction {
    pub fn new(owner: &'static str, kind: &'static str) -> Self {
        Self {
            owner,
            kind,
            args: Vec::new(),
        }
    }

    pub fn with_arg(mut self, arg: impl Into<String>) -> Self {
        self.args.push(arg.into());
        self
    }

    pub fn with_args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.args.extend(args.into_iter().map(Into::into));
        self
    }

    pub fn owner(&self) -> &'static str {
        self.owner
    }

    pub fn kind(&self) -> &'static str {
        self.kind
    }

    pub fn args(&self) -> &[String] {
        &self.args
    }

    pub fn arg(&self, index: usize) -> Option<&str> {
        self.args.get(index).map(String::as_str)
    }

    pub fn is(&self, owner: &str, kind: &str) -> bool {
        self.owner == owner && self.kind == kind
    }
}

/// What activating a submenu row does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SubmenuAction {
    /// Run a registered command (counts towards recents).
    RunCommand(CommandId),
    /// Multi-step pick: the palette navigates to `submenu` and remembers
    /// `carry` (the previous pick) for the dynamic-row hook. Palette-internal;
    /// never reaches an owner handler.
    Drill {
        submenu: CommandSubmenu,
        carry: String,
    },
    /// Owner-defined action, closed over and routed to its owner.
    Owner(PaletteAction),
}

/// Presentation metadata and live-preview hooks of a submenu page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubmenuDescriptor {
    pub id: String,
    /// Breadcrumb label and section heading of the page.
    pub title: String,
    pub submenu: CommandSubmenu,
    pub icon: CommandIcon,
    /// Search-input placeholder; defaults to `Search {title}…`.
    pub placeholder: Option<String>,
    /// Single line shown when the page has no rows.
    pub empty_hint: Option<String>,
    /// Emitted when the page is left or the palette closes while a row
    /// preview is active, so the owner can revert the preview.
    pub preview_reset: Option<PaletteAction>,
    /// Noun shown on the root command that opens this page (`"3 open"`).
    pub count_label: Option<String>,
}

impl SubmenuDescriptor {
    pub fn new(id: impl Into<String>, title: impl Into<String>, submenu: CommandSubmenu) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            submenu,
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

    pub fn with_preview_reset(mut self, reset: PaletteAction) -> Self {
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
    pub preview: Option<PaletteAction>,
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

    pub fn with_preview(mut self, preview: PaletteAction) -> Self {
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

/// Module-owned source for a dynamic submenu. The provider controls loading
/// and snapshots; the palette only renders and navigates the returned rows.
pub trait SubmenuProvider {
    fn snapshot(&self) -> SubmenuSnapshot;
}

/// Registry of all runtime-backed submenu rows. It is deliberately separate
/// from [`crate::CommandRegistry`]: commands describe the root palette, while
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
    pub fn register(&mut self, snapshot: SubmenuSnapshot) -> Result<(), CommandRegistryError> {
        if self.ids.contains_key(&snapshot.descriptor.id) {
            return Err(CommandRegistryError::DuplicateSubmenu(
                snapshot.descriptor.id,
            ));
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
    ) -> Result<(), CommandRegistryError> {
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
