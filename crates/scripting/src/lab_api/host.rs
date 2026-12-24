// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Host-backed `lab` functions: command invocation, process execution, panes, tabs, spaces and notifications.

use super::super::*;

pub(super) fn install(
    lua: &Lua,
    lab: &mlua::Table,
    host_sender: &SyncSender<ScriptHostRequest>,
    host_deadline: &Arc<Mutex<Option<Instant>>>,
) -> Result<(), ScriptError> {
    let invoke_deadline = Arc::clone(host_deadline);
    let invoke_sender = host_sender.clone();
    let exec_deadline = Arc::clone(host_deadline);
    let exec_sender = host_sender.clone();
    lab.set(
        "invoke",
        lua.create_function(
            move |lua, (command, args, target): (String, Option<Value>, Option<Value>)| {
                if command.trim().is_empty() || command.len() > 128 {
                    return Ok((
                        None,
                        Some("command name must be 1 to 128 characters".to_owned()),
                    ));
                }
                let args = match args {
                    Some(value) => lua.from_value(value)?,
                    None => JsonValue::Object(Default::default()),
                };
                if !args.is_object() {
                    return Ok((None, Some("command arguments must be a table".to_owned())));
                }
                let target = match target {
                    Some(value) => lua.from_value(value)?,
                    None => JsonValue::Object(Default::default()),
                };
                if !target.is_object() {
                    return Ok((None, Some("command target must be a table".to_owned())));
                }
                let params = serde_json::json!({
                    "command": command,
                    "args": args,
                    "target": target,
                });
                if serde_json::to_vec(&params)
                    .map_err(mlua::Error::external)?
                    .len()
                    > HOST_CALL_MAX_BYTES
                {
                    return Ok((None, Some("host-call arguments exceed 64 KiB".to_owned())));
                }
                let deadline = invoke_deadline
                    .lock()
                    .map_err(|_| mlua::Error::runtime("script host deadline lock poisoned"))?
                    .ok_or_else(|| {
                        mlua::Error::runtime("host calls are only available in callbacks")
                    })?;
                let remaining = deadline
                    .saturating_duration_since(Instant::now())
                    .saturating_sub(HOST_CALL_RETURN_RESERVE);
                if remaining.is_zero() {
                    return Ok((None, Some("script callback time budget expired".to_owned())));
                }
                let (reply, result) = mpsc::sync_channel(1);
                let state = Arc::new(AtomicU8::new(HOST_CALL_PENDING));
                let cancel = Arc::new(AtomicBool::new(false));
                let request = ScriptHostRequest {
                    id: NEXT_HOST_CALL_ID.fetch_add(1, Ordering::Relaxed),
                    origin: "lua".into(),
                    method: "command.invoke".into(),
                    params,
                    cancel: Arc::clone(&cancel),
                    state: Arc::clone(&state),
                    reply,
                };
                match invoke_sender.try_send(request) {
                    Ok(()) => {}
                    Err(TrySendError::Full(_)) => {
                        return Ok((None, Some("script host-call queue is full".to_owned())))
                    }
                    Err(TrySendError::Disconnected(_)) => {
                        return Ok((None, Some("script host is unavailable".to_owned())))
                    }
                }
                match result.recv_timeout(remaining) {
                    Ok(Ok(value)) => Ok((Some(lua.to_value(&value)?), None)),
                    Ok(Err(error)) => Ok((None, Some(error))),
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        cancel_host_call(&state, &cancel);
                        Ok((None, Some("script host call timed out".to_owned())))
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        cancel_host_call(&state, &cancel);
                        Ok((None, Some("script host call was cancelled".to_owned())))
                    }
                }
            },
        )
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?,
    )
    .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    lab.set(
        "exec",
        lua.create_function(move |lua, (argv, options): (Value, Option<Value>)| {
            let argv: JsonValue = lua.from_value(argv)?;
            let Some(argv) = argv.as_array() else {
                return Ok((None, Some("lab.exec expects an argv array".to_owned())));
            };
            if argv.is_empty()
                || argv.len() > 256
                || argv
                    .iter()
                    .any(|arg| arg.as_str().is_none_or(|value| value.len() > 32 * 1024))
            {
                return Ok((
                    None,
                    Some("argv must contain 1 to 256 strings, each at most 32 KiB".to_owned()),
                ));
            }
            let options: JsonValue = match options {
                Some(value) => lua.from_value(value)?,
                None => serde_json::json!({}),
            };
            let Some(options) = options.as_object() else {
                return Ok((None, Some("lab.exec options must be an object".to_owned())));
            };
            if options
                .keys()
                .any(|key| !["cwd", "timeout"].contains(&key.as_str()))
            {
                return Ok((
                    None,
                    Some("lab.exec options accept only cwd and timeout".to_owned()),
                ));
            }
            let timeout = match options.get("timeout") {
                None => 10.0,
                Some(value) => match value.as_f64() {
                    Some(timeout) => timeout,
                    None => {
                        return Ok((None, Some("lab.exec timeout must be a number".to_owned())))
                    }
                },
            };
            if !timeout.is_finite() || !(0.1..=25.0).contains(&timeout) {
                return Ok((
                    None,
                    Some("lab.exec timeout must be between 0.1 and 25 seconds".to_owned()),
                ));
            }
            let params = serde_json::json!({
                "argv": argv,
                "cwd": options.get("cwd").cloned().unwrap_or(JsonValue::Null),
                "timeout_ms": (timeout * 1000.0) as u64,
            });
            host_request("process.exec", params, &exec_sender, &exec_deadline, lua)
        })
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?,
    )
    .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    let pane_module = lua
        .create_table()
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    let pane_list_sender = host_sender.clone();
    let pane_list_deadline = Arc::clone(host_deadline);
    let pane_handle_sender = host_sender.clone();
    let pane_handle_deadline = Arc::clone(host_deadline);
    pane_module
        .set(
            "list",
            lua.create_function(move |lua, ()| {
                let (value, error) = host_request(
                    "workspace.list",
                    serde_json::json!({"kind":"pane"}),
                    &pane_list_sender,
                    &pane_list_deadline,
                    lua,
                )?;
                let Some(value) = value else {
                    return Ok((Value::Nil, error));
                };
                let rows: Vec<JsonValue> = lua.from_value(value)?;
                let handles = lua.create_table()?;
                for (index, row) in rows.iter().enumerate() {
                    handles.set(
                        index + 1,
                        create_pane_handle(lua, row, &pane_handle_sender, &pane_handle_deadline)?,
                    )?;
                }
                Ok((Value::Table(handles), None))
            })
            .map_err(|error| ScriptError::Evaluation(error.to_string()))?,
        )
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    let pane_current_sender = host_sender.clone();
    let pane_current_deadline = Arc::clone(host_deadline);
    let current_handle_sender = host_sender.clone();
    let current_handle_deadline = Arc::clone(host_deadline);
    pane_module
        .set(
            "current",
            lua.create_function(move |lua, ()| {
                let (value, error) = host_request(
                    "workspace.list",
                    serde_json::json!({"kind":"pane"}),
                    &pane_current_sender,
                    &pane_current_deadline,
                    lua,
                )?;
                let Some(value) = value else {
                    return Ok((Value::Nil, error));
                };
                let rows: Vec<JsonValue> = lua.from_value(value)?;
                let row = rows.iter().find(|row| row["focused"] == true);
                match row {
                    Some(row) => Ok((
                        Value::Table(create_pane_handle(
                            lua,
                            row,
                            &current_handle_sender,
                            &current_handle_deadline,
                        )?),
                        None,
                    )),
                    None => Ok((Value::Nil, Some("there is no focused pane".into()))),
                }
            })
            .map_err(|error| ScriptError::Evaluation(error.to_string()))?,
        )
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    lab.set("pane", pane_module)
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    let notify_sender = host_sender.clone();
    let notify_deadline = Arc::clone(host_deadline);
    lab.set(
        "notify",
        lua.create_function(move |lua, value: Value| {
            let args: JsonValue = lua.from_value(value)?;
            let Some(object) = args.as_object() else {
                return Ok((None, Some("lab.notify expects an object".into())));
            };
            if object
                .keys()
                .any(|key| !["title", "body", "level"].contains(&key.as_str()))
            {
                return Ok((
                    None,
                    Some("lab.notify accepts only title, body, and level".into()),
                ));
            }
            command_request(
                lua,
                &notify_sender,
                &notify_deadline,
                "notification::Push",
                args,
                JsonValue::Object(Default::default()),
            )
        })
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?,
    )
    .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    let tab_module = lua
        .create_table()
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    let tab_list_sender = host_sender.clone();
    let tab_list_deadline = Arc::clone(host_deadline);
    let tab_handle_sender = host_sender.clone();
    let tab_handle_deadline = Arc::clone(host_deadline);
    tab_module
        .set(
            "list",
            lua.create_function(move |lua, ()| {
                let (value, error) = host_request(
                    "workspace.list",
                    serde_json::json!({"kind":"tab"}),
                    &tab_list_sender,
                    &tab_list_deadline,
                    lua,
                )?;
                let Some(value) = value else {
                    return Ok((Value::Nil, error));
                };
                let rows: Vec<JsonValue> = lua.from_value(value)?;
                let handles = lua.create_table()?;
                for (index, row) in rows.iter().enumerate() {
                    handles.set(
                        index + 1,
                        create_tab_handle(lua, row, &tab_handle_sender, &tab_handle_deadline)?,
                    )?;
                }
                Ok((Value::Table(handles), None))
            })
            .map_err(|error| ScriptError::Evaluation(error.to_string()))?,
        )
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    let new_tab_sender = host_sender.clone();
    let new_tab_deadline = Arc::clone(host_deadline);
    tab_module
        .set(
            "new",
            lua.create_function(move |lua, options: Option<Value>| {
                let options: JsonValue = match options {
                    Some(options) => lua.from_value(options)?,
                    None => serde_json::json!({}),
                };
                if !options.is_object()
                    || options.as_object().is_some_and(|object| {
                        object
                            .keys()
                            .any(|key| !["cwd", "argv", "label"].contains(&key.as_str()))
                    })
                {
                    return Ok((None, Some("tab.new options are invalid".into())));
                }
                command_request(
                    lua,
                    &new_tab_sender,
                    &new_tab_deadline,
                    "tab::NewTerminal",
                    options,
                    JsonValue::Object(Default::default()),
                )
            })
            .map_err(|error| ScriptError::Evaluation(error.to_string()))?,
        )
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    lab.set("tab", tab_module)
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    {
        let (name, kind) = ("space", "space");
        let module = lua
            .create_table()
            .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
        let list_sender = host_sender.clone();
        let list_deadline = Arc::clone(host_deadline);
        module
            .set(
                "list",
                lua.create_function(move |lua, ()| {
                    host_request(
                        "workspace.list",
                        serde_json::json!({"kind":kind}),
                        &list_sender,
                        &list_deadline,
                        lua,
                    )
                })
                .map_err(|error| ScriptError::Evaluation(error.to_string()))?,
            )
            .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
        lab.set(name, module)
            .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    }
    Ok(())
}
