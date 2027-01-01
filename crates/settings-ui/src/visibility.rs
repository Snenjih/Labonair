// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Which Settings rows apply right now: one table of
//! "row is shown only while a controlling value passes a test". Visibility is
//! presentation only; hidden values stay stored and are never rewritten.

use serde_json::Value;

/// What a controlling value must satisfy.
#[derive(Clone, Copy)]
pub(crate) enum Test {
    On,
    Off,
    Is(&'static str),
    /// Any value other than this token.
    Not(&'static str),
    /// An array containing this token.
    Has(&'static str),
}

impl Test {
    fn passes(self, value: &Value) -> bool {
        match self {
            Self::On => value == &Value::Bool(true),
            Self::Off => value == &Value::Bool(false),
            Self::Is(token) => value.as_str() == Some(token),
            Self::Not(token) => value.as_str() != Some(token),
            Self::Has(token) => value
                .as_array()
                .is_some_and(|items| items.iter().any(|item| item.as_str() == Some(token))),
        }
    }
}

/// `(rows, controllers, test)`: each row (a field's JSON path, or `">slug"` for
/// a sub-page link) is shown while any controller is itself shown and passes.
type Rule = (&'static [&'static str], &'static [&'static str], Test);

use Test::{Has, Is, Not, Off, On};

pub(crate) const RULES: &[Rule] = &[
    (
        &["appearance.glassTransparency", "appearance.glassBlur"],
        &["appearance.translucentSurfaces"],
        On,
    ),
    (
        &[
            "appearance.paneHighlightSingle",
            "appearance.paneHighlightColor",
            "appearance.paneHighlightOpacity",
        ],
        &["appearance.paneHighlight"],
        On,
    ),
    // These options only affect the horizontal tab bar.
    (
        &["appearance.tabFillSpace", "appearance.showTabBarBackground"],
        &["appearance.tabsLocation"],
        Not("sidebar"),
    ),
    (
        &["appearance.sidebarStyle"],
        &["appearance.tabsLocation"],
        Is("sidebar"),
    ),
    (
        &["appearance.tabBarPosition"],
        &["appearance.tabsLocation"],
        Not("sidebar"),
    ),
    (
        &["workspace.commandPaletteHistorySize"],
        &["workspace.commandPaletteShowRecent"],
        On,
    ),
    (
        &[
            "editor.vimHlsearch",
            "editor.vimIncsearch",
            "editor.vimSmartcase",
            "editor.vimCursorShapeNormal",
            "editor.vimCursorShapeInsert",
            "editor.vimCursorShapeReplace",
            "editor.vimCursorShapeVisual",
        ],
        &["editor.editorMode"],
        Is("vim"),
    ),
    (
        &["editor.editorRelativeLineNumbers"],
        &["editor.editorLineNumbers"],
        On,
    ),
    (
        &["editor.editorWhitespaceSpace", "editor.editorWhitespaceTab"],
        &["editor.editorWhitespace"],
        Not("none"),
    ),
    (
        &["editor.editorAutoSaveDelay"],
        &["editor.editorAutoSave"],
        On,
    ),
    (
        &["editor.editorCursorBlinkIntervalMs"],
        &["editor.editorCursorBlink"],
        On,
    ),
    (
        &[
            "editor.editorMinimapDisplayIn",
            "editor.editorMinimapThumb",
            "editor.editorMinimapThumbBorder",
            "editor.editorMinimapCurrentLineHighlight",
            "editor.editorMinimapMaxWidthColumns",
        ],
        &["editor.editorMinimap"],
        Not("never"),
    ),
    (
        &[
            "editor.editorScrollbarCursors",
            "editor.editorScrollbarGitDiff",
            "editor.editorScrollbarSearchResults",
            "editor.editorScrollbarSelectedText",
            "editor.editorScrollbarSelectedSymbol",
            "editor.editorScrollbarDiagnostics",
            "editor.editorScrollbarHorizontal",
            "editor.editorScrollbarVertical",
        ],
        &["editor.editorScrollbarShow"],
        Not("never"),
    ),
    (
        &[
            "editor.editorDiagnosticsMaxSeverity",
            "editor.editorErrorLens",
            "editor.editorScrollbarDiagnostics",
        ],
        &["editor.editorDiagnostics"],
        On,
    ),
    (
        &[
            "editor.editorErrorLensDelayMs",
            "editor.editorErrorLensSpacing",
            "editor.editorErrorLensMinimumColumn",
        ],
        &["editor.editorErrorLens"],
        On,
    ),
    (
        &[
            "editor.editorInlayTypeHints",
            "editor.editorInlayParameterHints",
            "editor.editorInlayOtherHints",
            "editor.editorInlayShowBackground",
            "editor.editorInlayEditDebounceMs",
            "editor.editorInlayScrollDebounceMs",
        ],
        &["editor.editorInlayHints"],
        On,
    ),
    (
        &[">inline-hints"],
        &["editor.editorErrorLens", "editor.editorInlayHints"],
        On,
    ),
    (
        &["editor.editorAutocompleteDebounceMs"],
        &["editor.editorCompletion"],
        On,
    ),
    (
        &["editor.editorMinimumSplitDiffWidth"],
        &["editor.editorDiffViewStyle"],
        Is("split"),
    ),
    // Case-sensitive search ignores smart case.
    (
        &["editor.searchSmartCase"],
        &["editor.searchCaseSensitive"],
        Off,
    ),
    (
        &["file_manager.sftpRelativeTimes"],
        &["file_manager.sftpColumns"],
        Has("modified"),
    ),
    (
        &["terminal.terminalCursorBlinkInterval"],
        &["terminal.terminalCursorBlink"],
        On,
    ),
    (
        &[
            "workspace.agentIntegrations.claudeCode",
            "workspace.agentIntegrations.codex",
            "workspace.agentIntegrations.pi",
            "workspace.agentIntegrations.openCode",
            "workspace.agentIntegrations.keepAwake",
            "workspace.notifications.agentActivity.working.showInTabs",
            "workspace.notifications.agentActivity.working.notification",
            "workspace.notifications.agentActivity.working.dockBadge",
            "workspace.notifications.agentActivity.working.sound",
            "workspace.notifications.agentActivity.blocked.showInTabs",
            "workspace.notifications.agentActivity.blocked.notification",
            "workspace.notifications.agentActivity.blocked.dockBadge",
            "workspace.notifications.agentActivity.blocked.sound",
            "workspace.notifications.agentActivity.error.showInTabs",
            "workspace.notifications.agentActivity.error.notification",
            "workspace.notifications.agentActivity.error.dockBadge",
            "workspace.notifications.agentActivity.error.sound",
            "workspace.notifications.agentActivity.done.showInTabs",
            "workspace.notifications.agentActivity.done.notification",
            "workspace.notifications.agentActivity.done.dockBadge",
            "workspace.notifications.agentActivity.done.sound",
        ],
        &["workspace.agentIntegrations.enabled"],
        On,
    ),
    (
        &["workspace.agentIntegrations.keepAwakeCooldownMinutes"],
        &["workspace.agentIntegrations.keepAwake"],
        On,
    ),
    (
        &["workspace.notifications.agentAlertVolume"],
        &[
            "workspace.notifications.agentActivity.working.sound",
            "workspace.notifications.agentActivity.blocked.sound",
            "workspace.notifications.agentActivity.error.sound",
            "workspace.notifications.agentActivity.done.sound",
        ],
        On,
    ),
];

/// The controller that keeps `row` hidden, or `None` while it is shown.
/// `value` returns a controller's effective value; an unknown value hides
/// nothing.
pub(crate) fn hidden_by(row: &str, value: &dyn Fn(&str) -> Option<Value>) -> Option<&'static str> {
    RULES
        .iter()
        .filter(|(rows, _, _)| rows.contains(&row))
        .find(|(_, controllers, test)| {
            !controllers.iter().any(|controller| {
                value(controller).is_none_or(|v| test.passes(&v))
                    && hidden_by(controller, value).is_none()
            })
        })
        .map(|(_, controllers, _)| controllers[0])
}

