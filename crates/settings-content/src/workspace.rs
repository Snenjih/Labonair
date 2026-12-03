// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! `workspace` area — command-palette preferences.

use serde::{Deserialize, Serialize};

use crate::MergeFrom;

/// Command-palette match strategy.
#[derive(
    Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "camelCase")]
pub enum PaletteSearchMode {
    #[default]
    Smart,
    Contains,
    StartsWith,
    Fuzzy,
}

impl MergeFrom for PaletteSearchMode {
    fn merge_from(&mut self, other: &Self) {
        *self = *other;
    }
}

#[derive(
    Clone, Debug, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema, MergeFrom,
)]
#[serde(default, rename_all = "camelCase")]
pub struct WorkspaceContent {
    // ── Command palette ─────────────────────────────────────────────────
    pub command_palette_search_mode: Option<PaletteSearchMode>,
    pub command_palette_personalize_search: Option<bool>,
    pub command_palette_show_recent: Option<bool>,
    pub command_palette_opacity: Option<u32>,
    /// `"top"` | `"high"` | `"center"`.
    pub command_palette_position: Option<String>,
    /// Palette size modifier in percent, 50..=200.
    pub command_palette_size: Option<u32>,
    pub command_palette_history_size: Option<u32>,
    pub command_palette_close_on_overlay_click: Option<bool>,
    /// Wrap selection from last to first row (and back) with the arrow keys.
    pub command_palette_wrap_around: Option<bool>,
    /// Show section headings in the palette list; off = one flat list.
    pub command_palette_group_sections: Option<bool>,

    // ── Tab bar ────────────────────────────────────────────────────────
    pub show_nav_history_buttons: Option<bool>,
    pub show_tab_bar_buttons: Option<bool>,
    pub show_editor_tab_git_status: Option<bool>,
    pub show_editor_tab_diagnostics: Option<bool>,

    // ── Panes ──────────────────────────────────────────────────────────
    /// Pointing at a pane focuses it.
    pub focus_follows_mouse: Option<bool>,
    /// Equalise pane sizes when a pane opens or closes, keeping dividers the
    /// user moved.
    pub autobalance_splits: Option<bool>,

    // ── Keymap ─────────────────────────────────────────────────────────
    /// After the first stroke of a key chord, list the possible continuations.
    pub show_key_sequence_hints: Option<bool>,

    // ── Quit confirmation ──────────────────────────────────────────────
    /// Block the first quit attempt (and show a notification) while a
    /// terminal or SSH shell is still running; quitting again within a few
    /// seconds proceeds.
    pub confirm_quit_with_active_sessions: Option<bool>,
}

impl WorkspaceContent {
    pub fn defaults() -> Self {
        Self {
            command_palette_search_mode: Some(PaletteSearchMode::Smart),
            command_palette_personalize_search: Some(true),
            command_palette_show_recent: Some(true),
            command_palette_opacity: Some(95),
            command_palette_position: Some("top".to_string()),
            command_palette_size: Some(100),
            command_palette_history_size: Some(5),
            command_palette_close_on_overlay_click: Some(true),
            command_palette_wrap_around: Some(true),
            command_palette_group_sections: Some(false),
            show_nav_history_buttons: Some(false),
            show_tab_bar_buttons: Some(true),
            show_editor_tab_git_status: Some(true),
            show_editor_tab_diagnostics: Some(false),
            focus_follows_mouse: Some(false),
            autobalance_splits: Some(false),
            show_key_sequence_hints: Some(true),
            confirm_quit_with_active_sessions: Some(true),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smart_search_defaults_and_manual_modes_round_trip() {
        let defaults = serde_json::to_value(WorkspaceContent::defaults()).expect("defaults");
        assert_eq!(defaults["commandPaletteSearchMode"], "smart");
        assert_eq!(defaults["commandPalettePersonalizeSearch"], true);

        for mode in ["contains", "startsWith", "fuzzy", "smart"] {
            let content: WorkspaceContent = serde_json::from_value(serde_json::json!({
                "commandPaletteSearchMode": mode,
                "commandPalettePersonalizeSearch": false
            }))
            .expect("palette search settings");
            let value = serde_json::to_value(content).expect("serialize palette settings");
            assert_eq!(value["commandPaletteSearchMode"], mode);
            assert_eq!(value["commandPalettePersonalizeSearch"], false);
        }
    }

    #[test]
    fn tab_bar_controls_defaults_and_parse_from_settings() {
        let defaults = serde_json::to_value(WorkspaceContent::defaults()).expect("defaults");
        assert_eq!(defaults["showNavHistoryButtons"], false);
        assert_eq!(defaults["showTabBarButtons"], true);
        assert_eq!(defaults["showEditorTabGitStatus"], true);
        assert_eq!(defaults["showEditorTabDiagnostics"], false);

        let parsed: WorkspaceContent = serde_json::from_value(serde_json::json!({
            "showNavHistoryButtons": false,
            "showTabBarButtons": false,
            "showEditorTabGitStatus": false,
            "showEditorTabDiagnostics": true
        }))
        .expect("tab-bar settings");
        assert_eq!(parsed.show_nav_history_buttons, Some(false));
        assert_eq!(parsed.show_tab_bar_buttons, Some(false));
        assert_eq!(parsed.show_editor_tab_git_status, Some(false));
        assert_eq!(parsed.show_editor_tab_diagnostics, Some(true));
    }
}
