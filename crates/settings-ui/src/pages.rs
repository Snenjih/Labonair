// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Declarative Settings navigation and field placement.
//!
//! Visible pages are independent of `SettingsContent`'s persisted JSON groups.
//! Page rows use stable JSON paths, while unplaced fields fall back to the
//! first page that owns their persisted group. This lets the UI taxonomy evolve
//! without renaming stored settings or creating duplicate field editors.

use crate::schema::AnyField;
use crate::services::{SettingsSurface, SettingsSurfaceId};

/// One row in a generated page's body.
pub(crate) enum SettingsPageItem {
    /// A collapsible disclosure heading.
    SectionHeader(&'static str),
    /// An [`AnyField`], referenced by its stable JSON path.
    Item(&'static str),
    /// Navigate to the canonical feature-owned surface for this preference.
    OwnerSurface(SettingsSurfaceId),
    /// A full-width button row opening the page's sub-page with this slug
    /// (the Hosts-style entry point to a power-user / advanced area).
    SubPageLink(&'static str),
}

/// What a page or sub-page renders below the standard chrome.
pub(crate) enum PageBody {
    /// Rendered from curated placement groups plus its owning fallback fields.
    Generated(Vec<SettingsPageItem>),
}

/// A `SubPageLink` target for content too large for one scrolling page.
pub(crate) struct SubPage {
    pub title: &'static str,
    /// Deep-link slug suffix, e.g. `"advanced"` under `terminal/advanced`.
    pub slug: &'static str,
    /// One-line summary shown on the [`SettingsPageItem::SubPageLink`] row.
    pub description: &'static str,
    pub body: PageBody,
}

/// A visible Settings category. `fallback_areas` name persisted value groups;
/// they are deliberately separate from the page key and title.
pub(crate) struct SettingsPage {
    pub key: &'static str,
    pub title: &'static str,
    pub slug: &'static str,
    pub fallback_areas: &'static [&'static str],
    pub body: PageBody,
    pub sub_pages: Vec<SubPage>,
}

/// Resolved location for a field in the Settings navigation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct FieldLocation {
    pub page_index: usize,
    pub sub_page_slug: Option<&'static str>,
    pub section: Option<&'static str>,
}

type Group = (&'static str, &'static [&'static str]);

macro_rules! paths {
    ($area:literal: $($key:literal),* $(,)?) => {
        &[$(concat!($area, ".", $key)),*]
    };
}

/// Build the Settings navigation in its visible product order: the eight
/// generated categories, then the owner pages (Keymap, Hosts) that owners
/// contribute at [`labonair_settings::FIRST_OWNER_PAGE_INDEX`].
pub(crate) fn pages(surfaces: &[SettingsSurface]) -> Vec<SettingsPage> {
    let mut pages = vec![
        page(
            "sessions-host",
            "Sessions & Host",
            &[],
            SESSIONS_GROUPS,
            vec![],
        ),
        page(
            "general",
            "General",
            &["general", "workspace"],
            GENERAL_GROUPS,
            vec![
                sub_page(
                    "Agent Integrations",
                    "agent-integrations",
                    "Supported agent tracking and keep-awake settings.",
                    GENERAL_AGENT_INTEGRATIONS,
                ),
                sub_page(
                    "Notifications & Activity",
                    "notifications-activity",
                    "Transient delivery, toast placement and agent activity alerts.",
                    GENERAL_NOTIFICATIONS_ACTIVITY,
                ),
                sub_page(
                    "Command Palette",
                    "command-palette",
                    "Position, size, opacity, history and search mode of the command palette.",
                    GENERAL_PALETTE,
                ),
            ],
        ),
        page(
            "appearance",
            "Appearance",
            &["appearance"],
            APPEARANCE_GROUPS,
            vec![
                sub_page(
                    "Customize Tabs",
                    "customize-tabs",
                    "Tab icons, tab bar shape and behaviour, editor tab indicators.",
                    APPEARANCE_CUSTOMIZE_TABS,
                ),
                sub_page(
                    "Customize Panes",
                    "customize-panes",
                    "Pane padding, active-pane highlight, dimming, focus follows mouse and split balancing.",
                    APPEARANCE_CUSTOMIZE_PANES,
                ),
            ],
        ),
        // Owner surfaces (colour theme, icon theme, background) are inserted
        // into these sections by `compose_owner_surfaces`; the page owns no
        // persisted fields.
        page("themes", "Themes", &[], THEMES_SECTIONS, vec![]),
        SettingsPage {
            key: "editor",
            title: "Editor",
            slug: "editor",
            fallback_areas: &["editor"],
            body: PageBody::Generated(items_from_groups(EDITOR_GROUPS)),
            sub_pages: vec![
                sub_page(
                    "Minimap & Scrollbar",
                    "minimap-scrollbar",
                    "Scrollbar markers and axes, minimap placement and thumb.",
                    EDITOR_MINIMAP_SCROLLBAR,
                ),
                sub_page(
                    "Diffs",
                    "diffs",
                    "Diff layout, base, context lines and hunk controls.",
                    EDITOR_DIFFS,
                ),
            ],
        },
        SettingsPage {
            key: "terminal",
            title: "Terminal",
            slug: "terminal",
            fallback_areas: &["terminal", "connections"],
            body: PageBody::Generated(items_from_groups(TERMINAL_MAIN)),
            sub_pages: vec![sub_page(
                "Advanced",
                "advanced",
                "Input behaviour, tab confirmation and environment variables.",
                TERMINAL_ADVANCED,
            )],
        },
        page(
            "languages-tools",
            "Languages & Tools",
            &[],
            LANGUAGE_GROUPS,
            vec![sub_page(
                "Error Lens & Inlay Hint Details",
                "inline-hints",
                "Inline diagnostic layout, inlay hint kinds and their delays.",
                LANGUAGE_INLINE,
            )],
        ),
        page(
            "search-files",
            "Search & Files",
            &["file_manager"],
            FILE_GROUPS,
            vec![
                sub_page(
                    "Customize Quick Actions",
                    "quick-actions",
                    "Choose and order the toolbar buttons of the Explorer and the SFTP panes.",
                    FILE_QUICK_ACTIONS,
                ),
                sub_page(
                    "Explorer",
                    "explorer",
                    "Tree guides, sticky ancestors, auto-reveal and Git decorations.",
                    FILE_EXPLORER,
                ),
                sub_page(
                    "SFTP Browser",
                    "sftp",
                    "Hidden files, zebra striping, relative times and columns.",
                    FILE_SFTP,
                ),
            ],
        ),
    ];
    compose_owner_surfaces(&mut pages, surfaces);
    pages
}

fn sub_page(
    title: &'static str,
    slug: &'static str,
    description: &'static str,
    groups: &'static [Group],
) -> SubPage {
    SubPage {
        title,
        slug,
        description,
        body: PageBody::Generated(items_from_groups(groups)),
    }
}

fn page(
    key: &'static str,
    title: &'static str,
    fallback_areas: &'static [&'static str],
    groups: &'static [Group],
    sub_pages: Vec<SubPage>,
) -> SettingsPage {
    SettingsPage {
        key,
        title,
        slug: key,
        fallback_areas,
        body: PageBody::Generated(items_from_groups(groups)),
        sub_pages,
    }
}

fn compose_owner_surfaces(pages: &mut Vec<SettingsPage>, surfaces: &[SettingsSurface]) {
    let mut contributed_pages: Vec<(usize, &'static str, SettingsPage)> = Vec::new();
    for surface in surfaces {
        if let Some(page) = pages.iter_mut().find(|page| page.slug == surface.page.slug) {
            insert_owner_surface(page, surface);
            continue;
        }

        if let Some((_, _, page)) = contributed_pages
            .iter_mut()
            .find(|(_, slug, _)| *slug == surface.page.slug)
        {
            insert_owner_surface(page, surface);
            continue;
        }

        let mut page = SettingsPage {
            key: surface.page.slug,
            title: surface.page.title,
            slug: surface.page.slug,
            fallback_areas: &[],
            body: PageBody::Generated(Vec::new()),
            sub_pages: Vec::new(),
        };
        insert_owner_surface(&mut page, surface);
        let insert_at = surface.page.insert_at.unwrap_or(pages.len());
        contributed_pages.push((insert_at, surface.page.slug, page));
    }

    contributed_pages.sort_by_key(|(insert_at, slug, _)| (*insert_at, *slug));
    for (inserted, (insert_at, _, page)) in contributed_pages.into_iter().enumerate() {
        let position = insert_at.saturating_add(inserted).min(pages.len());
        pages.insert(position, page);
    }
}

fn insert_owner_surface(page: &mut SettingsPage, surface: &SettingsSurface) {
    let PageBody::Generated(items) = &mut page.body;
    let Some(section_index) = items.iter().position(
        |item| matches!(item, SettingsPageItem::SectionHeader(section) if *section == surface.page.section),
    ) else {
        items.push(SettingsPageItem::SectionHeader(surface.page.section));
        items.push(SettingsPageItem::OwnerSurface(surface.id));
        return;
    };
    let insert_at = items[section_index + 1..]
        .iter()
        .position(|item| matches!(item, SettingsPageItem::SectionHeader(_)))
        .map(|offset| section_index + 1 + offset)
        .unwrap_or(items.len());
    items.insert(insert_at, SettingsPageItem::OwnerSurface(surface.id));
}

/// Resolve a deep-link slug (`"terminal"`, `"terminal/advanced"`) to a
/// `(page index, sub-page index)` pair.
pub(crate) fn resolve_slug(pages: &[SettingsPage], slug: &str) -> Option<(usize, Option<usize>)> {
    let (page_slug, sub_slug) = match slug.split_once('/') {
        Some((page, sub_page)) => (page, Some(sub_page)),
        None => (slug, None),
    };
    let page_index = pages.iter().position(|page| page.slug == page_slug)?;
    let sub_page_index = sub_slug.and_then(|slug| {
        pages[page_index]
            .sub_pages
            .iter()
            .position(|page| page.slug == slug)
    });
    Some((page_index, sub_page_index))
}

/// Resolve an explicit placement first, then the page that owns the field's
/// persisted value group. Search and deep links use this same route.
pub(crate) fn field_location(pages: &[SettingsPage], field: &AnyField) -> Option<FieldLocation> {
    if let Some(location) = explicit_field_location(pages, field.json_path) {
        return Some(location);
    }
    pages
        .iter()
        .position(|page| page.fallback_areas.contains(&field.area()))
        .map(|page_index| FieldLocation {
            page_index,
            sub_page_slug: None,
            section: None,
        })
}

/// Fields not explicitly placed in any page and owned by this page's fallback
/// groups. An explicit cross-page placement always wins, so a field is never
/// rendered twice merely because its stored group has a fallback page.
pub(crate) fn leftover_fields<'a>(
    page_index: usize,
    pages: &[SettingsPage],
    fields: &'a [AnyField],
) -> Vec<&'a AnyField> {
    fields
        .iter()
        .filter(|field| {
            explicit_field_location(pages, field.json_path).is_none()
                && field_location(pages, field).is_some_and(|location| {
                    location.page_index == page_index
                        && pages[page_index].fallback_areas.contains(&field.area())
                })
        })
        .collect()
}

/// Find the page, sub-page slug, and section of a field explicitly placed by
/// the page groups. Fallback fields are intentionally returned as `None` so
/// callers can keep them in the page's trailing “Other” section.
pub(crate) fn section_label_for_field(
    pages: &[SettingsPage],
    json_path: &str,
) -> Option<FieldLocation> {
    explicit_field_location(pages, json_path)
}

fn explicit_field_location(pages: &[SettingsPage], json_path: &str) -> Option<FieldLocation> {
    for (page_index, page) in pages.iter().enumerate() {
        let PageBody::Generated(items) = &page.body;
        if let Some(section) = section_for_path(items, json_path) {
            return Some(FieldLocation {
                page_index,
                sub_page_slug: None,
                section: Some(section),
            });
        }
        for sub_page in &page.sub_pages {
            let PageBody::Generated(items) = &sub_page.body;
            if let Some(section) = section_for_path(items, json_path) {
                return Some(FieldLocation {
                    page_index,
                    sub_page_slug: Some(sub_page.slug),
                    section: Some(section),
                });
            }
        }
    }
    None
}

/// The page index and section title that host the owner surface `id`.
pub(crate) fn surface_location(
    pages: &[SettingsPage],
    id: SettingsSurfaceId,
) -> Option<(usize, &'static str)> {
    for (page_index, page) in pages.iter().enumerate() {
        let PageBody::Generated(items) = &page.body;
        let mut section = None;
        for item in items {
            match item {
                SettingsPageItem::SectionHeader(label) => section = Some(*label),
                SettingsPageItem::OwnerSurface(surface) if *surface == id => {
                    return section.map(|section| (page_index, section));
                }
                _ => {}
            }
        }
    }
    None
}

fn section_for_path(items: &[SettingsPageItem], json_path: &str) -> Option<&'static str> {
    let mut section = None;
    for item in items {
        match item {
            SettingsPageItem::SectionHeader(label) => section = Some(*label),
            SettingsPageItem::Item(path) if *path == json_path => return section,
            _ => {}
        }
    }
    None
}

