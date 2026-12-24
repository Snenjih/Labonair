// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

use super::*;

#[test]
fn theme_settings_reads_appearance_area_with_defaults_fallback() {
    let mut content = SettingsContent::default();
    content.appearance.light_theme = Some("custom".to_string());
    let settings = ThemeSettings::from_settings(&content);
    assert_eq!(settings.light_theme(), "custom");
    assert_eq!(settings.dark_theme(), "default");
    // Untouched leaves resolve to their documented defaults.
    assert_eq!(settings.animations(), Animations::System);
    assert_eq!(settings.pane_layout(), PaneLayout::Comfortable);
}

#[test]
fn theme_settings_metric_accessors() {
    // Fresh defaults: unit scale, default density, reference-style 13px fonts.
    let base = ThemeSettings::from_settings(&SettingsContent::default());
    assert_eq!(base.corner_radius_scale(), 1.0);
    assert_eq!(base.ui_density(), "default");
    assert_eq!(base.font().size, 13);
}

#[test]
fn terminal_settings_reads_terminal_area_with_defaults_fallback() {
    let mut content = SettingsContent::default();
    content.terminal.terminal_opacity = Some(42);
    let settings = TerminalSettings::from_settings(&content);
    assert_eq!(settings.terminal_opacity(), 42);
    assert!(!settings.copy_on_select());
}

#[test]
fn workspace_editor_tab_git_status_defaults_on_and_can_be_hidden() {
    let defaults = WorkspaceSettings::from_settings(&SettingsContent::default());
    assert!(defaults.show_editor_tab_git_status());

    let mut content = SettingsContent::default();
    content.workspace.show_editor_tab_git_status = Some(false);
    let settings = WorkspaceSettings::from_settings(&content);
    assert!(!settings.show_editor_tab_git_status());
}

#[test]
fn workspace_palette_search_defaults_to_smart_and_can_be_personalized_off() {
    let defaults = WorkspaceSettings::from_settings(&SettingsContent::default());
    assert_eq!(
        defaults.command_palette_search_mode(),
        PaletteSearchMode::Smart
    );
    assert!(defaults.command_palette_personalize_search());

    let mut content = SettingsContent::default();
    content.workspace.command_palette_search_mode = Some(PaletteSearchMode::Fuzzy);
    content.workspace.command_palette_personalize_search = Some(false);
    let settings = WorkspaceSettings::from_settings(&content);
    assert_eq!(
        settings.command_palette_search_mode(),
        PaletteSearchMode::Fuzzy
    );
    assert!(!settings.command_palette_personalize_search());
}

#[test]
fn workspace_agent_settings_default_merge_and_bound_cooldown() {
    use labonair_settings_content::workspace::AgentIntegrationContent;

    let defaults = WorkspaceSettings::from_settings(&SettingsContent::default());
    assert!(defaults.agent_integrations_enabled());
    assert!(defaults.agent_integration_enabled("claude"));
    assert!(defaults.agent_integration_enabled("codex"));
    assert!(defaults.agent_integration_enabled("pi"));
    assert!(defaults.agent_integration_enabled("opencode"));
    assert!(!defaults.agent_keep_awake());
    assert_eq!(defaults.agent_keep_awake_cooldown_minutes(), 10);

    let mut content = SettingsContent::default();
    content.workspace.agent_integrations = Some(AgentIntegrationContent {
        codex: Some(false),
        keep_awake: Some(true),
        keep_awake_cooldown_minutes: Some(900),
        ..Default::default()
    });
    let settings = WorkspaceSettings::from_settings(&content);
    assert!(settings.agent_integrations_enabled());
    assert!(settings.agent_integration_enabled("claude"));
    assert!(!settings.agent_integration_enabled("codex"));
    assert!(settings.agent_integration_enabled("pi"));
    assert!(settings.agent_keep_awake());
    assert_eq!(settings.agent_keep_awake_cooldown_minutes(), 120);

    content.workspace.agent_integrations = Some(AgentIntegrationContent {
        enabled: Some(false),
        keep_awake: Some(true),
        ..Default::default()
    });
    let settings = WorkspaceSettings::from_settings(&content);
    assert!(!settings.agent_integrations_enabled());
    assert!(!settings.agent_integration_enabled("claude"));
    assert!(!settings.agent_keep_awake());
}

