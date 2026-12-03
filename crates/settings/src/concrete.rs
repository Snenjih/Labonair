// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Concrete `Settings` structs for the app's main feature areas (T19-002
//! Anweisung #5). Each wraps its `SettingsContent` area, resolved against
//! that area's own `defaults()` so every field is guaranteed `Some` (as long
//! as the area's `defaults()` populates every leaf, which
//! `labonair-settings-content`'s own tests enforce).
//!
//! These slices are the *single* settings surface every feature reads from —
//! the legacy `Preferences` / `PreferencesStore` / `GlobalPreferences` bridge
//! was retired once every call site moved onto `XSettings::get(cx)`.

use labonair_settings_content::{
    appearance::{Animations, AppearanceContent, PaneLayout},
    automation::{AutomationContent, ControlSocketSetting},
    connections::ConnectionsContent,
    editor::{
        EditorContent, EditorCursorStyle, EditorDiagnosticMaxSeverity, EditorDocumentColorMode,
        EditorMinimapCurrentLineHighlight, EditorMinimapDisplayIn, EditorMinimapThumb,
        EditorMinimapThumbBorder, EditorMinimapVisibility, EditorModalMode,
        EditorScrollbarVisibility, MultiCursorModifier, SearchSeedBehavior, VimCursorShape,
    },
    file_manager::{default_sftp_columns, FileManagerContent, SftpColumn},
    general::{GeneralContent, StartupTab, ThemePref},
    terminal::{
        CursorStyle, FastScrollModifier, OrphanSessions, ResumeOnRestore, SessionHostMode,
        TerminalContent, DEFAULT_WORD_SEPARATOR,
    },
    typography::FontConfig,
    workspace::{PaletteSearchMode, WorkspaceContent},
    MergeFrom, SettingsContent,
};

use crate::settings_trait::Settings;
use crate::RegisterSetting;

fn bounded_finite_float(value: Option<f32>, default: f32, min: f32, max: f32) -> f32 {
    value
        .filter(|value| value.is_finite())
        .unwrap_or(default)
        .clamp(min, max)
}

/// `automation` area — user-only local automation control policy.
#[derive(Clone, Debug, PartialEq, RegisterSetting)]
pub struct AutomationSettings(AutomationContent);

impl Settings for AutomationSettings {
    fn from_settings(content: &SettingsContent) -> Self {
        let mut merged = AutomationContent::defaults();
        merged.merge_from(&content.automation);
        Self(merged)
    }
}

impl AutomationSettings {
    pub fn control_socket(&self) -> ControlSocketSetting {
        self.0.control_socket.unwrap_or_default()
    }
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

    /// App color-mode preference (`System` follows the OS appearance).
    pub fn theme_pref(&self) -> ThemePref {
        self.0.theme.unwrap_or(ThemePref::System)
    }

    /// Check for new versions automatically on launch.
    pub fn check_for_updates(&self) -> bool {
        self.0.check_for_updates.unwrap_or(true)
    }

    /// Reopen the previous tabs / split layout on the next launch.
    pub fn session_restore(&self) -> bool {
        self.0.session_restore.unwrap_or(true)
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
        // Legacy `reduceMotion: true` without an explicit level means "off".
        if content.appearance.animations.is_none() && merged.reduce_motion == Some(true) {
            merged.animations = Some(Animations::Off);
        }
        Self(merged)
    }
}

impl ThemeSettings {
    pub fn content(&self) -> &AppearanceContent {
        &self.0
    }

    pub fn app_theme(&self) -> &str {
        self.0.app_theme.as_deref().unwrap_or("default")
    }

    pub fn icon_theme(&self) -> &str {
        self.0.icon_theme.as_deref().unwrap_or("default")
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
        self.0.pane_highlight.unwrap_or(false)
    }

    /// Active-pane outline colour (hex).
    pub fn pane_highlight_color(&self) -> &str {
        self.0.pane_highlight_color.as_deref().unwrap_or("")
    }

    /// Active-pane outline opacity, percent (0–100).
    pub fn pane_highlight_opacity(&self) -> u32 {
        self.0.pane_highlight_opacity.unwrap_or(100).min(100)
    }

    /// Per-theme light/dark variant selection (`themeVariantOverrides`).
    pub fn theme_variant_overrides(&self) -> std::collections::BTreeMap<String, serde_json::Value> {
        self.0.theme_variant_overrides.clone().unwrap_or_default()
    }

    /// Where the tab strip is drawn (`"titlebar"` | `"sidebar"` | …).
    pub fn tabs_location(&self) -> &str {
        self.0.tabs_location.as_deref().unwrap_or("titlebar")
    }

    /// Tabs split the whole strip equally.
    pub fn tab_fill_space(&self) -> bool {
        self.0.tab_fill_space.unwrap_or(false)
    }

    /// Whether the backdrop strip behind the tabs is drawn.
    pub fn tab_bar_background(&self) -> bool {
        self.0.tab_bar_background.unwrap_or(true)
    }

    /// `"comfortable"` | `"compact"`.
    pub fn tab_density(&self) -> &str {
        self.0.tab_density.as_deref().unwrap_or("comfortable")
    }

    /// `"round"` | `"soft"`.
    pub fn tab_shape(&self) -> &str {
        self.0.tab_shape.as_deref().unwrap_or("round")
    }

    /// Inactive panes are darkened.
    pub fn dim_inactive_panes(&self) -> bool {
        self.0.dim_inactive_panes.unwrap_or(false)
    }

    /// Zen mode keeps the app header visible.
    pub fn zen_mode_show_header(&self) -> bool {
        self.0.zen_mode_show_header.unwrap_or(true)
    }

