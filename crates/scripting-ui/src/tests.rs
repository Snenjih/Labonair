// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

use std::{
    fs,
    path::PathBuf,
    rc::Rc,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::Receiver,
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

use gpui::{App, Task, TestAppContext};
use labonair_commands::{CommandServices, Commands, Handler, HostAccessSource};
use labonair_commands_core::{
    Access, CommandDescriptor, CommandError, CommandId, CommandTarget, HostAccess, Scope,
};
use serde_json::{json, Value};

use crate::client::ScriptCommandClient;
use crate::commands::sync_script_commands;
use crate::host_pump::{start_script_host_command, ScriptHostCommand};
use crate::runtime::load;
use labonair_scripting::{ScriptHostRequest, ScriptWorker};

static NEXT_CONFIG: AtomicU64 = AtomicU64::new(0);

struct UnrestrictedHostAccess;

impl HostAccessSource for UnrestrictedHostAccess {
    fn snapshot(&self, _cx: &App) -> Task<Result<HostAccess, String>> {
        Task::ready(Ok(HostAccess::unrestricted()))
    }
}

struct DropSignal(Arc<AtomicBool>);

impl Drop for DropSignal {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

struct ScriptInvocation {
    config_dir: PathBuf,
    worker: ScriptWorker,
    callback: Option<Receiver<Result<Value, labonair_scripting::ScriptError>>>,
    request: ScriptHostRequest,
}

fn script_worker_for_command(command: &str, event_callback: bool) -> ScriptInvocation {
    let root = std::env::temp_dir().join(format!(
        "labonair-scripting-ui-host-{}-{}",
        std::process::id(),
        NEXT_CONFIG.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&root).expect("create script config directory");
    let worker = ScriptWorker::spawn(root.clone()).expect("start script worker");
    let source = if event_callback {
        format!(
                "lab.on('terminal.bell', function() local value, err = lab.invoke('{command}', {{}}); return {{value=value,error=err}} end)"
            )
    } else {
        format!(
                "lab.action{{name='user::Call', run=function() local value, err = lab.invoke('{command}', {{}}); return {{value=value,error=err}} end}}"
            )
    };
    let contribution = worker
        .reload(source)
        .expect("queue script load")
        .recv_timeout(Duration::from_secs(5))
        .expect("script load response")
        .expect("script loads");
    let callback = if event_callback {
        worker
            .publish_event("terminal.bell", Value::Null)
            .expect("publish event");
        None
    } else {
        Some(
            worker
                .invoke(contribution.actions[0].callback_id.clone(), Value::Null)
                .expect("queue script action"),
        )
    };
    let deadline = Instant::now() + Duration::from_secs(2);
    let request = loop {
        if let Some(request) = worker.try_recv_host_request().expect("host receiver") {
            break request;
        }
        assert!(Instant::now() < deadline, "script command request");
        thread::sleep(Duration::from_millis(2));
    };
    assert_eq!(request.method, "command.invoke");
    assert!(request.try_begin());
    ScriptInvocation {
        config_dir: root,
        worker,
        callback,
        request,
    }
}

fn install_host_access(cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.set_global(CommandServices {
            host_access: Some(Rc::new(UnrestrictedHostAccess)),
            ..Default::default()
        });
    });
}

fn register_command(commands: &mut Commands, name: &str, handler: Handler) {
    let id = CommandId::intern(name).expect("command id");
    commands
        .register(
            CommandDescriptor::new(id, name, "Test")
                .with_access(Access::Change)
                .with_scope(Scope::App),
            handler,
        )
        .expect("register test command");
}

fn start_host_command(cx: &mut TestAppContext, request: ScriptHostRequest, command: &str) {
    let command = command.to_owned();
    cx.update(|cx| {
        cx.spawn(async move |cx| {
            start_script_host_command(
                cx,
                ScriptCommandClient,
                request,
                ScriptHostCommand::Invoke {
                    command,
                    args: Value::Null,
                    target: CommandTarget::default(),
                },
            );
        })
        .detach();
    });
}

#[gpui::test]
fn script_actions_are_invokable_through_the_owner_dispatcher(cx: &mut TestAppContext) {
    let root = std::env::temp_dir().join(format!(
        "labonair-scripting-ui-action-{}-{}",
        std::process::id(),
        NEXT_CONFIG.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&root).expect("create script config directory");
    let worker = ScriptWorker::spawn(root.clone()).expect("start script worker");
    let contribution = worker
            .reload(
                "lab.action{name='user::Queued', title='Queued', category='Test', run=function() return true end}"
                    .to_owned(),
            )
            .expect("queue script load")
            .recv_timeout(Duration::from_secs(5))
            .expect("script load response")
            .expect("script loads");
    cx.update(|cx| sync_script_commands(cx, worker.clone(), contribution.actions));
    install_host_access(cx);

    let result = Rc::new(std::cell::RefCell::new(None));
    let slot = result.clone();
    cx.update(|cx| {
        cx.spawn(async move |cx| {
            let task = ScriptCommandClient.invoke(
                cx,
                "user::Queued".into(),
                Value::Null,
                CommandTarget::default(),
                Arc::new(AtomicBool::new(false)),
            );
            *slot.borrow_mut() = Some(task.await);
        })
        .detach();
    });
    cx.run_until_parked();
    assert_eq!(
        result
            .borrow_mut()
            .take()
            .expect("command answered")
            .unwrap(),
        json!({"queued": true})
    );
    cx.update(|cx| {
        let mut commands = cx.global::<Commands>().clone();
        commands.remove_source("user-script");
        cx.set_global(commands);
    });
    drop(worker);
    fs::remove_dir_all(root).expect("remove script config directory");
}

#[test]
fn safe_mode_skips_script_runtime_and_contributions() {
    let (contribution, runtime) = load(true);
    assert!(contribution.settings.is_empty());
    assert!(contribution.bindings.is_empty());
    assert!(runtime.is_none());
}

#[gpui::test]
fn two_lab_invoke_calls_run_concurrently(cx: &mut TestAppContext) {
    let slow = script_worker_for_command("user::Slow", false);
    let fast = script_worker_for_command("user::Fast", false);
    let slow_callback = slow.callback.expect("action callback");
    let fast_callback = fast.callback.expect("action callback");

    let slow_started = Arc::new(AtomicBool::new(false));
    let slow_started_handler = Arc::clone(&slow_started);
    let (release_slow, wait_for_slow) = tokio::sync::oneshot::channel::<()>();
    let wait_for_slow = std::cell::RefCell::new(Some(wait_for_slow));
    let mut commands = Commands::default();
    register_command(
        &mut commands,
        "user::Slow",
        Rc::new(move |_, cx| {
            slow_started_handler.store(true, Ordering::Release);
            let wait = wait_for_slow
                .borrow_mut()
                .take()
                .expect("slow command runs once");
            cx.spawn(async move |_| {
                wait.await.map_err(|_| CommandError::cancelled())?;
                Ok(json!({"kind": "slow"}))
            })
        }),
    );
    register_command(
        &mut commands,
        "user::Fast",
        Rc::new(|_, _| Task::ready(Ok(json!({"kind": "fast"})))),
    );
    cx.update(|cx| cx.set_global(commands));
    install_host_access(cx);

    start_host_command(cx, slow.request, "user::Slow");
    start_host_command(cx, fast.request, "user::Fast");
    cx.run_until_parked();

    assert!(slow_started.load(Ordering::Acquire));
    assert_eq!(
        fast_callback
            .recv_timeout(Duration::from_secs(1))
            .expect("fast callback answers while slow command is pending")
            .expect("fast callback succeeds"),
        json!({"value": {"kind": "fast"}})
    );
    assert!(matches!(
        slow_callback.try_recv(),
        Err(std::sync::mpsc::TryRecvError::Empty)
    ));

    release_slow.send(()).expect("release slow command");
    cx.run_until_parked();
    assert_eq!(
        slow_callback
            .recv_timeout(Duration::from_secs(1))
            .expect("slow callback answers after its command finishes")
            .expect("slow callback succeeds"),
        json!({"value": {"kind": "slow"}})
    );

    drop((slow.worker, fast.worker));
    fs::remove_dir_all(slow.config_dir).expect("remove slow config directory");
    fs::remove_dir_all(fast.config_dir).expect("remove fast config directory");
}

#[gpui::test]
fn a_budget_expiry_drops_the_pending_command_task(cx: &mut TestAppContext) {
    let invocation = script_worker_for_command("user::Pending", true);
    assert!(invocation.callback.is_none());
    let cancel = Arc::clone(&invocation.request.cancel);
    let result_waiter_dropped = Arc::new(AtomicBool::new(false));
    let result_waiter_dropped_handler = Arc::clone(&result_waiter_dropped);
    let result_waiter_started = Arc::new(AtomicBool::new(false));
    let result_waiter_started_handler = Arc::clone(&result_waiter_started);
    let owner_work_started = Arc::new(AtomicBool::new(false));
    let owner_work_started_handler = Arc::clone(&owner_work_started);
    let owner_work_completed = Arc::new(AtomicBool::new(false));
    let owner_work_completed_handler = Arc::clone(&owner_work_completed);
    let (release_owner_work, wait_for_owner_work) = tokio::sync::oneshot::channel::<()>();
    let wait_for_owner_work = std::cell::RefCell::new(Some(wait_for_owner_work));
    let release_owner_work = std::cell::RefCell::new(Some(release_owner_work));
    let mut commands = Commands::default();
    register_command(
        &mut commands,
        "user::Pending",
        Rc::new(move |_, cx| {
            let wait = wait_for_owner_work
                .borrow_mut()
                .take()
                .expect("pending command runs once");
            let (complete, result) = tokio::sync::oneshot::channel::<Result<Value, CommandError>>();
            let owner_work_started = Arc::clone(&owner_work_started_handler);
            let owner_work_completed = Arc::clone(&owner_work_completed_handler);
            cx.spawn(async move |_| {
                owner_work_started.store(true, Ordering::Release);
                let _ = wait.await;
                owner_work_completed.store(true, Ordering::Release);
                let _ = complete.send(Ok(Value::Null));
            })
            .detach();
            let result_waiter_dropped = Arc::clone(&result_waiter_dropped_handler);
            let result_waiter_started = Arc::clone(&result_waiter_started_handler);
            let signal = DropSignal(result_waiter_dropped);
            cx.spawn(async move |_| {
                let _signal = signal;
                result_waiter_started.store(true, Ordering::Release);
                result
                    .await
                    .unwrap_or_else(|_| Err(CommandError::cancelled()))
            })
        }),
    );
    cx.update(|cx| cx.set_global(commands));
    install_host_access(cx);
    start_host_command(cx, invocation.request, "user::Pending");
    cx.run_until_parked();

    let waiter_deadline = Instant::now() + Duration::from_secs(2);
    while !result_waiter_started.load(Ordering::Acquire) {
        assert!(Instant::now() < waiter_deadline, "result waiter starts");
        cx.executor().advance_clock(Duration::from_millis(10));
        cx.run_until_parked();
        thread::sleep(Duration::from_millis(5));
    }

    let deadline = Instant::now() + Duration::from_secs(7);
    while !cancel.load(Ordering::Acquire) {
        assert!(Instant::now() < deadline, "event callback budget expires");
        cx.executor().advance_clock(Duration::from_millis(10));
        cx.run_until_parked();
        thread::sleep(Duration::from_millis(10));
    }
    let drop_deadline = Instant::now() + Duration::from_secs(2);
    while !result_waiter_dropped.load(Ordering::Acquire) {
        assert!(
            Instant::now() < drop_deadline,
            "command result waiter is dropped"
        );
        cx.executor().advance_clock(Duration::from_millis(10));
        cx.run_until_parked();
        thread::sleep(Duration::from_millis(10));
    }
    assert!(owner_work_started.load(Ordering::Acquire));
    assert!(result_waiter_dropped.load(Ordering::Acquire));
    assert!(!owner_work_completed.load(Ordering::Acquire));
    release_owner_work
        .borrow_mut()
        .take()
        .expect("owner work release")
        .send(())
        .expect("release owner work");
    cx.executor().advance_clock(Duration::from_millis(10));
    cx.run_until_parked();
    assert!(owner_work_completed.load(Ordering::Acquire));

    drop(invocation.worker);
    fs::remove_dir_all(invocation.config_dir).expect("remove config directory");
}

#[derive(Default)]
struct RecordingSink {
    errors: std::cell::RefCell<Vec<(PathBuf, String)>>,
}

impl crate::ScriptSink for Rc<RecordingSink> {
    fn apply(
        &self,
        _cx: &mut App,
        _settings: labonair_settings_content::SettingsContent,
        _setting_lines: std::collections::BTreeMap<String, usize>,
        _bindings: Vec<Value>,
    ) {
    }

    fn notify_error(&self, _cx: &mut App, path: &std::path::Path, message: String) {
        self.errors.borrow_mut().push((path.to_owned(), message));
    }

    fn watch(
        &self,
        _cx: &App,
        _config_dir: &std::path::Path,
        _entry: &std::path::Path,
        _on_change: Rc<dyn Fn(&mut App)>,
    ) {
    }
}

#[gpui::test]
fn install_registers_guidance_and_reports_the_startup_error_through_the_sink(
    cx: &mut TestAppContext,
) {
    let sink = Rc::new(RecordingSink::default());
    let entry = PathBuf::from("/tmp/labonair-missing/init.lua");
    let runtime = crate::ScriptRuntime {
        worker: None,
        entry: entry.clone(),
        config_dir: PathBuf::from("/tmp/labonair-missing"),
        initial_error: Some("could not read init.lua".into()),
    };
    cx.update(|cx| {
        crate::install(
            cx,
            Some(runtime),
            labonair_automation_core::EventHub::default(),
            Rc::new(sink.clone()),
        );
        crate::report_initial_error(cx);
        let commands = cx.global::<Commands>();
        assert!(commands
            .descriptor_by_name("ext_labonair::OpenInitLua")
            .is_some());
    });
    assert_eq!(
        *sink.errors.borrow(),
        vec![(entry, "could not read init.lua".to_owned())]
    );
}
