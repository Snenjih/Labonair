// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Confirmation overlay, root render and context menu.

use super::*;

impl SnippetsView {
    pub(super) fn render_confirmation(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let pending = self.pending_confirmation.as_ref()?;
        let prompt = pending.prompt.clone();
        let this = cx.entity();
        let cancel = this.clone();
        Some(labonair_ui_kit::confirm_dialog_floating(
            "snippets-command-confirmation",
            Palette::from_theme(self.theme.read(cx)),
            &prompt,
            move |_, _, cx| {
                cancel.update(cx, |view, cx| {
                    view.answer_confirmation(Decision::Cancelled, cx)
                })
            },
            move |_, _, cx| {
                this.update(cx, |view, cx| {
                    view.answer_confirmation(Decision::Confirmed, cx)
                })
            },
            window,
            cx,
        ))
    }
}

impl Render for SnippetsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _span =
            tracing::trace_span!(target: "labonair::perf", "render", view = "snippets_panel")
                .entered();
        if !self.blink_focus_wired {
            self.blink_focus_wired = true;
            self._blink_focus_subs.push(cx.on_focus(
                &self.focus.clone(),
                window,
                |this, _w, cx| {
                    this.blink.update(cx, |b, cx| b.start(cx));
                },
            ));
            self._blink_focus_subs
                .push(cx.on_blur(&self.focus.clone(), window, |this, _w, cx| {
                    this.blink.update(cx, |b, cx| b.stop(cx));
                }));
        }
        let c = Palette::from_theme(self.theme.read(cx));
        self.ensure_form_inputs(window, cx);
        let p = Palette::from_theme(self.theme.read(cx));

        let header = div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .h(px(28.0))
            .px(px(6.0))
            .border_b_1()
            .border_color(c.sidebar_border)
            .child(
                div()
                    .flex_1()
                    .text_size(labonair_ui_kit::ui_text(cx, 11.0))
                    .text_color(c.sidebar_fg)
                    .child("Snippets"),
            )
            .child(
                icon_button_builder("snip-search-toggle", p, IconName::MagnifyingGlass)
                    .size(ButtonSize::IconXs)
                    .selected(self.search_open)
                    .render()
                    .on_click(cx.listener(|this, _: &ClickEvent, w, cx| {
                        this.search_open = !this.search_open;
                        if this.search_open {
                            this.active_field = Some(Field::Search);
                            w.focus(&this.focus);
                        } else {
                            this.query.clear();
                            this.active_field = None;
                        }
                        cx.notify();
                    })),
            )
            .child(
                icon_button_builder("snip-log-toggle", p, IconName::Menu)
                    .size(ButtonSize::IconXs)
                    .selected(self.log_open)
                    .render()
                    .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                        this.log_open = !this.log_open;
                        cx.notify();
                    })),
            )
            .child(
                icon_button_builder("snip-new", p, IconName::Plus)
                    .size(ButtonSize::IconXs)
                    .render()
                    .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                        this.set_form(Some(FormState::empty()));
                        cx.notify();
                    })),
            );

        let search_bar = self.search_open.then(|| {
            self.text_field(
                "snip-search",
                Field::Search,
                &self.query.clone(),
                "Search snippets\u{2026}",
                c,
                cx,
            )
        });

        let main: gpui::AnyElement = if self.form.is_some() {
            self.render_form(c, cx)
        } else {
            self.render_list(c, cx)
        };

        let var_prompt = self.render_var_prompt(c, cx);
        let host_picker = self.render_host_picker(c, cx);
        let log_drawer = self.render_log_drawer(c, cx);

        let probe = labonair_ui_kit::render_probe::enter("snippets_panel", cx);
        div()
            .key_context("SnippetsPanel")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .relative()
            .flex()
            .flex_col()
            .size_full()
            // Framed docks: the card supplies the (glass) surface; Compact paints it.
            .when(
                self.theme.read(cx).metrics().pane_layout
                    != labonair_theme::PaneLayout::Comfortable,
                |el| el.bg(c.sidebar),
            )
            .text_color(c.sidebar_fg)
            .child(header)
            .when_some(search_bar, |d, sb| d.child(div().p(px(6.0)).child(sb)))
            .child(main)
            .child(log_drawer)
            .children(var_prompt)
            .children(host_picker)
            .children(self.render_snippet_menu(cx))
            .children(self.render_confirmation(window, cx))
            .children(probe)
    }
}

