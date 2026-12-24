// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The app-side services over a real client, plus the prompt and forward
//! behaviour they rely on.

use super::*;

use labonair_ssh::SshHostedAccess;
use labonair_terminal_host::client::HostClient;
use labonair_terminal_host::proxy::{DaemonAccess, DaemonServices, ProxyContext};

/// Collects what a connect call's output sink receives.
#[derive(Default)]
struct Collect(Mutex<String>);

impl labonair_ssh::SshEventSink for Collect {
    fn send(&self, event: SshSessionEvent) -> Result<(), String> {
        let SshSessionEvent::Output { data } = event;
        self.0.lock().unwrap().push_str(&data);
        Ok(())
    }
}

fn snapshot_for(host: &str) -> SshHostSnapshot {
    SshHostSnapshot {
        hosts: vec![HostRecord {
            id: host.into(),
            host_address: "127.0.0.1".into(),
            port: 1,
            username: "me".into(),
            auth_method: "password".into(),
            ..Default::default()
        }],
        secrets: vec![SecretEntry {
            service: labonair_secrets::HOST_SERVICE.into(),
            account: host.into(),
            value: "hunter2-secret".into(),
        }],
        ..Default::default()
    }
}

fn test_context(bus: EventBus) -> ProxyContext {
    ProxyContext {
        bus,
        hosts: Arc::new(|id, _route| Ok(snapshot_for(id))),
        transfer_config: Arc::new(|| TransferConfig {
            max_concurrent: 3,
            chunk_size: 4096,
            default_conflict_resolution: "ask".into(),
            on_folder_file_error: "ask".into(),
        }),
        connected: Arc::new(|_| {}),
    }
}

fn access(
    client: HostClient,
    connect: impl Fn(bool) -> Result<(), String> + Send + Sync + 'static,
) -> DaemonAccess {
    let handle = client.clone();
    DaemonAccess {
        handle: Arc::new(move || handle.clone()),
        connect: Arc::new(move |start| connect(start).map(|()| client.clone())),
        scrollback_lines: Arc::new(|| 1_000),
    }
}

fn client_of(host: &Harness) -> HostClient {
    HostClient::new(host.dir.clone(), Hello::current("proxy-test", None))
}

/// A proxy on its own client connection to `host`, with a fresh app bus.
async fn proxy(host: &Harness) -> (DaemonServices, EventBus) {
    let client = client_of(host);
    let c = client.clone();
    tokio::task::spawn_blocking(move || c.reconnect())
        .await
        .unwrap()
        .expect("client connects");
    let bus = EventBus::new();
    let services = DaemonServices::new(access(client, |_| Ok(())), test_context(bus.clone()));
    let s = services.clone();
    tokio::task::spawn_blocking(move || s.attach_running_daemon())
        .await
        .unwrap();
    (services, bus)
}

fn request(tab: &str, host: &str) -> SshConnectRequest {
    SshConnectRequest {
        session_id: SshSessionId::new(tab),
        host_id: host.into(),
        passphrase: None,
        password: None,
        initial_cols: Some(80),
        initial_rows: Some(24),
        blocks: false,
        connect_timeout_secs: None,
        keepalive_interval_secs: None,
        keepalive_max_failures: None,
        route_override: None,
        auth_sock: None,
    }
}