#[test]
fn workspace_notifications_default_and_clamp_volume() {
    use labonair_settings_content::workspace::WorkspaceNotificationsContent;

    let defaults = WorkspaceSettings::from_settings(&SettingsContent::default());
    assert_eq!(
        defaults.notification_delivery(),
        NotificationDelivery::InApp
    );
    assert_eq!(defaults.toast_position(), ToastPosition::BottomRight);
    assert!(defaults.terminal_program_notifications());
    assert_eq!(defaults.agent_alert_volume(), 0.5);
    assert_eq!(
        defaults.agent_activity(AgentActivityStatus::Working),
        AgentActivityChannels {
            show_in_tabs: true,
            notification: false,
            dock_badge: false,
            sound: false,
        }
    );
    assert!(
        !defaults
            .agent_activity(AgentActivityStatus::Blocked)
            .notification
    );
    assert!(
        defaults
            .agent_activity(AgentActivityStatus::Error)
            .notification
    );
    assert!(
        defaults
            .agent_activity(AgentActivityStatus::Done)
            .notification
    );

    let mut content = SettingsContent::default();
    content.workspace.notifications = Some(WorkspaceNotificationsContent {
        delivery: Some(NotificationDelivery::System),
        toast_position: Some(ToastPosition::TopLeft),
        terminal_programs: Some(false),
        agent_alert_volume: Some(7.0),
        ..Default::default()
    });
    let settings = WorkspaceSettings::from_settings(&content);
    assert_eq!(
        settings.notification_delivery(),
        NotificationDelivery::System
    );
    assert_eq!(settings.toast_position(), ToastPosition::TopLeft);
    assert!(!settings.terminal_program_notifications());
    assert_eq!(settings.agent_alert_volume(), 1.0);

    content.workspace.notifications = Some(WorkspaceNotificationsContent {
        agent_alert_volume: Some(-1.0),
        ..Default::default()
    });
    assert_eq!(
        WorkspaceSettings::from_settings(&content).agent_alert_volume(),
        0.0
    );

    content.workspace.notifications = Some(WorkspaceNotificationsContent {
        agent_alert_volume: Some(f32::NAN),
        ..Default::default()
    });
    assert_eq!(
        WorkspaceSettings::from_settings(&content).agent_alert_volume(),
        0.5
    );
}

#[test]
fn pane_padding_and_terminal_minimum_contrast_are_defaulted_and_bounded() {
    let defaults = ThemeSettings::from_settings(&SettingsContent::default());
    assert_eq!(
        (defaults.pane_padding_x(), defaults.pane_padding_y()),
        (-1, -1)
    );
    assert_eq!(
        TerminalSettings::from_settings(&SettingsContent::default()).minimum_contrast(),
        1.0
    );

    let read = |padding: i32, contrast: f32| {
        let mut content = SettingsContent::default();
        content.appearance.pane_padding_x = Some(padding);
        content.appearance.pane_padding_y = Some(padding);
        content.terminal.terminal_minimum_contrast = Some(contrast);
        let t = ThemeSettings::from_settings(&content);
        let s = TerminalSettings::from_settings(&content);
        (t.pane_padding_x(), t.pane_padding_y(), s.minimum_contrast())
    };
    assert_eq!(read(12, 4.5), (12, 12, 4.5));
    assert_eq!(read(-40, 0.2), (-1, -1, 1.0));
    assert_eq!(read(900, 90.0), (64, 64, 21.0));
    assert_eq!(read(0, f32::NAN), (0, 0, 1.0));
}

