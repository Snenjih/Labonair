// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Host groups: chips, creation, renaming and moving hosts between groups.

use crate::hosts::host_list::DraggedHost;
use crate::hosts::{FocusRegion, HostManagerView};
use gpui::prelude::FluentBuilder;
use gpui::{
    div, px, ClickEvent, Context, InteractiveElement, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, ParentElement, SharedString, StatefulInteractiveElement, Styled, Window,
};
use labonair_hosts::store as host_store;
use labonair_hosts::store::HostUpdateRequest;
use labonair_ui_kit::{
    button, caret, context_menu, icon_button_builder, ButtonSize, ButtonVariant, IconName,
    MenuItem, Palette,
};

impl HostManagerView {
    /// Move a host into (`Some(id)`) or out of (`None`) a group.
    fn move_host_to_group(&mut self, host_id: &str, group: Option<String>, cx: &mut Context<Self>) {
        let database = self.database.clone();
        let secrets = self.secrets.clone();
        let id = host_id.to_string();
        let jh = self.tokio.spawn(async move {
            host_store::hosts_update(
                &database,
                &secrets,
                HostUpdateRequest {
                    id,
                    name: None,
                    host_address: None,
                    port: None,
                    username: None,
                    auth_method: None,
                    private_key_path: None,
                    group_id: Some(group.unwrap_or_default()),
                    tags: None,
                    password: None,
                    sudo_password: None,
                    default_path_ssh: None,
                    default_path_sftp: None,
                    pin_to_top: None,
                    keep_alive_interval: None,
                    keep_alive_tries: None,
                    sort_order: None,
                    tunnels: None,
                    startup_snippet_id: None,
                    startup_snippet_mode: None,
                    credential_id: None,
                    jump_host_id: None,
                    notes: None,
                    icon: None,
                    block_agent_access: None,
                },
            )
            .await
        });
        cx.spawn(async move |this, cx| {
            let result = jh.await;
            let _ = this.update(cx, |this, cx| {
                match &result {
                    Ok(Ok(_)) => {}
                    Ok(Err(error)) => {
                        this.notify_error("Move host failed", error.to_string(), "hosts:move", cx)
                    }
                    Err(error) => {
                        this.notify_error("Move host failed", error.to_string(), "hosts:move", cx)
                    }
                }
                this.reload_list_only(cx)
            });
        })
        .detach();
    }

    fn create_group(&mut self, name: String, cx: &mut Context<Self>) {
        if name.trim().is_empty() {
            return;
        }
        let database = self.database.clone();
        let name = name.trim().to_string();
        let jh = self
            .tokio
            .spawn(async move { host_store::groups_create(&database, name, None, None).await });
        cx.spawn(async move |this, cx| {
            let result = jh.await;
            let _ = this.update(cx, |this, cx| {
                match &result {
                    Ok(Ok(_)) => {}
                    Ok(Err(error)) => this.notify_error(
                        "Create group failed",
                        error.to_string(),
                        "hosts:create-group",
                        cx,
                    ),
                    Err(error) => this.notify_error(
                        "Create group failed",
                        error.to_string(),
                        "hosts:create-group",
                        cx,
                    ),
                }
                this.reload(cx)
            });
        })
        .detach();
    }

    pub(crate) fn on_group_key(
        &mut self,
        ev: &KeyDownEvent,
        _w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &ev.keystroke;
        match ks.key.as_str() {
            "escape" => self.group_draft = None,
            "enter" => {
                if let Some(name) = self.group_draft.take() {
                    self.create_group(name, cx);
                }
            }
            _ => {
                if let Some(b) = self.group_draft.as_mut() {
                    if Self::edit_str(b, ks) {
                        self.blink.update(cx, |b, cx| b.pause(cx));
                    }
                }
            }
        }
        cx.stop_propagation();
        cx.notify();
    }

