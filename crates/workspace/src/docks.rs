// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! `Docks` — the three edge docks, the panel registry that fills them and the
//! trailing-debounced persistence of their layout (ADR 0023).
//!
//! The struct owns the dock state and every operation on it. Operations that
//! must notify the window or write after a delay take the owning
//! `Context<Workspace>`; nothing here reaches into other `Workspace` state.

use std::time::Duration;

use gpui::{px, App, Context, Task, Window};
use labonair_panel::{AnyPanelHandle, DockPosition, PanelConstructor, PanelRegistry};
use labonair_settings::{Settings as _, ThemeSettings};

use crate::dock::{default_size, position_from_slug, Dock, DockData};
use crate::dock_reveal::DockReveal;
use crate::layout::WorkspaceLayoutSnapshot;
use crate::{Workspace, WorkspaceDirs};

pub struct Docks {
    registry: PanelRegistry,
    primary: DockPosition,
    left: Dock,
    right: Dock,
    bottom: Dock,
    tabs_panel: Option<AnyPanelHandle>,
    save: Option<Task<()>>,
    pub(crate) reveal: [DockReveal; 3],
}

impl Docks {
    /// Three empty docks; [`Docks::init`] fills them once the shell has
    /// registered the builtin panels.
    pub(crate) fn new() -> Self {
        Self {
            registry: PanelRegistry::new(),
            primary: DockPosition::Left,
            left: Dock::new(DockPosition::Left),
            right: Dock::new(DockPosition::Right),
            bottom: Dock::new(DockPosition::Bottom),
            tabs_panel: None,
            save: None,
            reveal: Default::default(),
        }
    }

    /// The app's [`PanelRegistry`], read by the dock rendering and the
    /// status-bar toggles so adding a panel never touches a `match`.
    pub(crate) fn registry(&self) -> &PanelRegistry {
        &self.registry
    }

    /// Mutable access, for the one-time builtin-panel registration in the shell.
    pub fn registry_mut(&mut self) -> &mut PanelRegistry {
        &mut self.registry
    }

    /// Set the primary edge restored from the workspace-owned layout file.
    pub fn set_primary(&mut self, position: DockPosition) {
        self.primary = position;
    }

    /// The primary edge restored from workspace layout state.
    pub fn primary(&self) -> DockPosition {
        self.primary
    }

    /// One of the three edge docks.
    pub fn dock(&self, position: DockPosition) -> &Dock {
        match position {
            DockPosition::Left => &self.left,
            DockPosition::Right => &self.right,
            DockPosition::Bottom => &self.bottom,
        }
    }

    /// Mutable access to one of the three edge docks.
    pub fn dock_mut(&mut self, position: DockPosition) -> &mut Dock {
        match position {
            DockPosition::Left => &mut self.left,
            DockPosition::Right => &mut self.right,
            DockPosition::Bottom => &mut self.bottom,
        }
    }

    /// `[left, right, bottom]`, for read-only iteration (status-bar toggles,
    /// persistence).
    pub(crate) fn all(&self) -> [&Dock; 3] {
        [&self.left, &self.right, &self.bottom]
    }

    /// Which dock currently holds the panel named `name`, if any.
    pub(crate) fn dock_of_panel(&self, name: &str) -> Option<DockPosition> {
        DockPosition::ALL
            .into_iter()
            .find(|p| self.dock(*p).has_panel(name))
    }

    /// Which dock hosts `name` — live membership, falling back to the primary
    /// edge when the panel is somehow unregistered.
    pub(crate) fn dock_for_panel(&self, name: &str) -> DockPosition {
        self.dock_of_panel(name).unwrap_or(self.primary)
    }

    pub(crate) fn set_visible(&mut self, name: &str, visible: bool, cx: &mut Context<Workspace>) {
        let Some(position) = self.dock_of_panel(name) else {
            return;
        };
        let dock = self.dock_mut(position);
        if visible {
            dock.activate_panel(name);
            dock.set_open(true);
        } else if dock.active_name() == Some(name) {
            dock.set_open(false);
        }
        self.persist(cx);
        cx.notify();
    }

    /// "show me X" — never closes the dock (palette / menu intent).
    pub fn open_panel(&mut self, name: &str, cx: &mut Context<Workspace>) {
        let pos = self.dock_for_panel(name);
        {
            let dock = self.dock_mut(pos);
            dock.activate_panel(name);
            dock.set_open(true);
        }
        self.persist(cx);
        cx.notify();
    }

    /// Reconcile the Tabs sidebar panel's dock membership with the
    /// `tabsLocation` setting. When it is `"sidebar"` the panel is added to the
    /// primary dock (activated + opened); otherwise it is removed from every
    /// dock. A no-op when membership already matches the setting, so it is
    /// cheap to call from the `SettingsStore` observer on every change.
    pub fn sync_tabs_in_sidebar(&mut self, cx: &mut Context<Workspace>) {
        let want = ThemeSettings::try_get(cx)
            .map(|s| s.tabs_location() == "sidebar")
            .unwrap_or(false);
        let present = self.dock_of_panel("tabs").is_some();
        if want == present {
            return;
        }

        if want {
            let Some(handle) = self.tabs_panel.clone() else {
                return;
            };
            let pos = self.primary;
            let dock = self.dock_mut(pos);
            dock.add_panel(handle);
            dock.activate_panel("tabs");
            dock.set_open(true);
        } else {
            for pos in DockPosition::ALL {
                let dock = self.dock_mut(pos);
                if dock.remove_panel("tabs").is_some() && dock.is_empty() {
                    dock.set_open(false);
                }
            }
        }

        self.persist(cx);
        cx.notify();
    }

