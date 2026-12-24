// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The app side of the control socket and the Lua command client.
//!
//! Every request runs in its own task, so a request that waits on owner work
//! never delays the ones behind it. The reply goes out when the task ends.

use std::rc::Rc;
use std::time::Duration;

use futures::future::{select, Either, LocalBoxFuture};
use gpui::{AnyWindowHandle, App, AppContext, AsyncApp};
use labonair_commands::{dispatch, Commands};
use labonair_commands_core::{command_rows, Actor, CommandTarget};
use labonair_control::ErrorObject;
use serde_json::Value;

pub(crate) type ControlReply = Result<Value, ErrorObject>;

pub(crate) enum ControlAction {
    Run {
        command: String,
        args: Value,
        target: CommandTarget,
        timeout_ms: u64,
    },
    Commands,
}

impl ControlAction {
    fn timeout(&self) -> Option<Duration> {
        match self {
            Self::Run { timeout_ms, .. } => Some(Duration::from_millis(*timeout_ms)),
            _ => None,
        }
    }
}

pub(crate) struct ControlCommandRequest {
    pub(crate) action: ControlAction,
    pub(crate) reply: tokio::sync::oneshot::Sender<ControlReply>,
}

pub(crate) type ControlHandler =
    Rc<dyn Fn(ControlAction, AsyncApp) -> LocalBoxFuture<'static, ControlReply>>;

fn error(code: &str, message: String) -> ErrorObject {
    ErrorObject {
        code: code.into(),
        message,
        data: None,
    }
}

/// Answers requests from `requests` with `handler`, one task each. A request
/// with a timeout is answered `timeout` when it expires; its task is dropped,
/// while owner work it already started keeps running.
pub(crate) fn serve(
    mut requests: tokio::sync::mpsc::Receiver<ControlCommandRequest>,
    handler: ControlHandler,
    cx: &mut App,
) {
    cx.spawn(async move |cx| {
        while let Some(ControlCommandRequest { action, reply }) = requests.recv().await {
            let timeout = action.timeout();
            let work = handler(action, cx.clone());
            cx.spawn(async move |cx| {
                let result = match timeout {
                    None => work.await,
                    Some(limit) => {
                        match select(work, cx.background_executor().timer(limit)).await {
                            Either::Left((result, _)) => result,
                            Either::Right(((), _)) => Err(error(
                                "timeout",
                                format!(
                                    "the command did not finish within {} ms",
                                    limit.as_millis()
                                ),
                            )),
                        }
                    }
                };
                let _ = reply.send(result);
            })
            .detach();
        }
    })
    .detach();
}

/// The rows of `command.list` for the commands registered at this moment.
pub(crate) fn command_list(cx: &App) -> Value {
    command_rows(cx.global::<Commands>().descriptors())
}

fn command_error(error: labonair_commands_core::CommandError) -> ErrorObject {
    ErrorObject {
        code: error.code.as_str().into(),
        message: error.message,
        data: None,
    }
}

pub(crate) fn shell_handler(window: AnyWindowHandle) -> ControlHandler {
    Rc::new(move |action, cx| Box::pin(handle_action(window, action, cx)))
}

