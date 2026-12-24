// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! `workspace.focusFollowsMouse`: pointing at a pane focuses it.

use gpui::{App, Context, FocusHandle, Focusable as _, MouseMoveEvent, Window};
use labonair_settings::Settings as _;

use crate::pane::PaneId;
use crate::pane_kind::PaneKind;
use crate::Workspace;

/// What one pointer move over a pane looks like to focus-follows-mouse.
#[derive(Clone, Copy, Debug)]
struct PaneHover {
    enabled: bool,
    /// The position differs from the last one seen: the pointer itself moved.
    moved: bool,
    /// A button is held: selecting, resizing or dragging inside a view.
    button_held: bool,
    /// A GPUI drag (tab, pane, divider, files) is under way.
    dragging: bool,
    window_active: bool,
    /// A dialog, menu, popover or inline rename is open.
    overlay_open: bool,
    /// The keyboard is somewhere it may be taken from: nowhere, a pane or a
    /// dock panel itself, not an input or another surface inside or above them.
    keyboard_free: bool,
    /// The pane is the active one and already has the keyboard.
    focused: bool,
}

fn takes_focus(hover: PaneHover) -> bool {
    hover.enabled
        && hover.moved
        && !hover.button_held
        && !hover.dragging
        && hover.window_active
        && !hover.overlay_open
        && hover.keyboard_free
        && !hover.focused
}

impl Workspace {
    /// Pointer motion over `pane` of the visible tab `tab`.
    pub(crate) fn pointer_over_pane(
        &mut self,
        tab: u64,
        pane: PaneId,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Always consumed and recorded, so neither goes stale.
        let popup_open = labonair_ui_kit::take_popup_on_screen(window, event.position, cx);
        let moved = self.pane_ui.hover_pointer.replace(event.position) != Some(event.position);
        let enabled = labonair_settings::WorkspaceSettings::try_get(cx)
            .is_some_and(|settings| settings.focus_follows_mouse());
        if !enabled || !moved {
            return;
        }
        let active = self.layouts.get(&tab).and_then(|layout| layout.active);
        let on_root = self.focus_handle.is_focused(window);
        let keyboard_free = window.focused(cx).is_none()
            || on_root
            || self.tab_pane_ids(tab).into_iter().any(|p| {
                self.pane_view_focus(p, cx)
                    .is_some_and(|handle| handle.is_focused(window))
            })
            || self.docks.all().iter().any(|dock| {
                dock.active_panel()
                    .is_some_and(|panel| panel.focus_handle(cx).is_focused(window))
            });
        let has_keyboard = match self.pane_view_focus(pane, cx) {
            // SFTP panes are focused through the workspace root.
            Some(handle) => {
                handle.is_focused(window) || (on_root && self.pane_kind(pane, cx) == PaneKind::Sftp)
            }
            None => on_root,
        };
        let hover = PaneHover {
            enabled,
            moved,
            button_held: event.pressed_button.is_some(),
            dragging: cx.has_active_drag(),
            window_active: window.is_window_active(),
            overlay_open: popup_open
                || self.closing.prompt().is_some()
                || self.closing.quit_pending()
                || self.ssh_ui.connect.read(cx).has_prompt()
                || self.tab_strip.rename_tab.is_some()
                || self.spaces_ui.rename.is_some()
                || self.any_menu_mounted(),
            keyboard_free,
            focused: active == Some(pane) && has_keyboard,
        };
        if takes_focus(hover) {
            self.activate_pane(pane, window, cx);
        }
    }

    /// The focus handle of the view shown in `pane`, for views that have one.
    fn pane_view_focus(&self, pane: PaneId, cx: &App) -> Option<FocusHandle> {
        match self.pane_kind(pane, cx) {
            PaneKind::Terminal => self
                .panes
                .terminal(pane)
                .map(|entry| entry.view.focus_handle(cx)),
            PaneKind::Editor => self
                .editor_binding(pane, cx)
                .map(|(editor, _)| editor.focus_handle(cx)),
            PaneKind::Sftp => self
                .panes
                .sftp(pane)
                .map(|s| &s.view)
                .map(|view| view.focus_handle(cx)),
            PaneKind::Diff => self
                .project_diff
                .view
                .as_ref()
                .map(|view| view.focus_handle(cx)),
            PaneKind::GitGraph => self.git_graph.as_ref().map(|view| view.focus_handle(cx)),
            PaneKind::Onboarding => self.onboarding.as_ref().map(|(_, focus)| focus.clone()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const POINTING: PaneHover = PaneHover {
        enabled: true,
        moved: true,
        button_held: false,
        dragging: false,
        window_active: true,
        overlay_open: false,
        keyboard_free: true,
        focused: false,
    };

    #[test]
    fn moving_onto_another_pane_focuses_it() {
        assert!(takes_focus(POINTING));
    }

    #[test]
    fn every_veto_alone_keeps_focus_where_it_is() {
        let vetoes: [fn(&mut PaneHover); 8] = [
            |h| h.enabled = false,
            |h| h.moved = false,
            |h| h.button_held = true,
            |h| h.dragging = true,
            |h| h.window_active = false,
            |h| h.overlay_open = true,
            |h| h.keyboard_free = false,
            |h| h.focused = true,
        ];
        for (index, veto) in vetoes.iter().enumerate() {
            let mut hover = POINTING;
            veto(&mut hover);
            assert!(!takes_focus(hover), "veto {index}");
        }
    }
}
