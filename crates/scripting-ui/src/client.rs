// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Owner-routed command client used by the trusted Lua worker.

use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};

use gpui::{AsyncApp, Task};
use labonair_commands::Commands;
use labonair_commands_core::{Actor, CommandError, CommandTarget};

#[derive(Clone, Copy, Default)]
pub(crate) struct ScriptCommandClient;

impl ScriptCommandClient {
    pub(crate) fn invoke(
        &self,
        cx: &mut AsyncApp,
        command: String,
        args: serde_json::Value,
        target: CommandTarget,
        cancel: Arc<AtomicBool>,
    ) -> Task<Result<serde_json::Value, CommandError>> {
        let background = cx.background_executor().clone();
        cx.spawn(async move |cx| {
            if cancel.load(Ordering::Acquire) {
                return Err(CommandError::cancelled());
            }
            let dispatch = cx
                .update(|cx| {
                    let id = cx
                        .try_global::<Commands>()
                        .and_then(|commands| commands.descriptor_by_name(&command))
                        .map(|descriptor| descriptor.id);
                    match id {
                        Some(id) => {
                            labonair_commands::dispatch(cx, id, args, Actor::Automation, target)
                        }
                        None => Task::ready(Err(CommandError::unavailable(format!(
                            "unknown command `{command}`"
                        )))),
                    }
                })
                .map_err(|_| CommandError::unavailable("the application is shutting down"))?;
            let cancelled = async move {
                while !cancel.load(Ordering::Acquire) {
                    background.timer(Duration::from_millis(10)).await;
                }
            };
            futures::pin_mut!(dispatch);
            futures::pin_mut!(cancelled);
            match futures::future::select(dispatch, cancelled).await {
                futures::future::Either::Left((result, _)) => result,
                futures::future::Either::Right(((), _)) => Err(CommandError::cancelled()),
            }
        })
    }

    pub(crate) fn list(
        &self,
        cx: &mut AsyncApp,
        kind: &'static str,
        cancel: Arc<AtomicBool>,
    ) -> Task<Result<serde_json::Value, CommandError>> {
        let command = match kind {
            "space" => "space::List",
            "tab" => "tab::List",
            "pane" => "pane::List",
            _ => {
                return Task::ready(Err(CommandError::bad_args(format!(
                    "workspace list kind `{kind}` is invalid"
                ))));
            }
        };
        self.invoke(
            cx,
            command.into(),
            serde_json::json!({}),
            CommandTarget::default(),
            cancel,
        )
    }
}