async fn handle_action(
    window: AnyWindowHandle,
    action: ControlAction,
    mut cx: AsyncApp,
) -> ControlReply {
    match action {
        ControlAction::Commands => cx
            .update_window(window, |_, _, cx| command_list(cx))
            .map_err(|failure| {
                error(
                    "unavailable",
                    format!("could not read the command registry: {failure}"),
                )
            }),
        ControlAction::Run {
            command,
            args,
            target,
            ..
        } => {
            let task = cx
                .update_window(window, |_, _, cx| {
                    let descriptor = cx
                        .global::<Commands>()
                        .descriptor_by_name(&command)
                        .ok_or_else(|| {
                            labonair_commands_core::CommandError::unavailable(format!(
                                "unknown command `{command}`"
                            ))
                        })?;
                    Ok(dispatch(cx, descriptor.id, args, Actor::Automation, target))
                })
                .map_err(|failure| {
                    error(
                        "unavailable",
                        format!("could not dispatch command: {failure}"),
                    )
                })?
                .map_err(command_error)?;
            task.await.map_err(command_error)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    use gpui::{BorrowAppContext, TestAppContext};
    use labonair_commands::{CommandServices, Commands};
    use labonair_commands_core::{Access, Actor, CommandDescriptor, CommandId, Scope};

    fn descriptor(name: &str) -> CommandDescriptor {
        CommandDescriptor::new(CommandId::intern(name).expect("valid id"), name, "Test")
            .with_access(Access::Read)
            .with_scope(Scope::App)
    }

    fn run_action(command: &str, timeout_ms: u64) -> ControlAction {
        ControlAction::Run {
            command: command.into(),
            args: Value::Null,
            target: CommandTarget::default(),
            timeout_ms,
        }
    }

    fn request(
        sender: &tokio::sync::mpsc::Sender<ControlCommandRequest>,
        action: ControlAction,
    ) -> tokio::sync::oneshot::Receiver<ControlReply> {
        let (reply, receiver) = tokio::sync::oneshot::channel();
        sender
            .try_send(ControlCommandRequest { action, reply })
            .expect("queue has room");
        receiver
    }

    #[gpui::test]
    fn second_request_answers_while_the_first_is_pending(cx: &mut TestAppContext) {
        let (release_first, first_released) = futures::channel::oneshot::channel::<()>();
        let first_released = Rc::new(RefCell::new(Some(first_released)));
        let handler: ControlHandler = Rc::new(move |action, _| {
            let gate = match &action {
                ControlAction::Run { command, .. } if command == "user::First" => {
                    first_released.borrow_mut().take()
                }
                _ => None,
            };
            Box::pin(async move {
                if let Some(gate) = gate {
                    gate.await.ok();
                    return Ok(serde_json::json!("first"));
                }
                Ok(serde_json::json!("second"))
            })
        });
        let (sender, requests) = tokio::sync::mpsc::channel(8);
        cx.update(|cx| serve(requests, handler, cx));
        let mut first = request(&sender, run_action("user::First", 600_000));
        let mut second = request(&sender, run_action("user::Second", 600_000));
        cx.run_until_parked();
        assert_eq!(
            second.try_recv().expect("second answered").expect("ok"),
            serde_json::json!("second")
        );
        assert!(first.try_recv().is_err(), "first is still pending");
        release_first.send(()).expect("first waits");
        cx.run_until_parked();
        assert_eq!(
            first.try_recv().expect("first answered").expect("ok"),
            serde_json::json!("first")
        );
    }

    #[gpui::test]
    fn config_reload_does_not_block_a_second_dispatch(cx: &mut TestAppContext) {
        let (release_reload, reload_released) = futures::channel::oneshot::channel::<()>();
        let reload_released = Rc::new(RefCell::new(Some(reload_released)));
        let keymap_reloaded = Rc::new(Cell::new(false));
        let reload_signal = keymap_reloaded.clone();
        cx.update(|cx| {
            let mut commands = Commands::default();
            let gate = reload_released.clone();
            labonair_settings_ui::config_commands::register_commands_with_reload(
                &mut commands,
                Rc::new(move |cx| {
                    let Some(gate) = gate.borrow_mut().take() else {
                        return cx.spawn(async move |_| Err("reload gate already used".into()));
                    };
                    cx.spawn(async move |_| {
                        gate.await.map_err(|_| "reload gate was dropped".to_owned())
                    })
                }),
                Rc::new(move |cx| {
                    reload_signal.set(true);
                    cx.spawn(async move |_| Ok(()))
                }),
            )
            .expect("register config commands");
            commands
                .register(
                    descriptor("user::Immediate"),
                    Rc::new(|_, _| gpui::Task::ready(Ok(serde_json::json!("second")))),
                )
                .expect("register immediate command");
            cx.set_global(commands);
            cx.set_global(CommandServices::default());
        });

        let handler: ControlHandler = Rc::new(|action, cx| {
            Box::pin(async move {
                let ControlAction::Run {
                    command,
                    args,
                    target,
                    ..
                } = action
                else {
                    return Err(error("failed", "unexpected control action".into()));
                };
                let task = cx
                    .update(|cx| {
                        let id = cx
                            .try_global::<Commands>()
                            .and_then(|commands| commands.descriptor_by_name(&command))
                            .map(|descriptor| descriptor.id)
                            .ok_or_else(|| {
                                error("unavailable", format!("unknown command `{command}`"))
                            })?;
                        Ok::<_, ErrorObject>(labonair_commands::dispatch(
                            cx,
                            id,
                            args,
                            Actor::User,
                            target,
                        ))
                    })
                    .map_err(|failure| error("unavailable", failure.to_string()))??;
                task.await.map_err(command_error)
            })
        });
        let (sender, requests) = tokio::sync::mpsc::channel(8);
        cx.update(|cx| serve(requests, handler, cx));
        let mut reload = request(&sender, run_action("config::Reload", 600_000));
        let mut second = request(&sender, run_action("user::Immediate", 600_000));
        cx.run_until_parked();
        assert_eq!(
            second
                .try_recv()
                .expect("second dispatch answered")
                .expect("ok"),
            serde_json::json!("second")
        );
        assert!(
            reload.try_recv().is_err(),
            "reload is still waiting for its gate"
        );
        assert!(!keymap_reloaded.get(), "keymap waits for settings reload");
        release_reload.send(()).expect("reload gate is held");
        cx.run_until_parked();
        assert_eq!(
            reload.try_recv().expect("reload answered").expect("ok"),
            serde_json::json!({"settings": "reloaded", "keymap": "reloaded"})
        );
        assert!(keymap_reloaded.get());
    }

    #[gpui::test]
    fn command_run_times_out_with_the_timeout_code_and_owner_work_continues(
        cx: &mut TestAppContext,
    ) {
        let ran = Rc::new(Cell::new(false));
        let gate = Rc::new(RefCell::new(None));
        let (ran_in_handler, gate_in_handler) = (ran.clone(), gate.clone());
        cx.update(|cx| {
            let mut commands = Commands::default();
            commands
                .register(
                    descriptor("user::Slow"),
                    Rc::new(move |_call, cx: &mut App| {
                        let (done, result) = futures::channel::oneshot::channel::<
                            labonair_commands_core::CommandResult,
                        >();
                        let (release, released) = futures::channel::oneshot::channel::<()>();
                        *gate_in_handler.borrow_mut() = Some(release);
                        let ran = ran_in_handler.clone();
                        cx.spawn(async move |_| {
                            released.await.ok();
                            ran.set(true);
                            done.send(Ok(Value::Null)).ok();
                        })
                        .detach();
                        cx.spawn(async move |_| {
                            result.await.unwrap_or_else(|_| {
                                Err(labonair_commands_core::CommandError::cancelled())
                            })
                        })
                    }),
                )
                .expect("register");
            cx.set_global(commands);
            cx.set_global(CommandServices::default());
        });
        let handler: ControlHandler = Rc::new(|action, cx| {
            Box::pin(async move {
                let ControlAction::Run { command, .. } = action else {
                    return Err(error("failed", "unexpected action".into()));
                };
                let task = cx
                    .update(|cx| {
                        let id = CommandId::intern(&command).expect("valid id");
                        labonair_commands::dispatch(
                            cx,
                            id,
                            Value::Null,
                            Actor::User,
                            CommandTarget::default(),
                        )
                    })
                    .map_err(|failure| error("unavailable", failure.to_string()))?;
                task.await.map_err(command_error)
            })
        });
        let (sender, requests) = tokio::sync::mpsc::channel(8);
        cx.update(|cx| serve(requests, handler, cx));
        let mut reply = request(&sender, run_action("user::Slow", 50));
        cx.run_until_parked();
        assert!(gate.borrow().is_some(), "owner work started");
        assert!(reply.try_recv().is_err(), "not answered before the timeout");
        cx.executor().advance_clock(Duration::from_millis(60));
        cx.run_until_parked();
        let answer = reply.try_recv().expect("answered after the timeout");
        assert_eq!(answer.expect_err("timeout").code, "timeout");
        assert!(!ran.get());
        gate.borrow_mut()
            .take()
            .expect("gate")
            .send(())
            .expect("owner waits");
        cx.run_until_parked();
        assert!(ran.get(), "owner work finished after the reply was dropped");
    }

    #[gpui::test]
    fn command_list_tracks_runtime_commands_registered_after_start(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_global(Commands::default()));
        let handler: ControlHandler = Rc::new(move |action, cx| {
            Box::pin(async move {
                assert!(matches!(action, ControlAction::Commands));
                cx.update(|cx| command_list(cx))
                    .map_err(|failure| error("unavailable", failure.to_string()))
            })
        });
        let (sender, requests) = tokio::sync::mpsc::channel(8);
        cx.update(|cx| serve(requests, handler, cx));
        let names = |rows: Value| -> Vec<String> {
            rows.as_array()
                .expect("rows")
                .iter()
                .map(|row| row["command"].as_str().expect("name").to_owned())
                .collect()
        };
        let mut before = request(&sender, ControlAction::Commands);
        cx.run_until_parked();
        let before = names(before.try_recv().expect("answered").expect("ok"));
        assert!(!before.contains(&"user::Late".to_owned()));
        cx.update(|cx| {
            cx.update_global::<Commands, _>(|commands, _| {
                commands
                    .register_runtime(
                        "test",
                        descriptor("user::Late"),
                        Rc::new(|_, _| gpui::Task::ready(Ok(Value::Null))),
                    )
                    .expect("runtime command");
            });
        });
        let mut after = request(&sender, ControlAction::Commands);
        cx.run_until_parked();
        let after = names(after.try_recv().expect("answered").expect("ok"));
        assert!(after.contains(&"user::Late".to_owned()), "{after:?}");
    }
}
