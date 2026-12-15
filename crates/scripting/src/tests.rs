use super::*;

fn temp_config() -> PathBuf {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let sequence = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("labonair-lua-{}-{sequence}", std::process::id()));
    std::fs::create_dir_all(path.join("lua")).expect("create temp config");
    path.canonicalize().expect("resolve temp config")
}

#[test]
fn loads_typed_contributions_and_keeps_failed_reload_transactional() {
    let root = temp_config();
    let worker = ScriptWorker::spawn(root.clone()).expect("start worker");
    drop(worker.clone());
    let first = worker
        .reload(
            "lab.set('terminal.terminalFontSize', 15); lab.bind('ctrl-b c', 'tab::NewTerminal')"
                .into(),
        )
        .expect("queue load")
        .recv_timeout(Duration::from_secs(5))
        .expect("load result")
        .expect("successful load");
    assert_eq!(
        first.settings["terminal.terminalFontSize"],
        serde_json::json!(15)
    );
    assert_eq!(first.bindings.len(), 1);
    let content = first
        .settings_content()
        .expect("typed settings contribution");
    assert_eq!(content.terminal.terminal_font_size, Some(15));
    let failure = worker
        .reload("lab.set('general.restoreWindowState', false); error('broken reload')".into())
        .expect("queue reload")
        .recv_timeout(Duration::from_secs(5))
        .expect("reload result");
    assert!(failure.is_err());
    assert_eq!(worker.snapshot().expect("snapshot after failure"), first);
    let invalid_settings = worker
        .reload("lab.set('terminal.terminalFontSize', 'large')".into())
        .expect("queue invalid settings")
        .recv_timeout(Duration::from_secs(5))
        .expect("invalid setting is skipped");
    let invalid_settings = invalid_settings.expect("load continues after invalid setting");
    assert_eq!(
        invalid_settings
            .settings_content()
            .expect("typed setting is skipped")
            .terminal
            .terminal_font_size,
        None
    );
    std::fs::remove_dir_all(root).expect("remove temp config");
}

#[test]
fn staged_setting_get_and_script_unbind_are_available() {
    let root = temp_config();
    let contribution = evaluate(
            &root,
            "assert(type(lab.version) == 'string'); assert(type(lab.platform) == 'string'); assert(lab.has('settings')); assert(not lab.has('statusbar')); local encoded = lab.json.encode({answer = 42}, {indent = true}); assert(string.find(encoded, '\\n') ~= nil); local value = lab.json.decode(encoded); assert(value.answer == 42); lab.set('terminal.terminalFontSize', 15); assert(lab.get('terminal.terminalFontSize') == 15); assert(lab.get('terminal.unknown') == nil); lab.unbind('ctrl-d')",
        )
        .expect("evaluate API calls");
    assert_eq!(contribution.settings["terminal.terminalFontSize"], 15);
    assert_eq!(contribution.setting_lines["terminal.terminalFontSize"], 1);
    assert_eq!(
        contribution.bindings,
        vec![serde_json::json!({"key":"ctrl-d","command":null,"line":1})]
    );
    std::fs::remove_dir_all(root).expect("remove config dir");
}

#[test]
fn action_callbacks_stay_in_the_worker_and_return_json_results() {
    let root = temp_config();
    let worker = ScriptWorker::spawn(root.clone()).expect("worker");
    let contribution = worker
            .reload(
                "lab.action{name='user::Answer', title='Answer', run=function(ctx, args) return {answer=args.value + 1} end}".into(),
            )
            .expect("queue load")
            .recv_timeout(Duration::from_secs(5))
            .expect("load response")
            .expect("load succeeds");
    let action = contribution.actions.first().expect("action metadata");
    assert_eq!(action.name, "user::Answer");
    let result = worker
        .invoke(action.callback_id.clone(), serde_json::json!({"value": 41}))
        .expect("queue callback")
        .recv_timeout(Duration::from_secs(5))
        .expect("callback response")
        .expect("callback succeeds");
    assert_eq!(result, serde_json::json!({"answer": 42}));
    drop(worker);
    std::fs::remove_dir_all(root).expect("remove config dir");
}

