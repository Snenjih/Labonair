// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Host list: sorting, search, drag reordering and the host context menu.

use super::HostStatus;
use crate::hosts::host_form::host_icon;
use crate::hosts::{dispatch_host_open_command, HostManagerView};
use gpui::{
    div, px, App, AppContext, Context, Entity, IntoElement, KeyDownEvent, Render, Styled, Window,
};
use labonair_hosts::{store as host_store, Host, ReorderItem};
use labonair_ui_kit::{context_menu, text_field, IconName, InputEvent, MenuItem, Palette};

/// Drag payload for reordering host list items / dropping them onto a group
/// filter chip.
#[derive(Debug, Clone)]
pub(super) struct DraggedHost {
    pub(super) id: String,
}

/// Minimal drag ghost for a host row.
pub(super) struct HostDragGhost;

impl Render for HostDragGhost {
    fn render(&mut self, _w: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().w(px(180.0)).h(px(2.0))
    }
}

/// Per-row data of one host row — see [`HostManagerView::host_row_data`].
pub(super) struct HostRowData {
    pub(super) name: String,
    pub(super) subtitle: String,
    pub(super) icon: IconName,
    pub(super) pin_to_top: bool,
    pub(super) status: HostStatus,
    /// Jump route names, outermost first (empty = direct).
    pub(super) route: Vec<String>,
}

/// Host-list sort order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum HostSort {
    LastConnected,
    NameAsc,
    NameDesc,
}

impl HostSort {
    pub(crate) fn label(self) -> &'static str {
        match self {
            HostSort::LastConnected => "Last connected",
            HostSort::NameAsc => "A \u{2192} Z",
            HostSort::NameDesc => "Z \u{2192} A",
        }
    }
}

impl HostManagerView {
    /// Persist a new sort order that places `dragged` immediately before
    /// `target` in the current visible list, then reload.
    pub(crate) fn reorder_hosts(&mut self, dragged: &str, target: &str, cx: &mut Context<Self>) {
        if dragged == target {
            return;
        }
        let mut order: Vec<String> = self.visible_hosts().into_iter().map(|h| h.id).collect();
        let Some(from) = order.iter().position(|id| id == dragged) else {
            return;
        };
        let id = order.remove(from);
        let Some(to) = order.iter().position(|x| x == target) else {
            return;
        };
        order.insert(to, id);
        let items: Vec<ReorderItem> = order
            .iter()
            .enumerate()
            .map(|(i, id)| ReorderItem {
                id: id.clone(),
                sort_order: i as i64,
            })
            .collect();
        let database = self.database.clone();
        let jh = self
            .tokio
            .spawn(async move { host_store::hosts_reorder(&database, items).await });
        cx.spawn(async move |this, cx| {
            let result = jh.await;
            let _ = this.update(cx, |this, cx| {
                match &result {
                    Ok(Ok(_)) => {}
                    Ok(Err(error)) => this.notify_error(
                        "Reorder hosts failed",
                        error.to_string(),
                        "hosts:reorder",
                        cx,
                    ),
                    Err(error) => this.notify_error(
                        "Reorder hosts failed",
                        error.to_string(),
                        "hosts:reorder",
                        cx,
                    ),
                }
                this.reload_list_only(cx)
            });
        })
        .detach();
    }

    pub(crate) fn on_search_key(
        &mut self,
        ev: &KeyDownEvent,
        _w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if ev.keystroke.key == "escape" {
            if !self.search.is_empty() {
                self.search.clear();
                if let Some(input) = self.search_input.clone() {
                    input.update(cx, |state, cx| state.set_value(String::new(), _w, cx));
                }
                cx.notify();
            }
            cx.stop_propagation();
        }
    }

    pub(crate) fn ensure_search_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search_input.is_some() {
            return;
        }
        let input =
            cx.new(|cx| text_field(window, cx).placeholder("Find a host or type user@hostname…"));
        let subscription =
            cx.subscribe(&input, |this, input, event: &InputEvent, cx| match event {
                InputEvent::Change => {
                    this.search = input.read(cx).value().to_string();
                    cx.notify();
                }
                InputEvent::Focus => {
                    this.search_input_focused = true;
                    cx.notify();
                }
                InputEvent::Blur => {
                    this.search_input_focused = false;
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {
                    if let Some((user, host, port)) = this.quick_connect_target() {
                        this.quick_connect(user, host, port, cx);
                    }
                    cx.stop_propagation();
                }
            });
        self.search_input = Some(input);
        self._search_input_subscription = Some(subscription);
    }

