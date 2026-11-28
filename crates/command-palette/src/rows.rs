// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Pure row building: what the palette lists for a page, query and mode.
//!
//! Nothing here touches GPUI or settings; the view gathers its inputs into a
//! [`RowContext`] and caches the result, so row logic is unit-testable and
//! recomputed only when an input changes.

use gpui::SharedString;
use labonair_command_palette_core::{
    CommandContext, CommandId, CommandSubmenu, PaletteAction, SubmenuAction, SubmenuItem,
    SubmenuSnapshot,
};
use labonair_ui_kit::IconName;

use crate::fuzzy::{Matcher, SearchMode};
use crate::model::{icon_for, Command, PaletteData};
use crate::KeybindDisplay;

/// What activating a row does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RowKey {
    /// Run a registered command.
    Command(CommandId),
    /// Open a sub-page.
    Navigate(CommandSubmenu),
    /// Multi-step pick: open `submenu`, remembering `carry`.
    Drill {
        submenu: CommandSubmenu,
        carry: String,
    },
    /// Owner action: close and hand it to the composition root.
    Action(PaletteAction),
}

impl RowKey {
    pub(crate) fn from_action(action: &SubmenuAction) -> Self {
        match action {
            SubmenuAction::RunCommand(id) => Self::Command(*id),
            SubmenuAction::Drill { submenu, carry } => Self::Drill {
                submenu: *submenu,
                carry: carry.clone(),
            },
            SubmenuAction::Owner(action) => Self::Action(action.clone()),
        }
    }
}

/// State badge shown at the right of a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Badge {
    On,
    Off,
    Active,
}

impl Badge {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::On => "ON",
            Self::Off => "OFF",
            Self::Active => "ACTIVE",
        }
    }

    pub(crate) fn is_on(self) -> bool {
        !matches!(self, Self::Off)
    }
}

/// A `Shift+Enter` alternate action (e.g. "Open SFTP" on an SSH host row).
#[derive(Clone, Debug)]
pub(crate) struct Secondary {
    pub label: SharedString,
    pub key: RowKey,
}

#[derive(Clone, Debug)]
pub(crate) struct PaletteRow {
    pub key: RowKey,
    pub secondary: Option<Secondary>,
    /// Emitted while the row is highlighted (live preview).
    pub preview: Option<PaletteAction>,
    pub icon: Option<IconName>,
    pub title: SharedString,
    pub subtitle: Option<SharedString>,
    pub section: SharedString,
    pub keys: Vec<String>,
    pub badge: Option<Badge>,
    pub has_sub: bool,
    /// Listed because it was used recently (shows the history glyph).
    pub recent: bool,
}

/// The rows of one page plus the message shown when there are none.
#[derive(Clone, Debug, Default)]
pub(crate) struct PageRows {
    pub rows: Vec<PaletteRow>,
    pub empty: SharedString,
}

/// Everything row building reads. Borrowed from the view for one build.
pub(crate) struct RowContext<'a> {
    pub data: &'a PaletteData,
    pub query: &'a str,
    pub carry: Option<&'a str>,
    pub mode: SearchMode,
    pub context: Option<CommandContext>,
    pub display: &'a KeybindDisplay,
    /// Recently used ids to list first on the root page (`None` = hidden).
    pub recent: Option<&'a [CommandId]>,
    pub toggle_state: &'a dyn Fn(CommandId) -> Option<bool>,
}

const NO_RESULTS: &str = "No results found.";

/// Breadcrumb label of a page.
pub(crate) fn page_title(data: &PaletteData, page: Option<CommandSubmenu>) -> SharedString {
    match page {
        None => "Commands".into(),
        Some(submenu) => match data.submenus.get(submenu) {
            Some(snapshot) => snapshot.descriptor.title.clone().into(),
            None => submenu.id().to_string().into(),
        },
    }
}

/// Search-input placeholder of a page.
pub(crate) fn page_placeholder(data: &PaletteData, page: Option<CommandSubmenu>) -> SharedString {
    let Some(submenu) = page else {
        return "Execute a command...".into();
    };
    match data.submenus.get(submenu) {
        Some(snapshot) => match &snapshot.descriptor.placeholder {
            Some(placeholder) => placeholder.clone().into(),
            None => format!(
                "Search {}\u{2026}",
                snapshot.descriptor.title.to_lowercase()
            )
            .into(),
        },
        None => "Search\u{2026}".into(),
    }
}

pub(crate) fn build_page(page: Option<CommandSubmenu>, cx: &RowContext) -> PageRows {
    match page {
        None => root_rows(cx),
        Some(submenu) => submenu_rows(submenu, cx),
    }
}

