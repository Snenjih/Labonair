// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Host and credential list pages.

use super::*;

impl HostManagerView {
    pub(super) fn render_host_list(&mut self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let visible = self.visible_hosts();
        let mut page = v_stack().gap(p.space(20.0));

        if let Some((user, host, port)) = self.quick_connect_target() {
            let label = format!("{user}@{host}:{port}");
            page = page.child(
                settings_group("hosts-quick", *p).row(
                    settings_row("quick-connect", *p, "Quick connect")
                        .description(SharedString::from(label))
                        .control(
                            icon_button_builder("quick-connect-go", *p, IconName::BoltOutlined)
                                .variant(ButtonVariant::Filled)
                                .size(ButtonSize::Xs)
                                .label("Connect")
                                .render()
                                .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                                    this.quick_connect(user.clone(), host.clone(), port, cx)
                                })),
                        ),
                ),
            );
        }

        // Running forwards live in the statusbar popover; this is only a link.
        page = page.child(
            settings_group("hosts-forwards-link", *p).row(
                settings_row("open-forwards", *p, "Open port forwards")
                    .description("Running forwards of all hosts, in the status bar")
                    .control(
                        button(
                            "open-forwards-go",
                            *p,
                            ButtonVariant::Outlined,
                            ButtonSize::Xs,
                        )
                        .child("Open")
                        .on_click(cx.listener(
                            |_this, _: &ClickEvent, _w, cx| {
                                labonair_commands::dispatch_user(
                                    cx,
                                    labonair_commands_core::CommandId::new("forwards::Manage"),
                                    serde_json::Value::Null,
                                );
                            },
                        )),
                    ),
            ),
        );

        if visible.is_empty() {
            let (message, hint) = if self.hosts.is_empty() {
                (
                    "No hosts yet",
                    "Add a host, or import the ones from your ~/.ssh/config.",
                )
            } else {
                ("No hosts match", "Try another search or group filter.")
            };
            let mut empty = v_stack()
                .items_center()
                .gap(p.space(6.0))
                .py(p.space(48.0))
                .child(
                    div()
                        .text_size(p.control_space(14.0))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(p.fg)
                        .child(message),
                )
                .child(
                    div()
                        .text_size(p.control_space(12.0))
                        .text_color(p.muted)
                        .child(hint),
                );
            if self.hosts.is_empty() {
                empty = empty.child(
                    div().pt(p.space(8.0)).child(
                        button("hosts-import", *p, ButtonVariant::Outlined, ButtonSize::Xs)
                            .child("Import from ~/.ssh/config")
                            .on_click(
                                cx.listener(|this, _: &ClickEvent, _w, cx| this.open_import(cx)),
                            ),
                    ),
                );
            }
            return page.child(empty).into_any_element();
        }

        let mut group = settings_group("hosts-list", *p);
        let count = visible.len();
        for (index, host) in visible.iter().enumerate() {
            group = group.row(self.host_row(host, index == 0, index + 1 == count, p, cx));
        }
        page.child(group).into_any_element()
    }

    pub(super) fn host_row(
        &self,
        host: &Host,
        first: bool,
        last: bool,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let data = self.host_row_data(host);
        let dot = self.status_dot(&host.id, p);
        let (id_click, id_menu, id_drop) = (host.id.clone(), host.id.clone(), host.id.clone());
        let accent = p.accent;
        div()
            .id(SharedString::from(format!("host-item-{}", host.id)))
            .flex()
            .items_center()
            .gap(p.space(12.0))
            .w_full()
            .min_h(p.control_space(56.0))
            .px(p.control_space(16.0))
            .py(p.control_space(8.0))
            .cursor_pointer()
            .hover(move |s| s.bg(accent))
            .map(|row| round_edges(row, first, last, p))
            .child(avatar(p, data.icon, 32.0))
            .child(
                v_stack()
                    .flex_1()
                    .min_w_0()
                    .child(
                        h_stack()
                            .items_center()
                            .gap(p.space(6.0))
                            .child(
                                div()
                                    .text_size(p.control_space(13.0))
                                    .text_color(p.fg)
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .child(SharedString::from(data.name.clone())),
                            )
                            .when(data.pin_to_top, |d| {
                                d.child(IconName::Pin.svg(p.muted).size(px(11.0)))
                            })
                            .when(!data.route.is_empty(), |d| {
                                // Muted route chip, same look as the loading-screen badge.
                                d.child(
                                    div()
                                        .px(p.space(6.0))
                                        .rounded_md()
                                        .border_1()
                                        .border_color(p.border)
                                        .text_size(p.control_space(11.0))
                                        .text_color(p.muted)
                                        .whitespace_nowrap()
                                        .child(SharedString::from(format!(
                                            "via {}",
                                            data.route.join(" \u{203a} ")
                                        ))),
                                )
                            }),
                    )
                    .child(
                        div()
                            .text_size(p.control_space(12.0))
                            .text_color(p.muted)
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(SharedString::from(data.subtitle.clone())),
                    ),
            )
            .child(
                h_stack()
                    .items_center()
                    .gap(p.space(8.0))
                    .flex_shrink_0()
                    .when(data.status != HostStatus::Disconnected, |d| {
                        d.child(
                            div()
                                .text_size(p.control_space(11.0))
                                .text_color(if data.status == HostStatus::Failed {
                                    p.error
                                } else {
                                    p.success
                                })
                                .child(data.status.label()),
                        )
                    })
                    .child(indicator(IndicatorSize::Sm, dot))
                    .child(IconName::ChevronRight.svg(p.muted).size(px(14.0))),
            )
            .on_click(cx.listener(move |_this, _: &ClickEvent, _w, cx| {
                labonair_commands::dispatch_user(
                    cx,
                    labonair_hosts::command_ids::HOST_EDIT,
                    serde_json::json!({"host": id_click.clone()}),
                );
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, _w, cx| {
                    this.host_menu = Some((id_menu.clone(), ev.position));
                    cx.notify();
                }),
            )
            .on_drag(
                DraggedHost {
                    id: host.id.clone(),
                },
                |_, _, _, cx| cx.new(|_| HostDragGhost),
            )
            .drag_over::<DraggedHost>(move |style, _, _, _| style.bg(accent))
            .on_drop(cx.listener(move |this, dragged: &DraggedHost, _w, cx| {
                this.reorder_hosts(&dragged.id, &id_drop, cx);
            }))
            .into_any_element()
    }

    pub(super) fn visible_credentials(&self) -> Vec<Credential> {
        let q = self.search.trim().to_lowercase();
        self.credentials
            .iter()
            .filter(|c| match self.cred_filter {
                None => true,
                Some(key) => (c.cred_type == "key") == key,
            })
            .filter(|c| q.is_empty() || c.name.to_lowercase().contains(&q))
            .cloned()
            .collect()
    }

    pub(super) fn render_cred_list(&mut self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let visible = self.visible_credentials();
        if visible.is_empty() {
            let (message, hint) = if self.credentials.is_empty() {
                (
                    "No credentials yet",
                    "A credential is a saved password or SSH key you can reuse across hosts.",
                )
            } else {
                ("No credentials match", "Try another search or filter.")
            };
            return v_stack()
                .items_center()
                .gap(p.space(6.0))
                .py(p.space(48.0))
                .child(
                    div()
                        .text_size(p.control_space(14.0))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(p.fg)
                        .child(message),
                )
                .child(
                    div()
                        .text_size(p.control_space(12.0))
                        .text_color(p.muted)
                        .child(hint),
                )
                .into_any_element();
        }
        let accent = p.accent;
        let mut group = settings_group("credentials-list", *p);
        let count = visible.len();
        for (index, credential) in visible.into_iter().enumerate() {
            let (first, last) = (index == 0, index + 1 == count);
            let used = self
                .hosts
                .iter()
                .filter(|h| h.credential_id.as_deref() == Some(credential.id.as_str()))
                .count();
            let id = credential.id.clone();
            group = group.row(
                div()
                    .id(SharedString::from(format!("cred-item-{}", credential.id)))
                    .flex()
                    .items_center()
                    .gap(p.space(12.0))
                    .w_full()
                    .min_h(p.control_space(56.0))
                    .px(p.control_space(16.0))
                    .py(p.control_space(8.0))
                    .cursor_pointer()
                    .hover(move |s| s.bg(accent))
                    .map(|row| round_edges(row, first, last, p))
                    .child(avatar(p, credential_icon(&credential), 32.0))
                    .child(
                        v_stack()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .text_size(p.control_space(13.0))
                                    .text_color(p.fg)
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .child(SharedString::from(credential.name.clone())),
                            )
                            .child(
                                div()
                                    .text_size(p.control_space(12.0))
                                    .text_color(p.muted)
                                    .child(SharedString::from(credential_subtitle(&credential))),
                            ),
                    )
                    .child(
                        h_stack()
                            .items_center()
                            .gap(p.space(8.0))
                            .flex_shrink_0()
                            .child(
                                div()
                                    .text_size(p.control_space(12.0))
                                    .text_color(p.muted)
                                    .child(SharedString::from(match used {
                                        0 => "Unused".to_string(),
                                        1 => "1 host".to_string(),
                                        n => format!("{n} hosts"),
                                    })),
                            )
                            .child(IconName::ChevronRight.svg(p.muted).size(px(14.0))),
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                        if let Some(c) = this.credentials.iter().find(|c| c.id == id).cloned() {
                            this.select_credential(&c, cx);
                        }
                    })),
            );
        }
        group.into_any_element()
    }
}
