// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

use super::*;
use labonair_settings_content::areas::AREAS;
use std::collections::HashSet;

/// Structural sanity: every `json_path` is `area.localKey` and every
/// `area` segment is a real `SettingsContent` top-level field (reuses the
/// same `FIELD_NAMES` contract `labonair-settings-content`'s own tests
/// enforce).
#[test]
fn every_field_area_is_a_real_settings_content_module() {
    let areas: HashSet<&str> = AREAS.iter().map(|a| a.target_module).collect();
    for f in all_fields() {
        assert!(
            areas.contains(f.area()),
            "field `{}` has unknown area `{}`",
            f.json_path,
            f.area()
        );
    }
}

#[test]
fn editor_selections_menu_is_an_exposed_switch() {
    let field = all_fields()
        .into_iter()
        .find(|field| field.json_path == "editor.editorSelectionsMenu")
        .expect("editor selections-menu setting");
    assert!(matches!(field.control, FieldControl::Switch));

    let mut content = SettingsContent::default();
    assert!((field.set)(&mut content, Value::Bool(false)));
    assert_eq!((field.get)(&content), Some(Value::Bool(false)));
}

#[test]
fn image_viewer_unit_is_an_exposed_select() {
    let field = all_fields()
        .into_iter()
        .find(|field| field.json_path == "editor.imageViewerUnit")
        .expect("image viewer unit setting");
    match field.control {
        FieldControl::Select(options) => {
            assert!(options.contains(&("binary", "Binary (KiB, MiB)")));
            assert!(options.contains(&("decimal", "Decimal (kB, MB)")));
        }
        _ => panic!("image viewer unit should use a select control"),
    }

    let mut content = SettingsContent::defaults();
    assert!((field.set)(&mut content, Value::String("decimal".into())));
    assert_eq!((field.get)(&content), Some(Value::String("decimal".into())));
}

#[test]
fn workspace_switch_settings_are_exposed() {
    let fields = all_fields();
    for path in [
        "workspace.showNavHistoryButtons",
        "workspace.showTabBarButtons",
        "workspace.showEditorTabGitStatus",
        "workspace.showEditorTabDiagnostics",
        "workspace.focusFollowsMouse",
        "workspace.autobalanceSplits",
        "workspace.showKeySequenceHints",
        "workspace.renderDiagnosticsOverlay",
        "workspace.renderDiagnosticsFlash",
    ] {
        let field = fields
            .iter()
            .find(|field| field.json_path == path)
            .expect("tab-bar visibility setting");
        assert!(matches!(field.control, FieldControl::Switch));

        let mut content = SettingsContent::defaults();
        assert!((field.set)(&mut content, Value::Bool(false)));
        assert_eq!((field.get)(&content), Some(Value::Bool(false)));
    }
}

#[test]
fn search_center_on_match_is_an_exposed_switch() {
    let field = all_fields()
        .into_iter()
        .find(|field| field.json_path == "editor.searchCenterOnMatch")
        .expect("search center-on-match setting");
    assert!(matches!(field.control, FieldControl::Switch));

    let mut content = SettingsContent::defaults();
    assert!((field.set)(&mut content, Value::Bool(true)));
    assert_eq!((field.get)(&content), Some(Value::Bool(true)));
}

#[test]
fn editor_inlay_hint_controls_are_registered_and_editable() {
    let mut content = SettingsContent::default();
    for path in [
        "editor.editorInlayHints",
        "editor.editorInlayTypeHints",
        "editor.editorInlayParameterHints",
        "editor.editorInlayOtherHints",
        "editor.editorInlayShowBackground",
    ] {
        let field = all_fields()
            .into_iter()
            .find(|field| field.json_path == path)
            .unwrap_or_else(|| panic!("missing inlay setting {path}"));
        assert!(matches!(field.control, FieldControl::Switch));
        assert!((field.set)(&mut content, Value::Bool(false)));
        assert_eq!((field.get)(&content), Some(Value::Bool(false)));
    }
    for path in [
        "editor.editorInlayEditDebounceMs",
        "editor.editorInlayScrollDebounceMs",
    ] {
        let field = all_fields()
            .into_iter()
            .find(|field| field.json_path == path)
            .unwrap_or_else(|| panic!("missing inlay setting {path}"));
        assert!(matches!(field.control, FieldControl::Int { .. }));
        assert!((field.set)(&mut content, Value::from(450)));
        assert_eq!((field.get)(&content), Some(Value::from(450)));
    }
}

