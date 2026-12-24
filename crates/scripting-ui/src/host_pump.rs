// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Serves the worker's host-call requests and reports disabled callbacks.

use std::sync::Arc;

use gpui::{App, AsyncApp};

use crate::{client::ScriptCommandClient, notify_error, runtime::ScriptRuntime};

#[derive(Clone, Copy, Default)]
struct ScriptHostPump;

impl gpui::Global for ScriptHostPump {}

pub(crate) fn sync_script_host_pump(cx: &mut App, worker: labonair_scripting::ScriptWorker) {
    if cx.try_global::<ScriptHostPump>().is_some() {
        return;
    }
    let client = ScriptCommandClient;
    cx.set_global(ScriptHostPump);
    cx.spawn(async move |cx| loop {
        match worker.try_recv_host_request() {
            Ok(Some(request)) => {
                if !request.try_begin() {
                    continue;
                }
                if request.origin != "lua" {
                    request.respond(Err("script host request has an invalid origin".into()));
                    continue;
                }
                let method = request.method.clone();
                match method.as_str() {
                    "workspace.list" => {
                        match labonair_scripting::host_calls::script_workspace_list_kind(&request.params) {
                            Ok(kind @ ("pane" | "tab" | "space")) => {
                                start_script_host_command(
                                    cx,
                                    client,
                                    request,
                                    ScriptHostCommand::List(kind),
                                );
                            }
                            Ok(_) => unreachable!("workspace list parser limits kinds"),
                            Err(error) => request.respond(Err(error)),
                        }
                    }
                    "command.invoke" => match labonair_scripting::host_calls::script_command_args(&request.params) {
                        Ok((command, args, target)) => {
                            start_script_host_command(
                                cx,
                                client,
                                request,
                                ScriptHostCommand::Invoke {
                                    command,
                                    args,
                                    target,
                                },
                            );
                        }
                        Err(error) => request.respond(Err(error)),
                    },
                    "process.exec" => match labonair_scripting::host_calls::script_exec_args(&request.params) {
                        Ok((argv, cwd, timeout)) => {
                            let spawn_result = std::thread::Builder::new()
                                .name("labonair-script-process".into())
                                .spawn(move || {
                                    let result = labonair_scripting::host_calls::run_script_process(
                                        &request,
                                        &argv,
                                        cwd.as_deref(),
                                        timeout,
                                    );
                                    request.respond(result);
                                });
                            if let Err(error) = spawn_result {
                                // The request is moved into the closure only if spawning succeeds.
                                tracing::warn!(%error, "could not start user script process worker");
                            }
                        }
                        Err(error) => request.respond(Err(error)),
                    },
                    method => request.respond(Err(format!(
                        "unsupported script host method `{method}`"
                    ))),
                }
            }
            Ok(None) => {}
            Err(error) => {
                tracing::warn!(%error, "script host request queue is unavailable");
                break;
            }
        }
        match worker.try_recv_callback_failure() {
            Ok(Some(failure)) => {
                let _ = cx.update(|app| {
                    if let Some(path) = app
                        .try_global::<ScriptRuntime>()
                        .map(|runtime| runtime.entry.clone())
                    {
                        notify_error(
                            app,
                            &path,
                            format!(
                                "Callback {} was disabled after repeated failures: {}",
                                failure.callback_id, failure.message
                            ),
                        );
                    }
                });
            }
            Ok(None) => {}
            Err(error) => tracing::warn!(%error, "script callback failure queue is unavailable"),
        }
        cx.background_executor()
            .timer(std::time::Duration::from_millis(10))
            .await;
    })
    .detach();
}

pub(crate) enum ScriptHostCommand {
    List(&'static str),
    Invoke {
        command: String,
        args: serde_json::Value,
        target: labonair_commands_core::CommandTarget,
    },
}

pub(crate) fn start_script_host_command(
    cx: &mut AsyncApp,
    client: ScriptCommandClient,
    request: labonair_scripting::ScriptHostRequest,
    command: ScriptHostCommand,
) {
    let cancel = Arc::clone(&request.cancel);
    cx.spawn(async move |cx| {
        let result = match command {
            ScriptHostCommand::List(kind) => client.list(cx, kind, cancel).await,
            ScriptHostCommand::Invoke {
                command,
                args,
                target,
            } => client.invoke(cx, command, args, target, cancel).await,
        }
        .map_err(|error| error.message);
        request.respond(result);
    })
    .detach();
}
