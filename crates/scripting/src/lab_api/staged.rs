// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Settings and key bindings a script stages for the host to apply.

use super::super::*;

pub(super) fn install(
    lua: &Lua,
    lab: &mlua::Table,
    contribution: &Arc<Mutex<ScriptContribution>>,
) -> Result<(), ScriptError> {
    let settings = Arc::clone(contribution);
    lab.set(
        "set",
        lua.create_function(move |lua, (path, value): (String, Value)| {
            let value: JsonValue = lua.from_value(value)?;
            let line = lua.inspect_stack(1, |frame| frame.current_line()).flatten();
            let mut settings = settings
                .lock()
                .map_err(|_| mlua::Error::runtime("script contribution lock poisoned"))?;
            if let Some(line) = line {
                settings.setting_lines.insert(path.clone(), line);
            }
            settings.settings.insert(path, value);
            Ok(())
        })
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?,
    )
    .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    let staged_settings = Arc::clone(contribution);
    lab.set(
        "get",
        lua.create_function(move |lua, path: String| {
            let value = staged_settings
                .lock()
                .map_err(|_| mlua::Error::runtime("script contribution lock poisoned"))?
                .settings
                .get(&path)
                .cloned();
            match value {
                Some(value) => lua.to_value(&value),
                None => Ok(Value::Nil),
            }
        })
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?,
    )
    .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    let bindings = Arc::clone(contribution);
    lab.set(
        "bind",
        lua.create_function(
            move |lua, (key, command, args): (String, String, Option<Value>)| {
                if key.trim().is_empty() || command.trim().is_empty() {
                    return Err(mlua::Error::runtime(
                        "lab.bind requires a non-empty key and command",
                    ));
                }
                let args = match args {
                    Some(value) => lua.from_value(value)?,
                    None => JsonValue::Null,
                };
                if !args.is_null() && !args.is_object() {
                    return Err(mlua::Error::runtime(
                        "lab.bind arguments must be a table/object",
                    ));
                }
                let line = lua.inspect_stack(1, |frame| frame.current_line()).flatten();
                let value =
                    serde_json::json!({"key": key, "command": command, "args": args, "line": line});
                bindings
                    .lock()
                    .map_err(|_| mlua::Error::runtime("script contribution lock poisoned"))?
                    .bindings
                    .push(value);
                Ok(())
            },
        )
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?,
    )
    .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    let unbindings = Arc::clone(contribution);
    lab.set(
        "unbind",
        lua.create_function(move |lua, key: String| {
            if key.trim().is_empty() {
                return Err(mlua::Error::runtime("key binding cannot be empty"));
            }
            let line = lua.inspect_stack(1, |frame| frame.current_line()).flatten();
            unbindings
                .lock()
                .map_err(|_| mlua::Error::runtime("script contribution lock poisoned"))?
                .bindings
                .push(serde_json::json!({"key": key, "command": null, "line": line}));
            Ok(())
        })
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?,
    )
    .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    Ok(())
}
