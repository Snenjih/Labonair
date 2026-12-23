// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Free-standing row and drag-payload rendering for the two panes.

use super::context_menu::Menu;
use super::entries::{format_epoch, format_relative_epoch, Entry};
use super::pane_view::PaneColors;
use super::selection::{path_range, row_click_action, RowClick};
use super::*;

/// Minimal preview of the resize and reorder drags — the cursor does the work.
pub(super) struct DragGhost;

impl Render for DragGhost {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// Pointer-drag of a column header onto another header → reorder.
#[derive(Clone)]
pub(super) struct ColHeaderDrag {
    pub(super) col: SftpColumn,
}

/// Pointer-drag of a column header's right-edge grip → resize.
#[derive(Clone)]
pub(super) struct ColResizeDrag {
    pub(super) col: SftpColumn,
}

/// Pointer-drag of the grip between the local and remote panes → resize.
#[derive(Clone)]
pub(super) struct SplitDrag;

/// Which resize gesture is live between drag-start and the next mouse-up —
/// drives the one-shot settings persist at drag end (see [`SftpView::resizing`]).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ResizeKind {
    Column(SftpColumn),
    Split,
}

/// Per-frame render parameters shared by every row (the `uniform_list`
/// closure is `'static` and can't borrow the view).
#[derive(Clone)]
pub(super) struct RowRender {
    pub(super) side: Side,
    pub(super) row_h: gpui::Pixels,
    /// Floating panes get rounded rows; flush panes get square, edge-to-edge rows.
    pub(super) pane_layout: labonair_theme::PaneLayout,
    pub(super) pane_focused: bool,
    pub(super) zebra: bool,
    pub(super) relative_times: bool,
    pub(super) now: i64,
    pub(super) columns: Vec<(SftpColumn, gpui::Pixels)>,
    /// Destination paths of a just-completed drop — rendered with a brief
    /// landing highlight.
    pub(super) flashing: std::collections::BTreeSet<String>,
    /// Rows of this pane held by the live row drag.
    pub(super) lifted: std::collections::BTreeSet<String>,
}

/// Position and selection state of one rendered row.
pub(super) struct RowState {
    pub(super) index: usize,
    pub(super) selected: bool,
}

pub(super) fn side_key(side: Side) -> &'static str {
    match side {
        Side::Local => "L",
        Side::Remote => "R",
    }
}

/// One metadata cell's text for `entry`.
pub(super) fn column_cell_value(col: SftpColumn, entry: &Entry, rr: &RowRender) -> String {
    if entry.is_parent_link {
        return String::new();
    }
    match col {
        SftpColumn::Size => {
            if entry.is_dir {
                String::new()
            } else {
                format_bytes(entry.size)
            }
        }
        SftpColumn::Modified => {
            if rr.relative_times {
                format_relative_epoch(entry.modified_at, rr.now)
            } else {
                format_epoch(entry.modified_at)
            }
        }
        SftpColumn::Created => {
            if rr.relative_times {
                format_relative_epoch(entry.created_at, rr.now)
            } else {
                format_epoch(entry.created_at)
            }
        }
        SftpColumn::Permissions => entry.permissions.clone(),
        SftpColumn::Type => {
            if entry.is_dir || entry.is_symlink {
                "\u{2014}".to_string()
            } else {
                entry
                    .name
                    .rsplit_once('.')
                    .map(|(_, ext)| ext.to_lowercase())
                    .unwrap_or_else(|| "\u{2014}".to_string())
            }
        }
    }
}

/// Window-relative Y → row index (unclamped) for the marquee-select hit
/// test, via the `uniform_list`'s own `ScrollHandle` bounds/offset. Not
/// unit-tested: `ScrollHandle` bounds/offset are only populated by GPUI's
/// layout pass, not constructible in a plain unit test.
pub(super) fn row_index_raw(
    scroll: &UniformListScrollHandle,
    row_h: f32,
    y: gpui::Pixels,
) -> isize {
    let base = scroll.0.borrow().base_handle.clone();
    let local_y = f32::from(y) - f32::from(base.bounds().top()) - f32::from(base.offset().y);
    (local_y / row_h).floor() as isize
}