#[test]
fn lab_invoke_uses_a_bounded_host_request_and_returns_its_result() {
    let root = temp_config();
    let worker = ScriptWorker::spawn(root.clone()).expect("worker");
    let contribution = worker
            .reload(
                "lab.action{name='user::Call', run=function() local value, err = lab.invoke('tab::NewTerminal', {label='build'}, {pane='pane:1234'}); return {value=value, error=err} end}".into(),
            )
            .expect("queue load")
            .recv_timeout(Duration::from_secs(5))
            .expect("load response")
            .expect("load succeeds");
    assert!(!worker.snapshot().expect("snapshot").actions.is_empty());
    let callback = worker
        .invoke(contribution.actions[0].callback_id.clone(), JsonValue::Null)
        .expect("queue callback");
    let deadline = Instant::now() + Duration::from_secs(2);
    let request = loop {
        if let Some(request) = worker.try_recv_host_request().expect("host receiver") {
            break request;
        }
        assert!(Instant::now() < deadline, "host request was not published");
        std::thread::sleep(Duration::from_millis(2));
    };
    assert_eq!(request.method, "command.invoke");
    assert_eq!(request.origin, "lua");
    assert_eq!(
        request.params,
        serde_json::json!({
            "command": "tab::NewTerminal",
            "args": {"label": "build"},
            "target": {"pane": "pane:1234"}
        })
    );
    assert!(request.try_begin());
    request.respond(Ok(serde_json::json!({"created": true})));
    let result = callback
        .recv_timeout(Duration::from_secs(2))
        .expect("callback response")
        .expect("callback succeeds");
    assert_eq!(result, serde_json::json!({"value": {"created": true}}));
    drop(worker);
    std::fs::remove_dir_all(root).expect("remove config dir");
}

#[test]
fn script_notifications_dispatch_through_the_notifications_command_owner() {
    let root = temp_config();
    let worker = ScriptWorker::spawn(root.clone()).expect("worker");
    let contribution = worker
            .reload(
                "lab.action{name='user::Notify', run=function() local result, err = lab.notify{title='Done', body='Complete', level='info'}; return {result=result, error=err} end}".into(),
            )
            .expect("queue load")
            .recv_timeout(Duration::from_secs(5))
            .expect("load response")
            .expect("load succeeds");
    let callback = worker
        .invoke(contribution.actions[0].callback_id.clone(), JsonValue::Null)
        .expect("queue action");
    let deadline = Instant::now() + Duration::from_secs(2);
    let request = loop {
        if let Some(request) = worker.try_recv_host_request().expect("host receiver") {
            break request;
        }
        assert!(Instant::now() < deadline, "notification request");
        std::thread::sleep(Duration::from_millis(2));
    };
    assert_eq!(
        request.params,
        serde_json::json!({
            "command":"notification::Push",
            "args":{"title":"Done","body":"Complete","level":"info"},
            "target":{}
        })
    );
    assert!(request.try_begin());
    request.respond(Ok(serde_json::json!({"shown":true})));
    let result = callback
        .recv_timeout(Duration::from_secs(2))
        .expect("action response")
        .expect("action succeeds");
    assert_eq!(result, serde_json::json!({"result":{"shown":true}}));
    drop(worker);
    std::fs::remove_dir_all(root).expect("remove config dir");
}

