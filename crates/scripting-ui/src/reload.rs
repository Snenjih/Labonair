// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Transactional reload orchestration.

use gpui::{App, BorrowAppContext as _};

use crate::{
    commands::sync_script_commands, event_pump::sync_script_event_pump,
    host_pump::sync_script_host_pump, notify_error, runtime::ScriptRuntime, sink,
};

pub(crate) fn reload_user_script(cx: &mut App) {
    let Some(runtime) = cx.try_global::<ScriptRuntime>().cloned() else {
        return;
    };
    cx.spawn(async move |cx| {
        let worker = runtime.worker.clone();
        let config_dir = runtime.config_dir.clone();
        let entry = runtime.entry.clone();
        let result = cx
            .background_executor()
            .spawn(async move {
                let source = match std::fs::read_to_string(&entry) {
                    Ok(source) => source,
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
                    Err(error) => return Err(error.to_string()),
                };
                let worker = match worker {
                    Some(worker) => worker,
                    None => labonair_scripting::ScriptWorker::spawn(config_dir)
                        .map_err(|error| error.to_string())?,
                };
                let response = worker.reload(source).map_err(|error| error.to_string())?;
                let contribution = response
                    .recv_timeout(
                        labonair_scripting::LOAD_BUDGET + std::time::Duration::from_secs(1),
                    )
                    .map_err(|error| error.to_string())?
                    .map_err(|error| error.to_string())?;
                Ok::<_, String>((worker, contribution))
            })
            .await;
        match result {
            Ok((worker, contribution)) => match contribution.settings_content() {
                Ok(settings) => {
                    let bindings = contribution.bindings;
                    let setting_lines = contribution.setting_lines;
                    let has_events = !contribution.events.is_empty();
                    let actions = contribution.actions;
                    let _ = cx.update(|cx| {
                        let command_worker = worker.clone();
                        cx.update_global::<ScriptRuntime, _>(|runtime, _| {
                            runtime.worker = Some(worker);
                            runtime.initial_error = None;
                        });
                        sink(cx).apply(cx, settings, setting_lines, bindings);
                        sync_script_host_pump(cx, command_worker.clone());
                        sync_script_commands(cx, command_worker, actions);
                        sync_script_event_pump(cx, has_events);
                    });
                }
                Err(error) => {
                    let path = runtime.entry.clone();
                    let message = error.to_string();
                    let _ = cx.update(|cx| {
                        notify_error(cx, &path, message);
                    });
                }
            },
            Err(error) => {
                let path = runtime.entry.clone();
                let _ = cx.update(|cx| {
                    notify_error(cx, &path, error);
                });
            }
        }
    })
    .detach();
}
