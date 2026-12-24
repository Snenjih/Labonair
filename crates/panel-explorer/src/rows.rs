// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Row, inline-input and icon elements of the explorer tree.

use super::*;

pub(super) fn text_row(
    depth: usize,
    row_h: Pixels,
    text: &str,
    color: Hsla,
    cx: &App,
) -> gpui::AnyElement {
    div()
        .flex()
        .items_center()
        .h(row_h)
        .pl(px(8.0 + depth as f32 * INDENT))
        .pr_2()
        .text_size(labonair_ui_kit::ui_text(cx, 12.0))
        .text_color(color)
        .child(SharedString::from(text.to_string()))
        .into_any_element()
}

/// Resolve the active theme's icon for the inline file or folder row.
pub(super) fn inline_row_icon(
    name: &str,
    is_dir: bool,
    theme: &Entity<ThemeStore>,
    cx: &App,
) -> (SharedString, bool) {
    let (glyph, color_icons) = {
        let theme = theme.read(cx);
        let icon_theme = theme.icon_theme();
        (
            icon_for_path(icon_theme, name, is_dir, false),
            icon_theme.color_icons,
        )
    };
    (glyph, color_icons)
}

/// The inline create/rename text-field row. Rendered inside the `uniform_list`
/// closure, so it wires Escape through `view.update(..)` rather than a
/// `cx.listener` (which needs `&mut Context`).
pub(super) fn inline_input_row(
    depth: usize,
    row_h: Pixels,
    palette: Palette,
    glyph: SharedString,
    color_icons: bool,
    view: &Entity<ExplorerView>,
    field: &Option<Entity<InputState>>,
) -> gpui::AnyElement {
    let v = view.clone();
    let mut row = div()
        .flex()
        .flex_row()
        .items_center()
        .w_full()
        .h(row_h)
        .overflow_hidden()
        .pl(px(8.0 + depth as f32 * INDENT))
        .pr_2()
        .gap(px(4.0))
        .border_1()
        .border_color(palette.ring)
        .bg(palette.field_bg)
        .on_key_down(move |ev: &KeyDownEvent, window, cx| {
            if ev.keystroke.key == "escape" {
                v.update(cx, |this, cx| this.cancel_edit(window, cx));
                cx.stop_propagation();
            }
        });
    row = row.child(div().w(px(10.0)).flex_none());
    row = row.child(if color_icons {
        svg_artwork(glyph)
            .size(px(14.0))
            .flex_none()
            .into_any_element()
    } else {
        gpui::svg()
            .path(glyph)
            .size(px(14.0))
            .flex_none()
            .text_color(palette.muted)
            .into_any_element()
    });
    if let Some(field) = field {
        row = row.child(
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .child(text_input(field, palette)),
        );
    }
    row.into_any_element()
}

