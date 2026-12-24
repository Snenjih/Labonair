// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Asking once whether a Space's local folder is trusted (ADR 0015). The
//! editor capability owns the answers; Workspace only knows which folders are
//! open and presents the question.

use crate::spaces::SpaceId;
use crate::Workspace;
use gpui::IntoElement as _;
use gpui::{App, Context, FocusHandle, Window};
use labonair_ui_kit::{ButtonVariant, Palette};
use std::path::Path;

use labonair_ui_kit::{choice_dialog, Choice, ChoiceDismiss, ChoicePrompt};

pub(crate) struct ProjectTrust {
    folders: Vec<std::path::PathBuf>,
    /// Space and folder last checked, so a dismissed question returns only
    /// when the Space is opened again.
    active: Option<(SpaceId, std::path::PathBuf)>,
    /// Canonical folder awaiting an answer.
    pub(crate) prompt: Option<std::path::PathBuf>,
    focus: FocusHandle,
    focus_pending: bool,
}

impl ProjectTrust {
    pub(crate) fn new(cx: &mut Context<Workspace>) -> Self {
        Self {
            folders: Vec::new(),
            active: None,
            prompt: None,
            focus: cx.focus_handle(),
            focus_pending: false,
        }
    }
}

impl Workspace {
    pub(crate) fn project_folders(&self, cx: &App) -> Vec<std::path::PathBuf> {
        let spaces = self.spaces.read(cx);
        spaces
            .spaces()
            .iter()
            .filter_map(|space| space.identity.project_root())
            .map(Path::to_path_buf)
            .collect()
    }

    /// Space switches are applied while rendering, where GPUI drops observer
    /// notifications, so they request the sync themselves.
    pub(crate) fn defer_project_trust_sync(&self, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = this.update(cx, |this, cx| this.sync_project_trust(cx));
        });
    }

    pub(crate) fn sync_project_trust(&mut self, cx: &mut Context<Self>) {
        let folders = self.project_folders(cx);
        if folders != self.project_trust.folders {
            self.project_trust.folders = folders.clone();
            self.editor_services
                .language_servers
                .set_open_projects(folders);
            self.refresh_language_servers(cx);
        }
        let active = self
            .spaces
            .read(cx)
            .active()
            .and_then(|space| Some((space.id, space.identity.project_root()?.to_path_buf())));
        if active == self.project_trust.active {
            return;
        }
        self.project_trust.active = active.clone();
        self.project_trust.prompt = None;
        let Some((_, root)) = active.clone() else {
            return;
        };
        let servers = self.editor_services.language_servers.clone();
        let undecided = cx
            .background_executor()
            .spawn(async move { servers.undecided_project(&root) });
        cx.spawn(async move |this, cx| {
            let folder = undecided.await;
            let _ = this.update(cx, |this, cx| {
                if this.project_trust.active != active {
                    return;
                }
                this.project_trust.focus_pending = folder.is_some();
                this.project_trust.prompt = folder;
                cx.notify();
            });
        })
        .detach();
    }

    fn refresh_language_servers(&mut self, cx: &mut Context<Self>) {
        for editor in self.editors.values() {
            editor.update(cx, |editor, cx| editor.refresh_language_server(cx));
        }
    }

    pub(crate) fn answer_project_trust(&mut self, trusted: bool, cx: &mut Context<Self>) {
        let Some(folder) = self.project_trust.prompt.take() else {
            return;
        };
        let servers = self.editor_services.language_servers.clone();
        let stored = cx
            .background_executor()
            .spawn(async move { servers.decide_project(&folder, trusted) });
        cx.spawn(async move |this, cx| {
            let result = stored.await.map_err(|error| error.to_string());
            let _ = this.update(cx, |this, cx| {
                labonair_notifications::notify_err("Project Trust", result, cx);
                this.refresh_language_servers(cx);
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn dismiss_project_trust(&mut self, cx: &mut Context<Self>) {
        self.project_trust.prompt = None;
        cx.notify();
    }

    pub(crate) fn render_project_trust(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let folder = self.project_trust.prompt.as_ref()?.display().to_string();
        if std::mem::take(&mut self.project_trust.focus_pending) {
            window.focus(&self.project_trust.focus);
        }
        let c = Palette::from_theme(self.theme.read(cx));
        let prompt = ChoicePrompt::new(
            "Do you trust this project?",
            "A project can contain harmful code. Language servers stay off for its files \
             unless you trust it.",
            vec![
                Choice::new("Not Now", ButtonVariant::Filled),
                Choice::new("Don't Trust", ButtonVariant::Filled),
                Choice::new("Trust Project", ButtonVariant::Action),
            ],
        )
        .detail(folder)
        .width(440.0);
        let this = cx.entity();
        let dismiss = {
            let this = this.clone();
            ChoiceDismiss::new(&self.project_trust.focus, move |_, cx| {
                this.update(cx, |this, cx| this.dismiss_project_trust(cx));
            })
        };
        Some(
            choice_dialog(
                "project-trust",
                c,
                false,
                &prompt,
                Some(dismiss),
                move |index, _, _, cx| {
                    this.update(cx, |this, cx| match index {
                        0 => this.dismiss_project_trust(cx),
                        _ => this.answer_project_trust(index == 2, cx),
                    });
                },
                cx,
            )
            .into_any_element(),
        )
    }
}