/// Expand curated `(section, &[entry])` groups into page rows. An entry is a
/// field's JSON path, or `">slug"` for a [`SettingsPageItem::SubPageLink`] row
/// that sits inline among the section's fields.
fn items_from_groups(groups: &'static [Group]) -> Vec<SettingsPageItem> {
    let mut items = Vec::new();
    for (label, paths) in groups {
        items.push(SettingsPageItem::SectionHeader(label));
        for path in *paths {
            items.push(match path.strip_prefix('>') {
                Some(slug) => SettingsPageItem::SubPageLink(slug),
                None => SettingsPageItem::Item(path),
            });
        }
    }
    items
}

/// Everything about sessions and the session host.
const SESSIONS_GROUPS: &[Group] = &[
    // The background session host is unix-only. Its live rows join this card
    // (`crate::background_host`).
    #[cfg(unix)]
    (crate::background_host::SECTION, &["general.serverLifetime"]),
    (
        "Restore & quit",
        &[
            "general.sessionRestore",
            #[cfg(unix)]
            "terminal.detachedScrollbackLines",
            "workspace.confirmQuitWithActiveSessions",
        ],
    ),
    // The command line owner's surfaces join this card.
    ("Control & command line", paths!("general": "controlSocket")),
];

const GENERAL_GROUPS: &[Group] = &[
    (
        "Startup",
        paths!("general": "defaultStartupTab", "restoreWindowState"),
    ),
    (
        "Workspace",
        &[
            "workspace.showKeySequenceHints",
            ">agent-integrations",
            ">notifications-activity",
            ">command-palette",
        ],
    ),
    ("Updates", paths!("general": "checkForUpdates")),
];

