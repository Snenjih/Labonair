// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Confirmation dialog for destructive Hosts commands.

use super::*;

impl HostManagerView {
    /// Confirmation for destructive Hosts commands and the host manager.
    pub(super) fn render_confirm(
        &mut self,
        window: &Window,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let confirm = self.confirm.clone()?;
        let (title, body): (&str, String) = match &confirm {
            Confirm::Host(id) => {
                let name = self
                    .hosts
                    .iter()
                    .find(|h| h.id == *id)
                    .map(|h| h.name.clone())
                    .unwrap_or_default();
                let mut body = format!("\u{201c}{name}\u{201d} and its stored passwords will be removed. This can't be undone.");
                let users = dependents_of_jump(&self.hosts, id);
                if !users.is_empty() {
                    body.push_str(&format!(" Used as jump host by: {}.", users.join(", ")));
                }
                ("Delete host?", body)
            }
            Confirm::Credential(id) => {
                let used = self
                    .hosts
                    .iter()
                    .filter(|h| h.credential_id.as_deref() == Some(id.as_str()))
                    .count();
                let generated = self
                    .credentials
                    .iter()
                    .find(|c| c.id == *id)
                    .and_then(|c| c.key_path.as_deref())
                    .is_some_and(|path| {
                        std::path::Path::new(path).starts_with(self.data_dir.join("keys"))
                    });
                let mut body =
                    String::from("The credential and its stored secret will be removed.");
                if used > 0 {
                    body.push_str(&format!(
                        " {used} host{} using it will fall back to password authentication.",
                        if used == 1 { "" } else { "s" }
                    ));
                }
                if generated {
                    body.push_str(" The generated key file will be deleted too.");
                }
                ("Delete credential?", body)
            }
            Confirm::Group(id) => {
                let name = self
                    .groups
                    .iter()
                    .find(|group| group.id == *id)
                    .map(|group| group.name.clone())
                    .unwrap_or_default();
                (
                    "Delete group?",
                    format!("The host group “{name}” will be removed."),
                )
            }
            Confirm::Forward { host, forward } => {
                let host_name = self
                    .hosts
                    .iter()
                    .find(|saved_host| saved_host.id == *host)
                    .map(|saved_host| saved_host.name.as_str())
                    .unwrap_or("this host");
                let label = self
                    .hosts
                    .iter()
                    .find(|saved_host| saved_host.id == *host)
                    .and_then(|saved_host| {
                        parse_saved(&saved_host.tunnels)
                            .into_iter()
                            .find(|f| f.id == *forward)
                    })
                    .and_then(|saved_forward| saved_forward.name)
                    .unwrap_or_else(|| forward.clone());
                (
                    "Delete saved forward?",
                    format!("“{label}” will be removed from {host_name}."),
                )
            }
        };
        let prompt = labonair_ui_kit::ConfirmPrompt::destructive(title, body, "Delete");
        let this = cx.entity();
        let cancel = this.clone();
        Some(labonair_ui_kit::confirm_dialog_floating(
            "hosts-confirm",
            *p,
            &prompt,
            move |_, _, cx| {
                cancel.update(cx, |v, cx| {
                    v.confirm = None;
                    v.resolve_command_decision(labonair_commands_core::Decision::Cancelled);
                    cx.notify();
                })
            },
            move |_, _, cx| {
                this.update(cx, |v, cx| {
                    v.confirm = None;
                    v.resolve_command_decision(labonair_commands_core::Decision::Confirmed);
                    cx.notify();
                })
            },
            window,
            cx,
        ))
    }
}