#[test]
fn editor_error_lens_controls_are_registered_and_editable() {
    let mut content = SettingsContent::default();
    let fields = all_fields();
    let severity = fields
        .iter()
        .find(|field| field.json_path == "editor.editorDiagnosticsMaxSeverity")
        .expect("diagnostic severity setting");
    assert!(matches!(severity.control, FieldControl::Select(_)));
    assert!((severity.set)(
        &mut content,
        Value::String("warning".into())
    ));
    assert_eq!(
        (severity.get)(&content),
        Some(Value::String("warning".into()))
    );

    let enabled = fields
        .iter()
        .find(|field| field.json_path == "editor.editorErrorLens")
        .expect("Error Lens setting");
    assert!(matches!(enabled.control, FieldControl::Switch));
    assert!((enabled.set)(&mut content, Value::Bool(true)));
    assert_eq!((enabled.get)(&content), Some(Value::Bool(true)));

    for path in [
        "editor.editorErrorLensDelayMs",
        "editor.editorErrorLensSpacing",
        "editor.editorErrorLensMinimumColumn",
    ] {
        let field = fields
            .iter()
            .find(|field| field.json_path == path)
            .unwrap_or_else(|| panic!("missing Error Lens setting {path}"));
        assert!(matches!(field.control, FieldControl::Int { .. }));
        assert!((field.set)(&mut content, Value::from(250)));
        assert_eq!((field.get)(&content), Some(Value::from(250)));
    }
}

#[test]
fn editor_document_color_mode_is_registered_and_editable() {
    let mut content = SettingsContent::default();
    let field = all_fields()
        .into_iter()
        .find(|field| field.json_path == "editor.editorLspDocumentColors")
        .expect("document colors setting");
    assert!(matches!(field.control, FieldControl::Select(_)));
    assert!((field.set)(&mut content, Value::String("inline".into())));
    assert_eq!((field.get)(&content), Some(Value::String("inline".into())));
}

#[test]
fn editor_toolbar_contributions_are_exposed_as_switches() {
    let paths = [
        "editor.editorToolbarBreadcrumbs",
        "editor.editorToolbarQuickActions",
        "editor.editorSelectionsMenu",
        "editor.editorToolbarCodeActions",
    ];
    for path in paths {
        let field = all_fields()
            .into_iter()
            .find(|field| field.json_path == path)
            .unwrap_or_else(|| panic!("missing toolbar setting {path}"));
        assert!(matches!(field.control, FieldControl::Switch));
        let mut content = SettingsContent::default();
        assert!((field.set)(&mut content, Value::Bool(false)));
        assert_eq!((field.get)(&content), Some(Value::Bool(false)));
    }
}

#[test]
fn editor_indentation_guides_is_an_exposed_switch() {
    let field = all_fields()
        .into_iter()
        .find(|field| field.json_path == "editor.editorIndentationGuides")
        .expect("editor indentation-guides setting");
    assert!(matches!(field.control, FieldControl::Switch));
}

#[test]
fn editor_bracket_matching_is_an_exposed_switch() {
    let field = all_fields()
        .into_iter()
        .find(|field| field.json_path == "editor.editorBracketMatching")
        .expect("editor bracket-matching setting");
    assert!(matches!(field.control, FieldControl::Switch));

    let mut content = SettingsContent::default();
    assert!((field.set)(&mut content, Value::Bool(false)));
    assert_eq!((field.get)(&content), Some(Value::Bool(false)));
}