    pub(crate) fn render_group_chips(
        &self,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let c_accent = p.accent;
        let palette = *p;
        let chip = |id: &'static str,
                    label: String,
                    active: bool,
                    on_drop_group: Option<String>,
                    cx: &mut Context<Self>,
                    filter: Option<String>| {
            let mut el = button(
                id,
                palette,
                if active {
                    ButtonVariant::Filled
                } else {
                    ButtonVariant::Outlined
                },
                ButtonSize::Xs,
            )
            .child(SharedString::from(label))
            .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                this.group_filter = filter.clone();
                cx.notify();
            }));
            if let Some(gid) = on_drop_group {
                el = el
                    .drag_over::<DraggedHost>(move |s, _, _, _| s.border_color(c_accent))
                    .on_drop(cx.listener(move |this, dragged: &DraggedHost, _w, cx| {
                        let g = if gid.is_empty() {
                            None
                        } else {
                            Some(gid.clone())
                        };
                        this.move_host_to_group(&dragged.id, g, cx);
                    }));
            }
            el
        };

        let mut row = div().flex().flex_wrap().gap_1().items_center().child(chip(
            "chip-all",
            "All".to_string(),
            self.group_filter.is_none(),
            None,
            cx,
            None,
        ));
        let ungrouped = self.hosts.iter().filter(|h| h.group_id.is_none()).count();
        row = row.child(chip(
            "chip-ungrouped",
            format!("Ungrouped ({ungrouped})"),
            self.group_filter.as_deref() == Some(""),
            Some(String::new()),
            cx,
            Some(String::new()),
        ));
        for g in self.groups.clone() {
            let count = self
                .hosts
                .iter()
                .filter(|h| h.group_id.as_deref() == Some(g.id.as_str()))
                .count();
            let gid = g.id.clone();
            let gid_del = g.id.clone();
            let (gid_menu, gname_menu) = (g.id.clone(), g.name.clone());
            row = row.child(
                div()
                    .id(SharedString::from(format!("gchip-{}", g.id)))
                    .flex()
                    .items_center()
                    .gap_0p5()
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, ev: &MouseDownEvent, _w, cx| {
                            this.group_menu =
                                Some((gid_menu.clone(), gname_menu.clone(), ev.position));
                            cx.notify();
                        }),
                    )
                    .child(chip(
                        "chip-group",
                        format!("{} ({count})", g.name),
                        self.group_filter.as_deref() == Some(g.id.as_str()),
                        Some(gid.clone()),
                        cx,
                        Some(gid.clone()),
                    ))
                    .child(
                        icon_button_builder(
                            SharedString::from(format!("gdel-{gid_del}")),
                            *p,
                            IconName::Close,
                        )
                        .size(ButtonSize::IconXxs)
                        .tooltip("Delete group")
                        .render()
                        .on_click(cx.listener(
                            move |_this, _: &ClickEvent, _w, cx| {
                                labonair_commands::dispatch_user(
                                    cx,
                                    labonair_hosts::command_ids::HOST_DELETE_GROUP,
                                    serde_json::json!({"group": gid_del.clone()}),
                                );
                            },
                        )),
                    ),
            );
        }
        row.into_any_element()
    }

    fn rename_group(&mut self, id: String, name: String, cx: &mut Context<Self>) {
        let name = name.trim().to_string();
        if name.is_empty() {
            return;
        }
        let database = self.database.clone();
        let jh = self
            .tokio
            .spawn(async move { host_store::groups_update(&database, id, name).await });
        cx.spawn(async move |this, cx| {
            let result = jh.await;
            let _ = this.update(cx, |this, cx| {
                match &result {
                    Ok(Ok(_)) => {}
                    Ok(Err(error)) => this.notify_error(
                        "Rename group failed",
                        error.to_string(),
                        "hosts:rename-group",
                        cx,
                    ),
                    Err(error) => this.notify_error(
                        "Rename group failed",
                        error.to_string(),
                        "hosts:rename-group",
                        cx,
                    ),
                }
                this.reload(cx)
            });
        })
        .detach();
    }

    pub(crate) fn render_group_menu(
        &self,
        _p: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let (gid, gname, pos) = self.group_menu.clone()?;
        let view = cx.entity();
        let items = vec![
            MenuItem::new("gm-rename", "Rename Group")
                .icon(IconName::Pencil)
                .on_click({
                    let v = view.clone();
                    let (gid, gname) = (gid.clone(), gname.clone());
                    move |_, w, cx| {
                        let (gid, gname) = (gid.clone(), gname.clone());
                        v.update(cx, |this, cx| {
                            this.group_menu = None;
                            this.group_rename = Some((gid, gname));
                            w.focus(&this.group_rename_focus);
                            cx.notify();
                        });
                    }
                }),
            MenuItem::new("gm-del", "Delete Group")
                .icon(IconName::Trash)
                .destructive()
                .on_click({
                    let v = view.clone();
                    let gid = gid.clone();
                    move |_, _w, cx| {
                        v.update(cx, |this, _cx| {
                            this.group_menu = None;
                        });
                        labonair_commands::dispatch_user(
                            cx,
                            labonair_hosts::command_ids::HOST_DELETE_GROUP,
                            serde_json::json!({"group": gid.clone()}),
                        );
                    }
                }),
        ];
        let v = view.clone();
        Some(context_menu(
            pos,
            self.palette(cx),
            move |_w, cx| {
                v.update(cx, |this, cx| {
                    this.group_menu = None;
                    cx.notify();
                })
            },
            items,
        ))
    }

    pub(crate) fn render_group_rename(
        &self,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let (_, buf) = self.group_rename.as_ref()?;
        let show_caret =
            self.focused_region == Some(FocusRegion::GroupRename) && self.blink.read(cx).visible();
        Some(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(crate::theme::modal_scrim())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseDownEvent, _w, cx| {
                        this.group_rename = None;
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .track_focus(&self.group_rename_focus)
                        .key_context("HostGroupRename")
                        .on_key_down(cx.listener(Self::on_group_rename_key))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _: &MouseDownEvent, window, cx| {
                                // Explicit re-focus, not just `stop_propagation` — GPUI's
                                // automatic focus-on-click for `track_focus` and this
                                // listener share the same mouse-down dispatch pass, and
                                // `stop_propagation` aborts it before the automatic
                                // focus transfer runs, silently killing click-to-refocus.
                                window.focus(&this.group_rename_focus);
                                cx.stop_propagation();
                            }),
                        )
                        .flex()
                        .flex_col()
                        .gap_2()
                        .w(px(300.0))
                        .p_3()
                        .rounded_md()
                        .bg(p.card)
                        .border_1()
                        .border_color(p.border)
                        .child(
                            div()
                                .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                                .text_color(p.fg)
                                .child("Rename group"),
                        )
                        .child(
                            div()
                                .px_2()
                                .py_1()
                                .rounded_sm()
                                .border_1()
                                .border_color(p.accent)
                                .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                                .text_color(p.fg)
                                .flex()
                                .items_center()
                                .child(SharedString::from(buf.clone()))
                                .when(show_caret, |el| el.child(caret(p.fg, 12.0))),
                        ),
                )
                .into_any_element(),
        )
    }

    fn on_group_rename_key(
        &mut self,
        ev: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((gid, buf)) = self.group_rename.as_mut() else {
            return;
        };
        match ev.keystroke.key.as_str() {
            "enter" => {
                let (gid, name) = (gid.clone(), buf.clone());
                self.group_rename = None;
                self.rename_group(gid, name, cx);
            }
            "escape" => {
                self.group_rename = None;
                cx.notify();
            }
            "backspace" => {
                buf.pop();
                self.blink.update(cx, |b, cx| b.pause(cx));
                cx.notify();
            }
            _ => {
                if let Some(ch) = ev
                    .keystroke
                    .key_char
                    .as_ref()
                    .filter(|s| !s.is_empty() && !s.chars().any(|c| c.is_control()))
                {
                    buf.push_str(ch);
                    self.blink.update(cx, |b, cx| b.pause(cx));
                    cx.notify();
                }
            }
        }
    }
}