#[test]
fn pane_handles_use_public_ids_and_owner_routed_commands() {
    let root = temp_config();
    let worker = ScriptWorker::spawn(root.clone()).expect("worker");
    let contribution = worker
            .reload(
                "lab.action{name='user::Pane', run=function() local pane, err = lab.pane.current(); if not pane then return {error=err} end; local result, send_err = pane:send('echo ready'); return {id=pane.id, sent=result, error=send_err} end}".into(),
            )
            .expect("queue load")
            .recv_timeout(Duration::from_secs(5))
            .expect("load response")
            .expect("load succeeds");
    let callback = worker
        .invoke(contribution.actions[0].callback_id.clone(), JsonValue::Null)
        .expect("queue action");
    let deadline = Instant::now() + Duration::from_secs(2);
    let list_request = loop {
        if let Some(request) = worker.try_recv_host_request().expect("host receiver") {
            break request;
        }
        assert!(Instant::now() < deadline, "workspace list request");
        std::thread::sleep(Duration::from_millis(2));
    };
    assert_eq!(list_request.method, "workspace.list");
    assert_eq!(list_request.params, serde_json::json!({"kind":"pane"}));
    assert!(list_request.try_begin());
    list_request.respond(Ok(serde_json::json!([
        {"id":"pane:1234","focused":true,"kind":"local"}
    ])));

    let command_request = loop {
        if let Some(request) = worker.try_recv_host_request().expect("host receiver") {
            break request;
        }
        std::thread::sleep(Duration::from_millis(2));
    };
    assert_eq!(command_request.method, "command.invoke");
    assert_eq!(
        command_request.params,
        serde_json::json!({
            "command":"pane::SendText",
            "args":{"text":"echo ready"},
            "target":{"pane":"pane:1234"}
        })
    );
    assert!(command_request.try_begin());
    command_request.respond(Ok(serde_json::json!({"sent":true})));
    let result = callback
        .recv_timeout(Duration::from_secs(2))
        .expect("action response")
        .expect("action succeeds");
    assert_eq!(
        result,
        serde_json::json!({"id":"pane:1234","sent":{"sent":true}})
    );
    drop(worker);
    std::fs::remove_dir_all(root).expect("remove config dir");
}

#[test]
fn tab_handles_route_rename_with_stable_public_target() {
    let root = temp_config();
    let worker = ScriptWorker::spawn(root.clone()).expect("worker");
    let contribution = worker
            .reload(
                "lab.action{name='user::Tab', run=function() local tabs, err = lab.tab.list(); if not tabs then return {error=err} end; local result, rename_err = tabs[1]:rename('Build'); return {id=tabs[1].id, renamed=result, error=rename_err} end}".into(),
            )
            .expect("queue load")
            .recv_timeout(Duration::from_secs(5))
            .expect("load response")
            .expect("load succeeds");
    let callback = worker
        .invoke(contribution.actions[0].callback_id.clone(), JsonValue::Null)
        .expect("queue action");
    let deadline = Instant::now() + Duration::from_secs(2);
    let list_request = loop {
        if let Some(request) = worker.try_recv_host_request().expect("host receiver") {
            break request;
        }
        assert!(Instant::now() < deadline, "tab list request");
        std::thread::sleep(Duration::from_millis(2));
    };
    assert_eq!(list_request.method, "workspace.list");
    assert!(list_request.try_begin());
    list_request.respond(Ok(serde_json::json!([
        {"id":"tab:5678","active":true,"label":"Terminal"}
    ])));
    let deadline = Instant::now() + Duration::from_secs(2);
    let rename_request = loop {
        if let Some(request) = worker.try_recv_host_request().expect("host receiver") {
            break request;
        }
        assert!(Instant::now() < deadline, "tab rename request");
        std::thread::sleep(Duration::from_millis(2));
    };
    assert_eq!(
        rename_request.params,
        serde_json::json!({
            "command":"tab::Rename",
            "args":{"label":"Build"},
            "target":{"tab":"tab:5678"}
        })
    );
    assert!(rename_request.try_begin());
    rename_request.respond(Ok(serde_json::json!({"renamed":true})));
    let result = callback
        .recv_timeout(Duration::from_secs(2))
        .expect("action response")
        .expect("action succeeds");
    assert_eq!(
        result,
        serde_json::json!({"id":"tab:5678","renamed":{"renamed":true}})
    );
    drop(worker);
    std::fs::remove_dir_all(root).expect("remove config dir");
}

