// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Appearance fields for pane padding, tab icons and the sidebar style.

use super::*;

pub(super) fn fields() -> Vec<AnyField> {
    use FieldControl::{Int, Segmented, Slider};
    vec![
        field_with_details!(
            appearance.pane_padding_x,
            "panePaddingX",
            Int { min: -1, max: 64, step: 1 },
            "Horizontal padding",
            "Space left and right of the content of every pane, scaled with the UI density.",
            "px",
            "-1 is automatic: terminals get a margin in Cards, other panes none."
        ),
        field_with_details!(
            appearance.pane_padding_y,
            "panePaddingY",
            Int { min: -1, max: 64, step: 1 },
            "Vertical padding",
            "Space above and below the content of every pane, scaled with the UI density.",
            "px",
            "-1 is automatic: terminals get a margin in Cards, other panes none."
        ),
        field!(
            appearance.sidebar_style,
            "sidebarStyle",
            Segmented(&[("floating", "Floating"), ("integrated", "Integrated")]),
            "Sidebar style",
            "Floating shows the tab sidebar as a card above the background; Integrated blends it into the window background."
        ),
        field!(
            appearance.tab_icon_count,
            "tabIconCount",
            Slider { min: 0.0, max: 3.0, intervals: 3, int: true, ticks: true },
            "Show tab icons",
            "The most icons a tab shows, one per pane up to this count. 0 hides tab icons. Applies to every kind of tab."
        ),
    ]
}
