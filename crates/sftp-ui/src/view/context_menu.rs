// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Right-click context menu of the browser panes.

use super::rows::*;
use crate::command_provider;
use crate::view::entries::Entry;
use crate::view::pane::EditKind;
use crate::view::pane_view::PaneColors;
use crate::view::{SftpView, Side};
use gpui::{div, App, Context, IntoElement, Window};
use labonair_ui_kit::{context_menu, IconName, MenuClick, MenuItem, Palette};
use serde_json::{json, Value};

/// A menu action against the SFTP view (wrapped into a [`MenuClick`]).
type SftpAct = Box<dyn Fn(&mut SftpView, &mut Context<SftpView>)>;

/// Open right-click menu: `(side, entry path)`.
pub(crate) struct Menu {
    pub(super) side: Side,
    pub(super) path: String,
    pub(super) is_dir: bool,
    /// Cursor anchor in window coordinates.
    pub(super) pos: gpui::Point<gpui::Pixels>,
}

impl SftpView {
    fn menu_entry(&self) -> Option<(Side, Entry)> {
        let m = self.menu.as_ref()?;
        let pane = match m.side {
            Side::Local => &self.local,
            Side::Remote => &self.remote,
        };
        pane.entries
            .iter()
            .find(|e| e.path == m.path)
            .map(|e| (m.side, e.clone()))
    }

