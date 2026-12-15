// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui::{AnyWindowHandle, App, AppContext as _, Entity, Task, TestAppContext};
use labonair_commands_core::{
    Access, Actor, ArgKind, ArgSpec, CommandDescriptor, CommandError, CommandErrorCode, CommandId,
    CommandResult, CommandTarget, Decision, HostAccess, PreviewRequest, ResolvedTarget, Scope,
};
use serde_json::{json, Value};

use crate::test_support::{record_calls, FakeHostAccess, FakeResolver, RecordingSink};
use crate::{
    decision_channel, dispatch, dispatch_user, CommandServices, Commands, PreviewHandlerRegistry,
};

fn id(name: &str) -> CommandId {
    CommandId::intern(name).expect("valid test id")
}

fn descriptor(name: &str, scope: Scope) -> CommandDescriptor {
    CommandDescriptor::new(id(name), "Title", "Test")
        .with_access(Access::Read)
        .with_scope(scope)
}

fn install(cx: &mut TestAppContext, descriptors: Vec<(CommandDescriptor, CommandResult)>) {
    cx.update(|cx| {
        let mut commands = Commands::default();
        for (descriptor, result) in descriptors {
            record_calls(&mut commands, descriptor, result);
        }
        cx.set_global(commands);
        cx.set_global(CommandServices::default());
    });
}

fn run(
    cx: &mut TestAppContext,
    name: &str,
    args: Value,
    target: CommandTarget,
) -> Rc<RefCell<Option<CommandResult>>> {
    run_as(cx, Actor::User, name, args, target)
}

fn run_as(
    cx: &mut TestAppContext,
    actor: Actor,
    name: &str,
    args: Value,
    target: CommandTarget,
) -> Rc<RefCell<Option<CommandResult>>> {
    let slot = Rc::new(RefCell::new(None));
    let out = slot.clone();
    cx.update(|cx| {
        let task = dispatch(cx, id(name), args, actor, target);
        cx.spawn(async move |_| *out.borrow_mut() = Some(task.await))
            .detach();
    });
    cx.run_until_parked();
    slot
}

fn outcome(slot: &Rc<RefCell<Option<CommandResult>>>) -> CommandResult {
    slot.borrow().clone().expect("dispatch finished")
}

fn error_of(slot: &Rc<RefCell<Option<CommandResult>>>) -> CommandError {
    outcome(slot).expect_err("dispatch failed")
}

fn pane_target() -> CommandTarget {
    CommandTarget {
        pane: Some("pane:1".into()),
        ..Default::default()
    }
}

fn main_window(cx: &mut TestAppContext) -> AnyWindowHandle {
    cx.add_empty_window();
    cx.update(|cx| cx.windows()[0])
}

#[gpui::test]
fn unknown_command_is_unavailable(cx: &mut TestAppContext) {
    install(cx, vec![]);
    let slot = run(cx, "user::Missing", Value::Null, CommandTarget::default());
    let error = error_of(&slot);
    assert_eq!(error.code, CommandErrorCode::Unavailable);
    assert_eq!(error.message, "unknown command `user::Missing`");
}

#[gpui::test]
fn unknown_argument_is_bad_args(cx: &mut TestAppContext) {
    install(
        cx,
        vec![(descriptor("user::App", Scope::App), Ok(Value::Null))],
    );
    let slot = run(
        cx,
        "user::App",
        json!({"bogus": 1}),
        CommandTarget::default(),
    );
    assert_eq!(error_of(&slot).code, CommandErrorCode::BadArgs);
}

#[gpui::test]
fn explicit_target_on_app_scope_is_unavailable(cx: &mut TestAppContext) {
    install(
        cx,
        vec![(descriptor("user::App", Scope::App), Ok(Value::Null))],
    );
    let slot = run(cx, "user::App", Value::Null, pane_target());
    assert_eq!(error_of(&slot).code, CommandErrorCode::Unavailable);
}

