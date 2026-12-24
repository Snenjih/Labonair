// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Script-registered actions and event handlers.

use super::super::*;

pub(super) fn install(
    lua: &Lua,
    lab: &mlua::Table,
    contribution: &Arc<Mutex<ScriptContribution>>,
    callback_table: &mlua::Table,
    active_callbacks: &Arc<Mutex<std::collections::BTreeSet<String>>>,
) -> Result<(), ScriptError> {
    let action_contributions = Arc::clone(contribution);
    let action_callbacks = callback_table.clone();
    let action_active = Arc::clone(active_callbacks);
    lab.set(
        "action",
        lua.create_function(move |lua, definition: Value| {
            let Value::Table(definition) = definition else {
                return Err(mlua::Error::runtime("lab.action expects a table"));
            };
            let name: String = definition.get("name")?;
            let title: String = definition
                .get("title")
                .or_else(|_| definition.get("name"))?;
            let run: mlua::Function = definition.get("run")?;
            if !name.starts_with("user::") || name.len() <= "user::".len() {
                return Err(mlua::Error::runtime(
                    "lab.action name must use the user:: namespace",
                ));
            }
            let description = definition
                .get::<Option<String>>("description")?
                .unwrap_or_default();
            let category = definition
                .get::<Option<String>>("category")?
                .unwrap_or_else(|| "User".into());
            let keywords = definition
                .get::<Option<Vec<String>>>("keywords")?
                .unwrap_or_default();
            let contexts = definition
                .get::<Option<Vec<String>>>("contexts")?
                .unwrap_or_default();
            let args = match definition.get::<Option<Value>>("args")? {
                Some(value) => lua.from_value(value)?,
                None => JsonValue::Null,
            };
            if !args.is_null() && !args.is_object() {
                return Err(mlua::Error::runtime("lab.action args must be an object"));
            }
            let callback_id = register_callback(&action_callbacks, run)?;
            action_active
                .lock()
                .map_err(|_| mlua::Error::runtime("script callback lock poisoned"))?
                .insert(callback_id.clone());
            let action = ScriptAction {
                name: name.clone(),
                title,
                description,
                category,
                keywords,
                args,
                contexts,
                callback_id,
            };
            let mut contributions = action_contributions
                .lock()
                .map_err(|_| mlua::Error::runtime("script contribution lock poisoned"))?;
            if contributions
                .actions
                .iter()
                .any(|existing| existing.name == name)
            {
                return Err(mlua::Error::runtime(format!(
                    "duplicate script action `{name}`"
                )));
            }
            contributions.actions.push(action);
            Ok(())
        })
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?,
    )
    .map_err(|error| ScriptError::Evaluation(error.to_string()))?;

    let event_contributions = Arc::clone(contribution);
    let event_callbacks = callback_table.clone();
    let event_active = Arc::clone(active_callbacks);
    lab.set(
        "on",
        lua.create_function(move |lua, (name, callback): (String, mlua::Function)| {
            if name.trim().is_empty() {
                return Err(mlua::Error::runtime("lab.on requires an event name"));
            }
            if !labonair_automation_core::catalog()
                .iter()
                .any(|descriptor| descriptor.name == name)
            {
                return Err(mlua::Error::runtime(format!(
                    "unknown automation event `{name}`"
                )));
            }
            let callback_id = register_callback(&event_callbacks, callback)?;
            event_active
                .lock()
                .map_err(|_| mlua::Error::runtime("script callback lock poisoned"))?
                .insert(callback_id.clone());
            event_contributions
                .lock()
                .map_err(|_| mlua::Error::runtime("script contribution lock poisoned"))?
                .events
                .push(ScriptEvent {
                    name,
                    callback_id: callback_id.clone(),
                });
            callback_handle(lua, event_active.clone(), callback_id)
        })
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?,
    )
    .map_err(|error| ScriptError::Evaluation(error.to_string()))?;

    for (name, repeat) in [("after", false), ("every", true)] {
        let timer_contributions = Arc::clone(contribution);
        let timer_callbacks = callback_table.clone();
        let timer_active = Arc::clone(active_callbacks);
        lab.set(
            name,
            lua.create_function(move |lua, (seconds, callback): (f64, mlua::Function)| {
                if !seconds.is_finite() || !(0.1..=86_400.0).contains(&seconds) {
                    return Err(mlua::Error::runtime(
                        "timer interval must be between 0.1 and 86400 seconds",
                    ));
                }
                let callback_id = register_callback(&timer_callbacks, callback)?;
                timer_active
                    .lock()
                    .map_err(|_| mlua::Error::runtime("script callback lock poisoned"))?
                    .insert(callback_id.clone());
                timer_contributions
                    .lock()
                    .map_err(|_| mlua::Error::runtime("script contribution lock poisoned"))?
                    .timers
                    .push(ScriptTimer {
                        seconds,
                        repeat,
                        callback_id: callback_id.clone(),
                    });
                callback_handle(lua, timer_active.clone(), callback_id)
            })
            .map_err(|error| ScriptError::Evaluation(error.to_string()))?,
        )
        .map_err(|error| ScriptError::Evaluation(error.to_string()))?;
    }
    Ok(())
}