const GENERAL_AGENT_INTEGRATIONS: &[Group] = &[
    (
        "Agent integrations",
        paths!("workspace":
            "agentIntegrations.enabled",
            "agentIntegrations.claudeCode",
            "agentIntegrations.codex",
            "agentIntegrations.pi",
            "agentIntegrations.openCode"
        ),
    ),
    (
        "Keep awake",
        paths!("workspace":
            "agentIntegrations.keepAwake",
            "agentIntegrations.keepAwakeCooldownMinutes"
        ),
    ),
];

const GENERAL_NOTIFICATIONS_ACTIVITY: &[Group] = &[
    (
        "In-App Notifications",
        paths!("workspace": "notifications.toastPosition"),
    ),
    ("Delivery", paths!("workspace": "notifications.delivery")),
    (
        "Agent activity",
        paths!("workspace":
            "notifications.agentActivity.working.showInTabs",
            "notifications.agentActivity.blocked.showInTabs",
            "notifications.agentActivity.error.showInTabs",
            "notifications.agentActivity.done.showInTabs"
        ),
    ),
    (
        "Agent alerts",
        paths!("workspace":
            "notifications.agentActivity.working.notification",
            "notifications.agentActivity.working.dockBadge",
            "notifications.agentActivity.working.sound",
            "notifications.agentActivity.blocked.notification",
            "notifications.agentActivity.blocked.dockBadge",
            "notifications.agentActivity.blocked.sound",
            "notifications.agentActivity.error.notification",
            "notifications.agentActivity.error.dockBadge",
            "notifications.agentActivity.error.sound",
            "notifications.agentActivity.done.notification",
            "notifications.agentActivity.done.dockBadge",
            "notifications.agentActivity.done.sound",
            "notifications.agentAlertVolume"
        ),
    ),
    (
        "Other sources",
        paths!("workspace": "notifications.terminalPrograms"),
    ),
];

