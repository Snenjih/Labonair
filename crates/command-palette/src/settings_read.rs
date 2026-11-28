// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The palette's slice of the layered `SettingsStore`, read directly (there is
//! no host-contract trait for preferences). Each read falls back to the
//! documented default when settings are not installed (isolated tests).

use gpui::App;
use labonair_settings::content::workspace::PaletteSearchMode as ContentSearchMode;
use labonair_settings::{Settings as _, WorkspaceSettings};

use crate::fuzzy::SearchMode;
use crate::KeybindDisplay;

/// Persisted ↔ matcher mapping; the single place the two enums meet.
fn to_content(mode: SearchMode) -> ContentSearchMode {
    match mode {
        SearchMode::Contains => ContentSearchMode::Contains,
        SearchMode::StartsWith => ContentSearchMode::StartsWith,
        SearchMode::Fuzzy => ContentSearchMode::Fuzzy,
    }
}

fn from_content(mode: ContentSearchMode) -> SearchMode {
    match mode {
        ContentSearchMode::StartsWith => SearchMode::StartsWith,
        ContentSearchMode::Fuzzy => SearchMode::Fuzzy,
        _ => SearchMode::Contains,
    }
}

pub(crate) fn search_mode(cx: &App) -> SearchMode {
    WorkspaceSettings::try_get(cx)
        .map(|s| from_content(s.command_palette_search_mode()))
        .unwrap_or(SearchMode::Contains)
}

pub(crate) fn set_search_mode(mode: SearchMode, cx: &mut App) {
    if !cx.has_global::<labonair_settings::SettingsStore>() {
        return;
    }
    let mapped = to_content(mode);
    let _ = cx
        .global_mut::<labonair_settings::SettingsStore>()
        .update_user_settings(move |c| c.workspace.command_palette_search_mode = Some(mapped));
}

pub(crate) fn history_size(cx: &App) -> usize {
    WorkspaceSettings::try_get(cx)
        .map(|s| s.command_palette_history_size())
        .unwrap_or(5)
        .max(1) as usize
}

/// Card opacity, `0.35..=1.0`.
pub(crate) fn opacity(cx: &App) -> f32 {
    let percent = WorkspaceSettings::try_get(cx)
        .map(|s| s.command_palette_opacity())
        .unwrap_or(95);
    (percent as f32 / 100.0).clamp(0.35, 1.0)
}

/// Size modifier (`0.5..=2.0`) applied to the whole palette.
pub(crate) fn scale(cx: &App) -> f32 {
    WorkspaceSettings::try_get(cx)
        .map(|s| s.command_palette_size())
        .unwrap_or(100)
        .clamp(50, 200) as f32
        / 100.0
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Position {
    Top,
    High,
    Center,
}

pub(crate) fn position(cx: &App) -> Position {
    match WorkspaceSettings::try_get(cx)
        .map(|s| s.command_palette_position().to_string())
        .as_deref()
    {
        Some("center") => Position::Center,
        Some("high") => Position::High,
        _ => Position::Top,
    }
}

pub(crate) fn show_recent(cx: &App) -> bool {
    WorkspaceSettings::try_get(cx)
        .map(|s| s.command_palette_show_recent())
        .unwrap_or(true)
}

pub(crate) fn close_on_overlay_click(cx: &App) -> bool {
    WorkspaceSettings::try_get(cx)
        .map(|s| s.command_palette_close_on_overlay_click())
        .unwrap_or(true)
}

pub(crate) fn keybind_display(cx: &App) -> KeybindDisplay {
    cx.try_global::<KeybindDisplay>()
        .cloned()
        .unwrap_or_default()
}

/// ON/OFF state of a `Toggle: …` row, owned by the settings toggle table.
pub(crate) fn toggle_state(id: labonair_command_palette_core::CommandId, cx: &App) -> Option<bool> {
    labonair_settings::command_provider::bool_toggle_state(id, cx)
}