#[test]
fn terminal_cursor_force_style_and_font_fallbacks_defaults_and_overrides() {
    let defaults = TerminalSettings::from_settings(&SettingsContent::default());
    assert!(!defaults.cursor_force_style());
    assert!(defaults.font_fallbacks().is_empty());

    let mut content = SettingsContent::default();
    content.terminal.terminal_cursor_force_style = Some(true);
    content.terminal.terminal_font_fallbacks = Some(vec![
        " Symbols Nerd Font ".into(),
        String::new(),
        "Menlo".into(),
        "Symbols Nerd Font".into(),
    ]);
    let settings = TerminalSettings::from_settings(&content);
    assert!(settings.cursor_force_style());
    assert_eq!(
        settings.font_fallbacks(),
        ["Symbols Nerd Font", "Menlo"],
        "blank and repeated names are dropped, order is kept"
    );
}

#[test]
fn render_diagnostics_default_off_and_can_be_enabled() {
    let defaults = WorkspaceSettings::from_settings(&SettingsContent::default());
    assert!(!defaults.render_diagnostics_overlay());
    assert!(!defaults.render_diagnostics_flash());

    let mut content = SettingsContent::default();
    content.workspace.render_diagnostics_overlay = Some(true);
    let settings = WorkspaceSettings::from_settings(&content);
    assert!(settings.render_diagnostics_overlay());
    assert!(!settings.render_diagnostics_flash());

    content.workspace.render_diagnostics_flash = Some(true);
    assert!(WorkspaceSettings::from_settings(&content).render_diagnostics_flash());
}

#[test]
fn workspace_pane_behaviour_defaults_off_and_can_be_enabled() {
    let defaults = WorkspaceSettings::from_settings(&SettingsContent::default());
    assert!(!defaults.focus_follows_mouse());
    assert!(!defaults.autobalance_splits());
    assert!(defaults.show_key_sequence_hints());

    let mut content = SettingsContent::default();
    content.workspace.focus_follows_mouse = Some(true);
    content.workspace.autobalance_splits = Some(true);
    content.workspace.show_key_sequence_hints = Some(false);
    let settings = WorkspaceSettings::from_settings(&content);
    assert!(settings.focus_follows_mouse());
    assert!(settings.autobalance_splits());
    assert!(!settings.show_key_sequence_hints());
}

#[test]
fn workspace_editor_tab_diagnostics_defaults_off_and_can_be_shown() {
    let defaults = WorkspaceSettings::from_settings(&SettingsContent::default());
    assert!(!defaults.show_editor_tab_diagnostics());

    let mut content = SettingsContent::default();
    content.workspace.show_editor_tab_diagnostics = Some(true);
    let settings = WorkspaceSettings::from_settings(&content);
    assert!(settings.show_editor_tab_diagnostics());
}

#[test]
fn terminal_settings_new_field_accessors_and_clamping() {
    let base = TerminalSettings::from_settings(&SettingsContent::default());
    assert_eq!(base.font().line_height, 1.05);
    assert_eq!(base.font().weight, 400);
    assert_eq!(base.cursor_blink_interval_ms(), 1_000);
    assert_eq!(
        base.word_separator(),
        labonair_settings_content::terminal::DEFAULT_WORD_SEPARATOR
    );
    assert_eq!(base.scroll_sensitivity(), 1);
    assert_eq!(base.fast_scroll_modifier(), FastScrollModifier::Alt);
    assert!(!base.confirm_close_terminal_tab());

    let mut content = SettingsContent::default();
    content.terminal.terminal_cursor_blink_interval = Some(1);
    content.terminal.terminal_scroll_sensitivity = Some(0);
    let s = TerminalSettings::from_settings(&content);
    assert_eq!(s.cursor_blink_interval_ms(), 100, "interval clamps up");
    assert_eq!(s.scroll_sensitivity(), 1, "sensitivity floors at 1");
}

