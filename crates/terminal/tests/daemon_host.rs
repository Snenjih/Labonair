// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Client <-> daemon integration: the real `labonair-host` server on a temp
//! socket (in-process, own runtime thread), driven through `DaemonHost` and the
//! terminal registry exactly as the workspace does. Unix only.
#![cfg(unix)]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "integration test: a panic is the failure signal"
)]

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use labonair_terminal::{
    DaemonHost, HostControl, HostedLink, Link, SessionHandle, SessionOptions, SessionStatus,
    TermDimensions, TerminalColors, TerminalRegistry,
};
use labonair_terminal_host::client::HostClient;
use labonair_terminal_host::protocol::{Hello, SessionStatus as WireStatus};
use labonair_terminal_host::server::{ExitReason, Server, ServerConfig, ServerHandle};

static COUNTER: AtomicUsize = AtomicUsize::new(0);
const WAIT: Duration = Duration::from_secs(20);

struct TestHost {
    dir: PathBuf,
    handle: ServerHandle,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl TestHost {
    fn start() -> Self {
        let dir = PathBuf::from(format!(
            "/tmp/lth-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::SeqCst)
        ));
        let (tx, rx) = mpsc::channel();
        let server_dir = dir.clone();
        let thread = std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(async move {
                let server = Server::bind(ServerConfig::new(server_dir)).expect("bind");
                tx.send(server.handle()).unwrap();
                server.run().await;
            });
        });
        Self {
            dir,
            handle: rx.recv().unwrap(),
            thread: Some(thread),
        }
    }

    fn client(&self) -> HostClient {
        let client = HostClient::new(self.dir.clone(), Hello::current("test", Some(1000)));
        client.reconnect().expect("connect");
        client
    }
}

