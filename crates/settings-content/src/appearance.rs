// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! `appearance` area — theme / typography / background / tab-chrome layout.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::typography::FontWeight;
use crate::MergeFrom;

/// How panes are laid out inside a tab (`appearance.paneLayout`).
#[derive(
    Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum PaneLayout {
    /// Floating, rounded panes separated by a gap.
    #[default]
    Comfortable,
    /// Edge-to-edge panes separated by a hairline.
    Compact,
}

impl MergeFrom for PaneLayout {
    fn merge_from(&mut self, other: &Self) {
        *self = *other;
    }
}

/// Colour of the active-pane outline (`appearance.paneHighlightColor`):
/// `"theme"` or a hex string.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub enum PaneHighlightColor {
    /// Follows the theme's primary colour.
    #[default]
    Theme,
    /// A fixed `#rrggbb` colour.
    Hex(String),
}

impl PaneHighlightColor {
    /// The stored form of [`PaneHighlightColor::Theme`].
    pub const THEME: &'static str = "theme";
}

impl schemars::JsonSchema for PaneHighlightColor {
    fn schema_name() -> String {
        String::schema_name()
    }

    fn json_schema(generator: &mut schemars::gen::SchemaGenerator) -> schemars::schema::Schema {
        String::json_schema(generator)
    }
}

impl From<String> for PaneHighlightColor {
    fn from(value: String) -> Self {
        if value == Self::THEME {
            Self::Theme
        } else {
            Self::Hex(value)
        }
    }
}

impl From<PaneHighlightColor> for String {
    fn from(value: PaneHighlightColor) -> Self {
        match value {
            PaneHighlightColor::Theme => PaneHighlightColor::THEME.to_string(),
            PaneHighlightColor::Hex(hex) => hex,
        }
    }
}

impl MergeFrom for PaneHighlightColor {
    fn merge_from(&mut self, other: &Self) {
        self.clone_from(other);
    }
}

/// Position of the horizontal tab strip when `tabsLocation` is `"titlebar"`.
#[derive(
    Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum TabBarPosition {
    #[default]
    Top,
    Bottom,
}

impl MergeFrom for TabBarPosition {
    fn merge_from(&mut self, other: &Self) {
        *self = *other;
    }
}

/// UI motion level (`appearance.animations`).
#[derive(
    Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum Animations {
    /// Intended to follow the operating system's "Reduce motion" preference;
    /// currently resolves to `Full` (see `labonair-theme-ui` `resolve_animations`).
    #[default]
    System,
    /// All transitions.
    Full,
    /// Fades only; no movement or resizing transitions.
    Reduced,
    /// No transitions.
    Off,
}

impl MergeFrom for Animations {
    fn merge_from(&mut self, other: &Self) {
        *self = *other;
    }
}

#[derive(
    Clone, Debug, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema, crate::MergeFrom,
)]
#[serde(default, rename_all = "camelCase")]
pub struct AppearanceContent {
    /// Theme family id used in light mode (`"default"` = built-in family).
    pub light_theme: Option<String>,
    /// Theme family id used in dark mode (`"default"` = built-in).
    pub dark_theme: Option<String>,
    /// Active icon theme id (`"default"` = built-in "Labonair" glyph set).
    pub icon_theme: Option<String>,
    /// Per-theme light/dark variant overrides (`{ id: { light?, dark? } }`).
    pub theme_variant_overrides: Option<BTreeMap<String, Value>>,
    /// UI typeface: a family name or CSS-style stack (empty = bundled default).
    pub app_font_family: Option<String>,
    pub app_font_size: Option<u32>,
    /// CSS weight, 100–900.
    pub app_font_weight: Option<FontWeight>,
    /// Vertical line spacing as a multiple of the font size.
    pub app_line_height: Option<f32>,
    /// OpenType contextual alternates (`calt`) in UI text.
    pub app_font_ligatures: Option<bool>,
    /// UI motion level; `system` is meant to follow the OS "Reduce motion"
    /// preference but currently behaves like `full`.
    pub animations: Option<Animations>,
    /// Pane layout inside a tab (`comfortable` floating | `compact`).
    pub pane_layout: Option<PaneLayout>,
    /// Outline the active pane.
    pub pane_highlight: Option<bool>,
    /// Outline the pane even when it is the only one in its tab.
    pub pane_highlight_single: Option<bool>,
    /// Outline colour of the active pane.
    pub pane_highlight_color: Option<PaneHighlightColor>,
    /// Opacity of the active-pane outline, percent (0–100).
    pub pane_highlight_opacity: Option<u32>,
    /// macOS text anti-aliasing weight (`"system"` | `"none"` | `"light"` |
    /// `"medium"` | `"strong"`); applied app-wide (UI, editor, terminal) through the
    /// vendored gpui glyph-coverage gamma; live, no restart.
    pub font_smoothing: Option<String>,
    /// UI density (`"compact"` | `"default"` | `"comfortable"`) — spacing/size
    /// multiplier around the layout-contract base metrics.
    pub ui_density: Option<String>,
    /// Corner-radius multiplier applied to the active theme's radius scale
    /// (`1.0` = unchanged).
    pub corner_radius_scale: Option<f32>,
    /// Paint window chrome and surfaces translucent over the native window
    /// blur (`false` = opaque Ciel fills).
    pub translucent_surfaces: Option<bool>,
    /// How transparent Glassy surfaces are, 0–100 (only with Glassy).
    pub glass_transparency: Option<u32>,
    /// How strongly the desktop behind Glassy surfaces is blurred, 0–100
    /// (only with Glassy, macOS).
    pub glass_blur: Option<u32>,
    /// `"titlebar"` | `"sidebar"`.
    pub tabs_location: Option<String>,
    /// `"floating"` | `"integrated"` — how the sidebar tab list sits on the
    /// window (only with `tabsLocation = "sidebar"`).
    pub sidebar_style: Option<String>,
    /// Horizontal tab strip position (`"top"` | `"bottom"`; ignored with `tabsLocation = "sidebar"`).
    pub tab_bar_position: Option<TabBarPosition>,
    /// Most icons a tab shows, 0–3: one per pane up to this count; 0 hides
    /// the icon. Applies to every tab kind.
    pub tab_icon_count: Option<u32>,
    /// Tabs share the whole strip equally instead of sizing to their title.
    pub tab_fill_space: Option<bool>,
    /// Show the background and border behind the horizontal tab strip.
    pub show_tab_bar_background: Option<bool>,
    /// `"round"` | `"soft"` — corner shape of tabs.
    pub tab_shape: Option<String>,
    /// Darken inactive panes so the active one stands out.
    pub dim_inactive_panes: Option<bool>,
    /// Space left and right of every pane's content in pixels, density-scaled.
    /// `-1` = automatic (the pane layout decides; only terminals get a margin).
    /// Range -1..=64.
    pub pane_padding_x: Option<i32>,
    /// Space above and below every pane's content; like [`Self::pane_padding_x`].
    pub pane_padding_y: Option<i32>,
    /// Zen mode: show the bottom status bar.
    pub zen_mode_show_statusbar: Option<bool>,
}