#[test]
fn lab_invoke_cancels_a_host_request_when_the_callback_budget_expires() {
    let root = temp_config();
    let (host_sender, host_receiver) = mpsc::sync_channel(HOST_CALL_QUEUE_CAPACITY);
    let EvaluatedScript {
            contribution,
            lua,
            active_callbacks,
            host_deadline,
        } = evaluate_runtime(
            &root,
            "lab.action{name='user::Call', run=function() local value, err = lab.invoke('tab::NewTerminal', {}); return {value=value, error=err} end}",
            &host_sender,
        )
        .expect("load action");
    let action_id = contribution.actions[0].callback_id.clone();
    let (failure_tx, _failure_rx) = mpsc::sync_channel(4);
    let mut active = ActiveScript {
        lua,
        contribution,
        active_callbacks,
        due_timers: Vec::new(),
        disabled_callbacks: Default::default(),
        callback_failures: Default::default(),
        host_deadline,
        callback_failures_tx: failure_tx,
    };
    let result = invoke_callback(
        &mut active,
        &action_id,
        &JsonValue::Null,
        &JsonValue::Null,
        Duration::from_millis(100),
    )
    .expect("host timeout is returned to Lua");
    assert_eq!(
        result,
        serde_json::json!({"error": "script host call timed out"})
    );
    let request = host_receiver
        .try_recv()
        .expect("request was queued before timeout");
    assert!(request.is_cancelled());
    assert!(request.cancel.load(Ordering::Acquire));
    assert!(!request.try_begin());
    request.respond(Ok(serde_json::json!({"late": true})));
    std::fs::remove_dir_all(root).expect("remove config dir");
}

#[test]
fn a_result_over_64_kib_is_failed() {
    let root = temp_config();
    let worker = ScriptWorker::spawn(root.clone()).expect("worker");
    let contribution = worker
            .reload(
                "lab.action{name='user::Call', run=function() local value, err = lab.invoke('tab::NewTerminal', {}); return {value=value, error=err} end}".into(),
            )
            .expect("queue load")
            .recv_timeout(Duration::from_secs(5))
            .expect("load response")
            .expect("load succeeds");
    let callback = worker
        .invoke(contribution.actions[0].callback_id.clone(), JsonValue::Null)
        .expect("queue action");
    let deadline = Instant::now() + Duration::from_secs(2);
    let request = loop {
        if let Some(request) = worker.try_recv_host_request().expect("host receiver") {
            break request;
        }
        assert!(Instant::now() < deadline, "command request");
        std::thread::sleep(Duration::from_millis(2));
    };
    assert!(request.try_begin());
    request.respond(Ok(JsonValue::String("x".repeat(HOST_CALL_MAX_BYTES))));
    assert_eq!(
        callback
            .recv_timeout(Duration::from_secs(2))
            .expect("callback response")
            .expect("callback succeeds"),
        serde_json::json!({"error":"result exceeds 65536 bytes"})
    );
    drop(worker);
    std::fs::remove_dir_all(root).expect("remove config dir");
}

#[test]
fn lab_exec_uses_argv_and_cancels_the_running_host_request_on_budget_timeout() {
    let root = temp_config();
    let (host_sender, host_receiver) = mpsc::sync_channel(HOST_CALL_QUEUE_CAPACITY);
    let EvaluatedScript {
            contribution,
            lua,
            active_callbacks,
            host_deadline,
        } = evaluate_runtime(
            &root,
            "lab.action{name='user::Exec', run=function() local result, err = lab.exec({'git', 'status', '--short'}, {cwd='/tmp', timeout=2}); return {result=result, error=err} end}",
            &host_sender,
        )
        .expect("load action");
    let callback_id = contribution.actions[0].callback_id.clone();
    let (failure_tx, _failure_rx) = mpsc::sync_channel(4);
    let mut active = ActiveScript {
        lua,
        contribution,
        active_callbacks,
        due_timers: Vec::new(),
        disabled_callbacks: Default::default(),
        callback_failures: Default::default(),
        host_deadline,
        callback_failures_tx: failure_tx,
    };
    let (request_sender, request_receiver) = mpsc::sync_channel(1);
    let host_worker = std::thread::spawn(move || {
        let request = host_receiver
            .recv_timeout(Duration::from_secs(2))
            .expect("exec host request");
        assert!(request.try_begin());
        request_sender
            .send(request)
            .expect("return request to test");
    });
    let result = invoke_callback(
        &mut active,
        &callback_id,
        &JsonValue::Null,
        &JsonValue::Null,
        Duration::from_millis(100),
    )
    .expect("callback budget result");
    host_worker.join().expect("host worker");
    let request = request_receiver
        .recv_timeout(Duration::from_secs(2))
        .expect("request retained");
    assert_eq!(request.method, "process.exec");
    assert_eq!(request.origin, "lua");
    assert_eq!(
        request.params,
        serde_json::json!({
            "argv":["git","status","--short"],
            "cwd":"/tmp",
            "timeout_ms":2000
        })
    );
    assert_eq!(result["error"], "script host call timed out");
    assert!(request.is_cancelled());
    drop(request);
    std::fs::remove_dir_all(root).expect("remove config dir");
}

