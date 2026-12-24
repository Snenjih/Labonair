// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Host detail sub-page tabs.

use super::*;

impl HostManagerView {
    pub(super) fn render_host_detail(
        &mut self,
        p: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(form) = self.form.clone() else {
            return div().into_any_element();
        };
        let tab_token = match form.tab {
            FormTab::General => "general",
            FormTab::Ssh => "ssh",
            FormTab::Sftp => "sftp",
            FormTab::Tunnels => "tunnels",
        };
        let tabs = self.segmented(
            "host-tabs",
            tab_token,
            [
                ("general", "General"),
                ("ssh", "SSH"),
                ("sftp", "SFTP"),
                ("tunnels", "Port forwards"),
            ],
            p,
            |this, key, cx| {
                if let Some(form) = this.form.as_mut() {
                    form.tab = match key {
                        "ssh" => FormTab::Ssh,
                        "sftp" => FormTab::Sftp,
                        "tunnels" => FormTab::Tunnels,
                        _ => FormTab::General,
                    };
                }
                this.dropdown = None;
                cx.notify();
            },
            cx,
        );
        let content = match form.tab {
            FormTab::General => self.render_general_tab(&form, p, window, cx),
            FormTab::Ssh => self.render_ssh_tab(&form, p, window, cx),
            FormTab::Sftp => self.render_sftp_tab(p, window, cx),
            FormTab::Tunnels => self.render_tunnels_tab(form.editing_id.clone(), p, window, cx),
        };
        v_stack()
            .gap(p.space(20.0))
            .child(h_stack().child(tabs))
            .child(content)
            .into_any_element()
    }

