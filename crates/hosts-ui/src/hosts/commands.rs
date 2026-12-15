// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Hosts command execution on the manager view.

use super::*;
use labonair_commands_core::{CommandError, CommandId, CommandResult};

fn host_command_error(error: labonair_errors::LabonairError) -> CommandError {
    match error {
        labonair_errors::LabonairError::NotFound(message) => CommandError::no_target(message),
        error => CommandError::failed(error.to_string()),
    }
}

impl HostManagerView {
    pub(crate) fn edit_host(
        &mut self,
        id: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), CommandError> {
        let host = self
            .hosts
            .iter()
            .find(|host| host.id == id)
            .cloned()
            .ok_or_else(|| CommandError::no_target("no saved host has this id"))?;
        self.mode = PageMode::Hosts;
        self.select_host(&host, cx);
        Ok(())
    }

    pub(crate) fn duplicate_command(
        &mut self,
        id: String,
        cx: &mut Context<Self>,
    ) -> Task<CommandResult> {
        let database = self.database.clone();
        let secrets = self.secrets.clone();
        let join = self
            .tokio
            .spawn(async move { host_store::hosts_duplicate(&database, &secrets, id).await });
        cx.spawn(async move |this, cx| {
            let host = join
                .await
                .map_err(|error| CommandError::failed(error.to_string()))?
                .map_err(host_command_error)?;
            this.update(cx, |this, cx| this.reload(cx))
                .map_err(|_| CommandError::unavailable("the Hosts view is gone"))?;
            Ok(serde_json::json!({"host": host.id}))
        })
    }

    pub(crate) fn request_delete(
        &mut self,
        id: CommandId,
        target: String,
        reply: DecisionSender,
        cx: &mut Context<Self>,
    ) {
        self.confirm = Some(match id {
            labonair_hosts::command_ids::HOST_DELETE => Confirm::Host(target),
            labonair_hosts::command_ids::HOST_DELETE_GROUP => Confirm::Group(target),
            labonair_hosts::command_ids::HOST_DELETE_CREDENTIAL => Confirm::Credential(target),
            _ => return,
        });
        self.pending_decision = Some(reply);
        cx.notify();
    }

    pub fn request_delete_forward(
        &mut self,
        host_id: &str,
        forward_id: &str,
        reply: DecisionSender,
        cx: &mut Context<Self>,
    ) -> Result<(), CommandError> {
        let host = self
            .hosts
            .iter()
            .find(|host| host.id == host_id)
            .ok_or_else(|| CommandError::no_target("no saved host has this id"))?;
        if !parse_saved(&host.tunnels)
            .iter()
            .any(|forward| forward.id == forward_id)
        {
            return Err(CommandError::no_target("no saved forward has this id"));
        }
        self.confirm = Some(Confirm::Forward {
            host: host_id.to_string(),
            forward: forward_id.to_string(),
        });
        self.pending_decision = Some(reply);
        cx.notify();
        Ok(())
    }

    pub fn delete_saved_forward_command(
        &mut self,
        host_id: String,
        forward_id: String,
        cx: &mut Context<Self>,
    ) -> Task<CommandResult> {
        let Some(host) = self.hosts.iter().find(|host| host.id == host_id) else {
            return Task::ready(Err(CommandError::no_target("no saved host has this id")));
        };
        let mut saved = parse_saved(&host.tunnels);
        let previous_len = saved.len();
        saved.retain(|forward| forward.id != forward_id);
        if saved.len() == previous_len {
            return Task::ready(Err(CommandError::no_target("no saved forward has this id")));
        }
        let tunnels = serialize_saved(&saved);
        if let Some(form) = self
            .form
            .as_mut()
            .filter(|form| form.editing_id.as_deref() == Some(host_id.as_str()))
        {
            form.forwards = saved.clone();
        }
        let database = self.database.clone();
        let secrets = self.secrets.clone();
        let id = host_id.clone();
        let saved_event = (host_id, saved);
        let join = self.tokio.spawn(async move {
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
                None,
            )
            .await
        });
        cx.spawn(async move |this, cx| {
            join.await
                .map_err(|error| CommandError::failed(error.to_string()))?
                .map_err(host_command_error)?;
            this.update(cx, |this, cx| {
                cx.emit(HostManagerEvent::ForwardsSaved {
                    host_id: saved_event.0,
                    forwards: saved_event.1,
                });
                this.reload_list_only(cx);
            })
            .map_err(|_| CommandError::unavailable("the Hosts view is gone"))?;
            Ok(serde_json::Value::Null)
        })
    }

    pub(crate) fn resolve_command_decision(
        &mut self,
        decision: labonair_commands_core::Decision,
    ) -> bool {
        let Some(reply) = self.pending_decision.take() else {
            return false;
        };
        reply.send(decision);
        true
    }

    pub(crate) fn delete_command(
        &mut self,
        id: CommandId,
        target: String,
        cx: &mut Context<Self>,
    ) -> Task<CommandResult> {
        let database = self.database.clone();
        let secrets = self.secrets.clone();
        let data_dir = self.data_dir.clone();
        let delete_target = target.clone();
        let join = self.tokio.spawn(async move {
            match id {
                labonair_hosts::command_ids::HOST_DELETE => {
                    host_store::hosts_delete(&database, &secrets, delete_target)
                        .await
                        .map_err(host_command_error)?;
                    Ok(())
                }
                labonair_hosts::command_ids::HOST_DELETE_GROUP => {
                    host_store::groups_delete(&database, delete_target)
                        .await
                        .map_err(host_command_error)?;
                    Ok(())
                }
                labonair_hosts::command_ids::HOST_DELETE_CREDENTIAL => {
                    labonair_credentials::credentials_delete(
                        &database,
                        &secrets,
                        &data_dir,
                        delete_target,
                    )
                    .await
                    .map_err(|error| {
                        if error.starts_with("Not found:") {
                            CommandError::no_target(error)
                        } else {
                            CommandError::failed(error)
                        }
                    })
                }
                _ => Err(CommandError::unavailable("unknown Hosts delete command")),
            }
        });
        cx.spawn(async move |this, cx| {
            join.await
                .map_err(|error| CommandError::failed(error.to_string()))??;
            this.update(cx, |this, cx| {
                if this
                    .form
                    .as_ref()
                    .and_then(|form| form.editing_id.as_deref())
                    == Some(target.as_str())
                    || this
                        .cred_form
                        .as_ref()
                        .and_then(|form| form.editing_id.as_deref())
                        == Some(target.as_str())
                {
                    this.reset_detail();
                }
                this.reload(cx);
            })
            .map_err(|_| CommandError::unavailable("the Hosts view is gone"))?;
            Ok(serde_json::Value::Null)
        })
    }
}