#[gpui::test]
fn required_target_missing_is_no_target(cx: &mut TestAppContext) {
    install(
        cx,
        vec![(
            descriptor("user::Pane", Scope::Pane).target_required(),
            Ok(Value::Null),
        )],
    );
    let slot = run(cx, "user::Pane", Value::Null, CommandTarget::default());
    assert_eq!(error_of(&slot).code, CommandErrorCode::NoTarget);
}

#[gpui::test]
fn window_scope_without_window_is_unavailable(cx: &mut TestAppContext) {
    install(
        cx,
        vec![(descriptor("user::Win", Scope::Window), Ok(Value::Null))],
    );
    let slot = run(cx, "user::Win", Value::Null, CommandTarget::default());
    let error = error_of(&slot);
    assert_eq!(error.code, CommandErrorCode::Unavailable);
    assert_eq!(error.message, "no window available");
}

#[gpui::test]
fn missing_resolver_is_unavailable(cx: &mut TestAppContext) {
    install(
        cx,
        vec![(descriptor("user::Pane", Scope::Pane), Ok(Value::Null))],
    );
    let slot = run(cx, "user::Pane", Value::Null, pane_target());
    assert_eq!(error_of(&slot).code, CommandErrorCode::Unavailable);
}

#[gpui::test]
fn resolved_target_and_window_reach_the_handler(cx: &mut TestAppContext) {
    let window = main_window(cx);
    let resolver = FakeResolver::new(Ok(ResolvedTarget {
        pane: Some("pane:resolved".into()),
        hosts: vec!["host-a".into()],
        ..Default::default()
    }));
    let calls = cx.update(|cx| {
        let mut commands = Commands::default();
        let calls = record_calls(
            &mut commands,
            descriptor("user::Pane", Scope::Pane),
            Ok(json!("done")),
        );
        cx.set_global(commands);
        cx.set_global(CommandServices {
            resolver: Some(resolver.clone()),
            main_window: Some(window),
            ..Default::default()
        });
        calls
    });
    let slot = run(cx, "user::Pane", Value::Null, pane_target());
    assert_eq!(outcome(&slot), Ok(json!("done")));
    assert_eq!(resolver.calls(), 1);
    let calls = calls.borrow();
    assert_eq!(calls[0].target.pane.as_deref(), Some("pane:resolved"));
    assert!(calls[0].window == Some(window));
    assert_eq!(calls[0].actor, Actor::User);
}

#[gpui::test]
fn user_dispatch_passes_the_active_source_window(cx: &mut TestAppContext) {
    let seen_window = Rc::new(RefCell::new(None));
    let handler_window = seen_window.clone();
    cx.update(|cx| {
        let mut commands = Commands::default();
        commands
            .register(
                descriptor("user::Window", Scope::App),
                Rc::new(move |call, _| {
                    *handler_window.borrow_mut() = call.window.map(|window| window.window_id());
                    Task::ready(Ok(Value::Null))
                }),
            )
            .expect("register");
        cx.set_global(commands);
        cx.set_global(CommandServices::default());
    });
    let cx = cx.add_empty_window();
    let source_window = cx.update(|window, cx| {
        let source = window.window_handle().window_id();
        window.activate_window();
        dispatch_user(cx, id("user::Window"), Value::Null);
        source
    });

    cx.run_until_parked();

    assert_eq!(*seen_window.borrow(), Some(source_window));
}

struct Counter {
    value: u32,
}