    pub(super) fn render_general_tab(
        &mut self,
        form: &HostForm,
        p: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let editing = form.editing_id.clone();
        let port_invalid = !valid_port(&form.port);

        let connection = settings_group("hf-connection", *p)
            .title("Connection")
            .row(
                settings_row("hf-name", *p, "Display name")
                    .description("The label shown in lists and tab titles.")
                    .control(self.text_control(
                        FieldSpec {
                            key: FieldKey::Host(HostField::Name),
                            kind: InputKind::Single,
                            placeholder: "My server",
                        },
                        false,
                        window,
                        cx,
                        p,
                    )),
            )
            .row(
                settings_row("hf-address", *p, "Host / IP address")
                    .description("The host name or address to connect to.")
                    .control(self.text_control(
                        FieldSpec {
                            key: FieldKey::Host(HostField::Address),
                            kind: InputKind::Single,
                            placeholder: "example.com",
                        },
                        false,
                        window,
                        cx,
                        p,
                    )),
            )
            .row(
                settings_row("hf-port", *p, "Port")
                    .description(if port_invalid {
                        "Enter a port between 1 and 65535 (22 is used otherwise)."
                    } else {
                        "The SSH port of the host."
                    })
                    .control(self.text_control(
                        FieldSpec {
                            key: FieldKey::Host(HostField::Port),
                            kind: InputKind::Single,
                            placeholder: "22",
                        },
                        port_invalid,
                        window,
                        cx,
                        p,
                    )),
            );

        let mut group_options: Vec<SelectOption> = vec![("".into(), "None".into())];
        group_options.extend(self.groups.iter().map(|g| {
            (
                SharedString::from(g.id.clone()),
                SharedString::from(g.name.clone()),
            )
        }));
        let group_label = form
            .group
            .as_deref()
            .and_then(|id| self.groups.iter().find(|g| g.id == id))
            .map(|g| g.name.clone())
            .unwrap_or_else(|| "None".to_string());
        let general = settings_group("hf-general", *p)
            .title("General")
            .row(
                settings_row("hf-group", *p, "Group")
                    .description("Groups appear as filters above the host list.")
                    .control(self.select_control(
                        SelectSpec {
                            id: "hf-group-select",
                            label: group_label,
                            kind: DropdownKind::Group,
                            options: group_options,
                            selected: form.group.clone().unwrap_or_default(),
                        },
                        p,
                        cx,
                    )),
            )
            .row(self.switch_row(
                SwitchSpec {
                    id: "hf-pin",
                    title: "Pin to top",
                    description: "Always show this host first.",
                    on: form.pin_to_top,
                },
                p,
                cx,
                |this, on| {
                    if let Some(form) = this.form.as_mut() {
                        form.pin_to_top = on;
                    }
                },
            ));

        let auth = form.auth;
        let auth_token = auth.as_str();
        let auth_picker = self.segmented(
            "hf-auth-method",
            auth_token,
            [
                ("password", "Password"),
                ("key", "SSH Key"),
                ("credential", "Credential"),
                ("none", "None"),
            ],
            p,
            |this, key, cx| {
                if let Some(form) = this.form.as_mut() {
                    form.auth = AuthMethod::from_str(key);
                }
                this.dropdown = None;
                this.schedule_autosave(cx);
            },
            cx,
        );
        let mut authentication = settings_group("hf-auth", *p)
            .title("Authentication")
            .row(
                settings_row("hf-username", *p, "Username")
                    .description("The account to log in as.")
                    .control(self.text_control(
                        FieldSpec {
                            key: FieldKey::Host(HostField::Username),
                            kind: InputKind::Single,
                            placeholder: "root",
                        },
                        false,
                        window,
                        cx,
                        p,
                    )),
            )
            .row(
                settings_row("hf-auth-row", *p, "Auth method")
                    .description("How Labonair proves who you are to this host.")
                    .control(auth_picker),
            );
        authentication = match auth {
            AuthMethod::Password => authentication.row(
                settings_row("hf-password", *p, "Password")
                    .description("Stored in the secret store, never in the database.")
                    .control(self.text_control(
                        FieldSpec {
                            key: FieldKey::Host(HostField::Password),
                            kind: InputKind::Masked,
                            placeholder: "Password",
                        },
                        false,
                        window,
                        cx,
                        p,
                    )),
            ),
            AuthMethod::Key => authentication.row(
                settings_row("hf-key-path", *p, "Private key file")
                    .description("Path to the private key, for example ~/.ssh/id_ed25519.")
                    .control(self.text_control(
                        FieldSpec {
                            key: FieldKey::Host(HostField::KeyPath),
                            kind: InputKind::Single,
                            placeholder: "~/.ssh/id_ed25519",
                        },
                        false,
                        window,
                        cx,
                        p,
                    )),
            ),
            AuthMethod::Credential => {
                let mut options: Vec<SelectOption> = vec![("".into(), "None".into())];
                options.extend(self.credentials.iter().map(|c| {
                    (
                        SharedString::from(c.id.clone()),
                        SharedString::from(credential_label(c)),
                    )
                }));
                let label = form
                    .credential
                    .as_deref()
                    .and_then(|id| self.credentials.iter().find(|c| c.id == id))
                    .map(credential_label)
                    .unwrap_or_else(|| "None".to_string());
                let origin = editing.clone();
                authentication.row(
                    settings_row("hf-credential", *p, "Credential")
                        .description("Reuse a saved password or SSH key.")
                        .extra(
                            h_stack().justify_end().pt(p.space(4.0)).child(
                                button(
                                    "hf-new-credential",
                                    *p,
                                    ButtonVariant::Link,
                                    ButtonSize::Xs,
                                )
                                .child("+ Create new credential")
                                .on_click(cx.listener(
                                    move |this, _: &ClickEvent, _w, cx| {
                                        // The host must exist so the credential page
                                        // can send the user back to it.
                                        this.flush_open_form(cx);
                                        this.mode = PageMode::Credentials;
                                        this.new_credential(origin.clone(), cx);
                                    },
                                )),
                            ),
                        )
                        .control(self.select_control(
                            SelectSpec {
                                id: "hf-credential-select",
                                label,
                                kind: DropdownKind::Credential,
                                options,
                                selected: form.credential.clone().unwrap_or_default(),
                            },
                            p,
                            cx,
                        )),
                )
            }
            AuthMethod::None => authentication,
        };

        let mut jump_options: Vec<SelectOption> =
            vec![("".into(), "None (direct connection)".into())];
        for host in &self.hosts {
            let blocked = editing
                .as_deref()
                .is_some_and(|id| jump_creates_cycle(&self.hosts, id, &host.id))
                || jump_depth(&self.hosts, &host.id) > MAX_JUMP_HOPS;
            if !blocked {
                jump_options.push((
                    SharedString::from(host.id.clone()),
                    SharedString::from(host.name.clone()),
                ));
            }
        }
        let jump_label = form
            .jump_host
            .as_deref()
            .and_then(|id| self.hosts.iter().find(|h| h.id == id))
            .map(|h| h.name.clone())
            .unwrap_or_else(|| "None (direct connection)".to_string());
        let route_row = form.jump_host.as_deref().map(|jid| {
            let mut names = self.route_labels(jid);
            names.push(
                self.hosts
                    .iter()
                    .find(|h| h.id == jid)
                    .map(|h| h.name.clone())
                    .unwrap_or_default(),
            );
            let mut text = format!(
                "You \u{2192} {} \u{2192} this host",
                names.join(" \u{2192} ")
            );
            if names.len() >= MAX_JUMP_HOPS {
                text.push_str(&format!(" (at most {MAX_JUMP_HOPS} hops are supported)"));
            }
            settings_row("hf-jump-route", *p, "Route").description(text)
        });
        let mut jump = settings_group("hf-jump", *p)
            .title("Jump host (ProxyJump)")
            .row(
                settings_row("hf-jump-row", *p, "Via jump host")
                    .description("Connect through another host as a bastion / jump server.")
                    .control(self.select_control(
                        SelectSpec {
                            id: "hf-jump-select",
                            label: jump_label,
                            kind: DropdownKind::JumpHost,
                            options: jump_options,
                            selected: form.jump_host.clone().unwrap_or_default(),
                        },
                        p,
                        cx,
                    )),
            );
        if let Some(row) = route_row {
            jump = jump.row(row);
        }

        let notes_input = self.input_for(
            FieldKey::Host(HostField::Notes),
            InputKind::Multi,
            "Notes, runbook, reminders\u{2026}",
            window,
            cx,
        );
        let notes = settings_group("hf-notes", *p).title("Notes / runbook").row(
            div().p(p.control_space(12.0)).child(text_area_surface(
                "hf-notes-field",
                *p,
                if self.focused_input == Some(FieldKey::Host(HostField::Notes)) {
                    TextFieldState::Focused
                } else {
                    TextFieldState::Normal
                },
                text_input(&notes_input, *p),
            )),
        );

        v_stack()
            .gap(p.space(20.0))
            .child(connection)
            .child(general)
            .child(authentication)
            .child(jump)
            .child(notes)
            .into_any_element()
    }