#[test]
fn terminal_session_accessors_default_and_override() {
    let base = TerminalSettings::from_settings(&SettingsContent::default());
    assert_eq!(
        GeneralSettings::from_settings(&SettingsContent::default()).server_lifetime(),
        ServerLifetime::Detached
    );
    assert_eq!(
        GeneralSettings::from_settings(&SettingsContent::default()).server_lifetime(),
        ServerLifetime::Detached
    );
    assert_eq!(
        GeneralSettings::from_settings(&SettingsContent::default()).server_lifetime(),
        ServerLifetime::Detached
    );
    assert!(base.resume_commands().is_empty());
    assert_eq!(base.detached_scrollback_lines(), 5_000);

    let mut content = SettingsContent::default();
    content.terminal.resume_commands = Some([("claude".into(), "claude -c".into())].into());
    let s = TerminalSettings::from_settings(&content);
    assert_eq!(s.resume_commands()["claude"], "claude -c");
}

#[test]
fn editor_settings_reads_git_word_diff_with_default_fallback() {
    let defaults = EditorSettings::from_settings(&SettingsContent::default());
    assert!(defaults.git_word_diff());

    let mut content = SettingsContent::default();
    content.editor.editor_git_word_diff = Some(false);
    let settings = EditorSettings::from_settings(&content);
    assert!(!settings.git_word_diff());
}

#[test]
fn editor_git_blame_status_defaults_off_and_can_be_enabled() {
    let defaults = EditorSettings::from_settings(&SettingsContent::default());
    assert!(!defaults.git_blame_status());

    let mut content = SettingsContent::default();
    content.editor.editor_git_blame_status = Some(true);
    assert!(EditorSettings::from_settings(&content).git_blame_status());
}

#[test]
fn editor_drag_and_drop_selection_defaults_on_and_can_be_disabled() {
    let defaults = EditorSettings::from_settings(&SettingsContent::default());
    assert!(defaults.drag_and_drop_selection());

    let mut content = SettingsContent::default();
    content.editor.editor_drag_and_drop_selection = Some(false);
    assert!(!EditorSettings::from_settings(&content).drag_and_drop_selection());
}

#[test]
fn editor_multi_cursor_modifier_defaults_to_alt_and_can_be_changed() {
    let defaults = EditorSettings::from_settings(&SettingsContent::default());
    assert_eq!(defaults.multi_cursor_modifier(), MultiCursorModifier::Alt);

    let mut content = SettingsContent::default();
    content.editor.editor_multi_cursor_modifier = Some(MultiCursorModifier::Platform);
    assert_eq!(
        EditorSettings::from_settings(&content).multi_cursor_modifier(),
        MultiCursorModifier::Platform
    );
}

#[test]
fn editor_mouse_wheel_zoom_defaults_off_and_can_be_enabled() {
    let defaults = EditorSettings::from_settings(&SettingsContent::default());
    assert!(!defaults.mouse_wheel_zoom());

    let mut content = SettingsContent::default();
    content.editor.editor_mouse_wheel_zoom = Some(true);
    assert!(EditorSettings::from_settings(&content).mouse_wheel_zoom());
}

#[test]
fn editor_scroll_sensitivity_defaults_and_clamps_invalid_values() {
    let defaults = EditorSettings::from_settings(&SettingsContent::default());
    assert_eq!(defaults.scroll_sensitivity(), 1.0);
    assert_eq!(defaults.fast_scroll_sensitivity(), 4.0);

    let mut content = SettingsContent::default();
    content.editor.editor_scroll_sensitivity = Some(0.0);
    content.editor.editor_fast_scroll_sensitivity = Some(f32::NAN);
    let settings = EditorSettings::from_settings(&content);
    assert_eq!(settings.scroll_sensitivity(), 0.25);
    assert_eq!(settings.fast_scroll_sensitivity(), 4.0);
}

#[test]
fn editor_vertical_scroll_margin_defaults_and_clamps() {
    let defaults = EditorSettings::from_settings(&SettingsContent::default());
    assert_eq!(defaults.vertical_scroll_margin(), 3);

    let mut content = SettingsContent::default();
    content.editor.editor_vertical_scroll_margin = Some(99);
    assert_eq!(
        EditorSettings::from_settings(&content).vertical_scroll_margin(),
        20
    );
}

