// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Concrete `Settings` structs for the app's main feature areas. Each wraps its
//! `SettingsContent` area, resolved against
//! that area's own `defaults()` so every field is guaranteed `Some` (as long
//! as the area's `defaults()` populates every leaf, which
//! `labonair-settings-content`'s own tests enforce).
//!
//! These slices are the *single* settings surface every feature reads from.

use labonair_settings_content::{
    appearance::{Animations, AppearanceContent, PaneHighlightColor, PaneLayout, TabBarPosition},
    connections::ConnectionsContent,
    editor::{
        EditorContent, EditorCursorStyle, EditorDiagnosticMaxSeverity, EditorDocumentColorMode,
        EditorMinimapCurrentLineHighlight, EditorMinimapDisplayIn, EditorMinimapThumb,
        EditorMinimapThumbBorder, EditorMinimapVisibility, EditorModalMode,
        EditorScrollbarVisibility, MultiCursorModifier, SearchSeedBehavior, VimCursorShape,
    },
    file_manager::{
        ExplorerQuickAction, FileManagerContent, SftpColumn, SftpPaneLayout, SftpQuickAction,
    },
    general::{ControlSocketSetting, GeneralContent, ServerLifetime, StartupTab, ThemePref},
    terminal::{CursorStyle, FastScrollModifier, TerminalContent},
    typography::FontConfig,
    workspace::{
        AgentActivityStatusContent, NotificationDelivery, PaletteSearchMode, ToastPosition,
        WorkspaceContent,
    },
    MergeFrom, SettingsContent,
};

use crate::settings_trait::Settings;
use crate::RegisterSetting;
use crate::TabsChromeLayout;

fn bounded_finite_float(value: Option<f32>, default: Option<f32>, min: f32, max: f32) -> f32 {
    value
        .filter(|value| value.is_finite())
        .or(default)
        .unwrap_or_default()
        .clamp(min, max)
}

fn setting_value<T: Copy + Default>(value: Option<T>, default: Option<T>) -> T {
    value.or(default).unwrap_or_default()
}

fn agent_activity_status(
    content: &WorkspaceContent,
    status: AgentActivityStatus,
) -> Option<&AgentActivityStatusContent> {
    content
        .notifications
        .as_ref()
        .and_then(|notifications| notifications.agent_activity.as_ref())
        .and_then(|activity| match status {
            AgentActivityStatus::Working => activity.working.as_ref(),
            AgentActivityStatus::Blocked => activity.blocked.as_ref(),
            AgentActivityStatus::Error => activity.error.as_ref(),
            AgentActivityStatus::Done => activity.done.as_ref(),
        })
}

/// `general` area — startup / lifecycle behaviour (app color-mode preference,
/// update checks, session restore, the startup tab).
#[derive(Clone, Debug, PartialEq, RegisterSetting)]
pub struct GeneralSettings(GeneralContent);

impl Settings for GeneralSettings {
    fn from_settings(content: &SettingsContent) -> Self {
        let mut merged = GeneralContent::defaults();
        merged.merge_from(&content.general);
        Self(merged)
    }
}

impl GeneralSettings {
    pub fn content(&self) -> &GeneralContent {
        &self.0
    }

    pub fn control_socket(&self) -> ControlSocketSetting {
        self.0.control_socket.unwrap_or_default()
    }

    /// Whether the session server stops with the app (ADR 0007).
    pub fn server_lifetime(&self) -> ServerLifetime {
        self.0.server_lifetime.unwrap_or_default()
    }

    /// App color-mode preference (`System` follows the OS appearance).
    pub fn theme_pref(&self) -> ThemePref {
        self.0.theme.unwrap_or_default()
    }

    /// Check for new versions automatically on launch.
    pub fn check_for_updates(&self) -> bool {
        self.0.check_for_updates.unwrap_or_default()
    }

    /// Reopen the previous tabs / split layout on the next launch.
    pub fn session_restore(&self) -> bool {
        self.0.session_restore.unwrap_or_default()
    }

    /// What opens on launch when there is no session snapshot to restore.
    pub fn default_startup_tab(&self) -> StartupTab {
        self.0.default_startup_tab.unwrap_or_default()
    }
}

/// `appearance` area — active theme id, variant overrides, reduce-motion,
/// typography, background, tab-chrome layout. Named `ThemeSettings` (not
/// `AppearanceSettings`) because the `themes` custom top-level category
/// (`labonair_settings_content::areas::AREAS`) reads/writes this same
/// `target_module`.
#[derive(Clone, Debug, PartialEq, RegisterSetting)]
pub struct ThemeSettings(AppearanceContent);

impl Settings for ThemeSettings {
    fn from_settings(content: &SettingsContent) -> Self {
        let mut merged = AppearanceContent::defaults();
        merged.merge_from(&content.appearance);
        Self(merged)
    }
}

impl ThemeSettings {
    pub fn content(&self) -> &AppearanceContent {
        &self.0
    }

    pub fn icon_theme(&self) -> &str {
        self.0.icon_theme.as_deref().unwrap_or_default()
    }

    /// The configured motion level (`system` is resolved by the theme bridge).
    pub fn animations(&self) -> Animations {
        self.0.animations.unwrap_or_default()
    }

    /// Floating (`comfortable`) or `compact` pane layout.
    pub fn pane_layout(&self) -> PaneLayout {
        self.0.pane_layout.unwrap_or_default()
    }

    /// Whether the active pane is outlined.
    pub fn pane_highlight(&self) -> bool {
        self.0.pane_highlight.unwrap_or_default()
    }

    /// Whether the outline also shows on a tab's only pane.
    pub fn pane_highlight_single(&self) -> bool {
        self.0.pane_highlight_single.unwrap_or_default()
    }

    /// Active-pane outline colour.
    pub fn pane_highlight_color(&self) -> PaneHighlightColor {
        self.0.pane_highlight_color.clone().unwrap_or_default()
    }

    /// Active-pane outline opacity, percent (0–100).
    pub fn pane_highlight_opacity(&self) -> u32 {
        self.0.pane_highlight_opacity.unwrap_or_default().min(100)
    }