#[test]
fn failed_reload_keeps_the_last_callback_generation() {
    let root = temp_config();
    let worker = ScriptWorker::spawn(root.clone()).expect("worker");
    let initial = worker
        .reload("lab.action{name='user::Stable', run=function() return {generation=1} end}".into())
        .expect("queue load")
        .recv_timeout(Duration::from_secs(5))
        .expect("load response")
        .expect("load succeeds");
    let bad = worker
        .reload("this is not valid lua !!!".into())
        .expect("queue bad reload")
        .recv_timeout(Duration::from_secs(5))
        .expect("reload response");
    assert!(bad.is_err());
    let result = worker
        .invoke(initial.actions[0].callback_id.clone(), JsonValue::Null)
        .expect("queue action")
        .recv_timeout(Duration::from_secs(5))
        .expect("action response")
        .expect("old callback remains callable");
    assert_eq!(result, serde_json::json!({"generation": 1}));
    drop(worker);
    std::fs::remove_dir_all(root).expect("remove config dir");
}

#[test]
fn event_and_timer_callbacks_run_on_the_worker_thread() {
    let root = temp_config();
    let worker = ScriptWorker::spawn(root.clone()).expect("worker");
    let contribution = worker
            .reload(
                "local h = lab.on('terminal.bell', function(ctx, ev) hits = ev.data.value end); h:cancel(); lab.after(0.15, function() hits = (hits or 0) + 1 end); lab.action{name='user::ReadHits', run=function() return {hits=hits} end}".into(),
            )
            .expect("queue load")
            .recv_timeout(Duration::from_secs(5))
            .expect("load response")
            .expect("load succeeds");
    let action_id = contribution.actions[0].callback_id.clone();
    worker
        .publish_event("terminal.bell", serde_json::json!({"data":{"value": 10}}))
        .expect("queue event");
    std::thread::sleep(Duration::from_millis(250));
    let result = worker
        .invoke(action_id, JsonValue::Null)
        .expect("queue action")
        .recv_timeout(Duration::from_secs(5))
        .expect("action response")
        .expect("action succeeds");
    assert_eq!(result, serde_json::json!({"hits": 1}));
    drop(worker);
    std::fs::remove_dir_all(root).expect("remove config dir");
}

#[test]
fn event_and_timer_contributions_keep_only_serializable_metadata() {
    let root = temp_config();
    let contribution = evaluate(
            &root,
            "lab.on('terminal.bell', function(ctx, ev) end); lab.after(0.1, function() end); lab.every(1, function() end)",
        )
        .expect("evaluate callback declarations");
    assert_eq!(contribution.events[0].name, "terminal.bell");
    assert_eq!(contribution.timers.len(), 2);
    assert!(!contribution.timers[0].repeat);
    assert!(contribution.timers[1].repeat);
    std::fs::remove_dir_all(root).expect("remove config dir");
}

#[test]
fn unknown_events_and_invalid_timer_intervals_are_rejected() {
    let root = temp_config();
    assert!(evaluate(&root, "lab.on('future.event', function() end)").is_err());
    assert!(evaluate(&root, "lab.after(0, function() end)").is_err());
    std::fs::remove_dir_all(root).expect("remove config dir");
}