#[test]
fn vim_cursor_shapes_have_mode_defaults_and_inherit_the_editor_shape() {
    let defaults = EditorSettings::from_settings(&SettingsContent::default());
    assert_eq!(defaults.vim_cursor_shape_normal(), VimCursorShape::Block);
    assert_eq!(defaults.vim_cursor_shape_insert(), VimCursorShape::Inherit);
    assert_eq!(
        defaults.vim_cursor_shape_replace(),
        VimCursorShape::Underline
    );
    assert_eq!(defaults.vim_cursor_shape_visual(), VimCursorShape::Block);
    assert_eq!(defaults.cursor_style(), EditorCursorStyle::Bar);

    let mut content = SettingsContent::default();
    content.editor.vim_cursor_shape_insert = Some(VimCursorShape::Underline);
    assert_eq!(
        EditorSettings::from_settings(&content).vim_cursor_shape_insert(),
        VimCursorShape::Underline
    );
}

#[test]
fn editor_bracket_matching_defaults_on_and_can_be_disabled() {
    let defaults = EditorSettings::from_settings(&SettingsContent::default());
    assert!(defaults.bracket_matching());

    let mut content = SettingsContent::default();
    content.editor.editor_bracket_matching = Some(false);
    assert!(!EditorSettings::from_settings(&content).bracket_matching());
}

#[test]
fn editor_bracket_input_preferences_default_on_and_can_be_disabled_separately() {
    let defaults = EditorSettings::from_settings(&SettingsContent::default());
    assert!(defaults.auto_close_brackets());
    assert!(defaults.auto_surround());

    let mut content = SettingsContent::default();
    content.editor.editor_auto_close_brackets = Some(false);
    content.editor.editor_auto_surround = Some(false);
    let settings = EditorSettings::from_settings(&content);
    assert!(!settings.auto_close_brackets());
    assert!(!settings.auto_surround());
}

#[test]
fn editor_selection_highlight_defaults_on_and_can_be_disabled() {
    let defaults = EditorSettings::from_settings(&SettingsContent::default());
    assert!(defaults.selection_highlight());

    let mut content = SettingsContent::default();
    content.editor.editor_selection_highlight = Some(false);
    assert!(!EditorSettings::from_settings(&content).selection_highlight());
}

#[test]
fn editor_rounded_selection_defaults_on_and_can_be_disabled() {
    let defaults = EditorSettings::from_settings(&SettingsContent::default());
    assert!(defaults.rounded_selection());

    let mut content = SettingsContent::default();
    content.editor.editor_rounded_selection = Some(false);
    assert!(!EditorSettings::from_settings(&content).rounded_selection());
}

#[test]
fn every_role_reads_the_same_typography_shape() {
    let content = SettingsContent::default();
    let ui = ThemeSettings::from_settings(&content).font();
    let editor = EditorSettings::from_settings(&content).font();
    let terminal = TerminalSettings::from_settings(&content).font();
    assert_eq!((ui.size, editor.size, terminal.size), (13, 13, 14));
    for font in [&ui, &editor, &terminal] {
        assert_eq!(font.weight, 400);
        assert!(font.ligatures);
        assert!(!font.family.is_empty());
    }

    let mut content = SettingsContent::default();
    content.editor.editor_font_weight =
        Some(labonair_settings_content::typography::FontWeight(650));
    content.terminal.terminal_font_ligatures = Some(false);
    content.appearance.app_line_height = Some(1.4);
    assert_eq!(EditorSettings::from_settings(&content).font().weight, 650);
    assert!(!TerminalSettings::from_settings(&content).font().ligatures);
    assert_eq!(
        ThemeSettings::from_settings(&content).font().line_height,
        1.4
    );
}

#[test]
fn editor_whitespace_map_accepts_one_character_and_falls_back_on_invalid_values() {
    let defaults = EditorSettings::from_settings(&SettingsContent::default());
    assert_eq!(defaults.whitespace_space_marker(), '•');
    assert_eq!(defaults.whitespace_tab_marker(), '→');

    let mut content = SettingsContent::default();
    content.editor.editor_whitespace_space = Some("∙".to_string());
    content.editor.editor_whitespace_tab = Some("tab".to_string());
    let settings = EditorSettings::from_settings(&content);
    assert_eq!(settings.whitespace_space_marker(), '∙');
    assert_eq!(settings.whitespace_tab_marker(), '→');
}