impl AppearanceContent {
    pub fn defaults() -> Self {
        Self {
            light_theme: Some("default".to_string()),
            dark_theme: Some("default".to_string()),
            icon_theme: Some("default".to_string()),
            theme_variant_overrides: Some(BTreeMap::new()),
            app_font_family: Some("Inter".to_string()),
            app_font_size: Some(13),
            app_font_weight: Some(FontWeight::NORMAL),
            app_line_height: Some(1.6),
            app_font_ligatures: Some(true),
            animations: Some(Animations::System),
            pane_layout: Some(PaneLayout::Comfortable),
            pane_highlight: Some(false),
            pane_highlight_single: Some(false),
            pane_highlight_color: Some(PaneHighlightColor::Hex("#3b82f6".to_string())),
            pane_highlight_opacity: Some(100),
            font_smoothing: Some("system".to_string()),
            ui_density: Some("default".to_string()),
            corner_radius_scale: Some(1.0),
            translucent_surfaces: Some(false),
            glass_transparency: Some(30),
            glass_blur: Some(40),
            tabs_location: Some("titlebar".to_string()),
            sidebar_style: Some("floating".to_string()),
            tab_bar_position: Some(TabBarPosition::Top),
            tab_icon_count: Some(3),
            tab_fill_space: Some(false),
            show_tab_bar_background: Some(true),
            tab_shape: Some("round".to_string()),
            dim_inactive_panes: Some(false),
            pane_padding_x: Some(-1),
            pane_padding_y: Some(-1),
            zen_mode_show_statusbar: Some(true),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_bar_position_defaults_to_top_and_round_trips_bottom() {
        let defaults = AppearanceContent::defaults();
        assert_eq!(defaults.tab_bar_position, Some(TabBarPosition::Top));

        let parsed: AppearanceContent = serde_json::from_str(r#"{"tabBarPosition":"bottom"}"#)
            .expect("bottom tab bar position parses");
        assert_eq!(parsed.tab_bar_position, Some(TabBarPosition::Bottom));
        let serialized = serde_json::to_value(parsed).expect("tab bar position serializes");
        assert_eq!(serialized["tabBarPosition"], "bottom");
        assert!(serde_json::from_str::<AppearanceContent>(r#"{"tabBarPosition":"left"}"#).is_err());
    }

    #[test]
    fn tab_bar_background_defaults_visible_and_round_trips() {
        assert_eq!(
            AppearanceContent::defaults().show_tab_bar_background,
            Some(true)
        );

        let parsed: AppearanceContent = serde_json::from_str(r#"{"showTabBarBackground":false}"#)
            .expect("tab bar background setting parses");
        assert_eq!(parsed.show_tab_bar_background, Some(false));
        let serialized = serde_json::to_value(parsed).expect("tab bar background serializes");
        assert_eq!(serialized["showTabBarBackground"], false);
    }

    #[test]
    fn pane_padding_defaults_to_automatic_and_is_whole_pixels() {
        let d = AppearanceContent::defaults();
        assert_eq!((d.pane_padding_x, d.pane_padding_y), (Some(-1), Some(-1)));
        let parsed: AppearanceContent =
            serde_json::from_str(r#"{"panePaddingX":0,"panePaddingY":24}"#).unwrap();
        assert_eq!(
            (parsed.pane_padding_x, parsed.pane_padding_y),
            (Some(0), Some(24))
        );
        assert!(serde_json::from_str::<AppearanceContent>(r#"{"panePaddingX":2.5}"#).is_err());
    }
}
