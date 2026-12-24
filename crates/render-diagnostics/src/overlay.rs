// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The diagnostics table and the frame driver behind it.

use std::time::Duration;

use gpui::{
    div, px, Context, Entity, IntoElement, ParentElement as _, Render, SharedString, Styled as _,
    Task, Window,
};
use labonair_settings::SettingsStore;
use labonair_theme::ThemeStore;
use labonair_ui_kit::{dialog_surface, ui_text, Palette};

use crate::probe::{sync_with_settings, RenderDiagnostics};
use crate::recorder::{ViewStats, WINDOW};

/// Redraw period while only the table needs fresh numbers.
const TABLE_REFRESH: Duration = Duration::from_millis(250);
/// Redraw period while a flash fades.
const FLASH_REFRESH: Duration = Duration::from_millis(33);

/// Window-root overlay showing the per-view table. It also redraws the window
/// on a timer while diagnostics are on, through `Window::refresh`, which does
/// not invalidate any view, so the timer neither counts as an invalidation nor
/// restarts a flash.
pub struct RenderDiagnosticsOverlay {
    theme: Entity<ThemeStore>,
    driver: Option<Task<()>>,
}

impl RenderDiagnosticsOverlay {
    pub fn new(theme: Entity<ThemeStore>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&theme, |this, _, cx| {
            this.sync_flash_color(cx);
            cx.notify();
        })
        .detach();
        if cx.has_global::<SettingsStore>() {
            cx.observe_global_in::<SettingsStore>(window, |this, window, cx| {
                sync_with_settings(cx);
                this.sync_driver(window, cx);
                cx.notify();
            })
            .detach();
        }
        let mut this = Self {
            theme,
            driver: None,
        };
        this.sync_flash_color(cx);
        this.sync_driver(window, cx);
        this
    }

    fn sync_flash_color(&self, cx: &mut Context<Self>) {
        let color = Palette::from_theme(self.theme.read(cx)).warning;
        if let Some(diagnostics) = cx.try_global::<RenderDiagnostics>() {
            diagnostics.set_flash_color(color);
        }
    }

    /// Runs the frame driver exactly while a mode is on.
    fn sync_driver(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let on = cx
            .try_global::<RenderDiagnostics>()
            .is_some_and(|d| d.overlay_enabled() || d.flash_enabled());
        if !on {
            self.driver = None;
            return;
        }
        if self.driver.is_some() {
            return;
        }
        self.driver = Some(cx.spawn_in(window, async move |_, cx| loop {
            let fading = cx
                .update(|_, cx| {
                    cx.try_global::<RenderDiagnostics>()
                        .is_some_and(RenderDiagnostics::flash_active)
                })
                .unwrap_or(false);
            let period = if fading { FLASH_REFRESH } else { TABLE_REFRESH };
            cx.background_executor().timer(period).await;
            if cx.update(|window, _| window.refresh()).is_err() {
                break;
            }
        }));
    }
}

impl Render for RenderDiagnosticsOverlay {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(diagnostics) = cx
            .try_global::<RenderDiagnostics>()
            .filter(|d| d.overlay_enabled())
        else {
            return div();
        };
        let rows = diagnostics.snapshot();
        let palette = Palette::from_theme(self.theme.read(cx));
        let size = ui_text(cx, 11.0);
        let cell = |text: String, width: f32, color| {
            div()
                .w(px(width))
                .flex_none()
                .text_color(color)
                .child(SharedString::from(text))
        };
        let row = |name: String, a: String, b: String, c: String, d: String, color| {
            div()
                .flex()
                .gap(px(8.0))
                .child(cell(name, 120.0, color))
                .child(cell(a, 56.0, color))
                .child(cell(b, 56.0, color))
                .child(cell(c, 56.0, color))
                .child(cell(d, 56.0, color))
        };
        let mut card = dialog_surface("render-diagnostics", palette)
            .p(px(10.0))
            .gap(px(2.0))
            .text_size(size)
            .child(row(
                "View".into(),
                "Render/s".into(),
                "Invalid/s".into(),
                "Last ms".into(),
                "Avg ms".into(),
                palette.muted,
            ));
        let per_second = WINDOW.as_secs_f32();
        for ViewStats {
            view,
            renders,
            invalidated,
            last,
            average,
        } in rows
        {
            card = card.child(row(
                view.to_string(),
                format!("{:.0}", renders as f32 / per_second),
                format!("{:.0}", invalidated as f32 / per_second),
                format!("{:.2}", last.as_secs_f32() * 1000.0),
                format!("{:.2}", average.as_secs_f32() * 1000.0),
                palette.fg,
            ));
        }
        div().absolute().left(px(12.0)).bottom(px(36.0)).child(card)
    }
}