const GENERAL_PALETTE: &[Group] = &[
    (
        "Search & results",
        paths!("workspace": "commandPaletteSearchMode", "commandPalettePersonalizeSearch", "commandPaletteShowRecent", "commandPaletteHistorySize", "commandPaletteGroupSections", "commandPaletteWrapAround", "commandPaletteCloseOnOverlayClick"),
    ),
    (
        "Window",
        paths!("workspace": "commandPalettePosition", "commandPaletteSize", "commandPaletteOpacity"),
    ),
];

/// Appearance owns app-wide chrome only: colour scheme and surface material,
/// density and motion, panes and tabs, UI font and glyph smoothing (which
/// affects UI, editor and terminal text alike). Editor and terminal fonts live
/// on their own pages.
const APPEARANCE_GROUPS: &[Group] = &[
    // Adjacent tile fields share one card, side by side.
    (
        "Interface",
        &[
            "general.theme",
            "appearance.translucentSurfaces",
            "appearance.glassTransparency",
            "appearance.glassBlur",
            "appearance.uiDensity",
            "appearance.cornerRadiusScale",
            "appearance.animations",
            "appearance.zenModeShowStatusbar",
        ],
    ),
    (
        "Panes & Tabs",
        &[
            "appearance.paneLayout",
            "appearance.tabsLocation",
            "appearance.sidebarStyle",
            "workspace.showNavHistoryButtons",
            "appearance.tabBarPosition",
            ">customize-tabs",
            ">customize-panes",
        ],
    ),
    (
        "Typography",
        paths!("appearance": "appFontFamily", "appFontSize", "appFontWeight", "appLineHeight", "appFontLigatures", "fontSmoothing"),
    ),
];

const APPEARANCE_CUSTOMIZE_TABS: &[Group] = &[
    ("Tab icons", paths!("appearance": "tabIconCount")),
    (
        "Tab bar",
        &[
            "appearance.tabShape",
            "appearance.tabFillSpace",
            "appearance.showTabBarBackground",
            "workspace.showTabBarButtons",
        ],
    ),
    (
        "Editor tabs",
        &[
            "workspace.showEditorTabGitStatus",
            "workspace.showEditorTabDiagnostics",
        ],
    ),
];

const APPEARANCE_CUSTOMIZE_PANES: &[Group] = &[
    (
        "Spacing",
        paths!("appearance": "panePaddingX", "panePaddingY"),
    ),
    (
        "Focus",
        &[
            "appearance.paneHighlight",
            "appearance.paneHighlightSingle",
            "appearance.paneHighlightColor",
            "appearance.paneHighlightOpacity",
            "appearance.dimInactivePanes",
            "workspace.focusFollowsMouse",
        ],
    ),
    ("Splits", paths!("workspace": "autobalanceSplits")),
];

/// Section headers of the Themes page; the owners of the colour theme, icon
/// theme and background contribute their surfaces into them.
const THEMES_SECTIONS: &[Group] = &[
    ("Color theme", &[]),
    ("Icon theme", &[]),
    ("Background", &[]),
];

const EDITOR_GROUPS: &[Group] = &[
    (
        "Font",
        paths!("editor": "editorFontFamily", "editorFontSize", "editorFontWeight", "editorLineHeight", "editorFontLigatures", "editorTheme"),
    ),
    (
        "Editing",
        paths!("editor": "editorMode", "editorTabSize", "editorIndentWithTabs", "editorAutoCloseBrackets", "editorAutoSurround", "editorMultiCursorModifier", "editorDragAndDropSelection"),
    ),
    (
        "Vim",
        paths!("editor": "vimHlsearch", "vimIncsearch", "vimSmartcase", "vimCursorShapeNormal", "vimCursorShapeInsert", "vimCursorShapeReplace", "vimCursorShapeVisual"),
    ),
    (
        "Files & Saving",
        paths!("editor": "editorAutoSave", "editorAutoSaveDelay", "editorFormatOnSave", "editorTrimTrailingWhitespace", "editorInsertFinalNewline", "editorMaxFileSizeMb"),
    ),
    (
        "Display",
        &[
            "editor.editorLineNumbers",
            "editor.editorRelativeLineNumbers",
            "editor.editorWordWrap",
            "editor.editorWhitespace",
            "editor.editorWhitespaceSpace",
            "editor.editorWhitespaceTab",
            "editor.editorIndentationGuides",
            "editor.editorRulers",
            "editor.editorStickyContext",
            "editor.editorHighlightCurrentLine",
            "editor.editorBracketMatching",
            "editor.editorSelectionHighlight",
            "editor.editorRoundedSelection",
            ">minimap-scrollbar",
        ],
    ),
    (
        "Cursor",
        paths!("editor": "editorCursorStyle", "editorCursorBlink", "editorCursorBlinkIntervalMs"),
    ),
    (
        "Scrolling & Mouse",
        paths!("editor": "editorScrollBeyondLastLine", "editorVerticalScrollMargin", "editorScrollSensitivity", "editorFastScrollSensitivity", "editorMouseWheelZoom"),
    ),
    (
        "Toolbar & Status",
        paths!("editor": "editorToolbarBreadcrumbs", "editorToolbarQuickActions", "editorSelectionsMenu", "editorToolbarCodeActions", "editorShowOutline", "editorShowCursorPosition", "editorShowSelectionStats", "editorGitBlameStatus"),
    ),
    (
        "Git",
        &[
            "editor.editorGitGutter",
            "editor.editorGitWordDiff",
            ">diffs",
        ],
    ),
];

