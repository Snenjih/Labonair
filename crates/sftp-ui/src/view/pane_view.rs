// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Rendering of the view, one pane, its path bar and search row.

use super::drag_ghost::*;
use super::pane_layout;
use super::rows::*;
use crate::command_provider;
use crate::view::browser_prefs::split_ratio_from_drag;
use crate::view::connection::Conn;
use crate::view::context_menu::Menu;
use crate::view::pane::Pane;
use crate::view::paths::path_segments;
use crate::view::{SftpDrag, SftpView, Side};
use gpui::prelude::FluentBuilder;
use gpui::{
    div, px, ClickEvent, Context, ExternalPaths, InteractiveElement, IntoElement, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseUpEvent, ParentElement, Render, SharedString,
    StatefulInteractiveElement, Styled, Window,
};
use labonair_ui_kit::{
    button, caret, icon_button_builder, ButtonSize, ButtonVariant, IconName, Palette,
};
use serde_json::{json, Value};

/// The ui-kit [`Palette`] plus the translucent fills the panes derive from it.
#[derive(Clone, Copy)]
pub(crate) struct PaneColors {
    pub(super) palette: Palette,
    /// Neutral alternating-row fill (zebra striping).
    pub(super) zebra: gpui::Hsla,
    /// Drop-target tint of a pane body or folder row.
    pub(super) drop: gpui::Hsla,
    /// Surface of the column header.
    pub(super) colhead: gpui::Hsla,
    /// Row selection while the pane holds focus.
    pub(super) sel_focused: gpui::Hsla,
    /// Row selection while the pane is not the active one.
    pub(super) sel_idle: gpui::Hsla,
}

