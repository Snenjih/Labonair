// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Startup load of the user's `init.lua` and the runtime handle kept for the app's lifetime.

use labonair_scripting::{ScriptContribution, ScriptWorker};

/// Keeps the dedicated Lua worker and watched entry point alive for the app.
#[derive(Clone)]
pub struct ScriptRuntime {
    pub(crate) worker: Option<ScriptWorker>,
    pub(crate) entry: std::path::PathBuf,
    pub(crate) config_dir: std::path::PathBuf,
    pub(crate) initial_error: Option<String>,
}

impl gpui::Global for ScriptRuntime {}

/// Evaluates `init.lua` before the app starts. Safe mode loads nothing.
pub fn load(safe_mode: bool) -> (ScriptContribution, Option<ScriptRuntime>) {
    if safe_mode {
        return (Default::default(), None);
    }
    let config_dir = labonair_filesystem::paths::config_dir();
    let entry = std::env::var_os("LABONAIR_INIT")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| config_dir.join("init.lua"));
    if !entry.is_file() {
        return (
            Default::default(),
            Some(ScriptRuntime {
                worker: None,
                entry,
                config_dir,
                initial_error: None,
            }),
        );
    }
    let source = match std::fs::read_to_string(&entry) {
        Ok(source) => source,
        Err(error) => {
            tracing::error!(path = %entry.display(), %error, "labonair init.lua: could not read");
            return (
                Default::default(),
                Some(ScriptRuntime {
                    worker: None,
                    entry,
                    config_dir,
                    initial_error: Some(format!("could not read init.lua: {error}")),
                }),
            );
        }
    };
    let worker = match ScriptWorker::spawn(config_dir.clone()) {
        Ok(worker) => worker,
        Err(error) => {
            tracing::error!(%error, "labonair init.lua");
            return (
                Default::default(),
                Some(ScriptRuntime {
                    worker: None,
                    entry,
                    config_dir,
                    initial_error: Some(error.to_string()),
                }),
            );
        }
    };
    let result = worker.reload(source).and_then(|result| {
        result
            .recv_timeout(labonair_scripting::LOAD_BUDGET + std::time::Duration::from_secs(1))
            .map_err(|error| labonair_scripting::ScriptError::Evaluation(error.to_string()))?
    });
    match result {
        Ok(contribution) => match contribution.settings_content() {
            Ok(_) => (
                contribution,
                Some(ScriptRuntime {
                    worker: Some(worker),
                    entry,
                    config_dir,
                    initial_error: None,
                }),
            ),
            Err(error) => {
                tracing::error!(path = %entry.display(), %error, "labonair init.lua");
                (
                    Default::default(),
                    Some(ScriptRuntime {
                        worker: Some(worker),
                        entry,
                        config_dir,
                        initial_error: Some(error.to_string()),
                    }),
                )
            }
        },
        Err(error) => {
            tracing::error!(path = %entry.display(), %error, "labonair init.lua");
            (
                Default::default(),
                Some(ScriptRuntime {
                    worker: Some(worker),
                    entry,
                    config_dir,
                    initial_error: Some(error.to_string()),
                }),
            )
        }
    }
}