async fn bus_event(
    rx: &mut tokio::sync::broadcast::Receiver<labonair_events::RawEvent>,
    name: &str,
) -> serde_json::Value {
    timeout(WAIT, async {
        loop {
            let event = rx.recv().await.expect("bus open");
            if event.name == name {
                return event.payload;
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("no {name} event"))
}

async fn bus_actionable_decision(
    rx: &mut tokio::sync::broadcast::Receiver<labonair_events::RawEvent>,
    name: &str,
) -> serde_json::Value {
    timeout(WAIT, async {
        loop {
            let event = rx.recv().await.expect("bus open");
            if event.name == name && event.payload["actionable"] == true {
                return event.payload;
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("no actionable {name} event"))
}

async fn eventually_text(sink: &Collect, needle: &str) {
    let result = timeout(WAIT, async {
        while !sink.0.lock().unwrap().contains(needle) {
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    assert!(result.is_ok(), "{needle:?} never arrived");
}

#[tokio::test(flavor = "multi_thread")]
async fn proxy_connects_through_the_trust_prompt_streams_output_and_disconnects() {
    let fake = Fake::new();
    let host = Harness::start(Some(fake.services())).await;
    let (daemon, bus) = proxy(&host).await;
    let mut events = bus.subscribe();
    let sink = Arc::new(Collect::default());

    let connect = {
        let (daemon, sink) = (daemon.clone(), sink.clone());
        tokio::spawn(async move { daemon.connect(request("tab-1", "prompt-host"), sink).await })
    };
    let warning = bus_event(&mut events, "known_hosts_warning").await;
    assert_eq!(warning["session_id"], "tab-1");
    assert_eq!(
        daemon
            .calculate_size(SshSessionId::new("tab-1"), "/x".into())
            .await
            .unwrap(),
        "size of /x"
    );
    daemon
        .trust_host(SshSessionId::new("tab-1"), None, true)
        .await
        .unwrap();
    connect.await.unwrap().expect("connect");

    assert_eq!(
        fake.installed.lock().unwrap()[0].secrets[0].value,
        "hunter2-secret"
    );
    assert_eq!(
        fake.settings
            .max_concurrent
            .load(std::sync::atomic::Ordering::SeqCst),
        3
    );
    assert_eq!(
        bus_event(&mut events, "session_established").await["session_id"],
        "tab-1"
    );
    assert!(daemon.owns("tab-1"));

    eventually_text(&sink, "ready").await;
    daemon
        .write(SshSessionId::new("tab-1"), "abc".into())
        .await
        .unwrap();
    eventually_text(&sink, "abc").await;

    daemon.disconnect(SshSessionId::new("tab-1")).await.unwrap();
    assert!(fake
        .disconnects
        .lock()
        .unwrap()
        .contains(&"tab-1".to_string()));
    assert!(!daemon.owns("tab-1"));
    host.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rejected_host_key_fails_the_connect_with_a_typed_error() {
    let fake = Fake::new();
    let host = Harness::start(Some(fake.services())).await;
    let (daemon, bus) = proxy(&host).await;
    let mut events = bus.subscribe();
    let connect = {
        let daemon = daemon.clone();
        tokio::spawn(async move {
            daemon
                .connect(
                    request("tab-1", "prompt-host"),
                    Arc::new(Collect::default()),
                )
                .await
        })
    };
    bus_event(&mut events, "known_hosts_warning").await;
    daemon
        .trust_host(SshSessionId::new("tab-1"), None, false)
        .await
        .unwrap();
    let err = connect.await.unwrap().unwrap_err();
    assert_eq!(
        err,
        LabonairError::HostKeyMismatch("User rejected host".into())
    );
    assert!(!daemon.owns("tab-1"));
    host.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn exec_rpc_carries_binary_stdin_and_output() {
    let fake = Fake::new();
    let host = Harness::start(Some(fake.services())).await;
    let (daemon, _bus) = proxy(&host).await;
    let out = SshHostedAccess::exec(
        &daemon,
        SshSessionId::new("tab-1"),
        "git status".into(),
        Some(vec![0, 159, 146, 150]),
    )
    .await
    .unwrap();
    assert_eq!(
        out.stdout,
        [b"git status|".as_slice(), &[0, 159, 146, 150]].concat()
    );
    assert_eq!(out.stderr, vec![0xff, b'e']);
    assert_eq!(out.exit_code, 3);
    let err = SshHostedAccess::exec(&daemon, SshSessionId::new("gone"), "x".into(), None)
        .await
        .unwrap_err();
    assert!(err.contains("no SSH session"));
    host.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_transfer_keeps_running_while_the_app_is_away_and_its_conflict_is_replayed() {
    let fake = Fake::new();
    let host = Harness::start(Some(fake.services())).await;
    let (daemon, bus) = proxy(&host).await;
    let mut events = bus.subscribe();
    let job = TransferService::enqueue(
        &daemon,
        TransferRequest {
            session_id: "tab-1".into(),
            host_id: "host-1".into(),
            src_path: "/tmp/conflict-file".into(),
            dest_path: "/remote/x".into(),
            direction: TransferDirection::Upload,
        },
    )
    .await
    .unwrap();
    assert_eq!(
        bus_event(&mut events, "file_conflict").await["job_id"],
        job.as_str()
    );

    daemon.client().disconnect();
    sleep(Duration::from_millis(200)).await;
    assert!(fake.resolutions.lock().unwrap().is_empty());

    let (again, bus2) = proxy(&host).await;
    let mut events2 = bus2.subscribe();
    let listed = again.client().rpc(RpcCall::ListTransfers).await.unwrap();
    let RpcValue::Transfers(jobs) = listed else {
        panic!("jobs")
    };
    assert_eq!(jobs[0].job.id, job);
    assert_eq!(jobs[0].job.host_id, "host-1");
    assert!(jobs[0].conflict.is_some());
    TransferService::recover_conflict(&again, job.clone())
        .await
        .unwrap();
    let prompt = bus_actionable_decision(&mut events2, "file_conflict").await;
    TransferService::resolve_prompt(
        &again,
        job.clone(),
        TransferResolution::Skip,
        prompt
            .get("prompt_request_id")
            .and_then(serde_json::Value::as_str)
            .map(|id| TransferPromptId::new(id.to_string())),
    )
    .await
    .unwrap();
    assert_eq!(
        fake.resolutions.lock().unwrap().as_slice(),
        &[(job, TransferResolution::Skip)]
    );
    fake.finish.notify_waiters();
    host.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn routed_services_use_the_host_only_and_fail_when_it_is_unavailable() {
    let remote = Fake::new();
    let host = Harness::start(Some(remote.services())).await;
    let client = client_of(&host);
    let c = client.clone();
    tokio::task::spawn_blocking(move || c.reconnect())
        .await
        .unwrap()
        .expect("client connects");
    let bus = EventBus::new();
    let mut transfer_events = bus.subscribe();

    let daemon_ok = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let ok = daemon_ok.clone();
    let routed = DaemonServices::new(
        access(client.clone(), move |_| {
            if ok.load(Ordering::SeqCst) {
                Ok(())
            } else {
                Err("helper missing".to_string())
            }
        }),
        test_context(bus),
    );

    let sink = Arc::new(Collect::default());
    routed
        .connect(request("tab-det", "host-2"), sink.clone())
        .await
        .unwrap();
    assert!(remote.sinks.lock().unwrap().contains_key("tab-det"));
    eventually_text(&sink, "ready").await;

    routed
        .write(SshSessionId::new("tab-det"), "D".into())
        .await
        .unwrap();
    eventually("daemon write", || {
        remote.writes.lock().unwrap().concat() == "D"
    })
    .await;
    assert!(routed.is_hosted("tab-det") && !routed.is_hosted("tab-unknown"));

    let mut job_request = TransferRequest {
        session_id: "tab-det".into(),
        host_id: "host-1".into(),
        src_path: "/tmp/a".into(),
        dest_path: "/remote/a".into(),
        direction: TransferDirection::Upload,
    };
    job_request.src_path = "/tmp/conflict-a".into();
    let det_job = routed.enqueue(job_request).await.unwrap();
    assert_eq!(det_job.as_str(), "job-1");
    let conflict = bus_actionable_decision(&mut transfer_events, "file_conflict").await;
    let prompt_request_id = conflict
        .get("prompt_request_id")
        .and_then(serde_json::Value::as_str)
        .map(|id| TransferPromptId::new(id.to_string()));
    assert!(prompt_request_id.is_some());
    routed
        .resolve_prompt(det_job.clone(), TransferResolution::Skip, prompt_request_id)
        .await
        .unwrap();
    assert_eq!(
        remote.resolutions.lock().unwrap().as_slice(),
        &[(det_job, TransferResolution::Skip)]
    );

    daemon_ok.store(false, Ordering::SeqCst);
    let error = routed
        .connect(request("tab-fb", "host-3"), Arc::new(Collect::default()))
        .await
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("unavailable") && error.contains("helper missing"),
        "{error}"
    );
    assert!(!remote.sinks.lock().unwrap().contains_key("tab-fb"));

    let none = DaemonServices::new(
        access(client, |_| Err("helper missing".to_string())),
        test_context(EventBus::new()),
    );
    let error = none
        .write(SshSessionId::new("tab-det"), "x".into())
        .await
        .unwrap_err();
    assert!(error.contains("not connected"), "{error}");
    host.shutdown().await;
}

#[tokio::test]
async fn hop_prompt_reaches_the_client_and_answer_reaches_the_service() {
    let fake = Fake::new();
    let host = Harness::start(Some(fake.services())).await;
    let mut ui = host.ui_client().await;
    let req = ui.send_rpc(connect_call("tab-h", "hop-host")).await;
    let prompt = ui.wait_event("hop_prompt").await;
    assert_eq!(prompt["session_id"], "tab-h");

    let answer = labonair_ssh::PromptAnswer::Secret(Some("hunter2".into()));
    let call = RpcCall::SshAnswerPrompt {
        session_id: "tab-h".into(),
        prompt_request_id: labonair_ssh::PromptRequestId::new("req-1"),
        answer: answer.clone(),
    };
    assert!(!format!("{call:?}").contains("hunter2"));
    assert!(!format!(
        "{:?}",
        Message::Rpc {
            req_id: 1,
            call: call.clone()
        }
    )
    .contains("hunter2"));

    let mut intruder = host.client().await;
    assert!(intruder.rpc(call.clone()).await.is_err());
    ui.rpc(call).await.unwrap();
    assert!(matches!(
        ui.reply(req).await,
        Ok(RpcValue::SshConnected { .. })
    ));
    {
        let answers = fake.answers.lock().unwrap();
        assert_eq!(answers.len(), 1);
        assert_eq!(answers[0].0, "tab-h");
        assert_eq!(answers[0].1, "req-1");
        assert_eq!(answers[0].2, answer);
    }
    host.shutdown().await;
}

/// Wait for the next `forward_changed` of `id` and return it.
async fn changed_forward(client: &mut Client, id: &str) -> ForwardInfo {
    loop {
        let payload = client.wait_event("forward_changed").await;
        let info: ForwardInfo = serde_json::from_value(payload).unwrap();
        if info.spec.id.0 == id {
            return info;
        }
    }
}

fn forward_events(client: &Client, name: &str) -> usize {
    client.events.iter().filter(|(n, _)| n == name).count()
}

#[tokio::test]
async fn forwards_are_replayed_then_only_changes_are_pushed_with_daemon_origin() {
    let fake = Fake::new();
    fake.set_forward(forward("f1", "h", ForwardState::Active));
    fake.set_forward(forward("f2", "h", ForwardState::Starting));
    let host = Harness::start(Some(fake.services())).await;

    let mut ui = host.ui_client().await;
    assert_eq!(forward_events(&ui, FORWARD_RESET), 1);
    assert_eq!(forward_events(&ui, FORWARD_CHANGED), 2);
    for (name, payload) in &ui.events {
        if name == FORWARD_CHANGED {
            assert_eq!(payload["origin"], "Daemon");
        }
    }
    ui.events.clear();

    let late = host.ui_client().await;
    assert_eq!(forward_events(&late, FORWARD_CHANGED), 2);

    let mut busy = forward("f1", "h", ForwardState::Active);
    busy.connections = 3;
    fake.set_forward(busy);
    let info = changed_forward(&mut ui, "f1").await;
    assert_eq!(info.connections, 3);
    assert_eq!(info.origin, labonair_ssh::ForwardOrigin::Daemon);
    fake.remove_forward("f2");
    let removed = ui.wait_event(FORWARD_REMOVED).await;
    assert_eq!(removed["id"], "f2");
    assert_eq!(
        forward_events(&ui, FORWARD_CHANGED),
        0,
        "only changes are pushed"
    );

    let host_snapshot = snapshot_for("h");
    let request = labonair_ssh::ForwardOpenRequest {
        spec: forward("f3", "h", ForwardState::Active).spec,
        lifetime: labonair_ssh::ForwardLifetime::Pinned,
    };
    let Ok(RpcValue::Text(id)) = ui
        .rpc(RpcCall::SshForwardOpen {
            request,
            host: host_snapshot.clone(),
        })
        .await
    else {
        panic!("open");
    };
    assert_eq!(id, "f3");
    assert_eq!(fake.installed.lock().unwrap().last(), Some(&host_snapshot));
    let Ok(RpcValue::Forwards(all)) = ui.rpc(RpcCall::SshForwardList).await else {
        panic!("list");
    };
    assert_eq!(all.len(), 2);
    assert!(all
        .iter()
        .all(|f| f.origin == labonair_ssh::ForwardOrigin::Daemon));
    ui.rpc(RpcCall::SshForwardClose {
        id: ForwardId("f3".into()),
    })
    .await
    .unwrap();
    assert_eq!(ui.wait_event(FORWARD_REMOVED).await["id"], "f3");
    ui.rpc(RpcCall::SshForwardAttachHost {
        host_id: "h".into(),
        host: host_snapshot,
    })
    .await
    .unwrap();
    ui.rpc(RpcCall::SshForwardDetachHost {
        host_id: "h".into(),
    })
    .await
    .unwrap();
    assert!(fake
        .fwd_calls
        .lock()
        .unwrap()
        .ends_with(&["attach:h".to_string(), "detach:h".to_string()]));

    host.shutdown().await;
}

#[tokio::test]
async fn a_running_forward_keeps_the_daemon_alive_until_it_stops() {
    let fake = Fake::new();
    fake.set_forward(forward(
        "f1",
        "h",
        ForwardState::Reconnecting { attempt: 1 },
    ));
    let mut host = Harness::start_with(Some(fake.services()), |cfg| {
        cfg.idle_timeout = Duration::from_millis(200);
    })
    .await;
    sleep(Duration::from_millis(900)).await;
    assert!(!host.task.is_finished(), "a live forward is busy");

    fake.set_forward(forward("f1", "h", ForwardState::Stopped));
    let reason = timeout(WAIT, &mut host.task)
        .await
        .expect("idle exit")
        .unwrap();
    assert_eq!(reason, ExitReason::Idle);
}

#[tokio::test(flavor = "multi_thread")]
async fn routed_forwards_go_to_the_host() {
    let remote = Fake::new();
    remote.set_forward(forward("f-daemon", "h", ForwardState::Active));
    let host = Harness::start(Some(remote.services())).await;
    let (daemon, _bus) = proxy(&host).await;
    eventually("replayed forward", || daemon.list().len() == 1).await;
    assert_eq!(daemon.list()[0].origin, labonair_ssh::ForwardOrigin::Daemon);

    let (routed, _bus) = proxy(&host).await;
    eventually("forward replayed again", || routed.list().len() == 1).await;
    let mut revision = routed.revision();

    SshForwardService::close(&routed, ForwardId("f-daemon".into()))
        .await
        .unwrap();
    assert_eq!(
        remote.fwd_calls.lock().unwrap().as_slice(),
        ["close:f-daemon"]
    );
    timeout(WAIT, revision.changed()).await.unwrap().unwrap();
    eventually("daemon forward removed", || routed.list().is_empty()).await;

    let open = |id: &str| labonair_ssh::ForwardOpenRequest {
        spec: forward(id, "h", ForwardState::Active).spec,
        lifetime: labonair_ssh::ForwardLifetime::Pinned,
    };
    routed.attach_host("h".into()).await.unwrap();
    SshForwardService::open(&routed, open("n-daemon"))
        .await
        .unwrap();
    routed.detach_host("h".into()).await.unwrap();
    let remote_calls = remote.fwd_calls.lock().unwrap().clone();
    assert!(remote_calls.contains(&"open:n-daemon".to_string()));
    assert_eq!(remote_calls.last().map(String::as_str), Some("detach:h"));
    host.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn reconnect_policy_is_resent_on_link() {
    let remote = Fake::new();
    let host = Harness::start(Some(remote.services())).await;
    let client = client_of(&host);
    let c = client.clone();
    tokio::task::spawn_blocking(move || c.reconnect())
        .await
        .unwrap()
        .expect("client connects");

    let routed = DaemonServices::new(access(client, |_| Ok(())), test_context(EventBus::new()));
    SshForwardService::set_reconnect_policy(&routed, false);
    sleep(Duration::from_millis(200)).await;
    assert!(remote.policies.lock().unwrap().is_empty());

    let r = routed.clone();
    tokio::task::spawn_blocking(move || r.attach_running_daemon())
        .await
        .unwrap();
    eventually("policy on link", || {
        remote.policies.lock().unwrap().as_slice() == [false]
    })
    .await;

    SshForwardService::set_reconnect_policy(&routed, true);
    eventually("policy on change", || {
        remote.policies.lock().unwrap().as_slice() == [false, true]
    })
    .await;
    host.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn routed_sftp_operations_reach_the_host_with_their_arguments() {
    let remote = Fake::new();
    let host = Harness::start(Some(remote.services())).await;
    let (daemon, _bus) = proxy(&host).await;
    let routed = daemon;

    let handle = SftpSessionService::open(&routed, SshSessionId::new("t"))
        .await
        .unwrap();
    let entries = routed.read_dir(handle.clone(), "/d".into()).await.unwrap();
    assert_eq!(entries[0].path, "/d/f");
    assert_eq!(
        routed
            .read_dir(handle.clone(), "/missing".into())
            .await
            .unwrap_err(),
        LabonairError::NotFound("no such directory".into())
    );
    routed
        .rename(handle.clone(), "/a".into(), "/b".into())
        .await
        .unwrap();
    routed
        .delete(handle.clone(), vec!["/a".into()])
        .await
        .unwrap();
    routed
        .mkdir(handle.clone(), "/m".into(), true)
        .await
        .unwrap();
    routed
        .create_file(handle.clone(), "/n".into())
        .await
        .unwrap();
    routed
        .chmod(handle.clone(), "/n".into(), 0o640)
        .await
        .unwrap();
    SftpSessionService::close(&routed, handle).await.unwrap();
    assert_eq!(
        remote.sftp_calls.lock().unwrap().as_slice(),
        [
            "open:t",
            "rename:t:/a:/b",
            r#"delete:t:["/a"]"#,
            "mkdir:t:/m:true",
            "create_file:t:/n",
            "chmod:t:/n:416",
            "close:t",
        ]
    );
    host.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn without_a_host_only_new_work_tries_to_start_one() {
    let starts = Arc::new(Mutex::new(Vec::<bool>::new()));
    let seen = Arc::clone(&starts);
    let client = HostClient::new(
        std::env::temp_dir().join("labonair-no-host"),
        Hello::current("proxy-test", None),
    );
    let routed = DaemonServices::new(
        access(client, move |start| {
            seen.lock().unwrap().push(start);
            Err("helper missing".to_string())
        }),
        test_context(EventBus::new()),
    );
    let gone = "The background session host is not connected.";
    let typed = LabonairError::NotConnected(gone.into());
    let handle = SftpSessionHandle::from_ssh_session(SshSessionId::new("t"));

    let open = SftpSessionService::open(&routed, SshSessionId::new("t")).await;
    assert_eq!(open.unwrap_err(), typed);
    let list = routed.read_dir(handle.clone(), "/".into()).await;
    assert_eq!(list.unwrap_err(), typed);
    let close = SftpSessionService::close(&routed, handle).await;
    assert_eq!(close.unwrap_err(), gone);
    assert_eq!(routed.cancel("job".into()).await.unwrap_err(), gone);
    let close = SshForwardService::close(&routed, ForwardId("f".into())).await;
    assert_eq!(close.unwrap_err(), gone);
    routed.detach_host("h".into()).await.unwrap();
    assert!(routed.list().is_empty());
    assert!(!routed.is_hosted("t"));
    assert!(starts.lock().unwrap().is_empty());

    let attach = routed.attach_host("h".into()).await.unwrap_err();
    assert_eq!(
        attach,
        "The background session host is unavailable: helper missing"
    );
    let r = routed.clone();
    tokio::task::spawn_blocking(move || r.attach_running_daemon())
        .await
        .unwrap();
    assert_eq!(starts.lock().unwrap().as_slice(), [true, false]);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_oversized_or_overflowing_connect_grid_is_rejected_before_any_session_exists() {
    use labonair_terminal_host::limits::{MAX_GRID_COLS, MAX_GRID_ROWS};
    let fake = Fake::new();
    let host = Harness::start(Some(fake.services())).await;
    let (daemon, _bus) = proxy(&host).await;
    let oversized = [
        (u32::MAX, 24),
        (80, u32::MAX),
        (u32::from(MAX_GRID_COLS) + 1, 24),
        (80, u32::from(MAX_GRID_ROWS) + 1),
    ];
    for (cols, rows) in oversized {
        let mut req = request("tab-1", "prompt-host");
        req.initial_cols = Some(cols);
        req.initial_rows = Some(rows);
        let result = daemon.connect(req, Arc::new(Collect::default())).await;
        assert!(result.is_err(), "connect {cols}x{rows}: {result:?}");
        assert!(!daemon.owns("tab-1"));
    }
    host.shutdown().await;
}