    /// Per-theme light/dark variant selection (`themeVariantOverrides`).
    pub fn theme_variant_overrides(&self) -> std::collections::BTreeMap<String, serde_json::Value> {
        self.0.theme_variant_overrides.clone().unwrap_or_default()
    }

    /// Where the tab strip is drawn (`"titlebar"` | `"sidebar"` | …).
    pub fn tabs_location(&self) -> &str {
        self.0.tabs_location.as_deref().unwrap_or_default()
    }

    /// Resolve sidebar and horizontal-tab settings into one shell layout.
    pub fn tabs_chrome_layout(&self) -> TabsChromeLayout {
        if self.tabs_location() == "sidebar" {
            TabsChromeLayout::Sidebar
        } else {
            match self.0.tab_bar_position.unwrap_or_default() {
                TabBarPosition::Top => TabsChromeLayout::Top,
                TabBarPosition::Bottom => TabsChromeLayout::Bottom,
            }
        }
    }

    /// Tabs split the whole strip equally.
    pub fn tab_fill_space(&self) -> bool {
        self.0.tab_fill_space.unwrap_or_default()
    }

    /// Show the background and border behind the horizontal tab strip.
    pub fn show_tab_bar_background(&self) -> bool {
        self.0.show_tab_bar_background.unwrap_or_default()
    }

    /// `"round"` | `"soft"`.
    pub fn tab_shape(&self) -> &str {
        self.0.tab_shape.as_deref().unwrap_or_default()
    }

    /// Inactive panes are darkened.
    pub fn dim_inactive_panes(&self) -> bool {
        self.0.dim_inactive_panes.unwrap_or_default()
    }

    /// Zen mode keeps the status bar visible.
    pub fn zen_mode_show_statusbar(&self) -> bool {
        self.0.zen_mode_show_statusbar.unwrap_or_default()
    }

    /// UI-chrome typography (ADR 0010).
    pub fn font(&self) -> FontConfig {
        FontConfig {
            family: self.0.app_font_family.clone().unwrap_or_default(),
            size: self.0.app_font_size.unwrap_or_default(),
            weight: self.0.app_font_weight.unwrap_or_default().0,
            line_height: self.0.app_line_height.unwrap_or_default(),
            ligatures: self.0.app_font_ligatures.unwrap_or_default(),
        }
    }

    /// Font smoothing token (`"system"` | `"none"` | `"light"` | `"medium"` | `"strong"`).
    pub fn font_smoothing(&self) -> &str {
        self.0.font_smoothing.as_deref().unwrap_or_default()
    }

    /// UI density token (`"compact"` | `"default"` | `"comfortable"`).
    pub fn ui_density(&self) -> &str {
        self.0.ui_density.as_deref().unwrap_or_default()
    }

    /// Corner-radius multiplier (`1.0` = unchanged).
    pub fn corner_radius_scale(&self) -> f32 {
        self.0.corner_radius_scale.unwrap_or_default()
    }

    /// Whether window chrome and surfaces are translucent over the native
    /// window blur (default `false`: opaque fill-contrast surfaces).
    pub fn translucent_surfaces(&self) -> bool {
        self.0.translucent_surfaces.unwrap_or_default()
    }

    /// Glass transparency 0–100 (default 30).
    pub fn glass_transparency(&self) -> u8 {
        self.0.glass_transparency.unwrap_or_default().min(100) as u8
    }

    /// Glass blur strength 0–100 (default 40).
    pub fn glass_blur(&self) -> u8 {
        self.0.glass_blur.unwrap_or_default().min(100) as u8
    }
}

/// `terminal` area.
#[derive(Clone, Debug, PartialEq, RegisterSetting)]
pub struct TerminalSettings(TerminalContent);

/// A state tracked for an integrated terminal agent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentActivityStatus {
    Working,
    Blocked,
    Error,
    Done,
}

/// Effective activity and alert preferences for one [`AgentActivityStatus`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AgentActivityChannels {
    pub show_in_tabs: bool,
    pub notification: bool,
    pub dock_badge: bool,
    pub sound: bool,
}

impl Settings for TerminalSettings {
    fn from_settings(content: &SettingsContent) -> Self {
        let mut merged = TerminalContent::defaults();
        merged.merge_from(&content.terminal);
        Self(merged)
    }
}

impl TerminalSettings {
    pub fn content(&self) -> &TerminalContent {
        &self.0
    }

    pub fn terminal_opacity(&self) -> u32 {
        self.0.terminal_opacity.unwrap_or_default()
    }

    pub fn copy_on_select(&self) -> bool {
        self.0.terminal_copy_on_select.unwrap_or_default()
    }

    pub fn right_click_pastes(&self) -> bool {
        self.0.terminal_right_click_pastes.unwrap_or_default()
    }

    pub fn option_as_meta(&self) -> bool {
        self.0.terminal_option_as_meta.unwrap_or_default()
    }

    /// Terminal typography (ADR 0010).
    pub fn font(&self) -> FontConfig {
        FontConfig {
            family: self.0.terminal_font_family.clone().unwrap_or_default(),
            size: self.0.terminal_font_size.unwrap_or_default(),
            weight: self.0.terminal_font_weight.unwrap_or_default().0,
            line_height: self.0.terminal_line_height.unwrap_or_default(),
            ligatures: self.0.terminal_font_ligatures.unwrap_or_default(),
        }
    }

    /// Total scrollback the emulator keeps in memory, in rows.
    pub fn scrollback(&self) -> u32 {
        self.0.terminal_scrollback.unwrap_or_default()
    }

    /// Login shell override (empty = the OS default shell).
    pub fn shell(&self) -> &str {
        self.0.terminal_shell.as_deref().unwrap_or_default()
    }

    /// Cursor shape.
    pub fn cursor_style(&self) -> CursorStyle {
        self.0.terminal_cursor_style.unwrap_or_default()
    }

    /// Whether programs' cursor-shape requests (DECSCUSR) are ignored.
    pub fn cursor_force_style(&self) -> bool {
        self.0.terminal_cursor_force_style.unwrap_or_default()
    }

