// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Live tab sample shown above the tab settings: two tabs drawn by the same
//! `tab_item` the tab strip uses, with the icon count, shape and density the
//! user has set.

use gpui::{div, px, App, IntoElement, ParentElement, SharedString, Styled};
use labonair_settings::{Settings as _, ThemeSettings};
use labonair_ui_kit::{
    floating_tab_strip_styled, tab_item, Palette, TabDensity, TabIcon, TabLayout, TabShape,
    TabStyle,
};

const SAMPLE_ICON: TabIcon = TabIcon("tabs/terminal.svg");

pub(crate) fn render(c: Palette, cx: &App) -> gpui::AnyElement {
    let settings = ThemeSettings::try_get(cx);
    let count = settings.map_or(3, ThemeSettings::tab_icon_count);
    let (density, shape) = settings.map_or_else(Default::default, |s| {
        (
            TabDensity::from_setting(s.ui_density()),
            TabShape::from_setting(s.tab_shape()),
        )
    });
    let tab = |id: &'static str, label: &'static str, selected: bool| {
        tab_item(id, c, SharedString::from(label))
            .style(TabStyle::Floating)
            .layout(TabLayout::Horizontal)
            .density_shape(density, shape)
            .leading_icons(vec![SAMPLE_ICON; count])
            .selected(selected)
    };
    let strip = floating_tab_strip_styled("tab-preview-strip", c, TabLayout::Horizontal, density)
        .w_full()
        .children([
            tab("tab-preview-a", "Feature work", true).render(),
            tab("tab-preview-b", "Code review", false).render(),
        ]);
    div()
        .w_full()
        .p(c.space(12.0))
        .rounded(px(c.radius.lg))
        .border_1()
        .border_color(c.line_subtle)
        .bg(c.bg)
        .child(strip)
        .into_any_element()
}
