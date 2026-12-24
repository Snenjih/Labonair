// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! `StatusItems` — the status-bar item registry, its persisted placements and
//! the panel-toggle visibility write path (ADR 0023).
//!
//! The registry is filled once by `labonair_shell::register_builtin_status_items`
//! and read by the [`StatusBar`](crate::status_bar::StatusBar) component.

use gpui::Context;
use labonair_panel::{StatusItemRegistry, StatusSide};
use tokio::runtime::Handle as TokioHandle;

use crate::status_placements;
use crate::{Workspace, WorkspaceDirs};

pub struct StatusItems {
    registry: StatusItemRegistry,
}

impl StatusItems {
    pub(crate) fn new() -> Self {
        Self {
            registry: StatusItemRegistry::new(),
        }
    }

    pub fn registry(&self) -> &StatusItemRegistry {
        &self.registry
    }

    pub fn registry_mut(&mut self) -> &mut StatusItemRegistry {
        &mut self.registry
    }

    /// Hidden items as `(id, label)` for owner registries such as the command
    /// palette.
    pub fn hidden(&self) -> Vec<(String, String)> {
        self.registry
            .iter()
            .filter(|registration| self.registry.is_hidden(registration.id))
            .map(|registration| {
                (
                    registration.id.to_string(),
                    crate::command_provider::status_item_label(registration.id).to_string(),
                )
            })
            .collect()
    }

    /// Re-reads the persisted `statusBarItemPlacements` blob and applies it as
    /// registry overrides. Called at startup and whenever another window bumps
    /// [`status_placements::StatusBarLayoutTick`].
    pub fn reload_placements(&mut self) {
        let blob = status_placements::status_bar_item_placements_load();
        self.registry
            .set_overrides(status_placements::overrides_from_blob(&blob));
    }

    /// Applies a side/hidden change locally at once, then persists it. The
    /// [`status_placements::StatusBarLayoutTick`] bump is deferred until the
    /// write lands: bumping eagerly would let this window's own tick observer
    /// reload the pre-write blob and clobber the override just set.
    pub(crate) fn set_placement(
        &mut self,
        tokio: &TokioHandle,
        id: &'static str,
        side: Option<StatusSide>,
        hidden: Option<bool>,
        cx: &mut Context<Workspace>,
    ) {
        self.registry.set_override(id, side, hidden);
        cx.notify();

        let patch = status_placements::placement_patch(side, hidden);
        let item_id = id.to_string();
        let write = tokio.spawn(async move {
            status_placements::set_status_bar_item_placement(item_id, patch).await
        });
        bump_layout_tick_after(write, cx);
    }

    pub(crate) fn show(&mut self, tokio: &TokioHandle, id: &str, cx: &mut Context<Workspace>) {
        if let Some(item_id) = self.registry.get(id).map(|item| item.id) {
            self.set_placement(tokio, item_id, None, Some(false), cx);
        }
    }
}

/// The single write path for panel-toggle visibility: the status bar's "Hide
/// from toggle bar" action and the Personalization pane's per-panel switch
/// both call it, and every window's toggle cluster reloads on the tick.
pub(crate) fn set_panel_toggle_visible(
    tokio: &TokioHandle,
    name: String,
    visible: bool,
    cx: &mut Context<Workspace>,
) {
    let config_dir = WorkspaceDirs::config(cx);
    let write = tokio.spawn(async move {
        status_placements::set_panel_toggle_visibility_in(&config_dir, name, visible)
    });
    bump_layout_tick_after(write, cx);
}

fn bump_layout_tick_after<T: Send + 'static>(
    write: tokio::task::JoinHandle<T>,
    cx: &mut Context<Workspace>,
) {
    cx.spawn(async move |_this, cx| {
        let _ = write.await;
        let _ = cx.update(|app| {
            app.default_global::<status_placements::StatusBarLayoutTick>()
                .0 += 1;
        });
    })
    .detach();
}
