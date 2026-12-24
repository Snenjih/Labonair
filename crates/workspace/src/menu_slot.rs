// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Exit-fade plumbing for the workspace-owned floating surfaces (popovers and
//! context menus). Each is a `MenuSlot` (ui-kit `PresenceSlot`: the
//! surface data plus its open/closing/closed state); the helpers here dismiss
//! them with a fade and tick them once per render.

use gpui::{App, Context, Window};
use labonair_ui_kit::{MotionPrefs, Palette, PresenceStep};

pub(crate) use labonair_ui_kit::PresenceSlot as MenuSlot;

use crate::Workspace;

impl Workspace {
    /// The active theme's motion tokens (exit durations, level).
    pub(crate) fn motion(&self, cx: &App) -> MotionPrefs {
        Palette::from_theme(self.theme.read(cx)).motion
    }

    /// Dismiss the shared Spaces picker, committing any inline rename.
    pub(crate) fn close_space_picker(&mut self, cx: &mut Context<Self>) {
        let motion = self.motion(cx);
        self.spaces_ui.picker.close(&motion);
        self.commit_space_rename(cx);
        cx.notify();
    }

    /// Dismiss the per-space "..." actions menu.
    pub(crate) fn close_space_actions_menu(&mut self, cx: &mut Context<Self>) {
        let motion = self.motion(cx);
        self.spaces_ui.actions_menu.close(&motion);
        self.spaces_ui.picker_refocus = true;
        cx.notify();
    }

    /// Dismiss the tab context menu.
    pub(crate) fn close_tab_menu(&mut self, cx: &mut Context<Self>) {
        let motion = self.motion(cx);
        self.tab_strip.context_menu.close(&motion);
        cx.notify();
    }

    /// Dismiss the "+" new-tab dropdown.
    pub(crate) fn close_new_tab_menu(&mut self, cx: &mut Context<Self>) {
        let motion = self.motion(cx);
        self.tab_strip.new_tab_menu.close(&motion);
        self.tab_strip.new_tab_submenu = None;
        cx.notify();
    }

    /// Whether any workspace-owned menu is still on screen (open or fading).
    pub(crate) fn any_menu_mounted(&self) -> bool {
        self.spaces_ui.picker.mounted().is_some()
            || self.spaces_ui.actions_menu.mounted().is_some()
            || self.tab_strip.context_menu.mounted().is_some()
            || self.tab_strip.new_tab_menu.mounted().is_some()
    }

    /// Advance every menu's exit fade; call once at the top of `render`.
    /// Focus returns to the active pane only when a surface just unmounted,
    /// and never while an inline rename owns the keyboard or another menu is
    /// still up.
    pub(crate) fn tick_menus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let motion = self.motion(cx);
        let steps = [
            self.spaces_ui.picker.tick(&motion),
            self.spaces_ui.actions_menu.tick(&motion),
            self.tab_strip.context_menu.tick(&motion),
            self.tab_strip.new_tab_menu.tick(&motion),
        ];
        let just_closed = steps.contains(&PresenceStep::JustClosed);
        if just_closed
            && self.tab_strip.rename_tab.is_none()
            && self.spaces_ui.rename.is_none()
            && !self.any_menu_mounted()
        {
            self.focus_active(window, cx);
        }
    }
}
