// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The link owner (ADR 0006): finding, starting, replacing and restarting the
//! host, and what is published while doing so. Hosts are in-process servers
//! started by an injected launcher.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "integration test: a panic is the failure signal"
)]

use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use labonair_terminal_host::client::HostClient;
use labonair_terminal_host::link::{Launcher, Link, Timing};
use labonair_terminal_host::protocol::{CreateOptions, Hello, API_REVISION};
use labonair_terminal_host::server::{ExitReason, HostPaths, Server, ServerConfig, ServerHandle};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

fn temp_dir() -> PathBuf {
    let dir = PathBuf::from(format!(
        "/tmp/lk-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn quick() -> Timing {
    Timing {
        look: Duration::from_millis(50),
        ping: Duration::from_millis(100),
        settle: Duration::from_millis(600),
        start: Duration::from_secs(5),
        stop: Duration::from_secs(2),
        restarts: 3,
        restart_window: Duration::from_secs(30),
    }
}

/// Starts in-process hosts and remembers them.
#[derive(Clone)]
struct Fleet {
    launches: Arc<AtomicUsize>,
    handles: Arc<Mutex<Vec<ServerHandle>>>,
    helper_hash: Option<&'static str>,
}

impl Fleet {
    fn new(helper_hash: Option<&'static str>) -> Self {
        Self {
            launches: Arc::new(AtomicUsize::new(0)),
            handles: Arc::new(Mutex::new(Vec::new())),
            helper_hash,
        }
    }

    fn launcher(&self) -> Launcher {
        let fleet = self.clone();
        Arc::new(move |dir: &Path| {
            fleet.launches.fetch_add(1, Ordering::SeqCst);
            let (ended, receiver) = mpsc::channel();
            let (ready_tx, ready) = mpsc::channel();
            let (dir, fleet) = (dir.to_path_buf(), fleet.clone());
            std::thread::spawn(move || {
                let runtime = tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(2)
                    .enable_all()
                    .build()
                    .unwrap();
                runtime.block_on(async move {
                    let mut config = ServerConfig::new(dir);
                    config.helper_hash = fleet.helper_hash.map(str::to_string);
                    match Server::bind(config) {
                        Ok(server) => {
                            fleet.handles.lock().unwrap().push(server.handle());
                            let _ = ready_tx.send(());
                            server.run().await;
                            let _ = ended.send(Ok(()));
                        }
                        Err(error) => {
                            let _ = ended.send(Err(error.to_string()));
                        }
                    }
                });
            });
            let _ = ready.recv_timeout(Duration::from_secs(5));
            Ok(receiver)
        })
    }

    fn launches(&self) -> usize {
        self.launches.load(Ordering::SeqCst)
    }

    fn newest(&self) -> ServerHandle {
        self.handles.lock().unwrap().last().cloned().unwrap()
    }
}

fn client(dir: &Path, fleet: &Fleet) -> HostClient {
    let client = HostClient::new(dir.to_path_buf(), Hello::current("test", None));
    client.set_launcher(fleet.launcher());
    client.set_timing(quick());
    client.set_bundled_hash(|| None);
    client
}

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn connected(client: &HostClient) -> bool {
    matches!(client.current_link(), Link::Connected { .. })
}

/// A process-less stand-in for a host: holds `host.lock` like one and accepts
/// connections.
struct FakeHost {
    _lock: std::fs::File,
    _listener: std::os::unix::net::UnixListener,
}

fn fake_host(dir: &Path) -> FakeHost {
    let paths = HostPaths::new(dir);
    std::fs::create_dir_all(&paths.dir).unwrap();
    let mut file = std::fs::File::create(&paths.lock).unwrap();
    std::io::Write::write_all(&mut file, std::process::id().to_string().as_bytes()).unwrap();
    // SAFETY: flock on a descriptor this test owns.
    assert_eq!(
        unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) },
        0
    );
    FakeHost {
        _lock: file,
        _listener: std::os::unix::net::UnixListener::bind(&paths.socket).unwrap(),
    }
}

#[test]
fn observing_never_starts_a_host() {
    let dir = temp_dir();
    let fleet = Fleet::new(None);
    let client = client(&dir, &fleet);
    assert!(client.observe().is_err());
    assert_eq!(client.current_link(), Link::Absent);
    assert_eq!(fleet.launches(), 0);
    assert!(!dir.exists(), "observing creates nothing");
}

