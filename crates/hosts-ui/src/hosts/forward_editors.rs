// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Inline port-forward accordions of the host form's "Port forwards" tab.
//! Each saved forward owns a draft with text inputs; valid drafts are written
//! back into `HostForm::forwards` and saved by the form autosave.

use gpui::{
    div, prelude::FluentBuilder, px, AnyElement, ClickEvent, Context, Entity, InteractiveElement,
    IntoElement, ParentElement, SharedString, StatefulInteractiveElement, Styled, Subscription,
    Window,
};
use labonair_forwards::{DraftField, EditorDefaults, FieldError, ForwardDraft};
use labonair_settings::Settings as _;
use labonair_ssh::{ForwardKind, ForwardState};
use labonair_ui_kit::{
    disclosure, h_stack, icon_button_builder, indicator, segmented_control, switch, text_field,
    text_field_surface, text_input, v_stack, ButtonSize, ButtonVariant, IconButtonShape, IconName,
    IndicatorSize, InputEvent, InputState, Palette, TextFieldState,
};

use super::*;

const BIND_PRESETS: [&str; 3] = ["127.0.0.1", "localhost", "0.0.0.0"];

/// Which text input of a [`ForwardEditor`] changed.
#[derive(Clone, Copy)]
enum Slot {
    Name,
    Draft(DraftField),
}

/// Editing state of one forward accordion.
pub(super) struct ForwardEditor {
    pub(super) draft: ForwardDraft,
    expanded: bool,
    /// Never committed to the form yet (a brand-new forward with invalid fields).
    unsaved: bool,
    show_errors: bool,
    name: Entity<InputState>,
    listen_port: Entity<InputState>,
    target_host: Entity<InputState>,
    target_port: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}

impl ForwardEditor {
    fn id(&self) -> &str {
        self.draft.id()
    }
}

impl HostManagerView {
    fn new_forward_editor(
        &self,
        draft: ForwardDraft,
        expanded: bool,
        unsaved: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> ForwardEditor {
        let mut input = |value: &str, placeholder: &'static str| {
            let value = value.to_string();
            let state = cx.new(|cx| text_field(window, cx).placeholder(placeholder));
            if !value.is_empty() {
                state.update(cx, |s, cx| s.set_value(value, window, cx));
            }
            state
        };
        let name = input(&draft.name, "Optional label");
        let listen_port = input(&draft.listen_port, "8080 (0 = any free port)");
        let target_host = input(&draft.target_host, "db.internal");
        let target_port = input(&draft.target_port, "5432");
        let id = draft.id().to_string();
        let subscriptions = [
            (&name, Slot::Name),
            (&listen_port, Slot::Draft(DraftField::ListenPort)),
            (&target_host, Slot::Draft(DraftField::TargetHost)),
            (&target_port, Slot::Draft(DraftField::TargetPort)),
        ]
        .into_iter()
        .map(|(state, slot)| {
            let id = id.clone();
            cx.subscribe(state, move |this, input, event: &InputEvent, cx| {
                if let InputEvent::Change = event {
                    let value = input.read(cx).value().to_string();
                    this.edit_forward(&id, cx, |draft| match slot {
                        Slot::Name => draft.name = value,
                        Slot::Draft(DraftField::ListenPort) => draft.listen_port = value,
                        Slot::Draft(DraftField::TargetHost) => draft.target_host = value,
                        Slot::Draft(_) => draft.target_port = value,
                    });
                }
            })
        })
        .collect();
        ForwardEditor {
            draft,
            expanded,
            unsaved,
            show_errors: false,
            name,
            listen_port,
            target_host,
            target_port,
            _subscriptions: subscriptions,
        }
    }

    /// Bring the editors in line with the open form: one per saved forward,
    /// plus the not-yet-valid new ones; drop editors of a different host.
    fn sync_forward_editors(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = self.form.as_ref() else {
            self.forward_editors.clear();
            return;
        };
        if self.forward_editors_host != form.editing_id {
            self.forward_editors.clear();
            self.forward_editors_host = form.editing_id.clone();
        }
        let saved = form.forwards.clone();
        self.forward_editors
            .retain(|e| e.unsaved || saved.iter().any(|s| s.id == e.id()));
        for forward in &saved {
            if !self.forward_editors.iter().any(|e| e.id() == forward.id) {
                let editor = self.new_forward_editor(
                    ForwardDraft::from_saved(forward),
                    false,
                    false,
                    window,
                    cx,
                );
                self.forward_editors.push(editor);
            }
        }
    }