#[test]
fn editor_bracket_input_preferences_are_exposed_switches() {
    for path in [
        "editor.editorAutoCloseBrackets",
        "editor.editorAutoSurround",
    ] {
        let field = all_fields()
            .into_iter()
            .find(|field| field.json_path == path)
            .unwrap_or_else(|| panic!("missing settings field {path}"));
        assert!(matches!(field.control, FieldControl::Switch));
    }
}

#[test]
fn vim_cursor_shape_settings_are_exposed_as_typed_selects() {
    let fields = all_fields();
    for path in [
        "editor.vimCursorShapeNormal",
        "editor.vimCursorShapeInsert",
        "editor.vimCursorShapeReplace",
        "editor.vimCursorShapeVisual",
    ] {
        let field = fields
            .iter()
            .find(|field| field.json_path == path)
            .unwrap_or_else(|| panic!("missing settings field {path}"));
        match field.control {
            FieldControl::Select(options) => {
                assert!(options.iter().any(|(value, _)| *value == "inherit"));
                assert!(options.iter().any(|(value, _)| *value == "block"));
                assert!(options.iter().any(|(value, _)| *value == "underline"));
                assert!(options.iter().any(|(value, _)| *value == "bar"));
            }
            _ => panic!("{path} should use a select control"),
        }
    }

    let field = fields
        .into_iter()
        .find(|field| field.json_path == "editor.vimCursorShapeInsert")
        .expect("insert cursor shape setting");
    let mut content = SettingsContent::default();
    assert!((field.set)(&mut content, Value::String("underline".into())));
    assert_eq!(
        (field.get)(&content),
        Some(Value::String("underline".into()))
    );
}

#[test]
fn editor_cursor_style_exposes_hollow() {
    let field = all_fields()
        .into_iter()
        .find(|field| field.json_path == "editor.editorCursorStyle")
        .expect("editor cursor style setting");
    match field.control {
        FieldControl::Select(options) => {
            assert!(options.iter().any(|(value, _)| *value == "hollow"));
        }
        _ => panic!("editor cursor style should use a select control"),
    }
    let mut content = SettingsContent::default();
    assert!((field.set)(&mut content, Value::String("hollow".into())));
    assert_eq!((field.get)(&content), Some(Value::String("hollow".into())));
}

#[test]
fn editor_font_weight_is_a_bounded_numeric_setting() {
    let field = all_fields()
        .into_iter()
        .find(|field| field.json_path == "editor.editorFontWeight")
        .expect("editor font-weight setting");
    assert!(matches!(
        field.control,
        FieldControl::Int {
            min: 100,
            max: 900,
            step: 50
        }
    ));

    let mut content = SettingsContent::default();
    assert!((field.set)(&mut content, Value::Number(650.into())));
    assert_eq!((field.get)(&content), Some(Value::Number(650.into())));
}

#[test]
fn editor_selection_highlight_is_an_exposed_switch() {
    let field = all_fields()
        .into_iter()
        .find(|field| field.json_path == "editor.editorSelectionHighlight")
        .expect("editor selection-highlight setting");
    assert!(matches!(field.control, FieldControl::Switch));

    let mut content = SettingsContent::default();
    assert!((field.set)(&mut content, Value::Bool(false)));
    assert_eq!((field.get)(&content), Some(Value::Bool(false)));
}

#[test]
fn editor_rounded_selection_is_an_exposed_switch() {
    let field = all_fields()
        .into_iter()
        .find(|field| field.json_path == "editor.editorRoundedSelection")
        .expect("editor rounded-selection setting");
    assert!(matches!(field.control, FieldControl::Switch));

    let mut content = SettingsContent::default();
    assert!((field.set)(&mut content, Value::Bool(false)));
    assert_eq!((field.get)(&content), Some(Value::Bool(false)));
}

