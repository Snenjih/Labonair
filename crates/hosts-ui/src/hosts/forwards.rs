// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Saved port forwards and their live state.

use super::ForwardLive;
use crate::hosts::{HostManagerEvent, HostManagerView};
use gpui::Context;
use labonair_forwards::{parse_saved, serialize_saved, HostForwards, SavedForward};
use labonair_hosts::store as host_store;
use labonair_hosts::store::HostUpdateRequest;
use labonair_ssh::ForwardId;
use std::collections::HashMap;

impl HostManagerView {
    /// Replace the live forward-state snapshot (called by the workspace each
    /// poll tick). Only notifies when it actually changed.
    pub fn set_forward_states(
        &mut self,
        states: HashMap<ForwardId, ForwardLive>,
        cx: &mut Context<Self>,
    ) {
        if self.forward_states != states {
            self.forward_states = states;
            cx.notify();
        }
    }

    /// Typed saved forwards of a host from the catalog.
    pub fn saved_forwards(&self, host_id: &str) -> Vec<SavedForward> {
        self.hosts
            .iter()
            .find(|h| h.id == host_id)
            .map(|h| parse_saved(&h.tunnels))
            .unwrap_or_default()
    }

    /// Saved forwards of every host, for conflict hints.
    pub(crate) fn all_host_forwards(&self) -> Vec<HostForwards> {
        self.hosts
            .iter()
            .map(|h| HostForwards {
                host_id: h.id.clone(),
                host_name: h.name.clone(),
                forwards: parse_saved(&h.tunnels),
            })
            .collect()
    }

    /// Upsert one saved forward (by id) into a host's `tunnels` column through
    /// the same typed update path the form uses.
    pub fn save_forward(&mut self, host_id: &str, forward: SavedForward, cx: &mut Context<Self>) {
        let Some(host) = self.hosts.iter().find(|h| h.id == host_id) else {
            return;
        };
        let mut saved = parse_saved(&host.tunnels);
        match saved.iter_mut().find(|f| f.id == forward.id) {
            Some(existing) => *existing = forward,
            None => saved.push(forward),
        }
        let tunnels = serialize_saved(&saved);
        // Keep an open form for this host in sync so its next autosave does
        // not overwrite the upsert.
        if let Some(form) = self
            .form
            .as_mut()
            .filter(|f| f.editing_id.as_deref() == Some(host_id))
        {
            form.forwards = saved.clone();
        }
        let database = self.database.clone();
        let secrets = self.secrets.clone();
        let id = host_id.to_string();
        let saved_event = (id.clone(), saved);
        let jh = self.tokio.spawn(async move {
            host_store::hosts_update(
                &database,
                &secrets,
                HostUpdateRequest {
                    id,
                    name: None,
                    host_address: None,
                    port: None,
                    username: None,
                    auth_method: None,
                    private_key_path: None,
                    group_id: None,
                    tags: None,
                    password: None,
                    sudo_password: None,
                    default_path_ssh: None,
                    default_path_sftp: None,
                    pin_to_top: None,
                    keep_alive_interval: None,
                    keep_alive_tries: None,
                    sort_order: None,
                    tunnels: Some(tunnels),
                    startup_snippet_id: None,
                    startup_snippet_mode: None,
                    credential_id: None,
                    jump_host_id: None,
                    notes: None,
                    icon: None,
                    block_agent_access: None,
                },
            )
            .await
        });
        cx.spawn(async move |this, cx| {
            let result = jh.await;
            let _ = this.update(cx, |this, cx| {
                match &result {
                    Ok(Ok(_)) => cx.emit(HostManagerEvent::ForwardsSaved {
                        host_id: saved_event.0,
                        forwards: saved_event.1,
                    }),
                    Ok(Err(error)) => this.notify_error(
                        "Save port forward failed",
                        error.to_string(),
                        "hosts:save-forward",
                        cx,
                    ),
                    Err(error) => this.notify_error(
                        "Save port forward failed",
                        error.to_string(),
                        "hosts:save-forward",
                        cx,
                    ),
                }
                this.reload_list_only(cx)
            });
        })
        .detach();
    }
}