    /// User fallback families for terminal glyphs, normalized (trimmed, no
    /// blanks or repeats) and in configured order.
    pub fn font_fallbacks(&self) -> Vec<String> {
        labonair_settings_content::terminal::normalize_font_fallbacks(
            self.0
                .terminal_font_fallbacks
                .as_deref()
                .unwrap_or_default(),
        )
    }

    /// Minimum text contrast ratio, within 1.0..=21.0; `1.0` = off.
    pub fn minimum_contrast(&self) -> f32 {
        bounded_finite_float(
            self.0.terminal_minimum_contrast,
            TerminalContent::defaults().terminal_minimum_contrast,
            1.0,
            21.0,
        )
    }

    pub fn cursor_blink(&self) -> bool {
        self.0.terminal_cursor_blink.unwrap_or_default()
    }

    /// Cursor blink half-period, in milliseconds (clamped to a sane range).
    pub fn cursor_blink_interval_ms(&self) -> u64 {
        self.0
            .terminal_cursor_blink_interval
            .unwrap_or_default()
            .clamp(100, 5_000) as u64
    }

    /// Characters that terminate a double-click word selection.
    pub fn word_separator(&self) -> &str {
        self.0
            .terminal_word_separator
            .as_deref()
            .unwrap_or_default()
    }

    /// Multiplier applied to every mouse-wheel scroll step (>= 1).
    pub fn scroll_sensitivity(&self) -> u32 {
        self.0
            .terminal_scroll_sensitivity
            .unwrap_or_default()
            .max(1)
    }

    /// Modifier that multiplies the scroll step while held.
    pub fn fast_scroll_modifier(&self) -> FastScrollModifier {
        self.0.terminal_fast_scroll_modifier.unwrap_or_default()
    }

    /// Confirm before closing a terminal tab whose shell is still running.
    pub fn confirm_close_terminal_tab(&self) -> bool {
        self.0.confirm_close_terminal_tab.unwrap_or_default()
    }

    /// Ring the terminal bell on the BEL control character.
    pub fn bell(&self) -> bool {
        self.0.terminal_bell.unwrap_or_default()
    }

    /// Per-file ceiling for a persisted scrollback, in bytes.
    pub fn scrollback_max_bytes(&self) -> usize {
        (self.0.scrollback_max_size_mb.unwrap_or_default().max(1) as usize) * 1024 * 1024
    }

    /// Seconds a persisted scrollback file is kept before cleanup (`None` = forever).
    pub fn scrollback_retention_secs(&self) -> Option<u64> {
        let d = self.0.scrollback_retention_days.unwrap_or_default();
        (d > 0).then(|| d as u64 * 86_400)
    }

    /// Extra environment variables applied to every new shell.
    pub fn environment_variables(&self) -> Vec<(String, String)> {
        self.0
            .terminal_environment_variables
            .as_deref()
            .map(labonair_settings_content::terminal::parse_environment_variables)
            .unwrap_or_default()
    }

    /// Extra shell arguments appended after [`Self::shell`].
    pub fn shell_args(&self) -> Vec<String> {
        self.0
            .terminal_shell_args
            .as_deref()
            .map(labonair_settings_content::terminal::parse_shell_args)
            .unwrap_or_default()
    }

    /// User overrides of the foreground-process -> resume-command table.
    pub fn resume_commands(&self) -> std::collections::BTreeMap<String, String> {
        self.0.resume_commands.clone().unwrap_or_default()
    }

    /// User-only trust rules for authenticated OSC 7577 reports.
    pub fn resume_rules(&self) -> Vec<labonair_settings_content::terminal::ResumeTrustRuleContent> {
        self.0.resume_rules.clone().unwrap_or_default()
    }

    /// Scrollback rows the detached session host keeps per session.
    pub fn detached_scrollback_lines(&self) -> u32 {
        self.0.detached_scrollback_lines.unwrap_or_default()
    }
}

fn single_character_setting(value: Option<&str>, default: Option<String>) -> char {
    let single = |value: &str| {
        let mut characters = value.chars();
        match (characters.next(), characters.next()) {
            (Some(character), None) => Some(character),
            _ => None,
        }
    };
    value
        .and_then(single)
        .or_else(|| default.as_deref().and_then(single))
        .unwrap_or_default()
}

/// `editor` area.
#[derive(Clone, Debug, PartialEq, RegisterSetting)]
pub struct EditorSettings(EditorContent);

impl Settings for EditorSettings {
    fn from_settings(content: &SettingsContent) -> Self {
        let mut merged = EditorContent::defaults();
        merged.merge_from(&content.editor);
        Self(merged)
    }
}

impl EditorSettings {
    pub fn content(&self) -> &EditorContent {
        &self.0
    }

    pub fn word_wrap(&self) -> bool {
        self.0.editor_word_wrap.unwrap_or_default()
    }

    pub fn line_numbers(&self) -> bool {
        self.0.editor_line_numbers.unwrap_or_default()
    }

    pub fn relative_line_numbers(&self) -> bool {
        self.0.editor_relative_line_numbers.unwrap_or_default()
    }

    pub fn indent_with_tabs(&self) -> bool {
        self.0.editor_indent_with_tabs.unwrap_or_default()
    }

    pub fn drag_and_drop_selection(&self) -> bool {
        self.0.editor_drag_and_drop_selection.unwrap_or_default()
    }

    pub fn multi_cursor_modifier(&self) -> MultiCursorModifier {
        self.0.editor_multi_cursor_modifier.unwrap_or_default()
    }

    pub fn mouse_wheel_zoom(&self) -> bool {
        self.0.editor_mouse_wheel_zoom.unwrap_or_default()
    }

    pub fn scroll_sensitivity(&self) -> f32 {
        bounded_finite_float(
            self.0.editor_scroll_sensitivity,
            EditorContent::defaults().editor_scroll_sensitivity,
            0.25,
            5.0,
        )
    }

    pub fn fast_scroll_sensitivity(&self) -> f32 {
        bounded_finite_float(
            self.0.editor_fast_scroll_sensitivity,
            EditorContent::defaults().editor_fast_scroll_sensitivity,
            1.0,
            20.0,
        )
    }

