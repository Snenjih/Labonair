// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Credential detail sub-page.

use super::*;

impl HostManagerView {
    pub(super) fn render_cred_detail(
        &mut self,
        p: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(form) = self.cred_form.clone() else {
            return div().into_any_element();
        };
        let type_picker = self.segmented(
            "cf-type",
            if form.is_key { "key" } else { "password" },
            [("password", "Password"), ("key", "SSH Key")],
            p,
            |this, key, cx| {
                if let Some(form) = this.cred_form.as_mut() {
                    form.is_key = key == "key";
                }
                this.schedule_autosave(cx);
            },
            cx,
        );
        let general = settings_group("cf-general", *p)
            .title("Credential")
            .row(
                settings_row("cf-name", *p, "Name")
                    .description("How this credential is listed when you pick it for a host.")
                    .control(self.text_control(
                        FieldSpec {
                            key: FieldKey::Cred(CredField::Name),
                            kind: InputKind::Single,
                            placeholder: "Labonair network",
                        },
                        false,
                        window,
                        cx,
                        p,
                    )),
            )
            .row(
                settings_row("cf-type-row", *p, "Type")
                    .description("A password, or an SSH private key with an optional passphrase.")
                    .control(type_picker),
            );

        let secret_set = form.has_secret && !form.secret_clear;
        let mut secret_control = h_stack().items_center().gap(p.space(8.0));
        if secret_set {
            secret_control = secret_control.child(
                button(
                    "cf-secret-remove",
                    *p,
                    ButtonVariant::Outlined,
                    ButtonSize::Xs,
                )
                .child("Remove")
                .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                    if let Some(form) = this.cred_form.as_mut() {
                        form.secret_clear = true;
                        form.secret.clear();
                    }
                    this.inputs.remove(&FieldKey::Cred(CredField::Secret));
                    this.schedule_autosave(cx);
                })),
            );
        }
        let secret_label = if form.is_key {
            "Passphrase"
        } else {
            "Password"
        };
        secret_control = secret_control.child(self.text_control(
            FieldSpec {
                key: FieldKey::Cred(CredField::Secret),
                kind: InputKind::Masked,
                placeholder: if secret_set {
                    "\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022} (set)"
                } else {
                    secret_label
                },
            },
            false,
            window,
            cx,
            p,
        ));

        let mut page = v_stack().gap(p.space(20.0)).child(general);

        if form.is_key {
            let can_generate = form.editing_id.is_some();
            let generate = if can_generate {
                button("cf-generate", *p, ButtonVariant::Outlined, ButtonSize::Xs)
                    .child("Generate ed25519 key")
                    .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| this.generate_key(cx)))
                    .into_any_element()
            } else {
                button_disabled("cf-generate", *p, ButtonVariant::Outlined, ButtonSize::Xs)
                    .child("Generate ed25519 key")
                    .into_any_element()
            };
            let mut key_group = settings_group("cf-key", *p)
                .title("Key")
                .row(
                    settings_row("cf-key-path", *p, "Private key file")
                        .description("An existing key file, or generate a new key pair below.")
                        .control(self.text_control(FieldSpec { key: FieldKey::Cred(CredField::KeyPath), kind: InputKind::Single, placeholder: "~/.ssh/id_ed25519" }, false, window, cx, p)),
                )
                .row(
                    settings_row("cf-generate-row", *p, "Generate key pair")
                        .description(if can_generate {
                            "Replaces the key file above with a new key in Labonair's key folder. The passphrase below protects it."
                        } else {
                            "Give the credential a name first so it can be saved."
                        })
                        .control(generate),
                )
                .row(
                    settings_row("cf-passphrase", *p, "Passphrase")
                        .description("Optional. Stored in the secret store, never in the database.")
                        .control(secret_control),
                );
            if let Some(public_key) = form.public_key.clone() {
                let copy_value = public_key.clone();
                key_group = key_group.row(
                    settings_row("cf-public-key", *p, "Public key")
                        .description("Add this to the server's authorized_keys.")
                        .extra(
                            div()
                                .mt(p.space(6.0))
                                .px(p.control_space(10.0))
                                .py(p.control_space(8.0))
                                .rounded(px(p.radius.md))
                                .bg(p.field_bg)
                                .border_1()
                                .border_color(p.input)
                                .text_size(p.control_space(11.0))
                                .text_color(p.muted)
                                .font(labonair_ui_kit::code_font(cx))
                                .child(SharedString::from(public_key)),
                        )
                        .control(
                            icon_button_builder("cf-copy", *p, IconName::Copy)
                                .variant(ButtonVariant::Outlined)
                                .size(ButtonSize::Xs)
                                .label("Copy")
                                .render()
                                .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        copy_value.clone(),
                                    ));
                                    this.notify(
                                        "Public key",
                                        "Copied to the clipboard.".into(),
                                        cx,
                                    );
                                })),
                        ),
                );
            }
            page = page.child(key_group);
        } else {
            page = page.child(
                settings_group("cf-secret", *p).title("Secret").row(
                    settings_row("cf-password", *p, "Password")
                        .description("Stored in the secret store, never in the database.")
                        .control(secret_control),
                ),
            );
        }

        if let Some(id) = form.editing_id.clone() {
            let users: Vec<(String, String)> = self
                .hosts
                .iter()
                .filter(|h| h.credential_id.as_deref() == Some(id.as_str()))
                .map(|h| (h.id.clone(), h.name.clone()))
                .collect();
            let mut used = settings_group("cf-used", *p).title("Used by");
            if users.is_empty() {
                used = used.row(
                    settings_row("cf-unused", *p, "Not used by any host yet")
                        .description("Pick this credential in a host's authentication settings."),
                );
            }
            let accent = p.accent;
            let count = users.len();
            for (index, (host_id, name)) in users.into_iter().enumerate() {
                let (first, last) = (index == 0, index + 1 == count);
                used = used.row(
                    div()
                        .id(SharedString::from(format!("cf-used-{host_id}")))
                        .flex()
                        .items_center()
                        .gap(p.space(10.0))
                        .px(p.control_space(16.0))
                        .min_h(p.control_space(44.0))
                        .cursor_pointer()
                        .hover(move |s| s.bg(accent))
                        .map(|row| round_edges(row, first, last, p))
                        .child(IconName::Server.svg(p.muted).size(px(14.0)))
                        .child(
                            div()
                                .flex_1()
                                .text_size(p.control_space(13.0))
                                .text_color(p.fg)
                                .child(SharedString::from(name)),
                        )
                        .child(IconName::ChevronRight.svg(p.muted).size(px(14.0)))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                            this.flush_open_form(cx);
                            labonair_commands::dispatch_user(
                                cx,
                                labonair_hosts::command_ids::HOST_EDIT,
                                serde_json::json!({"host": host_id.clone()}),
                            );
                        })),
                );
            }
            page = page.child(used);

            let delete_id = id;
            page = page.child(
                settings_group("cf-danger", *p).row(
                    settings_row("cf-delete", *p, "Delete credential")
                        .description("Hosts using it fall back to password authentication.")
                        .control(
                            button(
                                "cf-delete-btn",
                                *p,
                                ButtonVariant::TintedError,
                                ButtonSize::Xs,
                            )
                            .child("Delete")
                            .on_click(cx.listener(
                                move |_this, _: &ClickEvent, _w, cx| {
                                    labonair_commands::dispatch_user(
                                        cx,
                                        labonair_hosts::command_ids::HOST_DELETE_CREDENTIAL,
                                        serde_json::json!({"id": delete_id.clone()}),
                                    );
                                },
                            )),
                        ),
                ),
            );
        }
        page.into_any_element()
    }
}
