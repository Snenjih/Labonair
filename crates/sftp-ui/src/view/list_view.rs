// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Virtualised entry list and column header of a pane.

use super::drag_ghost::*;
use super::rows::*;
use super::SftpColumn;
use crate::view::browser_prefs::column_ord;
use crate::view::entries::{Entry, SortDir, SortKey};
use crate::view::pane::{EditKind, MarqueeState, Pane};
use crate::view::pane_view::PaneColors;
use crate::view::paths::parent_path;
use crate::view::selection::rows_in_range;
use crate::view::{SftpView, Side};
use gpui::prelude::FluentBuilder;
use gpui::{
    div, px, uniform_list, AppContext, ClickEvent, Context, InteractiveElement, IntoElement,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, SharedString,
    StatefulInteractiveElement, Styled,
};
use labonair_ui_kit::{Density, IconName};
use labonair_util::time::now_secs;

impl SftpView {
    pub(crate) fn render_list(
        &self,
        side: Side,
        pane: &Pane,
        c: PaneColors,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        if pane.loading && pane.entries.is_empty() {
            return text_center("Loading\u{2026}", c.palette.muted, cx);
        }

        // Uniform row height (driven by `TreeRow`'s density tokens) so
        // `uniform_list` can virtualise — only the on-screen `[range]` window
        // is turned into elements, keeping large directories cheap (mirrors
        // panel-explorer / panel-scm).

        // The inline rename / new-file / new-folder text field is rendered as
        // a pinned row *above* the virtualised list, never inside the
        // `uniform_list` closure: that closure runs in a deferred layout pass
        // (and again while measuring row 0), and `track_focus` must not run
        // there. During a rename the edited entry is dropped from the list so
        // it isn't shown twice.
        let editing = pane.edit.is_some();
        let rename_orig = pane
            .edit
            .as_ref()
            .filter(|s| s.kind == EditKind::Rename)
            .and_then(|s| s.orig.clone());

        // Per-frame owned snapshot: the `uniform_list` closure is `'static`
        // and cannot borrow `pane`.
        let mut entries: Vec<Entry> = pane
            .visible()
            .into_iter()
            .filter(|e| rename_orig.as_deref() != Some(e.path.as_str()))
            .cloned()
            .collect();

        // Synthetic `..` row at the top of every non-root directory (unless a
        // name filter is active — `..` never matches a query).
        let show_up = self.shows_up_row(side);
        if show_up {
            let parent = match side {
                Side::Local => std::path::Path::new(&pane.path)
                    .parent()
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_else(|| pane.path.clone()),
                Side::Remote => parent_path(&pane.path),
            };
            entries.insert(0, Entry::parent_link(parent));
        }

        let list_id = match side {
            Side::Local => "sftp-list-local",
            Side::Remote => "sftp-list-remote",
        };
        let selected = pane.selected.clone();
        let up_focused = pane.up_focused;
        let view = cx.entity();

        // SFTP (russh-sftp, SFTPv3) has no birth/creation-time attribute —
        // `Created` is only ever meaningful for the local pane (see
        // `Entry::from_remote`, which always sets `created_at: 0`). Filter
        // it out of the remote pane's columns instead of silently rendering
        // a permanent "—".
        let cols: Vec<(SftpColumn, gpui::Pixels)> = self
            .columns
            .iter()
            .filter(|col| !(side == Side::Remote && **col == SftpColumn::Created))
            .map(|col| (*col, px(self.col_widths[column_ord(*col)])))
            .collect();
        let row_h = Density::from_palette(&c.palette).tree_row_height() * 0.86;
        let rr = RowRender {
            side,
            row_h,
            pane_layout: self.theme.read(cx).metrics().pane_layout,
            pane_focused: self.active_pane == side,
            zebra: self.zebra,
            relative_times: self.relative_times,
            now: now_secs(),
            columns: cols.clone(),
            flashing: pane.flashing.clone(),
            lifted: lifted_paths(side, cx),
        };

        if entries.is_empty() {
            return div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .when(editing, |d| d.child(self.render_inline_input(side, c, cx)))
                .child(self.render_col_header(side, &cols, c, cx))
                .child(text_center("Empty directory", c.palette.muted, cx))
                .into_any_element();
        }

        // Marquee (rubber-band) selection: the virtualised list has no
        // per-row geometry to hit-test against, so a window-relative mouse Y
        // is converted to a row index via the list's own `ScrollHandle`
        // bounds/offset (public API — `logical_scroll_top_index()` is
        // test-only and unusable here) and the fixed `TreeRow` height.
        let total_rows = entries.len();
        let row_paths: Vec<(String, bool)> = entries
            .iter()
            .map(|e| (e.path.clone(), e.is_parent_link))
            .collect();
        let row_h = f32::from(row_h);
        let scroll_handle = pane.scroll.clone();

        let list = uniform_list(list_id, entries.len(), move |range, _win, cx| {
            range
                .map(|i| {
                    let entry = &entries[i];
                    let row_selected = if entry.is_parent_link {
                        up_focused
                    } else {
                        selected.contains(entry.path.as_str())
                    };
                    sftp_row_element(
                        entry,
                        &rr,
                        RowState {
                            index: i,
                            selected: row_selected,
                        },
                        c,
                        &view,
                        &selected,
                        cx,
                    )
                })
                .collect::<Vec<_>>()
        })
        .on_mouse_down(MouseButton::Left, {
            let scroll_handle = scroll_handle.clone();
            cx.listener(move |this, ev: &MouseDownEvent, _window, cx| {
                let raw = row_index_raw(&scroll_handle, row_h, ev.position.y);
                if raw >= 0 && (raw as usize) < total_rows {
                    // Landed on a real row — its own click/drag handlers own
                    // this gesture.
                    return;
                }
                let start = raw.clamp(0, total_rows.saturating_sub(1) as isize) as usize;
                let pane = this.pane(side);
                let base = if ev.modifiers.secondary() {
                    pane.selected.clone()
                } else {
                    std::collections::BTreeSet::new()
                };
                pane.up_focused = false;
                pane.selected = base.clone();
                pane.marquee = Some(MarqueeState {
                    start_index: start,
                    current_index: start,
                    base,
                });
                cx.notify();
            })
        })
        .on_mouse_move({
            let scroll_handle = scroll_handle.clone();
            let row_paths = row_paths.clone();
            cx.listener(move |this, ev: &MouseMoveEvent, _window, cx| {
                if ev.pressed_button != Some(MouseButton::Left) {
                    return;
                }
                let pane = this.pane(side);
                let Some(marquee) = pane.marquee.as_mut() else {
                    return;
                };
                let raw = row_index_raw(&scroll_handle, row_h, ev.position.y);
                let cur = raw.clamp(0, total_rows.saturating_sub(1) as isize) as usize;
                if cur == marquee.current_index {
                    return;
                }
                marquee.current_index = cur;
                let start = marquee.start_index;
                let mut sel = marquee.base.clone();
                sel.extend(rows_in_range(&row_paths, start, cur));
                pane.selected = sel;
                cx.notify();
            })
        })
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(move |this, _ev: &MouseUpEvent, _window, cx| {
                let pane = this.pane(side);
                if pane.marquee.take().is_some() {
                    cx.notify();
                }
            }),
        )
        .track_scroll(pane.scroll.clone())
        .flex_1();

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .when(editing, |d| d.child(self.render_inline_input(side, c, cx)))
            .child(self.render_col_header(side, &cols, c, cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .px_1()
                    .pt_px()
                    .child(list),
            )
            .into_any_element()
    }