#[gpui::test]
fn handler_runs_after_the_calling_update_returns(cx: &mut TestAppContext) {
    let entity: Entity<Counter> = cx.new(|_| Counter { value: 0 });
    let handler_entity = entity.clone();
    cx.update(|cx| {
        let mut commands = Commands::default();
        commands
            .register(
                descriptor("user::Bump", Scope::App),
                Rc::new(move |_call, cx: &mut App| {
                    handler_entity.update(cx, |counter, _| counter.value += 1);
                    Task::ready(Ok(Value::Null))
                }),
            )
            .expect("register");
        cx.set_global(commands);
        cx.set_global(CommandServices::default());
    });
    let slot = Rc::new(RefCell::new(None));
    let out = slot.clone();
    entity.update(cx, |counter, cx| {
        let task = dispatch(
            cx,
            id("user::Bump"),
            Value::Null,
            Actor::User,
            CommandTarget::default(),
        );
        cx.spawn(async move |_, _| *out.borrow_mut() = Some(task.await))
            .detach();
        assert_eq!(counter.value, 0);
    });
    cx.run_until_parked();
    assert_eq!(outcome(&slot), Ok(Value::Null));
    assert_eq!(entity.read_with(cx, |counter, _| counter.value), 1);
}

#[gpui::test]
fn dispatch_user_reports_errors_to_the_sink_but_not_cancelled(cx: &mut TestAppContext) {
    let sink = RecordingSink::new();
    install(
        cx,
        vec![
            (
                descriptor("user::Fails", Scope::App),
                Err(CommandError::failed("boom")),
            ),
            (
                descriptor("user::Cancels", Scope::App),
                Err(CommandError::cancelled()),
            ),
        ],
    );
    cx.update(|cx| {
        cx.set_global(CommandServices {
            error_sink: Some(sink.sink()),
            ..Default::default()
        });
        dispatch_user(cx, id("user::Fails"), Value::Null);
        dispatch_user(cx, id("user::Cancels"), Value::Null);
    });
    cx.run_until_parked();
    let errors = sink.errors();
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].0, id("user::Fails"));
    assert_eq!(errors[0].1.code, CommandErrorCode::Failed);
}

#[gpui::test]
fn force_without_confirms_is_bad_args(cx: &mut TestAppContext) {
    install(
        cx,
        vec![(descriptor("user::App", Scope::App), Ok(Value::Null))],
    );
    let slot = run(
        cx,
        "user::App",
        json!({"force": true}),
        CommandTarget::default(),
    );
    assert_eq!(error_of(&slot).code, CommandErrorCode::BadArgs);
}

#[gpui::test]
fn confirms_passes_force_to_the_call(cx: &mut TestAppContext) {
    let calls = cx.update(|cx| {
        let mut commands = Commands::default();
        let calls = record_calls(
            &mut commands,
            descriptor("user::Close", Scope::App)
                .with_arg(ArgSpec::optional("name", ArgKind::String, "Name"))
                .confirms(),
            Ok(Value::Null),
        );
        cx.set_global(commands);
        cx.set_global(CommandServices::default());
        calls
    });
    run(
        cx,
        "user::Close",
        json!({"force": true, "name": "x"}),
        CommandTarget::default(),
    );
    run(cx, "user::Close", Value::Null, CommandTarget::default());
    let calls = calls.borrow();
    assert!(calls[0].force);
    assert_eq!(calls[0].args, json!({"name": "x"}));
    assert!(!calls[1].force);
}

#[gpui::test]
fn dropped_decision_sender_resolves_cancelled(cx: &mut TestAppContext) {
    let (sender, receiver) = decision_channel();
    let (answered, answered_receiver) = decision_channel();
    answered.send(Decision::Confirmed);
    drop(sender);
    let seen = Rc::new(RefCell::new(Vec::new()));
    let out = seen.clone();
    cx.update(|cx| {
        cx.spawn(async move |_| {
            let first = receiver.await;
            out.borrow_mut().push(first);
            let second = answered_receiver.await;
            out.borrow_mut().push(second);
        })
        .detach();
    });
    cx.run_until_parked();
    assert_eq!(*seen.borrow(), [Decision::Cancelled, Decision::Confirmed]);
}

