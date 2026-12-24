// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Snippet list, rows and shared field widgets.

use super::*;

impl SnippetsView {
    // ── rendering ─────────────────────────────────────────────────────────

    /// Text editing is still routed by the view-level `on_key` handler, keyed
    /// by `Field`; the UI kit owns the shared field surface and compact size.
    pub(super) fn text_field(
        &self,
        id: &'static str,
        field: Field,
        value: &str,
        placeholder: &'static str,
        c: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let active = self.active_field == Some(field);
        let empty = value.is_empty();
        let show_caret = active && self.blink.read(cx).visible();
        text_field_surface_sized(
            id,
            c,
            if active {
                TextFieldState::Focused
            } else {
                TextFieldState::Normal
            },
            TextFieldSize::Compact,
            div()
                .w_full()
                .min_w_0()
                .flex()
                .items_center()
                .text_size(labonair_ui_kit::ui_text(cx, 11.0))
                .text_color(if empty { c.muted } else { c.sidebar_fg })
                .whitespace_normal()
                .child(SharedString::from(if empty {
                    placeholder.to_string()
                } else {
                    value.to_string()
                }))
                .when(show_caret, |d| {
                    d.child(labonair_ui_kit::caret(c.sidebar_fg, 12.0))
                }),
        )
        .on_click(cx.listener(move |this, _: &ClickEvent, w, cx| {
            cx.stop_propagation();
            this.active_field = Some(field);
            w.focus(&this.focus);
            this.blink.update(cx, |b, cx| b.pause(cx));
            cx.notify();
        }))
    }

    pub(super) fn form_text_field(
        &self,
        id: &'static str,
        field: Field,
        c: Palette,
    ) -> gpui::AnyElement {
        let Some(input) = self.form_inputs.get(&field) else {
            return div().into_any_element();
        };
        let state = if self.active_field == Some(field) {
            TextFieldState::Focused
        } else {
            TextFieldState::Normal
        };
        let editor = text_input(input, c);
        if field == Field::Command {
            text_area_surface(id, c, state, editor).into_any_element()
        } else {
            text_field_surface_sized(id, c, state, TextFieldSize::Compact, editor)
                .into_any_element()
        }
    }

