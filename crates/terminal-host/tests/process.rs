// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The link owner against the real `labonair-host` binary and real signals.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "integration test: a panic is the failure signal"
)]

use std::path::PathBuf;
use std::time::{Duration, Instant};

use labonair_terminal_host::client::HostClient;
use labonair_terminal_host::link::Link;
use labonair_terminal_host::protocol::Hello;

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn alive(pid: u32) -> bool {
    // SAFETY: signal 0 only checks that the process exists.
    unsafe { libc::kill(pid as i32, 0) == 0 }
}

fn pid_of(client: &HostClient) -> u32 {
    match client.current_link() {
        Link::Connected { host, .. } => host.pid,
        other => panic!("not connected: {other:?}"),
    }
}

#[test]
fn a_real_host_is_started_follows_signals_and_comes_back_after_a_crash() {
    std::env::set_var(
        labonair_terminal_host::spawn::HELPER_ENV,
        env!("CARGO_BIN_EXE_labonair-host"),
    );
    let dir = PathBuf::from(format!("/tmp/lp-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let client = HostClient::new(dir.clone(), Hello::current("test", None));

    client.ensure().expect("a host is started");
    let first = pid_of(&client);
    assert_ne!(first, std::process::id());

    let other = HostClient::new(dir.clone(), Hello::current("test", None));
    other.observe().unwrap();
    assert_eq!(pid_of(&other), first);
    other.disconnect();

    // SIGKILL is a crash: the link owner starts a new host by itself.
    unsafe { libc::kill(first as i32, libc::SIGKILL) };
    until(
        "a new host",
        || matches!(client.current_link(), Link::Connected { ref host, .. } if host.pid != first),
    );
    let second = pid_of(&client);

    client.restart().unwrap();
    let third = pid_of(&client);
    assert_ne!(third, second);
    until("the old host to exit", || !alive(second));

    // SIGTERM ends a host (it is not a requested stop, so it comes back).
    unsafe { libc::kill(third as i32, libc::SIGTERM) };
    until("SIGTERM to end the host", || !alive(third));
    until(
        "the host after SIGTERM",
        || matches!(client.current_link(), Link::Connected { ref host, .. } if host.pid != third),
    );
    let fourth = pid_of(&client);

    client.stop().unwrap();
    until("the stopped host to exit", || !alive(fourth));
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(client.current_link(), Link::Absent);
    assert!(client.observe().is_err());
    let _ = std::fs::remove_dir_all(&dir);
}
