// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Apple-style grouped Settings widgets (R10-002): [`settings_group`],
//! [`settings_row`], [`slider_row`] and [`category_icon`].
//!
//! A group is one rounded card; rows inside it are separated by hairlines and
//! never draw their own border:
//!
//! ```ignore
//! settings_group("appearance-density", c)
//!     .title("Density")
//!     .row(settings_row("density", c, "UI density")
//!         .description("Spacing of rows and controls")
//!         .reset(reset_button)               // optional, left of the control
//!         .control(select_trigger(..)))
//!     .row(slider_row("radius", c, "Corner radius", &state, "12 px"))
//! ```
//!
//! Owners keep every value; these widgets only lay controls out. Geometry goes
//! through [`Palette::control_space`] so UI font size and density scale it.

use gpui::{
    div, img, prelude::FluentBuilder, px, AnyElement, Div, ElementId, Entity, FontWeight, Img,
    InteractiveElement, IntoElement, ParentElement, SharedString, Stateful, Styled,
};

use crate::divider::{divider, Axis};
use crate::palette::Palette;
use crate::slider::{slider, SliderState};

/// The minimum height of a settings row, before density scaling.
pub const SETTINGS_ROW_MIN_HEIGHT: f32 = 44.0;

/// One rounded card of settings rows, with an optional caption above it.
pub struct SettingsGroup {
    id: ElementId,
    c: Palette,
    title: Option<SharedString>,
    rows: Vec<AnyElement>,
}

/// Start a settings group card.
pub fn settings_group(id: impl Into<ElementId>, c: Palette) -> SettingsGroup {
    SettingsGroup {
        id: id.into(),
        c,
        title: None,
        rows: Vec::new(),
    }
}

impl SettingsGroup {
    /// A small caption above the card.
    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// Append one row (usually a [`SettingsRow`]); hairlines are inserted
    /// between rows automatically.
    pub fn row(mut self, row: impl IntoElement) -> Self {
        self.rows.push(row.into_any_element());
        self
    }
}

impl ParentElement for SettingsGroup {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.rows.extend(elements);
    }
}

impl IntoElement for SettingsGroup {
    type Element = Stateful<Div>;

    fn into_element(self) -> Self::Element {
        let Self { id, c, title, rows } = self;
        let mut card = div()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .rounded(px(c.radius.lg))
            .bg(c.card)
            .border_1()
            .border_color(c.line_subtle);
        for (index, row) in rows.into_iter().enumerate() {
            if index > 0 {
                card = card.child(divider(Axis::Horizontal, c.line_subtle));
            }
            card = card.child(row);
        }
        div()
            .id(id)
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .gap(c.space(8.0))
            .when_some(title, |group, title| {
                group.child(
                    div()
                        .px(c.control_space(4.0))
                        .text_size(c.control_space(12.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(c.muted)
                        .child(title),
                )
            })
            .child(card)
    }
}

/// One settings row: title and description on the left, control on the right.
pub struct SettingsRow {
    id: ElementId,
    c: Palette,
    title: SharedString,
    description: Option<SharedString>,
    extra: Option<AnyElement>,
    reset: Option<AnyElement>,
    control: Option<AnyElement>,
}

/// Start a settings row titled `title`.
pub fn settings_row(
    id: impl Into<ElementId>,
    c: Palette,
    title: impl Into<SharedString>,
) -> SettingsRow {
    SettingsRow {
        id: id.into(),
        c,
        title: title.into(),
        description: None,
        extra: None,
        reset: None,
        control: None,
    }
}

impl SettingsRow {
    /// A muted explanation under the title.
    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// Extra left-column content under the description (a hint, a "modified
    /// in" note, an unavailable-in-scope explanation).
    pub fn extra(mut self, extra: impl IntoElement) -> Self {
        self.extra = Some(extra.into_any_element());
        self
    }

    /// The right-aligned control (switch, select, segmented control, ...).
    pub fn control(mut self, control: impl IntoElement) -> Self {
        self.control = Some(control.into_any_element());
        self
    }

    /// An optional "reset to default" affordance placed left of the control.
    pub fn reset(mut self, reset: impl IntoElement) -> Self {
        self.reset = Some(reset.into_any_element());
        self
    }
}

impl IntoElement for SettingsRow {
    type Element = Stateful<Div>;

    fn into_element(self) -> Self::Element {
        let Self {
            id,
            c,
            title,
            description,
            extra,
            reset,
            control,
        } = self;
        div()
            .id(id)
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(c.space(16.0))
            .w_full()
            .min_h(c.control_space(SETTINGS_ROW_MIN_HEIGHT))
            .px(c.control_space(16.0))
            .py(c.control_space(10.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(c.space(2.0))
                    .child(
                        div()
                            .text_size(c.control_space(13.0))
                            .text_color(c.fg)
                            .child(title),
                    )
                    .when_some(description, |column, description| {
                        column.child(
                            div()
                                .text_size(c.control_space(12.0))
                                .text_color(c.muted)
                                .child(description),
                        )
                    })
                    .children(extra),
            )
            .when(reset.is_some() || control.is_some(), |row| {
                row.child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_shrink_0()
                        .items_center()
                        .gap(c.space(8.0))
                        .children(reset)
                        .children(control),
                )
            })
    }
}

/// Width of the slider track in a [`slider_row`], before density scaling.
const SLIDER_ROW_TRACK: f32 = 180.0;
/// Width reserved for the value read-out so the track does not jitter.
const SLIDER_ROW_VALUE: f32 = 48.0;

/// A settings row whose control is a slider with a value read-out. The owner
/// keeps the [`SliderState`] and formats `value_text` (for example `"12 px"`).
pub fn slider_row(
    id: impl Into<ElementId>,
    c: Palette,
    label: impl Into<SharedString>,
    state: &Entity<SliderState>,
    value_text: impl Into<SharedString>,
) -> SettingsRow {
    settings_row(id, c, label).control(slider_control(state, c, value_text, false))
}

/// The control half of a [`slider_row`]: slider track plus a fixed-width value
/// read-out. `disabled` makes the track inert (the owner also dims the row).
pub fn slider_control(
    state: &Entity<SliderState>,
    c: Palette,
    value_text: impl Into<SharedString>,
    disabled: bool,
) -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(c.space(12.0))
        .child(
            slider(state, c)
                .disabled(disabled)
                .w(c.space(SLIDER_ROW_TRACK)),
        )
        .child(
            div()
                .w(c.control_space(SLIDER_ROW_VALUE))
                .flex_shrink_0()
                .flex()
                .justify_end()
                .text_size(c.control_space(12.0))
                .text_color(c.muted)
                .child(value_text.into()),
        )
}

/// The artwork in front of a Settings category: a full-colour, glossy app-icon
/// tile. The SVGs are served by the application's asset source from
/// `assets/categories/`; they carry their own colours, so one set reads on
/// light and dark surfaces.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CategoryIcon {
    General,
    Appearance,
    Themes,
    Editor,
    Terminal,
    LanguagesTools,
    SearchFiles,
    Keymap,
    Hosts,
    /// Fallback for pages without artwork of their own.
    Other,
}

