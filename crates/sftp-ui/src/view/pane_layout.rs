// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Which panes the SFTP view shows (both, local only, remote only): the pure
//! visibility rules and the pane-bar toggle.
//!
//! Context-menu transfers keep targeting the hidden side's current directory
//! (`opposite_dir`): hiding a pane only hides it, its path stays live.

use super::pane_view::PaneColors;
use super::*;
use labonair_settings::SftpPaneLayout;
use labonair_ui_kit::{HeaderAction, HeaderContribution};

/// Whether `side` is rendered under `layout`.
pub(super) fn shows(layout: SftpPaneLayout, side: Side) -> bool {
    matches!(
        (layout, side),
        (SftpPaneLayout::Both, _)
            | (SftpPaneLayout::Local, Side::Local)
            | (SftpPaneLayout::Remote, Side::Remote)
    )
}

/// `active` if it is visible, otherwise the only visible side.
pub(super) fn coerce_active(layout: SftpPaneLayout, active: Side) -> Side {
    if shows(layout, active) {
        active
    } else {
        match active {
            Side::Local => Side::Remote,
            Side::Remote => Side::Local,
        }
    }
}

/// Target of the `Tab` key from `from`: the other pane when both are shown,
/// otherwise the single visible one.
pub(super) fn tab_target(layout: SftpPaneLayout, from: Side) -> Side {
    match layout {
        SftpPaneLayout::Both => match from {
            Side::Local => Side::Remote,
            Side::Remote => Side::Local,
        },
        SftpPaneLayout::Local => Side::Local,
        SftpPaneLayout::Remote => Side::Remote,
    }
}

/// A pane wrapper taking `fraction` of the view width.
pub(super) fn pane_slot(fraction: f32, pane: gpui::AnyElement) -> gpui::AnyElement {
    div()
        .w(gpui::relative(fraction))
        .flex_shrink_0()
        .min_w_0()
        .h_full()
        .child(pane)
        .into_any_element()
}

impl SftpView {
    /// Switch the visible panes, move `active_pane` to a visible side and
    /// persist the choice.
    fn set_pane_layout(
        &mut self,
        layout: SftpPaneLayout,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pane_layout == layout {
            return;
        }
        self.pane_layout = layout;
        let active = coerce_active(layout, self.active_pane);
        self.set_active_pane(active, cx);
        window.focus(&self.focus_for(active));
        self.queue_settings_update(cx, move |c| {
            c.file_manager.sftp_pane_layout = Some(layout);
        });
        cx.notify();
    }

    pub(super) fn focus_for(&self, side: Side) -> FocusHandle {
        match side {
            Side::Local => self.local_focus.clone(),
            Side::Remote => self.remote_focus.clone(),
        }
    }

    /// Both / Local / Remote switch for the pane bar.
    pub fn pane_header(&mut self, cx: &mut Context<Self>) -> HeaderContribution {
        let mut header = HeaderContribution::default();
        let entries: [(&'static str, &'static str, SftpPaneLayout); 3] = [
            ("sftp-layout-both", "Both", SftpPaneLayout::Both),
            ("sftp-layout-local", "Local", SftpPaneLayout::Local),
            ("sftp-layout-remote", "Remote", SftpPaneLayout::Remote),
        ];
        for (key, label, layout) in entries {
            let view = cx.entity();
            header.action(
                HeaderAction::label(
                    key,
                    label,
                    format!("Show {label}"),
                    move |_, window, app| {
                        view.update(app, |this, cx| this.set_pane_layout(layout, window, cx));
                    },
                )
                .selected(self.pane_layout == layout),
            );
        }
        header
    }
}

impl SftpView {
    /// Thin draggable grip between the two panes. The drag itself only
    /// starts here; the ratio math runs on the outer `root` container in
    /// `render()` (see the `on_drag_move` comment there).
    pub(super) fn render_split_grip(&self, c: PaneColors) -> gpui::AnyElement {
        div()
            .relative()
            .w(px(1.0))
            .h_full()
            .flex_shrink_0()
            .child(divider(Axis::Vertical, c.palette.border))
            .child(
                div()
                    .id("sftp-split-grip")
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(-3.0))
                    .w(px(6.0))
                    .cursor_col_resize()
                    .hover(|s| s.bg(c.palette.accent))
                    .on_drag(SplitDrag, |_, _, _, cx| cx.new(|_| DragGhost)),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_decides_visible_sides() {
        for side in [Side::Local, Side::Remote] {
            assert!(shows(SftpPaneLayout::Both, side));
        }
        assert!(shows(SftpPaneLayout::Local, Side::Local));
        assert!(!shows(SftpPaneLayout::Local, Side::Remote));
        assert!(shows(SftpPaneLayout::Remote, Side::Remote));
        assert!(!shows(SftpPaneLayout::Remote, Side::Local));
    }

    #[test]
    fn active_side_moves_to_the_visible_pane() {
        assert_eq!(
            coerce_active(SftpPaneLayout::Both, Side::Remote),
            Side::Remote
        );
        assert_eq!(
            coerce_active(SftpPaneLayout::Local, Side::Remote),
            Side::Local
        );
        assert_eq!(
            coerce_active(SftpPaneLayout::Remote, Side::Local),
            Side::Remote
        );
        assert_eq!(
            coerce_active(SftpPaneLayout::Remote, Side::Remote),
            Side::Remote
        );
    }

    #[test]
    fn tab_cycles_only_through_visible_panes() {
        assert_eq!(tab_target(SftpPaneLayout::Both, Side::Local), Side::Remote);
        assert_eq!(tab_target(SftpPaneLayout::Both, Side::Remote), Side::Local);
        assert_eq!(tab_target(SftpPaneLayout::Local, Side::Local), Side::Local);
        assert_eq!(
            tab_target(SftpPaneLayout::Remote, Side::Remote),
            Side::Remote
        );
    }
}