#[gpui::test]
fn dropping_the_task_does_not_cancel_detached_owner_work(cx: &mut TestAppContext) {
    let ran = Rc::new(Cell::new(false));
    let gate = Rc::new(RefCell::new(None));
    let (ran_in_handler, gate_in_handler) = (ran.clone(), gate.clone());
    cx.update(|cx| {
        let mut commands = Commands::default();
        commands
            .register(
                descriptor("user::Slow", Scope::App),
                Rc::new(move |_call, cx: &mut App| {
                    let (done, result) = futures::channel::oneshot::channel::<CommandResult>();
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
                        result
                            .await
                            .unwrap_or_else(|_| Err(CommandError::cancelled()))
                    })
                }),
            )
            .expect("register");
        cx.set_global(commands);
        cx.set_global(CommandServices::default());
        let task = dispatch(
            cx,
            id("user::Slow"),
            Value::Null,
            Actor::User,
            CommandTarget::default(),
        );
        cx.spawn(async move |cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(1))
                .await;
            drop(task);
        })
        .detach();
    });
    cx.run_until_parked();
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(5));
    cx.run_until_parked();
    assert!(gate.borrow().is_some(), "handler started the owner work");
    assert!(!ran.get());
    gate.borrow_mut().take().expect("gate").send(()).ok();
    cx.run_until_parked();
    assert!(ran.get());
}

#[gpui::test]
fn preview_registry_routes_by_owner_and_kind(cx: &mut TestAppContext) {
    let seen: Rc<RefCell<Vec<&'static str>>> = Rc::default();
    let mut registry = PreviewHandlerRegistry::default();
    for (owner, kind) in [("theme", "colors"), ("theme", "fonts"), ("icons", "colors")] {
        let seen = seen.clone();
        registry
            .register(owner, kind, move |request, _| {
                seen.borrow_mut().push(request.owner);
                seen.borrow_mut().push(request.kind);
            })
            .expect("unique key");
    }
    assert_eq!(
        registry.register("theme", "fonts", |_, _| {}),
        Err(("theme", "fonts"))
    );
    cx.update(|cx| {
        let request = |owner, kind| PreviewRequest {
            owner,
            kind,
            args: vec![],
        };
        assert!(registry.dispatch(&request("theme", "fonts"), cx));
        assert!(!registry.dispatch(&request("theme", "other"), cx));
    });
    assert_eq!(*seen.borrow(), ["theme", "fonts"]);
}

const BLOCKED_MESSAGE: &str = "automation access is blocked for this SSH host";

fn access(known: &[&str], blocked: &[&str]) -> HostAccess {
    HostAccess::restricted(
        known.iter().map(|host| host.to_string()),
        blocked.iter().map(|host| host.to_string()),
    )
}

fn target_on(hosts: &[&str]) -> ResolvedTarget {
    ResolvedTarget {
        pane: Some("pane:1".into()),
        hosts: hosts.iter().map(|host| host.to_string()).collect(),
        ..Default::default()
    }
}

struct Policy {
    resolver: Rc<FakeResolver>,
    source: Rc<FakeHostAccess>,
    calls: Rc<RefCell<Vec<crate::test_support::RecordedCall>>>,
}

fn install_policy(
    cx: &mut TestAppContext,
    descriptor: CommandDescriptor,
    resolved: ResolvedTarget,
    snapshot: Result<HostAccess, String>,
) -> Policy {
    let resolver = FakeResolver::new(Ok(resolved));
    let source = FakeHostAccess::new(snapshot);
    let calls = cx.update(|cx| {
        let mut commands = Commands::default();
        let calls = record_calls(&mut commands, descriptor, Ok(json!("done")));
        cx.set_global(commands);
        cx.set_global(CommandServices {
            resolver: Some(resolver.clone()),
            host_access: Some(source.clone()),
            ..Default::default()
        });
        calls
    });
    Policy {
        resolver,
        source,
        calls,
    }
}

fn pane_command() -> CommandDescriptor {
    descriptor("user::Pane", Scope::Pane)
}