#[test]
fn ensure_starts_a_host_and_publishes_connected() {
    let dir = temp_dir();
    let fleet = Fleet::new(None);
    let client = client(&dir, &fleet);
    let link = client.link();
    client.ensure().unwrap();
    assert_eq!(fleet.launches(), 1);
    assert!(matches!(*link.borrow(), Link::Connected { .. }));
    let other = HostClient::new(dir.clone(), Hello::current("test", None));
    other.set_launcher(fleet.launcher());
    other.observe().unwrap();
    assert_eq!(fleet.launches(), 1);
    fleet.newest().stop(ExitReason::Shutdown);
}

#[test]
fn a_host_that_holds_the_lock_but_never_answers_is_unresponsive_not_absent() {
    let dir = temp_dir();
    let _hung = fake_host(&dir);
    let fleet = Fleet::new(None);
    let client = client(&dir, &fleet);
    assert!(client.observe().is_err());
    assert_eq!(
        client.current_link(),
        Link::Unresponsive {
            pid: std::process::id()
        }
    );
    assert_eq!(fleet.launches(), 0, "a hung host is never started over");
}

#[test]
fn a_crashed_host_is_started_again_but_only_a_few_times() {
    let dir = temp_dir();
    let fleet = Fleet::new(None);
    let client = client(&dir, &fleet);
    client.ensure().unwrap();

    fleet.newest().stop(ExitReason::Signal);
    until("the second host", || {
        fleet.launches() == 2 && connected(&client)
    });

    for _ in 0..6 {
        if matches!(client.current_link(), Link::Failed(_)) {
            break;
        }
        let before = fleet.launches();
        fleet.newest().stop(ExitReason::Signal);
        until("a restart or giving up", || {
            fleet.launches() > before || matches!(client.current_link(), Link::Failed(_))
        });
        until("settling", || {
            connected(&client) || matches!(client.current_link(), Link::Failed(_))
        });
    }
    until("giving up", || {
        matches!(client.current_link(), Link::Failed(_))
    });
    let launched = fleet.launches();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(fleet.launches(), launched, "no restart after giving up");
    assert!(launched <= 4, "1 start + 3 restarts, got {launched}");
}

#[test]
fn a_requested_stop_is_not_a_crash() {
    let dir = temp_dir();
    let fleet = Fleet::new(None);
    let client = client(&dir, &fleet);
    client.ensure().unwrap();
    client.stop().unwrap();
    assert_eq!(client.current_link(), Link::Absent);
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(fleet.launches(), 1, "stopped for good");
    assert!(client.observe().is_err());
    client.ensure().unwrap();
    assert_eq!(fleet.launches(), 2);
    fleet.newest().stop(ExitReason::Shutdown);
}

#[test]
fn another_clients_stop_does_not_restart_the_host_here() {
    let dir = temp_dir();
    let fleet = Fleet::new(None);
    let first = client(&dir, &fleet);
    first.ensure().unwrap();
    let second = client(&dir, &fleet);
    second.ensure().unwrap();

    first.stop().unwrap();
    until("the second to notice", || !connected(&second));
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(fleet.launches(), 1, "the stop was announced, not a crash");
}

#[test]
fn restart_replaces_the_host_and_ends_its_sessions() {
    let dir = temp_dir();
    let fleet = Fleet::new(None);
    let client = client(&dir, &fleet);
    client.ensure().unwrap();
    let before = client.daemon_info().unwrap();
    client
        .create_session(
            CreateOptions {
                shell: Some("/bin/sh".into()),
                cols: 80,
                rows: 24,
                ..Default::default()
            },
            None,
        )
        .unwrap();
    client.restart().unwrap();
    let after = client.daemon_info().unwrap();
    assert_ne!(before.started_at, after.started_at);
    assert!(connected(&client));
    assert!(client.list_sessions().unwrap().is_empty());
    fleet.newest().stop(ExitReason::Shutdown);
}