#[test]
fn bounded_filesystem_api_reads_writes_and_lists_explicit_paths() {
    let root = temp_config();
    let file = root.join("script-data.txt");
    let source = format!(
            "lab.fs.write('{}', 'hello'); assert(lab.fs.exists('{}')); assert(lab.fs.read('{}') == 'hello'); local entries = lab.fs.list('{}'); assert(#entries >= 2)",
            file.display(), file.display(), file.display(), root.display()
        );
    evaluate(&root, &source).expect("filesystem API succeeds");
    assert_eq!(
        std::fs::read_to_string(&file).expect("read written file"),
        "hello"
    );
    assert!(evaluate(&root, &format!("lab.fs.read('{}')", root.display())).is_err());
    assert!(resolve_script_path("").is_err());
    assert!(resolve_script_path(&"x".repeat(4097)).is_err());
    std::fs::remove_dir_all(root).expect("remove config dir");
}

#[test]
fn callbacks_are_interruptible_and_disabled_after_three_failures() {
    let root = temp_config();
    let EvaluatedScript {
        contribution,
        lua,
        active_callbacks,
        host_deadline,
    } = evaluate_runtime_for_test(
        &root,
        "lab.action{name='user::Fail', run=function() error('failed') end}",
    )
    .expect("load action");
    let action_id = contribution.actions[0].callback_id.clone();
    let (failure_tx, failure_rx) = mpsc::sync_channel(4);
    let mut active = ActiveScript {
        lua,
        contribution,
        active_callbacks,
        due_timers: Vec::new(),
        disabled_callbacks: Default::default(),
        callback_failures: Default::default(),
        host_deadline,
        callback_failures_tx: failure_tx,
    };
    for _ in 0..3 {
        assert!(invoke_callback(
            &mut active,
            &action_id,
            &JsonValue::Null,
            &JsonValue::Null,
            Duration::from_millis(50),
        )
        .is_err());
    }
    assert!(active.disabled_callbacks.contains(&action_id));
    let failure = failure_rx
        .try_recv()
        .expect("third failure is reported once");
    assert_eq!(failure.callback_id, action_id);
    assert!(failure.message.contains("failed"));

    let EvaluatedScript {
        contribution,
        lua,
        active_callbacks,
        host_deadline,
    } = evaluate_runtime_for_test(
        &root,
        "lab.action{name='user::Loop', run=function() while true do end end}",
    )
    .expect("load looping action");
    let loop_id = contribution.actions[0].callback_id.clone();
    let (loop_failure_tx, _loop_failure_rx) = mpsc::sync_channel(4);
    let mut looping = ActiveScript {
        lua,
        contribution,
        active_callbacks,
        due_timers: Vec::new(),
        disabled_callbacks: Default::default(),
        callback_failures: Default::default(),
        host_deadline,
        callback_failures_tx: loop_failure_tx,
    };
    let started = Instant::now();
    assert!(invoke_callback(
        &mut looping,
        &loop_id,
        &JsonValue::Null,
        &JsonValue::Null,
        Duration::from_millis(20),
    )
    .is_err());
    assert!(started.elapsed() < Duration::from_secs(2));
    std::fs::remove_dir_all(root).expect("remove config dir");
}

#[test]
fn invalid_typed_setting_values_are_skipped() {
    let contribution = ScriptContribution {
        settings: BTreeMap::from([(
            "terminal.terminalFontSize".into(),
            serde_json::json!("large"),
        )]),
        setting_lines: BTreeMap::new(),
        bindings: Vec::new(),
        actions: Vec::new(),
        events: Vec::new(),
        timers: Vec::new(),
    };
    assert_eq!(
        contribution
            .settings_content()
            .expect("invalid value is skipped")
            .terminal
            .terminal_font_size,
        None
    );
}

#[test]
fn require_resolves_inside_config_only_and_rejects_parent_escape() {
    let root = temp_config();
    std::fs::write(root.join("lua/helpers.luau"), "return { answer = 42 }").expect("module");
    assert!(resolve_module_path(&root, "helpers").is_ok());
    assert!(resolve_module_path(&root, "../../secret").is_err());
    std::fs::remove_dir_all(root).expect("remove temp config");
}

#[test]
fn infinite_loop_is_interrupted_and_safe_globals_are_absent() {
    let root = temp_config();
    let result = evaluate(&root, "while true do end");
    assert!(result.is_err());
    let result = evaluate(&root, "lab.set('x', os.execute('whoami'))");
    assert!(result.is_err());
    std::fs::remove_dir_all(root).expect("remove temp config");
}