/// One virtualised file/folder row. Free function (not a `&self` method) so it
/// can be built inside the `uniform_list` render closure, which only gets
/// `&mut App`; handlers reach the view through `view.update(..)` — the same
/// shape as `panel-explorer`'s `explorer_row_element`.
pub(super) fn sftp_row_element(
    entry: &Entry,
    rr: &RowRender,
    state: RowState,
    c: PaneColors,
    view: &Entity<SftpView>,
    all_selected: &std::collections::BTreeSet<String>,
    cx: &mut App,
) -> gpui::AnyElement {
    let RowState { index, selected } = state;
    let side = rr.side;
    let is_up = entry.is_parent_link;

    let (glyph, color_icon): (SharedString, bool) = if entry.is_symlink && !is_up {
        (IconName::Link.path().into(), false)
    } else {
        let store = view.read(cx).theme.read(cx);
        let icon_theme = store.icon_theme();
        (
            icon_for_path(
                icon_theme,
                if entry.is_dir { "" } else { &entry.name },
                entry.is_dir,
                false,
            ),
            icon_theme.color_icons,
        )
    };
    let id: SharedString = format!("row:{}:{}", side_key(side), entry.path).into();

    // Zebra: tint every other *data* row (index 0 = first entry).
    let zebra_fill = (rr.zebra && !selected && index % 2 == 1).then_some(c.zebra);
    // A row whose path just received a dropped transfer gets a
    // brief landing highlight (cleared by `enqueue`'s spawned timer).
    let just_landed = !selected && rr.flashing.contains(&entry.path);
    let is_lifted = rr.lifted.contains(&entry.path);

    let on_click = {
        let v = view.clone();
        let entry = entry.clone();
        move |ev: &ClickEvent, _w: &mut Window, cx: &mut App| {
            let mods = ev.modifiers();
            let action = row_click_action(
                ev.click_count(),
                mods.secondary(),
                mods.shift,
                entry.is_parent_link,
            );
            v.update(cx, |this, cx| match action {
                RowClick::Toggle => {
                    let pane = this.pane(side);
                    pane.up_focused = false;
                    if !pane.selected.remove(&entry.path) {
                        pane.selected.insert(entry.path.clone());
                        pane.anchor = Some(entry.path.clone());
                    }
                    cx.notify();
                }
                RowClick::Extend => {
                    let pane = this.pane(side);
                    pane.up_focused = false;
                    let anchor = pane.anchor.clone().unwrap_or_else(|| entry.path.clone());
                    let visible: Vec<String> =
                        pane.visible().into_iter().map(|e| e.path.clone()).collect();
                    for p in path_range(&visible, &anchor, &entry.path) {
                        pane.selected.insert(p);
                    }
                    cx.notify();
                }
                RowClick::Select => this.activate(side, &entry, false, cx),
                RowClick::Open => this.activate(side, &entry, true, cx),
            });
        }
    };
    let on_right_click = {
        let v = view.clone();
        let path = entry.path.clone();
        let is_dir = entry.is_dir;
        move |ev: &MouseDownEvent, _w: &mut Window, cx: &mut App| {
            if is_up {
                return;
            }
            v.update(cx, |this, cx| {
                let pane = this.pane(side);
                pane.selected.clear();
                pane.selected.insert(path.clone());
                pane.anchor = Some(path.clone());
                this.menu = Some(Menu {
                    side,
                    path: path.clone(),
                    is_dir,
                    pos: ev.position,
                });
                cx.notify();
            });
        }
    };
    // Dragging a row that's part of the current multi-selection drags the
    // whole selection; dragging an unselected row drags just that row
    // (matches Finder/Explorer: dragging outside the selection replaces it
    // implicitly for the purpose of the drag).
    let drag_paths: Vec<String> = if selected && all_selected.len() > 1 {
        all_selected.iter().cloned().collect()
    } else {
        vec![entry.path.clone()]
    };
    let drag_view = view.clone();
    let drop_view = view.clone();
    let drop_dest = entry.path.clone();
    let entry_is_dir = entry.is_dir;
    let rr_row_h = rr.row_h;
    let rounded_rows = rr.pane_layout == labonair_theme::PaneLayout::Comfortable;
    let focused = rr.pane_focused;

    let cells_row = div()
        .flex()
        .items_center()
        .children(rr.columns.iter().enumerate().map(|(ci, (col, width))| {
            let text = column_cell_value(*col, entry, rr);
            // `.tooltip()` is a `StatefulInteractiveElement` method — needs
            // `.id()` first to become a `Stateful<Div>`.
            let mut cell = div()
                .id(SharedString::from(format!(
                    "sftp-cell-{}-{}-{}",
                    side_key(side),
                    entry.path,
                    ci
                )))
                .flex_shrink_0()
                .w(*width)
                .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                .text_color(c.palette.muted);
            if *col == SftpColumn::Permissions {
                cell = cell.font(labonair_ui_kit::code_font(cx));
            }
            // Relative time is a compact display value; the exact absolute
            // timestamp is a hover away rather than dropped entirely.
            if rr.relative_times && !is_up {
                let abs = match col {
                    SftpColumn::Modified => Some(format_epoch(entry.modified_at)),
                    SftpColumn::Created => Some(format_epoch(entry.created_at)),
                    _ => None,
                };
                if let Some(abs) = abs {
                    let abs = SharedString::from(abs);
                    cell =
                        cell.tooltip(move |window, cx| Tooltip::new(abs.clone()).build(window, cx));
                }
            }
            cell.child(SharedString::from(text)).into_any_element()
        }));

    // `TreeRow` only carries a single label colour (no italic channel) — the
    // symlink/`..` muted tint is kept; the italic styling
    // is not (accepted as a minor visual regression).
    let label_tint = (entry.is_symlink || is_up).then_some(c.palette.muted);
    // Dotfiles are only ever rendered when "show hidden" is on — dim the
    // whole row so they stay visually marked as hidden instead of blending
    // in with regular entries.
    let is_hidden = !is_up && entry.name.starts_with('.');

    tree_row(id, c.palette, SharedString::from(entry.name.clone()))
        .icon_path(Some(glyph))
        .color_icon(color_icon)
        .chevron(None)
        .trailing(cells_row)
        .when_some(label_tint, |row, tint| row.label_tint(tint))
        .on_click(on_click)
        .on_secondary_down(on_right_click)
        .extra(move |row| {
            let mut row = row.h(rr_row_h).when(rounded_rows, |row| row.rounded_md());
            if selected {
                row = row.bg(if focused { c.sel_focused } else { c.sel_idle });
            } else if just_landed {
                row = row.bg(c.palette.selected_accent.opacity(0.28));
            } else if let Some(fill) = zebra_fill {
                row = row.bg(fill);
            }
            if entry_is_dir {
                let drop_fill = c.drop;
                let ring = c.palette.primary.opacity(0.55);
                let internal_view = drop_view.clone();
                let external_view = drop_view;
                let internal_dest = drop_dest.clone();
                row = row
                    .drag_over::<SftpDrag>(move |style, drag, _w, _cx| {
                        if drag.from != side {
                            style.bg(drop_fill).border_1().border_color(ring)
                        } else {
                            style
                        }
                    })
                    .drag_over::<ExternalPaths>(move |style, _drag, _w, _cx| {
                        style.bg(drop_fill).border_1().border_color(ring)
                    })
                    .on_drop(move |d: &SftpDrag, _w, cx| {
                        let (from, paths) = (d.from, d.paths.clone());
                        let dest = internal_dest.clone();
                        internal_view
                            .update(cx, |this, cx| this.drop_rows(side, from, paths, dest, cx));
                    })
                    .on_drop(move |d: &ExternalPaths, _w, cx| {
                        let sources = d.paths().to_vec();
                        let dest = drop_dest.clone();
                        external_view
                            .update(cx, |this, cx| this.drop_external(side, sources, dest, cx));
                    });
            }
            if is_lifted {
                row = row.opacity(0.4);
            } else if is_hidden {
                row = row.opacity(0.55);
            }
            if !is_up {
                row = row.on_drag(
                    SftpDrag {
                        from: side,
                        paths: drag_paths,
                    },
                    move |drag, offset, _, cx| {
                        let view = drag_view.read(cx);
                        let entries = match side {
                            Side::Local => &view.local.entries,
                            Side::Remote => &view.remote.entries,
                        };
                        let ghost = RowDragGhost::new(
                            &drag.paths,
                            entries,
                            offset,
                            view.theme.read(cx),
                            Palette::from_theme(view.theme.read(cx)),
                        );
                        drag_view.update(cx, |this, cx| {
                            this.native_drag_declined = false;
                            cx.notify();
                        });
                        cx.new(|_| ghost)
                    },
                );
            }
            row
        })
        .into_any_element()
}