fn command_row(
    command: &Command,
    section: SharedString,
    recent: bool,
    cx: &RowContext,
) -> PaletteRow {
    PaletteRow {
        key: command
            .sub_page
            .map(RowKey::Navigate)
            .unwrap_or(RowKey::Command(command.id)),
        secondary: None,
        preview: None,
        icon: Some(command.icon),
        title: command.title.clone().into(),
        subtitle: command
            .sub_page
            .and_then(|page| count_subtitle(cx.data, page)),
        section,
        keys: cx
            .display
            .keys_for(command.id, command.default_binding.as_deref()),
        badge: (cx.toggle_state)(command.id).map(|on| if on { Badge::On } else { Badge::Off }),
        has_sub: command.sub_page.is_some(),
        recent,
    }
}

/// `"3 open"` for pages whose owner declared a count noun.
fn count_subtitle(data: &PaletteData, page: CommandSubmenu) -> Option<SharedString> {
    let snapshot = data.submenus.get(page)?;
    let label = snapshot.descriptor.count_label.as_ref()?;
    Some(format!("{} {label}", snapshot.items.len()).into())
}

fn root_rows(cx: &RowContext) -> PageRows {
    let mut rows = Vec::new();

    // "Recently Used" first, only for an empty query.
    if let Some(recent) = cx.recent.filter(|_| cx.query.is_empty()) {
        for id in recent {
            if let Some(command) = cx
                .data
                .commands
                .iter()
                .find(|c| c.id == *id && c.is_available_in(cx.context))
            {
                rows.push(command_row(command, "Recently Used".into(), true, cx));
            }
        }
    }

    // Already listed above: don't repeat it further down.
    let listed: Vec<CommandId> = rows
        .iter()
        .filter_map(|r| match &r.key {
            RowKey::Command(id) => Some(*id),
            _ => None,
        })
        .collect();
    let mut matcher = Matcher::new(cx.mode, cx.query);
    let mut parts: Vec<&str> = Vec::new();
    let mut scored: Vec<(i64, usize, &Command)> = Vec::new();
    for (index, command) in cx.data.commands.iter().enumerate() {
        if !command.is_available_in(cx.context) || listed.contains(&command.id) {
            continue;
        }
        parts.clear();
        parts.push(&command.title);
        parts.push(&command.section);
        parts.extend(command.aliases.iter().map(String::as_str));
        if let Some(score) = matcher.score(&parts) {
            scored.push((score, index, command));
        }
    }
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    rows.extend(
        scored
            .into_iter()
            .map(|(_, _, command)| command_row(command, command.section.clone().into(), false, cx)),
    );

    // Recent hosts ride along as their own group when there are any.
    if cx
        .data
        .submenus
        .get(CommandSubmenu::RecentHosts)
        .is_some_and(|snapshot| !snapshot.items.is_empty())
    {
        rows.extend(submenu_rows(CommandSubmenu::RecentHosts, cx).rows);
    }
    PageRows {
        rows,
        empty: NO_RESULTS.into(),
    }
}

fn item_row(item: &SubmenuItem, snapshot: Option<&SubmenuSnapshot>, fallback: &str) -> PaletteRow {
    let descriptor = snapshot.map(|s| &s.descriptor);
    let page_icon = descriptor.map(|d| icon_for(d.icon));
    PaletteRow {
        key: RowKey::from_action(&item.action),
        secondary: item.secondary.as_ref().map(|secondary| Secondary {
            label: secondary.label.clone().into(),
            key: RowKey::from_action(&secondary.action),
        }),
        preview: item.preview.clone(),
        icon: item.icon.map(icon_for).or(page_icon),
        title: item.title.clone().into(),
        subtitle: item.subtitle.clone().map(Into::into),
        section: item
            .section
            .clone()
            .or_else(|| descriptor.map(|d| d.title.clone()))
            .unwrap_or_else(|| fallback.to_string())
            .into(),
        keys: Vec::new(),
        badge: item.active.then_some(Badge::Active),
        has_sub: matches!(item.action, SubmenuAction::Drill { .. }),
        recent: false,
    }
}

