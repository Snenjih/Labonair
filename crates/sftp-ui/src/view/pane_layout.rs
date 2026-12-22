// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Which panes the SFTP view shows (both, local only, remote only): the pure
//! visibility rules and the header toggle.
//!
//! Context-menu transfers keep targeting the hidden side's current directory
//! (`opposite_dir`): hiding a pane only hides it, its path stays live.

use super::*;
use labonair_settings::SftpPaneLayout;
use labonair_ui_kit::{segmented_control, SegmentSize};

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

/// The leftmost rendered pane — it carries the layout toggle in its header.
pub(super) fn first_visible(layout: SftpPaneLayout) -> Side {
    match layout {
        SftpPaneLayout::Remote => Side::Remote,
        SftpPaneLayout::Both | SftpPaneLayout::Local => Side::Local,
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

fn key(layout: SftpPaneLayout) -> &'static str {
    match layout {
        SftpPaneLayout::Both => "both",
        SftpPaneLayout::Local => "local",
        SftpPaneLayout::Remote => "remote",
    }
}

fn from_key(key: &str) -> Option<SftpPaneLayout> {
    [
        SftpPaneLayout::Both,
        SftpPaneLayout::Local,
        SftpPaneLayout::Remote,
    ]
    .into_iter()
    .find(|l| self::key(*l) == key)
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

    /// Both / Local / Remote switch for the pane header.
    pub(super) fn render_layout_toggle(
        &self,
        c: Colors,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        segmented_control("sftp-pane-layout", c.palette, key(self.pane_layout))
            .size(SegmentSize::Xs)
            .segment("both", "Both")
            .segment("local", "Local")
            .segment("remote", "Remote")
            .on_select(cx.listener(|this, k: &SharedString, window, cx| {
                if let Some(layout) = from_key(k) {
                    this.set_pane_layout(layout, window, cx);
                }
            }))
            .into_any_element()
    }
}

impl SftpView {
    /// Thin draggable grip between the two panes. The drag itself only
    /// starts here; the ratio math runs on the outer `root` container in
    /// `render()` (see the `on_drag_move` comment there).
    pub(super) fn render_split_grip(&self, c: Colors) -> gpui::AnyElement {
        div()
            .relative()
            .w(px(1.0))
            .h_full()
            .flex_shrink_0()
            .child(divider(Axis::Vertical, c.border))
            .child(
                div()
                    .id("sftp-split-grip")
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(-3.0))
                    .w(px(6.0))
                    .cursor_col_resize()
                    .hover(|s| s.bg(c.accent))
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

    #[test]
    fn keys_round_trip() {
        for l in [
            SftpPaneLayout::Both,
            SftpPaneLayout::Local,
            SftpPaneLayout::Remote,
        ] {
            assert_eq!(from_key(key(l)), Some(l));
        }
        assert_eq!(from_key("x"), None);
    }
}