pub(super) fn text_center(msg: &str, color: gpui::Hsla, cx: &App) -> gpui::AnyElement {
    div()
        .flex_1()
        .flex()
        .items_center()
        .justify_center()
        .text_size(labonair_ui_kit::ui_text(cx, 12.0))
        .text_color(color)
        .child(SharedString::from(msg.to_string()))
        .into_any_element()
}

pub(super) fn dialog_btn(
    id: &'static str,
    label: &'static str,
    c: PaneColors,
    primary: bool,
) -> gpui::Stateful<gpui::Div> {
    let variant = if primary {
        ButtonVariant::Filled
    } else {
        ButtonVariant::Outlined
    };
    button(id, c.palette, variant, ButtonSize::Xs).child(label)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::Side;

    #[test]
    fn type_column_uses_extension() {
        let rr = RowRender {
            side: Side::Local,
            row_h: gpui::px(24.0),
            pane_layout: labonair_theme::PaneLayout::Comfortable,
            pane_focused: false,
            zebra: false,
            relative_times: false,
            now: 0,
            columns: vec![],
            flashing: std::collections::BTreeSet::new(),
            lifted: std::collections::BTreeSet::new(),
        };
        let mut e = Entry::parent_link("/".to_string());
        assert_eq!(column_cell_value(SftpColumn::Type, &e, &rr), "");
        e = Entry {
            is_parent_link: false,
            is_dir: false,
            ..e
        };
        e.name = "notes.MD".to_string();
        assert_eq!(column_cell_value(SftpColumn::Type, &e, &rr), "md");
        e.name = "README".to_string();
        assert_eq!(column_cell_value(SftpColumn::Type, &e, &rr), "\u{2014}");
    }
}
