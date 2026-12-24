// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Pane and tab handles exposed to scripts and the host-call bridge behind them.

use super::*;

pub(super) fn call_pane_command(
    lua: &Lua,
    sender: &SyncSender<ScriptHostRequest>,
    deadline: &Arc<Mutex<Option<Instant>>>,
    pane: &str,
    command: &str,
    args: JsonValue,
) -> mlua::Result<(Option<Value>, Option<String>)> {
    command_request(
        lua,
        sender,
        deadline,
        command,
        args,
        serde_json::json!({"pane": pane}),
    )
}

pub(super) fn command_request(
    lua: &Lua,
    sender: &SyncSender<ScriptHostRequest>,
    deadline: &Arc<Mutex<Option<Instant>>>,
    command: &str,
    args: JsonValue,
    target: JsonValue,
) -> mlua::Result<(Option<Value>, Option<String>)> {
    host_request(
        "command.invoke",
        serde_json::json!({"command": command, "args": args, "target": target}),
        sender,
        deadline,
        lua,
    )
}

pub(super) fn create_pane_handle(
    lua: &Lua,
    row: &JsonValue,
    sender: &SyncSender<ScriptHostRequest>,
    deadline: &Arc<Mutex<Option<Instant>>>,
) -> mlua::Result<mlua::Table> {
    let pane = row
        .get("id")
        .and_then(JsonValue::as_str)
        .filter(|id| id.starts_with("pane:") && id.len() <= 256)
        .ok_or_else(|| mlua::Error::runtime("workspace returned an invalid pane id"))?
        .to_owned();
    let Value::Table(handle) = lua.to_value(row)? else {
        return Err(mlua::Error::runtime(
            "workspace pane metadata is not an object",
        ));
    };

    for (name, command) in [("focus", "pane::Focus"), ("close", "pane::Close")] {
        let command_sender = sender.clone();
        let command_deadline = Arc::clone(deadline);
        let pane = pane.clone();
        handle.set(
            name,
            lua.create_function(move |lua, _this: Value| {
                call_pane_command(
                    lua,
                    &command_sender,
                    &command_deadline,
                    &pane,
                    command,
                    JsonValue::Object(Default::default()),
                )
            })?,
        )?;
    }

    let zoom_sender = sender.clone();
    let zoom_deadline = Arc::clone(deadline);
    let pane_id = pane.clone();
    handle.set(
        "zoom",
        lua.create_function(move |lua, (_this, on): (Value, Option<bool>)| {
            let args = on
                .map(|on| serde_json::json!({"on": on}))
                .unwrap_or_else(|| serde_json::json!({}));
            call_pane_command(
                lua,
                &zoom_sender,
                &zoom_deadline,
                &pane_id,
                "pane::Zoom",
                args,
            )
        })?,
    )?;

    let send_sender = sender.clone();
    let send_deadline = Arc::clone(deadline);
    let pane_id = pane.clone();
    handle.set(
        "send",
        lua.create_function(move |lua, (_this, text): (Value, String)| {
            if text.len() > HOST_CALL_MAX_BYTES {
                return Ok((None, Some("terminal input exceeds 64 KiB".into())));
            }
            call_pane_command(
                lua,
                &send_sender,
                &send_deadline,
                &pane_id,
                "pane::SendText",
                serde_json::json!({"text": text}),
            )
        })?,
    )?;

    let key_sender = sender.clone();
    let key_deadline = Arc::clone(deadline);
    let pane_id = pane.clone();
    handle.set(
        "send_key",
        lua.create_function(move |lua, (_this, key): (Value, String)| {
            if key.is_empty() || key.len() > 128 {
                return Ok((
                    None,
                    Some("terminal key must be 1 to 128 characters".into()),
                ));
            }
            call_pane_command(
                lua,
                &key_sender,
                &key_deadline,
                &pane_id,
                "pane::SendKey",
                serde_json::json!({"key": key}),
            )
        })?,
    )?;

    let capture_sender = sender.clone();
    let capture_deadline = Arc::clone(deadline);
    let pane_id = pane;
    handle.set(
        "capture",
        lua.create_function(move |lua, (_this, lines): (Value, Option<u64>)| {
            let mut args = serde_json::Map::new();
            if let Some(lines) = lines {
                args.insert("lines".into(), serde_json::json!(lines));
            }
            call_pane_command(
                lua,
                &capture_sender,
                &capture_deadline,
                &pane_id,
                "pane::Capture",
                JsonValue::Object(args),
            )
        })?,
    )?;
    Ok(handle)
}

