// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

use gpui::{AnyElement, App, Context, IntoElement, Window};
use labonair_commands::{ConfirmationPrompt, Decision, DecisionSender};
use labonair_ui_kit::{confirm_dialog, ConfirmPrompt, Palette};

use crate::view::SettingsView;
use crate::window::SettingsCommandViewRef;

pub(crate) struct PendingCommandConfirmation {
    prompt: ConfirmationPrompt,
    decision: DecisionSender,
}

pub fn present_command_confirmation(
    window: gpui::AnyWindowHandle,
    prompt: ConfirmationPrompt,
    decision: DecisionSender,
    cx: &mut App,
) -> bool {
    let Some(settings_view) = cx.try_global::<SettingsCommandViewRef>() else {
        return false;
    };
    if settings_view.window_id != Some(window.window_id()) {
        return false;
    }
    let Some(view) = settings_view.view.as_ref().and_then(|view| view.upgrade()) else {
        return false;
    };
    view.update(cx, |view, cx| {
        view.queue_command_confirmation(prompt, decision, cx)
    })
}

impl SettingsView {
    fn queue_command_confirmation(
        &mut self,
        prompt: ConfirmationPrompt,
        decision: DecisionSender,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.command_confirmation.is_some() {
            return false;
        }
        self.command_confirmation = Some(PendingCommandConfirmation { prompt, decision });
        cx.notify();
        true
    }

    fn answer_command_confirmation(&mut self, answer: Decision, cx: &mut Context<Self>) {
        if let Some(pending) = self.command_confirmation.take() {
            pending.decision.send(answer);
            cx.notify();
        }
    }

    pub(crate) fn render_command_confirmation(
        &mut self,
        _window: &mut Window,
        c: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let pending = self.command_confirmation.as_ref()?;
        let prompt = ConfirmPrompt::destructive(
            pending.prompt.title.clone(),
            pending.prompt.message.clone(),
            pending.prompt.confirm_label.clone(),
        );
        let view = cx.entity();
        let cancel = view.clone();
        Some(
            confirm_dialog(
                "settings-command-confirmation",
                *c,
                false,
                &prompt,
                move |_, _, app| {
                    cancel.update(app, |view, cx| {
                        view.answer_command_confirmation(Decision::Cancelled, cx)
                    })
                },
                move |_, _, app| {
                    view.update(app, |view, cx| {
                        view.answer_command_confirmation(Decision::Confirmed, cx)
                    })
                },
                cx,
            )
            .into_any_element(),
        )
    }
}
