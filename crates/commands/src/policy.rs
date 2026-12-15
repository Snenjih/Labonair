// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The SSH host access policy applied to automation calls.

use labonair_commands_core::{ArgSchema, ArgSemantics, CommandError, HostAccess, ResolvedTarget};
use serde_json::Value;

use crate::CommandServices;

/// Read the current snapshot. Fails closed: no source or a source error denies
/// the call.
pub(crate) async fn load_snapshot(cx: &mut gpui::AsyncApp) -> Result<HostAccess, CommandError> {
    let task = cx
        .update(|cx| {
            cx.try_global::<CommandServices>()
                .and_then(|services| services.host_access.clone())
                .map(|source| source.snapshot(cx))
        })
        .map_err(|_| CommandError::unavailable("the application is shutting down"))?;
    let denied = |reason: &str| {
        CommandError::denied(format!("could not verify SSH host access policy: {reason}"))
    };
    match task {
        None => Err(denied("no host access source")),
        Some(task) => task.await.map_err(|error| denied(&error)),
    }
}

/// Every host the call reaches must be allowed: those behind the resolved
/// target and those named by host-typed arguments.
pub(crate) fn check_hosts(
    access: &HostAccess,
    schema: &ArgSchema,
    args: &Value,
    resolved: &ResolvedTarget,
) -> Result<(), CommandError> {
    let allowed = resolved
        .hosts
        .iter()
        .map(String::as_str)
        .chain(argument_hosts(schema, args))
        .all(|host| access.allows(host));
    if allowed {
        Ok(())
    } else {
        Err(CommandError::denied(
            "automation access is blocked for this SSH host",
        ))
    }
}

/// A target that gained a host between the policy check and the handler call
/// was never checked.
pub(crate) fn ensure_unchanged(
    checked: &ResolvedTarget,
    current: &ResolvedTarget,
) -> Result<(), CommandError> {
    if current
        .hosts
        .iter()
        .all(|host| checked.hosts.contains(host))
    {
        Ok(())
    } else {
        Err(CommandError::unavailable(
            "the command target changed while access was checked",
        ))
    }
}

fn argument_hosts<'a>(schema: &'a ArgSchema, args: &'a Value) -> impl Iterator<Item = &'a str> {
    schema.iter().flat_map(move |spec| {
        let value = args.get(&spec.name);
        let hosts: Vec<&str> = match (spec.semantics, value) {
            (ArgSemantics::HostId, Some(Value::String(host))) => vec![host.as_str()],
            (ArgSemantics::HostIds, Some(Value::Array(items))) => {
                items.iter().filter_map(Value::as_str).collect()
            }
            _ => Vec::new(),
        };
        hosts
    })
}
