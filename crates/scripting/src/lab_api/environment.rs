// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Host-independent `lab` utilities: version, platform probing, JSON, file system and logging.

use super::super::*;

pub(super) fn install(lua: &Lua, lab: &mlua::Table) -> Result<(), ScriptError> {
    lab.set("version", SCRIPT_API_VERSION)
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    lab.set(
        "platform",
        if cfg!(target_os = "macos") {
            "macos"
        } else if cfg!(target_os = "linux") {
            "linux"
        } else {
            "unknown"
        },
    )
    .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    lab.set(
        "has",
        lua.create_function(|_, name: String| {
            Ok(matches!(
                name.as_str(),
                "settings"
                    | "keymap"
                    | "require"
                    | "actions"
                    | "events"
                    | "timers"
                    | "invoke"
                    | "exec"
                    | "fs"
                    | "pane"
                    | "tab"
                    | "space"
                    | "notify"
            ))
        })
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?,
    )
    .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    let json = lua
        .create_table()
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    json.set(
        "encode",
        lua.create_function(|lua, (value, options): (Value, Option<Value>)| {
            let value: JsonValue = lua.from_value(value)?;
            let pretty = options
                .and_then(|options| match options {
                    Value::Table(options) => options.get::<bool>("indent").ok(),
                    _ => None,
                })
                .unwrap_or(false);
            if pretty {
                serde_json::to_string_pretty(&value).map_err(mlua::Error::external)
            } else {
                serde_json::to_string(&value).map_err(mlua::Error::external)
            }
        })
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?,
    )
    .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    json.set(
        "decode",
        lua.create_function(|lua, input: String| {
            let value: JsonValue = serde_json::from_str(&input).map_err(mlua::Error::external)?;
            lua.to_value(&value)
        })
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?,
    )
    .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    lab.set("json", json)
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    let fs = lua
        .create_table()
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    fs.set(
        "read",
        lua.create_function(|_, path: String| {
            let path = resolve_script_path(&path)?;
            let metadata = std::fs::metadata(&path).map_err(mlua::Error::external)?;
            if !metadata.is_file() {
                return Err(mlua::Error::runtime("lab.fs.read requires a regular file"));
            }
            if metadata.len() > SCRIPT_FS_MAX_BYTES as u64 {
                return Err(mlua::Error::runtime("file exceeds 1 MiB read limit"));
            }
            let bytes = std::fs::read(path).map_err(mlua::Error::external)?;
            String::from_utf8(bytes).map_err(mlua::Error::external)
        })
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?,
    )
    .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    fs.set(
        "write",
        lua.create_function(|_, (path, text): (String, String)| {
            if text.len() > SCRIPT_FS_MAX_BYTES {
                return Err(mlua::Error::runtime("file exceeds 1 MiB write limit"));
            }
            let path = resolve_script_path(&path)?;
            std::fs::write(path, text).map_err(mlua::Error::external)
        })
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?,
    )
    .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    fs.set(
        "exists",
        lua.create_function(|_, path: String| {
            let path = resolve_script_path(&path)?;
            Ok(path.exists())
        })
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?,
    )
    .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    fs.set(
        "list",
        lua.create_function(|lua, path: String| {
            let path = resolve_script_path(&path)?;
            let mut entries = std::fs::read_dir(path)
                .map_err(mlua::Error::external)?
                .take(SCRIPT_FS_MAX_ENTRIES + 1)
                .map(|entry| {
                    let entry = entry.map_err(mlua::Error::external)?;
                    Ok(serde_json::json!({
                        "name": entry.file_name().to_string_lossy(),
                        "directory": entry.file_type().map_err(mlua::Error::external)?.is_dir(),
                    }))
                })
                .collect::<Result<Vec<_>, mlua::Error>>()?;
            if entries.len() > SCRIPT_FS_MAX_ENTRIES {
                return Err(mlua::Error::runtime("directory exceeds 1000 entry limit"));
            }
            entries.sort_by(|left, right| left["name"].as_str().cmp(&right["name"].as_str()));
            lua.to_value(&entries)
        })
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?,
    )
    .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    lab.set("fs", fs)
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    let log = lua
        .create_table()
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    log.set(
        "info",
        lua.create_function(|_, message: String| {
            tracing::info!(target: "labonair::user_script", "{message}");
            Ok(())
        })
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?,
    )
    .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    log.set(
        "warn",
        lua.create_function(|_, message: String| {
            tracing::warn!(target: "labonair::user_script", "{message}");
            Ok(())
        })
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?,
    )
    .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    log.set(
        "error",
        lua.create_function(|_, message: String| {
            tracing::error!(target: "labonair::user_script", "{message}");
            Ok(())
        })
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?,
    )
    .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    lab.set("log", log)
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    Ok(())
}
