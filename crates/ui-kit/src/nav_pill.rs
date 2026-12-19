// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Back / forward capsule: two round hit targets split by a hairline.

use std::rc::Rc;

use gpui::{
    div, prelude::FluentBuilder, px, transparent_black, App, ElementId, InteractiveElement,
    IntoElement, MouseButton, ParentElement, RenderOnce, SharedString, StatefulInteractiveElement,
    Styled, Window,
};

use crate::{IconName, Palette, Tooltip, DISABLED_OPACITY};

type StepHandler = Rc<dyn Fn(&mut Window, &mut App)>;

/// One direction of a [`NavPill`]. A step without a handler is unavailable.
pub struct NavStep {
    tooltip: SharedString,
    handler: Option<StepHandler>,
}

impl NavStep {
    pub fn new(
        tooltip: impl Into<SharedString>,
        handler: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            tooltip: tooltip.into(),
            handler: Some(Rc::new(handler)),
        }
    }

    pub fn disabled(tooltip: impl Into<SharedString>) -> Self {
        Self {
            tooltip: tooltip.into(),
            handler: None,
        }
    }
}

/// A back / forward control. It flattens into a filled capsule while its window
/// is inactive.
#[derive(IntoElement)]
pub struct NavPill {
    id: SharedString,
    palette: Palette,
    back: NavStep,
    forward: NavStep,
}

impl NavPill {
    pub fn new(
        id: impl Into<SharedString>,
        palette: Palette,
        back: NavStep,
        forward: NavStep,
    ) -> Self {
        Self {
            id: id.into(),
            palette,
            back,
            forward,
        }
    }
}

impl RenderOnce for NavPill {
    fn render(self, window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let Self {
            id,
            palette: c,
            back,
            forward,
        } = self;
        let active = window.is_window_active();
        let pill: SharedString = format!("{id}-pill").into();
        div()
            .group(pill.clone())
            .flex()
            .flex_none()
            .items_center()
            .h(c.control_space(32.0))
            .px(c.control_space(2.0))
            .rounded_full()
            .border_1()
            .map(|el| {
                if active {
                    el.border_color(c.border).bg(c.card)
                } else {
                    el.border_color(transparent_black()).bg(c.muted_bg)
                }
            })
            .child(segment(
                format!("{id}-back"),
                IconName::ChevronLeft,
                back,
                active,
                c,
            ))
            .child(
                div()
                    .w(px(1.0))
                    .h(c.control_space(16.0))
                    .mx(c.control_space(2.0))
                    .bg(c.border)
                    .group_hover(pill, |s| s.bg(transparent_black())),
            )
            .child(segment(
                format!("{id}-forward"),
                IconName::ChevronRight,
                forward,
                active,
                c,
            ))
    }
}

fn segment(
    id: String,
    icon: IconName,
    step: NavStep,
    window_active: bool,
    c: Palette,
) -> impl IntoElement {
    let NavStep { tooltip, handler } = step;
    let group: SharedString = id.clone().into();
    let color = match &handler {
        Some(_) if window_active => c.muted,
        Some(_) => c.muted.opacity(0.7),
        None => c.muted.opacity(DISABLED_OPACITY),
    };
    let glyph = icon
        .svg(color)
        .size(c.control_space(18.0))
        .when(handler.is_some(), |glyph| {
            glyph.group_hover(group.clone(), move |s| s.text_color(c.fg))
        });
    let segment = div()
        .id(ElementId::Name(id.into()))
        .group(group)
        .flex()
        .items_center()
        .justify_center()
        .size(c.control_space(28.0))
        .rounded_full()
        .child(glyph)
        .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx));
    match handler {
        Some(handler) => segment
            .tab_index(0)
            .cursor_pointer()
            .hover(move |s| s.bg(c.hover))
            .focus(move |s| s.bg(c.hover))
            .active(move |s| s.bg(c.pressed))
            // A pointer press must not take focus, or the circle stays lit
            // after the click; Tab still focuses the segment.
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .on_click(move |_, window, cx| handler(window, cx)),
        // Keeps the focus handle alive: a step can become unavailable while it
        // holds focus, and dropping the handle would cut off key dispatch.
        None => segment.tab_index(-1),
    }
}
