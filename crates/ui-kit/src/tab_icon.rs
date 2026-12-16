// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Rendering of compact tab tiles and their overlapping pane stack.

use gpui::{div, px, white, Div, ParentElement, Styled, SvgArtwork};

use crate::{svg_artwork, Palette};

/// Artwork of one tab icon: an asset path served by the application's asset
/// source (built-ins live in `assets/tabs/`).
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct TabIcon(pub &'static str);

impl TabIcon {
    pub fn path(self) -> &'static str {
        self.0
    }
}

pub const TAB_ICON_VIEWBOX: f32 = 24.0;
pub const TAB_ICON_TILE_WIDTH: f32 = 21.0;
pub const TAB_ICON_TILE_HEIGHT: f32 = 16.0;
pub const TAB_ICON_RIM_WIDTH: f32 = 23.0;
pub const TAB_ICON_RIM_HEIGHT: f32 = 18.0;
pub const TAB_ICON_STACK_HEIGHT: f32 = 20.0;
const STACK_STEP_X: f32 = 5.0;
const STACK_STEP_Y: f32 = 0.8;
const STACK_HEIGHT_STEP: f32 = 1.6;
/// At most two older icons are visible behind the active pane.
pub const MAX_STACKED_ICONS: usize = 3;

fn art(icon: TabIcon) -> SvgArtwork {
    svg_artwork(icon.path())
        .flex_shrink_0()
        .w(px(TAB_ICON_VIEWBOX))
        .h(px(TAB_ICON_VIEWBOX))
}

fn tile_border(palette: Palette, width: f32, height: f32, radius: f32) -> Div {
    div()
        .absolute()
        .left(px(0.0))
        .top(px(0.0))
        .border(px(1.0))
        .border_color(white().opacity(if palette.is_dark { 0.22 } else { 0.95 }))
        .rounded(px(radius))
        .w(px(width))
        .h(px(height))
}

fn tile_layer(icon: TabIcon, depth: usize, palette: Palette) -> Div {
    let depth = depth as f32;
    let face_height = TAB_ICON_TILE_HEIGHT - STACK_HEIGHT_STEP * depth;
    let rim_height = face_height + 2.0;
    let left = STACK_STEP_X * depth;
    let top = if depth == 0.0 {
        1.0
    } else {
        STACK_STEP_Y * depth - 1.0
    };

    let face = div()
        .absolute()
        .left(px(1.0))
        .top(px(1.0))
        .w(px(TAB_ICON_TILE_WIDTH))
        .h(px(face_height))
        .overflow_hidden()
        .child(
            div()
                .absolute()
                .left(px(-1.0))
                .top(px(-2.0))
                .child(art(icon)),
        );

    div()
        .absolute()
        .left(px(left))
        .top(px(top))
        .w(px(TAB_ICON_RIM_WIDTH))
        .h(px(rim_height))
        .child(face)
        .child(tile_border(
            palette,
            TAB_ICON_RIM_WIDTH,
            rim_height,
            (TAB_ICON_RIM_HEIGHT - rim_height) * -0.5 + 5.5,
        ))
}

/// Render one 24 × 24 full-color tile with its theme-aware rim.
pub fn tab_icon(icon: TabIcon, palette: Palette) -> Div {
    div()
        .relative()
        .flex_none()
        .w(px(TAB_ICON_RIM_WIDTH))
        .h(px(TAB_ICON_STACK_HEIGHT))
        .child(tile_layer(icon, 0, palette))
}

/// Width of a stack of `n` icons, clamped to [`MAX_STACKED_ICONS`].
pub fn stack_width(n: usize) -> f32 {
    TAB_ICON_RIM_WIDTH + STACK_STEP_X * (n.clamp(1, MAX_STACKED_ICONS) - 1) as f32
}

/// Height of every tab-icon stack.
pub fn stack_height(_n: usize) -> f32 {
    TAB_ICON_STACK_HEIGHT
}

/// Up to three icons, with the active pane in front and older panes exposed to its right.
pub fn tab_icon_stack(icons: &[TabIcon], palette: Palette) -> Div {
    let shown = &icons[..icons.len().min(MAX_STACKED_ICONS)];
    let layers = shown
        .iter()
        .enumerate()
        .rev()
        .map(|(index, icon)| tile_layer(*icon, index, palette));
    div()
        .relative()
        .flex_none()
        .w(px(stack_width(shown.len())))
        .h(px(stack_height(shown.len())))
        .children(layers)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stack_matches_the_measured_geometry_and_caps_at_three_tiles() {
        assert_eq!(
            (TAB_ICON_VIEWBOX, TAB_ICON_TILE_WIDTH, TAB_ICON_TILE_HEIGHT),
            (24.0, 21.0, 16.0)
        );
        assert_eq!((TAB_ICON_RIM_WIDTH, TAB_ICON_RIM_HEIGHT), (23.0, 18.0));
        assert_eq!(
            (stack_width(1), stack_width(2), stack_width(3)),
            (23.0, 28.0, 33.0)
        );
        assert_eq!(stack_width(9), stack_width(MAX_STACKED_ICONS));
        assert_eq!(stack_height(1), 20.0);
        assert_eq!(stack_height(3), 20.0);
    }
}