    pub fn vertical_scroll_margin(&self) -> usize {
        self.0
            .editor_vertical_scroll_margin
            .unwrap_or_default()
            .min(20) as usize
    }

    pub fn tab_size(&self) -> u32 {
        self.0.editor_tab_size.unwrap_or_default()
    }

    pub fn vim_mode(&self) -> bool {
        self.0.editor_modal_mode == Some(EditorModalMode::Vim)
    }

    pub fn helix_mode(&self) -> bool {
        self.0.editor_modal_mode == Some(EditorModalMode::Helix)
    }

    pub fn vim_hlsearch(&self) -> bool {
        self.0.vim_hlsearch.unwrap_or_default()
    }

    pub fn vim_incsearch(&self) -> bool {
        self.0.vim_incsearch.unwrap_or_default()
    }

    pub fn vim_smartcase(&self) -> bool {
        self.0.vim_smartcase.unwrap_or_default()
    }

    pub fn search_case_sensitive(&self) -> bool {
        self.0.search_case_sensitive.unwrap_or_default()
    }

    pub fn search_smart_case(&self) -> bool {
        self.0.search_smart_case.unwrap_or_default()
    }

    pub fn search_whole_word(&self) -> bool {
        self.0.search_whole_word.unwrap_or_default()
    }

    pub fn search_regex(&self) -> bool {
        self.0.search_regex.unwrap_or_default()
    }

    pub fn search_wrap(&self) -> bool {
        self.0.search_wrap.unwrap_or_default()
    }

    pub fn search_center_on_match(&self) -> bool {
        self.0.search_center_on_match.unwrap_or_default()
    }

    pub fn search_include_ignored(&self) -> bool {
        self.0.search_include_ignored.unwrap_or_default()
    }

    pub fn search_on_type(&self) -> bool {
        self.0.search_on_type.unwrap_or_default()
    }

    pub fn search_seed_from_cursor(&self) -> SearchSeedBehavior {
        self.0.search_seed_from_cursor.unwrap_or_default()
    }

    /// Syntax colour-scheme slug.
    pub fn editor_theme(&self) -> &str {
        self.0.editor_theme.as_deref().unwrap_or_default()
    }

    /// Editor typography (ADR 0010).
    pub fn font(&self) -> FontConfig {
        FontConfig {
            family: self.0.editor_font_family.clone().unwrap_or_default(),
            size: self.0.editor_font_size.unwrap_or_default(),
            weight: self.0.editor_font_weight.unwrap_or_default().0,
            line_height: self.0.editor_line_height.unwrap_or_default(),
            ligatures: self.0.editor_font_ligatures.unwrap_or_default(),
        }
    }

    /// Tint the line the caret is on.
    pub fn highlight_current_line(&self) -> bool {
        self.0.editor_highlight_current_line.unwrap_or_default()
    }

    pub fn selection_highlight(&self) -> bool {
        self.0.editor_selection_highlight.unwrap_or_default()
    }

    pub fn rounded_selection(&self) -> bool {
        self.0.editor_rounded_selection.unwrap_or_default()
    }

    pub fn indentation_guides(&self) -> bool {
        self.0.editor_indentation_guides.unwrap_or_default()
    }

    pub fn whitespace(&self) -> &str {
        self.0.editor_whitespace.as_deref().unwrap_or_default()
    }

    /// Marker used when rendering a space in the editor whitespace map.
    pub fn whitespace_space_marker(&self) -> char {
        single_character_setting(
            self.0.editor_whitespace_space.as_deref(),
            EditorContent::defaults().editor_whitespace_space,
        )
    }

    /// Marker used when rendering a tab in the editor whitespace map.
    pub fn whitespace_tab_marker(&self) -> char {
        single_character_setting(
            self.0.editor_whitespace_tab.as_deref(),
            EditorContent::defaults().editor_whitespace_tab,
        )
    }

    pub fn minimap(&self) -> bool {
        self.minimap_visibility() != EditorMinimapVisibility::Never
    }

    pub fn minimap_visibility(&self) -> EditorMinimapVisibility {
        self.0.editor_minimap.unwrap_or_default()
    }

    pub fn minimap_display_in(&self) -> EditorMinimapDisplayIn {
        self.0.editor_minimap_display_in.unwrap_or_default()
    }

    pub fn minimap_thumb(&self) -> EditorMinimapThumb {
        self.0.editor_minimap_thumb.unwrap_or_default()
    }

    pub fn minimap_thumb_border(&self) -> EditorMinimapThumbBorder {
        self.0.editor_minimap_thumb_border.unwrap_or_default()
    }

    pub fn minimap_current_line_highlight(&self) -> EditorMinimapCurrentLineHighlight {
        self.0
            .editor_minimap_current_line_highlight
            .unwrap_or_default()
    }

    pub fn minimap_max_width_columns(&self) -> u32 {
        self.0
            .editor_minimap_max_width_columns
            .unwrap_or_default()
            .clamp(20, 160)
    }

    pub fn scrollbar_visibility(&self) -> EditorScrollbarVisibility {
        self.0.editor_scrollbar_show.unwrap_or_default()
    }

    pub fn scrollbar_cursors(&self) -> bool {
        self.0.editor_scrollbar_cursors.unwrap_or_default()
    }

    pub fn scrollbar_git_diff(&self) -> bool {
        self.0.editor_scrollbar_git_diff.unwrap_or_default()
    }

    pub fn scrollbar_search_results(&self) -> bool {
        self.0.editor_scrollbar_search_results.unwrap_or_default()
    }

    pub fn scrollbar_selected_text(&self) -> bool {
        self.0.editor_scrollbar_selected_text.unwrap_or_default()
    }

    pub fn scrollbar_selected_symbol(&self) -> bool {
        self.0.editor_scrollbar_selected_symbol.unwrap_or_default()
    }

    pub fn scrollbar_diagnostics(&self) -> EditorDiagnosticMaxSeverity {
        self.0.editor_scrollbar_diagnostics.unwrap_or_default()
    }

    pub fn horizontal_scrollbar(&self) -> bool {
        self.0.editor_scrollbar_horizontal.unwrap_or_default()
    }