    pub(super) fn add_forward(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let connections = labonair_settings::ConnectionsSettings::try_get(cx).cloned();
        let defaults = connections.map_or_else(EditorDefaults::default, |s| {
            EditorDefaults::from_settings(
                s.forwards_default_listen_host(),
                s.forwards_confirm_public_bind(),
            )
        });
        let editor = self.new_forward_editor(ForwardDraft::new(&defaults), true, true, window, cx);
        self.forward_editors.push(editor);
        cx.notify();
    }

    /// Apply `edit` to the draft of forward `id` and commit it when valid.
    pub(super) fn edit_forward(
        &mut self,
        id: &str,
        cx: &mut Context<Self>,
        edit: impl FnOnce(&mut ForwardDraft),
    ) {
        let Some(host_id) = self.form.as_ref().and_then(|f| f.editing_id.clone()) else {
            return;
        };
        let Some(editor) = self.forward_editors.iter_mut().find(|e| e.id() == id) else {
            return;
        };
        edit(&mut editor.draft);
        editor.show_errors = true;
        if let Ok(saved) = editor.draft.to_saved(&host_id) {
            editor.unsaved = false;
            if let Some(form) = self.form.as_mut() {
                match form.forwards.iter_mut().find(|f| f.id == saved.id) {
                    Some(slot) if *slot == saved => {}
                    Some(slot) => *slot = saved,
                    None => form.forwards.push(saved),
                }
            }
            self.schedule_autosave(cx);
        }
        cx.notify();
    }

    pub(super) fn remove_forward(&mut self, id: &str, cx: &mut Context<Self>) {
        self.forward_editors.retain(|e| e.id() != id);
        if let Some(form) = self.form.as_mut() {
            form.forwards.retain(|f| f.id != id);
        }
        self.schedule_autosave(cx);
        cx.notify();
    }

    fn toggle_forward(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(editor) = self.forward_editors.iter_mut().find(|e| e.id() == id) {
            editor.expanded = !editor.expanded;
            cx.notify();
        }
    }

    fn forward_is_running(&self, id: &str) -> bool {
        self.forward_states
            .get(&labonair_ssh::ForwardId(id.to_string()))
            .is_some_and(|l| {
                matches!(
                    l.state,
                    ForwardState::Starting
                        | ForwardState::Active
                        | ForwardState::Reconnecting { .. }
                        | ForwardState::AwaitingInput(_)
                )
            })
    }