#[test]
fn editor_save_and_status_preferences_are_exposed_with_typed_controls() {
    let fields = all_fields();
    for path in [
        "editor.editorAutoSave",
        "editor.editorTrimTrailingWhitespace",
        "editor.editorInsertFinalNewline",
        "editor.editorShowCursorPosition",
        "editor.editorShowSelectionStats",
        "editor.editorShowOutline",
    ] {
        let field = fields
            .iter()
            .find(|field| field.json_path == path)
            .unwrap_or_else(|| panic!("missing settings field {path}"));
        assert!(matches!(field.control, FieldControl::Switch), "{path}");
    }

    for path in [
        "editor.editorAutoSaveDelay",
        "editor.editorAutocompleteDebounceMs",
        "editor.editorMaxFileSizeMb",
    ] {
        let field = fields
            .iter()
            .find(|field| field.json_path == path)
            .unwrap_or_else(|| panic!("missing settings field {path}"));
        assert!(matches!(field.control, FieldControl::Int { .. }), "{path}");
    }
}

#[test]
fn editor_drag_and_drop_selection_is_an_exposed_switch() {
    let field = all_fields()
        .into_iter()
        .find(|field| field.json_path == "editor.editorDragAndDropSelection")
        .expect("editor drag-and-drop setting");
    assert!(matches!(field.control, FieldControl::Switch));

    let mut content = SettingsContent::default();
    assert!((field.set)(&mut content, Value::Bool(false)));
    assert_eq!((field.get)(&content), Some(Value::Bool(false)));
}

#[test]
fn editor_multi_cursor_modifier_is_an_exposed_select() {
    let field = all_fields()
        .into_iter()
        .find(|field| field.json_path == "editor.editorMultiCursorModifier")
        .expect("editor multi-cursor modifier setting");
    match field.control {
        FieldControl::Select(options) => {
            assert!(options.iter().any(|(value, _)| *value == "alt"));
            assert!(options.iter().any(|(value, _)| *value == "control"));
            assert!(options.iter().any(|(value, _)| *value == "platform"));
        }
        _ => panic!("multi-cursor modifier should use a select control"),
    }

    let mut content = SettingsContent::default();
    assert!((field.set)(&mut content, Value::String("control".into())));
    assert_eq!((field.get)(&content), Some(Value::String("control".into())));
}

#[test]
fn editor_mouse_wheel_zoom_is_an_exposed_switch() {
    let field = all_fields()
        .into_iter()
        .find(|field| field.json_path == "editor.editorMouseWheelZoom")
        .expect("editor mouse-wheel zoom setting");
    assert!(matches!(field.control, FieldControl::Switch));

    let mut content = SettingsContent::default();
    assert!((field.set)(&mut content, Value::Bool(true)));
    assert_eq!((field.get)(&content), Some(Value::Bool(true)));
}

#[test]
fn editor_scroll_sensitivity_fields_are_bounded_float_settings() {
    for path in [
        "editor.editorScrollSensitivity",
        "editor.editorFastScrollSensitivity",
    ] {
        let field = all_fields()
            .into_iter()
            .find(|field| field.json_path == path)
            .unwrap_or_else(|| panic!("missing editor scroll setting {path}"));
        assert!(matches!(field.control, FieldControl::Float { .. }));

        let mut content = SettingsContent::default();
        assert!((field.set)(&mut content, Value::from(1.5)));
        assert_eq!((field.get)(&content), Some(Value::from(1.5)));
    }
}

#[test]
fn detailed_numeric_fields_keep_their_display_context() {
    let fields = all_fields();
    let font_size = fields
        .iter()
        .find(|field| field.json_path == "terminal.terminalFontSize")
        .expect("terminalFontSize must be registered");
    assert_eq!(font_size.meta.unit, Some("pt"));
    assert_eq!(font_size.meta.hint, Some("Applies live."));

    let timeout = fields
        .iter()
        .find(|field| field.json_path == "connections.sshConnectTimeoutSecs")
        .expect("sshConnectTimeoutSecs must be registered");
    assert_eq!(timeout.meta.unit, Some("s"));
}