/// The nearest shown row for `path`: itself, or the control that has to change
/// for it to appear. Search hits and deep links land there.
pub(crate) fn reveal(path: &'static str, value: &dyn Fn(&str) -> Option<Value>) -> &'static str {
    match hidden_by(path, value) {
        Some(controller) => reveal(controller, value),
        None => path,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::all_fields;
    use labonair_settings_content::SettingsContent;
    use serde_json::json;

    fn lookup(content: SettingsContent) -> impl Fn(&str) -> Option<Value> {
        let fields = all_fields();
        move |path| {
            fields
                .iter()
                .find(|f| f.json_path == path)
                .and_then(|f| (f.get)(&content))
        }
    }

    #[test]
    fn rules_reference_real_rows_and_controllers() {
        let fields = all_fields();
        let known = |path: &str| fields.iter().any(|f| f.json_path == path);
        for (rows, controllers, _) in RULES {
            for row in *rows {
                assert!(row.starts_with('>') || known(row), "{row}");
            }
            for controller in *controllers {
                assert!(known(controller), "{controller}");
            }
        }
    }

    #[test]
    fn dependents_follow_their_controllers_through_chains() {
        let mut content = SettingsContent::defaults();
        let defaults = lookup(content.clone());
        for hidden in [
            "appearance.glassBlur",
            "editor.vimHlsearch",
            "editor.editorMinimapThumb",
            "editor.editorErrorLensSpacing",
            "workspace.notifications.agentAlertVolume",
            ">inline-hints",
        ] {
            assert!(hidden_by(hidden, &defaults).is_some(), "{hidden}");
        }
        for shown in [
            "appearance.tabFillSpace",
            "appearance.tabBarPosition",
            "editor.editorRelativeLineNumbers",
            "terminal.terminalCursorBlinkInterval",
            "file_manager.sftpRelativeTimes",
            ">agent-integrations",
            ">notifications-activity",
        ] {
            assert_eq!(hidden_by(shown, &defaults), None, "{shown}");
        }

        content.appearance.translucent_surfaces = Some(true);
        content.appearance.tabs_location = Some("sidebar".to_string());
        let sidebar = lookup(content.clone());
        assert!(hidden_by("appearance.tabBarPosition", &sidebar).is_some());
        assert!(hidden_by("appearance.showTabBarBackground", &sidebar).is_some());
        assert_eq!(
            reveal("appearance.tabBarPosition", &sidebar),
            "appearance.tabsLocation"
        );
        content.editor.editor_error_lens = Some(true);
        let on = lookup(content.clone());
        assert_eq!(hidden_by("appearance.glassBlur", &on), None);
        assert_eq!(hidden_by("editor.editorErrorLensSpacing", &on), None);
        assert_eq!(hidden_by(">inline-hints", &on), None);

        // A hidden controller hides its dependents too.
        content.editor.editor_diagnostics = Some(false);
        let off = lookup(content);
        assert!(hidden_by("editor.editorErrorLensSpacing", &off).is_some());
        assert_eq!(
            reveal("editor.editorErrorLensSpacing", &off),
            "editor.editorDiagnostics"
        );
    }

    #[test]
    fn tests_accept_list_values() {
        assert!(!Not("never").passes(&json!("never")));
        assert!(Not("never").passes(&json!("always")));
        assert!(Has("modified").passes(&json!(["size", "modified"])));
        assert!(!Has("modified").passes(&json!(["size"])));
        assert_eq!(hidden_by("appearance.glassBlur", &|_| None), None);
    }
}