#[gpui::test]
fn automation_to_a_blocked_host_is_denied(cx: &mut TestAppContext) {
    let policy = install_policy(
        cx,
        pane_command(),
        target_on(&["prod"]),
        Ok(access(&["prod"], &["prod"])),
    );
    let slot = run_as(
        cx,
        Actor::Automation,
        "user::Pane",
        Value::Null,
        pane_target(),
    );
    let error = error_of(&slot);
    assert_eq!(error.code, CommandErrorCode::Denied);
    assert_eq!(error.message, BLOCKED_MESSAGE);
    assert!(policy.calls.borrow().is_empty());
}

#[gpui::test]
fn automation_app_command_runs_without_host_reach(cx: &mut TestAppContext) {
    let policy = install_policy(
        cx,
        descriptor("user::Deploy", Scope::App),
        ResolvedTarget::default(),
        Ok(access(&[], &[])),
    );
    let slot = run_as(
        cx,
        Actor::Automation,
        "user::Deploy",
        Value::Null,
        CommandTarget::default(),
    );
    assert_eq!(outcome(&slot), Ok(json!("done")));
    assert_eq!(policy.source.calls(), 1);
    assert_eq!(policy.calls.borrow()[0].hosts, access(&[], &[]));
}

#[gpui::test]
fn automation_to_an_unknown_host_is_denied(cx: &mut TestAppContext) {
    let policy = install_policy(
        cx,
        pane_command(),
        target_on(&["ghost"]),
        Ok(access(&["prod"], &[])),
    );
    let slot = run_as(
        cx,
        Actor::Automation,
        "user::Pane",
        Value::Null,
        pane_target(),
    );
    let error = error_of(&slot);
    assert_eq!(error.code, CommandErrorCode::Denied);
    assert_eq!(error.message, BLOCKED_MESSAGE);
    assert!(policy.calls.borrow().is_empty());
}

#[gpui::test]
fn automation_with_a_snapshot_error_is_denied(cx: &mut TestAppContext) {
    let policy = install_policy(cx, pane_command(), target_on(&[]), Err("disk gone".into()));
    let slot = run_as(
        cx,
        Actor::Automation,
        "user::Pane",
        Value::Null,
        pane_target(),
    );
    let error = error_of(&slot);
    assert_eq!(error.code, CommandErrorCode::Denied);
    assert_eq!(
        error.message,
        "could not verify SSH host access policy: disk gone"
    );
    assert!(policy.calls.borrow().is_empty());
}

#[gpui::test]
fn automation_without_a_host_access_source_is_denied(cx: &mut TestAppContext) {
    install(
        cx,
        vec![(descriptor("user::App", Scope::App), Ok(Value::Null))],
    );
    let slot = run_as(
        cx,
        Actor::Automation,
        "user::App",
        Value::Null,
        CommandTarget::default(),
    );
    let error = error_of(&slot);
    assert_eq!(error.code, CommandErrorCode::Denied);
    assert_eq!(
        error.message,
        "could not verify SSH host access policy: no host access source"
    );
}

#[gpui::test]
fn user_ignores_host_blocks(cx: &mut TestAppContext) {
    let policy = install_policy(
        cx,
        pane_command(),
        target_on(&["prod"]),
        Ok(access(&["prod"], &["prod"])),
    );
    let slot = run_as(cx, Actor::User, "user::Pane", Value::Null, pane_target());
    assert_eq!(outcome(&slot), Ok(json!("done")));
    assert_eq!(policy.source.calls(), 0);
    assert_eq!(policy.resolver.calls(), 1);
    assert_eq!(policy.calls.borrow()[0].hosts, HostAccess::unrestricted());
}

