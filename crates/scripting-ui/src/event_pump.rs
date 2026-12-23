// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Delivers public automation events to the script worker.

use gpui::App;

use crate::{runtime::ScriptRuntime, AutomationEventHub};

#[derive(Clone, Default)]
struct ScriptEventPump(Option<std::sync::mpsc::SyncSender<()>>);

impl gpui::Global for ScriptEventPump {}

pub(crate) fn sync_script_event_pump(cx: &mut App, enabled: bool) {
    let active = cx
        .try_global::<ScriptEventPump>()
        .and_then(|pump| pump.0.as_ref())
        .is_some();
    if enabled == active {
        return;
    }
    if !enabled {
        if let Some(sender) = cx
            .try_global::<ScriptEventPump>()
            .and_then(|pump| pump.0.as_ref())
        {
            let _ = sender.try_send(());
        }
        cx.set_global(ScriptEventPump::default());
        return;
    }
    let Some(worker) = cx
        .try_global::<ScriptRuntime>()
        .and_then(|runtime| runtime.worker.clone())
    else {
        return;
    };
    let Some(hub) = cx
        .try_global::<AutomationEventHub>()
        .map(|hub| hub.0.clone())
    else {
        return;
    };
    let Some(events) = hub.subscribe(None::<Vec<String>>, 256) else {
        tracing::warn!("could not subscribe script worker to automation events");
        return;
    };
    let (stop_sender, stop_receiver) = std::sync::mpsc::sync_channel(1);
    let task = std::thread::Builder::new()
        .name("labonair-script-events".into())
        .spawn(move || loop {
            if stop_receiver.try_recv().is_ok() {
                break;
            }
            match events.recv_timeout(std::time::Duration::from_millis(100)) {
                Ok(event) => {
                    let name = event.event_type.clone();
                    match serde_json::to_value(event) {
                        Ok(value) => match worker.publish_event(name, value) {
                            Ok(()) => {}
                            Err(labonair_scripting::ScriptError::QueueFull) => {
                                tracing::debug!("script event queue is full; event skipped");
                            }
                            Err(labonair_scripting::ScriptError::WorkerUnavailable) => break,
                            Err(_) => tracing::debug!("script event could not be queued"),
                        },
                        Err(error) => {
                            tracing::warn!(%error, "could not encode automation event for Lua")
                        }
                    }
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            }
        });
    match task {
        Ok(_) => {
            let shutdown = stop_sender.clone();
            let _ = cx.on_app_quit(move |_| {
                let shutdown = shutdown.clone();
                async move {
                    let _ = shutdown.try_send(());
                }
            });
            cx.set_global(ScriptEventPump(Some(stop_sender)));
        }
        Err(error) => tracing::warn!(%error, "could not start script event delivery"),
    }
}
