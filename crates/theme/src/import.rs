// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The `variants` map theme file format ([`ThemeFile`]), read by
//! [`crate::registry::ThemeRegistry::load_user_themes`], plus the color token
//! table. It never executes anything from a theme file.
//!
//! # JSON schema (compatible with Labonair's existing theme files)
//!
//! ```json
//! {
//!   "name": "My Theme",           // required
//!   "author": "you",              // optional
//!   "author_url": "https://…",    // optional
//!   "version": "1.0.0",           // optional
//!   "description": "…",           // optional
//!   "variants": {                  // required, >=1 "light" and >=1 "dark"
//!     "dark":  { "mode": "dark",  "label": "Dark",  "colors": { "background": "#181818", … } },
//!     "light": { "mode": "light", "label": "Light", "colors": { … } }
//!   }
//! }
//! ```
//!
//! `colors` is a flat map of token name → color string. Recognised color
//! formats: `#rgb` / `#rgba` / `#rrggbb` / `#rrggbbaa`, `rgb(…)` / `rgba(…)`,
//! `oklch(…)`, and `transparent`. Unknown token names and unparseable color
//! values are skipped (the built-in default value for that token is kept) and
//! reported as warnings — a malformed entry never aborts the rest.
//! Any token the file omits keeps its built-in default. The full list of token
//! names is in [`COLOR_TOKENS`].

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use labonair_theme_tokens::Theme;

/// One color scheme inside a [`ThemeFile`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ThemeFileVariant {
    /// `"light"` or `"dark"` — which system appearance this variant is for.
    pub mode: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Token name → color string. See module docs for the format.
    #[serde(default)]
    pub colors: BTreeMap<String, String>,
}

/// A parsed Labonair theme file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ThemeFile {
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub author: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub author_url: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub version: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    pub variants: BTreeMap<String, ThemeFileVariant>,
}

impl ThemeFile {
    /// Parse a theme file from JSON text.
    pub fn from_json(json: &str) -> Result<Self, String> {
        serde_json::from_str(json).map_err(|e| format!("invalid theme JSON: {e}"))
    }

    /// A theme file must carry a name and at least one `light` and one `dark`
    /// variant. Delegates to [`crate::registry::ThemeFamilyContent::validate`]
    /// so both formats share one rule.
    pub fn validate(&self) -> Result<(), String> {
        if let Some(v) = self
            .variants
            .values()
            .find(|v| v.mode != "light" && v.mode != "dark")
        {
            return Err(format!(
                "variant mode {:?} must be \"light\" or \"dark\"",
                v.mode
            ));
        }
        crate::registry::ThemeFamilyContent::from(self)
            .validate()
            .map_err(|e| e.to_string())
    }
}