    /// Thin wrapper over the shared [`labonair_ui_kit::button`] builder
    /// (`Xs` size; `Default` variant for primary actions, `Outline`
    /// otherwise) — replaces the hand-rolled action-button `div()`.
    pub(super) fn btn(
        &self,
        id: SharedString,
        label: impl Into<SharedString>,
        primary: bool,
        cx: &mut Context<Self>,
        on_click: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> gpui::AnyElement {
        let p = Palette::from_theme(self.theme.read(cx));
        let variant = if primary {
            ButtonVariant::Filled
        } else {
            ButtonVariant::Outlined
        };
        button(id, p, variant, ButtonSize::Xs)
            .child(label.into())
            .on_click(cx.listener(move |this, _: &ClickEvent, w, cx| {
                cx.stop_propagation();
                on_click(this, w, cx);
            }))
            .into_any_element()
    }

    pub(super) fn filtered(&self) -> Vec<CommandSnippet> {
        let q = self.query.trim().to_lowercase();
        let mut v: Vec<CommandSnippet> = if q.is_empty() {
            self.snippets.clone()
        } else {
            self.snippets
                .iter()
                .filter(|s| {
                    s.name.to_lowercase().contains(&q)
                        || s.command.to_lowercase().contains(&q)
                        || s.description
                            .as_deref()
                            .map(|d| d.to_lowercase().contains(&q))
                            .unwrap_or(false)
                })
                .cloned()
                .collect()
        };
        v.sort_by(|a, b| a.sort_order.cmp(&b.sort_order).then(a.name.cmp(&b.name)));
        v
    }

    pub(super) fn render_list(&mut self, c: Palette, cx: &mut Context<Self>) -> gpui::AnyElement {
        let p = Palette::from_theme(self.theme.read(cx));
        let filtered = self.filtered();
        let mut groups = self.groups.clone();
        groups.sort_by(|a, b| a.sort_order.cmp(&b.sort_order).then(a.name.cmp(&b.name)));
        let has_query = !self.query.trim().is_empty();

        let mut list = div()
            .id("snippets-list")
            .flex_1()
            .min_h(px(0.0))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .p(px(6.0));

        if filtered.is_empty() {
            list = list.child(
                div()
                    .py(px(40.0))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(6.0))
                    .text_size(labonair_ui_kit::ui_text(cx, 11.0))
                    .text_color(c.muted)
                    .child(SharedString::from(if has_query {
                        "No results"
                    } else {
                        "No snippets yet"
                    }))
                    .child(self.btn(
                        "snip-empty-new".into(),
                        "New snippet",
                        true,
                        cx,
                        |this, _w, cx| {
                            this.set_form(Some(FormState::empty()));
                            cx.notify();
                        },
                    )),
            );
            return list.into_any_element();
        }

        for g in &groups {
            let items: Vec<CommandSnippet> = filtered
                .iter()
                .filter(|s| s.group_id.as_deref() == Some(g.id.as_str()))
                .cloned()
                .collect();
            if items.is_empty() && has_query {
                continue;
            }
            let gid = g.id.clone();
            let collapsed = self.collapsed_groups.contains(&gid);
            let gid_toggle = gid.clone();
            let gid_del = gid.clone();
            list = list.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .child(
                        disclosure(
                            SharedString::from(format!("snip-grp-{gid}")),
                            g.name.to_uppercase(),
                            collapsed,
                            c.muted,
                            c.sidebar_fg,
                        )
                        .flex_1()
                        .child(SharedString::from(format!("({})", items.len())))
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, _w, cx| {
                                if !this.collapsed_groups.remove(&gid_toggle) {
                                    this.collapsed_groups.insert(gid_toggle.clone());
                                }
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        icon_button_builder(
                            SharedString::from(format!("snip-grp-del-{gid}")),
                            p,
                            IconName::Close,
                        )
                        .variant(ButtonVariant::TintedError)
                        .size(ButtonSize::IconXs)
                        .tooltip("Delete Group")
                        .render()
                        .on_click(cx.listener(
                            move |_this, _: &ClickEvent, _w, cx| {
                                dispatch_user(
                                    cx,
                                    labonair_snippets::command_ids::DELETE_GROUP,
                                    serde_json::json!({"group": gid_del}),
                                );
                            },
                        )),
                    ),
            );
            if !collapsed {
                for s in &items {
                    list = list.child(self.render_row(s, c, cx));
                }
            }
        }

        // Ungrouped.
        let ungrouped: Vec<CommandSnippet> = filtered
            .iter()
            .filter(|s| s.group_id.is_none())
            .cloned()
            .collect();
        if !ungrouped.is_empty() {
            if !groups.is_empty() {
                list = list.child(list_header("OTHER", c.muted));
            }
            for s in &ungrouped {
                list = list.child(self.render_row(s, c, cx));
            }
        }

        // Add-group footer.
        if !has_query {
            if self.adding_group {
                list = list.child(self.text_field(
                    "snip-new-group",
                    Field::GroupName,
                    &self.group_name_buf.clone(),
                    "Group name\u{2026}",
                    c,
                    cx,
                ));
            } else {
                list = list.child(self.btn(
                    "snip-add-group".into(),
                    "+ Add group",
                    false,
                    cx,
                    |this, w, cx| {
                        this.adding_group = true;
                        this.active_field = Some(Field::GroupName);
                        w.focus(&this.focus);
                        cx.notify();
                    },
                ));
            }
        }

        list.into_any_element()
    }

