// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Settings fields of the core appearance area.

use super::*;

pub(super) fn fields() -> Vec<AnyField> {
    use FieldControl::{Segmented, Select, Slider, Switch, ThemeColor, Tiles};
    vec![
        // Active app-theme selection and variant overrides remain persisted
        // values for the Themes owner, but are intentionally not Settings UI
        // fields. The Themes palette is their only management surface.
        field!(
            appearance.animations,
            "animations",
            Select(&[
                ("system", "System"),
                ("full", "Full"),
                ("reduced", "Reduced (fades only)"),
                ("off", "Off"),
            ]),
            "Animations",
            "How much the interface animates. System is intended to follow the operating system's Reduce motion setting but currently behaves like Full."
        ),
        field!(
            appearance.pane_layout,
            "paneLayout",
            Tiles(PANE_LAYOUT_TILES),
            "Pane style",
            "Cards shows panes as floating rounded blocks with a gap; Flush fills the area edge to edge."
        ),
        field!(
            appearance.pane_highlight,
            "paneHighlight",
            Switch,
            "Highlight active pane",
            "Outline the active pane so it stands out from the others."
        ),
        field!(
            appearance.pane_highlight_single,
            "paneHighlightSingle",
            Switch,
            "Highlight single panes",
            "Also outline a pane that is the only one in its tab."
        ),
        field!(
            appearance.pane_highlight_color,
            "paneHighlightColor",
            ThemeColor,
            "Highlight color",
            "Outline color of the active pane."
        ),
        field_with_details!(
            appearance.pane_highlight_opacity,
            "paneHighlightOpacity",
            Slider { min: 0.0, max: 100.0, intervals: 100, int: true, ticks: false },
            "Highlight opacity",
            "How opaque the active pane outline is.",
            "%",
            "0% is invisible, 100% is fully opaque."
        ),
        field!(
            appearance.font_smoothing,
            "fontSmoothing",
            Select(&[
                ("system", "System default"),
                ("none", "None"),
                ("light", "Light"),
                ("medium", "Medium"),
                ("strong", "Strong"),
            ]),
            "Font smoothing",
            "Glyph weight for all text: UI, editor and terminal. System default leaves rendering untouched; Light/None thin strokes, Medium/Strong thicken them. Applies live, no restart."
        ),
        field!(
            appearance.ui_density,
            "uiDensity",
            Segmented(&[
                ("compact", "Compact"),
                ("default", "Default"),
                ("comfortable", "Comfortable"),
            ]),
            "UI density",
            "Spacing and control sizes across the whole interface."
        ),
        field!(
            appearance.corner_radius_scale,
            "cornerRadiusScale",
            Slider { min: 0.5, max: 2.0, intervals: 30, int: false, ticks: false },
            "Corner radius scale",
            "Multiplier applied to the active theme's rounded corners (1.0 = unchanged)."
        ),
        field!(
            appearance.translucent_surfaces,
            "translucentSurfaces",
            Tiles(INTERFACE_STYLE_TILES),
            "Interface style",
            "Classic keeps surfaces opaque; Glassy lets window chrome and panels show the blurred desktop behind them."
        ),
        field_with_details!(
            appearance.glass_transparency,
            "glassTransparency",
            Slider { min: 0.0, max: 100.0, intervals: 100, int: true, ticks: false },
            "Glass transparency",
            "How see-through Glassy surfaces are.",
            "%",
            "0% is opaque, 100% is the most transparent."
        ),
        field_with_details!(
            appearance.glass_blur,
            "glassBlur",
            Slider { min: 0.0, max: 100.0, intervals: 100, int: true, ticks: false },
            "Glass blur",
            "How strongly the desktop behind Glassy surfaces is blurred.",
            "%",
            "0% is a sharp see-through window, 100% is the strongest blur."
        ),
        field!(
            appearance.tabs_location,
            "tabsLocation",
            Tiles(TAB_LOCATION_TILES),
            "Tab bar location",
            "Choose a horizontal tab bar or the vertical Tabs sidebar."
        ),
        field!(
            appearance.tab_fill_space,
            "tabFillSpace",
            Switch,
            "Fill available space",
            "Tabs share the whole tab strip equally. Off sizes each tab to its title, up to a maximum."
        ),
        field!(
            appearance.show_tab_bar_background,
            "showTabBarBackground",
            Switch,
            "Show tab bar background",
            "Show the background behind horizontal tabs. The empty strip background is hidden when Fill available space is off."
        ),
        field!(
            appearance.tab_shape,
            "tabShape",
            Segmented(&[("round", "Round"), ("soft", "Soft")]),
            "Tab shape",
            "Round tabs are fully rounded pills; Soft uses a smaller corner radius."
        ),
        field!(
            appearance.dim_inactive_panes,
            "dimInactivePanes",
            Switch,
            "Dim inactive panes",
            "Darken panes that are not active so the active one stands out."
        ),
        field!(
            appearance.zen_mode_show_statusbar,
            "zenModeShowStatusbar",
            Switch,
            "Show status bar",
            "Show the bottom status bar. Zen Mode toggles it."
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn tab_bar_background_is_a_switch() {
        let field = fields()
            .into_iter()
            .find(|field| field.json_path == "appearance.showTabBarBackground")
            .expect("tab bar background setting");
        assert!(matches!(field.control, FieldControl::Switch));

        let mut content = SettingsContent::defaults();
        assert_eq!((field.get)(&content), Some(Value::Bool(true)));
        assert!((field.set)(&mut content, Value::Bool(false)));
        assert_eq!((field.get)(&content), Some(Value::Bool(false)));
        assert!(!(field.set)(&mut content, Value::String("off".into())));
    }
}