const EDITOR_DIFFS: &[Group] = &[
    (
        "Diff view",
        paths!("editor": "editorDiffViewStyle", "editorMinimumSplitDiffWidth", "editorDiffHunkStyle", "editorDiffShowStageRestoreButtons"),
    ),
    (
        "Diff content",
        paths!("editor": "editorDiffBase", "editorDiffSoloShowFullFile", "editorDiffCollapseUntracked", "editorDiffExcerptContextLines", "editorDiffExpandExcerptLines"),
    ),
];

const EDITOR_MINIMAP_SCROLLBAR: &[Group] = &[
    (
        "Scrollbar",
        paths!("editor":
            "editorScrollbarShow",
            "editorScrollbarCursors",
            "editorScrollbarGitDiff",
            "editorScrollbarSearchResults",
            "editorScrollbarSelectedText",
            "editorScrollbarSelectedSymbol",
            "editorScrollbarDiagnostics",
            "editorScrollbarHorizontal",
            "editorScrollbarVertical"
        ),
    ),
    (
        "Minimap",
        paths!("editor":
            "editorMinimap",
            "editorMinimapDisplayIn",
            "editorMinimapThumb",
            "editorMinimapThumbBorder",
            "editorMinimapCurrentLineHighlight",
            "editorMinimapMaxWidthColumns"
        ),
    ),
];

const LANGUAGE_GROUPS: &[Group] = &[
    (
        "Code Intelligence",
        paths!("editor": "editorCompletion", "editorAutocompleteDebounceMs", "editorHover", "editorSemanticTokens", "editorCodeLens", "editorLspDocumentColors"),
    ),
    (
        "Diagnostics & Hints",
        &[
            "editor.editorDiagnostics",
            "editor.editorDiagnosticsMaxSeverity",
            "editor.editorErrorLens",
            "editor.editorInlayHints",
            ">inline-hints",
        ],
    ),
];

const LANGUAGE_INLINE: &[Group] = &[
    (
        "Error Lens",
        paths!("editor": "editorErrorLensDelayMs", "editorErrorLensSpacing", "editorErrorLensMinimumColumn"),
    ),
    (
        "Inlay Hints",
        paths!("editor": "editorInlayTypeHints", "editorInlayParameterHints", "editorInlayOtherHints", "editorInlayShowBackground", "editorInlayEditDebounceMs", "editorInlayScrollDebounceMs"),
    ),
];

const FILE_GROUPS: &[Group] = &[
    (
        "Browsing",
        &[
            ">quick-actions",
            "file_manager.explorerShowHiddenByDefault",
            "editor.imageViewerUnit",
            ">explorer",
            ">sftp",
        ],
    ),
    (
        "Search",
        paths!("editor": "searchCaseSensitive", "searchSmartCase", "searchWholeWord", "searchRegex", "searchWrap", "searchCenterOnMatch", "searchSeedFromCursor"),
    ),
    (
        "Project Search",
        paths!("editor": "searchOnType", "searchIncludeIgnored"),
    ),
];

const FILE_QUICK_ACTIONS: &[Group] = &[
    ("Explorer", paths!("file_manager": "explorerQuickActions")),
    ("SFTP Browser", paths!("file_manager": "sftpQuickActions")),
];

const FILE_EXPLORER: &[Group] = &[
    (
        "Explorer Tree",
        paths!("file_manager":
            "explorerIndentGuides",
            "explorerStickyAncestors",
            "explorerAutoRevealActiveFile",
            "explorerFoldSingleChildDirs"
        ),
    ),
    (
        "Explorer & Source Control",
        paths!("file_manager":
            "explorerGitDecorations",
            "scmFileTree"
        ),
    ),
];

const FILE_SFTP: &[Group] = &[(
    "SFTP Browser",
    paths!("file_manager":
        "sftpShowHiddenFiles",
        "sftpShowUpFolder",
        "sftpZebraStriping",
        "sftpRelativeTimes",
        "sftpColumns"
    ),
)];

const TERMINAL_MAIN: &[Group] = &[
    (
        "Font",
        paths!("terminal": "terminalFontFamily", "terminalFontSize", "terminalFontWeight", "terminalLineHeight", "terminalFontLigatures", "terminalFontFallbacks"),
    ),
    (
        "Appearance",
        paths!("terminal": "terminalOpacity", "terminalMinimumContrast"),
    ),
    (
        "Cursor",
        paths!("terminal": "terminalCursorStyle", "terminalCursorBlink", "terminalCursorBlinkInterval", "terminalCursorForceStyle"),
    ),
    (
        "Shell & Sessions",
        &["terminal.terminalShell", "terminal.confirmCloseTerminalTab"],
    ),
    (
        "Scrolling",
        paths!("terminal": "terminalScrollback", "terminalScrollSensitivity", "terminalFastScrollModifier", "scrollbackMaxSizeMb", "scrollbackRetentionDays"),
    ),
    ("Sound", paths!("terminal": "terminalBell")),
    (
        "Connections",
        paths!("connections": "sshConnectTimeoutSecs", "sshKeepaliveIntervalSecs", "sshKeepaliveMaxFailures", "forwardsDefaultListenHost", "forwardsAutoReconnect", "forwardsConfirmPublicBind"),
    ),
    ("Advanced", &[">advanced"]),
];

