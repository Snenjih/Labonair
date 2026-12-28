// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Inline rename / new entry editing and the path and search text inputs.

use crate::command_provider;
use crate::view::pane::{EditKind, EditSlot};
use crate::view::pane_view::PaneColors;
use crate::view::paths::{join_path, sanitize_entry_name};
use crate::view::{SftpView, Side};
use gpui::prelude::FluentBuilder;
use gpui::{
    div, px, Context, InteractiveElement, IntoElement, KeyDownEvent, ParentElement, SharedString,
    Styled,
};
use labonair_filesystem::mutate;
use labonair_ui_kit::caret;
use serde_json::json;

pub(crate) fn printable(ks: &gpui::Keystroke, key: &str) -> Option<String> {
    ks.key_char
        .clone()
        .filter(|s| !s.is_empty() && !s.chars().any(|c| c.is_control()))
        .or_else(|| (key.chars().count() == 1).then(|| key.to_string()))
}

impl SftpView {
    pub(crate) fn start_edit(&mut self, side: Side, kind: EditKind, cx: &mut Context<Self>) {
        self.menu = None;
        self.set_active_pane(side, cx);
        let (buffer, orig) = match kind {
            EditKind::Rename => {
                let sel = self.pane(side).selected.iter().next().cloned();
                let Some(sel) = sel else { return };
                let name = std::path::Path::new(&sel)
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default();
                (name, Some(sel))
            }
            _ => (String::new(), None),
        };
        let pane = self.pane(side);
        pane.edit_buffer = buffer;
        pane.edit = Some(EditSlot { kind, orig });
        cx.notify();
    }

    fn cancel_edit(&mut self, side: Side, cx: &mut Context<Self>) {
        self.pane(side).edit = None;
        cx.notify();
    }

    fn commit_edit(&mut self, side: Side, cx: &mut Context<Self>) {
        let (kind, orig, raw, dir) = {
            let pane = self.pane(side);
            let Some(slot) = pane.edit.as_ref() else {
                return;
            };
            (
                slot.kind,
                slot.orig.clone(),
                pane.edit_buffer.clone(),
                pane.path.clone(),
            )
        };
        let Some(name) = sanitize_entry_name(&raw) else {
            self.notify_error(
                "Invalid SFTP name",
                "Names cannot be empty, '.', '..', or contain path separators.".to_string(),
                format!("sftp:invalid-name:{side:?}"),
                cx,
            );
            cx.notify();
            return;
        };
        self.pane(side).edit = None;

        match kind {
            EditKind::Rename => {
                let Some(path) = orig else { return };
                self.dispatch_sftp_command(
                    command_provider::RENAME,
                    json!({ "path": path, "name": name }),
                    cx,
                );
                cx.notify();
                return;
            }
            EditKind::NewDir => {
                self.dispatch_sftp_command(
                    command_provider::MKDIR,
                    json!({ "path": join_path(&dir, &name) }),
                    cx,
                );
                cx.notify();
                return;
            }
            EditKind::NewFile => {}
        }

        let Some(handle) = self.sftp_handle.clone() else {
            return;
        };
        let browser = self.sftp_browser.clone();
        if kind != EditKind::NewFile {
            return;
        }
        match side {
            Side::Remote => {
                let path = join_path(&dir, &name);
                let jh = self.tokio.spawn(async move {
                    browser
                        .create_file(handle, path)
                        .await
                        .map_err(|e| e.to_string())
                });
                self.after_remote_op(jh, side, cx);
            }
            Side::Local => {
                let dir2 = dir.clone();
                let name2 = name.clone();
                cx.spawn(async move |this, cx| {
                    let res = cx
                        .background_executor()
                        .spawn(async move { mutate::create_file_sync(&join_path(&dir2, &name2)) })
                        .await;
                    let _ = this.update(cx, |this, cx| {
                        if let Err(e) = res {
                            this.notify_operation_error(
                                "Local file operation failed",
                                e,
                                format!("sftp:local-operation:{}", this.local.path),
                                cx,
                            );
                        }
                        this.load_local(cx);
                    });
                })
                .detach();
            }
        }
    }

