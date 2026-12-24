// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! GPUI runtime of user scripting (ADR 0012): startup load, command sync,
//! automation-event delivery, host-call serving and transactional reload for
//! the worker owned by `labonair-scripting`. The composition root constructs
//! it with a [`ScriptSink`] and calls [`install`] and [`start_host_pump`].

mod client;
mod commands;
mod event_pump;
mod host_pump;
mod reload;
mod runtime;

use std::{collections::BTreeMap, path::Path, rc::Rc};

use gpui::App;
use labonair_automation_core::EventHub;
use labonair_settings_content::SettingsContent;
use serde_json::Value;

pub use runtime::{load, ScriptRuntime};

/// App-side consumers of a script contribution, supplied by the composition
/// root so this crate depends on no feature or shell crate.
pub trait ScriptSink {
    /// Applies the settings layer and key bindings of a successful reload.
    fn apply(
        &self,
        cx: &mut App,
        settings: SettingsContent,
        setting_lines: BTreeMap<String, usize>,
        bindings: Vec<Value>,
    );

    /// Surfaces a failed load or a disabled callback to the user.
    fn notify_error(&self, cx: &mut App, path: &Path, message: String);

    /// Calls `on_change` when script sources under `config_dir` or beside
    /// `entry` change.
    fn watch(&self, cx: &App, config_dir: &Path, entry: &Path, on_change: Rc<dyn Fn(&mut App)>);
}

struct InstalledSink(Rc<dyn ScriptSink>);

impl gpui::Global for InstalledSink {}

#[derive(Clone)]
struct AutomationEventHub(EventHub);

impl gpui::Global for AutomationEventHub {}

fn sink(cx: &App) -> Rc<dyn ScriptSink> {
    Rc::clone(&cx.global::<InstalledSink>().0)
}

pub(crate) fn notify_error(cx: &mut App, path: &Path, message: String) {
    sink(cx).notify_error(cx, path, message);
}

/// Registers the scripting commands and, when a runtime was loaded, syncs its
/// actions, starts watching its sources and delivers `events` to its handlers.
pub fn install(
    cx: &mut App,
    runtime: Option<ScriptRuntime>,
    events: EventHub,
    sink: Rc<dyn ScriptSink>,
) {
    cx.set_global(InstalledSink(sink.clone()));
    cx.set_global(AutomationEventHub(events));
    commands::register_script_guidance(cx);
    let Some(runtime) = runtime else {
        return;
    };
    cx.set_global(runtime.clone());
    if let Some(worker) = runtime.worker.clone() {
        let actions = worker
            .snapshot()
            .map(|contribution| contribution.actions)
            .unwrap_or_default();
        commands::sync_script_commands(cx, worker, actions);
    }
    sink.watch(
        cx,
        &runtime.config_dir,
        &runtime.entry,
        Rc::new(reload::reload_user_script),
    );
    let has_events = runtime
        .worker
        .as_ref()
        .and_then(|worker| worker.snapshot().ok())
        .is_some_and(|contribution| !contribution.events.is_empty());
    event_pump::sync_script_event_pump(cx, has_events);
}

/// Notifies the user of an `init.lua` error found while loading at startup.
pub fn report_initial_error(cx: &mut App) {
    let error = cx.try_global::<ScriptRuntime>().and_then(|runtime| {
        runtime
            .initial_error
            .as_ref()
            .map(|message| (runtime.entry.clone(), message.clone()))
    });
    if let Some((path, message)) = error {
        notify_error(cx, &path, message);
    }
}

/// Starts serving the worker's host-call requests; call once the shell's
/// command setup is complete.
pub fn start_host_pump(cx: &mut App) {
    if let Some(worker) = cx
        .try_global::<ScriptRuntime>()
        .and_then(|runtime| runtime.worker.clone())
    {
        host_pump::sync_script_host_pump(cx, worker);
    }
}

#[cfg(test)]
mod tests;
