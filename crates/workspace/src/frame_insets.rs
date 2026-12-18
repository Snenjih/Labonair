// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Outer insets of the framed (Comfortable) layout as pure functions.
//!
//! Comfortable cards keep a gap to their *horizontal* neighbours, but never
//! inset vertically from the tabbar / statusbar. Without a top titlebar
//! (sidebar tabs or bottom-positioned tabs, ADR 0002) the top edge is the window
//! edge and gets the same gap as the sides.

/// Per-edge insets in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Insets {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

/// Which edge a dock is attached to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DockEdge {
    Left,
    Right,
    Bottom,
}

/// Padding around the pane tree.
pub fn pane_area_insets(framed: bool, gap: f32, window_top: bool) -> Insets {
    let x = if framed { gap } else { 0.0 };
    Insets {
        top: if window_top { x } else { 0.0 },
        left: x,
        right: x,
        ..Insets::default()
    }
}

/// Margin around a dock card. Outer sides get the gap; the inner side is
/// supplied by the pane area (side docks) or by a top margin (bottom dock,
/// which separates it from the panes above).
pub fn dock_margins(framed: bool, gap: f32, edge: DockEdge, window_top: bool) -> Insets {
    if !framed {
        return Insets::default();
    }
    let top = if window_top { gap } else { 0.0 };
    match edge {
        DockEdge::Left => Insets {
            top,
            left: gap,
            ..Insets::default()
        },
        DockEdge::Right => Insets {
            top,
            right: gap,
            ..Insets::default()
        },
        DockEdge::Bottom => Insets {
            left: gap,
            right: gap,
            top: gap,
            bottom: 0.0,
        },
    }
}

/// Automatic margin between a terminal pane's edge and its text (Comfortable
/// only; Compact and non-terminal panes have none).
pub const TERMINAL_PADDING: f32 = 9.0;

/// Space around a pane's content. `x` and `y` are `panePaddingX` /
/// `panePaddingY`: negative = automatic for that axis, otherwise pixels in
/// either layout. `automatic_margin` selects the terminal's built-in margin.
/// Both scale with the UI density.
pub fn pane_padding(automatic_margin: bool, density: f32, x: i32, y: i32) -> Insets {
    let automatic = if automatic_margin {
        TERMINAL_PADDING
    } else {
        0.0
    };
    let resolve = |configured: i32| {
        let base = if configured < 0 {
            automatic
        } else {
            configured as f32
        };
        base * density
    };
    let (x, y) = (resolve(x), resolve(y));
    Insets {
        top: y,
        right: x,
        bottom: y,
        left: x,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EDGES: [DockEdge; 3] = [DockEdge::Left, DockEdge::Right, DockEdge::Bottom];

    #[test]
    fn side_docks_and_pane_area_have_no_vertical_inset_in_either_layout() {
        for gap in [1.0, 8.0, 9.2] {
            for framed in [false, true] {
                let area = pane_area_insets(framed, gap, false);
                assert_eq!((area.top, area.bottom), (0.0, 0.0));
                for edge in [DockEdge::Left, DockEdge::Right] {
                    let m = dock_margins(framed, gap, edge, false);
                    assert_eq!((m.top, m.bottom), (0.0, 0.0));
                }
                // The bottom dock touches the statusbar in both layouts.
                assert_eq!(
                    dock_margins(framed, gap, DockEdge::Bottom, false).bottom,
                    0.0
                );
            }
        }
    }

    #[test]
    fn comfortable_keeps_horizontal_gaps_and_classic_has_none() {
        assert_eq!(pane_area_insets(true, 8.0, false).left, 8.0);
        assert_eq!(dock_margins(true, 8.0, DockEdge::Left, false).left, 8.0);
        assert_eq!(dock_margins(true, 8.0, DockEdge::Right, false).right, 8.0);
        assert_eq!(dock_margins(true, 8.0, DockEdge::Bottom, false).top, 8.0);
        for edge in EDGES {
            assert_eq!(dock_margins(false, 8.0, edge, false), Insets::default());
        }
        assert_eq!(pane_area_insets(false, 8.0, false), Insets::default());
    }

    #[test]
    fn without_a_titlebar_the_top_gap_matches_the_sides() {
        let area = pane_area_insets(true, 8.0, true);
        assert_eq!(area.top, area.left);
        for edge in [DockEdge::Left, DockEdge::Right] {
            assert_eq!(dock_margins(true, 8.0, edge, true).top, 8.0);
        }
        assert_eq!(pane_area_insets(false, 8.0, true), Insets::default());
    }

    fn uniform(value: f32) -> Insets {
        Insets {
            top: value,
            right: value,
            bottom: value,
            left: value,
        }
    }

    #[test]
    fn automatic_pane_padding_is_comfortable_only_and_density_scaled() {
        assert_eq!(pane_padding(false, 1.15, -1, -1), Insets::default());
        assert_eq!(pane_padding(true, 1.0, -1, -1), uniform(TERMINAL_PADDING));
        assert_eq!(
            pane_padding(true, 1.15, -1, -1),
            uniform(TERMINAL_PADDING * 1.15)
        );
    }

    #[test]
    fn configured_pane_padding_applies_per_axis_in_both_layouts() {
        for framed in [false, true] {
            assert_eq!(pane_padding(framed, 1.0, 0, 0), Insets::default());
            let p = pane_padding(framed, 0.5, 20, 4);
            assert_eq!((p.left, p.right, p.top, p.bottom), (10.0, 10.0, 2.0, 2.0));
        }
        let mixed = pane_padding(true, 1.0, 20, -1);
        assert_eq!((mixed.left, mixed.top), (20.0, TERMINAL_PADDING));
        let mixed = pane_padding(false, 1.0, -1, 6);
        assert_eq!((mixed.left, mixed.top), (0.0, 6.0));
    }
}
