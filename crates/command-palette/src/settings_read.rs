// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The palette's slice of the layered `SettingsStore`, read directly (there is
//! no host-contract trait for preferences). Each read falls back to the
//! documented default when settings are not installed (isolated tests).

use gpui::App;
use labonair_settings::content::workspace::PaletteSearchMode as ContentSearchMode;
use labonair_settings::{Settings as _, WorkspaceSettings};

use crate::smart_search::PaletteMode;
use labonair_command_palette_core::KeybindDisplay;
use labonair_util::fuzzy::SearchMode;

/// Persisted → matcher mapping.
fn from_content(mode: ContentSearchMode) -> PaletteMode {
    match mode {
        ContentSearchMode::Smart => PaletteMode::Smart,
        ContentSearchMode::StartsWith => PaletteMode::Legacy(SearchMode::StartsWith),
        ContentSearchMode::Fuzzy => PaletteMode::Legacy(SearchMode::Fuzzy),
        ContentSearchMode::Contains => PaletteMode::Legacy(SearchMode::Contains),
    }
}

pub(crate) fn search_mode(cx: &App) -> PaletteMode {
    WorkspaceSettings::try_get(cx)
        .map(|s| from_content(s.command_palette_search_mode()))
        .unwrap_or(PaletteMode::Smart)
}

pub(crate) fn history_size(cx: &App) -> usize {
    WorkspaceSettings::try_get(cx)
        .map(|s| s.command_palette_history_size())
        .unwrap_or(5) as usize
}

pub(crate) fn personalize_search(cx: &App) -> bool {
    WorkspaceSettings::try_get(cx)
        .map(|s| s.command_palette_personalize_search())
        .unwrap_or(true)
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

/// ON/OFF state of a `Toggle: …` row, reported by the command's owner.
pub(crate) fn toggle_state(id: labonair_commands_core::CommandId, cx: &App) -> Option<bool> {
    cx.try_global::<labonair_commands::Commands>()?
        .toggle_state(id, cx)
}

pub(crate) fn wrap_around(cx: &App) -> bool {
    WorkspaceSettings::try_get(cx)
        .map(|s| s.command_palette_wrap_around())
        .unwrap_or(true)
}

pub(crate) fn group_sections(cx: &App) -> bool {
    WorkspaceSettings::try_get(cx)
        .map(|s| s.command_palette_group_sections())
        .unwrap_or(true)
}
