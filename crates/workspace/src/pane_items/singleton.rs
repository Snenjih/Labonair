// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Singleton pane adapters: Git Graph, Diff and Onboarding. They cannot be
//! split (reopening focuses the existing pane) but live in any pane group.

use gpui::{AnyElement, App, Context, IntoElement, Window};
use labonair_ui_kit::HeaderContribution;

use super::PaneSpec;
use crate::pane::PaneId;
use crate::pane_kind::PaneKind;
use crate::Workspace;

impl Workspace {
    pub(crate) fn singleton_pane_spec(&self, pane: PaneId, cx: &App, spec: &mut PaneSpec) {
        if let Some(tab) = self.tabs.read(cx).get(pane) {
            if let Some(custom) = &tab.custom_title {
                spec.title = custom.clone().into();
            }
        }
    }

    pub(crate) fn git_graph_pane_header(
        &mut self,
        _pane: PaneId,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> HeaderContribution {
        match &self.git_graph {
            Some(view) => view.update(cx, |view, cx| view.pane_header(cx)),
            None => HeaderContribution::default(),
        }
    }

    pub(crate) fn diff_pane_header(
        &mut self,
        _pane: PaneId,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> HeaderContribution {
        match &self.project_diff.view {
            Some(view) => view.update(cx, |view, cx| view.pane_header(cx)),
            None => HeaderContribution::default(),
        }
    }

    pub(super) fn singleton_pane_body(
        &mut self,
        _pane: PaneId,
        kind: PaneKind,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let placeholder = |this: &Self, cx: &mut Context<Self>| {
            this.placeholder(kind.label(), cx).into_any_element()
        };
        match kind {
            PaneKind::GitGraph => match &self.git_graph {
                Some(view) => view.clone().into_any_element(),
                None => placeholder(self, cx),
            },
            PaneKind::Diff => match &self.project_diff.view {
                Some(view) => view.clone().into_any_element(),
                None => placeholder(self, cx),
            },
            PaneKind::Onboarding => match &self.onboarding {
                Some((view, _)) => view.clone().into_any_element(),
                None => placeholder(self, cx),
            },
            _ => placeholder(self, cx),
        }
    }
}
