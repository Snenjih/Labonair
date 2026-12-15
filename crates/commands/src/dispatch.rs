// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

use gpui::{AnyWindowHandle, App, AsyncApp, Task};
use labonair_commands_core::{
    Actor, CommandDescriptor, CommandError, CommandErrorCode, CommandId, CommandResult,
    CommandTarget, HostAccess, ResolvedTarget, Scope,
};
use serde_json::Value;

use crate::{policy, Call, CommandServices, Commands, Handler};

struct Prepared {
    descriptor: CommandDescriptor,
    handler: Handler,
    args: Value,
    force: bool,
}

/// Run a command. Validation happens before this returns; everything else runs
/// in a task of its own, never inside the caller's entity update. Dropping the
/// returned task stops waiting for the result; work the handler already
/// started continues.
pub fn dispatch(
    cx: &mut App,
    id: CommandId,
    args: Value,
    actor: Actor,
    target: CommandTarget,
) -> Task<CommandResult> {
    dispatch_with_window(cx, id, args, actor, target, None)
}

fn dispatch_with_window(
    cx: &mut App,
    id: CommandId,
    args: Value,
    actor: Actor,
    target: CommandTarget,
    source_window: Option<AnyWindowHandle>,
) -> Task<CommandResult> {
    let prepared = match prepare(cx, id, &args, &target) {
        Ok(prepared) => prepared,
        Err(error) => return Task::ready(Err(error)),
    };
    cx.spawn(async move |cx| run(prepared, actor, target, source_window, cx).await)
}

/// [`dispatch`] for a person using the UI: the task is detached and a failure
/// goes to the error sink, except `cancelled`, which stays silent.
pub fn dispatch_user(cx: &mut App, id: CommandId, args: Value) {
    dispatch_user_to(cx, id, args, CommandTarget::default());
}

/// [`dispatch`] for a person using the UI with an explicit target. The task
/// is detached and a failure goes to the error sink, except `cancelled`.
pub fn dispatch_user_to(cx: &mut App, id: CommandId, args: Value, target: CommandTarget) {
    let task = dispatch_with_window(cx, id, args, Actor::User, target, cx.active_window());
    cx.spawn(async move |cx| {
        let Err(error) = task.await else {
            return;
        };
        if error.code == CommandErrorCode::Cancelled {
            return;
        }
        cx.update(|cx| report(cx, id, &error)).ok();
    })
    .detach();
}

fn report(cx: &mut App, id: CommandId, error: &CommandError) {
    let descriptor = cx
        .try_global::<Commands>()
        .and_then(|commands| commands.descriptor(id))
        .cloned();
    let sink = cx
        .try_global::<CommandServices>()
        .and_then(|services| services.error_sink.clone());
    match (descriptor, sink) {
        (Some(descriptor), Some(sink)) => sink(&descriptor, error, cx),
        _ => tracing::warn!(command = %id, %error, "command failed with no error sink"),
    }
}

fn prepare(
    cx: &App,
    id: CommandId,
    args: &Value,
    target: &CommandTarget,
) -> Result<Prepared, CommandError> {
    let unknown = || CommandError::unavailable(format!("unknown command `{id}`"));
    let commands = cx.try_global::<Commands>().ok_or_else(unknown)?;
    let descriptor = commands.descriptor(id).ok_or_else(unknown)?;
    let mut args = descriptor.args.validate(args)?;
    let force = matches!(
        args.as_object_mut()
            .and_then(|object| object.remove("force")),
        Some(Value::Bool(true))
    );
    if matches!(descriptor.scope, Scope::App | Scope::Window) && !target.is_empty() {
        return Err(CommandError::unavailable(format!(
            "`{id}` does not accept an explicit target"
        )));
    }
    if descriptor.target_required && target.is_empty() {
        return Err(CommandError::no_target(format!(
            "`{id}` needs an explicit target"
        )));
    }
    let handler = commands
        .handler(id)
        .cloned()
        .ok_or_else(|| CommandError::unavailable(format!("`{id}` cannot be run here")))?;
    Ok(Prepared {
        descriptor: descriptor.clone(),
        handler,
        args,
        force,
    })
}

async fn run(
    prepared: Prepared,
    actor: Actor,
    target: CommandTarget,
    source_window: Option<AnyWindowHandle>,
    cx: &mut AsyncApp,
) -> CommandResult {
    let Prepared {
        descriptor,
        handler,
        args,
        force,
    } = prepared;
    let explicit_target = !target.is_empty();
    let snapshot = match actor {
        Actor::Automation => Some(policy::load_snapshot(cx).await?),
        Actor::User => None,
    };
    let unavailable = |_| CommandError::unavailable("the application is shutting down");
    let (checked, window) = cx
        .update(|cx| resolve(cx, &descriptor, &target, source_window))
        .map_err(unavailable)??;
    if let Some(snapshot) = &snapshot {
        policy::check_hosts(snapshot, &descriptor.args, &args, &checked)?;
    }
    let running = cx
        .update(|cx| {
            let (resolved, window) = if snapshot.is_some() {
                let (resolved, window) = resolve(cx, &descriptor, &target, source_window)?;
                policy::ensure_unchanged(&checked, &resolved)?;
                (resolved, window)
            } else {
                (checked, window)
            };
            let call = Call {
                args,
                actor,
                target: resolved,
                explicit_target,
                window,
                force,
                hosts: snapshot.unwrap_or_else(HostAccess::unrestricted),
            };
            Ok::<_, CommandError>(handler(call, cx))
        })
        .map_err(unavailable)??;
    running.await
}

fn resolve(
    cx: &App,
    descriptor: &CommandDescriptor,
    target: &CommandTarget,
    source_window: Option<AnyWindowHandle>,
) -> Result<(ResolvedTarget, Option<gpui::AnyWindowHandle>), CommandError> {
    let services = cx.try_global::<CommandServices>();
    let window = source_window.or_else(|| services.and_then(|services| services.main_window));
    match descriptor.scope {
        Scope::App => Ok((ResolvedTarget::default(), window)),
        Scope::Window => match window {
            Some(window) => Ok((ResolvedTarget::default(), Some(window))),
            None => Err(CommandError::unavailable("no window available")),
        },
        Scope::Space | Scope::Tab | Scope::Pane | Scope::Terminal | Scope::Editor => {
            let resolver = services
                .and_then(|services| services.resolver.as_ref())
                .ok_or_else(|| CommandError::unavailable("no target resolver available"))?;
            let resolved = resolver.resolve(
                descriptor.scope,
                target,
                descriptor.target_required,
                descriptor.host_reach,
                cx,
            )?;
            Ok((resolved, window))
        }
    }
}
