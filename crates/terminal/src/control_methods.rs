//! The `terminal.wait` control method.

use labonair_automation_core::EventHub;
use labonair_commands_core::CommandTarget;
use labonair_control::{
    reject_unknown_params, target_from_params, ControlService, Dispatch, ErrorObject,
    MethodDescriptor,
};

pub fn register_control_methods(
    service: &ControlService,
    dispatch: &Dispatch,
    events: EventHub,
) -> Result<(), String> {
    let wait_descriptor = MethodDescriptor {
        name: "terminal.wait".into(),
        description: "Wait for a terminal command to finish or its shell to exit".into(),
        params_schema: serde_json::json!({"type":"object","required":["target"],"properties":{"target":{"type":"object","required":["pane"],"properties":{"pane":{"type":"string"},"space":{"type":"string"}},"additionalProperties":false},"timeoutMs":{"type":"integer","minimum":1,"maximum":86400000}},"additionalProperties":false}),
        result_schema: serde_json::json!({"type":"object","properties":{"event":{"type":"object"}}}),
        example: serde_json::json!({"target":{"pane":"pane:abcd1234"},"timeoutMs":30000}),
    };
    let wait_events = events.clone();
    let wait_commands = dispatch.clone();
    service.register(wait_descriptor, move |params| {
        let events = wait_events.clone();
        let commands = wait_commands.clone();
        async move {
            reject_unknown_params(&params, &["target", "timeoutMs"])?;
            let target = target_from_params(&params)?;
            let Some(selector) = target.pane.clone().filter(|_| target.tab.is_none()) else {
                return Err(ErrorObject { code:"invalid_params".into(), message:"wait requires target.pane and does not accept target.tab".into(), data:None });
            };
            let timeout_ms = match params.get("timeoutMs") {
                None => 30_000,
                Some(value) => value.as_u64().filter(|value| (1..=86_400_000).contains(value)).ok_or_else(|| ErrorObject { code:"invalid_params".into(), message:"timeoutMs must be from 1 to 86400000".into(), data:None })?,
            };
            let pane_result = commands
                .run(
                    "pane::Get".into(),
                    serde_json::json!({}),
                    CommandTarget {
                        space: target.space,
                        tab: None,
                        pane: Some(selector),
                    },
                    3_000,
                )
                .await?;
            let pane = pane_result
                .get("id")
                .and_then(serde_json::Value::as_str)
                .ok_or_else(|| ErrorObject {
                    code: "internal_error".into(),
                    message: "pane.get returned an invalid response".into(),
                    data: None,
                })?
                .to_owned();
            let subscription = events.subscribe(Some(["terminal.command_finished", "terminal.exited"]), 64).ok_or_else(|| ErrorObject { code:"internal_error".into(), message:"could not subscribe to terminal events".into(), data:None })?;
            let deadline = tokio::time::Instant::now() + std::time::Duration::from_millis(timeout_ms);
            loop {
                match subscription.try_recv() {
                    Ok(event) if event.identity.pane.as_deref() == Some(pane.as_str()) => return Ok(serde_json::json!({"event":event})),
                    Ok(_) => {},
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => return Err(ErrorObject { code:"internal_error".into(), message:"terminal event subscription closed".into(), data:None }),
                    Err(std::sync::mpsc::TryRecvError::Empty) => {},
                }
                if tokio::time::timeout_at(deadline, tokio::time::sleep(std::time::Duration::from_millis(20))).await.is_err() {
                    return Err(ErrorObject { code:"timeout".into(), message:"no terminal exit or command-finished event arrived before timeout; shell integration may be missing".into(), data:None });
                }
            }
        }
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    use labonair_commands_core::CommandTarget;
    use labonair_control::{ControlDispatch, ControlFuture};
    use serde_json::json;

    struct WaitDispatch {
        pane_result: Result<serde_json::Value, ErrorObject>,
        calls: Arc<Mutex<Vec<serde_json::Value>>>,
    }

    impl ControlDispatch for WaitDispatch {
        fn run(
            &self,
            command: String,
            args: serde_json::Value,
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
            let result = self.pane_result.clone();
            Box::pin(async move { result })
        }

        fn describe(&self) -> ControlFuture {
            Box::pin(async { Ok(json!([])) })
        }
    }

    fn setup(
        pane_result: Result<serde_json::Value, ErrorObject>,
    ) -> (ControlService, EventHub, Arc<WaitDispatch>) {
        let events = EventHub::default();
        let service = ControlService::new(events.clone());
        let recorder = Arc::new(WaitDispatch {
            pane_result,
            calls: Arc::default(),
        });
        let dispatch: Dispatch = recorder.clone();
        assert!(register_control_methods(&service, &dispatch, events.clone()).is_ok());
        (service, events, recorder)
    }

    #[tokio::test]
    async fn wait_resolves_the_pane_and_times_out() {
        let (service, _events, dispatch) = setup(Ok(json!({"id": "pane:abcd"})));
        let result = service
            .call(
                "terminal.wait",
                json!({"target": {"pane": "build"}, "timeoutMs": 30}),
            )
            .await;
        assert_eq!(result.map_err(|e| e.code), Err("timeout".to_owned()));
        assert_eq!(
            dispatch.calls.lock().expect("dispatch calls").as_slice(),
            &[json!({
                "command": "pane::Get",
                "args": {},
                "space": null,
                "tab": null,
                "pane": "build",
                "timeoutMs": 3000,
            })]
        );
    }

    #[tokio::test]
    async fn wait_on_a_blocked_host_is_denied() {
        let denied = ErrorObject {
            code: "denied".into(),
            message: "SSH host access is denied".into(),
            data: None,
        };
        let (service, _events, dispatch) = setup(Err(denied));
        let result = service
            .call(
                "terminal.wait",
                json!({"target": {"pane": "pane:abcd"}, "timeoutMs": 30}),
            )
            .await;
        assert_eq!(result.map_err(|e| e.code), Err("denied".to_owned()));
        assert_eq!(dispatch.calls.lock().expect("dispatch calls").len(), 1);
    }
}
