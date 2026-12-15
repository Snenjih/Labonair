// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Hosts-UI-owned command execution contributions.

use std::rc::Rc;

use gpui::{App, Entity, Task};
use labonair_commands::{decision_channel, Commands, Decision, DecisionReceiver};
use labonair_commands_core::{Actor, CommandError, CommandId, CommandRegistryError, CommandResult};
use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize)]
struct HostIdArgs {
    host: String,
}

#[derive(Deserialize)]
struct GroupIdArgs {
    group: String,
}

#[derive(Deserialize)]
struct CredentialIdArgs {
    id: String,
}

/// Register Hosts manager operations against its shared view entity.
pub fn register_management_commands(
    commands: &mut Commands,
    manager: Entity<super::HostManagerView>,
) -> Result<(), CommandRegistryError> {
    use labonair_hosts::command_ids as ids;

    let view = manager.clone();
    commands.register(
        labonair_hosts::command_provider::edit_descriptor(),
        Rc::new(move |call, cx| {
            let args = match serde_json::from_value::<HostIdArgs>(call.args) {
                Ok(args) => args,
                Err(error) => return Task::ready(Err(CommandError::bad_args(error.to_string()))),
            };
            if call.actor == Actor::Automation {
                return Task::ready(Err(CommandError::unavailable(
                    "host editing requires the user interface",
                )));
            }
            labonair_commands::dispatch_user(
                cx,
                labonair_hosts::command_provider::OPEN,
                Value::Null,
            );
            let result = view
                .update(cx, |manager, cx| manager.edit_host(&args.host, cx))
                .map(|()| Value::Null);
            Task::ready(result)
        }),
    )?;

    let view = manager.clone();
    commands.register(
        labonair_hosts::command_provider::duplicate_descriptor(),
        Rc::new(move |call, cx| {
            let args = match serde_json::from_value::<HostIdArgs>(call.args) {
                Ok(args) => args,
                Err(error) => return Task::ready(Err(CommandError::bad_args(error.to_string()))),
            };
            view.update(cx, |manager, cx| manager.duplicate_command(args.host, cx))
        }),
    )?;

    for (id, descriptor, delete) in [
        (
            ids::HOST_DELETE,
            labonair_hosts::command_provider::delete_descriptor(),
            DeleteTarget::Host,
        ),
        (
            ids::HOST_DELETE_GROUP,
            labonair_hosts::command_provider::delete_group_descriptor(),
            DeleteTarget::Group,
        ),
        (
            ids::HOST_DELETE_CREDENTIAL,
            labonair_hosts::command_provider::delete_credential_descriptor(),
            DeleteTarget::Credential,
        ),
    ] {
        let view = manager.clone();
        commands.register(
            descriptor,
            Rc::new(move |call, cx| match delete {
                DeleteTarget::Host => {
                    let args = match serde_json::from_value::<HostIdArgs>(call.args) {
                        Ok(args) => args,
                        Err(error) => {
                            return Task::ready(Err(CommandError::bad_args(error.to_string())))
                        }
                    };
                    delete_with_confirmation(
                        view.clone(),
                        id,
                        args.host,
                        call.actor,
                        call.force,
                        cx,
                    )
                }
                DeleteTarget::Group => {
                    let args = match serde_json::from_value::<GroupIdArgs>(call.args) {
                        Ok(args) => args,
                        Err(error) => {
                            return Task::ready(Err(CommandError::bad_args(error.to_string())))
                        }
                    };
                    delete_with_confirmation(
                        view.clone(),
                        id,
                        args.group,
                        call.actor,
                        call.force,
                        cx,
                    )
                }
                DeleteTarget::Credential => {
                    let args = match serde_json::from_value::<CredentialIdArgs>(call.args) {
                        Ok(args) => args,
                        Err(error) => {
                            return Task::ready(Err(CommandError::bad_args(error.to_string())))
                        }
                    };
                    delete_with_confirmation(view.clone(), id, args.id, call.actor, call.force, cx)
                }
            }),
        )?;
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum DeleteTarget {
    Host,
    Group,
    Credential,
}

fn delete_with_confirmation(
    view: Entity<super::HostManagerView>,
    id: CommandId,
    target: String,
    actor: Actor,
    force: bool,
    cx: &mut App,
) -> Task<CommandResult> {
    if actor == Actor::Automation {
        if !force {
            return Task::ready(Err(CommandError::confirmation_required(
                "deleting Hosts data requires confirmation; pass `force: true` to proceed",
            )));
        }
        return command_delete(view, id, target, cx);
    }
    let (reply, receiver) = decision_channel();
    view.update(cx, |manager, cx| {
        manager.request_delete(id, target.clone(), reply, cx)
    });
    wait_for_decision(view, id, target, receiver, cx)
}

fn wait_for_decision(
    view: Entity<super::HostManagerView>,
    id: CommandId,
    target: String,
    receiver: DecisionReceiver,
    cx: &mut App,
) -> Task<CommandResult> {
    cx.spawn(async move |cx| {
        if receiver.await != Decision::Confirmed {
            return Err(CommandError::cancelled());
        }
        let task = cx
            .update(|cx| command_delete(view, id, target, cx))
            .map_err(|_| CommandError::unavailable("the application is shutting down"))?;
        task.await
    })
}

fn command_delete(
    view: Entity<super::HostManagerView>,
    id: CommandId,
    target: String,
    cx: &mut App,
) -> Task<CommandResult> {
    view.update(cx, |manager, cx| manager.delete_command(id, target, cx))
}
