// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Pure row building: what the palette lists for a page, query and mode.
//!
//! Nothing here touches GPUI or settings; the view gathers its inputs into a
//! [`RowContext`] and caches the result, so row logic is unit-testable and
//! recomputed only when an input changes.

use std::ops::Range;

use gpui::SharedString;
use labonair_command_palette_core::{CommandSubmenu, SubmenuAction, SubmenuItem, SubmenuSnapshot};
use labonair_commands_core::{CommandContext, CommandId, CommandTarget, PreviewRequest};
use labonair_ui_kit::IconName;
use serde_json::Value;

use crate::learning::LearningProfile;
use crate::model::{icon_for, Command, PaletteData};
use crate::smart_search::{self, PaletteMode, SearchIndex, SmartMatch, SmartQuery};
use labonair_command_palette_core::KeybindDisplay;
use labonair_util::fuzzy::Matcher;

/// What activating a row does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RowKey {
    /// Run a registered command with arguments.
    Run {
        id: CommandId,
        args: Value,
        target: CommandTarget,
    },
    /// Multi-step pick: open `submenu`, remembering earlier picks.
    Drill {
        submenu: CommandSubmenu,
        carry: Vec<String>,
    },
}

impl RowKey {
    pub(crate) fn from_action(action: &SubmenuAction) -> Self {
        match action {
            SubmenuAction::Run { id, args, target } => Self::Run {
                id: *id,
                args: args.clone(),
                target: target.clone(),
            },
            SubmenuAction::Drill { submenu, carry } => Self::Drill {
                submenu: *submenu,
                carry: carry.clone(),
            },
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
    pub preview: Option<PreviewRequest>,
    pub icon: Option<IconName>,
    pub title: SharedString,
    pub title_ranges: Vec<Range<usize>>,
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
    pub carry: Option<&'a [String]>,
    pub mode: PaletteMode,
    pub search_index: Option<&'a SearchIndex>,
    pub learning: &'a LearningProfile,
    pub personalize: bool,
    pub learning_now: i64,
    pub suggestion_limit: usize,
    pub context: Option<CommandContext>,
    pub display: &'a KeybindDisplay,
    /// Recently used ids to list first on the root page (`None` = hidden).
    pub recent: Option<&'a [CommandId]>,
    pub toggle_state: &'a dyn Fn(CommandId) -> Option<bool>,
}

const NO_RESULTS: &str = "No results found. Press Escape to clear the search.";

enum RootCandidate<'a> {
    Command(&'a Command),
    Page(&'a SubmenuSnapshot),
}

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
    title_ranges: Vec<Range<usize>>,
    cx: &RowContext,
) -> PaletteRow {
    PaletteRow {
        key: RowKey::Run {
            id: command.id,
            args: Value::Null,
            target: labonair_commands_core::CommandTarget::default(),
        },
        secondary: None,
        preview: None,
        icon: Some(command.icon),
        title: command.title.clone().into(),
        title_ranges,
        subtitle: None,
        section,
        keys: cx
            .display
            .keys_for(command.id, command.default_binding.as_deref()),
        badge: (cx.toggle_state)(command.id).map(|on| if on { Badge::On } else { Badge::Off }),
        has_sub: false,
        recent,
    }
}

/// `"3 open"` for pages whose owner declared a count noun.
fn page_root_row(snapshot: &SubmenuSnapshot, title_ranges: Vec<Range<usize>>) -> PaletteRow {
    let descriptor = &snapshot.descriptor;
    PaletteRow {
        key: RowKey::Drill {
            submenu: descriptor.submenu,
            carry: Vec::new(),
        },
        secondary: None,
        preview: None,
        icon: Some(icon_for(descriptor.icon)),
        title: descriptor.title.clone().into(),
        title_ranges,
        subtitle: descriptor
            .count_label
            .as_ref()
            .map(|label| format!("{} {label}", snapshot.items.len()).into()),
        section: descriptor.section.clone().into(),
        keys: Vec::new(),
        badge: None,
        has_sub: true,
        recent: false,
    }
}

fn root_page_descriptors(data: &PaletteData) -> Vec<&SubmenuSnapshot> {
    let nested: std::collections::HashSet<_> = data
        .submenus
        .iter()
        .flat_map(|snapshot| snapshot.items.iter())
        .filter_map(|item| match &item.action {
            SubmenuAction::Drill { submenu, .. } => Some(*submenu),
            SubmenuAction::Run { .. } => None,
        })
        .collect();
    data.submenus
        .iter()
        .filter(|snapshot| {
            snapshot.descriptor.submenu != CommandSubmenu::RecentHosts
                && !nested.contains(&snapshot.descriptor.submenu)
        })
        .collect()
}

fn root_rows(cx: &RowContext) -> PageRows {
    let mut rows = Vec::new();

    if cx.query.trim().is_empty() {
        match cx.mode {
            PaletteMode::Smart => add_smart_suggestions(cx, &mut rows),
            PaletteMode::Legacy(_) => {
                if let Some(recent) = cx.recent {
                    for id in recent {
                        if let Some(command) = cx
                            .data
                            .commands
                            .iter()
                            .find(|c| c.id == *id && c.is_available_in(cx.context))
                        {
                            rows.push(command_row(
                                command,
                                "Recently Used".into(),
                                true,
                                Vec::new(),
                                cx,
                            ));
                        }
                    }
                }
            }
        }
    }

    // Already listed above: don't repeat it further down.
    let listed: Vec<CommandId> = rows
        .iter()
        .filter_map(|row| match &row.key {
            RowKey::Run { id, .. } => Some(*id),
            RowKey::Drill { .. } => None,
        })
        .collect();
    match cx.mode {
        PaletteMode::Smart => {
            let query = SmartQuery::new(cx.query);
            let ids: Vec<_> = cx.data.commands.iter().map(|command| command.id).collect();
            let query_tokens = query.token_strings();
            let boosts = if cx.personalize {
                cx.learning
                    .boosts(&ids, &query_tokens, cx.context, cx.learning_now)
            } else {
                Default::default()
            };
            let pages = root_page_descriptors(cx.data);
            let mut scored: Vec<(SmartMatch, f64, usize, RootCandidate<'_>)> = Vec::new();
            let mut scratch = smart_search::SmartScratch::default();
            for (index, command) in cx.data.commands.iter().enumerate() {
                if !command.is_available_in(cx.context) || listed.contains(&command.id) {
                    continue;
                }
                let Some(document) = cx
                    .search_index
                    .and_then(|search| search.commands.get(index))
                else {
                    continue;
                };
                if let Some(score) = smart_search::rank_with_scratch(document, &query, &mut scratch)
                {
                    scored.push((
                        score,
                        boosts.get(command.id.action_name()).copied().unwrap_or(0.0),
                        index,
                        RootCandidate::Command(command),
                    ));
                }
            }
            for (index, snapshot) in pages.iter().enumerate() {
                let descriptor = &snapshot.descriptor;
                let subtitle = descriptor
                    .count_label
                    .as_ref()
                    .map(|label| format!("{} {label}", snapshot.items.len()));
                let document = smart_search::SearchDocument::new(
                    &descriptor.title,
                    &descriptor.aliases,
                    &descriptor.search_terms,
                    subtitle.as_deref(),
                    Some(&descriptor.section),
                );
                if let Some(score) =
                    smart_search::rank_with_scratch(&document, &query, &mut scratch)
                {
                    scored.push((
                        score,
                        0.0,
                        cx.data.commands.len() + index,
                        RootCandidate::Page(snapshot),
                    ));
                }
            }
            scored.sort_by(|a, b| {
                a.0.compare_primary(&b.0)
                    .then_with(|| b.1.total_cmp(&a.1))
                    .then_with(|| a.0.compare_details(&b.0))
                    .then_with(|| a.2.cmp(&b.2))
            });
            rows.extend(
                scored
                    .into_iter()
                    .map(|(score, _, _, candidate)| match candidate {
                        RootCandidate::Command(command) => command_row(
                            command,
                            command.section.clone().into(),
                            false,
                            score.title_ranges,
                            cx,
                        ),
                        RootCandidate::Page(snapshot) => {
                            page_root_row(snapshot, score.title_ranges)
                        }
                    }),
            );
        }
        PaletteMode::Legacy(mode) => {
            let mut matcher = Matcher::new(mode, cx.query);
            let mut parts: Vec<&str> = Vec::new();
            let pages = root_page_descriptors(cx.data);
            let mut scored: Vec<(i64, usize, RootCandidate<'_>)> = Vec::new();
            for (index, command) in cx.data.commands.iter().enumerate() {
                if !command.is_available_in(cx.context) || listed.contains(&command.id) {
                    continue;
                }
                parts.clear();
                parts.push(&command.title);
                parts.push(&command.section);
                parts.extend(command.aliases.iter().map(String::as_str));
                if let Some(score) = matcher.score(&parts) {
                    scored.push((score, index, RootCandidate::Command(command)));
                }
            }
            for (index, snapshot) in pages.iter().enumerate() {
                parts.clear();
                parts.push(&snapshot.descriptor.title);
                parts.push(&snapshot.descriptor.section);
                parts.extend(snapshot.descriptor.aliases.iter().map(String::as_str));
                parts.extend(snapshot.descriptor.search_terms.iter().map(String::as_str));
                if let Some(score) = matcher.score(&parts) {
                    scored.push((
                        score,
                        cx.data.commands.len() + index,
                        RootCandidate::Page(snapshot),
                    ));
                }
            }
            scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
            rows.extend(scored.into_iter().map(|(_, _, candidate)| match candidate {
                RootCandidate::Command(command) => command_row(
                    command,
                    command.section.clone().into(),
                    false,
                    Vec::new(),
                    cx,
                ),
                RootCandidate::Page(snapshot) => page_root_row(snapshot, Vec::new()),
            }));
        }
    }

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

fn add_smart_suggestions(cx: &RowContext, rows: &mut Vec<PaletteRow>) {
    let Some(recent) = cx.recent else {
        return;
    };
    if cx.suggestion_limit == 0 {
        return;
    }
    let ids: Vec<_> = cx.data.commands.iter().map(|command| command.id).collect();
    let boosts = if cx.personalize {
        cx.learning.boosts(&ids, &[], cx.context, cx.learning_now)
    } else {
        Default::default()
    };
    let recent_order: std::collections::HashMap<CommandId, usize> = recent
        .iter()
        .enumerate()
        .map(|(index, id)| (*id, index))
        .collect();
    let mut suggestions: Vec<(f64, usize, usize, &Command)> = cx
        .data
        .commands
        .iter()
        .enumerate()
        .filter(|(_, command)| command.is_available_in(cx.context))
        .filter_map(|(index, command)| {
            let learned = boosts.get(command.id.action_name()).copied().unwrap_or(0.0);
            let recent_position = recent_order.get(&command.id).copied();
            (learned > 0.0 || recent_position.is_some()).then_some((
                learned,
                recent_position.unwrap_or(usize::MAX),
                index,
                command,
            ))
        })
        .collect();
    suggestions.sort_by(|a, b| {
        b.0.total_cmp(&a.0)
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| a.2.cmp(&b.2))
    });
    rows.extend(
        suggestions
            .into_iter()
            .take(cx.suggestion_limit)
            .map(|(_, _, _, command)| {
                command_row(command, "Suggested".into(), true, Vec::new(), cx)
            }),
    );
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
        title_ranges: Vec::new(),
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
        .map(|hook| (hook.0)(submenu, cx.carry.unwrap_or_default(), cx.query))
        .unwrap_or_default();

    let empty = if items.is_empty() && dynamic.is_empty() {
        snapshot
            .and_then(|s| s.descriptor.empty_hint.clone())
            .unwrap_or_else(|| "Nothing to show.".to_string())
            .into()
    } else {
        NO_RESULTS.into()
    };

    let mut matcher = match cx.mode {
        PaletteMode::Legacy(mode) => Some(Matcher::new(mode, cx.query)),
        PaletteMode::Smart => None,
    };
    let query = SmartQuery::new(cx.query);
    let mut scratch = smart_search::SmartScratch::default();
    let mut scored: Vec<(Option<SmartMatch>, i64, usize, &SubmenuItem)> = items
        .iter()
        .enumerate()
        .filter_map(|(index, item)| match cx.mode {
            PaletteMode::Smart => {
                let document = cx
                    .search_index
                    .and_then(|search| search.submenus.get(&submenu))?
                    .get(index)?;
                Some((
                    Some(smart_search::rank_with_scratch(
                        document,
                        &query,
                        &mut scratch,
                    )?),
                    0,
                    index,
                    item,
                ))
            }
            PaletteMode::Legacy(_) => {
                let score = matcher
                    .as_mut()?
                    .score(&[&item.title, item.subtitle.as_deref().unwrap_or("")])?;
                Some((None, score, index, item))
            }
        })
        .collect();
    match cx.mode {
        PaletteMode::Smart => scored.sort_by(|a, b| {
            a.0.as_ref()
                .zip(b.0.as_ref())
                .map(|(left, right)| left.compare_text(right))
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.2.cmp(&b.2))
        }),
        PaletteMode::Legacy(_) => {
            scored.sort_by(|a, b| b.1.cmp(&a.1).then(a.2.cmp(&b.2)));
            // The strict matcher modes keep owner-section grouping.
            scored.sort_by_key(|(_, _, _, item)| item.section.is_none());
        }
    }

    let fallback = submenu.id();
    let mut rows: Vec<PaletteRow> = dynamic
        .iter()
        .map(|item| item_row(item, snapshot, fallback))
        .collect();
    rows.extend(scored.into_iter().map(|(score, _, _, item)| {
        let mut row = item_row(item, snapshot, fallback);
        if let Some(score) = score {
            row.title_ranges = score.title_ranges;
        }
        row
    }));
    PageRows { rows, empty }
}

#[cfg(test)]
mod tests {
    use super::*;
    use labonair_command_palette_core::{SubmenuDescriptor, SubmenuRegistry};
    use labonair_commands_core::{CommandDescriptor, CommandIcon};

    fn commands() -> Vec<Command> {
        [
            CommandDescriptor::new(
                CommandId::new("tab::NewTerminal"),
                "New Terminal Tab",
                "Layout",
            ),
            CommandDescriptor::new(
                CommandId::new("pane::SplitRight"),
                "Split Pane Right",
                "Layout",
            )
            .with_contexts(&[CommandContext::Terminal]),
            CommandDescriptor::new(
                CommandId::new("editor::GoToSymbol"),
                "Go to Symbol",
                "Editor",
            )
            .with_contexts(&[CommandContext::Editor]),
            CommandDescriptor::new(CommandId::new("tab::Switch"), "Switch Tab…", "Tabs")
                .without_palette_row(),
        ]
        .into_iter()
        .filter(CommandDescriptor::appears_in_palette)
        .map(Command::from_descriptor)
        .collect()
    }

    fn tabs_snapshot() -> SubmenuSnapshot {
        SubmenuSnapshot {
            descriptor: SubmenuDescriptor::new("tabs", "Open Tabs", CommandSubmenu::Tabs)
                .with_section("Tabs")
                .with_aliases(&["Switch Tab"])
                .with_icon(CommandIcon::Terminal)
                .with_empty_hint("No tabs open")
                .with_count_label("open"),
            items: vec![
                SubmenuItem::new(
                    "1",
                    "alpha",
                    SubmenuAction::Run {
                        id: CommandId::new("tab::Select"),
                        args: serde_json::json!({"id": "1"}),
                        target: labonair_commands_core::CommandTarget::default(),
                    },
                ),
                SubmenuItem::new(
                    "2",
                    "beta",
                    SubmenuAction::Run {
                        id: CommandId::new("tab::Select"),
                        args: serde_json::json!({"id": "2"}),
                        target: labonair_commands_core::CommandTarget::default(),
                    },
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
        static LEARNING: std::sync::OnceLock<LearningProfile> = std::sync::OnceLock::new();
        RowContext {
            data,
            query,
            carry: None,
            mode: PaletteMode::Legacy(labonair_util::fuzzy::SearchMode::Contains),
            search_index: None,
            learning: LEARNING.get_or_init(LearningProfile::default),
            personalize: false,
            learning_now: 0,
            suggestion_limit: 5,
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
        assert_eq!(titles(&home), ["New Terminal Tab", "Open Tabs"]);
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
    fn a_page_root_row_comes_from_the_submenu_descriptor() {
        let (data, display) = (data(), KeybindDisplay::default());
        let rows = build_page(None, &ctx(&data, &display, "switch", None));
        let row = &rows.rows[0];
        assert_eq!(
            row.key,
            RowKey::Drill {
                submenu: CommandSubmenu::Tabs,
                carry: Vec::new(),
            }
        );
        assert!(row.has_sub);
        assert_eq!(row.subtitle.as_ref().map(|s| s.as_ref()), Some("2 open"));
        assert_eq!(row.title, "Open Tabs");
        assert_eq!(row.section, "Tabs");
    }

    #[test]
    fn a_row_carries_a_command_id_and_arguments() {
        let (data, display) = (data(), KeybindDisplay::default());
        let rows = build_page(Some(CommandSubmenu::Tabs), &ctx(&data, &display, "", None));
        assert_eq!(
            rows.rows[0].key,
            RowKey::Run {
                id: CommandId::new("tab::Select"),
                args: serde_json::json!({"id": "2"}),
                target: labonair_commands_core::CommandTarget::default(),
            }
        );
    }

    #[test]
    fn recents_lead_the_root_only_for_an_empty_query() {
        let (data, display) = (data(), KeybindDisplay::default());
        let recent = [
            CommandId::new("tab::NewTerminal"),
            CommandId::new("pane::SplitRight"),
        ];
        let mut c = ctx(&data, &display, "", None);
        c.recent = Some(&recent);
        let rows = build_page(None, &c);
        assert_eq!(rows.rows[0].title, "New Terminal Tab");
        assert_eq!(rows.rows[0].section, "Recently Used");
        let mut c = ctx(&data, &display, "new", None);
        c.recent = Some(&recent);
        assert!(build_page(None, &c)
            .rows
            .iter()
            .all(|r| r.section != "Recently Used"));
    }

    #[test]
    fn toggle_state_is_shown_as_on_or_off_in_the_palette() {
        let mut data = data();
        let id = CommandId::new("view::ToggleDimInactivePanes");
        data.commands
            .push(Command::from_descriptor(CommandDescriptor::new(
                id,
                "Toggle: Dim Inactive Panes",
                "View",
            )));
        let display = KeybindDisplay::default();
        let off = |command| (command == id).then_some(false);
        let mut c = ctx(&data, &display, "dim inactive", None);
        c.toggle_state = &off;
        assert_eq!(build_page(None, &c).rows[0].badge, Some(Badge::Off));

        let on = |command| (command == id).then_some(true);
        c.toggle_state = &on;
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
                        carry: vec!["a".into()],
                    },
                )],
            })
            .unwrap();
        let data = PaletteData {
            submenus: registry,
            dynamic_rows: Some(crate::DynamicRows(std::rc::Rc::new(|_, carry, query| {
                vec![SubmenuItem::new(
                    "dyn",
                    format!("dynamic {} {query}", carry.join("/")),
                    SubmenuAction::Run {
                        id: CommandId::new("search::Toggle"),
                        args: Value::Null,
                        target: labonair_commands_core::CommandTarget::default(),
                    },
                )]
            }))),
            ..PaletteData::default()
        };
        let mut c = ctx(&data, &display, "", None);
        let carry = vec!["host-1".to_string()];
        c.carry = Some(&carry);
        let rows = build_page(Some(CommandSubmenu::Hosts), &c);
        assert_eq!(titles(&rows), ["dynamic host-1 ", "Alpha"]);
        assert!(!rows.rows[0].has_sub && rows.rows[1].has_sub);
        assert_eq!(
            rows.rows[1].key,
            RowKey::Drill {
                submenu: CommandSubmenu::ForwardsQuick,
                carry: vec!["a".into()]
            }
        );
    }

    #[test]
    fn smart_rows_use_search_terms_and_keep_global_section_order() {
        let display = KeybindDisplay::default();
        let mut data = data();
        data.commands.push(Command::from_descriptor(
            CommandDescriptor::new(CommandId::new("search::Toggle"), "Search", "Search")
                .with_search_terms(&["find in files", "grep"]),
        ));
        let search = SearchIndex::from_data(&data);
        let mut c = ctx(&data, &display, "grep", None);
        c.mode = PaletteMode::Smart;
        c.search_index = Some(&search);
        let rows = build_page(None, &c);
        assert_eq!(titles(&rows)[0], "Search");

        let mut c = ctx(&data, &display, "", None);
        c.mode = PaletteMode::Smart;
        c.search_index = Some(&search);
        let rows = build_page(Some(CommandSubmenu::Tabs), &c);
        assert_eq!(titles(&rows), ["alpha", "beta"]);
    }

    #[test]
    fn learning_breaks_text_ties_but_never_beats_a_stronger_match() {
        let display = KeybindDisplay::default();
        let data = PaletteData {
            commands: vec![
                Command::from_descriptor(
                    CommandDescriptor::new(
                        CommandId::new("tab::NewTerminal"),
                        "New Terminal",
                        "Terminal",
                    )
                    .with_search_terms(&["shell"]),
                ),
                Command::from_descriptor(
                    CommandDescriptor::new(
                        CommandId::new("pane::SplitRight"),
                        "Split Pane",
                        "Layout",
                    )
                    .with_search_terms(&["shell"]),
                ),
                Command::from_descriptor(CommandDescriptor::new(
                    CommandId::new("editor::GoToSymbol"),
                    "Shell",
                    "Terminal",
                )),
            ],
            ..PaletteData::default()
        };
        let search = SearchIndex::from_data(&data);
        let mut profile = LearningProfile::default();
        profile.record(CommandId::new("pane::SplitRight"), "shell", None, 1_000);
        let mut c = ctx(&data, &display, "shell", None);
        c.mode = PaletteMode::Smart;
        c.search_index = Some(&search);
        c.learning = &profile;
        c.personalize = true;
        c.learning_now = 1_000;

        assert_eq!(
            titles(&build_page(None, &c)),
            ["Shell", "Split Pane", "New Terminal"]
        );
    }

    #[test]
    fn smart_suggestions_respect_visibility_limit_and_hide_navigators() {
        let (data, display) = (data(), KeybindDisplay::default());
        let recent = [
            CommandId::new("tab::Switch"),
            CommandId::new("tab::NewTerminal"),
        ];
        let search = SearchIndex::from_data(&data);
        let mut c = ctx(&data, &display, "", None);
        c.mode = PaletteMode::Smart;
        c.search_index = Some(&search);
        c.recent = Some(&recent);
        c.suggestion_limit = 1;
        let rows = build_page(None, &c);
        assert_eq!(rows.rows[0].section, "Suggested");
        assert_eq!(
            rows.rows[0].key,
            RowKey::Run {
                id: CommandId::new("tab::NewTerminal"),
                args: Value::Null,
                target: labonair_commands_core::CommandTarget::default(),
            }
        );
        assert_eq!(
            rows.rows
                .iter()
                .filter(|row| row.section == "Suggested")
                .count(),
            1
        );
        c.query = "switch";
        let rows = build_page(None, &c);
        assert_eq!(
            rows.rows
                .iter()
                .filter(|row| matches!(
                    row.key,
                    RowKey::Drill {
                        submenu: CommandSubmenu::Tabs,
                        ..
                    }
                ))
                .count(),
            1
        );

        c.recent = None;
        assert!(build_page(None, &c)
            .rows
            .iter()
            .all(|row| row.section != "Suggested"));
    }
}