    /// Hosts after search filter, group-filter chip, and sort are applied.
    pub(crate) fn visible_hosts(&self) -> Vec<Host> {
        let q = self.search.trim().to_lowercase();
        let mut v: Vec<Host> = self
            .hosts
            .iter()
            .filter(|h| match &self.group_filter {
                None => true,
                Some(g) if g.is_empty() => h.group_id.is_none(),
                Some(g) => h.group_id.as_deref() == Some(g.as_str()),
            })
            .filter(|h| {
                q.is_empty()
                    || h.name.to_lowercase().contains(&q)
                    || h.host_address.to_lowercase().contains(&q)
                    || h.username.to_lowercase().contains(&q)
            })
            .cloned()
            .collect();
        match self.sort {
            HostSort::LastConnected => v.sort_by(|a, b| {
                b.pin_to_top
                    .cmp(&a.pin_to_top)
                    .then(b.last_connected_at.cmp(&a.last_connected_at))
                    .then(a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            }),
            HostSort::NameAsc => v.sort_by_key(|h| h.name.to_lowercase()),
            HostSort::NameDesc => v.sort_by_key(|h| std::cmp::Reverse(h.name.to_lowercase())),
        }
        v
    }

    /// Display snapshot of a `visible_hosts()` row.
    pub(super) fn host_row_data(&self, host: &Host) -> HostRowData {
        HostRowData {
            name: host.name.clone(),
            subtitle: format!("{}@{}:{}", host.username, host.host_address, host.port),
            icon: host_icon(host.icon.as_deref()),
            pin_to_top: host.pin_to_top,
            status: self.status_of(&host.id),
            route: self.route_labels(&host.id),
        }
    }

    pub(crate) fn render_host_menu(
        &self,
        _p: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let (id, pos) = self.host_menu.clone()?;
        let view = cx.entity();
        let close = |v: &Entity<Self>, cx: &mut App| {
            v.update(cx, |this, cx| {
                this.host_menu = None;
                cx.notify();
            })
        };
        let items = vec![
            MenuItem::new("hm-ssh", "Connect SSH")
                .icon(IconName::Terminal)
                .on_click({
                    let v = view.clone();
                    let id = id.clone();
                    move |_, _w, cx| {
                        let id = id.clone();
                        v.update(cx, |this, cx| {
                            this.host_menu = None;
                            dispatch_host_open_command(id, false, cx);
                        });
                    }
                }),
            MenuItem::new("hm-sftp", "Open SFTP")
                .icon(IconName::Folder)
                .on_click({
                    let v = view.clone();
                    let id = id.clone();
                    move |_, _w, cx| {
                        let id = id.clone();
                        v.update(cx, |this, cx| {
                            this.host_menu = None;
                            dispatch_host_open_command(id, true, cx);
                        });
                    }
                }),
            MenuItem::separator(),
            MenuItem::new("hm-edit", "Edit")
                .icon(IconName::Pencil)
                .on_click({
                    let v = view.clone();
                    let id = id.clone();
                    move |_, _w, cx| {
                        v.update(cx, |this, _cx| {
                            this.host_menu = None;
                        });
                        labonair_commands::dispatch_user(
                            cx,
                            labonair_hosts::command_ids::HOST_EDIT,
                            serde_json::json!({"host": id.clone()}),
                        );
                    }
                }),
            MenuItem::new("hm-dup", "Duplicate")
                .icon(IconName::Copy)
                .on_click({
                    let v = view.clone();
                    let id = id.clone();
                    move |_, _w, cx| {
                        v.update(cx, |this, _cx| {
                            this.host_menu = None;
                        });
                        labonair_commands::dispatch_user(
                            cx,
                            labonair_hosts::command_ids::HOST_DUPLICATE,
                            serde_json::json!({"host": id.clone()}),
                        );
                    }
                }),
            MenuItem::new("hm-export", "Export to SSH Config").on_click({
                let v = view.clone();
                let id = id.clone();
                move |_, _w, cx| {
                    let id = id.clone();
                    v.update(cx, |this, cx| {
                        this.host_menu = None;
                        this.export_host(id, cx);
                    });
                }
            }),
            MenuItem::separator(),
            MenuItem::new("hm-del", "Delete")
                .icon(IconName::Trash)
                .destructive()
                .on_click({
                    let v = view.clone();
                    let id = id.clone();
                    move |_, _w, cx| {
                        v.update(cx, |this, _cx| {
                            this.host_menu = None;
                        });
                        labonair_commands::dispatch_user(
                            cx,
                            labonair_hosts::command_ids::HOST_DELETE,
                            serde_json::json!({"host": id.clone()}),
                        );
                    }
                }),
        ];
        let v = view.clone();
        Some(context_menu(
            pos,
            self.palette(cx),
            move |_w, cx| close(&v, cx),
            items,
        ))
    }
}