impl Render for SftpView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.tick_dialogs(cx);
        if !self.blink_focus_wired {
            self.blink_focus_wired = true;
            self._blink_focus_subs.push(cx.on_focus(
                &self.edit_focus.clone(),
                window,
                |this, _w, cx| {
                    this.edit_focused = true;
                    this.blink.update(cx, |b, cx| b.start(cx));
                },
            ));
            self._blink_focus_subs.push(cx.on_blur(
                &self.edit_focus.clone(),
                window,
                |this, _w, cx| {
                    this.edit_focused = false;
                    this.blink.update(cx, |b, cx| b.stop(cx));
                },
            ));
            self._blink_focus_subs.push(cx.on_focus(
                &self.dialog_focus.clone(),
                window,
                |this, _w, cx| {
                    this.dialog_focused = true;
                    this.blink.update(cx, |b, cx| b.start(cx));
                },
            ));
            self._blink_focus_subs.push(cx.on_blur(
                &self.dialog_focus.clone(),
                window,
                |this, _w, cx| {
                    this.dialog_focused = false;
                    this.blink.update(cx, |b, cx| b.stop(cx));
                },
            ));
            // Keep `active_pane` in sync with real keyboard focus so the
            // pane-body click-to-focus behaviour (from `track_focus`) also
            // drives the focus ring / arrow-key target, not just `Tab`.
            self._blink_focus_subs.push(cx.on_focus(
                &self.local_focus.clone(),
                window,
                |this, _w, cx| {
                    this.set_active_pane(Side::Local, cx);
                    cx.notify();
                },
            ));
            self._blink_focus_subs.push(cx.on_focus(
                &self.remote_focus.clone(),
                window,
                |this, _w, cx| {
                    this.set_active_pane(Side::Remote, cx);
                    cx.notify();
                },
            ));
        }
        let c = {
            let palette = Palette::from_theme(self.theme.read(cx));
            PaneColors {
                zebra: palette.fg.opacity(0.035),
                drop: palette.primary.opacity(0.16),
                colhead: palette.muted_bg.opacity(0.55),
                sel_focused: palette.primary.opacity(0.30),
                sel_idle: palette.fg.opacity(0.10),
                palette,
            }
        };

        let layout = self.pane_layout;
        let local = pane_layout::shows(layout, Side::Local)
            .then(|| self.render_pane(Side::Local, c, window, cx));
        let remote = pane_layout::shows(layout, Side::Remote)
            .then(|| self.render_pane(Side::Remote, c, window, cx));

        let probe = labonair_ui_kit::render_probe::enter("sftp", cx);
        let mut root = div()
            .id("sftp")
            .relative()
            .size_full()
            .flex()
            .flex_row()
            .bg(c.palette.bg)
            .text_color(c.palette.fg)
            // Marks the end of a resize drag: the debounced column-width and
            // split-ratio settings persist once here instead of on every
            // `on_drag_move` frame.
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _w, cx| {
                    if this.resizing.is_some() {
                        this.persist_resize(cx);
                        cx.notify();
                    }
                }),
            )
            .on_drag_move(
                cx.listener(|this, ev: &gpui::DragMoveEvent<SftpDrag>, window, cx| {
                    if this.native_drag_declined || ev.bounds.contains(&ev.event.position) {
                        return;
                    }
                    let drag = ev.drag(cx);
                    let (side, paths) = (drag.from, drag.paths.clone());
                    this.start_native_drag(side, &paths, window, cx);
                }),
            )
            .on_drag_move(
                cx.listener(|this, ev: &gpui::DragMoveEvent<SplitDrag>, _w, cx| {
                    let b = ev.bounds;
                    let width = f32::from(b.size.width);
                    let x = f32::from(ev.event.position.x - b.origin.x);
                    this.resize_split(split_ratio_from_drag(x, width), cx);
                }),
            )
            .children(match (local, remote) {
                (Some(local), Some(remote)) => vec![
                    pane_layout::pane_slot(self.split_ratio, local),
                    self.render_split_grip(c),
                    pane_layout::pane_slot(1.0 - self.split_ratio, remote),
                ],
                (single_local, single_remote) => single_local
                    .or(single_remote)
                    .map(|pane| pane_layout::pane_slot(1.0, pane))
                    .into_iter()
                    .collect(),
            });

        if matches!(self.conn, Conn::Error) {
            root = root.child(self.render_conn_error(c, cx));
        }
        if self.menu.is_some() {
            root = root.child(self.render_menu(c, cx));
        }
        if self.perm.is_some() {
            root = root.child(self.render_perm_dialog(c, cx));
        }
        if self.props.is_some() {
            root = root.child(self.render_props_dialog(c, cx));
        }
        if let Some(pending) = self.confirm_delete.as_ref() {
            root = root.child(self.render_delete_confirm(pending, c, cx));
        }
        root.children(probe)
    }
}

