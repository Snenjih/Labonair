// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! State notices: persistent, actionable state of one surface (a lost host, a
//! dropped SSH connection, a resume offer). Not toasts, and always opaque.
//!
//! * [`state_bar`] sits above the content in the layout, so it pushes the
//!   content down and never covers it. For recoverable states.
//! * [`state_screen`] replaces the content of a `relative()` parent: an
//!   optional small thumb tile with a dimmed, read-only preview of what the
//!   surface last showed, the status block with its actions, and an optional
//!   log accordion. For a surface that lost what feeds it.

use gpui::{
    div, px, AnyElement, App, Div, Hsla, InteractiveElement, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled,
};

/// How visible the preview of a [`state_screen`] stays: readable, clearly not
/// live.
const PREVIEW_OPACITY: f32 = 0.45;

/// Height of the thumb tile of a [`state_screen`].
const THUMB_HEIGHT: f32 = 132.0;

use crate::banner::Severity;
use crate::palette::Palette;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Form {
    Bar,
    Screen,
}

pub struct StateNotice {
    form: Form,
    severity: Severity,
    c: Palette,
    title: SharedString,
    body: Vec<AnyElement>,
    actions: Vec<AnyElement>,
    preview: Option<AnyElement>,
    log: Option<(AnyElement, Option<AnyElement>)>,
    background: Option<Hsla>,
}

/// A bar above the content, for recoverable states.
pub fn state_bar(severity: Severity, c: Palette, title: impl Into<SharedString>) -> StateNotice {
    StateNotice::new(Form::Bar, severity, c, title.into())
}

/// A full-surface screen: the preview (if any) above the status block. The
/// parent must be `relative()`.
pub fn state_screen(severity: Severity, c: Palette, title: impl Into<SharedString>) -> StateNotice {
    StateNotice::new(Form::Screen, severity, c, title.into())
}

/// The notice surface must stay readable over anything, including a
/// translucent window material.
fn opaque(color: Hsla) -> Hsla {
    Hsla { a: 1.0, ..color }
}

impl StateNotice {
    fn new(form: Form, severity: Severity, c: Palette, title: SharedString) -> Self {
        Self {
            form,
            severity,
            c,
            title,
            body: Vec::new(),
            actions: Vec::new(),
            preview: None,
            log: None,
            background: None,
        }
    }

    /// What the surface last showed, for [`state_screen`]: dimmed, clipped to
    /// the screen, bottom-aligned and not interactive.
    pub fn preview(mut self, preview: impl IntoElement) -> Self {
        self.preview = Some(preview.into_any_element());
        self
    }

    /// The log accordion of a [`state_screen`]: `header` is always shown (the
    /// caller makes it a toggle and owns the open state), `body` only while
    /// open.
    pub fn log(mut self, header: impl IntoElement, body: Option<AnyElement>) -> Self {
        self.log = Some((header.into_any_element(), body));
        self
    }

    /// The surface behind a [`state_screen`] (default: the palette background).
    pub fn background(mut self, color: Hsla) -> Self {
        self.background = Some(opaque(color));
        self
    }

    /// An action button; they are laid out in the order added.
    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.actions.push(action.into_any_element());
        self
    }
}

/// Children are secondary content under the title (notes, versions, a log).
impl ParentElement for StateNotice {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.body.extend(elements);
    }
}

impl IntoElement for StateNotice {
    type Element = Div;

    fn into_element(self) -> Self::Element {
        let c = self.c;
        let color = self.severity.color(c);
        let heading = div()
            .flex()
            .flex_row()
            .flex_1()
            .min_w_0()
            .items_start()
            .gap(c.space(8.0))
            .children(
                self.severity
                    .icon()
                    .map(|icon| div().pt(c.space(2.0)).child(icon.svg(color).size(px(14.0)))),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(c.space(4.0))
                    .child(div().whitespace_normal().child(self.title))
                    .children(self.body),
            );
        let actions = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .justify_end()
            .gap(c.space(8.0))
            .children(self.actions);
        let surface = div()
            .flex()
            .text_size(c.control_space(13.0))
            .text_color(c.fg);
        match self.form {
            Form::Bar => surface
                .flex_row()
                .flex_wrap()
                .flex_shrink_0()
                .w_full()
                .items_center()
                .gap(c.space(8.0))
                .px(c.space(12.0))
                .py(c.space(6.0))
                .bg(opaque(c.card))
                .border_b_1()
                .border_color(c.line_subtle)
                .child(heading)
                .child(actions),
            Form::Screen => {
                // ADR 0004: a small thumb tile of what the surface last
                // showed, then status, actions and the log accordion.
                let tile = self.preview.map(|preview| {
                    div()
                        .w_full()
                        .max_w(px(560.0))
                        .h(px(THUMB_HEIGHT))
                        .flex_shrink_0()
                        .overflow_hidden()
                        .flex()
                        .flex_col()
                        .justify_end()
                        .px(c.space(10.0))
                        .py(c.space(6.0))
                        .rounded(px(c.radius.lg))
                        .border_1()
                        .border_color(c.line_subtle)
                        .bg(opaque(c.card))
                        .opacity(PREVIEW_OPACITY)
                        .child(preview)
                });
                let log = self.log.map(|(header, body)| {
                    div()
                        .flex()
                        .flex_col()
                        .gap(c.space(6.0))
                        .child(header)
                        .children(body)
                });
                let card = surface
                    .flex_col()
                    .w_full()
                    .max_w(px(560.0))
                    .gap(c.space(12.0))
                    .p(c.space(16.0))
                    .rounded(px(c.radius.lg))
                    .border_1()
                    .border_color(c.line_strong)
                    .bg(opaque(c.popover))
                    .child(heading)
                    .child(actions)
                    .children(log);
                div()
                    .absolute()
                    .inset_0()
                    .occlude()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(c.space(12.0))
                    .p(c.space(16.0))
                    .bg(self.background.unwrap_or_else(|| opaque(c.bg)))
                    .children(tile)
                    .child(card)
            }
        }
    }
}

/// A short scrolling log shown inside a state card; `empty` replaces an empty
/// log.
pub fn log_excerpt(
    id: &'static str,
    lines: &[String],
    empty: &'static str,
    palette: Palette,
    cx: &App,
) -> impl IntoElement {
    let lines: Vec<SharedString> = if lines.is_empty() {
        vec![empty.into()]
    } else {
        lines.iter().cloned().map(SharedString::from).collect()
    };
    div()
        .id(id)
        .flex()
        .flex_col()
        .w_full()
        .max_h(px(180.0))
        .overflow_y_scroll()
        .font(crate::code_font(cx))
        .text_size(crate::ui_text(cx, 11.0))
        .text_color(palette.muted)
        .children(lines.into_iter().map(|line| div().child(line)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::test_palette;

    #[test]
    fn builds_both_forms_with_opaque_surfaces() {
        let c = test_palette();
        for notice in [state_bar, state_screen] {
            let _ = notice(Severity::Warning, c, "title")
                .child("detail")
                .action(div())
                .into_element();
        }
        assert_eq!(opaque(c.card.opacity(0.1)).a, 1.0);
    }
}