    pub fn vertical_scrollbar(&self) -> bool {
        self.0.editor_scrollbar_vertical.unwrap_or_default()
    }

    pub fn bracket_matching(&self) -> bool {
        self.0.editor_bracket_matching.unwrap_or_default()
    }

    pub fn auto_close_brackets(&self) -> bool {
        self.0.editor_auto_close_brackets.unwrap_or_default()
    }

    pub fn auto_surround(&self) -> bool {
        self.0.editor_auto_surround.unwrap_or_default()
    }

    pub fn cursor_blink(&self) -> bool {
        self.0.editor_cursor_blink.unwrap_or_default()
    }

    /// Caret blink half-period, in milliseconds (clamped to a sane range).
    pub fn cursor_blink_interval_ms(&self) -> u64 {
        self.0
            .editor_cursor_blink_interval_ms
            .unwrap_or_default()
            .clamp(100, 5_000) as u64
    }

    /// Caret shape.
    pub fn cursor_style(&self) -> EditorCursorStyle {
        self.0.editor_cursor_style.unwrap_or_default()
    }

    pub fn vim_cursor_shape_normal(&self) -> VimCursorShape {
        self.0.vim_cursor_shape_normal.unwrap_or_default()
    }

    pub fn vim_cursor_shape_insert(&self) -> VimCursorShape {
        self.0.vim_cursor_shape_insert.unwrap_or_default()
    }

    pub fn vim_cursor_shape_replace(&self) -> VimCursorShape {
        self.0.vim_cursor_shape_replace.unwrap_or_default()
    }

    pub fn vim_cursor_shape_visual(&self) -> VimCursorShape {
        self.0.vim_cursor_shape_visual.unwrap_or_default()
    }

    pub fn rulers(&self) -> &str {
        self.0.editor_rulers.as_deref().unwrap_or_default()
    }

    pub fn scroll_beyond_last_line(&self) -> bool {
        self.0.editor_scroll_beyond_last_line.unwrap_or_default()
    }

    pub fn sticky_context(&self) -> bool {
        self.0.editor_sticky_context.unwrap_or_default()
    }

    pub fn diagnostics(&self) -> bool {
        self.0.editor_diagnostics.unwrap_or_default()
    }

    pub fn diagnostics_max_severity(&self) -> EditorDiagnosticMaxSeverity {
        self.0.editor_diagnostics_max_severity.unwrap_or_default()
    }

    pub fn lsp_document_colors(&self) -> EditorDocumentColorMode {
        self.0.editor_lsp_document_colors.unwrap_or_default()
    }

    pub fn error_lens(&self) -> bool {
        self.0.editor_error_lens.unwrap_or_default()
    }

    pub fn error_lens_delay_ms(&self) -> u64 {
        u64::from(
            self.0
                .editor_error_lens_delay_ms
                .unwrap_or_default()
                .min(5_000),
        )
    }

    pub fn error_lens_spacing(&self) -> u32 {
        self.0.editor_error_lens_spacing.unwrap_or_default().min(32)
    }

    pub fn error_lens_minimum_column(&self) -> u32 {
        self.0
            .editor_error_lens_minimum_column
            .unwrap_or_default()
            .min(2_000)
    }

    pub fn semantic_tokens(&self) -> bool {
        self.0.editor_semantic_tokens.unwrap_or_default()
    }

    pub fn code_lens(&self) -> bool {
        self.0.editor_code_lens.unwrap_or_default()
    }

    pub fn inlay_hints(&self) -> bool {
        self.0.editor_inlay_hints.unwrap_or_default()
    }

    pub fn inlay_type_hints(&self) -> bool {
        self.0.editor_inlay_type_hints.unwrap_or_default()
    }

    pub fn inlay_parameter_hints(&self) -> bool {
        self.0.editor_inlay_parameter_hints.unwrap_or_default()
    }

    pub fn inlay_other_hints(&self) -> bool {
        self.0.editor_inlay_other_hints.unwrap_or_default()
    }

    pub fn inlay_show_background(&self) -> bool {
        self.0.editor_inlay_show_background.unwrap_or_default()
    }

    pub fn inlay_edit_debounce_ms(&self) -> u64 {
        u64::from(
            self.0
                .editor_inlay_edit_debounce_ms
                .unwrap_or_default()
                .min(10_000),
        )
    }

    pub fn inlay_scroll_debounce_ms(&self) -> u64 {
        u64::from(
            self.0
                .editor_inlay_scroll_debounce_ms
                .unwrap_or_default()
                .min(2_000),
        )
    }

    pub fn git_gutter(&self) -> bool {
        self.0.editor_git_gutter.unwrap_or_default()
    }

    /// Show conservative intra-line decorations for Git changes. Line-level
    /// gutter markers and hunk actions are controlled independently by
    /// [`Self::git_gutter`].
    pub fn git_word_diff(&self) -> bool {
        self.0.editor_git_word_diff.unwrap_or_default()
    }

    /// `true` when DiffViews should lay out side by side (default), `false`
    /// for the unified single column.
    pub fn diff_view_split(&self) -> bool {
        self.0.editor_diff_view_style.as_deref() != Some("unified")
    }

    /// Editor columns under which a split DiffView falls back to unified
    /// (default 100, 0 disables the fallback).
    pub fn minimum_split_diff_width(&self) -> u32 {
        self.0.editor_minimum_split_diff_width.unwrap_or_default()
    }

    /// `true` when staged hunks render hollow and unstaged ones filled
    /// (default); `false` inverts it.
    pub fn diff_staged_hollow(&self) -> bool {
        self.0.editor_diff_hunk_style.as_deref() != Some("unstagedHollow")
    }

    /// Whether DiffView hunks show their Stage / Unstage / Restore controls.
    pub fn diff_show_stage_restore_buttons(&self) -> bool {
        self.0
            .editor_diff_show_stage_restore_buttons
            .unwrap_or_default()
    }

    /// `true` when `git: Diff` compares with the default branch instead of HEAD.
    pub fn diff_base_is_default_branch(&self) -> bool {
        self.0.editor_diff_base.as_deref() == Some("defaultBranch")
    }