#[test]
fn get_set_round_trips_on_the_default_tree() {
    let mut content = SettingsContent::defaults();
    for f in all_fields() {
        let Some(before) = (f.get)(&content) else {
            continue;
        };
        assert!(
            (f.set)(&mut content, before.clone()),
            "field `{}` rejected its own default value",
            f.json_path
        );
        let after = (f.get)(&content);
        assert_eq!(
            after,
            Some(before),
            "field `{}` did not round-trip",
            f.json_path
        );
    }
}

#[test]
fn set_rejects_wrong_typed_values() {
    let mut content = SettingsContent::defaults();
    let fields = all_fields();
    let font_size = fields
        .iter()
        .find(|f| f.json_path == "terminal.terminalFontSize")
        .unwrap();
    assert!(!(font_size.set)(&mut content, Value::String("huge".into())));
    assert_eq!(content.terminal.terminal_font_size, Some(14));
}

#[test]
fn terminal_font_fallbacks_and_cursor_force_style_are_typed_rows() {
    let fields = all_fields();
    let find = |path: &str| {
        fields
            .iter()
            .find(|f| f.json_path == path)
            .copied()
            .unwrap()
    };
    let fallbacks = find("terminal.terminalFontFallbacks");
    assert!(matches!(fallbacks.control, FieldControl::FontFamilyList));
    assert!(matches!(
        find("terminal.terminalCursorForceStyle").control,
        FieldControl::Switch
    ));

    let mut content = SettingsContent::defaults();
    assert!((fallbacks.set)(
        &mut content,
        serde_json::json!(["Symbols Nerd Font", "Menlo"])
    ));
    assert_eq!(
        content.terminal.terminal_font_fallbacks,
        Some(vec!["Symbols Nerd Font".to_string(), "Menlo".to_string()])
    );
    assert!(!(fallbacks.set)(
        &mut content,
        Value::String("Menlo".to_owned())
    ));
    assert!(!(fallbacks.set)(&mut content, serde_json::json!([1])));
    assert_eq!(
        content.terminal.terminal_font_fallbacks,
        Some(vec!["Symbols Nerd Font".to_string(), "Menlo".to_string()]),
        "rejected writes keep the stored list"
    );
}

#[test]
fn terminal_program_notifications_is_a_workspace_switch() {
    let field = all_fields()
        .iter()
        .find(|f| f.json_path == "workspace.notifications.terminalPrograms")
        .copied()
        .unwrap();
    assert!(matches!(field.control, FieldControl::Switch));
}

#[test]
fn agent_activity_rows_write_nested_keys_and_reset_cleanly() {
    let fields = all_fields();
    let find = |path: &str| {
        fields
            .iter()
            .find(|f| f.json_path == path)
            .copied()
            .unwrap()
    };
    let sound = find("workspace.notifications.agentActivity.working.sound");
    let mut content = SettingsContent::default();
    assert!(!(sound.set)(&mut content, Value::from("yes")));
    assert!((sound.set)(&mut content, Value::Bool(true)));
    assert_eq!(
        content
            .workspace
            .notifications
            .as_ref()
            .and_then(|settings| settings.agent_activity.as_ref())
            .and_then(|activity| activity.working.as_ref())
            .and_then(|status| status.sound),
        Some(true)
    );
    (sound.clear)(&mut content);
    assert_eq!(content.workspace.notifications, None);

    let done = find("workspace.notifications.agentActivity.done.notification");
    assert_eq!((done.get)(&content), None);
    assert!((done.set)(&mut content, Value::Bool(true)));
    assert_eq!((done.get)(&content), Some(Value::Bool(true)));
    (done.clear)(&mut content);
    assert_eq!((done.get)(&content), None);

    let volume = find("workspace.notifications.agentAlertVolume");
    assert!(matches!(
        volume.control,
        FieldControl::Float {
            min_centi: 0,
            max_centi: 100,
            ..
        }
    ));

    let enabled = find("workspace.agentIntegrations.enabled");
    assert!(matches!(enabled.control, FieldControl::Switch));
    assert!((enabled.set)(&mut content, Value::Bool(false)));
    assert_eq!((enabled.get)(&content), Some(Value::Bool(false)));
    (enabled.clear)(&mut content);
    assert_eq!(content.workspace.agent_integrations, None);
}