    /// Trailing-debounced write of the full dock layout through the
    /// workspace-owned persistence file.
    pub fn persist(&mut self, cx: &mut Context<Workspace>) {
        self.save = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(300))
                .await;
            let Ok(snapshot) = this.update(cx, |this, _| {
                this.docks.save = None;
                this.docks.snapshot()
            }) else {
                return;
            };
            let Ok(config_dir) = cx.update(|cx| WorkspaceDirs::config(cx)) else {
                return;
            };
            cx.background_executor()
                .spawn(async move { crate::layout::save(&config_dir, &snapshot) })
                .detach();
        }));
    }

    /// Write a still pending dock layout now (app quit).
    pub(crate) fn flush(&mut self, cx: &App) {
        if self.save.take().is_some() {
            crate::layout::save(&WorkspaceDirs::config(cx), &self.snapshot());
        }
    }

    fn snapshot(&self) -> WorkspaceLayoutSnapshot {
        let data: Vec<DockData> = self.all().iter().map(|d| d.to_data()).collect();
        WorkspaceLayoutSnapshot::new(self.primary, data)
    }

    /// Populate the docks from the [`PanelRegistry`] and an optional persisted
    /// layout (`layout_json` is a JSON array of [`DockData`]; empty / invalid =
    /// first run).
    ///
    /// Each registered panel is built once here and placed in the dock its
    /// persisted `panel_order` names, else its registry `default_position`.
    pub fn init(&mut self, layout_json: &str, window: &mut Window, cx: &mut App) {
        let parsed: Vec<DockData> = serde_json::from_str(layout_json).unwrap_or_default();

        let regs: Vec<(&'static str, DockPosition, PanelConstructor)> = self
            .registry
            .iter()
            .map(|r| (r.persistent_name, r.default_position, r.build.clone()))
            .collect();

        for (name, default_pos, build) in regs {
            let handle = build(window, cx);
            let persisted = parsed
                .iter()
                .find(|d| d.panel_order.iter().any(|n| n == name))
                .and_then(|d| position_from_slug(&d.position))
                .filter(|pos| handle.position_is_valid(*pos, cx));
            // The Tabs panel is only docked when `tabsLocation == "sidebar"`;
            // its presence is driven by `sync_tabs_in_sidebar`, called right
            // after `init` and on every settings change. Keep the handle so it
            // can be re-added at runtime, and only auto-place it here if a
            // persisted layout already had it in a dock.
            if name == "tabs" {
                self.tabs_panel = Some(handle.clone());
                if let Some(pos) = persisted {
                    self.dock_mut(pos).add_panel(handle);
                }
                continue;
            }
            let target = persisted.unwrap_or(default_pos);
            self.dock_mut(target).add_panel(handle);
        }

        for pos in DockPosition::ALL {
            if let Some(data) = parsed
                .iter()
                .find(|d| position_from_slug(&d.position) == Some(pos))
            {
                let dock = self.dock_mut(pos);
                dock.apply_order(&data.panel_order);
                dock.apply_scalars(data);
            }
        }

        // First run (no persisted layout at all): open the left dock so the
        // explorer is visible.
        if parsed.is_empty() {
            self.left.set_open(true);
        }
    }

    /// Move the panel `name` to the dock at `to`, if the panel allows that
    /// position. Returns `true` when the move happened.
    pub fn move_panel(&mut self, name: &str, to: DockPosition, cx: &App) -> bool {
        let Some(from) = self.dock_of_panel(name) else {
            return false;
        };
        if from == to {
            return true;
        }
        if !self.dock(from).panel_allows(name, to, cx) {
            return false;
        }
        let Some(handle) = self.dock_mut(from).remove_panel(name) else {
            return false;
        };
        let dest = self.dock_mut(to);
        dest.add_panel(handle);
        dest.activate_panel(name);
        dest.set_open(true);
        true
    }

    /// Resize the dock at `pos`, clamped by the active panel's `min_size` and
    /// the dock's own bounds, then persist.
    pub(crate) fn set_size(&mut self, pos: DockPosition, size: f32, cx: &mut Context<Workspace>) {
        self.resize(pos, px(size), cx);
    }

    /// Reset the dock at `pos` to its default size.
    pub(crate) fn reset_size(&mut self, pos: DockPosition, cx: &mut Context<Workspace>) {
        self.resize(pos, default_size(pos), cx);
    }

    fn resize(&mut self, pos: DockPosition, size: gpui::Pixels, cx: &mut Context<Workspace>) {
        let floor = self.dock(pos).active_panel().and_then(|p| p.min_size(cx));
        let dock = self.dock_mut(pos);
        let before = dock.size();
        dock.set_size(size, floor);
        if (f32::from(dock.size()) - f32::from(before)).abs() > 0.5 {
            self.persist(cx);
            cx.notify();
        }
    }
}
