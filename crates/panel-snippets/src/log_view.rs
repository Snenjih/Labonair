// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Run log drawer.

use super::*;

impl SnippetsView {
    pub(super) fn render_log_drawer(&self, c: Palette, cx: &mut Context<Self>) -> gpui::AnyElement {
        if !self.log_open {
            return div().into_any_element();
        }
        let p = Palette::from_theme(self.theme.read(cx));
        let selected = self
            .selected_run
            .as_ref()
            .and_then(|id| self.run_logs.iter().find(|l| &l.run_id == id))
            .or_else(|| self.run_logs.first());

        let mut tabs = div()
            .id("snip-log-tabs")
            .w(px(120.0))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(1.0))
            .p(px(3.0))
            .border_r_1()
            .border_color(c.sidebar_border)
            .overflow_y_scroll();
        for l in &self.run_logs {
            let rid = l.run_id.clone();
            let active = selected.map(|s| s.run_id == l.run_id).unwrap_or(false);
            let glyph = match l.status {
                RunStatus::Running => "\u{25CC}",
                RunStatus::Done => "\u{2713}",
                RunStatus::Cancelled => "\u{25A0}",
                RunStatus::Error => "\u{25B2}",
            };
            tabs = tabs.child(
                ListItem::new(SharedString::from(format!("snip-log-tab-{}", l.run_id)), c)
                    .selected(active)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                        this.selected_run = Some(rid.clone());
                        cx.notify();
                    }))
                    .child(SharedString::from(glyph))
                    .child(
                        div()
                            .flex_1()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(SharedString::from(l.snippet_name.clone())),
                    ),
            );
        }

        let output = match selected {
            None => div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_size(labonair_ui_kit::ui_text(cx, 10.0))
                .text_color(c.muted)
                .child("No runs yet")
                .into_any_element(),
            Some(l) => {
                let mut pre = div()
                    .id("snip-log-output")
                    .flex_1()
                    .flex()
                    .flex_col()
                    .p(px(6.0))
                    .overflow_y_scroll()
                    .text_size(labonair_ui_kit::ui_text(cx, 10.0));
                if l.lines.is_empty() && l.status == RunStatus::Running {
                    pre = pre.child(div().text_color(c.muted).child("Running\u{2026}"));
                }
                for line in &l.lines {
                    pre = pre.child(
                        div()
                            .whitespace_normal()
                            .text_color(if line.is_err { c.error } else { c.sidebar_fg })
                            .child(SharedString::from(line.data.clone())),
                    );
                }
                if let Some(code) = l.exit_code {
                    if l.status != RunStatus::Running {
                        pre = pre.child(
                            div()
                                .text_color(if code == 0 { c.muted } else { c.error })
                                .child(SharedString::from(format!("[exit {code}]"))),
                        );
                    }
                }
                pre.into_any_element()
            }
        };

        let run_id_for_cancel = selected
            .filter(|l| l.status == RunStatus::Running)
            .map(|l| l.run_id.clone());

        div()
            .h(px(200.0))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .border_t_1()
            .border_color(c.sidebar_border)
            .bg(c.card)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(6.0))
                    .py(px(3.0))
                    .border_b_1()
                    .border_color(c.sidebar_border)
                    .child(
                        div()
                            .text_size(labonair_ui_kit::ui_text(cx, 10.0))
                            .text_color(c.muted)
                            .child("Snippet Logs"),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(4.0))
                            .when_some(run_id_for_cancel, |d, rid| {
                                d.child(self.btn(
                                    "snip-log-cancel".into(),
                                    "Cancel",
                                    false,
                                    cx,
                                    move |_this, _w, cx| {
                                        dispatch_user(
                                            cx,
                                            labonair_snippets::command_ids::CANCEL_RUN,
                                            serde_json::json!({"run": rid.clone()}),
                                        );
                                    },
                                ))
                            })
                            .child(self.btn(
                                "snip-log-clear".into(),
                                "Clear",
                                false,
                                cx,
                                |this, _w, cx| {
                                    this.run_logs.clear();
                                    this.selected_run = None;
                                    cx.notify();
                                },
                            ))
                            .child(
                                icon_button_builder("snip-log-close", p, IconName::Close)
                                    .size(ButtonSize::IconXs)
                                    .tooltip("Close")
                                    .render()
                                    .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                        this.log_open = false;
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.0))
                    .flex()
                    .when(self.run_logs.is_empty(), |d| {
                        d.items_center().justify_center().child(
                            div()
                                .text_size(labonair_ui_kit::ui_text(cx, 10.0))
                                .text_color(c.muted)
                                .child("No runs yet"),
                        )
                    })
                    .when(!self.run_logs.is_empty(), |d| d.child(tabs).child(output)),
            )
            .into_any_element()
    }
}
