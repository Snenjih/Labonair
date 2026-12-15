// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Accessors of the `appearance` area for theme selection,
//! pane padding and tab/sidebar chrome. Defaults come from
//! `AppearanceContent::defaults()`, which `ThemeSettings` merges first.

use crate::concrete::ThemeSettings;

impl ThemeSettings {
    /// Theme family id used in light mode (`"default"` = built-in).
    pub fn light_theme(&self) -> &str {
        self.content().light_theme.as_deref().unwrap_or_default()
    }

    /// Theme family id used in dark mode (`"default"` = built-in).
    pub fn dark_theme(&self) -> &str {
        self.content().dark_theme.as_deref().unwrap_or_default()
    }

    /// Most icons a tab shows, within 0..=3.
    pub fn tab_icon_count(&self) -> usize {
        self.content().tab_icon_count.unwrap_or_default().min(3) as usize
    }

    /// `"floating"` | `"integrated"`.
    pub fn sidebar_style(&self) -> &str {
        self.content().sidebar_style.as_deref().unwrap_or_default()
    }

    /// Horizontal pane padding in pixels before density scaling, within
    /// -1..=64; `-1` = automatic.
    pub fn pane_padding_x(&self) -> i32 {
        self.content()
            .pane_padding_x
            .unwrap_or_default()
            .clamp(-1, 64)
    }

    /// Vertical pane padding; like [`Self::pane_padding_x`].
    pub fn pane_padding_y(&self) -> i32 {
        self.content()
            .pane_padding_y
            .unwrap_or_default()
            .clamp(-1, 64)
    }
}