#[test]
fn pane_padding_and_minimum_contrast_are_bounded_number_rows() {
    let fields = all_fields();
    let find = |path: &str| {
        fields
            .iter()
            .find(|f| f.json_path == path)
            .copied()
            .unwrap()
    };
    let mut content = SettingsContent::defaults();
    for path in ["appearance.panePaddingX", "appearance.panePaddingY"] {
        let padding = find(path);
        assert!(matches!(
            padding.control,
            FieldControl::Int {
                min: -1,
                max: 64,
                step: 1
            }
        ));
        assert!((padding.set)(&mut content, Value::from(12)));
        assert_eq!((padding.get)(&content), Some(Value::from(12)));
    }
    let contrast = find("terminal.terminalMinimumContrast");
    assert!(matches!(
        contrast.control,
        FieldControl::Float {
            min_centi: 100,
            max_centi: 2100,
            ..
        }
    ));
    assert!((contrast.set)(&mut content, Value::from(4.5)));
    assert_eq!((contrast.get)(&content), Some(Value::from(4.5)));
}

#[test]
fn select_tokens_deserialize_into_the_real_field() {
    let mut content = SettingsContent::defaults();
    for f in all_fields() {
        if let FieldControl::Select(opts) = f.control {
            for (token, _label) in opts {
                assert!(
                    (f.set)(&mut content, Value::String((*token).to_string())),
                    "field `{}` rejects its own option token `{}`",
                    f.json_path,
                    token
                );
            }
        }
    }
}

#[test]
fn editor_git_word_diff_is_a_canonical_switch_field() {
    let field = all_fields()
        .into_iter()
        .find(|field| field.json_path == "editor.editorGitWordDiff")
        .expect("editorGitWordDiff must be registered");
    assert!(matches!(field.control, FieldControl::Switch));

    let mut content = SettingsContent::defaults();
    assert!((field.set)(&mut content, Value::Bool(false)));
    assert_eq!((field.get)(&content), Some(Value::Bool(false)));
}

#[test]
fn editor_git_blame_status_is_a_canonical_switch_field() {
    let field = all_fields()
        .into_iter()
        .find(|field| field.json_path == "editor.editorGitBlameStatus")
        .expect("editorGitBlameStatus must be registered");
    assert!(matches!(field.control, FieldControl::Switch));

    let mut content = SettingsContent::defaults();
    assert!((field.set)(&mut content, Value::Bool(true)));
    assert_eq!((field.get)(&content), Some(Value::Bool(true)));
}

#[test]
fn command_palette_search_controls_are_exposed_and_typed() {
    let fields = all_fields();
    let mode = fields
        .iter()
        .find(|field| field.json_path == "workspace.commandPaletteSearchMode")
        .expect("command palette search mode");
    match mode.control {
        FieldControl::Select(options) => {
            assert_eq!(options.first().map(|option| option.0), Some("smart"));
            assert!(options.iter().any(|option| option.0 == "contains"));
            assert!(options.iter().any(|option| option.0 == "startsWith"));
            assert!(options.iter().any(|option| option.0 == "fuzzy"));
        }
        _ => panic!("search mode should use a select control"),
    }

    let personalize = fields
        .iter()
        .find(|field| field.json_path == "workspace.commandPalettePersonalizeSearch")
        .expect("command palette personalization setting");
    assert!(matches!(personalize.control, FieldControl::Switch));
    let mut content = SettingsContent::defaults();
    assert!((personalize.set)(&mut content, Value::Bool(false)));
    assert_eq!((personalize.get)(&content), Some(Value::Bool(false)));
}