#[gpui::test]
fn target_change_during_the_policy_check_is_unavailable(cx: &mut TestAppContext) {
    let policy = install_policy(
        cx,
        pane_command(),
        target_on(&["dev"]),
        Ok(access(&["dev", "prod"], &["prod"])),
    );
    policy.resolver.answer_next(Ok(target_on(&["dev"])));
    policy.resolver.answer_next(Ok(target_on(&["prod"])));
    let slot = run_as(
        cx,
        Actor::Automation,
        "user::Pane",
        Value::Null,
        pane_target(),
    );
    let error = error_of(&slot);
    assert_eq!(error.code, CommandErrorCode::Unavailable);
    assert_eq!(
        error.message,
        "the command target changed while access was checked"
    );
    assert_eq!(policy.resolver.calls(), 2);
    assert!(policy.calls.borrow().is_empty());
}

#[gpui::test]
fn host_id_argument_of_a_blocked_host_is_denied(cx: &mut TestAppContext) {
    let descriptor =
        descriptor("user::Connect", Scope::App).with_arg(ArgSpec::host_id("server", "The server"));
    let policy = install_policy(
        cx,
        descriptor,
        ResolvedTarget::default(),
        Ok(access(&["dev", "prod"], &["prod"])),
    );
    let denied = run_as(
        cx,
        Actor::Automation,
        "user::Connect",
        json!({"server": "prod"}),
        CommandTarget::default(),
    );
    assert_eq!(error_of(&denied).message, BLOCKED_MESSAGE);
    assert!(policy.calls.borrow().is_empty());
    let allowed = run_as(
        cx,
        Actor::Automation,
        "user::Connect",
        json!({"server": "dev"}),
        CommandTarget::default(),
    );
    assert_eq!(outcome(&allowed), Ok(json!("done")));
}

#[gpui::test]
fn host_ids_argument_with_one_blocked_host_is_denied(cx: &mut TestAppContext) {
    let descriptor =
        descriptor("user::Fleet", Scope::App).with_arg(ArgSpec::host_ids("servers", "The servers"));
    let policy = install_policy(
        cx,
        descriptor,
        ResolvedTarget::default(),
        Ok(access(&["dev", "prod"], &["prod"])),
    );
    let denied = run_as(
        cx,
        Actor::Automation,
        "user::Fleet",
        json!({"servers": ["dev", "prod"]}),
        CommandTarget::default(),
    );
    assert_eq!(error_of(&denied).message, BLOCKED_MESSAGE);
    assert!(policy.calls.borrow().is_empty());
}

#[gpui::test]
fn handlers_receive_the_host_access_snapshot(cx: &mut TestAppContext) {
    let snapshot = access(&["dev", "prod"], &["prod"]);
    let policy = install_policy(
        cx,
        pane_command(),
        target_on(&["dev"]),
        Ok(snapshot.clone()),
    );
    let slot = run_as(
        cx,
        Actor::Automation,
        "user::Pane",
        Value::Null,
        pane_target(),
    );
    assert_eq!(outcome(&slot), Ok(json!("done")));
    let calls = policy.calls.borrow();
    assert_eq!(calls[0].hosts, snapshot);
    assert!(calls[0].hosts.allows("dev"));
    assert!(!calls[0].hosts.allows("prod"));
}

#[gpui::test]
fn snapshot_is_read_for_every_automation_call(cx: &mut TestAppContext) {
    let policy = install_policy(
        cx,
        pane_command(),
        target_on(&["prod"]),
        Ok(access(&["prod"], &[])),
    );
    let first = run_as(
        cx,
        Actor::Automation,
        "user::Pane",
        Value::Null,
        pane_target(),
    );
    assert_eq!(outcome(&first), Ok(json!("done")));
    policy.source.set_answer(Ok(access(&["prod"], &["prod"])));
    let second = run_as(
        cx,
        Actor::Automation,
        "user::Pane",
        Value::Null,
        pane_target(),
    );
    assert_eq!(error_of(&second).message, BLOCKED_MESSAGE);
    assert_eq!(policy.source.calls(), 2);
}