    /// Zen mode keeps the status bar visible.
    pub fn zen_mode_show_statusbar(&self) -> bool {
        self.0.zen_mode_show_statusbar.unwrap_or(true)
    }

    /// UI-chrome typography (ADR 0017).
    pub fn font(&self) -> FontConfig {
        FontConfig {
            family: self.0.app_font_family.clone().unwrap_or_default(),
            size: self.0.app_font_size.unwrap_or(13),
            weight: self.0.app_font_weight.unwrap_or_default().0,
            line_height: self.0.app_line_height.unwrap_or(1.6),
            ligatures: self.0.app_font_ligatures.unwrap_or(true),
        }
    }

    // ── T20-007 `theme_settings` layer ───────────────────────────────────

    /// Font smoothing token (`"system"` | `"none"` | `"light"` | `"medium"` | `"strong"`).
    pub fn font_smoothing(&self) -> &str {
        self.0.font_smoothing.as_deref().unwrap_or("system")
    }

    /// UI density token (`"compact"` | `"default"` | `"comfortable"`).
    pub fn ui_density(&self) -> &str {
        self.0.ui_density.as_deref().unwrap_or("default")
    }

    /// Corner-radius multiplier (`1.0` = unchanged). Legacy pixel values are
    /// converted during the versioned settings migration.
    pub fn corner_radius_scale(&self) -> f32 {
        self.0.corner_radius_scale.unwrap_or(1.0)
    }

    /// Whether window chrome and surfaces are translucent over the native
    /// window blur (default `false`: opaque fill-contrast surfaces).
    pub fn translucent_surfaces(&self) -> bool {
        self.0.translucent_surfaces.unwrap_or(false)
    }

    /// Glass transparency 0–100 (default 30).
    pub fn glass_transparency(&self) -> u8 {
        self.0.glass_transparency.unwrap_or(30).min(100) as u8
    }

    /// Glass blur strength 0–100 (default 40).
    pub fn glass_blur(&self) -> u8 {
        self.0.glass_blur.unwrap_or(40).min(100) as u8
    }
}

/// `terminal` area.
#[derive(Clone, Debug, PartialEq, RegisterSetting)]
pub struct TerminalSettings(TerminalContent);

/// An agent status that can raise alerts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentAlertStatus {
    NeedsInput,
    Done,
}