    /// Whether a DiffView folds untracked files when first listing them.
    pub fn diff_collapse_untracked(&self) -> bool {
        self.0.editor_diff_collapse_untracked.unwrap_or_default()
    }

    /// Whether a single-file DiffView starts with the whole file (default).
    pub fn diff_solo_show_full_file(&self) -> bool {
        self.0.editor_diff_solo_show_full_file.unwrap_or_default()
    }

    /// Unchanged lines a DiffView shows around each change (default 2).
    pub fn diff_excerpt_context_lines(&self) -> u32 {
        self.0.editor_diff_excerpt_context_lines.unwrap_or_default()
    }

    /// Lines one DiffView expand click reveals (default 5).
    pub fn diff_expand_excerpt_lines(&self) -> u32 {
        self.0
            .editor_diff_expand_excerpt_lines
            .unwrap_or_default()
            .max(1)
    }

    pub fn git_blame_status(&self) -> bool {
        self.0.editor_git_blame_status.unwrap_or_default()
    }

    pub fn completion(&self) -> bool {
        self.0.editor_completion.unwrap_or_default()
    }

    pub fn hover(&self) -> bool {
        self.0.editor_hover.unwrap_or_default()
    }

    pub fn format_on_save(&self) -> bool {
        self.0.editor_format_on_save.unwrap_or_default()
    }

    pub fn auto_save(&self) -> bool {
        self.0.editor_auto_save.unwrap_or_default()
    }

    pub fn auto_save_delay_ms(&self) -> u64 {
        u64::from(
            self.0
                .editor_auto_save_delay
                .unwrap_or_default()
                .clamp(250, 60_000),
        )
    }

    pub fn trim_trailing_whitespace(&self) -> bool {
        self.0.editor_trim_trailing_whitespace.unwrap_or_default()
    }

    pub fn insert_final_newline(&self) -> bool {
        self.0.editor_insert_final_newline.unwrap_or_default()
    }

    pub fn show_cursor_position(&self) -> bool {
        self.0.editor_show_cursor_position.unwrap_or_default()
    }

    pub fn show_selection_stats(&self) -> bool {
        self.0.editor_show_selection_stats.unwrap_or_default()
    }

    pub fn show_outline(&self) -> bool {
        self.0.editor_show_outline.unwrap_or_default()
    }

    pub fn selections_menu(&self) -> bool {
        self.0.editor_selections_menu.unwrap_or_default()
    }

    pub fn toolbar_breadcrumbs(&self) -> bool {
        self.0.editor_toolbar_breadcrumbs.unwrap_or_default()
    }

    pub fn toolbar_quick_actions(&self) -> bool {
        self.0.editor_toolbar_quick_actions.unwrap_or_default()
    }

    pub fn toolbar_code_actions(&self) -> bool {
        self.0.editor_toolbar_code_actions.unwrap_or_default()
    }

    pub fn autocomplete_debounce_ms(&self) -> u32 {
        self.0
            .editor_autocomplete_debounce_ms
            .unwrap_or_default()
            .clamp(50, 2_000)
    }

    pub fn max_file_size_mb(&self) -> u32 {
        self.0.editor_max_file_size_mb.unwrap_or_default().max(1)
    }
}

/// `workspace` area (command palette preferences).
#[derive(Clone, Debug, PartialEq, RegisterSetting)]
pub struct WorkspaceSettings(WorkspaceContent);

impl Settings for WorkspaceSettings {
    fn from_settings(content: &SettingsContent) -> Self {
        let mut merged = WorkspaceContent::defaults();
        merged.merge_from(&content.workspace);
        Self(merged)
    }
}

impl WorkspaceSettings {
    pub fn content(&self) -> &WorkspaceContent {
        &self.0
    }

    /// Whether agent status tracking and its effects are enabled.
    pub fn agent_integrations_enabled(&self) -> bool {
        let defaults = WorkspaceContent::defaults();
        let value = self
            .0
            .agent_integrations
            .as_ref()
            .and_then(|settings| settings.enabled);
        let default = defaults
            .agent_integrations
            .as_ref()
            .and_then(|settings| settings.enabled);
        setting_value(value, default)
    }

    /// Whether a supported agent's status tracking is enabled.
    pub fn agent_integration_enabled(&self, agent_key: &str) -> bool {
        let defaults = WorkspaceContent::defaults();
        let settings = self.0.agent_integrations.as_ref();
        let default_settings = defaults.agent_integrations.as_ref();
        if !setting_value(
            settings.and_then(|settings| settings.enabled),
            default_settings.and_then(|settings| settings.enabled),
        ) {
            return false;
        }
        match agent_key {
            "claude" => setting_value(
                settings.and_then(|settings| settings.claude_code),
                default_settings.and_then(|settings| settings.claude_code),
            ),
            "codex" => setting_value(
                settings.and_then(|settings| settings.codex),
                default_settings.and_then(|settings| settings.codex),
            ),
            "pi" => setting_value(
                settings.and_then(|settings| settings.pi),
                default_settings.and_then(|settings| settings.pi),
            ),
            "opencode" => setting_value(
                settings.and_then(|settings| settings.open_code),
                default_settings.and_then(|settings| settings.open_code),
            ),
            _ => true,
        }
    }

    /// Whether unfinished agents keep the computer awake.
    pub fn agent_keep_awake(&self) -> bool {
        let defaults = WorkspaceContent::defaults();
        let value = self
            .0
            .agent_integrations
            .as_ref()
            .and_then(|settings| settings.keep_awake);
        let default = defaults
            .agent_integrations
            .as_ref()
            .and_then(|settings| settings.keep_awake);
        self.agent_integrations_enabled() && setting_value(value, default)
    }

    /// Minutes to keep the computer awake after the last agent finishes.
    pub fn agent_keep_awake_cooldown_minutes(&self) -> u32 {
        let defaults = WorkspaceContent::defaults();
        let value = self
            .0
            .agent_integrations
            .as_ref()
            .and_then(|settings| settings.keep_awake_cooldown_minutes);
        let default = defaults
            .agent_integrations
            .as_ref()
            .and_then(|settings| settings.keep_awake_cooldown_minutes);
        setting_value(value, default).min(120)
    }