    pub(super) fn render_row(
        &self,
        s: &CommandSnippet,
        c: Palette,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let is_ssh = s.target == "ssh";
        let host_label = if is_ssh {
            match s.host_id.as_deref() {
                Some(id) => self
                    .host_name(id)
                    .unwrap_or_else(|| "Host missing".to_string()),
                None => "Ask at runtime".to_string(),
            }
        } else {
            String::new()
        };
        let preview = s
            .description
            .as_deref()
            .map(str::trim)
            .filter(|d| !d.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| s.command.lines().next().unwrap_or("").to_string());
        let mode = ExecMode::from_str(&s.default_exec_mode);

        let p = Palette::from_theme(self.theme.read(cx));

        let s_run = s.clone();
        let s_run_silent = s.clone();
        let s_edit = s.clone();
        let s_dup = s.clone();
        let s_del_id = s.id.clone();
        let s_up = s.id.clone();
        let s_down = s.id.clone();
        let s_menu_id = s.id.clone();
        let (border, card) = (c.sidebar_border, c.card);

        // Right-click listener is built up front (needs `cx`) so it can move
        // into the `'static` `.extra()` closure below, mirroring the
        // hosts-ui `render_host_list_item` / panel-explorer tree-row pattern.
        let on_right_click = cx.listener(move |this, ev: &MouseDownEvent, _w, cx| {
            this.menu = Some((s_menu_id.clone(), ev.position));
            cx.notify();
        });

        let body = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .child(
                        div()
                            .flex_1()
                            .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                            .text_color(c.sidebar_fg)
                            .child(SharedString::from(s.name.clone())),
                    )
                    .when(is_ssh, |d| {
                        d.child(
                            div()
                                .text_size(labonair_ui_kit::ui_text(cx, 9.0))
                                .text_color(c.muted)
                                .child(SharedString::from(host_label.clone())),
                        )
                    }),
            )
            .child(
                div()
                    .text_size(labonair_ui_kit::ui_text(cx, 10.0))
                    .text_color(c.muted)
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .child(SharedString::from(preview)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .child(self.btn(
                        SharedString::from(format!("snip-run-{}", s.id)),
                        format!("\u{25B6} RUN ({})", mode.label()),
                        true,
                        cx,
                        move |_this, _w, cx| {
                            dispatch_user(
                                cx,
                                labonair_snippets::command_ids::RUN,
                                serde_json::json!({"snippet": s_run.id}),
                            );
                        },
                    ))
                    .child(self.btn(
                        SharedString::from(format!("snip-run-silent-{}", s.id)),
                        "log",
                        false,
                        cx,
                        move |_this, _w, cx| {
                            dispatch_user(
                                cx,
                                labonair_snippets::command_ids::RUN,
                                serde_json::json!({
                                    "snippet": s_run_silent.id,
                                    "mode": "silent"
                                }),
                            );
                        },
                    ))
                    .child(div().flex_1())
                    .child(
                        button(
                            SharedString::from(format!("snip-up-{}", s.id)),
                            p,
                            ButtonVariant::Subtle,
                            ButtonSize::IconXs,
                        )
                        .child("\u{25B2}")
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, _w, cx| {
                                this.move_snippet(&s_up, -1, cx);
                            },
                        )),
                    )
                    .child(
                        button(
                            SharedString::from(format!("snip-down-{}", s.id)),
                            p,
                            ButtonVariant::Subtle,
                            ButtonSize::IconXs,
                        )
                        .child("\u{25BC}")
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, _w, cx| {
                                this.move_snippet(&s_down, 1, cx);
                            },
                        )),
                    )
                    .child(
                        icon_button_builder(
                            SharedString::from(format!("snip-edit-{}", s.id)),
                            p,
                            IconName::Pencil,
                        )
                        .size(ButtonSize::IconXs)
                        .tooltip("Edit")
                        .render()
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, _w, cx| {
                                this.set_form(Some(FormState::from_snippet(&s_edit)));
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        icon_button_builder(
                            SharedString::from(format!("snip-dup-{}", s.id)),
                            p,
                            IconName::Copy,
                        )
                        .size(ButtonSize::IconXs)
                        .tooltip("Duplicate")
                        .render()
                        .on_click(cx.listener(
                            move |_this, _: &ClickEvent, _w, cx| {
                                dispatch_user(
                                    cx,
                                    labonair_snippets::command_ids::DUPLICATE,
                                    serde_json::json!({"snippet": s_dup.id}),
                                );
                            },
                        )),
                    )
                    .child(
                        icon_button_builder(
                            SharedString::from(format!("snip-del-{}", s.id)),
                            p,
                            IconName::Trash,
                        )
                        .variant(ButtonVariant::TintedError)
                        .size(ButtonSize::IconXs)
                        .tooltip("Delete")
                        .render()
                        .on_click(cx.listener(
                            move |_this, _: &ClickEvent, _w, cx| {
                                dispatch_delete_button(&s_del_id, cx);
                            },
                        )),
                    ),
            );

        // `selected_fill` == the row's own resting background so `ListItem`'s
        // built-in hover tint is a no-op — this card never had a row-level
        // hover affordance, only its individual buttons did.
        ListItem::new(SharedString::from(format!("snip-row-{}", s.id)), c)
            .child(body)
            .extra(move |row| {
                row.flex_col()
                    .items_start()
                    .cursor_default()
                    .gap(px(4.0))
                    .p(px(6.0))
                    .rounded_md()
                    .border_1()
                    .border_color(border)
                    .bg(card)
                    .on_mouse_down(MouseButton::Right, on_right_click)
            })
            .into_any_element()
    }
}