impl Drop for TestHost {
    fn drop(&mut self) {
        self.handle.stop(ExitReason::Shutdown);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn sh() -> SessionOptions {
    SessionOptions {
        shell: Some("/bin/sh".to_string()),
        env: vec![("PS1".to_string(), "$ ".to_string())],
        ..SessionOptions::default()
    }
}

fn create(registry: &TerminalRegistry, host: &DaemonHost) -> SessionHandle {
    let id = registry
        .create_with_host(
            host,
            TerminalColors::xterm_default(),
            TermDimensions::new(80, 24),
            sh(),
        )
        .expect("create hosted session");
    registry.handle(id).unwrap()
}

fn until(what: &str, mut ready: impl FnMut() -> bool) {
    let start = Instant::now();
    while start.elapsed() < WAIT {
        if ready() {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("timed out waiting for {what}");
}

fn screen(handle: &SessionHandle) -> String {
    let _ = handle.drain_events();
    handle.with(|s| s.render().unwrap().to_text())
}

fn wait_text(handle: &SessionHandle, needle: &str) {
    until(&format!("{needle:?} on screen"), || {
        screen(handle).contains(needle)
    });
}

#[test]
fn create_echo_detach_reattach_exit_and_tab_close() {
    let host = TestHost::start();
    let client = host.client();
    let daemon = DaemonHost::with_client(client.clone());
    let registry = TerminalRegistry::new();

    let handle = create(&registry, &daemon.clone().for_pane("pane-a"));
    assert_eq!(handle.hosted_link(), HostedLink::Live);
    let host_id = handle.host_session_id();
    // `%s` keeps the marker out of the echoed command line.
    handle.write(b"printf 'AB%sCD\\n' X\n").unwrap();
    wait_text(&handle, "ABXCD");

    // App quit: only detaches; the session keeps running in the daemon.
    drop(handle);
    registry.close_all();
    assert!(registry.is_empty());
    until("session detached but alive", || {
        client.list_sessions().unwrap().iter().any(|s| {
            s.id == host_id
                && s.status == WireStatus::Running
                && !s.attached
                && s.pane_tag.as_deref() == Some("pane-a")
        })
    });

    // Restore: attach the same session, the snapshot repaints the old output.
    let registry = TerminalRegistry::new();
    let handle = create(
        &registry,
        &daemon.clone().for_pane("pane-a").adopting(host_id),
    );
    assert_eq!(handle.host_session_id(), host_id);
    wait_text(&handle, "ABXCD");
    handle.write(b"printf 'EF%sGH\\n' Y\n").unwrap();
    wait_text(&handle, "EFYGH");

    // The foreground job is reported from the daemon's session info.
    handle.write(b"sleep 300\n").unwrap();
    until("foreground job", || {
        handle
            .foreground_process()
            .is_some_and(|f| f.name == "sleep")
    });
    assert!(handle.has_foreground_job());
    // Interrupt, then exit: the exit state reaches the pane.
    handle.write(b"\x03").unwrap();
    // The shell may discard input typed while it is still reaping the job.
    until("job interrupted", || !handle.has_foreground_job());
    handle.write(b"exit 7\n").unwrap();
    until("exit state", || {
        let _ = handle.drain_events();
        handle.status() == SessionStatus::Exited(7)
    });

    // the daemon forgets it without anyone acking by hand.
    let id = handle.id();
    drop(handle);
    registry.close(id);
    until("session acknowledged", || {
        !client
            .list_sessions()
            .unwrap()
            .iter()
            .any(|s| s.id == host_id)
    });
}

#[test]
fn closing_a_running_tab_detaches_the_session() {
    let host = TestHost::start();
    let client = host.client();
    let daemon = DaemonHost::with_client(client.clone());
    let registry = TerminalRegistry::new();
    let handle = create(&registry, &daemon);
    let host_id = handle.host_session_id();
    assert_eq!(client.list_sessions().unwrap().len(), 1);
    registry.close(handle.id());
    until("session remains live and detached", || {
        client
            .list_sessions()
            .unwrap()
            .iter()
            .any(|s| s.id == host_id && s.status == WireStatus::Running && !s.attached)
    });
    client.kill(host_id);
    until("explicitly killed session", || {
        !client
            .list_sessions()
            .unwrap()
            .iter()
            .any(|s| s.id == host_id)
    });
}

#[test]
fn a_second_client_attaches_without_stealing_the_session() {
    let host = TestHost::start();
    let daemon_a = DaemonHost::with_client(host.client());
    let daemon_b = DaemonHost::with_client(host.client());
    let registry_a = TerminalRegistry::new();
    let registry_b = TerminalRegistry::new();

    let a = create(&registry_a, &daemon_a);
    let host_id = a.host_session_id();
    // The two clients race on separate sockets: let A's attach land first.
    let observer = host.client();
    until("A to be attached", || {
        observer
            .list_sessions()
            .unwrap()
            .iter()
            .any(|s| s.id == host_id && s.attached)
    });
    let b = create(&registry_b, &daemon_b.adopting(host_id));
    until("both clients to be attached", || {
        observer
            .list_sessions()
            .unwrap()
            .iter()
            .any(|s| s.id == host_id && s.attached_count == 2)
    });
    assert_eq!(a.hosted_link(), HostedLink::Live);
    assert_eq!(b.hosted_link(), HostedLink::Live);
    b.write(b"printf 'ST%sEAL\\n' Z\n").unwrap();
    wait_text(&b, "STZEAL");
    wait_text(&a, "STZEAL");

    a.reattach().unwrap();
    until("A live again", || a.hosted_link() == HostedLink::Live);
    assert_eq!(b.hosted_link(), HostedLink::Live);
    a.write(b"printf 'BA%sCK\\n' W\n").unwrap();
    wait_text(&a, "BAWCK");
    wait_text(&b, "BAWCK");
}

#[test]
fn a_lost_connection_reconnects_and_resumes() {
    let host = TestHost::start();
    let client = host.client();
    let daemon = DaemonHost::with_client(client.clone());
    let registry = TerminalRegistry::new();
    let handle = create(&registry, &daemon);
    handle.write(b"printf 'BE%sFORE\\n' Q\n").unwrap();
    wait_text(&handle, "BEQFORE");

    client.sever();
    // Writing while disconnected must not panic.
    handle.write(b"ignored\n").unwrap();

    until("reattached", || {
        client.is_connected() && handle.hosted_link() == HostedLink::Live
    });
    handle.write(b"printf 'AF%sTER\\n' R\n").unwrap();
    wait_text(&handle, "AFRTER");
    // The snapshot after reattach keeps what happened before.
    assert!(screen(&handle).contains("BEQFORE"));
}

#[test]
fn an_incompatible_host_is_reported_and_refuses_sessions() {
    let host = TestHost::start();
    let hello = Hello {
        revision: 99,
        ..Hello::current("future", None)
    };
    let client = HostClient::new(host.dir.clone(), hello);
    client.reconnect().unwrap();
    assert!(matches!(client.current_link(), Link::Incompatible { .. }));
    // The session list still works, so the UI can offer a restart.
    assert!(client.list_sessions().unwrap().is_empty());
    let registry = TerminalRegistry::new();
    let err = registry
        .create_with_host(
            &DaemonHost::with_client(client),
            TerminalColors::xterm_default(),
            TermDimensions::new(80, 24),
            sh(),
        )
        .unwrap_err();
    assert!(err.contains("older than this app"), "{err}");
}

/// Minimal executor: HostControl futures must not need a tokio runtime.
fn block_on<T>(future: impl std::future::Future<Output = T>) -> T {
    struct Unpark(std::thread::Thread);
    impl std::task::Wake for Unpark {
        fn wake(self: std::sync::Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = std::task::Waker::from(std::sync::Arc::new(Unpark(std::thread::current())));
    let mut cx = std::task::Context::from_waker(&waker);
    let mut future = std::pin::pin!(future);
    loop {
        if let std::task::Poll::Ready(value) = future.as_mut().poll(&mut cx) {
            return value;
        }
        std::thread::park();
    }
}

/// HostControl goes through the process-wide client: keep its tests apart.
static CONTROL: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn wire_session(client: &HostClient, args: &[&str]) -> u64 {
    let options = labonair_terminal_host::protocol::CreateOptions {
        shell: Some("/bin/sh".to_string()),
        args: args.iter().map(|a| a.to_string()).collect(),
        cols: 80,
        rows: 24,
        ..Default::default()
    };
    client.create_session(options, None).expect("create")
}

#[test]
fn host_control_lists_acks_removes_kills_and_stops() {
    let _serial = CONTROL.lock().unwrap_or_else(|p| p.into_inner());
    let host = TestHost::start();
    let client = host.client();
    let control = HostControl::new(host.dir.clone(), 1000);
    let link = control.link();
    until("the link owner sees the running host", || {
        matches!(*link.borrow(), Link::Connected { .. })
    });
    assert!(matches!(block_on(control.status()), Link::Connected { .. }));

    let live = wire_session(&client, &[]);
    let done_a = wire_session(&client, &["-c", "exit 0"]);
    let done_b = wire_session(&client, &["-c", "exit 0"]);
    let list = |control: &HostControl| block_on(control.list()).expect("list");
    until("both short sessions exited", || {
        list(&control).iter().filter(|s| s.exited).count() == 2
    });
    assert_eq!(list(&control).len(), 3);
    assert!(matches!(block_on(control.status()), Link::Connected { .. }));

    block_on(control.ack(done_a)).unwrap();
    until("ack removes the session", || {
        list(&control).iter().all(|s| s.id != done_a)
    });
    block_on(control.remove_exited()).unwrap();
    until("remove_exited drops the rest", || {
        list(&control).iter().all(|s| s.id != done_b)
    });
    assert_eq!(
        list(&control).iter().map(|s| s.id).collect::<Vec<_>>(),
        [live]
    );

    block_on(control.kill(live)).unwrap();
    until("kill ends the live session", || {
        list(&control).iter().all(|s| s.id != live || s.exited)
    });

    block_on(control.stop_all()).unwrap();
    until("host stopped", || {
        block_on(control.status()) == Link::Absent
    });
    // Nothing running: an empty list, but control calls report it.
    assert_eq!(block_on(control.list()), Ok(Vec::new()));
    assert!(block_on(control.kill(1)).is_err());
    // No helper binary in this test run: restart stops nothing and reports the
    // failure instead of hanging.
    assert!(block_on(control.restart()).is_err());
}

#[test]
fn host_control_status_reads_unresponsive_link_without_waiting_for_handshake() {
    use std::os::fd::AsRawFd;
    let _serial = CONTROL.lock().unwrap_or_else(|p| p.into_inner());
    let dir = PathBuf::from(format!("/tmp/lth-hung-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let paths = labonair_terminal_host::server::HostPaths::new(&dir);
    std::fs::create_dir_all(&paths.dir).unwrap();
    let mut lock = std::fs::File::create(&paths.lock).unwrap();
    std::io::Write::write_all(&mut lock, std::process::id().to_string().as_bytes()).unwrap();
    // SAFETY: flock on a descriptor this test owns.
    assert_eq!(
        unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) },
        0
    );
    let listener = std::os::unix::net::UnixListener::bind(&paths.socket).unwrap();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let server = std::thread::spawn(move || {
        // Accept, never answer; hold the stream until released.
        let held = listener.accept().map(|(stream, _)| stream);
        let _ = release_rx.recv();
        drop(held);
    });

    let control = HostControl::new(dir.clone(), 1000);
    let link = control.link();
    let started = Instant::now();
    let status = block_on(control.status());
    let took = started.elapsed();
    let returned_immediately = took < Duration::from_millis(250);
    if returned_immediately {
        until("the supervisor publishes an unresponsive host", || {
            matches!(*link.borrow(), Link::Unresponsive { .. })
        });
    }
    release_tx.send(()).unwrap();
    server.join().unwrap();
    let _ = std::fs::remove_dir_all(&dir);

    assert!(
        returned_immediately,
        "status must read the published link without another socket wait; took {took:?}, status {status:?}"
    );
    assert_eq!(
        *link.borrow(),
        Link::Unresponsive {
            pid: std::process::id()
        }
    );
}