/// Every color token name a theme file may set.
pub const COLOR_TOKENS: &[&str] = &[
    "background",
    "foreground",
    "card",
    "card_foreground",
    "popover",
    "popover_foreground",
    "primary",
    "primary_foreground",
    "secondary",
    "secondary_foreground",
    "muted",
    "muted_foreground",
    "accent",
    "accent_foreground",
    "destructive",
    "destructive_foreground",
    "border",
    "input",
    "ring",
    "sidebar.background",
    "sidebar.foreground",
    "sidebar.primary",
    "sidebar.primary_foreground",
    "sidebar.accent",
    "sidebar.accent_foreground",
    "sidebar.border",
    "sidebar.ring",
    "toolbar.background",
    "title_bar.background",
    "status_bar.background",
    "border.variant",
    "border.focused",
    "border.selected",
    "border.transparent",
    "border.disabled",
    "border.strong",
    "border.subtle",
    "surface.hover_strong",
    "surface.sunken",
    "canvas.top",
    "canvas.mid",
    "canvas.low",
    "canvas.bottom",
    "canvas.tint",
    "pane.background",
    "pane.background_focused",
    "pane.border",
    "pane.border_focused",
    "tabs.active",
    "state.hover",
    "state.pressed",
    "action",
    "action_foreground",
    "action_hover",
    "action_active",
    "modified",
    "error",
    "warning",
    "info",
    "hint",
    "success",
    "diff_added_background",
    "diff_added_hollow_background",
    "diff_added_hollow_border",
    "diff_added_word",
    "diff_deleted_background",
    "diff_deleted_hollow_background",
    "diff_deleted_hollow_border",
    "diff_deleted_word",
    "cursor",
    "selection",
    "syntax.comment",
    "syntax.keyword",
    "syntax.function",
    "syntax.macro",
    "syntax.type",
    "syntax.constructor",
    "syntax.namespace",
    "syntax.string",
    "syntax.escape",
    "syntax.number",
    "syntax.boolean",
    "syntax.constant",
    "syntax.property",
    "syntax.variable",
    "syntax.parameter",
    "syntax.operator",
    "syntax.punctuation",
    "syntax.tag",
    "syntax.attribute",
    "syntax.label",
    "editor.background",
    "editor.foreground",
    "editor.gutter_background",
    "editor.line_number",
    "editor.active_line_number",
    "editor.active_line",
    "editor.indent_guide",
    "editor.invisible",
    "editor.selection_match",
    "editor.bracket_match",
    "editor.search_match",
    "editor.search_match_active",
    "editor.caret",
    "scrollbar.thumb",
    "scrollbar.thumb_hover",
    "terminal.background",
    "terminal.foreground",
    "terminal.bright_foreground",
    "terminal.dim_foreground",
    "terminal.ansi.black",
    "terminal.ansi.red",
    "terminal.ansi.green",
    "terminal.ansi.yellow",
    "terminal.ansi.blue",
    "terminal.ansi.magenta",
    "terminal.ansi.cyan",
    "terminal.ansi.white",
    "terminal.ansi.bright_black",
    "terminal.ansi.bright_red",
    "terminal.ansi.bright_green",
    "terminal.ansi.bright_yellow",
    "terminal.ansi.bright_blue",
    "terminal.ansi.bright_magenta",
    "terminal.ansi.bright_cyan",
    "terminal.ansi.bright_white",
    "terminal.ansi.dim_black",
    "terminal.ansi.dim_red",
    "terminal.ansi.dim_green",
    "terminal.ansi.dim_yellow",
    "terminal.ansi.dim_blue",
    "terminal.ansi.dim_magenta",
    "terminal.ansi.dim_cyan",
    "terminal.ansi.dim_white",
];

/// Normalize a token key so `-` and `_` are interchangeable in the flat part.
fn norm(key: &str) -> String {
    key.replace('-', "_")
}

