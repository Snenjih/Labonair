// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Registered commands for the app-wide transfer queue.

use std::rc::Rc;

use gpui::{App, Entity, Task};
use labonair_commands::{Call, Commands, Handler};
use labonair_commands_core::{
    Access, ArgKind, ArgSemantics, ArgSpec, CommandDescriptor, CommandError, CommandId,
    CommandRegistryError, CommandResult, ResultSchema, Scope,
};
use labonair_transfers::{TransferRequest, TransferSnapshot, TransferStatus};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::TransfersView;

pub const CANCEL: CommandId = CommandId::new("transfer::Cancel");
pub const CANCEL_ALL: CommandId = CommandId::new("transfer::CancelAll");
pub const CLEAR_COMPLETED: CommandId = CommandId::new("transfer::ClearCompleted");
pub const RETRY: CommandId = CommandId::new("transfer::Retry");

#[derive(Clone, Copy)]
enum TransferCommand {
    Cancel,
    CancelAll,
    ClearCompleted,
    Retry,
}

#[derive(Deserialize)]
struct TransferIdArgs {
    id: String,
}

#[derive(Deserialize)]
struct TransferRetryArgs {
    id: String,
    host: String,
}

fn descriptor(id: CommandId, title: &str, command: TransferCommand) -> CommandDescriptor {
    let mut descriptor = CommandDescriptor::new(id, title, "Transfers")
        .without_palette_row()
        .with_access(if matches!(command, TransferCommand::Retry) {
            Access::Execute
        } else {
            Access::Change
        })
        .with_scope(Scope::App);
    if matches!(command, TransferCommand::Cancel | TransferCommand::Retry) {
        descriptor =
            descriptor.with_arg(ArgSpec::required("id", ArgKind::String, "Transfer job id"));
    }
    if matches!(command, TransferCommand::Retry) {
        descriptor = descriptor
            .with_arg(ArgSpec {
                semantics: ArgSemantics::HostId,
                ..ArgSpec::required("host", ArgKind::String, "SSH host of the transfer")
            })
            .with_result(ResultSchema::object([("transfer", ResultSchema::string())]));
    }
    descriptor
}

