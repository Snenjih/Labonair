// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Workspace-owned status-bar contributions.
//!
//! Status items that expose workspace state belong here. The shell only
//! inserts the resulting registrations into the
//! shared status-item registry.

use gpui::{
    div, AnyElement, App, AppContext, ClickEvent, Context, Entity, IntoElement, Render,
    StatefulInteractiveElement, Window,
};
use labonair_panel::{StatusItem, StatusSide};
use labonair_theme::store::ThemeStore;
use labonair_ui_kit::{icon_button_builder, ButtonSize, ButtonVariant, IconName, Palette};

use crate::Workspace;

// ─────────────────────────────────────────────────────────────────────────────
// Workspace-derived informational items.
// ─────────────────────────────────────────────────────────────────────────────

/// Statusbar item exposing the active native preview URL.
pub struct PreviewUrlStatusItem {
    workspace: Entity<Workspace>,
    theme: Entity<ThemeStore>,
}

impl PreviewUrlStatusItem {
    pub fn new(
        workspace: Entity<Workspace>,
        theme: Entity<ThemeStore>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&workspace, |_, _, cx| cx.notify()).detach();
        cx.observe(&theme, |_, _, cx| cx.notify()).detach();
        Self { workspace, theme }
    }
}

impl Render for PreviewUrlStatusItem {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_status(window, cx)
    }
}

impl StatusItem for PreviewUrlStatusItem {
    fn id(&self) -> &'static str {
        "preview-url"
    }

    fn default_side(&self) -> StatusSide {
        StatusSide::Right
    }

    fn order(&self) -> i32 {
        12
    }

    fn group(&self) -> u32 {
        0
    }

    fn is_empty(&self, cx: &App) -> bool {
        self.workspace.read(cx).active_preview_url(cx).is_none()
    }

    fn render_status(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(url) = self.workspace.read(cx).active_preview_url(cx) else {
            return div().into_any_element();
        };
        let palette = Palette::from_theme(self.theme.read(cx));
        let open = url.clone();
        icon_button_builder("bar-preview-url", palette, IconName::Public)
            .variant(ButtonVariant::Transparent)
            .size(ButtonSize::Xxs)
            .label(url.strip_prefix("http://").unwrap_or(&url).to_string())
            .render()
            .on_click(cx.listener(move |_, _: &ClickEvent, _window, cx| {
                cx.open_url(&open);
            }))
            .into_any_element()
    }
}

/// Build the preview-URL status-bar contribution.
pub fn preview_url_registration(
    workspace: &Entity<Workspace>,
    theme: &Entity<ThemeStore>,
    cx: &mut App,
) -> labonair_panel::StatusItemRegistration {
    let item = cx.new(|cx| PreviewUrlStatusItem::new(workspace.clone(), theme.clone(), cx));
    let handle = item.clone();
    labonair_panel::StatusItemRegistration {
        id: item.read(cx).id(),
        default_side: item.read(cx).default_side(),
        order: item.read(cx).order(),
        group: item.read(cx).group(),
        build: std::sync::Arc::new(move |_window, _cx| {
            std::sync::Arc::new(handle.clone()) as labonair_panel::AnyStatusItemHandle
        }),
    }
}
