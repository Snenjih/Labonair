// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Theme-token access for the ui-kit primitives.
//!
//! The [`UiTheme`] / [`ActiveThemeExt`] contracts moved to the foundation-level
//! `labonair-theme-tokens` crate in R08-008 (so ui-kit no longer depends on the
//! Themes *feature* crate). `labonair-theme` implements `UiTheme` for its
//! runtime `ThemeStore`. This module just re-exports the contracts so existing
//! `labonair_ui_kit::{UiTheme, ActiveThemeExt}` call sites keep working.

pub use labonair_theme_tokens::{ActiveThemeExt, UiTheme};

use gpui::{div, px, relative, App, Div, Font, Styled};
use labonair_theme_tokens::{FontRole, GlobalActiveTheme, MONO_FONT_FAMILY};

use gpui::Pixels;

/// The root element of a window: carries the UI font, size and line height of
/// the active typography (ADR 0017), which every descendant inherits. Every
/// window root (main shell, Settings, Gallery, any new window) starts from
/// this so no window falls back to the platform default font.
pub fn themed_root(theme: &impl UiTheme) -> Div {
    let metrics = theme.metrics();
    let ui = metrics.typography.get(FontRole::Ui);
    div()
        .font(ui.to_font())
        .text_size(px(ui.size))
        .line_height(relative(ui.line_height))
}

/// The font for code-like text inside UI chrome (paths, hashes, sizes,
/// permissions, inline code): the editor typography, so it follows the
/// Editor font settings. Never write `font_family("monospace")` — GPUI does
/// not know that name and substitutes an unrelated bundled font.
pub fn code_font(cx: &App) -> Font {
    cx.try_global::<GlobalActiveTheme>().map_or_else(
        || gpui::font(MONO_FONT_FAMILY),
        |active| {
            active
                .0
                .metrics()
                .typography
                .get(FontRole::Editor)
                .to_font()
        },
    )
}

/// The UI font size the text scale is relative to: every `ui_text` literal in
/// the codebase is written "as at 13 px UI text".
pub const UI_TEXT_REFERENCE_SIZE: f32 = 13.0;

/// Multiplier for text that follows the UI font size setting (`1.0` at the
/// reference size).
pub fn ui_text_scale(cx: &App) -> f32 {
    cx.try_global::<GlobalActiveTheme>().map_or(1.0, |active| {
        active.0.metrics().typography.get(FontRole::Ui).size / UI_TEXT_REFERENCE_SIZE
    })
}

/// A text size, written as px at the reference UI size and scaled by the
/// `appFontSize` setting. Every explicit text size in a view goes through
/// this (or [`Palette::text`](crate::Palette::text)); a bare
/// `text_size(px(11.0))` would ignore the setting.
pub fn ui_text(cx: &App, px_at_reference: f32) -> Pixels {
    px(px_at_reference * ui_text_scale(cx))
}