/// Turn one [`ExplorerRowData`] into an element. Free function so it can run
/// inside the `uniform_list` render closure (which only has `&mut Window,
/// &mut App`); every handler goes through `view.update(..)`.
pub(super) fn explorer_row_element(
    data: &ExplorerRowData,
    c: Palette,
    indent_guides: bool,
    view: &Entity<ExplorerView>,
    theme: &Entity<ThemeStore>,
    edit_field: &Option<Entity<InputState>>,
    cx: &mut App,
) -> gpui::AnyElement {
    let row_h = c.density_tokens().tree_row_height();
    match data {
        ExplorerRowData::PendingCreate { depth, is_dir } => {
            let (glyph, color_icons) = inline_row_icon("", *is_dir, theme, cx);
            inline_input_row(depth + 1, row_h, c, glyph, color_icons, view, edit_field)
        }
        ExplorerRowData::Rename {
            depth,
            name,
            is_dir,
            ..
        } => {
            let (glyph, color_icons) = inline_row_icon(name, *is_dir, theme, cx);
            inline_input_row(*depth, row_h, c, glyph, color_icons, view, edit_field)
        }
        ExplorerRowData::Loading { depth } => {
            text_row(*depth, row_h, "Loading\u{2026}", c.muted, cx)
        }
        ExplorerRowData::LoadMore { parent, depth } => {
            let id: SharedString = format!("more:{}", parent.display()).into();
            let v = view.clone();
            let p = parent.clone();
            button(id, c, ButtonVariant::Link, ButtonSize::Xs)
                .h(row_h)
                .pl(px(8.0 + (*depth as f32 + 1.0) * INDENT))
                .justify_start()
                .child("Load more\u{2026}")
                .on_click(move |_: &ClickEvent, _w, cx| {
                    v.update(cx, |this, cx| this.load_dir(p.clone(), true, cx));
                })
                .into_any_element()
        }
        ExplorerRowData::Entry {
            path,
            name,
            depth,
            is_dir,
            is_ignored,
            expanded,
            selected,
            cut,
            drop_target,
            drag,
            active_file,
            git,
            diag: _diag,
        } => {
            let (glyph, chevron, color_icons) = {
                // Not `view.read(..)`: sticky rows are built inside `render`, while the view is leased.
                let store = theme.read(cx);
                let it = store.icon_theme();
                (
                    icon_for_path(it, name, *is_dir, *expanded),
                    is_dir.then(|| chevron_icon_path(it, *expanded)),
                    it.color_icons,
                )
            };

            let id: SharedString = format!("row:{}", path.display()).into();
            let is_dir = *is_dir;
            let (cut, drop_target) = (*cut, *drop_target);

            let on_click = {
                let v = view.clone();
                let p = path.clone();
                move |ev: &ClickEvent, _window: &mut Window, cx: &mut App| {
                    let additive = ev.modifiers().secondary() || ev.modifiers().shift;
                    let peek = ev.click_count() < 2;
                    v.update(cx, |this, cx| {
                        this.select(p.clone(), additive, cx);
                        if additive {
                            return;
                        }
                        if is_dir {
                            this.toggle_expanded(p.clone(), cx);
                        } else {
                            this.dispatch_command(
                                command_provider::OPEN,
                                serde_json::json!({"path": path_argument(&p), "preview": peek}),
                                cx,
                            );
                        }
                    });
                }
            };
            let on_right = {
                let v = view.clone();
                let p = path.clone();
                move |ev: &MouseDownEvent, _w: &mut Window, cx: &mut App| {
                    v.update(cx, |this, cx| {
                        this.context_menu = Some((p.clone(), ev.position));
                        cx.notify();
                    });
                }
            };

            let drag = drag.clone();
            let over_v = view.clone();
            let over_p = path.clone();
            let drop_v = view.clone();
            let drop_p = path.clone();
            let ext_v = view.clone();
            let ext_p = path.clone();

            let mut tr = tree_row(id, c, SharedString::from(name.clone()))
                .depth(*depth)
                .indent_step(INDENT)
                .indent_guides(indent_guides)
                .chevron_path(chevron)
                .icon_path(Some(glyph))
                .color_icon(color_icons)
                .tooltip(SharedString::from(path.to_string_lossy().to_string()))
                .state(TreeRowState {
                    selected: *selected && !drop_target,
                    active_file: *active_file,
                    cut,
                    drop_target,
                    ..Default::default()
                })
                .on_click(on_click)
                .on_secondary_down(on_right);
            // Git status wins the label-tint channel + a trailing
            // status letter; otherwise ignored files stay muted.
            if let Some(ch) = git {
                if !cut {
                    tr = tr.label_tint(git_tint(*ch, &c));
                }
                // Folders only inherit their descendants' status: tint + dot.
                let mark = if is_dir { "●" } else { &ch.to_string() };
                tr = tr.trailing(
                    div()
                        .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                        .text_color(git_tint(*ch, &c))
                        .child(SharedString::from(mark.to_string())),
                );
            } else if *is_ignored && !cut {
                tr = tr.label_tint(c.muted);
            }
            tr.extra(move |mut row| {
                let Some(RowDrag { paths, label }) = drag else {
                    return row;
                };
                let drag_label: SharedString = label.into();
                row = row.on_drag(DraggedPaths { paths }, move |_, _, _, cx| {
                    cx.new(|_| DragPreview {
                        label: drag_label.clone(),
                        palette: c,
                    })
                });
                if is_dir {
                    row = row
                        .on_drag_move(move |_: &gpui::DragMoveEvent<DraggedPaths>, _w, cx| {
                            over_v.update(cx, |this, cx| {
                                if this.drop_target.as_deref() != Some(over_p.as_path()) {
                                    this.drop_target = Some(over_p.clone());
                                    cx.notify();
                                }
                            });
                        })
                        .on_drop(move |d: &DraggedPaths, _w, cx| {
                            drop_v.update(cx, |this, cx| {
                                this.drop_move(d.paths.clone(), drop_p.clone(), cx)
                            });
                        })
                        .on_drop(move |d: &ExternalPaths, _w, cx| {
                            ext_v.update(cx, |this, cx| {
                                this.drop_external(d.paths().to_vec(), ext_p.clone(), cx)
                            });
                        });
                }
                row
            })
            .into_any_element()
        }
    }
}
