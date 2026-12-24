// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The close and quit confirmations, drawn by the shared ui-kit dialog.

use crate::close_commands::CloseTarget;
use crate::host_sessions::PendingHostConfirmation;
use crate::Workspace;
use gpui::{App, Context, IntoElement};
use labonair_ui_kit::Palette;
use labonair_ui_kit::{confirm_dialog, ConfirmPrompt};

impl Workspace {
    pub(crate) fn quit_prompt(&self, cx: &App) -> ConfirmPrompt {
        let unsent = self.unsent_remote_edits(cx);
        if unsent.is_empty() {
            return ConfirmPrompt::destructive(
                "Quit Labonair?",
                "The Labonair server stops with the app (Settings > Sessions & Host). \
                 Quitting ends all running sessions.",
                "Quit",
            );
        }
        ConfirmPrompt::destructive(
            "Quit Labonair?",
            format!(
                "These remote files have changes the server has not received: {}. \
                 Quitting discards them.",
                unsent.join(", ")
            ),
            "Quit anyway",
        )
    }

    pub(crate) fn render_quit_confirm(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let c = Palette::from_theme(self.theme.read(cx));
        let prompt = self.quit_prompt(cx);
        let this = cx.entity();
        let cancel = this.clone();
        confirm_dialog(
            "quit-confirm",
            c,
            false,
            &prompt,
            move |_, window, cx| cancel.update(cx, |v, cx| v.cancel_quit(window, cx)),
            move |_, _, cx| this.update(cx, |v, cx| v.confirm_quit(cx)),
            cx,
        )
    }

    pub(crate) fn render_confirm(
        &mut self,
        target: CloseTarget,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let c = Palette::from_theme(self.theme.read(cx));
        let (reason, label) = self.close_reason(target, cx);
        let prompt = crate::session_lifecycle::close_prompt(&reason, &label);
        let this = cx.entity();
        let cancel = this.clone();
        confirm_dialog(
            "close-confirm",
            c,
            false,
            &prompt,
            move |_, window, cx| cancel.update(cx, |v, cx| v.cancel_pending_close(window, cx)),
            move |_, window, cx| this.update(cx, |v, cx| v.confirm_close(target, window, cx)),
            cx,
        )
    }

    pub(crate) fn render_host_confirmation(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let c = Palette::from_theme(self.theme.read(cx));
        let pending = self.pending_host_confirmation.as_ref()?;
        let prompt = match pending {
            PendingHostConfirmation::RestartBackgroundHost(_) => ConfirmPrompt::destructive(
                "Restart background host?",
                "Restarting ends every session in all app windows and instances connected to this host.",
                "Restart host",
            ),
            PendingHostConfirmation::QuitAndStopAllSessions(_) => {
                let unsent = self.unsent_remote_edits(cx);
                let body = if unsent.is_empty() {
                    "Quitting stops every background session and exits Labonair.".to_string()
                } else {
                    format!(
                        "These remote files have changes the server has not received: {}. Quitting stops every background session and discards them.",
                        unsent.join(", ")
                    )
                };
                ConfirmPrompt::destructive(
                    "Quit and stop all sessions?",
                    body,
                    "Quit and stop all",
                )
            }
            PendingHostConfirmation::KillBackgroundSession { id, label, .. } => {
                ConfirmPrompt::destructive(
                    "Kill background session?",
                    format!("This will end {label} (session {id}) in every attached view."),
                    "Kill session",
                )
            }
        };
        let this = cx.entity();
        let cancel = this.clone();
        Some(confirm_dialog(
            "host-command-confirm",
            c,
            false,
            &prompt,
            move |_, window, cx| {
                cancel.update(cx, |workspace, cx| {
                    workspace.cancel_host_confirmation(window, cx)
                })
            },
            move |_, window, cx| {
                this.update(cx, |workspace, cx| {
                    workspace.confirm_host_confirmation(window, cx)
                })
            },
            cx,
        ))
    }

    pub(crate) fn render_space_removal(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let id = self.spaces_ui.pending_removal.as_ref()?.space;
        let Some(space) = self.spaces.read(cx).get(id).cloned() else {
            self.cancel_space_removal(cx);
            return None;
        };
        let tabs = self.tabs.read(cx).tabs_in_space(id).len();
        let c = Palette::from_theme(self.theme.read(cx));
        let shared = if space.participants > 1 {
            " Other windows in this Space are moved to another Space."
        } else {
            ""
        };
        let message = if tabs > 0 {
            format!(
                "Its {tabs} {} and their sessions end, and unsaved changes are discarded.{shared}",
                if tabs == 1 { "tab" } else { "tabs" }
            )
        } else {
            format!("The Space is deleted.{shared}")
        };
        let prompt = ConfirmPrompt::destructive(
            format!("Remove Space \u{201c}{}\u{201d}?", space.name),
            message,
            "Remove Space",
        );
        let this = cx.entity();
        let cancel = this.clone();
        Some(confirm_dialog(
            "space-removal-confirm",
            c,
            false,
            &prompt,
            move |_, _, cx| cancel.update(cx, |workspace, cx| workspace.cancel_space_removal(cx)),
            move |_, window, cx| {
                this.update(cx, |workspace, cx| {
                    workspace.confirm_space_removal(window, cx)
                })
            },
            cx,
        ))
    }
}