pub(super) fn create_tab_handle(
    lua: &Lua,
    row: &JsonValue,
    sender: &SyncSender<ScriptHostRequest>,
    deadline: &Arc<Mutex<Option<Instant>>>,
) -> mlua::Result<mlua::Table> {
    let tab = row
        .get("id")
        .and_then(JsonValue::as_str)
        .filter(|id| id.starts_with("tab:") && id.len() <= 256)
        .ok_or_else(|| mlua::Error::runtime("workspace returned an invalid tab id"))?
        .to_owned();
    let Value::Table(handle) = lua.to_value(row)? else {
        return Err(mlua::Error::runtime(
            "workspace tab metadata is not an object",
        ));
    };
    for (name, command) in [("focus", "tab::Focus"), ("close", "tab::Close")] {
        let command_sender = sender.clone();
        let command_deadline = Arc::clone(deadline);
        let tab = tab.clone();
        handle.set(
            name,
            lua.create_function(move |lua, _this: Value| {
                command_request(
                    lua,
                    &command_sender,
                    &command_deadline,
                    command,
                    JsonValue::Object(Default::default()),
                    serde_json::json!({"tab": tab}),
                )
            })?,
        )?;
    }
    let rename_sender = sender.clone();
    let rename_deadline = Arc::clone(deadline);
    handle.set(
        "rename",
        lua.create_function(move |lua, (_this, label): (Value, String)| {
            if label.len() > 256 {
                return Ok((None, Some("tab label exceeds 256 characters".into())));
            }
            command_request(
                lua,
                &rename_sender,
                &rename_deadline,
                "tab::Rename",
                serde_json::json!({"label": label}),
                serde_json::json!({"tab": tab}),
            )
        })?,
    )?;
    Ok(handle)
}

pub(super) fn cancel_host_call(state: &AtomicU8, cancel: &AtomicBool) {
    cancel.store(true, Ordering::Release);
    loop {
        let current = state.load(Ordering::Acquire);
        if matches!(current, HOST_CALL_CANCELLED | HOST_CALL_COMPLETE) {
            return;
        }
        if state
            .compare_exchange(
                current,
                HOST_CALL_CANCELLED,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_ok()
        {
            return;
        }
    }
}

pub(super) fn host_request(
    method: &str,
    params: JsonValue,
    sender: &SyncSender<ScriptHostRequest>,
    callback_deadline: &Arc<Mutex<Option<Instant>>>,
    lua: &Lua,
) -> mlua::Result<(Option<Value>, Option<String>)> {
    if serde_json::to_vec(&params)
        .map_err(mlua::Error::external)?
        .len()
        > HOST_CALL_MAX_BYTES
    {
        return Ok((None, Some("host-call arguments exceed 64 KiB".into())));
    }
    let deadline = callback_deadline
        .lock()
        .map_err(|_| mlua::Error::runtime("script host deadline lock poisoned"))?
        .ok_or_else(|| mlua::Error::runtime("host calls are only available in callbacks"))?;
    let remaining = deadline
        .saturating_duration_since(Instant::now())
        .saturating_sub(HOST_CALL_RETURN_RESERVE);
    if remaining.is_zero() {
        return Ok((None, Some("script callback time budget expired".into())));
    }
    let (reply, result) = mpsc::sync_channel(1);
    let state = Arc::new(AtomicU8::new(HOST_CALL_PENDING));
    let cancel = Arc::new(AtomicBool::new(false));
    let request = ScriptHostRequest {
        id: NEXT_HOST_CALL_ID.fetch_add(1, Ordering::Relaxed),
        origin: "lua".into(),
        method: method.into(),
        params,
        cancel: Arc::clone(&cancel),
        state: Arc::clone(&state),
        reply,
    };
    match sender.try_send(request) {
        Ok(()) => {}
        Err(TrySendError::Full(_)) => {
            return Ok((None, Some("script host-call queue is full".into())))
        }
        Err(TrySendError::Disconnected(_)) => {
            return Ok((None, Some("script host is unavailable".into())))
        }
    }
    match result.recv_timeout(remaining) {
        Ok(Ok(value)) => Ok((Some(lua.to_value(&value)?), None)),
        Ok(Err(error)) => Ok((None, Some(error))),
        Err(mpsc::RecvTimeoutError::Timeout) => {
            cancel_host_call(&state, &cancel);
            Ok((None, Some("script host call timed out".into())))
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            cancel_host_call(&state, &cancel);
            Ok((None, Some("script host call was cancelled".into())))
        }
    }
}
