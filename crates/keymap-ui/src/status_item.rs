// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Statusbar contribution showing the active key mode; empty outside modes.

use std::sync::Arc;

use gpui::{
    div, px, AnyElement, App, AppContext, Context, Entity, IntoElement, ParentElement, Render,
    SharedString, Styled, Window, WindowId,
};
use labonair_panel::{AnyStatusItemHandle, StatusItem, StatusItemRegistration, StatusSide};
use labonair_theme::ThemeStore;
use labonair_ui_kit::Palette;

const ID: &str = "key-mode";
const ORDER: i32 = 5;
const GROUP: u32 = 4;

pub struct KeyModeStatusItem {
    window: WindowId,
    theme: Entity<ThemeStore>,
}

impl Render for KeyModeStatusItem {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_status(window, cx)
    }
}

impl StatusItem for KeyModeStatusItem {
    fn id(&self) -> &'static str {
        ID
    }

    fn default_side(&self) -> StatusSide {
        StatusSide::Right
    }

    fn order(&self) -> i32 {
        ORDER
    }

    fn group(&self) -> u32 {
        GROUP
    }

    fn is_empty(&self, cx: &App) -> bool {
        crate::modes::active_mode(cx, self.window).is_none()
    }

    fn hideable(&self) -> bool {
        false
    }

    fn render_status(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(mode) = crate::modes::active_mode(cx, self.window) else {
            return div().into_any_element();
        };
        let palette = Palette::from_theme(self.theme.read(cx));
        div()
            .px(px(6.0))
            .text_size(labonair_ui_kit::ui_text(cx, 11.0))
            .text_color(palette.primary)
            .child(SharedString::from(format!("Mode: {mode}")))
            .into_any_element()
    }
}

/// The registration the composition root inserts into the status-item registry.
pub fn registration(theme: &Entity<ThemeStore>, _cx: &mut App) -> StatusItemRegistration {
    let theme = theme.clone();
    StatusItemRegistration {
        id: ID,
        default_side: StatusSide::Right,
        order: ORDER,
        group: GROUP,
        build: Arc::new(move |window, cx| {
            let theme = theme.clone();
            let id = window.window_handle().window_id();
            let item = cx.new(|cx: &mut Context<KeyModeStatusItem>| {
                cx.observe(&theme, |_, _, cx| cx.notify()).detach();
                KeyModeStatusItem { window: id, theme }
            });
            Arc::new(item) as AnyStatusItemHandle
        }),
    }
}
