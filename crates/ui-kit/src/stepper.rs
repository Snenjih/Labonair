// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Stepper: a horizontal progress track of labelled steps, each a numbered
//! marker joined by lines that fill in as steps complete.

use gpui::{div, px, App, Div, Hsla, ParentElement, SharedString, Styled};

use crate::palette::Palette;

const MARKER_SIZE: f32 = 24.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StepStatus {
    Pending,
    Active,
    Done,
    Failed,
}

/// One labelled step of a [`stepper`].
pub struct Step {
    pub label: SharedString,
    pub status: StepStatus,
}

fn status_color(status: StepStatus, c: Palette) -> Hsla {
    match status {
        StepStatus::Pending => c.line_strong,
        StepStatus::Active => c.info,
        StepStatus::Done => c.success,
        StepStatus::Failed => c.error,
    }
}

fn marker(index: usize, status: StepStatus, c: Palette, cx: &App) -> Div {
    let color = status_color(status, c);
    let (bg, fg, glyph) = match status {
        StepStatus::Done => (color, c.bg, "\u{2713}".to_string()),
        StepStatus::Failed => (color, c.bg, "!".to_string()),
        StepStatus::Active => (color.opacity(0.18), color, (index + 1).to_string()),
        StepStatus::Pending => (gpui::transparent_black(), c.muted, (index + 1).to_string()),
    };
    div()
        .size(c.control_space(MARKER_SIZE))
        .flex_shrink_0()
        .rounded_full()
        .border_1()
        .border_color(color)
        .bg(bg)
        .flex()
        .items_center()
        .justify_center()
        .text_size(crate::ui_text(cx, 12.0))
        .text_color(fg)
        .child(glyph)
}

/// A row of equal-width steps. A connector is filled when the step before it
/// is done.
pub fn stepper(steps: Vec<Step>, c: Palette, cx: &App) -> Div {
    let last = steps.len().saturating_sub(1);
    let filled: Vec<bool> = steps
        .iter()
        .map(|step| step.status == StepStatus::Done)
        .collect();
    let line = |on: bool, visible: bool| {
        div().flex_1().h(px(2.0)).rounded_full().bg(if !visible {
            gpui::transparent_black()
        } else if on {
            c.success
        } else {
            c.line_subtle
        })
    };
    div()
        .flex()
        .flex_row()
        .w_full()
        .children(steps.into_iter().enumerate().map(|(i, step)| {
            let label_color = match step.status {
                StepStatus::Pending => c.muted,
                _ => c.fg,
            };
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap(c.space(6.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .w_full()
                        .gap(c.space(4.0))
                        .child(line(i > 0 && filled[i - 1], i > 0))
                        .child(marker(i, step.status, c, cx))
                        .child(line(filled[i], i < last)),
                )
                .child(
                    div()
                        .text_size(crate::ui_text(cx, 12.0))
                        .text_color(label_color)
                        .child(step.label),
                )
        }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::test_palette;

    #[test]
    fn done_and_failed_use_status_colors() {
        let c = test_palette();
        assert_eq!(status_color(StepStatus::Done, c), c.success);
        assert_eq!(status_color(StepStatus::Failed, c), c.error);
    }
}
