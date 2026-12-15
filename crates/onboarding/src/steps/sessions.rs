// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Step — should the session server outlive the app? Unix only.

use gpui::{
    div, prelude::*, AnyView, App, AppContext, ClickEvent, Context, Entity, IntoElement, Render,
    SharedString, Window,
};
use labonair_settings::content::general::ServerLifetime;
use labonair_settings::{GeneralSettings, Settings};
use labonair_theme::store::ThemeStore;
use labonair_ui_kit::{option_card, Palette};

use crate::services::{write_user_setting, OnboardingServices};
use crate::step::{OnboardingStep, StepInstance};

pub(super) struct SessionsStep {
    theme: Entity<ThemeStore>,
}

impl SessionsStep {
    pub(super) fn new(services: &OnboardingServices) -> Self {
        Self {
            theme: services.theme.clone(),
        }
    }
}

impl OnboardingStep for SessionsStep {
    fn id(&self) -> &'static str {
        "onboarding.sessions"
    }

    fn order(&self) -> u32 {
        250
    }

    fn title(&self) -> SharedString {
        "Keep sessions running?".into()
    }

    fn hint(&self) -> SharedString {
        "Sessions always live in the server; this only decides whether it stops with the app."
            .into()
    }

    /// The background session host is unix-only.
    fn is_applicable(&self, _cx: &App) -> bool {
        cfg!(unix)
    }

    fn build(&self, _window: &mut Window, cx: &mut App) -> StepInstance {
        let theme = self.theme.clone();
        let selected = GeneralSettings::try_get(cx)
            .map(|s| s.server_lifetime())
            .unwrap_or_default();
        StepInstance {
            view: AnyView::from(cx.new(|_| SessionsView { theme, selected })),
            on_finish: None,
        }
    }
}

struct SessionsView {
    theme: Entity<ThemeStore>,
    selected: ServerLifetime,
}

const OPTIONS: [(ServerLifetime, &str, &str); 2] = [
    (
        ServerLifetime::TiedToApp,
        "Stop with the app",
        "The server and its sessions end when you quit Labonair.",
    ),
    (
        ServerLifetime::Detached,
        "Keep running in the background",
        "Quitting Labonair leaves the server and its sessions running; reopen it to pick them up again.",
    ),
];

impl Render for SessionsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = Palette::from_theme(self.theme.read(cx));
        let tiles = OPTIONS.into_iter().map(|(mode, title, description)| {
            let on = self.selected == mode;
            option_card(
                SharedString::from(format!("onboarding-sessions-{title}")),
                c,
                title,
                description,
                on,
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                this.selected = mode;
                write_user_setting(cx, move |s| s.general.server_lifetime = Some(mode));
                cx.notify();
            }))
        });
        div()
            .flex()
            .flex_col()
            .gap(c.space(16.0))
            .child(div().flex().flex_row().gap(c.space(12.0)).children(tiles))
            .child(
                div()
                    .text_size(labonair_ui_kit::ui_text(cx, 14.0))
                    .text_color(c.muted)
                    .child(
                        "Terminals, SSH and SFTP sessions and file transfers always live in the \
                     Labonair server. This only decides whether the server stops when you \
                     quit. You can change it later in Settings > Sessions & Host.",
                    ),
            )
    }
}