impl CategoryIcon {
    pub const ALL: [Self; 10] = [
        Self::General,
        Self::Appearance,
        Self::Themes,
        Self::Editor,
        Self::Terminal,
        Self::LanguagesTools,
        Self::SearchFiles,
        Self::Keymap,
        Self::Hosts,
        Self::Other,
    ];

    /// The artwork for a Settings page key.
    pub fn for_page(key: &str) -> Self {
        match key {
            "general" => Self::General,
            "appearance" => Self::Appearance,
            "themes" => Self::Themes,
            "editor" => Self::Editor,
            "terminal" => Self::Terminal,
            "languages-tools" => Self::LanguagesTools,
            "search-files" => Self::SearchFiles,
            "keymap" => Self::Keymap,
            "hosts" => Self::Hosts,
            _ => Self::Other,
        }
    }

    /// Asset path of the tile.
    pub fn path(self) -> &'static str {
        match self {
            Self::General => "categories/general.svg",
            Self::Appearance => "categories/appearance.svg",
            Self::Themes => "categories/themes.svg",
            Self::Editor => "categories/editor.svg",
            Self::Terminal => "categories/terminal.svg",
            Self::LanguagesTools => "categories/languages-tools.svg",
            Self::SearchFiles => "categories/search-files.svg",
            Self::Keymap => "categories/keymap.svg",
            Self::Hosts => "categories/hosts.svg",
            Self::Other => "categories/other.svg",
        }
    }
}

/// Edge length of a [`category_icon`], before density scaling. Half the SVGs'
/// intrinsic width, which GPUI rasterises at 2x: 1:1 pixels on retina.
const CATEGORY_ICON_SIZE: f32 = 24.0;

/// The app-icon tile in front of a Settings category. `img`, not `svg`: GPUI
/// tints `svg` elements to a single colour.
pub fn category_icon(c: Palette, icon: CategoryIcon) -> Img {
    img(icon.path())
        .flex_shrink_0()
        .size(c.control_space(CATEGORY_ICON_SIZE))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::test_palette;
    use gpui::{AppContext, TestAppContext};

    #[test]
    fn group_builds_with_and_without_title_and_rows() {
        let c = test_palette();
        let _ = settings_group("empty", c).into_element();
        let _ = settings_group("g", c)
            .title("Density")
            .row(settings_row("a", c, "A").description("About A"))
            .row(
                settings_row("b", c, "B")
                    .extra(div().child("hint"))
                    .reset(div().child("reset"))
                    .control(div().child("ctl")),
            )
            .row(settings_row("c", c, "C"))
            .into_element();
    }

    #[test]
    fn every_category_icon_builds_and_unknown_pages_fall_back() {
        for icon in CategoryIcon::ALL {
            let _ = category_icon(test_palette(), icon);
        }
        assert_eq!(CategoryIcon::for_page("nope"), CategoryIcon::Other);
    }

    #[gpui::test]
    fn slider_row_builds(cx: &mut TestAppContext) {
        let state = cx.new(|_| SliderState::new().min(0.0).max(100.0).default_value(10.0));
        let _ = slider_row("s", test_palette(), "Opacity", &state, "10 %").into_element();
    }
}