    /// Effective activity-marker and alert channels for one agent state.
    pub fn agent_activity(&self, status: AgentActivityStatus) -> AgentActivityChannels {
        let defaults = WorkspaceContent::defaults();
        let settings = agent_activity_status(&self.0, status);
        let default_settings = agent_activity_status(&defaults, status);
        AgentActivityChannels {
            show_in_tabs: setting_value(
                settings.and_then(|settings| settings.show_in_tabs),
                default_settings.and_then(|settings| settings.show_in_tabs),
            ),
            notification: setting_value(
                settings.and_then(|settings| settings.notification),
                default_settings.and_then(|settings| settings.notification),
            ),
            dock_badge: setting_value(
                settings.and_then(|settings| settings.dock_badge),
                default_settings.and_then(|settings| settings.dock_badge),
            ),
            sound: setting_value(
                settings.and_then(|settings| settings.sound),
                default_settings.and_then(|settings| settings.sound),
            ),
        }
    }

    /// Global transient notification delivery policy.
    pub fn notification_delivery(&self) -> NotificationDelivery {
        let defaults = WorkspaceContent::defaults();
        let value = self
            .0
            .notifications
            .as_ref()
            .and_then(|settings| settings.delivery);
        let default = defaults
            .notifications
            .as_ref()
            .and_then(|settings| settings.delivery);
        setting_value(value, default)
    }

    /// The window anchor used by in-app toasts.
    pub fn toast_position(&self) -> ToastPosition {
        let defaults = WorkspaceContent::defaults();
        let value = self
            .0
            .notifications
            .as_ref()
            .and_then(|settings| settings.toast_position);
        let default = defaults
            .notifications
            .as_ref()
            .and_then(|settings| settings.toast_position);
        setting_value(value, default)
    }

    /// Whether terminal OSC 9 and OSC 777 notifications are enabled.
    pub fn terminal_program_notifications(&self) -> bool {
        let defaults = WorkspaceContent::defaults();
        let value = self
            .0
            .notifications
            .as_ref()
            .and_then(|settings| settings.terminal_programs);
        let default = defaults
            .notifications
            .as_ref()
            .and_then(|settings| settings.terminal_programs);
        setting_value(value, default)
    }

    /// Loudness of agent alert sounds, within 0.0..=1.0.
    pub fn agent_alert_volume(&self) -> f32 {
        let value = self
            .0
            .notifications
            .as_ref()
            .and_then(|settings| settings.agent_alert_volume);
        let default = WorkspaceContent::defaults()
            .notifications
            .and_then(|settings| settings.agent_alert_volume);
        bounded_finite_float(value, default, 0.0, 1.0)
    }

    // ── Command palette ─────────────────────────────────────────────────
    pub fn command_palette_search_mode(&self) -> PaletteSearchMode {
        self.0.command_palette_search_mode.unwrap_or_default()
    }

    pub fn command_palette_personalize_search(&self) -> bool {
        self.0
            .command_palette_personalize_search
            .unwrap_or_default()
    }

    pub fn command_palette_history_size(&self) -> u32 {
        self.0.command_palette_history_size.unwrap_or_default()
    }

    pub fn command_palette_opacity(&self) -> u32 {
        self.0.command_palette_opacity.unwrap_or_default()
    }

    /// Palette size modifier in percent (50..=200).
    pub fn command_palette_size(&self) -> u32 {
        self.0.command_palette_size.unwrap_or_default()
    }

    pub fn command_palette_position(&self) -> &str {
        self.0
            .command_palette_position
            .as_deref()
            .unwrap_or_default()
    }

    pub fn command_palette_show_recent(&self) -> bool {
        self.0.command_palette_show_recent.unwrap_or_default()
    }

    pub fn command_palette_close_on_overlay_click(&self) -> bool {
        self.0
            .command_palette_close_on_overlay_click
            .unwrap_or_default()
    }

    pub fn command_palette_wrap_around(&self) -> bool {
        self.0.command_palette_wrap_around.unwrap_or_default()
    }

    pub fn command_palette_group_sections(&self) -> bool {
        self.0.command_palette_group_sections.unwrap_or_default()
    }

    pub fn show_nav_history_buttons(&self) -> bool {
        self.0.show_nav_history_buttons.unwrap_or_default()
    }

    pub fn show_tab_bar_buttons(&self) -> bool {
        self.0.show_tab_bar_buttons.unwrap_or_default()
    }

    pub fn show_editor_tab_git_status(&self) -> bool {
        self.0.show_editor_tab_git_status.unwrap_or_default()
    }

    pub fn show_editor_tab_diagnostics(&self) -> bool {
        self.0.show_editor_tab_diagnostics.unwrap_or_default()
    }

    /// Pointing at a pane focuses it.
    pub fn focus_follows_mouse(&self) -> bool {
        self.0.focus_follows_mouse.unwrap_or_default()
    }

    /// List the continuations of a pending key chord.
    pub fn show_key_sequence_hints(&self) -> bool {
        self.0.show_key_sequence_hints.unwrap_or_default()
    }

    /// Equalise pane sizes when a pane opens or closes.
    pub fn autobalance_splits(&self) -> bool {
        self.0.autobalance_splits.unwrap_or_default()
    }

    /// Block the first quit attempt while a terminal/SSH shell is running.
    pub fn confirm_quit_with_active_sessions(&self) -> bool {
        self.0.confirm_quit_with_active_sessions.unwrap_or_default()
    }
}

/// `connections` area — global SSH connection-behaviour defaults.
#[derive(Clone, Debug, PartialEq, RegisterSetting)]
pub struct ConnectionsSettings(ConnectionsContent);

impl Settings for ConnectionsSettings {
    fn from_settings(content: &SettingsContent) -> Self {
        let mut merged = ConnectionsContent::defaults();
        merged.merge_from(&content.connections);
        Self(merged)
    }
}

impl ConnectionsSettings {
    pub fn content(&self) -> &ConnectionsContent {
        &self.0
    }

    /// Seconds to wait for the initial TCP+SSH handshake before giving up.
    pub fn connect_timeout_secs(&self) -> u64 {
        self.0.ssh_connect_timeout_secs.unwrap_or_default()
    }