    pub(super) fn render_tunnels_tab(
        &mut self,
        host_id: Option<String>,
        p: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(host_id) = host_id else {
            return div()
                .text_size(p.control_space(12.0))
                .text_color(p.muted)
                .child("Enter the host's address first: port forwards can be added once the host is saved.")
                .into_any_element();
        };
        self.sync_forward_editors(window, cx);
        let all = self.all_host_forwards();
        let mut tab = v_stack().gap(p.space(8.0));
        if self.forward_editors.is_empty() {
            tab = tab.child(
                v_stack()
                    .gap(p.space(4.0))
                    .text_size(p.control_space(12.0))
                    .text_color(p.muted)
                    .child(
                        "Local: a port on this machine reaches a host and port behind this server.",
                    )
                    .child("Remote: a port on the server reaches a host and port on this machine.")
                    .child("Dynamic: a local SOCKS5 proxy that routes through this server."),
            );
        }
        for index in 0..self.forward_editors.len() {
            tab = tab.child(self.forward_accordion(&host_id, index, &all, p, cx));
        }
        tab.child(
            icon_button_builder("ht-add", *p, IconName::Plus)
                .variant(ButtonVariant::Outlined)
                .size(ButtonSize::Sm)
                .label("Add forward")
                .render()
                .w_full()
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.add_forward(window, cx);
                })),
        )
        .into_any_element()
    }

    fn forward_accordion(
        &self,
        host_id: &str,
        index: usize,
        all: &[HostForwards],
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let editor = &self.forward_editors[index];
        let id = editor.id().to_string();
        let draft = &editor.draft;
        let valid = draft.validate().is_empty();
        let saved = draft.to_saved(host_id).ok();
        let spec = saved.clone().map(|s| s.into_spec(host_id));
        let live = self.forward_states.get(&ForwardId(id.clone()));
        let running = self.forward_is_running(&id);
        let dot = match live.map(|l| &l.state) {
            Some(ForwardState::Active) => p.success,
            Some(ForwardState::Starting | ForwardState::Reconnecting { .. }) => p.warning,
            Some(ForwardState::AwaitingInput(_)) => p.info,
            Some(ForwardState::Failed { .. }) => p.error,
            _ => p.muted,
        };
        let bound = live
            .and_then(|l| l.bound_port.filter(|_| running))
            .map(|port| SharedString::from(format!(":{port}")));
        let title = match (&saved, draft.name.trim()) {
            (_, name) if !name.is_empty() => name.to_string(),
            (Some(_), _) => spec
                .as_ref()
                .map(labonair_forwards::route_label)
                .unwrap_or_default(),
            (None, _) => "New forward".to_string(),
        };
        let summary = format!(
            "{} \u{00B7} {}",
            labonair_forwards::kind_name(draft.kind),
            draft.diagram()
        );
        let can_run = valid && !editor.unsaved;
        let toggle_id = id.clone();
        let (run_host, run_id) = (host_id.to_string(), id.clone());
        let (auto_id, del_id) = (id.clone(), id.clone());

        let header = h_stack()
            .items_center()
            .gap(p.space(8.0))
            .child(
                disclosure(
                    SharedString::from(format!("fwd-head-{id}")),
                    SharedString::from(title),
                    !editor.expanded,
                    p.fg,
                    p.fg,
                )
                .flex_1()
                .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                    this.toggle_forward(&toggle_id, cx)
                })),
            )
            .when(!editor.expanded, |d| {
                d.child(
                    div()
                        .text_size(p.control_space(11.0))
                        .text_color(p.muted)
                        .child(SharedString::from(summary)),
                )
            })
            .child(indicator(IndicatorSize::Sm, dot))
            .when_some(bound, |d, text| {
                d.child(
                    div()
                        .text_size(p.control_space(11.0))
                        .text_color(p.muted)
                        .child(text),
                )
            })
            .child(
                switch(
                    SharedString::from(format!("fwd-auto-{id}")),
                    *p,
                    draft.auto_start,
                )
                .on_click({
                    let view = cx.entity();
                    move |next: &bool, _w, cx| {
                        let next = *next;
                        view.update(cx, |this, cx| {
                            this.edit_forward(&auto_id, cx, |d| d.auto_start = next)
                        });
                    }
                }),
            )
            .child(
                icon_button_builder(
                    SharedString::from(format!("fwd-run-{id}")),
                    *p,
                    if running {
                        IconName::Stop
                    } else {
                        IconName::PlayFilled
                    },
                )
                .variant(ButtonVariant::Subtle)
                .size(ButtonSize::IconSm)
                .shape(IconButtonShape::Square)
                .tooltip(if running {
                    "Stop forward"
                } else {
                    "Start forward"
                })
                .disabled(!running && !can_run)
                .render()
                .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                    if running {
                        labonair_commands::dispatch_user(
                            cx,
                            labonair_commands_core::CommandId::new("forwards::Stop"),
                            serde_json::json!({"forward": run_id}),
                        );
                    } else {
                        this.flush_open_form(cx);
                        labonair_commands::dispatch_user(
                            cx,
                            labonair_commands_core::CommandId::new("forwards::Start"),
                            serde_json::json!({"host": run_host, "forward": run_id}),
                        );
                    }
                })),
            )
            .child(
                icon_button_builder(
                    SharedString::from(format!("fwd-del-{id}")),
                    *p,
                    IconName::Trash,
                )
                .variant(ButtonVariant::Subtle)
                .size(ButtonSize::IconSm)
                .shape(IconButtonShape::Square)
                .tooltip("Delete forward")
                .render()
                .on_click(
                    cx.listener(move |this, _: &ClickEvent, _w, cx| {
                        this.remove_forward(&del_id, cx)
                    }),
                ),
            );

        let body = editor
            .expanded
            .then(|| self.forward_body(host_id, index, all, p, cx));
        v_stack()
            .id(SharedString::from(format!("fwd-card-{id}")))
            .gap(p.space(10.0))
            .p(p.space(10.0))
            .rounded(px(p.radius.md))
            .border_1()
            .border_color(p.border)
            .bg(p.card)
            .child(header)
            .children(body)
            .into_any_element()
    }

    fn forward_body(
        &self,
        host_id: &str,
        index: usize,
        all: &[HostForwards],
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let editor = &self.forward_editors[index];
        let id = editor.id().to_string();
        let draft = &editor.draft;
        let errors = draft.validate();
        let dynamic = draft.kind == ForwardKind::Dynamic;
        let key = match draft.kind {
            ForwardKind::Local => "local",
            ForwardKind::Remote => "remote",
            ForwardKind::Dynamic => "dynamic",
        };
        let kind_id = id.clone();
        let view = cx.entity();
        let kinds = segmented_control(SharedString::from(format!("fwd-kind-{id}")), *p, key)
            .segment("local", "Local")
            .segment("remote", "Remote")
            .segment("dynamic", "Dynamic")
            .on_select({
                let view = view.clone();
                move |k: &SharedString, _w, cx| {
                    let kind = match k.as_ref() {
                        "remote" => ForwardKind::Remote,
                        "dynamic" => ForwardKind::Dynamic,
                        _ => ForwardKind::Local,
                    };
                    view.update(cx, |this, cx| {
                        this.edit_forward(&kind_id, cx, |d| d.kind = kind)
                    });
                }
            });
        let mut binds: Vec<String> = BIND_PRESETS.iter().map(|s| s.to_string()).collect();
        if !binds.contains(&draft.listen_host) {
            binds.push(draft.listen_host.clone());
        }
        let bind_id = id.clone();
        let bind_select = segmented_control(
            SharedString::from(format!("fwd-bind-{id}")),
            *p,
            draft.listen_host.clone(),
        )
        .segments(binds.iter().map(|b| (b.clone(), b.clone())))
        .on_select(move |k: &SharedString, _w, cx| {
            let host = k.to_string();
            view.update(cx, |this, cx| {
                this.edit_forward(&bind_id, cx, |d| d.listen_host = host)
            });
        });

        let error_for = |field: DraftField| {
            errors
                .iter()
                .find(|e: &&FieldError| e.field == field)
                .map(|e| e.message)
                .filter(|_| editor.show_errors)
        };
        let field = |slug: &str,
                     label: &'static str,
                     input: &Entity<InputState>,
                     error: Option<&'static str>| {
            let state = if error.is_some() {
                TextFieldState::Invalid
            } else {
                TextFieldState::Normal
            };
            let focus = input.clone();
            v_stack()
                .gap(p.space(4.0))
                .flex_1()
                .child(
                    div()
                        .text_size(p.control_space(12.0))
                        .text_color(p.muted)
                        .child(label),
                )
                .child(
                    text_field_surface(
                        SharedString::from(format!("fwd-{slug}-{id}")),
                        *p,
                        state,
                        text_input(input, *p),
                    )
                    .cursor_text()
                    .on_click(move |_: &ClickEvent, window, cx| {
                        focus.update(cx, |state, cx| state.focus(window, cx));
                    }),
                )
                .when_some(error, |d, m| {
                    d.child(
                        div()
                            .text_size(p.control_space(12.0))
                            .text_color(p.error)
                            .child(m),
                    )
                })
        };
        let label = |text: &'static str| {
            div()
                .text_size(p.control_space(12.0))
                .text_color(p.muted)
                .child(text)
        };
        let conflicts = draft
            .to_saved(host_id)
            .map(|s| labonair_forwards::listen_conflicts(all, host_id, &s))
            .unwrap_or_default();

        v_stack()
            .gap(p.space(10.0))
            .child(kinds)
            .child(field("name", "Name", &editor.name, None))
            .child(
                v_stack()
                    .gap(p.space(4.0))
                    .child(label("Bind address"))
                    .child(bind_select),
            )
            .child(
                h_stack()
                    .gap(p.space(8.0))
                    .child(field(
                        "listen",
                        "Listen port",
                        &editor.listen_port,
                        error_for(DraftField::ListenPort),
                    ))
                    .when(!dynamic, |d| {
                        d.child(field(
                            "target-host",
                            "Target host",
                            &editor.target_host,
                            error_for(DraftField::TargetHost),
                        ))
                        .child(field(
                            "target-port",
                            "Target port",
                            &editor.target_port,
                            error_for(DraftField::TargetPort),
                        ))
                    }),
            )
            .when_some(error_for(DraftField::ListenHost), |d, m| {
                d.child(
                    div()
                        .text_size(p.control_space(12.0))
                        .text_color(p.error)
                        .child(m),
                )
            })
            .when_some(draft.public_bind_warning(), |d, w| {
                d.child(
                    div()
                        .text_size(p.control_space(12.0))
                        .text_color(p.warning)
                        .child(w),
                )
            })
            .children(conflicts.into_iter().map(|m| {
                div()
                    .text_size(p.control_space(12.0))
                    .text_color(p.warning)
                    .child(SharedString::from(m))
            }))
            .when(!errors.is_empty() && editor.show_errors, |d| {
                d.child(
                    div()
                        .text_size(p.control_space(12.0))
                        .text_color(p.muted)
                        .child("Not saved until every field is valid."),
                )
            })
            .child(
                div()
                    .font(labonair_ui_kit::code_font(cx))
                    .text_size(p.control_space(12.0))
                    .text_color(p.fg)
                    .child(draft.diagram()),
            )
            .into_any_element()
    }
}