#[test]
fn editor_settings_reads_search_defaults_and_overrides() {
    let defaults = EditorSettings::from_settings(&SettingsContent::default());
    assert!(!defaults.search_case_sensitive());
    assert!(!defaults.search_smart_case());
    assert!(!defaults.search_whole_word());
    assert!(!defaults.search_regex());
    assert!(defaults.search_wrap());
    assert!(!defaults.search_center_on_match());
    assert!(!defaults.search_include_ignored());
    assert!(defaults.search_on_type());
    assert_eq!(
        defaults.search_seed_from_cursor(),
        SearchSeedBehavior::Always
    );

    let mut content = SettingsContent::default();
    content.editor.search_case_sensitive = Some(true);
    content.editor.search_smart_case = Some(true);
    content.editor.search_whole_word = Some(true);
    content.editor.search_regex = Some(true);
    content.editor.search_wrap = Some(false);
    content.editor.search_center_on_match = Some(true);
    content.editor.search_include_ignored = Some(true);
    content.editor.search_on_type = Some(false);
    content.editor.search_seed_from_cursor = Some(SearchSeedBehavior::Selection);
    let settings = EditorSettings::from_settings(&content);
    assert!(settings.search_case_sensitive());
    assert!(settings.search_smart_case());
    assert!(settings.search_whole_word());
    assert!(settings.search_regex());
    assert!(!settings.search_wrap());
    assert!(settings.search_center_on_match());
    assert!(settings.search_include_ignored());
    assert!(!settings.search_on_type());
    assert_eq!(
        settings.search_seed_from_cursor(),
        SearchSeedBehavior::Selection
    );
}

#[test]
fn inlay_hints_are_off_by_default_and_can_be_enabled() {
    let defaults = EditorSettings::from_settings(&SettingsContent::default());
    assert!(!defaults.inlay_hints());
    assert!(defaults.inlay_type_hints());
    assert!(defaults.inlay_parameter_hints());
    assert!(defaults.inlay_other_hints());
    assert!(!defaults.inlay_show_background());
    assert_eq!(defaults.inlay_edit_debounce_ms(), 700);
    assert_eq!(defaults.inlay_scroll_debounce_ms(), 50);

    let mut content = SettingsContent::default();
    content.editor.editor_inlay_hints = Some(true);
    content.editor.editor_inlay_type_hints = Some(false);
    content.editor.editor_inlay_show_background = Some(true);
    content.editor.editor_inlay_edit_debounce_ms = Some(20_000);
    content.editor.editor_inlay_scroll_debounce_ms = Some(25);
    let settings = EditorSettings::from_settings(&content);
    assert!(settings.inlay_hints());
    assert!(!settings.inlay_type_hints());
    assert!(settings.inlay_show_background());
    assert_eq!(settings.inlay_edit_debounce_ms(), 10_000);
    assert_eq!(settings.inlay_scroll_debounce_ms(), 25);
}

#[test]
fn code_lens_is_off_by_default_and_can_be_enabled() {
    let defaults = EditorSettings::from_settings(&SettingsContent::defaults());
    assert!(!defaults.code_lens());

    let mut content = SettingsContent::defaults();
    content.editor.editor_code_lens = Some(true);
    let settings = EditorSettings::from_settings(&content);
    assert!(settings.code_lens());
}