    pub(crate) fn render_menu(&self, _c: PaneColors, cx: &mut Context<Self>) -> gpui::AnyElement {
        let Some(menu) = self.menu.as_ref() else {
            return div().into_any_element();
        };
        let side = menu.side;
        let pos = menu.pos;
        let has_entry = self.menu_entry().is_some();
        let (is_dir, is_remote) = (menu.is_dir, side == Side::Remote);
        let entry = self.menu_entry().map(|(_, e)| e);
        let view = cx.entity();

        let run = |f: SftpAct| -> MenuClick {
            let v = view.clone();
            Box::new(move |_ev, _w, cx| {
                v.update(cx, |this, cx| f(this, cx));
            })
        };

        let mut items: Vec<MenuItem> = Vec::new();
        if let Some(e) = entry.clone() {
            items.push(MenuItem::new("sftp-cm-open", "Open").on_click(run(Box::new(
                move |this, cx| {
                    this.menu = None;
                    this.activate(side, &e, true, cx);
                },
            ))));
            items.push(MenuItem::separator());
        }
        items.push(
            MenuItem::new("sftp-cm-newdir", "New Folder")
                .icon(IconName::Folder)
                .on_click(run(Box::new(move |this, cx| {
                    this.start_edit(side, EditKind::NewDir, cx)
                }))),
        );
        items.push(
            MenuItem::new("sftp-cm-newfile", "New File")
                .icon(IconName::File)
                .on_click(run(Box::new(move |this, cx| {
                    this.start_edit(side, EditKind::NewFile, cx)
                }))),
        );
        if has_entry {
            items.push(
                MenuItem::new("sftp-cm-rename", "Rename")
                    .icon(IconName::Pencil)
                    .on_click(run(Box::new(move |this, cx| {
                        this.start_edit(side, EditKind::Rename, cx)
                    }))),
            );
            let transfer_label = if is_remote {
                "Download to Local\u{2026}"
            } else {
                "Upload to Remote\u{2026}"
            };
            items.push(
                MenuItem::new("sftp-cm-transfer", transfer_label)
                    .icon(IconName::Download)
                    .on_click(run(Box::new(move |this, cx| {
                        if let Some((s, e)) = this.menu_entry() {
                            let dest = this.opposite_dir(s);
                            this.enqueue(s, vec![e.path], dest, cx);
                        }
                    }))),
            );
            items.push(MenuItem::separator());
            items.push(
                MenuItem::new("sftp-cm-copypath", "Copy Path")
                    .icon(IconName::Copy)
                    .on_click(run(Box::new(move |this, cx| {
                        if let Some((_, e)) = this.menu_entry() {
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(e.path));
                        }
                        this.menu = None;
                        cx.notify();
                    }))),
            );
            items.push(
                MenuItem::new("sftp-cm-copyname", "Copy Name")
                    .icon(IconName::Copy)
                    .on_click(run(Box::new(move |this, cx| {
                        if let Some((_, e)) = this.menu_entry() {
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(e.name));
                        }
                        this.menu = None;
                        cx.notify();
                    }))),
            );
        }
        if let Some(e) = entry.clone().filter(|_| is_remote) {
            let ep = e.clone();
            items.push(
                MenuItem::new("sftp-cm-perm", "Permissions\u{2026}").on_click(run(Box::new(
                    move |this, cx| this.open_perm_dialog(&ep, cx),
                ))),
            );
            let ep = e.clone();
            items.push(
                MenuItem::new("sftp-cm-props", "Properties\u{2026}")
                    .icon(IconName::Info)
                    .on_click(run(Box::new(move |this, cx| this.open_props(&ep, cx)))),
            );
            if !is_dir {
                let ep = e.clone();
                items.push(
                    MenuItem::new("sftp-cm-editremote", "Edit Remote File")
                        .icon(IconName::Pencil)
                        .on_click(run(Box::new(move |this, cx| {
                            this.menu = None;
                            this.dispatch_sftp_command(
                                command_provider::OPEN_REMOTE_FILE,
                                json!({ "path": ep.path.clone() }),
                                cx,
                            );
                            cx.notify();
                        }))),
                );
            }
        }
        // The target is the right-clicked entry, or — for a background
        // right-click — the pane's current directory (`menu.path`).
        let reveal_path = entry
            .as_ref()
            .map_or_else(|| menu.path.clone(), |e| e.path.clone());
        let cwd = match &entry {
            Some(e) if !e.is_dir => std::path::Path::new(&e.path)
                .parent()
                .map_or_else(|| menu.path.clone(), |p| p.to_string_lossy().to_string()),
            _ => reveal_path.clone(),
        };
        items.push(MenuItem::separator());
        if !is_remote {
            let v = view.clone();
            items.push(
                MenuItem::new("sftp-cm-reveal", "Reveal in Finder")
                    .icon(IconName::FolderOpen)
                    .on_click(move |_ev, _w, cx| {
                        cx.reveal_path(std::path::Path::new(&reveal_path));
                        v.update(cx, |this, cx| {
                            this.menu = None;
                            cx.notify();
                        });
                    }),
            );
        }
        items.push(
            MenuItem::new("sftp-cm-terminal", "Open Terminal Here")
                .icon(IconName::Terminal)
                .on_click(run(Box::new(move |this, cx| {
                    this.menu = None;
                    if is_remote {
                        let id = this.commands.new_ssh;
                        let args = json!({ "host": this.host_id.clone(), "cwd": cwd.clone() });
                        (this.commands.dispatch_app)(id, args, cx);
                    } else {
                        let id = this.commands.new_terminal;
                        (this.commands.dispatch_app)(id, json!({ "cwd": cwd.clone() }), cx);
                    }
                    cx.notify();
                }))),
        );
        items.push(MenuItem::separator());
        items.push(
            MenuItem::new("sftp-cm-refresh", "Refresh")
                .icon(IconName::RotateCw)
                .on_click(run(Box::new(move |this, cx| {
                    this.menu = None;
                    this.set_active_pane(side, cx);
                    this.dispatch_sftp_command(command_provider::REFRESH, Value::Null, cx);
                }))),
        );
        if has_entry {
            items.push(
                MenuItem::new("sftp-cm-delete", "Delete\u{2026}")
                    .icon(IconName::Trash)
                    .destructive()
                    .on_click({
                        let v = view.clone();
                        move |_ev, _w, cx| {
                            v.update(cx, |this, cx| {
                                let Some(menu) = this.menu.take() else { return };
                                this.dispatch_sftp_command(
                                    command_provider::DELETE,
                                    json!({ "side": side_key(menu.side), "paths": [menu.path] }),
                                    cx,
                                );
                                cx.notify();
                            });
                        }
                    }),
            );
        }

        let v = view.clone();
        let dismiss = move |_w: &mut Window, cx: &mut App| {
            v.update(cx, |this, cx| {
                this.menu = None;
                cx.notify()
            });
        };
        context_menu(
            pos,
            Palette::from_theme(self.theme.read(cx)),
            dismiss,
            items,
        )
    }
}