#[test]
fn an_idle_host_of_another_build_is_replaced_silently_a_busy_one_is_kept() {
    let dir = temp_dir();
    let old = Fleet::new(Some("old"));
    let first = client(&dir, &old);
    first.ensure().unwrap();
    first.disconnect();

    let fresh = Fleet::new(Some("new"));
    let app = client(&dir, &fresh);
    app.set_bundled_hash(|| Some("new".into()));
    app.ensure().unwrap();
    assert_eq!(fresh.launches(), 1, "idle: replaced");
    let Link::Connected { host, .. } = app.current_link() else {
        panic!("not connected");
    };
    assert_eq!(host.helper_hash.as_deref(), Some("new"));

    let busy = Fleet::new(Some("older"));
    let dir = temp_dir();
    let holder = client(&dir, &busy);
    holder.ensure().unwrap();
    holder
        .create_session(
            CreateOptions {
                shell: Some("/bin/sh".into()),
                cols: 80,
                rows: 24,
                ..Default::default()
            },
            None,
        )
        .unwrap();
    let other = Fleet::new(Some("new"));
    let app = client(&dir, &other);
    app.set_bundled_hash(|| Some("new".into()));
    app.ensure().unwrap();
    assert_eq!(other.launches(), 0, "busy: kept");
    assert!(connected(&app));
    busy.newest().stop(ExitReason::Shutdown);
    fresh.newest().stop(ExitReason::Shutdown);
}

#[test]
fn a_newer_host_is_never_replaced_by_an_older_app() {
    let dir = temp_dir();
    let fleet = Fleet::new(Some("host-build"));
    client(&dir, &fleet).ensure().unwrap();

    let older = Fleet::new(None);
    let app = HostClient::new(
        dir.clone(),
        Hello {
            revision: API_REVISION - 1,
            ..Hello::current("old-app", None)
        },
    );
    app.set_launcher(older.launcher());
    app.set_timing(quick());
    app.set_bundled_hash(|| Some("other".into()));
    app.ensure().unwrap();
    assert!(matches!(app.current_link(), Link::Incompatible { .. }));
    assert_eq!(older.launches(), 0);
    assert!(app.restart().is_err(), "no restart from an older app");
    fleet.newest().stop(ExitReason::Shutdown);
}

#[test]
fn an_older_host_is_replaced_when_idle() {
    let dir = temp_dir();
    let fleet = Fleet::new(None);
    let behind = client(&dir, &fleet);
    behind.ensure().unwrap();
    let app = HostClient::new(
        dir.clone(),
        Hello {
            revision: API_REVISION + 1,
            ..Hello::current("newer-app", None)
        },
    );
    let newer = Fleet::new(None);
    app.set_launcher(newer.launcher());
    app.set_timing(quick());
    app.set_bundled_hash(|| None);
    app.ensure().unwrap();
    assert_eq!(newer.launches(), 1, "the idle older host was replaced");
    behind.disconnect();
    newer.newest().stop(ExitReason::Shutdown);
}

#[test]
fn a_connection_that_ignores_liveness_probes_is_published_as_unresponsive() {
    use std::io::{Read, Write};
    let dir = temp_dir();
    let hung = fake_host(&dir);
    let listener = hung._listener.try_clone().unwrap();
    let answering = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut header = [0u8; 5];
        stream.read_exact(&mut header).unwrap();
        let mut body = vec![0u8; u32::from_le_bytes(header[1..].try_into().unwrap()) as usize];
        stream.read_exact(&mut body).unwrap();
        let ack = serde_json::json!({"type": "hello_ack", "revision": API_REVISION,
            "build_id": "fake", "pid": 1, "compatible": true, "session_count": 0,
            "started_at": 1});
        let json = serde_json::to_vec(&ack).unwrap();
        let mut frame = vec![0x80];
        frame.extend_from_slice(&(json.len() as u32).to_le_bytes());
        frame.extend_from_slice(&json);
        stream.write_all(&frame).unwrap();
        std::thread::sleep(Duration::from_secs(5));
    });
    let fleet = Fleet::new(None);
    let client = client(&dir, &fleet);
    client.observe().unwrap();
    assert!(connected(&client));
    until("the missed probes", || {
        matches!(client.current_link(), Link::Unresponsive { .. })
    });
    assert!(!client.is_connected());
    drop(answering);
}
