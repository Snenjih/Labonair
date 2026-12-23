// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! What each [`PaneKind`] contributes to the shared pane chrome (ADR 0002):
//! its title and path, the fill behind its content and its header entries.

use std::collections::HashMap;
use std::rc::Rc;

use gpui::{App, Context, Hsla, Window};
use labonair_theme::ThemeStore;
use labonair_ui_kit::{HeaderContribution, Palette};

use crate::pane::PaneId;
use crate::pane_items::PaneSpec;
use crate::pane_kind::PaneKind;
use crate::Workspace;

/// Adds entries to the header of one pane.
pub(crate) type HeaderContributor =
    Rc<dyn Fn(&mut Workspace, PaneId, &mut Window, &mut Context<Workspace>) -> HeaderContribution>;

#[derive(Clone)]
struct PaneType {
    describe: fn(&Workspace, PaneId, &App, &mut PaneSpec),
    surface: fn(&ThemeStore, bool, &App) -> Hsla,
    header: Vec<HeaderContributor>,
}

fn card_surface(theme: &ThemeStore, focused: bool, _cx: &App) -> Hsla {
    let c = Palette::from_theme(theme);
    if focused {
        c.pane_focused
    } else {
        c.pane
    }
}

fn editor_surface(theme: &ThemeStore, _focused: bool, _cx: &App) -> Hsla {
    theme.background()
}

fn terminal_surface(theme: &ThemeStore, _focused: bool, cx: &App) -> Hsla {
    crate::views::terminal::surface_fill(theme, cx)
}

impl PaneType {
    fn builtin(kind: PaneKind) -> Self {
        let mut pane = Self {
            describe: Workspace::singleton_pane_spec,
            surface: card_surface,
            header: Vec::new(),
        };
        match kind {
            PaneKind::Terminal => {
                pane.describe = Workspace::terminal_pane_spec;
                pane.surface = terminal_surface;
            }
            PaneKind::Editor => {
                pane.describe = Workspace::editor_pane_spec;
                pane.surface = editor_surface;
                pane.header.push(Rc::new(Workspace::editor_pane_header));
            }
            PaneKind::Sftp => {
                pane.describe = Workspace::sftp_pane_spec;
                pane.header.push(Rc::new(Workspace::sftp_pane_header));
            }
            PaneKind::GitGraph => pane.header.push(Rc::new(Workspace::git_graph_pane_header)),
            PaneKind::Diff => pane.header.push(Rc::new(Workspace::diff_pane_header)),
            PaneKind::Onboarding => {}
        }
        pane
    }
}

pub(crate) struct PaneRegistry(HashMap<PaneKind, PaneType>);

impl Default for PaneRegistry {
    fn default() -> Self {
        Self(
            PaneKind::ALL
                .into_iter()
                .map(|kind| (kind, PaneType::builtin(kind)))
                .collect(),
        )
    }
}

impl PaneRegistry {
    fn get(&self, kind: PaneKind) -> PaneType {
        self.0
            .get(&kind)
            .cloned()
            .unwrap_or_else(|| PaneType::builtin(kind))
    }
}

impl Workspace {
    /// Add header entries to every pane of `kind`, after the ones already
    /// registered.
    #[cfg(test)]
    pub(crate) fn register_pane_header(&mut self, kind: PaneKind, contributor: HeaderContributor) {
        let mut pane = self.pane_registry.get(kind);
        pane.header.push(contributor);
        self.pane_registry.0.insert(kind, pane);
    }

    /// Let the kind of `spec` fill in title, path and dirty marker.
    pub(crate) fn describe_pane(&self, pane: PaneId, cx: &App, spec: &mut PaneSpec) {
        (self.pane_registry.get(spec.kind).describe)(self, pane, cx, spec);
    }

    /// The fill behind the whole pane, bar and padding included.
    pub(crate) fn pane_surface(&self, kind: PaneKind, focused: bool, cx: &App) -> Hsla {
        (self.pane_registry.get(kind).surface)(self.theme.read(cx), focused, cx)
    }

    pub(crate) fn pane_header(
        &mut self,
        pane: PaneId,
        kind: PaneKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> HeaderContribution {
        let mut header = HeaderContribution::default();
        for contributor in self.pane_registry.get(kind).header {
            header.extend(contributor(self, pane, window, cx));
        }
        header
    }
}