    pub(super) fn render_ssh_tab(
        &mut self,
        form: &HostForm,
        p: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let interval_invalid = !valid_optional_number(&form.keep_alive_interval);
        let tries_invalid = !valid_optional_number(&form.keep_alive_tries);
        let connection = settings_group("hs-connection", *p)
            .title("Connection")
            .row(
                settings_row("hs-path", *p, "Default path")
                    .description("Runs `cd <path>` automatically after connecting.")
                    .control(self.text_control(
                        FieldSpec {
                            key: FieldKey::Host(HostField::DefaultPath),
                            kind: InputKind::Single,
                            placeholder: "/home/user/projects",
                        },
                        false,
                        window,
                        cx,
                        p,
                    )),
            )
            .row(
                settings_row("hs-keepalive", *p, "Keep-alive interval (s)")
                    .description("Seconds between keep-alive packets. Empty uses the default.")
                    .control(self.text_control(
                        FieldSpec {
                            key: FieldKey::Host(HostField::KeepAliveInterval),
                            kind: InputKind::Single,
                            placeholder: "25",
                        },
                        interval_invalid,
                        window,
                        cx,
                        p,
                    )),
            )
            .row(
                settings_row("hs-tries", *p, "Max tries")
                    .description("Missed keep-alives before the connection is dropped.")
                    .control(self.text_control(
                        FieldSpec {
                            key: FieldKey::Host(HostField::KeepAliveTries),
                            kind: InputKind::Single,
                            placeholder: "3",
                        },
                        tries_invalid,
                        window,
                        cx,
                        p,
                    )),
            );

        let sudo_set = form.sudo_password_set && !form.sudo_clear;
        let mut sudo_control = h_stack().items_center().gap(p.space(8.0));
        if sudo_set {
            sudo_control = sudo_control.child(
                button(
                    "hs-sudo-remove",
                    *p,
                    ButtonVariant::Outlined,
                    ButtonSize::Xs,
                )
                .child("Remove")
                .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                    if let Some(form) = this.form.as_mut() {
                        form.sudo_clear = true;
                        form.sudo_password.clear();
                    }
                    // Recreate the field without the "set" placeholder.
                    this.inputs.remove(&FieldKey::Host(HostField::SudoPassword));
                    this.schedule_autosave(cx);
                })),
            );
        }
        sudo_control = sudo_control.child(self.text_control(
            FieldSpec {
                key: FieldKey::Host(HostField::SudoPassword),
                kind: InputKind::Masked,
                placeholder: if sudo_set {
                    "\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022} (set)"
                } else {
                    "Sudo password"
                },
            },
            false,
            window,
            cx,
            p,
        ));
        let sudo = settings_group("hs-sudo", *p).title("Sudo").row(
            settings_row("hs-sudo-row", *p, "Sudo password autofill")
                .description(
                    "Automatically fills sudo password prompts. Stored in the system keychain.",
                )
                .control(sudo_control),
        );

        let agent = settings_group("hs-agent", *p)
            .title("Automation access")
            .row(self.switch_row(
            SwitchSpec {
                id: "hs-block-agent",
                title: "Block automation access",
                description:
                    "Denies automation (control socket, CLI, Lua) access to this host's sessions.",
                on: form.block_agent_access,
            },
            p,
            cx,
            |this, on| {
                if let Some(form) = this.form.as_mut() {
                    form.block_agent_access = on;
                }
            },
        ));

        let mut snippet_options: Vec<SelectOption> = vec![("".into(), "None (disabled)".into())];
        snippet_options.extend(self.snippets.iter().map(|(id, name)| {
            (
                SharedString::from(id.clone()),
                SharedString::from(name.clone()),
            )
        }));
        let snippet_label = form
            .snippet_id
            .as_deref()
            .and_then(|sid| self.snippets.iter().find(|(id, _)| id == sid))
            .map(|(_, name)| name.clone())
            .unwrap_or_else(|| "None (disabled)".to_string());
        let mut startup = settings_group("hs-startup", *p)
            .title("Startup snippet")
            .row(
                settings_row("hs-snippet", *p, "Snippet")
                    .description("Runs automatically when this host connects via SSH.")
                    .control(self.select_control(
                        SelectSpec {
                            id: "hs-snippet-select",
                            label: snippet_label,
                            kind: DropdownKind::Snippet,
                            options: snippet_options,
                            selected: form.snippet_id.clone().unwrap_or_default(),
                        },
                        p,
                        cx,
                    )),
            );
        if form.snippet_id.is_some() {
            let mode_token = if form.snippet_mode == "inject" {
                "inject"
            } else {
                "execute"
            };
            startup = startup.row(
                settings_row("hs-snippet-mode", *p, "Run mode")
                    .description("Execute presses enter; Inject only types the snippet.")
                    .control(self.segmented(
                        "hs-snippet-mode-seg",
                        mode_token,
                        [("execute", "Execute"), ("inject", "Inject")],
                        p,
                        |this, key, cx| {
                            if let Some(form) = this.form.as_mut() {
                                form.snippet_mode = key.to_string();
                            }
                            this.schedule_autosave(cx);
                        },
                        cx,
                    )),
            );
        }

        v_stack()
            .gap(p.space(20.0))
            .child(connection)
            .child(sudo)
            .child(agent)
            .child(startup)
            .into_any_element()
    }

    pub(super) fn render_sftp_tab(
        &mut self,
        p: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        settings_group("hp-connection", *p)
            .title("Connection")
            .row(
                settings_row("hp-path", *p, "Default path")
                    .description("Opens this directory in the SFTP file browser on connect.")
                    .control(self.text_control(
                        FieldSpec {
                            key: FieldKey::Host(HostField::DefaultPathSftp),
                            kind: InputKind::Single,
                            placeholder: "/var/www",
                        },
                        false,
                        window,
                        cx,
                        p,
                    )),
            )
            .into_any_element()
    }
}