const TERMINAL_ADVANCED: &[Group] = &[
    (
        "Input",
        paths!("terminal":
            "terminalCopyOnSelect",
            "terminalRightClickPastes",
            "terminalOptionAsMeta",
            "terminalWordSeparator"
        ),
    ),
    (
        "Environment",
        paths!("terminal":
            "terminalEnvironmentVariables",
            "terminalShellArgs"
        ),
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::all_fields;

    fn pages() -> Vec<SettingsPage> {
        let surfaces = [
            SettingsSurface::new(
                SettingsSurfaceId::new("app-themes"),
                "App theme",
                "Choose a color theme and preview its variants.",
                "Choose theme…",
                crate::services::SettingsSurfacePage::section("themes", "Themes", "Color theme"),
            ),
            SettingsSurface::new(
                SettingsSurfaceId::new("icon-themes"),
                "Icon theme",
                "Choose the icon set used throughout the app.",
                "Choose icons…",
                crate::services::SettingsSurfacePage::section("themes", "Themes", "Icon theme"),
            ),
            SettingsSurface::new(
                SettingsSurfaceId::new("backgrounds"),
                "Background image",
                "Choose a background image and adjust its appearance.",
                "Choose background…",
                crate::services::SettingsSurfacePage::section("themes", "Themes", "Background"),
            )
            .inline(),
            SettingsSurface::new(
                SettingsSurfaceId::new("keymap"),
                "Keyboard shortcuts",
                "Browse and edit the shortcuts provided by Labonair.",
                "Open keymap editor…",
                crate::services::SettingsSurfacePage::new_page(
                    "keymap",
                    "Keymap",
                    "Keyboard shortcuts",
                    labonair_settings::FIRST_OWNER_PAGE_INDEX,
                ),
            ),
        ];
        super::pages(&surfaces)
    }
    use std::collections::HashSet;

    fn all_placed_paths(pages: &[SettingsPage]) -> Vec<&'static str> {
        let mut paths = Vec::new();
        for page in pages {
            collect(&page.body, &mut paths);
            for sub_page in &page.sub_pages {
                collect(&sub_page.body, &mut paths);
            }
        }
        paths
    }

    fn collect(body: &PageBody, paths: &mut Vec<&'static str>) {
        let PageBody::Generated(items) = body;
        for item in items {
            if let SettingsPageItem::Item(path) = item {
                paths.push(path);
            }
        }
    }

    #[test]
    fn every_field_resolves_to_one_page_without_duplicate_explicit_rows() {
        let pages = pages();
        let fields = all_fields();
        let placed = all_placed_paths(&pages);
        let mut unique = HashSet::new();
        for path in &placed {
            assert!(unique.insert(path), "explicit placement repeats `{path}`");
            assert!(
                fields.iter().any(|field| field.json_path == *path),
                "explicit placement references missing field `{path}`"
            );
        }

        for field in &fields {
            assert!(
                field_location(&pages, field).is_some(),
                "field `{}` is not reachable from Settings",
                field.json_path
            );
        }
    }

    #[test]
    fn every_field_is_curated_and_no_page_has_an_other_section() {
        let pages = pages();
        let fields = all_fields();
        for index in 0..pages.len() {
            let leftover: Vec<_> = leftover_fields(index, &pages, &fields)
                .iter()
                .map(|field| field.json_path)
                .filter(|path| {
                    cfg!(unix)
                        || !["general.serverLifetime", "terminal.detachedScrollbackLines"]
                            .contains(path)
                })
                .collect();
            assert!(leftover.is_empty(), "{}: {leftover:?}", pages[index].key);
        }
    }

    #[test]
    fn appearance_pairs_its_visual_choices_in_tile_rows() {
        let pages = pages();
        let appearance = pages.iter().find(|page| page.key == "appearance").unwrap();
        let PageBody::Generated(items) = &appearance.body;
        let paths: Vec<_> = items
            .iter()
            .filter_map(|item| match item {
                SettingsPageItem::Item(path) => Some(*path),
                _ => None,
            })
            .collect();
        for pair in [
            ["general.theme", "appearance.translucentSurfaces"],
            ["appearance.paneLayout", "appearance.tabsLocation"],
        ] {
            assert!(paths.windows(2).any(|w| w == pair), "{pair:?}");
        }
    }

    #[test]
    fn every_role_has_the_same_typography_settings_in_the_same_order() {
        let pages = pages();
        let place = |path: &str| {
            section_label_for_field(&pages, path)
                .map(|location| (pages[location.page_index].key, location.section))
        };
        // (area, page section, json key prefix, appearance spells the UI role `app`)
        for (area, section, prefix, line) in [
            ("appearance", "Typography", "app", "appLineHeight"),
            ("editor", "Font", "editor", "editorLineHeight"),
            ("terminal", "Font", "terminal", "terminalLineHeight"),
        ] {
            let suffixes = ["FontFamily", "FontSize", "FontWeight", "", "FontLigatures"];
            for suffix in suffixes {
                let key = if suffix.is_empty() {
                    line.to_string()
                } else {
                    format!("{prefix}{suffix}")
                };
                let path = format!("{area}.{key}");
                assert_eq!(place(&path), Some((area, Some(section))), "{path}");
            }
        }
        // Glyph smoothing is one global rasteriser setting, listed once.
        assert_eq!(
            place("appearance.fontSmoothing"),
            Some(("appearance", Some("Typography")))
        );
    }

    #[test]
    fn sub_page_links_sit_inline_in_a_topical_section() {
        let pages = pages();
        for page in &pages {
            let PageBody::Generated(items) = &page.body;
            assert!(
                !items
                    .iter()
                    .any(|i| matches!(i, SettingsPageItem::SectionHeader("More settings"))),
                "{}: no catch-all link section",
                page.key
            );
        }
        let section_of_link = |page: &str, slug: &str| {
            let page = pages.iter().find(|p| p.key == page).unwrap();
            let PageBody::Generated(items) = &page.body;
            let mut section = "";
            for item in items {
                match item {
                    SettingsPageItem::SectionHeader(label) => section = label,
                    SettingsPageItem::SubPageLink(s) if *s == slug => return Some(section),
                    _ => {}
                }
            }
            None
        };
        assert_eq!(
            section_of_link("appearance", "customize-panes"),
            Some("Panes & Tabs")
        );
        assert_eq!(
            section_of_link("appearance", "customize-tabs"),
            Some("Panes & Tabs")
        );
        assert_eq!(section_of_link("editor", "diffs"), Some("Git"));
        assert_eq!(
            section_of_link("editor", "minimap-scrollbar"),
            Some("Display")
        );
        assert_eq!(
            section_of_link("general", "agent-integrations"),
            Some("Workspace")
        );
        assert_eq!(
            section_of_link("general", "notifications-activity"),
            Some("Workspace")
        );
        assert_eq!(section_of_link("search-files", "sftp"), Some("Browsing"));
    }

    #[test]
    fn power_user_sub_pages_are_linked_and_non_empty() {
        let pages = pages();
        for page in &pages {
            let PageBody::Generated(items) = &page.body;
            for sub in &page.sub_pages {
                assert!(
                    items
                        .iter()
                        .any(|i| matches!(i, SettingsPageItem::SubPageLink(s) if *s == sub.slug)),
                    "{}/{} has no link",
                    page.key,
                    sub.slug
                );
                let PageBody::Generated(rows) = &sub.body;
                assert!(rows.iter().any(|i| matches!(i, SettingsPageItem::Item(_))));
            }
        }
        for slug in [
            "general/command-palette",
            "appearance/customize-tabs",
            "appearance/customize-panes",
            "search-files/sftp",
        ] {
            assert!(
                matches!(resolve_slug(&pages, slug), Some((_, Some(_)))),
                "{slug}"
            );
        }
    }

    #[test]
    fn navigation_taxonomy_is_independent_of_persisted_areas() {
        let pages = pages();
        let fields = all_fields();
        let titles: Vec<_> = pages.iter().map(|page| page.title).collect();
        assert_eq!(
            titles,
            [
                "Sessions & Host",
                "General",
                "Appearance",
                "Themes",
                "Editor",
                "Terminal",
                "Languages & Tools",
                "Search & Files",
                "Keymap",
            ]
        );
        // Owner pages start right after the generated categories.
        assert_eq!(
            pages.iter().position(|page| page.key == "keymap"),
            Some(labonair_settings::FIRST_OWNER_PAGE_INDEX)
        );
        for removed in ["window-layout", "version-control", "network"] {
            assert!(
                pages.iter().all(|page| page.key != removed),
                "`{removed}` page was folded into other categories"
            );
        }
        for (page_index, page) in pages.iter().enumerate() {
            let has_fields = fields.iter().any(|field| {
                field_location(&pages, field)
                    .is_some_and(|location| location.page_index == page_index)
            });
            let PageBody::Generated(items) = &page.body;
            let has_owner_surface = items
                .iter()
                .any(|item| matches!(item, SettingsPageItem::OwnerSurface(_)));
            assert!(
                has_fields || has_owner_surface,
                "Settings category `{}` has no content",
                page.title
            );
        }
    }

    #[test]
    fn redistributed_fields_land_on_their_new_pages() {
        let pages = pages();
        let place = |path: &str| {
            section_label_for_field(&pages, path)
                .map(|location| (pages[location.page_index].key, location.section))
        };
        for path in [
            "general.sessionRestore",
            "general.controlSocket",
            "workspace.confirmQuitWithActiveSessions",
            #[cfg(unix)]
            "general.serverLifetime",
            #[cfg(unix)]
            "terminal.detachedScrollbackLines",
        ] {
            assert_eq!(place(path).map(|p| p.0), Some("sessions-host"), "{path}");
        }
        assert_eq!(
            place("general.serverLifetime"),
            Some(("sessions-host", Some("Session host")))
        );
        assert_eq!(
            place("terminal.detachedScrollbackLines"),
            Some(("sessions-host", Some("Restore & quit")))
        );
        assert_eq!(
            place("general.sessionRestore"),
            Some(("sessions-host", Some("Restore & quit")))
        );
        assert_eq!(
            place("workspace.confirmQuitWithActiveSessions"),
            Some(("sessions-host", Some("Restore & quit")))
        );
        assert_eq!(
            place("appearance.tabsLocation"),
            Some(("appearance", Some("Panes & Tabs")))
        );
        assert_eq!(
            place("appearance.tabBarPosition"),
            Some(("appearance", Some("Panes & Tabs")))
        );
        assert_eq!(
            place("appearance.zenModeShowStatusbar"),
            Some(("appearance", Some("Interface")))
        );
        assert_eq!(
            place("appearance.translucentSurfaces"),
            Some(("appearance", Some("Interface")))
        );
        assert_eq!(
            place("appearance.paneLayout"),
            Some(("appearance", Some("Panes & Tabs")))
        );
        assert_eq!(
            place("appearance.animations"),
            Some(("appearance", Some("Interface")))
        );
        assert_eq!(
            place("workspace.focusFollowsMouse"),
            Some(("appearance", Some("Focus")))
        );
        assert_eq!(
            place("workspace.autobalanceSplits"),
            Some(("appearance", Some("Splits")))
        );
        assert_eq!(
            place("appearance.panePaddingX"),
            Some(("appearance", Some("Spacing")))
        );
        assert_eq!(
            place("appearance.tabIconCount"),
            Some(("appearance", Some("Tab icons")))
        );
        assert_eq!(
            place("workspace.showKeySequenceHints"),
            Some(("general", Some("Workspace")))
        );
        assert_eq!(
            place("general.restoreWindowState"),
            Some(("general", Some("Startup")))
        );
        assert_eq!(
            place("editor.editorGitGutter"),
            Some(("editor", Some("Git")))
        );
        assert_eq!(
            place("editor.editorGitWordDiff"),
            Some(("editor", Some("Git")))
        );
        assert_eq!(
            place("file_manager.explorerGitDecorations"),
            Some(("search-files", Some("Explorer & Source Control")))
        );
        assert_eq!(
            place("file_manager.scmFileTree"),
            Some(("search-files", Some("Explorer & Source Control")))
        );
        for ssh in [
            "connections.sshConnectTimeoutSecs",
            "connections.sshKeepaliveIntervalSecs",
            "connections.sshKeepaliveMaxFailures",
        ] {
            assert_eq!(place(ssh), Some(("terminal", Some("Connections"))));
        }
    }

    #[test]
    fn keymap_page_links_to_the_canonical_keymap_owner() {
        let pages = pages();
        let (page_index, sub_page_index) = resolve_slug(&pages, "keymap").unwrap();
        assert_eq!(sub_page_index, None);
        assert_eq!(pages[page_index].title, "Keymap");
        let PageBody::Generated(items) = &pages[page_index].body;
        assert!(items.iter().any(|item| matches!(
            item,
            SettingsPageItem::OwnerSurface(id) if *id == SettingsSurfaceId::new("keymap")
        )));
    }

    #[test]
    fn themes_page_hosts_the_owner_theme_icon_and_background_surfaces() {
        let pages = pages();
        let themes = pages
            .iter()
            .find(|page| page.key == "themes")
            .expect("Themes page exists");
        let PageBody::Generated(items) = &themes.body;
        let mut section = "";
        let mut placed = Vec::new();
        for item in items {
            match item {
                SettingsPageItem::SectionHeader(label) => section = label,
                SettingsPageItem::OwnerSurface(id) => placed.push((section, *id)),
                SettingsPageItem::Item(path) => panic!("Themes owns no field rows: `{path}`"),
                SettingsPageItem::SubPageLink(_) => {}
            }
        }
        assert_eq!(
            placed,
            [
                ("Color theme", SettingsSurfaceId::new("app-themes")),
                ("Icon theme", SettingsSurfaceId::new("icon-themes")),
                ("Background", SettingsSurfaceId::new("backgrounds")),
            ]
        );
        // Appearance keeps only value fields; no owner surface lives there.
        let appearance = pages.iter().find(|page| page.key == "appearance").unwrap();
        let PageBody::Generated(items) = &appearance.body;
        assert!(items
            .iter()
            .all(|item| !matches!(item, SettingsPageItem::OwnerSurface(_))));
        assert_eq!(
            section_label_for_field(&pages, "general.theme").map(|location| location.section),
            Some(Some("Interface"))
        );
    }

    #[test]
    fn field_section_lookup_routes_cross_group_placements() {
        let pages = pages();
        let index = |key: &str| pages.iter().position(|page| page.key == key).unwrap();
        assert_eq!(
            section_label_for_field(&pages, "terminal.terminalCursorStyle"),
            Some(FieldLocation {
                page_index: index("terminal"),
                sub_page_slug: None,
                section: Some("Cursor"),
            })
        );
        assert_eq!(
            section_label_for_field(&pages, "terminal.terminalCopyOnSelect"),
            Some(FieldLocation {
                page_index: index("terminal"),
                sub_page_slug: Some("advanced"),
                section: Some("Input"),
            })
        );
        assert_eq!(
            section_label_for_field(&pages, "editor.editorFormatOnSave"),
            Some(FieldLocation {
                page_index: index("editor"),
                sub_page_slug: None,
                section: Some("Files & Saving"),
            })
        );
        assert_eq!(section_label_for_field(&pages, "terminal.notPresent"), None);
    }

    #[test]
    fn explicit_cross_page_fields_are_not_in_their_storage_fallback() {
        let pages = pages();
        let fields = all_fields();
        let appearance = pages
            .iter()
            .position(|page| page.key == "appearance")
            .unwrap();
        let general = pages.iter().position(|page| page.key == "general").unwrap();
        // `general.theme` is stored under `general` but shown on Appearance.
        assert!(leftover_fields(general, &pages, &fields)
            .iter()
            .all(|field| field.json_path != "general.theme"));
        assert!(leftover_fields(appearance, &pages, &fields)
            .iter()
            .all(|field| field.json_path != "appearance.tabsLocation"));
    }

    #[test]
    fn resolve_slug_rejects_unknown_page_or_sub_page() {
        let pages = pages();
        let terminal = pages
            .iter()
            .position(|page| page.key == "terminal")
            .unwrap();
        assert_eq!(resolve_slug(&pages, "does-not-exist"), None);
        assert_eq!(resolve_slug(&pages, "window-layout"), None);
        assert_eq!(
            resolve_slug(&pages, "terminal/does-not-exist"),
            Some((terminal, None))
        );
        assert_eq!(
            resolve_slug(&pages, "terminal/advanced"),
            Some((terminal, Some(0)))
        );
    }
}
