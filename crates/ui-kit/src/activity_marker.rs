// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Compact activity markers for tab items and their previews.

use std::time::Duration;

use gpui::{div, px, Animation, AnimationExt, AnyElement, IntoElement, ParentElement, Styled};

use crate::{indicator, IconName, IndicatorSize, Palette};

/// A semantic mark appended to a tab label.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActivityMarker {
    Progress,
    Warning,
    Error,
    Success,
}

const DOTS: [(f32, f32); 8] = [
    (0.0, 0.0),
    (3.5, 0.0),
    (7.0, 0.0),
    (7.0, 7.0),
    (7.0, 14.0),
    (3.5, 14.0),
    (0.0, 14.0),
    (0.0, 7.0),
];

/// Render one semantic activity mark using shared tab-scale geometry.
pub fn activity_marker(marker: ActivityMarker, c: &Palette) -> AnyElement {
    match marker {
        ActivityMarker::Progress => progress_marker(c),
        ActivityMarker::Warning => IconName::Warning
            .svg(c.warning)
            .size(px(13.0))
            .into_any_element(),
        ActivityMarker::Error => IconName::XCircle
            .svg(c.error)
            .size(px(13.0))
            .into_any_element(),
        ActivityMarker::Success => indicator(IndicatorSize::Xs, c.success).into_any_element(),
    }
}

fn progress_marker(c: &Palette) -> AnyElement {
    let color = c.fg;
    div()
        .relative()
        .w(px(9.0))
        .h(px(16.0))
        .children(DOTS.into_iter().enumerate().map(|(index, (x, y))| {
            div()
                .absolute()
                .left(px(x))
                .top(px(y))
                .size(px(2.0))
                .bg(color.opacity(0.24))
                .with_animation(
                    ("tab-activity-spinner", index),
                    Animation::new(Duration::from_millis(800)).repeat(),
                    move |dot, delta| {
                        let lit = ((delta * DOTS.len() as f32).floor() as usize)
                            .min(DOTS.len() - 1)
                            == index;
                        dot.bg(color.opacity(if lit { 1.0 } else { 0.24 }))
                    },
                )
        }))
        .into_any_element()
}