fn command_specs() -> [(CommandId, &'static str, TransferCommand); 4] {
    [
        (CANCEL, "Cancel Transfer", TransferCommand::Cancel),
        (
            CANCEL_ALL,
            "Cancel All Transfers",
            TransferCommand::CancelAll,
        ),
        (
            CLEAR_COMPLETED,
            "Clear Completed Transfers",
            TransferCommand::ClearCompleted,
        ),
        (RETRY, "Retry Transfer", TransferCommand::Retry),
    ]
}

fn retry_request(
    snapshot: TransferSnapshot,
    host_id: &str,
) -> Result<TransferRequest, CommandError> {
    if !matches!(
        snapshot.job.status,
        TransferStatus::Cancelled | TransferStatus::Failed(_)
    ) {
        return Err(CommandError::unavailable(
            "only failed or cancelled transfers can be retried",
        ));
    }
    if host_id != snapshot.job.host_id {
        return Err(CommandError::denied(
            "the transfer belongs to a different SSH host",
        ));
    }
    Ok(TransferRequest {
        session_id: snapshot.job.session_id,
        host_id: snapshot.job.host_id,
        src_path: snapshot.job.src_path,
        dest_path: snapshot.job.dest_path,
        direction: snapshot.job.direction,
    })
}

pub fn command_descriptors() -> Vec<CommandDescriptor> {
    command_specs()
        .into_iter()
        .map(|(id, title, command)| descriptor(id, title, command))
        .collect()
}

pub fn register_commands(
    commands: &mut Commands,
    view: &Entity<TransfersView>,
) -> Result<(), CommandRegistryError> {
    for (id, title, command) in command_specs() {
        commands.register(descriptor(id, title, command), handler(view, command))?;
    }
    Ok(())
}

fn handler(view: &Entity<TransfersView>, command: TransferCommand) -> Handler {
    let view = view.downgrade();
    Rc::new(move |call, cx| run(view.clone(), command, call, cx))
}

fn run(
    view: gpui::WeakEntity<TransfersView>,
    command: TransferCommand,
    call: Call,
    cx: &mut App,
) -> Task<CommandResult> {
    match command {
        TransferCommand::Cancel => {
            let args = match serde_json::from_value::<TransferIdArgs>(call.args) {
                Ok(args) => args,
                Err(error) => return Task::ready(Err(CommandError::bad_args(error.to_string()))),
            };
            let (snapshot, service) = match view.update(cx, |view, _| {
                (view.command_snapshot(&args.id), view.command_service())
            }) {
                Ok((Some(snapshot), service)) => (snapshot, service),
                Ok((None, _)) => {
                    return Task::ready(Err(CommandError::no_target("the transfer does not exist")))
                }
                Err(_) => {
                    return Task::ready(Err(CommandError::unavailable("the transfer view is gone")))
                }
            };
            if !matches!(
                snapshot.job.status,
                TransferStatus::Queued | TransferStatus::Running
            ) {
                return Task::ready(Err(CommandError::unavailable(
                    "only queued or running transfers can be cancelled",
                )));
            }
            cx.spawn(async move |_| {
                service
                    .cancel(args.id)
                    .await
                    .map(|()| Value::Null)
                    .map_err(CommandError::failed)
            })
        }
        TransferCommand::CancelAll => {
            let (ids, service) = match view.update(cx, |view, _| {
                (view.command_active_ids(), view.command_service())
            }) {
                Ok(result) => result,
                Err(_) => {
                    return Task::ready(Err(CommandError::unavailable("the transfer view is gone")))
                }
            };
            cx.spawn(async move |_| {
                for id in ids {
                    service.cancel(id).await.map_err(CommandError::failed)?;
                }
                Ok(Value::Null)
            })
        }
        TransferCommand::ClearCompleted => {
            match view.update(cx, |view, cx| view.command_clear_completed(cx)) {
                Ok(()) => Task::ready(Ok(Value::Null)),
                Err(_) => Task::ready(Err(CommandError::unavailable("the transfer view is gone"))),
            }
        }
        TransferCommand::Retry => {
            let args = match serde_json::from_value::<TransferRetryArgs>(call.args) {
                Ok(args) => args,
                Err(error) => return Task::ready(Err(CommandError::bad_args(error.to_string()))),
            };
            let (snapshot, service) = match view.update(cx, |view, _| {
                (view.command_snapshot(&args.id), view.command_service())
            }) {
                Ok((Some(snapshot), service)) => (snapshot, service),
                Ok((None, _)) => {
                    return Task::ready(Err(CommandError::no_target("the transfer does not exist")))
                }
                Err(_) => {
                    return Task::ready(Err(CommandError::unavailable("the transfer view is gone")))
                }
            };
            let request = match retry_request(snapshot, &args.host) {
                Ok(request) => request,
                Err(error) => return Task::ready(Err(error)),
            };
            cx.spawn(async move |_| {
                service
                    .enqueue(request)
                    .await
                    .map(|transfer| json!({ "transfer": transfer }))
                    .map_err(CommandError::failed)
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        sync::{Arc, Mutex},
        time::{Duration, Instant},
    };

    use gpui::{AppContext as _, TestAppContext};
    use labonair_commands::test_support::FakeHostAccess;
    use labonair_commands::{dispatch, CommandServices, Commands};
    use labonair_commands_core::{
        Actor, CommandErrorCode, CommandResult, CommandTarget, HostAccess,
    };
    use labonair_transfers::{
        BoxFuture, TransferEvent, TransferEventError, TransferEventReceiver, TransferEventSource,
        TransferRequest, TransferResolution, TransferService,
    };
    use serde_json::{json, Value};

    use super::*;

    struct ClosedEvents;

    struct ClosedReceiver;

    impl TransferEventSource for ClosedEvents {
        fn subscribe(&self) -> Box<dyn TransferEventReceiver> {
            Box::new(ClosedReceiver)
        }
    }

    impl TransferEventReceiver for ClosedReceiver {
        fn recv<'a>(&'a mut self) -> BoxFuture<'a, Result<TransferEvent, TransferEventError>> {
            Box::pin(async { Err(TransferEventError::Closed) })
        }
    }

    struct TestTransferService;

    impl TransferService for TestTransferService {
        fn enqueue<'a>(
            &'a self,
            _request: TransferRequest,
        ) -> BoxFuture<'a, Result<String, String>> {
            Box::pin(async { Err("unexpected transfer enqueue".into()) })
        }

        fn cancel<'a>(&'a self, _job_id: String) -> BoxFuture<'a, Result<(), String>> {
            Box::pin(async { Err("unexpected transfer cancel".into()) })
        }

        fn resolve<'a>(
            &'a self,
            _job_id: String,
            _resolution: TransferResolution,
        ) -> BoxFuture<'a, Result<(), String>> {
            Box::pin(async { Err("unexpected transfer resolution".into()) })
        }
    }

    fn setup(cx: &mut TestAppContext) -> (Entity<TransfersView>, tokio::runtime::Runtime) {
        setup_with_host_access(cx, HostAccess::unrestricted())
    }

    fn setup_with_host_access(
        cx: &mut TestAppContext,
        host_access: HostAccess,
    ) -> (Entity<TransfersView>, tokio::runtime::Runtime) {
        let runtime = tokio::runtime::Runtime::new().expect("test Tokio runtime");
        let view = cx.update(|cx| {
            labonair_notifications::init(cx);
            let theme = cx.new(|_| labonair_theme::ThemeStore::new(gpui::WindowAppearance::Dark));
            let view = cx.new(|cx| {
                TransfersView::new(
                    Arc::new(TestTransferService),
                    Arc::new(ClosedEvents),
                    runtime.handle().clone(),
                    theme,
                    cx,
                )
            });
            let mut commands = Commands::default();
            register_commands(&mut commands, &view).expect("transfer command registration");
            cx.set_global(commands);
            cx.set_global(CommandServices {
                host_access: Some(FakeHostAccess::new(Ok(host_access))),
                ..Default::default()
            });
            view
        });
        (view, runtime)
    }

    fn run(cx: &mut TestAppContext, id: CommandId, args: Value) -> CommandResult {
        run_as(cx, id, args, Actor::User)
    }

    fn run_as(cx: &mut TestAppContext, id: CommandId, args: Value, actor: Actor) -> CommandResult {
        let result = Arc::new(Mutex::new(None));
        let output = result.clone();
        cx.update(|cx| {
            let task = dispatch(cx, id, args, actor, CommandTarget::default());
            cx.spawn(async move |_| {
                *output.lock().expect("command result") = Some(task.await);
            })
            .detach();
        });
        let started = Instant::now();
        loop {
            cx.run_until_parked();
            if let Some(result) = result.lock().expect("command result").take() {
                return result;
            }
            assert!(
                started.elapsed() < Duration::from_secs(10),
                "command did not finish"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[gpui::test]
    fn transfer_cancel_of_an_unknown_transfer_is_no_target(cx: &mut TestAppContext) {
        let (_view, _runtime) = setup(cx);
        let error = run(cx, CANCEL, json!({"id": "missing-transfer"}))
            .expect_err("unknown transfer cannot be cancelled");
        assert_eq!(error.code, CommandErrorCode::NoTarget);
    }

    #[gpui::test]
    fn transfer_retry_of_a_blocked_host_is_denied_for_automation(cx: &mut TestAppContext) {
        let (_view, _runtime) = setup_with_host_access(
            cx,
            HostAccess::restricted(["blocked-host".into()], ["blocked-host".into()]),
        );
        let error = run_as(
            cx,
            RETRY,
            json!({"id": "missing-transfer", "host": "blocked-host"}),
            Actor::Automation,
        )
        .expect_err("automation cannot retry a blocked host transfer");
        assert_eq!(error.code, CommandErrorCode::Denied);
    }

    #[test]
    fn transfer_retry_must_name_the_host_saved_on_the_job() {
        let snapshot = TransferSnapshot {
            job: labonair_transfers::TransferJob {
                id: "transfer".into(),
                session_id: "session".into(),
                host_id: "host-1".into(),
                src_path: "/source".into(),
                dest_path: "/destination".into(),
                direction: labonair_transfers::TransferDirection::Upload,
                status: TransferStatus::Failed("connection lost".into()),
                bytes_total: 0,
                bytes_transferred: 0,
                speed_bps: 0.0,
                skipped_count: 0,
            },
            steps: Vec::new(),
            conflict: None,
            file_error: None,
            prompt_request_id: None,
        };
        let error = retry_request(snapshot, "host-2")
            .expect_err("a transfer cannot be retried under another host identity");
        assert_eq!(error.code, CommandErrorCode::Denied);
    }
}