/// Apply one color token to `theme`. Returns `false` for an unknown key.
pub(crate) fn set_token(theme: &mut Theme, key: &str, c: gpui::Hsla) -> bool {
    match norm(key).as_str() {
        "background" => theme.core.background = c,
        "foreground" => theme.core.foreground = c,
        "card" => theme.core.card = c,
        "card_foreground" => theme.core.card_foreground = c,
        "popover" => theme.core.popover = c,
        "popover_foreground" => theme.core.popover_foreground = c,
        "primary" => theme.core.primary = c,
        "primary_foreground" => theme.core.primary_foreground = c,
        "secondary" => theme.core.secondary = c,
        "secondary_foreground" => theme.core.secondary_foreground = c,
        "muted" => theme.core.muted = c,
        "muted_foreground" => theme.core.muted_foreground = c,
        "accent" => theme.core.accent = c,
        "accent_foreground" => theme.core.accent_foreground = c,
        "destructive" => theme.core.destructive = c,
        "destructive_foreground" => theme.core.destructive_foreground = c,
        "border" => theme.core.border = c,
        "input" => theme.core.input = c,
        "ring" => theme.core.ring = c,
        "chart_1" => theme.core.charts[0] = c,
        "chart_2" => theme.core.charts[1] = c,
        "chart_3" => theme.core.charts[2] = c,
        "chart_4" => theme.core.charts[3] = c,
        "chart_5" => theme.core.charts[4] = c,
        "sidebar" | "sidebar.background" => theme.sidebar.background = c,
        "sidebar.foreground" => theme.sidebar.foreground = c,
        "sidebar.primary" => theme.sidebar.primary = c,
        "sidebar.primary_foreground" => theme.sidebar.primary_foreground = c,
        "sidebar.accent" => theme.sidebar.accent = c,
        "sidebar.accent_foreground" => theme.sidebar.accent_foreground = c,
        "sidebar.border" => theme.sidebar.border = c,
        "sidebar.ring" => theme.sidebar.ring = c,
        "toolbar.background" => theme.surface.toolbar = c,
        "title_bar.background" => theme.surface.title_bar = c,
        "status_bar.background" => theme.surface.status_bar = c,
        "border.variant" => theme.border.variant = c,
        "border.focused" => theme.border.focused = c,
        "border.selected" => theme.border.selected = c,
        "border.transparent" => theme.border.transparent = c,
        "border.disabled" => theme.border.disabled = c,
        "border.strong" => theme.border.strong = c,
        "border.subtle" => theme.border.subtle = c,
        "surface.hover_strong" => theme.surface.hover_strong = c,
        "surface.sunken" => theme.surface.sunken = c,
        "canvas.top" => theme.float.canvas_top = c,
        "canvas.mid" => theme.float.canvas_mid = c,
        "canvas.low" => theme.float.canvas_low = c,
        "canvas.bottom" => theme.float.canvas_bottom = c,
        "canvas.tint" => theme.float.canvas_tint = c,
        "pane.background" => theme.float.pane = c,
        "pane.background_focused" => theme.float.pane_focused = c,
        "pane.border" => theme.float.pane_border = c,
        "pane.border_focused" => theme.float.pane_border_focused = c,
        "tabs.active" => theme.float.tab_active = c,
        "state.hover" => theme.float.hover = c,
        "state.pressed" => theme.float.pressed = c,
        "action" => theme.surface.action = c,
        "action_foreground" => theme.surface.action_foreground = c,
        "action_hover" => theme.surface.action_hover = c,
        "action_active" => theme.surface.action_active = c,
        "modified" => theme.status.modified = c,
        "error" => theme.status.error = c,
        "warning" => theme.status.warning = c,
        "info" => theme.status.info = c,
        "hint" => theme.status.hint = c,
        "success" => theme.status.success = c,
        "diff_added_background" => theme.diff.added_background = Some(c),
        "diff_added_hollow_background" => theme.diff.added_hollow_background = Some(c),
        "diff_added_hollow_border" => theme.diff.added_hollow_border = Some(c),
        "diff_added_word" => theme.diff.added_word = Some(c),
        "diff_deleted_background" => theme.diff.deleted_background = Some(c),
        "diff_deleted_hollow_background" => theme.diff.deleted_hollow_background = Some(c),
        "diff_deleted_hollow_border" => theme.diff.deleted_hollow_border = Some(c),
        "diff_deleted_word" => theme.diff.deleted_word = Some(c),
        "cursor" => {
            theme.interaction.cursor = c;
            theme.terminal.cursor = c;
        }
        "selection" => {
            theme.interaction.selection = c;
            theme.terminal.selection = c;
        }
        "terminal.background" | "terminal.ansi.background" => theme.terminal.background = c,
        "terminal.foreground" => theme.terminal.foreground = c,
        "terminal.bright_foreground" => theme.terminal.bright_foreground = c,
        "terminal.dim_foreground" => theme.terminal.dim_foreground = c,
        "terminal.ansi.black" | "terminal_black" => theme.terminal.normal.black = c,
        "terminal.ansi.red" | "terminal_red" => theme.terminal.normal.red = c,
        "terminal.ansi.green" | "terminal_green" => theme.terminal.normal.green = c,
        "terminal.ansi.yellow" | "terminal_yellow" => theme.terminal.normal.yellow = c,
        "terminal.ansi.blue" | "terminal_blue" => theme.terminal.normal.blue = c,
        "terminal.ansi.magenta" | "terminal_magenta" => theme.terminal.normal.magenta = c,
        "terminal.ansi.cyan" | "terminal_cyan" => theme.terminal.normal.cyan = c,
        "terminal.ansi.white" | "terminal_white" => theme.terminal.normal.white = c,
        "terminal.ansi.bright_black" => theme.terminal.bright.black = c,
        "terminal.ansi.bright_red" => theme.terminal.bright.red = c,
        "terminal.ansi.bright_green" => theme.terminal.bright.green = c,
        "terminal.ansi.bright_yellow" => theme.terminal.bright.yellow = c,
        "terminal.ansi.bright_blue" => theme.terminal.bright.blue = c,
        "terminal.ansi.bright_magenta" => theme.terminal.bright.magenta = c,
        "terminal.ansi.bright_cyan" => theme.terminal.bright.cyan = c,
        "terminal.ansi.bright_white" => theme.terminal.bright.white = c,
        "terminal.ansi.dim_black" => theme.terminal.dim.black = c,
        "terminal.ansi.dim_red" => theme.terminal.dim.red = c,
        "terminal.ansi.dim_green" => theme.terminal.dim.green = c,
        "terminal.ansi.dim_yellow" => theme.terminal.dim.yellow = c,
        "terminal.ansi.dim_blue" => theme.terminal.dim.blue = c,
        "terminal.ansi.dim_magenta" => theme.terminal.dim.magenta = c,
        "terminal.ansi.dim_cyan" => theme.terminal.dim.cyan = c,
        "terminal.ansi.dim_white" => theme.terminal.dim.white = c,
        "syntax.comment" => theme.syntax.comment = Some(c),
        "syntax.keyword" => theme.syntax.keyword = Some(c),
        "syntax.function" => theme.syntax.function = Some(c),
        "syntax.macro" => theme.syntax.macro_ = Some(c),
        "syntax.type" => theme.syntax.type_ = Some(c),
        "syntax.constructor" => theme.syntax.constructor = Some(c),
        "syntax.namespace" => theme.syntax.namespace = Some(c),
        "syntax.string" => theme.syntax.string = Some(c),
        "syntax.escape" => theme.syntax.escape = Some(c),
        "syntax.number" => theme.syntax.number = Some(c),
        "syntax.boolean" => theme.syntax.boolean = Some(c),
        "syntax.constant" => theme.syntax.constant = Some(c),
        "syntax.property" => theme.syntax.property = Some(c),
        "syntax.variable" => theme.syntax.variable = Some(c),
        "syntax.parameter" => theme.syntax.parameter = Some(c),
        "syntax.operator" => theme.syntax.operator = Some(c),
        "syntax.punctuation" => theme.syntax.punctuation = Some(c),
        "syntax.tag" => theme.syntax.tag = Some(c),
        "syntax.attribute" => theme.syntax.attribute = Some(c),
        "syntax.label" => theme.syntax.label = Some(c),
        "editor.background" => theme.editor.background = Some(c),
        "editor.foreground" => theme.editor.foreground = Some(c),
        "editor.gutter_background" => theme.editor.gutter_background = Some(c),
        "editor.line_number" => theme.editor.line_number = Some(c),
        "editor.active_line_number" => theme.editor.active_line_number = Some(c),
        "editor.active_line" => theme.editor.active_line = Some(c),
        "editor.indent_guide" => theme.editor.indent_guide = Some(c),
        "editor.invisible" => theme.editor.invisible = Some(c),
        "editor.selection_match" => theme.editor.selection_match = Some(c),
        "editor.bracket_match" => theme.editor.bracket_match = Some(c),
        "editor.search_match" => theme.editor.search_match = Some(c),
        "editor.search_match_active" => theme.editor.search_match_active = Some(c),
        "editor.caret" => theme.editor.caret = Some(c),
        "scrollbar.thumb" => theme.scrollbar.thumb = Some(c),
        "scrollbar.thumb_hover" => theme.scrollbar.thumb_hover = Some(c),
        _ => return false,
    }
    true
}