    /// Sticky column-header row above the file list. Each metadata header is
    /// a drag source + drop target (reorder, persisted to settings) with a
    /// right-edge resize handle.
    fn render_col_header(
        &self,
        side: Side,
        cols: &[(SftpColumn, gpui::Pixels)],
        c: PaneColors,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let (sort_col, sort_dir) = match side {
            Side::Local => (self.local.sort_col, self.local.sort_dir),
            Side::Remote => (self.remote.sort_col, self.remote.sort_dir),
        };
        let arrow = move |active: bool| -> Option<gpui::AnyElement> {
            if !active {
                return None;
            }
            let icon = if sort_dir == SortDir::Asc {
                IconName::ChevronUp
            } else {
                IconName::ChevronDown
            };
            Some(
                icon.svg(c.palette.muted)
                    .size(px(10.0))
                    .flex_none()
                    .into_any_element(),
            )
        };
        let head_size = labonair_ui_kit::ui_text(cx, 9.5);
        let head = move |text: &str, active: bool| {
            div()
                .flex()
                .items_center()
                .gap_1()
                .text_size(head_size)
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(c.palette.muted)
                .child(SharedString::from(text.to_string()))
                .children(arrow(active))
        };

        let mut row = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .px_2()
            .h(px(20.0))
            .border_b_1()
            .border_color(c.palette.line_subtle)
            .bg(c.colhead)
            // icon gutter + name column
            .child(div().w(px(20.0)).flex_shrink_0())
            .child(
                div()
                    .id(SharedString::from(format!(
                        "sftp-colh-{}-name",
                        side_key(side)
                    )))
                    .flex_1()
                    .min_w_0()
                    .cursor_pointer()
                    .child(head("NAME", sort_col == SortKey::Name))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                        this.toggle_sort(side, SortKey::Name, cx);
                    })),
            );

        for (col, width) in cols.iter().copied() {
            let moved = col;
            let is_sorted = sort_col == SortKey::from_column(col);
            row = row.child(
                div()
                    .id(SharedString::from(format!(
                        "sftp-colh-{}-{}",
                        side_key(side),
                        col.token()
                    )))
                    .relative()
                    .flex_shrink_0()
                    .w(width)
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .child(head(col.header(), is_sorted))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                        this.toggle_sort(side, SortKey::from_column(moved), cx);
                    }))
                    .on_drag(ColHeaderDrag { col }, |_, _, _, cx| cx.new(|_| DragGhost))
                    .drag_over::<ColHeaderDrag>(move |s, drag, _w, _cx| {
                        if drag.col != moved {
                            s.border_l_2().border_color(c.palette.accent)
                        } else {
                            s
                        }
                    })
                    .on_drop(cx.listener(move |this, drag: &ColHeaderDrag, _w, cx| {
                        this.reorder_column(drag.col, moved, cx);
                    }))
                    // Width follows the pointer while the right-edge grip is
                    // dragged (`ev.bounds` is this cell).
                    .on_drag_move(cx.listener(
                        move |this, ev: &gpui::DragMoveEvent<ColResizeDrag>, _w, cx| {
                            if ev.drag(cx).col != moved {
                                return;
                            }
                            let want = f32::from(ev.event.position.x - ev.bounds.origin.x);
                            let cur = this.col_widths[column_ord(moved)];
                            this.resize_column(moved, want - cur, cx);
                        },
                    ))
                    .child(
                        div()
                            .id(SharedString::from(format!(
                                "sftp-colh-grip-{}-{}",
                                side_key(side),
                                col.token()
                            )))
                            .absolute()
                            .right_0()
                            .top_0()
                            .h_full()
                            .w(px(4.0))
                            .cursor_col_resize()
                            .hover(|s| s.bg(c.palette.accent))
                            .on_drag(ColResizeDrag { col }, |_, _, _, cx| cx.new(|_| DragGhost)),
                    ),
            );
        }
        row.into_any_element()
    }
}
