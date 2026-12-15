// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! `Checkbox` — a square, checked/unchecked toggle with an optional label.
//!
//! A 16px square with a 5px radius; checked fills with the primary color and a
//! tick glyph, disabled reduces opacity.
//!
//! ```ignore
//! checkbox("row-1", c, selected)
//!     .label("id_ed25519")
//!     .on_click(cx.listener(|this, checked: &bool, _w, cx| this.set(*checked, cx)))
//! ```

use std::rc::Rc;

use gpui::{
    div, prelude::FluentBuilder, px, App, ClickEvent, Div, ElementId, InteractiveElement,
    IntoElement, ParentElement, SharedString, Stateful, StatefulInteractiveElement, Styled, Window,
};

use crate::animation::{state_fill, MotionExt};
use crate::icon::IconName;
use crate::palette::Palette;
use crate::DISABLED_OPACITY;

type ToggleFn = Rc<dyn Fn(&bool, &mut Window, &mut App)>;

/// A checkbox. Build with [`checkbox`].
pub struct Checkbox {
    id: ElementId,
    c: Palette,
    checked: bool,
    disabled: bool,
    label: Option<SharedString>,
    on_click: Option<ToggleFn>,
}

/// A [`Checkbox`] in `checked` state.
pub fn checkbox(id: impl Into<ElementId>, c: Palette, checked: bool) -> Checkbox {
    Checkbox {
        id: id.into(),
        c,
        checked,
        disabled: false,
        label: None,
        on_click: None,
    }
}

impl Checkbox {
    /// A trailing label, click-through to the box.
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Dim + inert.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Fires with the *new* checked state.
    pub fn on_click(mut self, handler: impl Fn(&bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }

    /// The box on its own, without the row wrapper — for call sites that place
    /// the tick inside their own selectable row.
    pub fn box_only(self) -> Div {
        let c = self.c;
        // The checked fill and the tick are always-built layers that fade with
        // the state; the box itself keeps the unchecked frame.
        div()
            .relative()
            .flex_shrink_0()
            .size(c.space(16.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(c.radius.sm))
            .border_1()
            .border_color(c.input)
            .bg(c.field_bg)
            .child(state_fill(
                (self.id.clone(), "fill"),
                c,
                self.checked,
                c.primary,
                None,
                px(c.radius.sm),
                px(1.0),
            ))
            .child(
                div()
                    .relative()
                    .child(IconName::Check.svg(c.primary_fg).size(px(12.0)))
                    .motion_state_fade((self.id.clone(), "tick"), c, self.checked),
            )
    }
}

impl IntoElement for Checkbox {
    type Element = Stateful<Div>;

    fn into_element(self) -> Self::Element {
        let (c, id, disabled, next) = (self.c, self.id.clone(), self.disabled, !self.checked);
        let (label, handler) = (self.label.clone(), self.on_click.clone());
        div()
            .id(id)
            .flex()
            .items_center()
            .gap_2()
            .text_color(c.fg)
            .rounded(px(c.radius.sm))
            .border_1()
            .border_color(gpui::transparent_black())
            .when(disabled, |d| d.opacity(DISABLED_OPACITY))
            .when(!disabled, |d| {
                d.cursor_pointer()
                    .tab_index(0)
                    .focus(|style| style.border_1().border_color(c.ring))
            })
            .child(self.box_only())
            .children(label)
            .when(!disabled, move |d| match handler {
                Some(h) => d
                    .on_click(move |_: &ClickEvent, w, cx| h(&next, w, cx))
                    .on_key_down(|event, _window, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            cx.stop_propagation();
                        }
                    }),
                None => d,
            })
    }
}
