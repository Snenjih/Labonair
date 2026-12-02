// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Lets code under the pointer ask whether any ui-kit menu, popover or select
//! list is on screen, whoever owns it. Their backdrops do not block the whole
//! window, so hit testing alone cannot tell.
//!
//! Every popup paints [`popup_marker`]. Its capture-phase listener exists
//! exactly as long as the popup is painted and runs before the bubble-phase
//! `on_mouse_move` handlers of the same event.

use gpui::{
    canvas, App, DispatchPhase, Global, IntoElement, MouseMoveEvent, Pixels, Point, Styled, Window,
    WindowId,
};

struct PopupSeen(Option<(WindowId, Point<Pixels>)>);

impl Global for PopupSeen {}

/// An invisible child for a popup surface.
pub(crate) fn popup_marker() -> impl IntoElement {
    canvas(
        |_, _, _| {},
        |_, _, window, _| {
            window.on_mouse_event(|event: &MouseMoveEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture {
                    let id = window.window_handle().window_id();
                    cx.set_global(PopupSeen(Some((id, event.position))));
                }
            });
        },
    )
    .absolute()
    .size_0()
}

/// Whether a popup was on screen in `window` for the mouse move at `position`.
/// Call from a bubble-phase `on_mouse_move` handler; the answer is consumed.
pub fn take_popup_on_screen(window: &Window, position: Point<Pixels>, cx: &mut App) -> bool {
    if !cx.has_global::<PopupSeen>() {
        return false;
    }
    let seen = cx.global_mut::<PopupSeen>().0.take();
    seen == Some((window.window_handle().window_id(), position))
}