/// Effective alert channels of one [`AgentAlertStatus`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AgentAlertChannels {
    pub tab_badge: bool,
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
        self.0.terminal_opacity.unwrap_or(100)
    }

    pub fn copy_on_select(&self) -> bool {
        self.0.terminal_copy_on_select.unwrap_or(false)
    }

    pub fn right_click_pastes(&self) -> bool {
        self.0.terminal_right_click_pastes.unwrap_or(false)
    }

    pub fn option_as_meta(&self) -> bool {
        self.0.terminal_option_as_meta.unwrap_or(false)
    }

    /// Terminal typography (ADR 0017).
    pub fn font(&self) -> FontConfig {
        FontConfig {
            family: self.0.terminal_font_family.clone().unwrap_or_default(),
            size: self.0.terminal_font_size.unwrap_or(14),
            weight: self.0.terminal_font_weight.unwrap_or_default().0,
            line_height: self.0.terminal_line_height.unwrap_or(1.05),
            ligatures: self.0.terminal_font_ligatures.unwrap_or(true),
        }
    }

    /// Total scrollback the emulator keeps in memory, in rows.
    pub fn scrollback(&self) -> u32 {
        self.0.terminal_scrollback.unwrap_or(5_000)
    }

    /// Login shell override (empty = the OS default shell).
    pub fn shell(&self) -> &str {
        self.0.terminal_shell.as_deref().unwrap_or("")
    }

    /// Cursor shape.
    pub fn cursor_style(&self) -> CursorStyle {
        self.0.terminal_cursor_style.unwrap_or(CursorStyle::Bar)
    }

    /// Whether programs' cursor-shape requests (DECSCUSR) are ignored.
    pub fn notifications(&self) -> bool {
        self.0.terminal_notifications.unwrap_or(true)
    }
    pub fn cursor_force_style(&self) -> bool {
        self.0.terminal_cursor_force_style.unwrap_or(false)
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

    /// Horizontal terminal padding in pixels before density scaling, within
    /// -1..=64; `-1` = automatic.
    pub fn padding_x(&self) -> i32 {
        self.0.terminal_padding_x.unwrap_or(-1).clamp(-1, 64)
    }

    /// Vertical terminal padding; like [`Self::padding_x`].
    pub fn padding_y(&self) -> i32 {
        self.0.terminal_padding_y.unwrap_or(-1).clamp(-1, 64)
    }

    /// Minimum text contrast ratio, within 1.0..=21.0; `1.0` = off.
    pub fn minimum_contrast(&self) -> f32 {
        self.0
            .terminal_minimum_contrast
            .filter(|ratio| ratio.is_finite())
            .map_or(1.0, |ratio| ratio.clamp(1.0, 21.0))
    }

    pub fn cursor_blink(&self) -> bool {
        self.0.terminal_cursor_blink.unwrap_or(true)
    }

    /// Cursor blink half-period, in milliseconds (clamped to a sane range).
    pub fn cursor_blink_interval_ms(&self) -> u64 {
        self.0
            .terminal_cursor_blink_interval
            .unwrap_or(1_000)
            .clamp(100, 5_000) as u64
    }

    /// Characters that terminate a double-click word selection.
    pub fn word_separator(&self) -> &str {
        self.0
            .terminal_word_separator
            .as_deref()
            .unwrap_or(DEFAULT_WORD_SEPARATOR)
    }

    /// Multiplier applied to every mouse-wheel scroll step (>= 1).
    pub fn scroll_sensitivity(&self) -> u32 {
        self.0.terminal_scroll_sensitivity.unwrap_or(1).max(1)
    }

    /// Modifier that multiplies the scroll step while held.
    pub fn fast_scroll_modifier(&self) -> FastScrollModifier {
        self.0
            .terminal_fast_scroll_modifier
            .unwrap_or(FastScrollModifier::Alt)
    }

    /// Confirm before closing a terminal tab whose shell is still running.
    pub fn confirm_close_terminal_tab(&self) -> bool {
        self.0.confirm_close_terminal_tab.unwrap_or(false)
    }

    /// Ring the terminal bell on the BEL control character.
    pub fn bell(&self) -> bool {
        self.0.terminal_bell.unwrap_or(false)
    }

    /// Rows of scrollback persisted per pane on quit (`None` = persist everything).
    pub fn session_scrollback_lines(&self) -> Option<usize> {
        let n = self.0.session_scrollback_lines.unwrap_or(1_000);
        (n > 0).then_some(n as usize)
    }

    /// Per-file ceiling for a persisted scrollback, in bytes.
    pub fn scrollback_max_bytes(&self) -> usize {
        (self.0.scrollback_max_size_mb.unwrap_or(10).max(1) as usize) * 1024 * 1024
    }

    /// Seconds a persisted scrollback file is kept before cleanup (`None` = forever).
    pub fn scrollback_retention_secs(&self) -> Option<u64> {
        let d = self.0.scrollback_retention_days.unwrap_or(0);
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

    /// Where new sessions live (`app` by default).
    pub fn session_host(&self) -> SessionHostMode {
        self.0.session_host.unwrap_or_default()
    }

    /// Whether a restored terminal re-runs its former foreground command.
    pub fn resume_on_restore(&self) -> ResumeOnRestore {
        self.0.resume_on_restore.unwrap_or_default()
    }

    /// What to do with background sessions no pane holds at startup.
    pub fn orphan_sessions(&self) -> OrphanSessions {
        self.0.orphan_sessions.unwrap_or_default()
    }

    /// User overrides of the foreground-process -> resume-command table.
    pub fn resume_commands(&self) -> std::collections::BTreeMap<String, String> {
        self.0.resume_commands.clone().unwrap_or_default()
    }

    /// User-only trust rules for authenticated OSC 7577 reports.
    pub fn resume_rules(&self) -> Vec<labonair_settings_content::terminal::ResumeTrustRuleContent> {
        self.0.resume_rules.clone().unwrap_or_default()
    }

    /// Whether agent integrations (tab logo/status/notification) are on.
    pub fn agent_integrations(&self) -> bool {
        self.0.agent_integrations.unwrap_or(true)
    }

    /// Whether `agent` (`claude`, `codex`, `pi`, `opencode`) is enabled
    /// individually; `false` when the master switch is off.
    pub fn agent_integration_enabled(&self, agent: &str) -> bool {
        self.agent_integrations()
            && match agent {
                "claude" => self.0.agent_integration_claude_code,
                "codex" => self.0.agent_integration_codex,
                "pi" => self.0.agent_integration_pi,
                "opencode" => self.0.agent_integration_open_code,
                _ => None,
            }
            .unwrap_or(true)
    }

    /// Alert channels for an agent that entered `status`.
    pub fn agent_alerts(&self, status: AgentAlertStatus) -> AgentAlertChannels {
        let alerts = self.0.agent_status_alerts.as_ref();
        let (content, notification) = match status {
            AgentAlertStatus::NeedsInput => (alerts.and_then(|a| a.needs_input.as_ref()), false),
            AgentAlertStatus::Done => (
                alerts.and_then(|a| a.done.as_ref()),
                // Migration input, see `agent_integration_notify`.
                self.0.agent_integration_notify.unwrap_or(true),
            ),
        };
        AgentAlertChannels {
            tab_badge: content.and_then(|c| c.tab_badge).unwrap_or(true),
            notification: content.and_then(|c| c.notification).unwrap_or(notification),
            dock_badge: content.and_then(|c| c.dock_badge).unwrap_or(false),
            sound: content.and_then(|c| c.sound).unwrap_or(false),
        }
    }

    /// Loudness of agent alert sounds, within 0.0..=1.0.
    pub fn agent_alert_volume(&self) -> f32 {
        self.0
            .agent_alert_volume
            .filter(|volume| volume.is_finite())
            .map_or(0.5, |volume| volume.clamp(0.0, 1.0))
    }

    /// Whether unfinished detected agents prevent idle system sleep.
    pub fn agent_integration_keep_awake(&self) -> bool {
        self.agent_integrations() && self.0.agent_integration_keep_awake.unwrap_or(false)
    }

    /// Minutes to keep the system awake after the last agent finishes.
    pub fn agent_integration_keep_awake_cooldown_minutes(&self) -> u32 {
        self.0
            .agent_integration_keep_awake_cooldown_minutes
            .unwrap_or(10)
            .min(120)
    }

    /// Scrollback rows the detached session host keeps per session.
    pub fn detached_scrollback_lines(&self) -> u32 {
        self.0.detached_scrollback_lines.unwrap_or(5_000)
    }
}

fn single_character_setting(value: Option<&str>, fallback: char) -> char {
    let Some(value) = value else {
        return fallback;
    };
    let mut characters = value.chars();
    match (characters.next(), characters.next()) {
        (Some(character), None) => character,
        _ => fallback,
    }
}

/// `editor` area.
#[derive(Clone, Debug, PartialEq, RegisterSetting)]
pub struct EditorSettings(EditorContent);

impl Settings for EditorSettings {
    fn from_settings(content: &SettingsContent) -> Self {
        let legacy_vim_mode = content.editor.editor_modal_mode.is_none()
            && content.editor.editor_vim_mode.unwrap_or(false);
        let mut merged = EditorContent::defaults();
        merged.merge_from(&content.editor);
        if legacy_vim_mode {
            merged.editor_modal_mode = Some(EditorModalMode::Vim);
        }
        Self(merged)
    }
}

impl EditorSettings {
    pub fn content(&self) -> &EditorContent {
        &self.0
    }

    pub fn word_wrap(&self) -> bool {
        self.0.editor_word_wrap.unwrap_or(false)
    }

    pub fn line_numbers(&self) -> bool {
        self.0.editor_line_numbers.unwrap_or(true)
    }

    pub fn relative_line_numbers(&self) -> bool {
        self.0.editor_relative_line_numbers.unwrap_or(false)
    }

    pub fn indent_with_tabs(&self) -> bool {
        self.0.editor_indent_with_tabs.unwrap_or(false)
    }

    pub fn drag_and_drop_selection(&self) -> bool {
        self.0.editor_drag_and_drop_selection.unwrap_or(true)
    }

    pub fn multi_cursor_modifier(&self) -> MultiCursorModifier {
        self.0
            .editor_multi_cursor_modifier
            .unwrap_or(MultiCursorModifier::Alt)
    }

    pub fn mouse_wheel_zoom(&self) -> bool {
        self.0.editor_mouse_wheel_zoom.unwrap_or(false)
    }

    pub fn scroll_sensitivity(&self) -> f32 {
        bounded_finite_float(self.0.editor_scroll_sensitivity, 1.0, 0.25, 5.0)
    }

    pub fn fast_scroll_sensitivity(&self) -> f32 {
        bounded_finite_float(self.0.editor_fast_scroll_sensitivity, 4.0, 1.0, 20.0)
    }

    pub fn vertical_scroll_margin(&self) -> usize {
        self.0.editor_vertical_scroll_margin.unwrap_or(3).min(20) as usize
    }

    pub fn tab_size(&self) -> u32 {
        self.0.editor_tab_size.unwrap_or(2)
    }

    pub fn vim_mode(&self) -> bool {
        self.0.editor_modal_mode == Some(EditorModalMode::Vim)
    }

    pub fn helix_mode(&self) -> bool {
        self.0.editor_modal_mode == Some(EditorModalMode::Helix)
    }

    pub fn vim_hlsearch(&self) -> bool {
        self.0.vim_hlsearch.unwrap_or(true)
    }

    pub fn vim_incsearch(&self) -> bool {
        self.0.vim_incsearch.unwrap_or(true)
    }

    pub fn vim_smartcase(&self) -> bool {
        self.0.vim_smartcase.unwrap_or(true)
    }

    pub fn search_case_sensitive(&self) -> bool {
        self.0.search_case_sensitive.unwrap_or(false)
    }

    pub fn search_smart_case(&self) -> bool {
        self.0.search_smart_case.unwrap_or(false)
    }

    pub fn search_whole_word(&self) -> bool {
        self.0.search_whole_word.unwrap_or(false)
    }

    pub fn search_regex(&self) -> bool {
        self.0.search_regex.unwrap_or(false)
    }

    pub fn search_wrap(&self) -> bool {
        self.0.search_wrap.unwrap_or(true)
    }

    pub fn search_center_on_match(&self) -> bool {
        self.0.search_center_on_match.unwrap_or(false)
    }

    pub fn search_include_ignored(&self) -> bool {
        self.0.search_include_ignored.unwrap_or(false)
    }

    pub fn search_on_type(&self) -> bool {
        self.0.search_on_type.unwrap_or(true)
    }

    pub fn search_seed_from_cursor(&self) -> SearchSeedBehavior {
        self.0.search_seed_from_cursor.unwrap_or_default()
    }

    /// Syntax colour-scheme slug.
    pub fn editor_theme(&self) -> &str {
        self.0.editor_theme.as_deref().unwrap_or("atomone")
    }

    /// Editor typography (ADR 0017).
    pub fn font(&self) -> FontConfig {
        FontConfig {
            family: self.0.editor_font_family.clone().unwrap_or_default(),
            size: self.0.editor_font_size.unwrap_or(13),
            weight: self.0.editor_font_weight.unwrap_or_default().0,
            line_height: self.0.editor_line_height.unwrap_or(1.55),
            ligatures: self.0.editor_font_ligatures.unwrap_or(true),
        }
    }

    /// Tint the line the caret is on.
    pub fn highlight_current_line(&self) -> bool {
        self.0.editor_highlight_current_line.unwrap_or(true)
    }

    pub fn selection_highlight(&self) -> bool {
        self.0.editor_selection_highlight.unwrap_or(true)
    }

    pub fn rounded_selection(&self) -> bool {
        self.0.editor_rounded_selection.unwrap_or(true)
    }

    pub fn indentation_guides(&self) -> bool {
        self.0.editor_indentation_guides.unwrap_or(true)
    }

    pub fn whitespace(&self) -> &str {
        self.0.editor_whitespace.as_deref().unwrap_or("none")
    }

    /// Marker used when rendering a space in the editor whitespace map.
    pub fn whitespace_space_marker(&self) -> char {
        single_character_setting(self.0.editor_whitespace_space.as_deref(), '•')
    }

    /// Marker used when rendering a tab in the editor whitespace map.
    pub fn whitespace_tab_marker(&self) -> char {
        single_character_setting(self.0.editor_whitespace_tab.as_deref(), '→')
    }

    pub fn minimap(&self) -> bool {
        self.minimap_visibility() != EditorMinimapVisibility::Never
    }

    pub fn minimap_visibility(&self) -> EditorMinimapVisibility {
        self.0.editor_minimap.unwrap_or_default().visibility()
    }

    pub fn minimap_display_in(&self) -> EditorMinimapDisplayIn {
        self.0
            .editor_minimap_display_in
            .unwrap_or(EditorMinimapDisplayIn::ActiveEditor)
    }

    pub fn minimap_thumb(&self) -> EditorMinimapThumb {
        self.0
            .editor_minimap_thumb
            .unwrap_or(EditorMinimapThumb::Always)
    }

    pub fn minimap_thumb_border(&self) -> EditorMinimapThumbBorder {
        self.0
            .editor_minimap_thumb_border
            .unwrap_or(EditorMinimapThumbBorder::LeftOpen)
    }

    pub fn minimap_current_line_highlight(&self) -> EditorMinimapCurrentLineHighlight {
        self.0
            .editor_minimap_current_line_highlight
            .unwrap_or(EditorMinimapCurrentLineHighlight::Inherit)
    }

    pub fn minimap_max_width_columns(&self) -> u32 {
        self.0
            .editor_minimap_max_width_columns
            .unwrap_or(80)
            .clamp(20, 160)
    }

    pub fn scrollbar_visibility(&self) -> EditorScrollbarVisibility {
        self.0
            .editor_scrollbar_show
            .unwrap_or(EditorScrollbarVisibility::Auto)
    }

    pub fn scrollbar_cursors(&self) -> bool {
        self.0.editor_scrollbar_cursors.unwrap_or(true)
    }

    pub fn scrollbar_git_diff(&self) -> bool {
        self.0.editor_scrollbar_git_diff.unwrap_or(true)
    }

    pub fn scrollbar_search_results(&self) -> bool {
        self.0.editor_scrollbar_search_results.unwrap_or(true)
    }

    pub fn scrollbar_selected_text(&self) -> bool {
        self.0.editor_scrollbar_selected_text.unwrap_or(true)
    }

    pub fn scrollbar_selected_symbol(&self) -> bool {
        self.0.editor_scrollbar_selected_symbol.unwrap_or(true)
    }

    pub fn scrollbar_diagnostics(&self) -> EditorDiagnosticMaxSeverity {
        self.0
            .editor_scrollbar_diagnostics
            .unwrap_or(EditorDiagnosticMaxSeverity::All)
    }

    pub fn horizontal_scrollbar(&self) -> bool {
        self.0.editor_scrollbar_horizontal.unwrap_or(true)
    }

    pub fn vertical_scrollbar(&self) -> bool {
        self.0.editor_scrollbar_vertical.unwrap_or(true)
    }

    pub fn bracket_matching(&self) -> bool {
        self.0.editor_bracket_matching.unwrap_or(true)
    }

    pub fn auto_close_brackets(&self) -> bool {
        self.0.editor_auto_close_brackets.unwrap_or(true)
    }

    pub fn auto_surround(&self) -> bool {
        self.0.editor_auto_surround.unwrap_or(true)
    }

    pub fn cursor_blink(&self) -> bool {
        self.0.editor_cursor_blink.unwrap_or(true)
    }

    /// Caret blink half-period, in milliseconds (clamped to a sane range).
    pub fn cursor_blink_interval_ms(&self) -> u64 {
        self.0
            .editor_cursor_blink_interval_ms
            .unwrap_or(530)
            .clamp(100, 5_000) as u64
    }

    /// Caret shape.
    pub fn cursor_style(&self) -> EditorCursorStyle {
        self.0.editor_cursor_style.unwrap_or(EditorCursorStyle::Bar)
    }

    pub fn vim_cursor_shape_normal(&self) -> VimCursorShape {
        self.0
            .vim_cursor_shape_normal
            .unwrap_or(VimCursorShape::Block)
    }

    pub fn vim_cursor_shape_insert(&self) -> VimCursorShape {
        self.0
            .vim_cursor_shape_insert
            .unwrap_or(VimCursorShape::Inherit)
    }

    pub fn vim_cursor_shape_replace(&self) -> VimCursorShape {
        self.0
            .vim_cursor_shape_replace
            .unwrap_or(VimCursorShape::Underline)
    }

    pub fn vim_cursor_shape_visual(&self) -> VimCursorShape {
        self.0
            .vim_cursor_shape_visual
            .unwrap_or(VimCursorShape::Block)
    }

    pub fn rulers(&self) -> &str {
        self.0.editor_rulers.as_deref().unwrap_or("")
    }

    pub fn scroll_beyond_last_line(&self) -> bool {
        self.0.editor_scroll_beyond_last_line.unwrap_or(true)
    }

    pub fn sticky_context(&self) -> bool {
        self.0.editor_sticky_context.unwrap_or(false)
    }

    pub fn diagnostics(&self) -> bool {
        self.0.editor_diagnostics.unwrap_or(true)
    }

    pub fn diagnostics_max_severity(&self) -> EditorDiagnosticMaxSeverity {
        self.0
            .editor_diagnostics_max_severity
            .unwrap_or(EditorDiagnosticMaxSeverity::All)
    }

    pub fn lsp_document_colors(&self) -> EditorDocumentColorMode {
        self.0
            .editor_lsp_document_colors
            .unwrap_or(EditorDocumentColorMode::Inlay)
    }

    pub fn error_lens(&self) -> bool {
        self.0.editor_error_lens.unwrap_or(false)
    }

    pub fn error_lens_delay_ms(&self) -> u64 {
        u64::from(self.0.editor_error_lens_delay_ms.unwrap_or(150).min(5_000))
    }

    pub fn error_lens_spacing(&self) -> u32 {
        self.0.editor_error_lens_spacing.unwrap_or(4).min(32)
    }

    pub fn error_lens_minimum_column(&self) -> u32 {
        self.0
            .editor_error_lens_minimum_column
            .unwrap_or(0)
            .min(2_000)
    }

    pub fn semantic_tokens(&self) -> bool {
        self.0.editor_semantic_tokens.unwrap_or(true)
    }

    pub fn code_lens(&self) -> bool {
        self.0.editor_code_lens.unwrap_or(false)
    }

    pub fn inlay_hints(&self) -> bool {
        self.0.editor_inlay_hints.unwrap_or(false)
    }

    pub fn inlay_type_hints(&self) -> bool {
        self.0.editor_inlay_type_hints.unwrap_or(true)
    }

    pub fn inlay_parameter_hints(&self) -> bool {
        self.0.editor_inlay_parameter_hints.unwrap_or(true)
    }

    pub fn inlay_other_hints(&self) -> bool {
        self.0.editor_inlay_other_hints.unwrap_or(true)
    }

    pub fn inlay_show_background(&self) -> bool {
        self.0.editor_inlay_show_background.unwrap_or(false)
    }

    pub fn inlay_edit_debounce_ms(&self) -> u64 {
        u64::from(
            self.0
                .editor_inlay_edit_debounce_ms
                .unwrap_or(700)
                .min(10_000),
        )
    }

    pub fn inlay_scroll_debounce_ms(&self) -> u64 {
        u64::from(
            self.0
                .editor_inlay_scroll_debounce_ms
                .unwrap_or(50)
                .min(2_000),
        )
    }

    pub fn git_gutter(&self) -> bool {
        self.0.editor_git_gutter.unwrap_or(true)
    }

    /// Show conservative intra-line decorations for Git changes. Line-level
    /// gutter markers and hunk actions are controlled independently by
    /// [`Self::git_gutter`].
    pub fn git_word_diff(&self) -> bool {
        self.0.editor_git_word_diff.unwrap_or(true)
    }

    /// `true` when DiffViews should lay out side by side (default), `false`
    /// for the unified single column.
    pub fn diff_view_split(&self) -> bool {
        self.0.editor_diff_view_style.as_deref() != Some("unified")
    }

    /// Editor columns under which a split DiffView falls back to unified
    /// (default 100, 0 disables the fallback).
    pub fn minimum_split_diff_width(&self) -> u32 {
        self.0.editor_minimum_split_diff_width.unwrap_or(100)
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
            .unwrap_or(true)
    }

    /// `true` when `git: Diff` compares with the default branch instead of HEAD.
    pub fn diff_base_is_default_branch(&self) -> bool {
        self.0.editor_diff_base.as_deref() == Some("defaultBranch")
    }

    /// Whether a DiffView folds untracked files when first listing them.
    pub fn diff_collapse_untracked(&self) -> bool {
        self.0.editor_diff_collapse_untracked.unwrap_or(false)
    }

    /// Whether a single-file DiffView starts with the whole file (default).
    pub fn diff_solo_show_full_file(&self) -> bool {
        self.0.editor_diff_solo_show_full_file.unwrap_or(true)
    }

    /// Unchanged lines a DiffView shows around each change (default 2).
    pub fn diff_excerpt_context_lines(&self) -> u32 {
        self.0.editor_diff_excerpt_context_lines.unwrap_or(2)
    }

    /// Lines one DiffView expand click reveals (default 5).
    pub fn diff_expand_excerpt_lines(&self) -> u32 {
        self.0.editor_diff_expand_excerpt_lines.unwrap_or(5).max(1)
    }

    pub fn git_blame_status(&self) -> bool {
        self.0.editor_git_blame_status.unwrap_or(false)
    }

    pub fn completion(&self) -> bool {
        self.0.editor_completion.unwrap_or(true)
    }

    pub fn hover(&self) -> bool {
        self.0.editor_hover.unwrap_or(true)
    }

    pub fn format_on_save(&self) -> bool {
        self.0.editor_format_on_save.unwrap_or(false)
    }

    pub fn auto_save(&self) -> bool {
        self.0.editor_auto_save.unwrap_or(false)
    }

    pub fn auto_save_delay_ms(&self) -> u64 {
        u64::from(
            self.0
                .editor_auto_save_delay
                .unwrap_or(1_000)
                .clamp(250, 60_000),
        )
    }

    pub fn trim_trailing_whitespace(&self) -> bool {
        self.0.editor_trim_trailing_whitespace.unwrap_or(false)
    }

    pub fn insert_final_newline(&self) -> bool {
        self.0.editor_insert_final_newline.unwrap_or(false)
    }

    pub fn show_cursor_position(&self) -> bool {
        self.0.editor_show_cursor_position.unwrap_or(true)
    }

    pub fn show_selection_stats(&self) -> bool {
        self.0.editor_show_selection_stats.unwrap_or(false)
    }

    pub fn show_outline(&self) -> bool {
        self.0.editor_show_outline.unwrap_or(false)
    }

    pub fn selections_menu(&self) -> bool {
        self.0.editor_selections_menu.unwrap_or(true)
    }

    pub fn toolbar_breadcrumbs(&self) -> bool {
        self.0.editor_toolbar_breadcrumbs.unwrap_or(true)
    }

    pub fn toolbar_quick_actions(&self) -> bool {
        self.0.editor_toolbar_quick_actions.unwrap_or(true)
    }

    pub fn toolbar_code_actions(&self) -> bool {
        self.0.editor_toolbar_code_actions.unwrap_or(false)
    }

    pub fn autocomplete_debounce_ms(&self) -> u32 {
        self.0
            .editor_autocomplete_debounce_ms
            .unwrap_or(350)
            .clamp(50, 2_000)
    }

    pub fn max_file_size_mb(&self) -> u32 {
        self.0.editor_max_file_size_mb.unwrap_or(10).max(1)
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

    // ── Command palette ─────────────────────────────────────────────────
    pub fn command_palette_search_mode(&self) -> PaletteSearchMode {
        self.0
            .command_palette_search_mode
            .unwrap_or(PaletteSearchMode::Smart)
    }

    pub fn command_palette_personalize_search(&self) -> bool {
        self.0.command_palette_personalize_search.unwrap_or(true)
    }

    pub fn command_palette_history_size(&self) -> u32 {
        self.0.command_palette_history_size.unwrap_or(5)
    }

    pub fn command_palette_opacity(&self) -> u32 {
        self.0.command_palette_opacity.unwrap_or(95)
    }

    /// Palette size modifier in percent (50..=200).
    pub fn command_palette_size(&self) -> u32 {
        self.0.command_palette_size.unwrap_or(100)
    }

    pub fn command_palette_position(&self) -> &str {
        self.0.command_palette_position.as_deref().unwrap_or("top")
    }

    pub fn command_palette_show_recent(&self) -> bool {
        self.0.command_palette_show_recent.unwrap_or(true)
    }

    pub fn command_palette_close_on_overlay_click(&self) -> bool {
        self.0
            .command_palette_close_on_overlay_click
            .unwrap_or(true)
    }

    pub fn command_palette_wrap_around(&self) -> bool {
        self.0.command_palette_wrap_around.unwrap_or(true)
    }

    pub fn command_palette_group_sections(&self) -> bool {
        self.0.command_palette_group_sections.unwrap_or(false)
    }

    pub fn show_nav_history_buttons(&self) -> bool {
        self.0.show_nav_history_buttons.unwrap_or(false)
    }

    pub fn show_tab_bar_buttons(&self) -> bool {
        self.0.show_tab_bar_buttons.unwrap_or(true)
    }

    pub fn show_editor_tab_git_status(&self) -> bool {
        self.0.show_editor_tab_git_status.unwrap_or(true)
    }

    pub fn show_editor_tab_diagnostics(&self) -> bool {
        self.0.show_editor_tab_diagnostics.unwrap_or(false)
    }

    /// Pointing at a pane focuses it.
    pub fn focus_follows_mouse(&self) -> bool {
        self.0.focus_follows_mouse.unwrap_or(false)
    }

    /// List the continuations of a pending key chord.
    pub fn show_key_sequence_hints(&self) -> bool {
        self.0.show_key_sequence_hints.unwrap_or(true)
    }

    /// Equalise pane sizes when a pane opens or closes.
    pub fn autobalance_splits(&self) -> bool {
        self.0.autobalance_splits.unwrap_or(false)
    }

    /// Block the first quit attempt while a terminal/SSH shell is running.
    pub fn confirm_quit_with_active_sessions(&self) -> bool {
        self.0.confirm_quit_with_active_sessions.unwrap_or(true)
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
        self.0.ssh_connect_timeout_secs.unwrap_or(20)
    }

    /// Fallback keep-alive ping interval, in seconds, for hosts that don't
    /// set their own.
    pub fn keepalive_interval_secs(&self) -> u64 {
        self.0.ssh_keepalive_interval_secs.unwrap_or(25)
    }

    /// Fallback missed-ping tolerance for hosts that don't set their own.
    pub fn keepalive_max_failures(&self) -> u32 {
        self.0.ssh_keepalive_max_failures.unwrap_or(3)
    }

    pub fn forwards_default_listen_host(&self) -> String {
        self.0
            .forwards_default_listen_host
            .clone()
            .unwrap_or_else(|| "127.0.0.1".into())
    }

    pub fn forwards_auto_reconnect(&self) -> bool {
        self.0.forwards_auto_reconnect.unwrap_or(true)
    }

    pub fn forwards_confirm_public_bind(&self) -> bool {
        self.0.forwards_confirm_public_bind.unwrap_or(true)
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
        self.0.scm_file_tree.unwrap_or(false)
    }
}

impl ExplorerSettings {
    pub fn content(&self) -> &FileManagerContent {
        &self.0
    }

    pub fn show_hidden_by_default(&self) -> bool {
        self.0.explorer_show_hidden_by_default.unwrap_or(false)
    }

    pub fn indent_guides(&self) -> bool {
        self.0.explorer_indent_guides.unwrap_or(true)
    }

    pub fn sticky_ancestors(&self) -> bool {
        self.0.explorer_sticky_ancestors.unwrap_or(true)
    }

    pub fn auto_reveal_active_file(&self) -> bool {
        self.0.explorer_auto_reveal_active_file.unwrap_or(false)
    }

    pub fn fold_single_child_dirs(&self) -> bool {
        self.0.explorer_fold_single_child_dirs.unwrap_or(false)
    }

    pub fn git_decorations(&self) -> bool {
        self.0.explorer_git_decorations.unwrap_or(true)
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
        self.0.sftp_show_hidden_files.unwrap_or(false)
    }

    pub fn show_up_folder(&self) -> bool {
        self.0.sftp_show_up_folder.unwrap_or(true)
    }

    pub fn zebra_striping(&self) -> bool {
        self.0.sftp_zebra_striping.unwrap_or(true)
    }

    pub fn relative_times(&self) -> bool {
        self.0.sftp_relative_times.unwrap_or(true)
    }

    /// Visible metadata columns, in display order. De-duplicated; falls back
    /// to the canonical default when the setting is absent.
    pub fn columns(&self) -> Vec<SftpColumn> {
        let raw = self
            .0
            .sftp_columns
            .clone()
            .unwrap_or_else(default_sftp_columns);
        let mut seen = Vec::with_capacity(raw.len());
        for col in raw {
            if !seen.contains(&col) {
                seen.push(col);
            }
        }
        seen
    }

    /// Local-pane fraction of the draggable split between the local and
    /// remote SFTP panes. `0.5` (50/50) when never dragged.
    pub fn split_ratio(&self) -> f32 {
        self.0.sftp_split_ratio.unwrap_or(0.5).clamp(0.2, 0.8)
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
mod tests {
    use super::*;

    #[test]
    fn theme_settings_reads_appearance_area_with_defaults_fallback() {
        let mut content = SettingsContent::default();
        content.appearance.app_theme = Some("custom".to_string());
        let settings = ThemeSettings::from_settings(&content);
        assert_eq!(settings.app_theme(), "custom");
        // Untouched leaves resolve to their documented defaults.
        assert_eq!(settings.animations(), Animations::System);
        assert_eq!(settings.pane_layout(), PaneLayout::Comfortable);
    }

    #[test]
    fn legacy_reduce_motion_true_resolves_to_animations_off() {
        let mut content = SettingsContent::default();
        content.appearance.reduce_motion = Some(true);
        let settings = ThemeSettings::from_settings(&content);
        assert_eq!(settings.animations(), Animations::Off);

        // An explicit level wins over the legacy boolean.
        content.appearance.animations = Some(Animations::Reduced);
        let settings = ThemeSettings::from_settings(&content);
        assert_eq!(settings.animations(), Animations::Reduced);

        // `false` never forces a level.
        let mut content = SettingsContent::default();
        content.appearance.reduce_motion = Some(false);
        let settings = ThemeSettings::from_settings(&content);
        assert_eq!(settings.animations(), Animations::System);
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
    fn agent_alerts_default_migrate_and_bound() {
        use AgentAlertStatus::{Done, NeedsInput};
        let read = |json: &str| {
            let content = SettingsContent {
                terminal: serde_json::from_str(json).unwrap(),
                ..Default::default()
            };
            TerminalSettings::from_settings(&content)
        };
        let channels = |tab_badge, notification, dock_badge, sound| AgentAlertChannels {
            tab_badge,
            notification,
            dock_badge,
            sound,
        };
        let defaults = read("{}");
        assert_eq!(
            defaults.agent_alerts(NeedsInput),
            channels(true, false, false, false)
        );
        assert_eq!(
            defaults.agent_alerts(Done),
            channels(true, true, false, false)
        );
        assert_eq!(defaults.agent_alert_volume(), 0.5);

        let legacy = read(r#"{"agentIntegrationNotify":false}"#);
        assert!(!legacy.agent_alerts(Done).notification);
        let explicit = read(
            r#"{"agentIntegrationNotify":false,"agentStatusAlerts":{"done":{"notification":true,"sound":true}}}"#,
        );
        assert_eq!(
            explicit.agent_alerts(Done),
            channels(true, true, false, true)
        );
        assert_eq!(
            explicit.agent_alerts(NeedsInput),
            channels(true, false, false, false)
        );

        assert_eq!(
            read(r#"{"agentAlertVolume":7.0}"#).agent_alert_volume(),
            1.0
        );
        assert_eq!(
            read(r#"{"agentAlertVolume":-1.0}"#).agent_alert_volume(),
            0.0
        );
    }

    #[test]
    fn terminal_padding_and_minimum_contrast_are_defaulted_and_bounded() {
        let defaults = TerminalSettings::from_settings(&SettingsContent::default());
        assert_eq!((defaults.padding_x(), defaults.padding_y()), (-1, -1));
        assert_eq!(defaults.minimum_contrast(), 1.0);

        let read = |padding: i32, contrast: f32| {
            let mut content = SettingsContent::default();
            content.terminal.terminal_padding_x = Some(padding);
            content.terminal.terminal_padding_y = Some(padding);
            content.terminal.terminal_minimum_contrast = Some(contrast);
            let s = TerminalSettings::from_settings(&content);
            (s.padding_x(), s.padding_y(), s.minimum_contrast())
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
        assert!(defaults.notifications());
        assert!(defaults.font_fallbacks().is_empty());

        let mut content = SettingsContent::default();
        content.terminal.terminal_cursor_force_style = Some(true);
        content.terminal.terminal_notifications = Some(false);
        content.terminal.terminal_font_fallbacks = Some(vec![
            " Symbols Nerd Font ".into(),
            String::new(),
            "Menlo".into(),
            "Symbols Nerd Font".into(),
        ]);
        let settings = TerminalSettings::from_settings(&content);
        assert!(settings.cursor_force_style());
        assert!(!settings.notifications());
        assert_eq!(
            settings.font_fallbacks(),
            ["Symbols Nerd Font", "Menlo"],
            "blank and repeated names are dropped, order is kept"
        );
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
        assert_eq!(base.word_separator(), DEFAULT_WORD_SEPARATOR);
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
    fn terminal_session_host_accessors_default_and_override() {
        let base = TerminalSettings::from_settings(&SettingsContent::default());
        assert_eq!(base.session_host(), SessionHostMode::App);
        assert_eq!(base.resume_on_restore(), ResumeOnRestore::Ask);
        assert_eq!(base.orphan_sessions(), OrphanSessions::Ask);
        assert!(base.resume_commands().is_empty());
        assert_eq!(base.detached_scrollback_lines(), 5_000);

        let mut content = SettingsContent::default();
        content.terminal.session_host = Some(SessionHostMode::Detached);
        content.terminal.resume_commands = Some([("claude".into(), "claude -c".into())].into());
        let s = TerminalSettings::from_settings(&content);
        assert_eq!(s.session_host(), SessionHostMode::Detached);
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
    fn editor_minimap_settings_default_and_legacy_boolean_mapping() {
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
        content.editor.editor_minimap =
            Some(labonair_settings_content::editor::EditorMinimapSetting::Legacy(true));
        let legacy = EditorSettings::from_settings(&content);
        assert_eq!(legacy.minimap_visibility(), EditorMinimapVisibility::Always);
        assert!(legacy.minimap());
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
}