impl SnippetsView {
    pub(super) fn render_snippet_menu(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let (id, pos) = self.menu.clone()?;
        let s = self.snippets.iter().find(|s| s.id == id)?.clone();
        let view = cx.entity();
        let run = |mode: Option<ExecMode>, s: CommandSnippet| {
            let v = view.clone();
            move |_: &ClickEvent, _w: &mut Window, cx: &mut App| {
                let (command, mut args) = if mode == Some(ExecMode::Inject) {
                    (
                        labonair_snippets::command_ids::INSERT,
                        serde_json::json!({"snippet": s.id}),
                    )
                } else {
                    let mut args = serde_json::json!({"snippet": s.id});
                    if let Some(mode) = mode {
                        args["mode"] = serde_json::Value::String(match mode {
                            ExecMode::Terminal => "terminal".to_string(),
                            ExecMode::Silent => "silent".to_string(),
                            ExecMode::Inject => unreachable!(),
                        });
                    }
                    (labonair_snippets::command_ids::RUN, args)
                };
                if mode == Some(ExecMode::Inject) {
                    args["vars"] = serde_json::json!({});
                }
                dispatch_user(cx, command, args);
                v.update(cx, |this, cx| {
                    this.menu = None;
                    cx.notify();
                });
            }
        };
        let items = vec![
            MenuItem::new("snip-cm-run", "Run in Terminal")
                .icon(IconName::Terminal)
                .on_click(run(Some(ExecMode::Terminal), s.clone())),
            MenuItem::new("snip-cm-silent", "Run Silent")
                .on_click(run(Some(ExecMode::Silent), s.clone())),
            MenuItem::new("snip-cm-inject", "Run (Inject)")
                .on_click(run(Some(ExecMode::Inject), s.clone())),
            MenuItem::separator(),
            MenuItem::new("snip-cm-copy", "Copy Command")
                .icon(IconName::Copy)
                .on_click({
                    let cmd = s.command.clone();
                    let v = view.clone();
                    move |_, _w, cx| {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(cmd.clone()));
                        v.update(cx, |this, cx| {
                            this.menu = None;
                            cx.notify()
                        });
                    }
                }),
            MenuItem::new("snip-cm-edit", "Edit")
                .icon(IconName::Pencil)
                .on_click({
                    let s = s.clone();
                    let v = view.clone();
                    move |_, _w, cx| {
                        let s = s.clone();
                        v.update(cx, |this, cx| {
                            this.menu = None;
                            this.set_form(Some(FormState::from_snippet(&s)));
                            cx.notify();
                        })
                    }
                }),
            MenuItem::new("snip-cm-dup", "Duplicate")
                .icon(IconName::Copy)
                .on_click({
                    let s = s.clone();
                    let v = view.clone();
                    move |_, _w, cx| {
                        dispatch_user(
                            cx,
                            labonair_snippets::command_ids::DUPLICATE,
                            serde_json::json!({"snippet": s.id}),
                        );
                        v.update(cx, |this, cx| {
                            this.menu = None;
                            cx.notify();
                        })
                    }
                }),
            MenuItem::separator(),
            MenuItem::new("snip-cm-del", "Delete")
                .icon(IconName::Trash)
                .destructive()
                .on_click({
                    let id = s.id.clone();
                    let v = view.clone();
                    move |_, _w, cx| {
                        dispatch_delete_button(&id, cx);
                        v.update(cx, |this, cx| {
                            this.menu = None;
                            cx.notify();
                        })
                    }
                }),
        ];
        let v = view.clone();
        let dismiss = move |_w: &mut Window, cx: &mut App| {
            v.update(cx, |this, cx| {
                this.menu = None;
                cx.notify()
            });
        };
        Some(context_menu(
            pos,
            Palette::from_theme(self.theme.read(cx)),
            dismiss,
            items,
        ))
    }
}