fn submenu_rows(submenu: CommandSubmenu, cx: &RowContext) -> PageRows {
    let snapshot = cx.data.submenus.get(submenu);
    let items = snapshot.map_or(&[][..], |s| s.items.as_slice());
    // Owner-computed rows (already query-aware) come first, unfiltered.
    let dynamic = cx
        .data
        .dynamic_rows
        .as_ref()
        .map(|hook| (hook.0)(submenu, cx.carry.unwrap_or(""), cx.query))
        .unwrap_or_default();

    let empty = if items.is_empty() && dynamic.is_empty() {
        snapshot
            .and_then(|s| s.descriptor.empty_hint.clone())
            .unwrap_or_else(|| "Nothing to show.".to_string())
            .into()
    } else {
        NO_RESULTS.into()
    };

    let mut matcher = Matcher::new(cx.mode, cx.query);
    let mut scored: Vec<(i64, usize, &SubmenuItem)> = items
        .iter()
        .enumerate()
        .filter_map(|(index, item)| {
            let score = matcher.score(&[&item.title, item.subtitle.as_deref().unwrap_or("")])?;
            Some((score, index, item))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    // Rows with an owner-chosen section (e.g. "Language Server") stay grouped
    // ahead of the rest; the stable sort keeps match order inside each group.
    scored.sort_by_key(|(_, _, item)| item.section.is_none());

    let fallback = submenu.id();
    let rows = dynamic
        .iter()
        .chain(scored.into_iter().map(|(_, _, item)| item))
        .map(|item| item_row(item, snapshot, fallback))
        .collect();
    PageRows { rows, empty }
}

#[cfg(test)]
mod tests {
    use super::*;
    use labonair_command_palette_core::{
        CommandDescriptor, CommandIcon, SubmenuDescriptor, SubmenuRegistry,
    };

    fn commands() -> Vec<Command> {
        vec![
            Command::from_descriptor(CommandDescriptor::new(
                CommandId::NewTerminalTab,
                "New Terminal Tab",
                "Layout",
            )),
            Command::from_descriptor(
                CommandDescriptor::new(CommandId::SplitRight, "Split Pane Right", "Layout")
                    .with_contexts(&[CommandContext::Terminal]),
            ),
            Command::from_descriptor(
                CommandDescriptor::new(CommandId::GoToSymbol, "Go to Symbol", "Editor")
                    .with_contexts(&[CommandContext::Editor]),
            ),
            Command::from_descriptor(
                CommandDescriptor::new(CommandId::SwitchTab, "Switch Tab…", "Tabs")
                    .with_submenu(CommandSubmenu::Tabs),
            ),
        ]
    }

    fn tabs_snapshot() -> SubmenuSnapshot {
        SubmenuSnapshot {
            descriptor: SubmenuDescriptor::new("tabs", "Open Tabs", CommandSubmenu::Tabs)
                .with_icon(CommandIcon::Terminal)
                .with_empty_hint("No tabs open")
                .with_count_label("open"),
            items: vec![
                SubmenuItem::new(
                    "1",
                    "alpha",
                    SubmenuAction::Owner(PaletteAction::new("workspace", "switch-tab")),
                ),
                SubmenuItem::new(
                    "2",
                    "beta",
                    SubmenuAction::Owner(PaletteAction::new("workspace", "switch-tab")),
                )
                .with_section("Pinned")
                .active(true),
            ],
        }
    }

    fn data() -> PaletteData {
        let mut submenus = SubmenuRegistry::default();
        submenus.register(tabs_snapshot()).unwrap();
        PaletteData {
            commands: commands(),
            submenus,
            dynamic_rows: None,
        }
    }

    fn ctx<'a>(
        data: &'a PaletteData,
        display: &'a KeybindDisplay,
        query: &'a str,
        context: Option<CommandContext>,
    ) -> RowContext<'a> {
        RowContext {
            data,
            query,
            carry: None,
            mode: SearchMode::Contains,
            context,
            display,
            recent: None,
            toggle_state: &|_| None,
        }
    }

    fn titles(rows: &PageRows) -> Vec<&str> {
        rows.rows.iter().map(|r| r.title.as_ref()).collect()
    }

    #[test]
    fn root_filters_by_context_and_query() {
        let (data, display) = (data(), KeybindDisplay::default());
        let home = build_page(None, &ctx(&data, &display, "", None));
        assert_eq!(titles(&home), ["New Terminal Tab", "Switch Tab…"]);
        let term = build_page(
            None,
            &ctx(
                &data,
                &display,
                "split pane",
                Some(CommandContext::Terminal),
            ),
        );
        assert_eq!(titles(&term), ["Split Pane Right"]);
        let none = build_page(None, &ctx(&data, &display, "zzzznope", None));
        assert!(none.rows.is_empty());
        assert_eq!(none.empty.as_ref(), NO_RESULTS);
    }

    #[test]
    fn root_row_for_a_submenu_navigates_and_shows_the_owner_count() {
        let (data, display) = (data(), KeybindDisplay::default());
        let rows = build_page(None, &ctx(&data, &display, "switch", None));
        let row = &rows.rows[0];
        assert_eq!(row.key, RowKey::Navigate(CommandSubmenu::Tabs));
        assert!(row.has_sub);
        assert_eq!(row.subtitle.as_ref().map(|s| s.as_ref()), Some("2 open"));
    }

    #[test]
    fn recents_lead_the_root_only_for_an_empty_query() {
        let (data, display) = (data(), KeybindDisplay::default());
        let recent = [CommandId::SwitchTab, CommandId::SplitRight];
        let mut c = ctx(&data, &display, "", None);
        c.recent = Some(&recent);
        let rows = build_page(None, &c);
        // `SplitRight` needs a terminal context, so only SwitchTab leads.
        assert_eq!(rows.rows[0].title, "Switch Tab…");
        assert_eq!(rows.rows[0].section, "Recently Used");
        let mut c = ctx(&data, &display, "new", None);
        c.recent = Some(&recent);
        assert!(build_page(None, &c)
            .rows
            .iter()
            .all(|r| r.section != "Recently Used"));
    }

    #[test]
    fn toggle_state_becomes_a_badge() {
        let (data, display) = (data(), KeybindDisplay::default());
        let mut c = ctx(&data, &display, "new terminal", None);
        c.toggle_state = &|id| (id == CommandId::NewTerminalTab).then_some(true);
        assert_eq!(build_page(None, &c).rows[0].badge, Some(Badge::On));
    }

    #[test]
    fn submenu_rows_use_descriptor_metadata_and_group_custom_sections_first() {
        let (data, display) = (data(), KeybindDisplay::default());
        let rows = build_page(Some(CommandSubmenu::Tabs), &ctx(&data, &display, "", None));
        // `beta` has an owner section, so it leads even though `alpha` is first.
        assert_eq!(titles(&rows), ["beta", "alpha"]);
        assert_eq!(rows.rows[0].section, "Pinned");
        assert_eq!(rows.rows[1].section, "Open Tabs");
        assert_eq!(rows.rows[0].badge, Some(Badge::Active));
        assert_eq!(rows.rows[1].icon, Some(IconName::Terminal));
    }

    #[test]
    fn empty_page_shows_the_owner_hint_but_a_filtered_page_shows_no_results() {
        let display = KeybindDisplay::default();
        let mut registry = SubmenuRegistry::default();
        registry
            .register(SubmenuSnapshot {
                descriptor: SubmenuDescriptor::new("tabs", "Open Tabs", CommandSubmenu::Tabs)
                    .with_empty_hint("No tabs open"),
                items: Vec::new(),
            })
            .unwrap();
        let empty = PaletteData {
            submenus: registry,
            ..PaletteData::default()
        };
        let rows = build_page(Some(CommandSubmenu::Tabs), &ctx(&empty, &display, "", None));
        assert!(rows.rows.is_empty());
        assert_eq!(rows.empty.as_ref(), "No tabs open");

        let data = data();
        let filtered = build_page(
            Some(CommandSubmenu::Tabs),
            &ctx(&data, &display, "zzz", None),
        );
        assert!(filtered.rows.is_empty());
        assert_eq!(filtered.empty.as_ref(), NO_RESULTS);
    }

    #[test]
    fn page_metadata_comes_from_the_descriptor() {
        let data = data();
        assert_eq!(page_title(&data, None), "Commands");
        assert_eq!(page_title(&data, Some(CommandSubmenu::Tabs)), "Open Tabs");
        // Unregistered pages degrade to their id instead of panicking.
        assert_eq!(page_title(&data, Some(CommandSubmenu::new("x"))), "x");
        assert_eq!(page_placeholder(&data, None), "Execute a command...");
        assert_eq!(
            page_placeholder(&data, Some(CommandSubmenu::Tabs)),
            "Search open tabs\u{2026}"
        );
    }

    #[test]
    fn drill_rows_carry_their_pick_and_dynamic_rows_lead() {
        let display = KeybindDisplay::default();
        let mut registry = SubmenuRegistry::default();
        registry
            .register(SubmenuSnapshot {
                descriptor: SubmenuDescriptor::new("hosts", "Hosts", CommandSubmenu::Hosts),
                items: vec![SubmenuItem::new(
                    "a",
                    "Alpha",
                    SubmenuAction::Drill {
                        submenu: CommandSubmenu::ForwardsQuick,
                        carry: "a".into(),
                    },
                )],
            })
            .unwrap();
        let data = PaletteData {
            submenus: registry,
            dynamic_rows: Some(crate::DynamicRows(std::rc::Rc::new(|_, carry, query| {
                vec![SubmenuItem::new(
                    "dyn",
                    format!("dynamic {carry} {query}"),
                    SubmenuAction::RunCommand(CommandId::Find),
                )]
            }))),
            ..PaletteData::default()
        };
        let mut c = ctx(&data, &display, "", None);
        c.carry = Some("host-1");
        let rows = build_page(Some(CommandSubmenu::Hosts), &c);
        assert_eq!(titles(&rows), ["dynamic host-1 ", "Alpha"]);
        assert!(!rows.rows[0].has_sub && rows.rows[1].has_sub);
        assert_eq!(
            rows.rows[1].key,
            RowKey::Drill {
                submenu: CommandSubmenu::ForwardsQuick,
                carry: "a".into()
            }
        );
    }
}
