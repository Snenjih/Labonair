// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Snippet form, variable prompt, host picker and modal.

use super::*;

impl SnippetsView {
    pub(super) fn render_form(&mut self, c: Palette, cx: &mut Context<Self>) -> gpui::AnyElement {
        let p = Palette::from_theme(self.theme.read(cx));
        let Some(form) = self.form.clone() else {
            return div().into_any_element();
        };
        let is_new = form.id.is_none();
        let mut groups = self.groups.clone();
        groups.sort_by(|a, b| a.name.cmp(&b.name));

        let mut body = div()
            .id("snip-form-body")
            .flex_1()
            .min_h(px(0.0))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .p(px(8.0))
            .child(
                div()
                    .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                    .text_color(c.sidebar_fg)
                    .child(SharedString::from(if is_new {
                        "New Snippet"
                    } else {
                        "Edit Snippet"
                    })),
            )
            .child(label(c, "Name"))
            .child(self.form_text_field("snip-f-name", Field::Name, c))
            .child(label(c, "Description"))
            .child(self.form_text_field("snip-f-desc", Field::Description, c))
            .child(label(c, "Command"))
            .child(self.form_text_field("snip-f-cmd", Field::Command, c));

        // Group picker (chips).
        body = body.child(label(c, "Group")).child(
            div()
                .flex()
                .flex_wrap()
                .gap(px(4.0))
                .child(self.group_chip(
                    "snip-f-grp-none",
                    "No group",
                    form.group_id.is_empty(),
                    c,
                    cx,
                    String::new(),
                ))
                .children(groups.iter().map(|g| {
                    self.group_chip(
                        SharedString::from(format!("snip-f-grp-{}", g.id)),
                        &g.name,
                        form.group_id == g.id,
                        c,
                        cx,
                        g.id.clone(),
                    )
                })),
        );

        // Target toggle.
        body = body.child(label(c, "Target")).child(
            segmented_control(
                "snip-f-target",
                p,
                if form.target_ssh { "ssh" } else { "local" },
            )
            .segment("local", "Local")
            .segment("ssh", "SSH")
            .on_select(cx.listener(|this, key: &SharedString, _w, cx| {
                if let Some(f) = this.form.as_mut() {
                    f.target_ssh = key.as_ref() == "ssh";
                }
                cx.notify();
            })),
        );

        if form.target_ssh {
            let mut host_row = div().flex().flex_wrap().gap(px(4.0)).child(self.group_chip(
                "snip-f-host-ask",
                "Ask at runtime",
                form.host_id.is_empty(),
                c,
                cx,
                String::new(),
            ));
            for h in self.hosts.clone() {
                let hid = h.id.clone();
                let selected = form.host_id == h.id;
                host_row = host_row.child(
                    div()
                        .id(SharedString::from(format!("snip-f-host-{}", h.id)))
                        .px(px(6.0))
                        .h(px(20.0))
                        .flex()
                        .items_center()
                        .rounded_sm()
                        .border_1()
                        .border_color(if selected { c.accent } else { c.sidebar_border })
                        .when(selected, |d| d.bg(c.accent))
                        .text_size(labonair_ui_kit::ui_text(cx, 10.0))
                        .text_color(c.sidebar_fg)
                        .child(SharedString::from(h.name.clone()))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                            if let Some(f) = this.form.as_mut() {
                                f.host_id = hid.clone();
                            }
                            cx.notify();
                        })),
                );
            }
            body = body.child(label(c, "Host")).child(host_row);
        }

        // Exec mode.
        body = body.child(label(c, "Default Mode")).child(
            segmented_control("snip-f-mode", p, form.mode.as_str())
                .segments(
                    [ExecMode::Terminal, ExecMode::Silent, ExecMode::Inject]
                        .map(|m| (m.as_str(), m.label())),
                )
                .on_select(cx.listener(|this, key: &SharedString, _w, cx| {
                    if let Some(f) = this.form.as_mut() {
                        f.mode = ExecMode::from_str(key.as_ref());
                    }
                    cx.notify();
                })),
        );

        if !form.target_ssh {
            body = body
                .child(label(c, "Working Dir"))
                .child(self.form_text_field("snip-f-wd", Field::WorkingDir, c));
        }

        let footer = div()
            .flex()
            .items_center()
            .justify_end()
            .gap(px(6.0))
            .p(px(8.0))
            .border_t_1()
            .border_color(c.sidebar_border)
            .child(self.btn(
                "snip-f-cancel".into(),
                "Cancel",
                false,
                cx,
                |this, _w, cx| {
                    this.set_form(None);
                    cx.notify();
                },
            ))
            .child(self.btn(
                "snip-f-save".into(),
                if is_new { "Create" } else { "Save" },
                true,
                cx,
                |this, _w, cx| this.save_form(cx),
            ));

        div()
            .flex_1()
            .min_h(px(0.0))
            .flex()
            .flex_col()
            .child(body)
            .child(footer)
            .into_any_element()
    }

    /// Hand-rolled because this chip wraps: [`labonair_ui_kit::SegmentedControl`] is the
    /// closest primitive, but its track never wraps, so overflow groups or hosts would be
    /// unreachable. Renders the "Group" picker and (inline in `render_form`) the
    /// target-host picker: an arbitrary-length row of selectable pills.
    pub(super) fn group_chip(
        &self,
        id: impl Into<gpui::ElementId>,
        text: &str,
        selected: bool,
        c: Palette,
        cx: &mut Context<Self>,
        group_id: String,
    ) -> gpui::AnyElement {
        div()
            .id(id)
            .px(px(6.0))
            .h(px(20.0))
            .flex()
            .items_center()
            .rounded_sm()
            .border_1()
            .border_color(if selected { c.accent } else { c.sidebar_border })
            .when(selected, |d| d.bg(c.accent))
            .text_size(labonair_ui_kit::ui_text(cx, 10.0))
            .text_color(c.sidebar_fg)
            .child(SharedString::from(text.to_string()))
            .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                if let Some(f) = this.form.as_mut() {
                    f.group_id = group_id.clone();
                }
                cx.notify();
            }))
            .into_any_element()
    }

    pub(super) fn render_var_prompt(
        &self,
        c: Palette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let p = self.var_prompt.as_ref()?;
        let name = p.pending.snippet.name.clone();
        let mut rows = div().flex().flex_col().gap(px(6.0));
        for (i, v) in p.vars.iter().enumerate() {
            let val = p.values.get(i).map(|(_, x)| x.clone()).unwrap_or_default();
            let active = self.active_field == Some(Field::VarValue) && p.active == i;
            let show_caret = active && self.blink.read(cx).visible();
            rows = rows.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_size(labonair_ui_kit::ui_text(cx, 10.0))
                            .text_color(c.muted)
                            .child(SharedString::from(v.name.clone())),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("snip-var-{}", v.name)))
                            .w_full()
                            .min_h(px(22.0))
                            .px(px(6.0))
                            .flex()
                            .items_center()
                            .rounded_sm()
                            .border_1()
                            .border_color(if active { c.accent } else { c.sidebar_border })
                            .bg(c.sidebar)
                            .text_size(labonair_ui_kit::ui_text(cx, 11.0))
                            .text_color(if val.is_empty() {
                                c.muted
                            } else {
                                c.sidebar_fg
                            })
                            .child(SharedString::from(if val.is_empty() {
                                v.default_value.clone().unwrap_or_default()
                            } else {
                                val
                            }))
                            .when(show_caret, |d| {
                                d.child(labonair_ui_kit::caret(c.sidebar_fg, 12.0))
                            })
                            .on_click(cx.listener(move |this, _: &ClickEvent, w, cx| {
                                cx.stop_propagation();
                                if let Some(p) = this.var_prompt.as_mut() {
                                    p.active = i;
                                }
                                this.active_field = Some(Field::VarValue);
                                w.focus(&this.focus);
                                this.blink.update(cx, |b, cx| b.pause(cx));
                                cx.notify();
                            })),
                    ),
            );
        }
        Some(self.modal(
            c,
            ModalText {
                title: "Fill in variables",
                desc: &format!("\"{name}\" uses variables — fill in a value for each."),
                confirm_label: "Run",
            },
            rows.into_any_element(),
            cx,
            |this, w, cx| this.submit_var_prompt(w, cx),
            |this, _w, cx| {
                if let Some(prompt) = this.var_prompt.take() {
                    complete_run(prompt.pending.completion, Err(CommandError::cancelled()));
                }
                this.active_field = None;
                cx.notify();
            },
        ))
    }

    pub(super) fn render_host_picker(
        &self,
        c: Palette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let hp = self.host_picker.as_ref()?;
        let name = hp.pending.snippet.name.clone();
        let selected = hp.selected.clone();
        let mut rows = div().flex().flex_col().gap(px(3.0));
        if self.hosts.is_empty() {
            rows = rows.child(
                div()
                    .text_size(labonair_ui_kit::ui_text(cx, 10.0))
                    .text_color(c.muted)
                    .child("No hosts configured yet. Add one in the Host Manager first."),
            );
        }
        for h in &self.hosts {
            let hid = h.id.clone();
            let is_sel = selected == h.id;
            rows = rows.child(
                ListItem::new(SharedString::from(format!("snip-hp-{}", h.id)), c)
                    .selected(is_sel)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                        if let Some(hp) = this.host_picker.as_mut() {
                            hp.selected = hid.clone();
                        }
                        cx.notify();
                    }))
                    .child(SharedString::from(format!(
                        "{} ({})",
                        h.name, h.host_address
                    ))),
            );
        }
        Some(self.modal(
            c,
            ModalText {
                title: "Select a host",
                desc: &format!(
                    "\"{name}\" asks for a host at runtime. Choose which host to run it on."
                ),
                confirm_label: "Run",
            },
            rows.into_any_element(),
            cx,
            |this, w, cx| {
                let Some(hp) = this.host_picker.take() else {
                    return;
                };
                if hp.selected.is_empty() {
                    this.host_picker = Some(hp);
                    return;
                }
                this.active_field = None;
                let mut snippet = hp.pending.snippet;
                snippet.host_id = Some(hp.selected);
                this.dispatch(
                    PendingRun {
                        snippet,
                        mode: hp.pending.mode,
                        target_pane: hp.pending.target_pane,
                        completion: hp.pending.completion,
                    },
                    hp.command,
                    Some(w),
                    cx,
                );
            },
            |this, _w, cx| {
                if let Some(picker) = this.host_picker.take() {
                    complete_run(picker.pending.completion, Err(CommandError::cancelled()));
                }
                this.active_field = None;
                cx.notify();
            },
        ))
    }

    pub(super) fn modal(
        &self,
        c: Palette,
        text: ModalText<'_>,
        body: gpui::AnyElement,
        cx: &mut Context<Self>,
        on_confirm: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        on_cancel: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> gpui::AnyElement {
        let ModalText {
            title,
            desc,
            confirm_label,
        } = text;
        modal_overlay("snippet-modal-overlay")
            .child(
                dialog_surface("snippet-modal", c)
                    .w(px(280.0))
                    .child(
                        div()
                            .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                            .text_color(c.sidebar_fg)
                            .child(SharedString::from(title.to_string())),
                    )
                    .child(
                        div()
                            .text_size(labonair_ui_kit::ui_text(cx, 10.0))
                            .text_color(c.muted)
                            .child(SharedString::from(desc.to_string())),
                    )
                    .child(body)
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(6.0))
                            .child(self.btn(
                                "snip-modal-cancel".into(),
                                "Cancel",
                                false,
                                cx,
                                on_cancel,
                            ))
                            .child(self.btn(
                                "snip-modal-ok".into(),
                                confirm_label,
                                true,
                                cx,
                                on_confirm,
                            )),
                    ),
            )
            .into_any_element()
    }
}

fn label(c: Palette, text: &'static str) -> gpui::AnyElement {
    div()
        .text_size(c.text(9.0))
        .text_color(c.muted)
        .child(text)
        .into_any_element()
}