    pub(super) fn after_remote_op(
        &mut self,
        jh: tokio::task::JoinHandle<Result<(), String>>,
        side: Side,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            let res = jh.await.unwrap_or_else(|e| Err(e.to_string()));
            let _ = this.update(cx, |this, cx| {
                if let Err(e) = res {
                    this.notify_operation_error(
                        "Remote file operation failed",
                        e,
                        format!("sftp:remote-operation:{side:?}"),
                        cx,
                    );
                }
                this.reload(side, cx);
            });
        })
        .detach();
    }

    fn on_edit_key(&mut self, side: Side, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        match ks.key.as_str() {
            "escape" => self.cancel_edit(side, cx),
            "enter" => self.commit_edit(side, cx),
            "backspace" => {
                self.pane(side).edit_buffer.pop();
                self.blink.update(cx, |b, cx| b.pause(cx));
                cx.notify();
            }
            key => {
                if ks.modifiers.platform || ks.modifiers.control || ks.modifiers.alt {
                    return;
                }
                if let Some(ch) = printable(ks, key) {
                    self.pane(side).edit_buffer.push_str(&ch);
                    self.blink.update(cx, |b, cx| b.pause(cx));
                    cx.notify();
                }
            }
        }
        cx.stop_propagation();
    }

    pub(crate) fn on_path_key(&mut self, side: Side, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        match ks.key.as_str() {
            "escape" => {
                self.pane(side).path_editing = false;
                cx.notify();
            }
            "enter" => {
                let p = self.pane(side).path_buffer.clone();
                if !p.trim().is_empty() {
                    self.navigate(side, p.trim().to_string(), cx);
                }
            }
            "backspace" => {
                self.pane(side).path_buffer.pop();
                self.blink.update(cx, |b, cx| b.pause(cx));
                cx.notify();
            }
            key => {
                if ks.modifiers.platform || ks.modifiers.control || ks.modifiers.alt {
                    return;
                }
                if let Some(ch) = printable(ks, key) {
                    self.pane(side).path_buffer.push_str(&ch);
                    self.blink.update(cx, |b, cx| b.pause(cx));
                    cx.notify();
                }
            }
        }
        cx.stop_propagation();
    }

    pub(crate) fn on_search_key(&mut self, side: Side, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        match ks.key.as_str() {
            "escape" => {
                let pane = self.pane(side);
                pane.search_open = false;
                pane.search_query.clear();
                cx.notify();
            }
            "backspace" => {
                self.pane(side).search_query.pop();
                self.blink.update(cx, |b, cx| b.pause(cx));
                cx.notify();
            }
            key => {
                if ks.modifiers.platform || ks.modifiers.control || ks.modifiers.alt {
                    return;
                }
                if let Some(ch) = printable(ks, key) {
                    self.pane(side).search_query.push_str(&ch);
                    self.blink.update(cx, |b, cx| b.pause(cx));
                    cx.notify();
                }
            }
        }
        cx.stop_propagation();
    }

    pub(crate) fn render_inline_input(
        &self,
        side: Side,
        c: PaneColors,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let buffer = match side {
            Side::Local => self.local.edit_buffer.clone(),
            Side::Remote => self.remote.edit_buffer.clone(),
        };
        let show_caret = self.edit_focused && self.blink.read(cx).visible();
        div()
            .flex()
            .flex_row()
            .items_center()
            .px_2()
            .py(px(1.0))
            .child(
                div()
                    .id("sftp-inline-input")
                    .track_focus(&self.edit_focus)
                    .flex_1()
                    .flex()
                    .items_center()
                    .px_1()
                    .text_size(labonair_ui_kit::ui_text(cx, 14.0))
                    .rounded_sm()
                    .border_1()
                    .border_color(c.palette.accent)
                    .bg(c.palette.card)
                    .child(SharedString::from(buffer))
                    .when(show_caret, |d| d.child(caret(c.palette.fg, 14.0)))
                    .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, _w, cx| {
                        this.on_edit_key(side, ev, cx)
                    })),
            )
    }
}
