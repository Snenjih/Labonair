// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Statusbar composition hook.
//!
//! Feature modules own their status-bar contributions and expose typed
//! registration functions. This module only composes those contributions into
//! the shared workspace registry; it does not own a feature status item.
//!
//! Items expose `default_side` + `order`; the `StatusItemRegistry` resolves the rest.

use gpui::{App, Entity};
use labonair_forwards_ui::ForwardsView;
use labonair_panel::DockPosition;
use labonair_transfers_ui::TransfersView;
use labonair_workspace::agent_access::AgentAccessStore;

use crate::theme::ThemeStore;
use crate::updater::UpdaterView;
use crate::workspace::Workspace;

// Registration — the composition boundary for status-item contributions.
// ─────────────────────────────────────────────────────────────────────────────

/// The feature entities the built-in status items read from.
pub struct StatusItemViews {
    pub notifications: Entity<labonair_notifications::NotificationCenter>,
    pub updater: Entity<UpdaterView>,
    pub agent_access: Entity<AgentAccessStore>,
    pub transfers_view: Entity<TransfersView>,
    pub forwards_view: Entity<ForwardsView>,
}

/// Register the built-in status-bar items on the workspace's
/// [`StatusItemRegistry`](labonair_panel::StatusItemRegistry).
///
/// Feature modules build their own contributions; the shell only composes the
/// resulting registrations and preserves the application-level ordering.
pub fn register_builtin_status_items(
    workspace: &Entity<Workspace>,
    theme: &Entity<ThemeStore>,
    views: &StatusItemViews,
    cx: &mut App,
) {
    let StatusItemViews {
        notifications,
        updater,
        agent_access,
        transfers_view,
        forwards_view,
    } = views;
    let dock_btn_left = labonair_workspace::dock_status_item::registration(
        workspace,
        theme,
        DockPosition::Left,
        cx,
    );
    let dock_btn_right = labonair_workspace::dock_status_item::registration(
        workspace,
        theme,
        DockPosition::Right,
        cx,
    );
    // No panel currently registers for the bottom dock (Git Graph is a tab, not
    // a panel), so there is no bottom dock-button group in the statusbar.
    let notifications_item = labonair_notifications::registration(notifications, theme, cx);
    let cwd = labonair_workspace::cwd_status_item::registration(workspace, theme, cx);
    let editor_workspace = workspace.clone();
    let editor = labonair_editor_ui::status_item_registration(
        std::rc::Rc::new(move |cx| editor_workspace.read(cx).active_editor_view(cx)),
        cx,
    );
    let host_status = labonair_workspace::host_status_item::registration(workspace, theme, cx);
    let preview = labonair_workspace::status_items::preview_url_registration(workspace, theme, cx);
    let updater_item = labonair_updater_ui::status_item::registration(updater, theme, cx);
    let key_mode = labonair_keymap_ui::status_item::registration(theme, cx);
    let transfers = labonair_transfers_ui::status_item_registration(transfers_view, theme, cx);
    let forwards = labonair_forwards_ui::status_item_registration(forwards_view, theme, cx);
    let agent = labonair_workspace::status_items::status_item_registration(
        agent_access,
        workspace,
        theme,
        cx,
    );
    // Default right-cluster order, each item's `order()`:
    //   cwd(10)/editor(11)/preview(12)  — group 0, active-tab-derived text,
    //     widest first so it can collapse before anything else has to move.
    //   transfers(20)/agent(30)/host-status(35)/updater(40) —
    //     group 1, the "action" items.
    //   notifications(100) — group 2, always visible, pinned rightmost.
    // `StatusBar::cluster` draws a divider between groups, never within one.
    // Activity sits on the left, right after the dock buttons (group 3).
    let activity = labonair_activity_ui::try_activity_center(cx)
        .map(|center| labonair_activity_ui::registration(&center, theme, cx));
    let registrations = [
        dock_btn_left,
        dock_btn_right,
        notifications_item,
        key_mode,
        cwd,
        editor,
        preview,
        updater_item,
        transfers,
        forwards,
        agent,
        host_status,
    ]
    .into_iter()
    .chain(activity);
    workspace.update(cx, |w, _| {
        let registry = w.status_item_registry_mut();
        for registration in registrations {
            registry.register(registration);
        }
        // apply any persisted per-item side/hidden overrides now
        // that every id is registered.
        w.reload_status_bar_placements();
    });
}