#[test]
fn error_lens_settings_have_safe_defaults_and_clamped_values() {
    let defaults = EditorSettings::from_settings(&SettingsContent::default());
    assert_eq!(
        defaults.diagnostics_max_severity(),
        EditorDiagnosticMaxSeverity::All
    );
    assert!(!defaults.error_lens());
    assert_eq!(defaults.error_lens_delay_ms(), 150);
    assert_eq!(defaults.error_lens_spacing(), 4);
    assert_eq!(defaults.error_lens_minimum_column(), 0);

    let mut content = SettingsContent::default();
    content.editor.editor_diagnostics_max_severity = Some(EditorDiagnosticMaxSeverity::Warning);
    content.editor.editor_error_lens = Some(true);
    content.editor.editor_error_lens_delay_ms = Some(9_000);
    content.editor.editor_error_lens_spacing = Some(40);
    content.editor.editor_error_lens_minimum_column = Some(9_000);
    let settings = EditorSettings::from_settings(&content);
    assert_eq!(
        settings.diagnostics_max_severity(),
        EditorDiagnosticMaxSeverity::Warning
    );
    assert!(settings.error_lens());
    assert_eq!(settings.error_lens_delay_ms(), 5_000);
    assert_eq!(settings.error_lens_spacing(), 32);
    assert_eq!(settings.error_lens_minimum_column(), 2_000);
}

#[test]
fn document_color_mode_defaults_to_inlay_and_accepts_each_mode() {
    let defaults = EditorSettings::from_settings(&SettingsContent::default());
    assert_eq!(
        defaults.lsp_document_colors(),
        EditorDocumentColorMode::Inlay
    );

    let mut content = SettingsContent::default();
    content.editor.editor_lsp_document_colors = Some(EditorDocumentColorMode::Inline);
    assert_eq!(
        EditorSettings::from_settings(&content).lsp_document_colors(),
        EditorDocumentColorMode::Inline
    );
}

#[test]
fn editor_minimap_settings_default_and_visibility_mapping() {
    let defaults = EditorSettings::from_settings(&SettingsContent::default());
    assert_eq!(
        defaults.minimap_visibility(),
        EditorMinimapVisibility::Never
    );
    assert!(!defaults.minimap());
    assert_eq!(
        defaults.minimap_display_in(),
        EditorMinimapDisplayIn::ActiveEditor
    );
    assert_eq!(defaults.minimap_thumb(), EditorMinimapThumb::Always);
    assert_eq!(
        defaults.minimap_thumb_border(),
        EditorMinimapThumbBorder::LeftOpen
    );
    assert_eq!(
        defaults.minimap_current_line_highlight(),
        EditorMinimapCurrentLineHighlight::Inherit
    );
    assert_eq!(defaults.minimap_max_width_columns(), 80);

    let mut content = SettingsContent::default();
    content.editor.editor_minimap = Some(EditorMinimapVisibility::Always);
    let shown = EditorSettings::from_settings(&content);
    assert_eq!(shown.minimap_visibility(), EditorMinimapVisibility::Always);
    assert!(shown.minimap());
}

#[test]
fn editor_scrollbar_settings_default_and_override() {
    let defaults = EditorSettings::from_settings(&SettingsContent::default());
    assert_eq!(
        defaults.scrollbar_visibility(),
        EditorScrollbarVisibility::Auto
    );
    assert!(defaults.scrollbar_cursors());
    assert!(defaults.scrollbar_git_diff());
    assert!(defaults.scrollbar_search_results());
    assert!(defaults.scrollbar_selected_text());
    assert!(defaults.scrollbar_selected_symbol());
    assert_eq!(
        defaults.scrollbar_diagnostics(),
        EditorDiagnosticMaxSeverity::All
    );
    assert!(defaults.horizontal_scrollbar());
    assert!(defaults.vertical_scrollbar());

    let mut content = SettingsContent::default();
    content.editor.editor_scrollbar_show = Some(EditorScrollbarVisibility::Never);
    content.editor.editor_scrollbar_selected_symbol = Some(false);
    content.editor.editor_scrollbar_diagnostics = Some(EditorDiagnosticMaxSeverity::Warning);
    content.editor.editor_scrollbar_horizontal = Some(false);
    let settings = EditorSettings::from_settings(&content);
    assert_eq!(
        settings.scrollbar_visibility(),
        EditorScrollbarVisibility::Never
    );
    assert!(!settings.scrollbar_selected_symbol());
    assert_eq!(
        settings.scrollbar_diagnostics(),
        EditorDiagnosticMaxSeverity::Warning
    );
    assert!(!settings.horizontal_scrollbar());
}

