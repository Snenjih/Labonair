// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Loading hosts from the stores and saving the open host form.

use crate::hosts::{HostManagerEvent, HostManagerView, SaveState};
use gpui::Context;
use labonair_credentials::{self};
use labonair_forwards::serialize_saved;
use labonair_hosts::store as host_store;
use labonair_hosts::store::{HostCreateRequest, HostUpdateRequest};
use labonair_snippets::store as snippet_store;
use std::time::Duration;

impl HostManagerView {
    /// Reload hosts / groups / credentials from their capability stores.
    pub fn reload(&self, cx: &mut Context<Self>) {
        let database = self.database.clone();
        let jh = self.tokio.spawn(async move {
            let hosts = host_store::hosts_get_all(&database)
                .await
                .map_err(|error| error.to_string())?;
            let groups = host_store::groups_get_all(&database)
                .await
                .map_err(|error| error.to_string())?;
            let creds = labonair_credentials::credentials_get_all(&database)
                .await
                .map_err(|error| error.to_string())?;
            let snippets = snippet_store::snippets_get_all(&database)
                .await
                .map_err(|error| error.to_string())?
                .into_iter()
                .map(|s| (s.id, s.name))
                .collect::<Vec<_>>();
            Ok::<_, String>((hosts, groups, creds, snippets))
        });
        cx.spawn(async move |this, cx| {
            let result = jh.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(Ok((h, g, c, s))) => {
                    this.hosts = h;
                    this.groups = g;
                    this.credentials = c;
                    this.snippets = s;
                    this.refresh_ping(cx);
                    cx.notify();
                }
                Ok(Err(error)) => {
                    this.notify_error("Load hosts failed", error, "hosts:reload", cx);
                }
                Err(error) => {
                    this.notify_error("Load hosts failed", error.to_string(), "hosts:reload", cx);
                }
            });
        })
        .detach();
    }

    /// Debounced autosave of the open host or credential: bump the generation,
    /// mark the form dirty, and after 800ms save it — unless the user kept
    /// typing (generation moved on) or a save is still in flight.
    pub(crate) fn schedule_autosave(&mut self, cx: &mut Context<Self>) {
        let ready = if let Some(form) = self.form.as_ref() {
            // A new host is only created once it has an address.
            form.editing_id.is_some() || !form.address.trim().is_empty()
        } else if let Some(form) = self.cred_form.as_ref() {
            form.editing_id.is_some() || !form.name.trim().is_empty()
        } else {
            false
        };
        if !ready {
            return;
        }
        self.edit_gen = self.edit_gen.wrapping_add(1);
        self.save_state = SaveState::Pending;
        let gen = self.edit_gen;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(800))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.edit_gen != gen {
                    return;
                }
                if this.save_state == SaveState::Saving {
                    // A create is in flight; saving now would create twice.
                    this.schedule_autosave(cx);
                } else {
                    this.save_open_form(cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Save whichever detail form is open.
    fn save_open_form(&mut self, cx: &mut Context<Self>) {
        if self.form.is_some() {
            self.submit_form(cx);
        } else if self.cred_form.is_some() {
            self.submit_cred_form(cx);
        }
    }

    /// Mark the save finished and, after a moment, fade the badge back to idle.
    pub(crate) fn finish_save(&mut self, ok: bool, cx: &mut Context<Self>) {
        self.save_state = if ok {
            SaveState::Saved
        } else {
            SaveState::Error
        };
        self.saved_gen = self.saved_gen.wrapping_add(1);
        if !ok {
            return;
        }
        let gen = self.saved_gen;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(2200))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.saved_gen == gen && this.save_state == SaveState::Saved {
                    this.save_state = SaveState::Idle;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Persist a pending edit before the open form goes away.
    pub(crate) fn flush_open_form(&mut self, cx: &mut Context<Self>) {
        if self.save_state == SaveState::Pending {
            self.save_open_form(cx);
        }
    }

    fn submit_form(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.form.clone() else {
            return;
        };
        self.save_state = SaveState::Saving;
        let database = self.database.clone();
        let secrets = self.secrets.clone();
        let icon = Some(form.icon.clone().unwrap_or_default());
        let snippet_id = Some(form.snippet_id.clone().unwrap_or_default());
        let snippet_mode = Some(form.snippet_mode.clone());
        let port: i64 = form.port.trim().parse().unwrap_or(22);
        let name = if form.name.trim().is_empty() {
            form.address.clone()
        } else {
            form.name.clone()
        };
        let auth = form.auth.as_str().to_string();
        let key_path = (!form.key_path.trim().is_empty()).then(|| form.key_path.trim().to_string());
        let default_path =
            (!form.default_path.trim().is_empty()).then(|| form.default_path.trim().to_string());
        let password = (!form.password.is_empty()).then(|| form.password.clone());
        // On edit: only send `Some(_)` when the user actually typed a new
        // sudo password (the host store interprets `Some("")` as "clear").
        let sudo_password = if form.sudo_clear {
            Some(String::new())
        } else {
            (!form.sudo_password.is_empty()).then(|| form.sudo_password.clone())
        };
        let default_path_sftp = Some(form.default_path_sftp.trim().to_string());
        let keep_alive_interval: Option<i64> = form.keep_alive_interval.trim().parse().ok();
        let keep_alive_tries: Option<i64> = form.keep_alive_tries.trim().parse().ok();
        let notes = Some(form.notes.trim().to_string());
        let pin_to_top = form.pin_to_top;
        let group_id = form.group.clone();
        let cred_id = form.credential.clone();
        let jump_host_id = form.jump_host.clone();
        let tunnels_json = serialize_saved(&form.forwards);
        let block_agent_access = form.block_agent_access;
        let editing = form.editing_id.clone();
        let addr = form.address.trim().to_string();
        let user = form.username.trim().to_string();

        let create_request = HostCreateRequest {
            name,
            host_address: addr,
            port,
            username: user,
            auth_method: auth,
            private_key_path: key_path,
            group_id,
            tags: None,
            password,
            sudo_password,
            default_path_ssh: default_path,
            default_path_sftp,
            pin_to_top: Some(pin_to_top),
            keep_alive_interval,
            keep_alive_tries,
            sort_order: None,
            tunnels: Some(tunnels_json),
            startup_snippet_id: snippet_id,
            startup_snippet_mode: snippet_mode,
            credential_id: cred_id,
            jump_host_id,
            notes,
            icon,
            block_agent_access: Some(block_agent_access),
        };
        let jh = self.tokio.spawn(async move {
            match editing {
                Some(id) => {
                    let request = HostUpdateRequest {
                        id,
                        name: Some(create_request.name.clone()),
                        host_address: Some(create_request.host_address.clone()),
                        port: Some(create_request.port),
                        username: Some(create_request.username.clone()),
                        auth_method: Some(create_request.auth_method.clone()),
                        private_key_path: create_request.private_key_path.clone(),
                        group_id: create_request.group_id.clone(),
                        tags: create_request.tags.clone(),
                        password: create_request.password.clone(),
                        sudo_password: create_request.sudo_password.clone(),
                        default_path_ssh: create_request.default_path_ssh.clone(),
                        default_path_sftp: create_request.default_path_sftp.clone(),
                        pin_to_top: create_request.pin_to_top,
                        keep_alive_interval: create_request.keep_alive_interval,
                        keep_alive_tries: create_request.keep_alive_tries,
                        sort_order: create_request.sort_order,
                        tunnels: create_request.tunnels.clone(),
                        startup_snippet_id: create_request.startup_snippet_id.clone(),
                        startup_snippet_mode: create_request.startup_snippet_mode.clone(),
                        credential_id: Some(
                            create_request.credential_id.clone().unwrap_or_default(),
                        ),
                        jump_host_id: Some(create_request.jump_host_id.clone().unwrap_or_default()),
                        notes: create_request.notes.clone(),
                        icon: create_request.icon.clone(),
                        block_agent_access: create_request.block_agent_access,
                    };
                    host_store::hosts_update(&database, &secrets, request)
                        .await
                        .map(|host| host.id)
                }
                None => host_store::hosts_create(&database, &secrets, create_request)
                    .await
                    .map(|host| host.id),
            }
        });
        let saved_forwards = form.forwards.clone();
        cx.spawn(async move |this, cx| {
            let result = jh.await;
            let _ = this.update(cx, |this, cx| {
                let (saved_id, error) = match result {
                    Ok(Ok(id)) => (Some(id), None),
                    Ok(Err(error)) => (None, Some(error.to_string())),
                    Err(error) => (None, Some(error.to_string())),
                };
                if let Some(error) = error {
                    this.notify_error("Save host failed", error, "hosts:save", cx);
                }
                let ok = saved_id.is_some();
                if let Some(host_id) = saved_id.clone() {
                    cx.emit(HostManagerEvent::ForwardsSaved {
                        host_id,
                        forwards: saved_forwards,
                    });
                }
                if let (Some(id), Some(form)) = (saved_id, this.form.as_mut()) {
                    // A created host is now an existing one: later autosaves
                    // update it instead of creating another. Typed secrets are
                    // stored, so the form must not re-send them.
                    form.editing_id = Some(id);
                    form.password.clear();
                    form.sudo_password_set |= !form.sudo_password.is_empty();
                    form.sudo_password_set &= !form.sudo_clear;
                    form.sudo_password.clear();
                    form.sudo_clear = false;
                }
                this.finish_save(ok, cx);
                // Refresh the list rows (name / group / pin may have changed)
                // without disturbing the open form.
                this.reload_list_only(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Re-fetch just the host/group rows (used after autosave — must not touch
    /// `self.form`).
    pub(crate) fn reload_list_only(&self, cx: &mut Context<Self>) {
        let database = self.database.clone();
        let jh = self.tokio.spawn(async move {
            let hosts = host_store::hosts_get_all(&database)
                .await
                .map_err(|error| error.to_string())?;
            let groups = host_store::groups_get_all(&database)
                .await
                .map_err(|error| error.to_string())?;
            Ok::<_, String>((hosts, groups))
        });
        cx.spawn(async move |this, cx| {
            let result = jh.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(Ok((h, g))) => {
                    this.hosts = h;
                    this.groups = g;
                    cx.notify();
                }
                Ok(Err(error)) => {
                    this.notify_error("Reload hosts failed", error, "hosts:reload-list", cx);
                }
                Err(error) => this.notify_error(
                    "Reload hosts failed",
                    error.to_string(),
                    "hosts:reload-list",
                    cx,
                ),
            });
        })
        .detach();
    }
}