/// Read one color token back out — inverse of [`set_token`], used by export.
/// Only the canonical keys in [`COLOR_TOKENS`] are passed here.
pub(crate) fn get_token(theme: &Theme, key: &str) -> gpui::Hsla {
    match key {
        "background" => theme.core.background,
        "foreground" => theme.core.foreground,
        "card" => theme.core.card,
        "card_foreground" => theme.core.card_foreground,
        "popover" => theme.core.popover,
        "popover_foreground" => theme.core.popover_foreground,
        "primary" => theme.core.primary,
        "primary_foreground" => theme.core.primary_foreground,
        "secondary" => theme.core.secondary,
        "secondary_foreground" => theme.core.secondary_foreground,
        "muted" => theme.core.muted,
        "muted_foreground" => theme.core.muted_foreground,
        "accent" => theme.core.accent,
        "accent_foreground" => theme.core.accent_foreground,
        "destructive" => theme.core.destructive,
        "destructive_foreground" => theme.core.destructive_foreground,
        "border" => theme.core.border,
        "input" => theme.core.input,
        "ring" => theme.core.ring,
        "sidebar.background" => theme.sidebar.background,
        "sidebar.foreground" => theme.sidebar.foreground,
        "sidebar.primary" => theme.sidebar.primary,
        "sidebar.primary_foreground" => theme.sidebar.primary_foreground,
        "sidebar.accent" => theme.sidebar.accent,
        "sidebar.accent_foreground" => theme.sidebar.accent_foreground,
        "sidebar.border" => theme.sidebar.border,
        "sidebar.ring" => theme.sidebar.ring,
        "toolbar.background" => theme.surface.toolbar,
        "title_bar.background" => theme.surface.title_bar,
        "status_bar.background" => theme.surface.status_bar,
        "border.variant" => theme.border.variant,
        "border.focused" => theme.border.focused,
        "border.selected" => theme.border.selected,
        "border.transparent" => theme.border.transparent,
        "border.disabled" => theme.border.disabled,
        "border.strong" => theme.border.strong,
        "border.subtle" => theme.border.subtle,
        "surface.hover_strong" => theme.surface.hover_strong,
        "surface.sunken" => theme.surface.sunken,
        "canvas.top" => theme.float.canvas_top,
        "canvas.mid" => theme.float.canvas_mid,
        "canvas.low" => theme.float.canvas_low,
        "canvas.bottom" => theme.float.canvas_bottom,
        "canvas.tint" => theme.float.canvas_tint,
        "pane.background" => theme.float.pane,
        "pane.background_focused" => theme.float.pane_focused,
        "pane.border" => theme.float.pane_border,
        "pane.border_focused" => theme.float.pane_border_focused,
        "tabs.active" => theme.float.tab_active,
        "state.hover" => theme.float.hover,
        "state.pressed" => theme.float.pressed,
        "action" => theme.surface.action,
        "action_foreground" => theme.surface.action_foreground,
        "action_hover" => theme.surface.action_hover,
        "action_active" => theme.surface.action_active,
        "modified" => theme.status.modified,
        "error" => theme.status.error,
        "warning" => theme.status.warning,
        "info" => theme.status.info,
        "hint" => theme.status.hint,
        "success" => theme.status.success,
        "diff_added_background" => {
            theme
                .diff
                .resolve(&theme.status, theme.is_dark)
                .0
                .background
        }
        "diff_added_hollow_background" => {
            theme
                .diff
                .resolve(&theme.status, theme.is_dark)
                .0
                .hollow_background
        }
        "diff_added_hollow_border" => {
            theme
                .diff
                .resolve(&theme.status, theme.is_dark)
                .0
                .hollow_border
        }
        "diff_added_word" => theme.diff.resolve(&theme.status, theme.is_dark).0.word,
        "diff_deleted_background" => {
            theme
                .diff
                .resolve(&theme.status, theme.is_dark)
                .1
                .background
        }
        "diff_deleted_hollow_background" => {
            theme
                .diff
                .resolve(&theme.status, theme.is_dark)
                .1
                .hollow_background
        }
        "diff_deleted_hollow_border" => {
            theme
                .diff
                .resolve(&theme.status, theme.is_dark)
                .1
                .hollow_border
        }
        "diff_deleted_word" => theme.diff.resolve(&theme.status, theme.is_dark).1.word,
        "syntax.comment" => theme.syntax_palette().comment,
        "syntax.keyword" => theme.syntax_palette().keyword,
        "syntax.function" => theme.syntax_palette().function,
        "syntax.macro" => theme.syntax_palette().macro_,
        "syntax.type" => theme.syntax_palette().type_,
        "syntax.constructor" => theme.syntax_palette().constructor,
        "syntax.namespace" => theme.syntax_palette().namespace,
        "syntax.string" => theme.syntax_palette().string,
        "syntax.escape" => theme.syntax_palette().escape,
        "syntax.number" => theme.syntax_palette().number,
        "syntax.boolean" => theme.syntax_palette().boolean,
        "syntax.constant" => theme.syntax_palette().constant,
        "syntax.property" => theme.syntax_palette().property,
        "syntax.variable" => theme.syntax_palette().variable,
        "syntax.parameter" => theme.syntax_palette().parameter,
        "syntax.operator" => theme.syntax_palette().operator,
        "syntax.punctuation" => theme.syntax_palette().punctuation,
        "syntax.tag" => theme.syntax_palette().tag,
        "syntax.attribute" => theme.syntax_palette().attribute,
        "syntax.label" => theme.syntax_palette().label,
        "editor.background" => theme.editor_surface().background,
        "editor.foreground" => theme.editor_surface().foreground,
        "editor.gutter_background" => theme.editor_surface().gutter_background,
        "editor.line_number" => theme.editor_surface().line_number,
        "editor.active_line_number" => theme.editor_surface().active_line_number,
        "editor.active_line" => theme.editor_surface().active_line,
        "editor.indent_guide" => theme.editor_surface().indent_guide,
        "editor.invisible" => theme.editor_surface().invisible,
        "editor.selection_match" => theme.editor_surface().selection_match,
        "editor.bracket_match" => theme.editor_surface().bracket_match,
        "editor.search_match" => theme.editor_surface().search_match,
        "editor.search_match_active" => theme.editor_surface().search_match_active,
        "editor.caret" => theme.editor_surface().caret,
        "scrollbar.thumb" => theme.scrollbar_palette().thumb,
        "scrollbar.thumb_hover" => theme.scrollbar_palette().thumb_hover,
        "cursor" => theme.interaction.cursor,
        "selection" => theme.interaction.selection,
        "terminal.background" => theme.terminal.background,
        "terminal.foreground" => theme.terminal.foreground,
        "terminal.bright_foreground" => theme.terminal.bright_foreground,
        "terminal.dim_foreground" => theme.terminal.dim_foreground,
        "terminal.ansi.black" => theme.terminal.normal.black,
        "terminal.ansi.red" => theme.terminal.normal.red,
        "terminal.ansi.green" => theme.terminal.normal.green,
        "terminal.ansi.yellow" => theme.terminal.normal.yellow,
        "terminal.ansi.blue" => theme.terminal.normal.blue,
        "terminal.ansi.magenta" => theme.terminal.normal.magenta,
        "terminal.ansi.cyan" => theme.terminal.normal.cyan,
        "terminal.ansi.white" => theme.terminal.normal.white,
        "terminal.ansi.bright_black" => theme.terminal.bright.black,
        "terminal.ansi.bright_red" => theme.terminal.bright.red,
        "terminal.ansi.bright_green" => theme.terminal.bright.green,
        "terminal.ansi.bright_yellow" => theme.terminal.bright.yellow,
        "terminal.ansi.bright_blue" => theme.terminal.bright.blue,
        "terminal.ansi.bright_magenta" => theme.terminal.bright.magenta,
        "terminal.ansi.bright_cyan" => theme.terminal.bright.cyan,
        "terminal.ansi.bright_white" => theme.terminal.bright.white,
        "terminal.ansi.dim_black" => theme.terminal.dim.black,
        "terminal.ansi.dim_red" => theme.terminal.dim.red,
        "terminal.ansi.dim_green" => theme.terminal.dim.green,
        "terminal.ansi.dim_yellow" => theme.terminal.dim.yellow,
        "terminal.ansi.dim_blue" => theme.terminal.dim.blue,
        "terminal.ansi.dim_magenta" => theme.terminal.dim.magenta,
        "terminal.ansi.dim_cyan" => theme.terminal.dim.cyan,
        "terminal.ansi.dim_white" => theme.terminal.dim.white,
        other => unreachable!("get_token called with non-canonical key {other:?}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diff_tokens_override_the_derived_hunk_colors() {
        let mut theme = Theme::dark();
        theme.diff = Default::default();
        let derived = get_token(&theme, "diff_added_background");
        // Unset: follows the status color.
        let other_success = labonair_theme_tokens::parse_color("#ff0000").unwrap();
        assert!(set_token(&mut theme, "success", other_success));
        assert_ne!(get_token(&theme, "diff_added_background"), derived);
        // Set: the override wins, whatever the status color is.
        let pinned = labonair_theme_tokens::parse_color("#00ff0080").unwrap();
        assert!(set_token(&mut theme, "diff_added_background", pinned));
        assert_eq!(get_token(&theme, "diff_added_background"), pinned);
        assert!(COLOR_TOKENS.contains(&"diff_deleted_hollow_border"));
    }

    #[test]
    fn validate_rejects_missing_mode_or_name() {
        let only_dark = r#"{ "name": "X", "variants": { "d": { "mode": "dark", "colors": {} } } }"#;
        assert!(ThemeFile::from_json(only_dark).unwrap().validate().is_err());

        let no_name = r#"{ "name": "  ", "variants": {
            "d": { "mode": "dark", "colors": {} }, "l": { "mode": "light", "colors": {} } } }"#;
        assert!(ThemeFile::from_json(no_name).unwrap().validate().is_err());
    }

    #[test]
    fn validate_matches_the_family_rule_and_rejects_unknown_modes() {
        let only_light =
            r#"{ "name": "X", "variants": { "l": { "mode": "light", "colors": {} } } }"#;
        let err = ThemeFile::from_json(only_light)
            .unwrap()
            .validate()
            .unwrap_err();
        assert!(err.contains("dark"), "{err}");

        let sepia = r#"{ "name": "X", "variants": {
            "d": { "mode": "dark", "colors": {} }, "l": { "mode": "sepia", "colors": {} } } }"#;
        assert!(ThemeFile::from_json(sepia).unwrap().validate().is_err());
    }

    #[test]
    fn every_canonical_token_is_settable() {
        // COLOR_TOKENS must round-trip through set_token too (get/set parity).
        let mut theme = Theme::light();
        for &token in COLOR_TOKENS {
            assert!(
                set_token(&mut theme, token, gpui::Hsla::default()),
                "{token}"
            );
        }
    }
}