#[test]
fn editor_selections_menu_defaults_on_and_can_be_hidden() {
    let defaults = EditorSettings::from_settings(&SettingsContent::default());
    assert!(defaults.selections_menu());
    assert!(defaults.toolbar_breadcrumbs());
    assert!(defaults.toolbar_quick_actions());
    assert!(!defaults.toolbar_code_actions());

    let mut content = SettingsContent::default();
    content.editor.editor_selections_menu = Some(false);
    content.editor.editor_toolbar_breadcrumbs = Some(false);
    content.editor.editor_toolbar_quick_actions = Some(false);
    content.editor.editor_toolbar_code_actions = Some(true);
    let settings = EditorSettings::from_settings(&content);
    assert!(!settings.selections_menu());
    assert!(!settings.toolbar_breadcrumbs());
    assert!(!settings.toolbar_quick_actions());
    assert!(settings.toolbar_code_actions());
}

#[test]
fn sftp_pane_layout_defaults_to_both() {
    use labonair_settings_content::file_manager::SftpPaneLayout;
    let base = SftpBrowserSettings::from_settings(&SettingsContent::default());
    assert_eq!(base.pane_layout(), SftpPaneLayout::Both);

    let mut content = SettingsContent::default();
    content.file_manager.sftp_pane_layout = Some(SftpPaneLayout::Remote);
    let s = SftpBrowserSettings::from_settings(&content);
    assert_eq!(s.pane_layout(), SftpPaneLayout::Remote);
}

#[test]
fn sftp_split_ratio_defaults_and_clamps() {
    let base = SftpBrowserSettings::from_settings(&SettingsContent::default());
    assert_eq!(base.split_ratio(), 0.5, "50/50 when never dragged");

    let mut content = SettingsContent::default();
    content.file_manager.sftp_split_ratio = Some(0.05);
    let s = SftpBrowserSettings::from_settings(&content);
    assert_eq!(s.split_ratio(), 0.2, "clamps below the allowed range");

    content.file_manager.sftp_split_ratio = Some(0.95);
    let s = SftpBrowserSettings::from_settings(&content);
    assert_eq!(s.split_ratio(), 0.8, "clamps above the allowed range");
}

#[test]
fn sftp_column_width_round_trips_by_token_and_falls_back_to_none() {
    let base = SftpBrowserSettings::from_settings(&SettingsContent::default());
    assert_eq!(
        base.column_width(SftpColumn::Size),
        None,
        "no persisted width yet"
    );

    let mut content = SettingsContent::default();
    content.file_manager.sftp_column_widths =
        Some([("size".to_string(), 120.0_f32)].into_iter().collect());
    let s = SftpBrowserSettings::from_settings(&content);
    assert_eq!(s.column_width(SftpColumn::Size), Some(120.0));
    assert_eq!(
        s.column_width(SftpColumn::Modified),
        None,
        "unset columns still fall back"
    );
}

#[test]
fn every_setting_has_a_declared_default() {
    use labonair_settings_content::file_manager::FileManagerContent;
    macro_rules! check {
        ($content:ty) => {{
            let schema = serde_json::to_value(schemars::schema_for!($content)).unwrap();
            let defaults = serde_json::to_value(<$content>::defaults()).unwrap();
            let missing: Vec<String> = schema["properties"]
                .as_object()
                .unwrap()
                .keys()
                .filter(|key| defaults[key.as_str()].is_null())
                .map(|key| format!("{}.{key}", stringify!($content)))
                .collect();
            missing
        }};
    }
    let missing: Vec<String> = [
        check!(GeneralContent),
        check!(AppearanceContent),
        check!(TerminalContent),
        check!(EditorContent),
        check!(WorkspaceContent),
        check!(ConnectionsContent),
        check!(FileManagerContent),
    ]
    .concat();
    assert_eq!(missing, Vec::<String>::new());
}