impl SftpView {
    fn render_pane(
        &self,
        side: Side,
        c: PaneColors,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let pane = match side {
            Side::Local => &self.local,
            Side::Remote => &self.remote,
        };
        let (label, count_label) = match side {
            Side::Local => ("LOCAL", format!("{} items", pane.visible().len())),
            Side::Remote => (
                "REMOTE",
                match &self.conn {
                    Conn::Ready => format!(
                        "{} \u{00b7} {} items",
                        self.host_label,
                        pane.visible().len()
                    ),
                    Conn::Connecting => format!("{} \u{00b7} connecting\u{2026}", self.host_label),
                    Conn::Error => format!("{} \u{00b7} offline", self.host_label),
                },
            ),
        };

        let is_active = self.active_pane == side;

        let header = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .px_3()
            .h(px(24.0))
            .bg(c.palette.sidebar)
            .border_t_2()
            .border_color(if is_active {
                c.palette.primary
            } else {
                gpui::transparent_black()
            })
            .child(
                div()
                    .text_size(labonair_ui_kit::ui_text(cx, 10.5))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(if is_active {
                        c.palette.fg
                    } else {
                        c.palette.muted
                    })
                    .child(label),
            )
            .child(
                div()
                    .text_size(labonair_ui_kit::ui_text(cx, 10.5))
                    .text_color(c.palette.muted)
                    .child(SharedString::from(count_label)),
            );

        // Row 2: up · path · search · refresh · hidden · (remote) term.
        let mut toolbar = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_1()
            .px_2()
            .h(px(30.0))
            .bg(c.palette.card)
            .border_t_1()
            .border_b_1()
            .border_color(c.palette.line_subtle)
            .child(self.tool_btn(
                side,
                "up",
                IconName::ArrowUp.svg(c.palette.muted),
                c,
                cx,
                |this, side, cx| this.go_up(side, cx),
            ))
            .child(self.render_path_bar(side, pane, c, cx))
            .child(
                icon_button_builder(
                    match side {
                        Side::Local => "sftp-local-search",
                        Side::Remote => "sftp-remote-search",
                    },
                    c.palette,
                    IconName::MagnifyingGlass,
                )
                .size(ButtonSize::IconXs)
                .selected(pane.search_open)
                .render()
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.toggle_search(side, cx);
                    if this.pane(side).search_open {
                        window.focus(&this.edit_focus);
                    }
                })),
            )
            .child(self.tool_btn(
                side,
                "reload",
                IconName::RotateCw.svg(c.palette.muted),
                c,
                cx,
                |this, side, cx| {
                    this.set_active_pane(side, cx);
                    this.dispatch_sftp_command(command_provider::REFRESH, Value::Null, cx)
                },
            ))
            .child(
                icon_button_builder(
                    match side {
                        Side::Local => "sftp-local-hidden",
                        Side::Remote => "sftp-remote-hidden",
                    },
                    c.palette,
                    if pane.show_hidden {
                        IconName::Eye
                    } else {
                        IconName::EyeOff
                    },
                )
                .size(ButtonSize::IconXs)
                .selected(pane.show_hidden)
                .render()
                .on_click(
                    cx.listener(move |this, _: &ClickEvent, _w, cx| this.toggle_hidden(side, cx)),
                ),
            );
        if side == Side::Remote {
            let hid = self.host_id.clone();
            toolbar = toolbar.child(
                button(
                    "sftp-remote-term",
                    c.palette,
                    ButtonVariant::Subtle,
                    ButtonSize::Xs,
                )
                .child(IconName::Terminal.svg(c.palette.muted).size(px(13.0)))
                .child("Term")
                .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                    let id = this.commands.new_ssh;
                    (this.commands.dispatch_app)(id, json!({ "host": hid.clone() }), cx);
                })),
            );
        }

        let toolbar = div()
            .flex()
            .flex_col()
            .child(header)
            .child(toolbar)
            .when(pane.search_open, |d| {
                d.child(self.render_search_row(side, pane, c, window, cx))
            });

        // Body
        let body: gpui::AnyElement = if side == Side::Remote {
            match &self.conn {
                Conn::Connecting => text_center("Connecting\u{2026}", c.palette.muted, cx),
                // The error screen covers the whole view (ADR 0004).
                Conn::Error => div().into_any_element(),
                Conn::Ready => self.render_list(side, pane, c, cx),
            }
        } else {
            self.render_list(side, pane, c, cx)
        };

        let bhandler_side = side;
        let drop_fill = c.drop;
        let pane_focus = match side {
            Side::Local => &self.local_focus,
            Side::Remote => &self.remote_focus,
        };
        // Drag feedback derives from GPUI's live drag: the other pane (the
        // only valid drop target) shows an "Upload/Download here" hint for
        // the whole drag, on top of the hover tint from `drag_over`.
        let accepts_drops = side == Side::Local || matches!(self.conn, Conn::Ready);
        let drop_hint = match dragging_side(cx) {
            Some(from) if from != side && accepts_drops => Some(match side {
                Side::Remote => ("Upload here", IconName::ArrowUp),
                Side::Local => ("Download here", IconName::Download),
            }),
            _ => None,
        };
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(toolbar)
            .child(
                div()
                    .id(match side {
                        Side::Local => "sftp-local-body",
                        Side::Remote => "sftp-remote-body",
                    })
                    .track_focus(pane_focus)
                    .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, window, cx| {
                        this.on_list_key(side, ev, window, cx)
                    }))
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, ev: &MouseDownEvent, _w, cx| {
                            // Right-click on empty space → menu anchored to the
                            // directory itself (new file / new folder only).
                            let path = match bhandler_side {
                                Side::Local => this.local.path.clone(),
                                Side::Remote => this.remote.path.clone(),
                            };
                            this.menu = Some(Menu {
                                side: bhandler_side,
                                path,
                                is_dir: true,
                                pos: ev.position,
                            });
                            cx.notify();
                        }),
                    )
                    // Directional drop-target highlight: the opposite pane
                    // tints + rings while a row-drag hovers it.
                    .drag_over::<SftpDrag>(move |style, drag, _w, _cx| {
                        if drag.from != bhandler_side {
                            style.bg(drop_fill)
                        } else {
                            style
                        }
                    })
                    .drag_over::<ExternalPaths>(move |style, _drag, _w, _cx| style.bg(drop_fill))
                    .on_drop(cx.listener(move |this, d: &SftpDrag, _w, cx| {
                        let dest = this.pane(bhandler_side).path.clone();
                        this.drop_rows(bhandler_side, d.from, d.paths.clone(), dest, cx);
                    }))
                    .on_drop(cx.listener(move |this, d: &ExternalPaths, _w, cx| {
                        let dest = this.pane(bhandler_side).path.clone();
                        this.drop_external(bhandler_side, d.paths().to_vec(), dest, cx);
                    }))
                    .child(body)
                    .when_some(drop_hint, |el, (label, icon)| {
                        el.child(
                            div()
                                .absolute()
                                .inset_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .items_center()
                                        .gap_1()
                                        .px_3()
                                        .py_2()
                                        .rounded_md()
                                        .bg(c.palette.card.opacity(0.92))
                                        .border_1()
                                        .border_color(c.palette.primary)
                                        .child(icon.svg(c.palette.primary).size(px(20.0)))
                                        .child(
                                            div()
                                                .text_size(labonair_ui_kit::ui_text(cx, 11.0))
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(c.palette.fg)
                                                .child(label),
                                        ),
                                ),
                        )
                    }),
            )
            .into_any_element()
    }

    // a click-to-edit path field (view + a `KeyDownEvent`-driven
    // edit box on click) — same shape as `panel-scm`'s `text_field` and the
    // settings-ui click-to-edit triggers; no `ui-kit` text-input primitive
    // fits this focus-toggling pattern, documented exception.
    fn render_path_bar(
        &self,
        side: Side,
        pane: &Pane,
        c: PaneColors,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        if pane.path_editing {
            let show_caret = self.edit_focused && self.blink.read(cx).visible();
            div()
                .id(match side {
                    Side::Local => "sftp-local-path",
                    Side::Remote => "sftp-remote-path",
                })
                .track_focus(&self.edit_focus)
                .flex_1()
                .flex()
                .items_center()
                .px_1()
                .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                .font(labonair_ui_kit::code_font(cx))
                .rounded_sm()
                .border_1()
                .border_color(c.palette.accent)
                .bg(c.palette.card)
                .child(SharedString::from(pane.path_buffer.clone()))
                .when(show_caret, |d| d.child(caret(c.palette.fg, 12.0)))
                .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, _w, cx| {
                    this.on_path_key(side, ev, cx)
                }))
                .into_any_element()
        } else {
            // Clickable breadcrumb segments (one per path component) instead
            // of a single-line text field — the free-text editor above
            // remains reachable via the trailing pencil button.
            let segments = path_segments(&pane.path);
            let last_idx = segments.len().saturating_sub(1);
            let crumbs = div()
                .id(match side {
                    Side::Local => "sftp-local-pathview",
                    Side::Remote => "sftp-remote-pathview",
                })
                .flex_1()
                .flex()
                .items_center()
                .px_1()
                .overflow_hidden()
                .children(
                    segments
                        .into_iter()
                        .enumerate()
                        .map(|(i, (label, seg_path))| {
                            let is_last = i == last_idx;
                            let crumb = button(
                                SharedString::from(format!("sftp-crumb-{}-{}", side_key(side), i)),
                                c.palette,
                                ButtonVariant::Transparent,
                                ButtonSize::Xxs,
                            )
                            .font(labonair_ui_kit::code_font(cx))
                            .when(is_last, |b| b.text_color(c.palette.fg))
                            .child(SharedString::from(label))
                            .when(!is_last, |b| {
                                b.on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                                    this.navigate(side, seg_path.clone(), cx);
                                }))
                            });
                            if is_last {
                                crumb.into_any_element()
                            } else {
                                div()
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .child(crumb)
                                    .child(
                                        IconName::ChevronRight.svg(c.palette.muted).size(px(10.0)),
                                    )
                                    .into_any_element()
                            }
                        }),
                )
                .into_any_element();

            div()
                .flex_1()
                .flex()
                .items_center()
                .gap(px(2.0))
                .child(crumbs)
                .child(
                    icon_button_builder(
                        match side {
                            Side::Local => "sftp-local-path-edit",
                            Side::Remote => "sftp-remote-path-edit",
                        },
                        c.palette,
                        IconName::Pencil,
                    )
                    .size(ButtonSize::IconXxs)
                    .tooltip("Edit path")
                    .render()
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, window, cx| {
                            let p = match side {
                                Side::Local => &mut this.local,
                                Side::Remote => &mut this.remote,
                            };
                            p.path_buffer = p.path.clone();
                            p.path_editing = true;
                            window.focus(&this.edit_focus);
                            cx.notify();
                        },
                    )),
                )
                .into_any_element()
        }
    }

    /// Inline name-filter box shown under the toolbar when search is toggled.
    fn render_search_row(
        &self,
        side: Side,
        pane: &Pane,
        c: PaneColors,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let q = pane.search_query.clone();
        let focused = self.edit_focus.is_focused(window);
        let show_caret = focused && self.blink.read(cx).visible();
        let mut field =
            div()
                .id(match side {
                    Side::Local => "sftp-local-searchbox",
                    Side::Remote => "sftp-remote-searchbox",
                })
                .track_focus(&self.edit_focus)
                .flex_1()
                .flex()
                .items_center()
                .px_1()
                .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                .rounded_sm()
                .border_1()
                .border_color(c.palette.accent)
                .bg(c.palette.card)
                .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, _w, cx| {
                    this.on_search_key(side, ev, cx)
                }));
        if !q.is_empty() {
            field = field.child(
                div()
                    .text_color(c.palette.fg)
                    .child(SharedString::from(q.clone())),
            );
        }
        if show_caret {
            field = field.child(caret(c.palette.fg, 12.0));
        }
        if q.is_empty() {
            field = field.child(
                div()
                    .when(focused, |d| d.pl(px(4.0)))
                    .text_color(c.palette.muted)
                    .child("Filter by name\u{2026}"),
            );
        }
        div()
            .flex()
            .flex_row()
            .items_center()
            .px_2()
            .py(px(2.0))
            .border_b_1()
            .border_color(c.palette.border)
            .child(field)
            .into_any_element()
    }

    fn tool_btn(
        &self,
        side: Side,
        id: &'static str,
        glyph: impl IntoElement,
        c: PaneColors,
        cx: &mut Context<Self>,
        handler: impl Fn(&mut Self, Side, &mut Context<Self>) + 'static,
    ) -> impl IntoElement {
        button(id, c.palette, ButtonVariant::Subtle, ButtonSize::IconXs)
            .child(glyph)
            .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| handler(this, side, cx)))
    }
}
