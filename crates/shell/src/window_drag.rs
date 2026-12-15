// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Window move from the custom titlebar.
//!
//! GPUI 0.2.2's macOS `start_window_move` is a no-op, so the window is opened
//! with `is_movable: false` (no native titlebar drag that grabs the whole
//! window through a dragged tab) and a drag on the empty titlebar background
//! starts the move explicitly via `performWindowDragWithEvent:`.

use std::{cell::Cell, rc::Rc};

use gpui::{
    Div, InteractiveElement, MouseButton, Stateful, StatefulInteractiveElement, Window,
    WindowControlArea,
};

/// Make `element` act like a titlebar background: a press-and-drag moves the
/// window, a double click zooms it. `latch` must outlive the frame.
pub fn region(element: Stateful<Div>, latch: Rc<Cell<bool>>) -> Stateful<Div> {
    let (down, up) = (latch.clone(), latch.clone());
    element
        .window_control_area(WindowControlArea::Drag)
        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
            down.set(true);
            // A pane bar below must not start a pane drag.
            cx.stop_propagation();
        })
        .on_mouse_up(MouseButton::Left, move |_, _, _| up.set(false))
        .on_mouse_move(move |_, window, _| {
            if latch.replace(false) {
                start(window);
            }
        })
        .on_click(|event, window, cx| {
            // A pane bar above must not also zoom its pane.
            cx.stop_propagation();
            if event.click_count() == 2 {
                window.titlebar_double_click();
            }
        })
}

#[cfg(target_os = "macos")]
fn start(_window: &Window) {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSApplication;

    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let app = NSApplication::sharedApplication(mtm);
    let (Some(ns_window), Some(event)) = (app.keyWindow(), app.currentEvent()) else {
        return;
    };
    // `isMovable == false` also blocks the programmatic drag, so lift it for
    // the (synchronous) drag loop only.
    ns_window.setMovable(true);
    ns_window.performWindowDragWithEvent(&event);
    ns_window.setMovable(false);
}

#[cfg(not(target_os = "macos"))]
fn start(window: &Window) {
    window.start_window_move();
}
