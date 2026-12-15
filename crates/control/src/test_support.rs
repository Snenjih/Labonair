//! A recording [`ControlDispatch`] for owners' control method tests.

use std::sync::{Arc, Mutex};

use labonair_commands_core::CommandTarget;
use serde_json::{json, Value};

use crate::{ControlDispatch, ControlFuture};

/// Records every dispatched call and answers `command.list` from `rows`.
#[derive(Default)]
pub struct RecordingDispatch {
    calls: Mutex<Vec<Value>>,
    rows: Mutex<Vec<(&'static str, Value)>>,
}

impl RecordingDispatch {
    pub fn with_rows(rows: Vec<(&'static str, Value)>) -> Arc<Self> {
        Arc::new(Self {
            calls: Mutex::default(),
            rows: Mutex::new(rows),
        })
    }

    pub fn calls(&self) -> Vec<Value> {
        self.calls.lock().map(|c| c.clone()).unwrap_or_default()
    }
}

impl ControlDispatch for RecordingDispatch {
    fn run(
        &self,
        command: String,
        args: Value,
        target: CommandTarget,
        timeout_ms: u64,
    ) -> ControlFuture {
        if let Ok(mut calls) = self.calls.lock() {
            calls.push(json!({
                "command": command,
                "args": args,
                "space": target.space,
                "tab": target.tab,
                "pane": target.pane,
                "timeoutMs": timeout_ms,
            }));
        }
        Box::pin(async { Ok(json!({"ran": true})) })
    }

    fn describe(&self) -> ControlFuture {
        let rows = self
            .rows
            .lock()
            .ok()
            .and_then(|rows| {
                rows.iter()
                    .find(|(k, _)| *k == "commands")
                    .map(|(_, v)| v.clone())
            })
            .unwrap_or_else(|| json!([]));
        Box::pin(async move { Ok(rows) })
    }
}
