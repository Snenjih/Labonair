// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Rendering of tab icons: full-colour app-icon tiles in the same style as
//! [`crate::category_icon`] (ADR 0052). Which tab gets which icon is decided by
//! the Workspace's tab-icon registry; this module only draws.

use gpui::{div, img, px, Div, Img, ParentElement, Styled};

/// Artwork of one tab icon: an asset path served by the application's asset
/// source (built-ins live in `assets/tabs/`).
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct TabIcon(pub &'static str);

impl TabIcon {
    pub fn path(self) -> &'static str {
        self.0
    }
}

/// Icon edge length (half the SVGs' intrinsic width: 1:1 pixels on retina).
pub const TAB_ICON_SIZE: f32 = 18.0;
const STACK_STEP: f32 = 5.0;
const STACK_INSET: f32 = 1.0;
/// At most this many icons are stacked.
pub const MAX_STACKED_ICONS: usize = 3;

fn art(icon: TabIcon, size: f32) -> Img {
    img(icon.path()).flex_shrink_0().size(px(size))
}

/// Render one tab icon. `img`, not `svg`: GPUI tints `svg` to a single colour.
pub fn tab_icon(icon: TabIcon) -> Img {
    art(icon, TAB_ICON_SIZE)
}

/// Width of a stack of `n` icons (clamped to [`MAX_STACKED_ICONS`]).
pub fn stack_width(n: usize) -> f32 {
    TAB_ICON_SIZE + STACK_STEP * (n.clamp(1, MAX_STACKED_ICONS) - 1) as f32
}

/// Up to three icons, the first in front and the others peeking out behind it.
pub fn tab_icon_stack(icons: &[TabIcon]) -> Div {
    let shown = &icons[..icons.len().min(MAX_STACKED_ICONS)];
    // Paint the deepest icon first so nearer ones overlap it.
    let layers = shown.iter().enumerate().rev().map(|(depth, icon)| {
        let inset = STACK_INSET * depth as f32;
        div()
            .absolute()
            .left(px(STACK_STEP * depth as f32))
            .top(px(inset))
            .child(art(*icon, TAB_ICON_SIZE - 2.0 * inset))
    });
    div()
        .relative()
        .flex_none()
        .w(px(stack_width(shown.len())))
        .h(px(TAB_ICON_SIZE))
        .children(layers)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stack_is_capped() {
        assert_eq!(stack_width(1), TAB_ICON_SIZE);
        assert_eq!(stack_width(9), stack_width(MAX_STACKED_ICONS));
        let _ = tab_icon_stack(&[TabIcon("tabs/terminal.svg"); 5]);
        let _ = tab_icon_stack(&[]);
    }
}