    /// Fallback keep-alive ping interval, in seconds, for hosts that don't
    /// set their own.
    pub fn keepalive_interval_secs(&self) -> u64 {
        self.0.ssh_keepalive_interval_secs.unwrap_or_default()
    }

    /// Fallback missed-ping tolerance for hosts that don't set their own.
    pub fn keepalive_max_failures(&self) -> u32 {
        self.0.ssh_keepalive_max_failures.unwrap_or_default()
    }

    pub fn forwards_default_listen_host(&self) -> String {
        self.0
            .forwards_default_listen_host
            .clone()
            .unwrap_or_default()
    }

    pub fn forwards_auto_reconnect(&self) -> bool {
        self.0.forwards_auto_reconnect.unwrap_or_default()
    }

    pub fn forwards_confirm_public_bind(&self) -> bool {
        self.0.forwards_confirm_public_bind.unwrap_or_default()
    }
}

/// Explorer settings in the `file_manager` area: indent guides, sticky
/// ancestors, active-file reveal, single-child folding,
/// Git decorations, and the historical hidden-files default.
#[derive(Clone, Debug, PartialEq, RegisterSetting)]
pub struct ExplorerSettings(FileManagerContent);

impl Settings for ExplorerSettings {
    fn from_settings(content: &SettingsContent) -> Self {
        let mut merged = FileManagerContent::defaults();
        merged.merge_from(&content.file_manager);
        Self(merged)
    }
}

/// Source-Control settings in the `file_manager` area: tree or flat change-list
/// presentation.
#[derive(Clone, Debug, PartialEq, RegisterSetting)]
pub struct ScmSettings(FileManagerContent);

impl Settings for ScmSettings {
    fn from_settings(content: &SettingsContent) -> Self {
        let mut merged = FileManagerContent::defaults();
        merged.merge_from(&content.file_manager);
        Self(merged)
    }
}

impl ScmSettings {
    /// `true` → directory tree presentation; `false` → flat status buckets.
    pub fn file_tree(&self) -> bool {
        self.0.scm_file_tree.unwrap_or_default()
    }
}

/// `items` without repeated entries, first occurrence wins.
fn distinct<T: PartialEq>(items: Vec<T>) -> Vec<T> {
    let mut out: Vec<T> = Vec::with_capacity(items.len());
    for item in items {
        if !out.contains(&item) {
            out.push(item);
        }
    }
    out
}

impl ExplorerSettings {
    /// Explorer toolbar buttons, in display order, without repeats.
    pub fn quick_actions(&self) -> Vec<ExplorerQuickAction> {
        distinct(self.0.explorer_quick_actions.clone().unwrap_or_default())
    }

    pub fn content(&self) -> &FileManagerContent {
        &self.0
    }

    pub fn show_hidden_by_default(&self) -> bool {
        self.0.explorer_show_hidden_by_default.unwrap_or_default()
    }

    pub fn indent_guides(&self) -> bool {
        self.0.explorer_indent_guides.unwrap_or_default()
    }

    pub fn sticky_ancestors(&self) -> bool {
        self.0.explorer_sticky_ancestors.unwrap_or_default()
    }

    pub fn auto_reveal_active_file(&self) -> bool {
        self.0.explorer_auto_reveal_active_file.unwrap_or_default()
    }

    pub fn fold_single_child_dirs(&self) -> bool {
        self.0.explorer_fold_single_child_dirs.unwrap_or_default()
    }

    pub fn git_decorations(&self) -> bool {
        self.0.explorer_git_decorations.unwrap_or_default()
    }
}

/// `file_manager` area as read by the dual-pane SFTP browser: hidden files,
/// the `..` up-folder row, zebra striping, relative timestamps, and the
/// ordered list of visible metadata columns.
#[derive(Clone, Debug, PartialEq, RegisterSetting)]
pub struct SftpBrowserSettings(FileManagerContent);

impl Settings for SftpBrowserSettings {
    fn from_settings(content: &SettingsContent) -> Self {
        let mut merged = FileManagerContent::defaults();
        merged.merge_from(&content.file_manager);
        Self(merged)
    }
}

impl SftpBrowserSettings {
    pub fn show_hidden_files(&self) -> bool {
        self.0.sftp_show_hidden_files.unwrap_or_default()
    }

    pub fn show_up_folder(&self) -> bool {
        self.0.sftp_show_up_folder.unwrap_or_default()
    }

    pub fn zebra_striping(&self) -> bool {
        self.0.sftp_zebra_striping.unwrap_or_default()
    }

    pub fn relative_times(&self) -> bool {
        self.0.sftp_relative_times.unwrap_or_default()
    }

    /// Visible metadata columns, in display order. De-duplicated; falls back
    /// to the canonical default when the setting is absent.
    pub fn columns(&self) -> Vec<SftpColumn> {
        let raw = self.0.sftp_columns.clone().unwrap_or_default();
        let mut seen = Vec::with_capacity(raw.len());
        for col in raw {
            if !seen.contains(&col) {
                seen.push(col);
            }
        }
        seen
    }

    /// Toolbar buttons of each pane, in display order, without repeats.
    pub fn quick_actions(&self) -> Vec<SftpQuickAction> {
        distinct(self.0.sftp_quick_actions.clone().unwrap_or_default())
    }

    /// Local-pane fraction of the draggable split between the local and
    /// remote SFTP panes. `0.5` (50/50) when never dragged.
    pub fn split_ratio(&self) -> f32 {
        self.0.sftp_split_ratio.unwrap_or_default().clamp(0.2, 0.8)
    }

    /// Which SFTP panes are shown; both when never switched.
    pub fn pane_layout(&self) -> SftpPaneLayout {
        self.0.sftp_pane_layout.unwrap_or_default()
    }

    /// Persisted pixel width for `col`, if the user has resized it.
    pub fn column_width(&self, col: SftpColumn) -> Option<f32> {
        self.0
            .sftp_column_widths
            .as_ref()
            .and_then(|widths| widths.get(col.token()).copied())
    }
}

#[cfg(test)]
#[path = "concrete_tests.rs"]
mod tests;
