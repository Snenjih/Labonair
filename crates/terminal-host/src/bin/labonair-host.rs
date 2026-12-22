// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! `labonair-host`: the detached session host daemon (ADR 0006).
//!
//! Usage: `labonair-host --data-dir <path>`. Prints nothing; logs to
//! `<data-dir>/host/host.log`.
//!
//! `labonair-host status [--data-dir <path>]` prints the facts of the running
//! host and exits 0, or exits 1 when none is running. It never starts a host.
#![cfg_attr(
    unix,
    expect(
        clippy::print_stdout,
        reason = "`labonair-host status` prints its report to stdout; that output is its interface"
    )
)]

#[cfg(unix)]
fn main() -> std::process::ExitCode {
    use labonair_terminal_host::server::{
        ensure_private_dir, rotate_log, ExitReason, HostPaths, Server, ServerConfig, ServerError,
    };
    use std::process::ExitCode;

    let mut args = std::env::args().skip(1).peekable();
    let status = args.next_if(|arg| arg == "status").is_some();
    let mut data_dir = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--data-dir" => data_dir = args.next(),
            _ => return ExitCode::from(2),
        }
    }
    if status {
        let dir = data_dir
            .map(std::path::PathBuf::from)
            .or_else(|| dirs::data_local_dir().map(|base| base.join("Labonair")));
        return match dir {
            Some(dir) => print_status(&dir),
            None => ExitCode::from(2),
        };
    }
    let Some(data_dir) = data_dir.map(std::path::PathBuf::from) else {
        return ExitCode::from(2);
    };

    // The spawner normally calls setsid(); be robust when run directly.
    unsafe {
        libc::setsid();
    }
    let paths = HostPaths::new(&data_dir);
    if ensure_private_dir(&paths.dir).is_err() {
        return ExitCode::from(1);
    }
    rotate_log(&paths.log, labonair_terminal_host::server::MAX_LOG_BYTES);
    if make_log_private(&paths.log).is_err() {
        return ExitCode::from(1);
    }
    redirect_stdio(&paths.log);
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&paths.log);
    if let Ok(log) = log {
        tracing_subscriber::fmt()
            .with_writer(std::sync::Mutex::new(log))
            .with_ansi(false)
            .init();
    }

    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            tracing::error!(%error, "cannot start runtime");
            return ExitCode::from(1);
        }
    };
    runtime.block_on(async move {
        let mut cfg = ServerConfig::new(data_dir);
        cfg.helper_hash = std::env::current_exe()
            .ok()
            .and_then(|exe| labonair_terminal_host::spawn::helper_hash(&exe));
        match labonair_terminal_host::stack::concrete_services() {
            Ok(services) => cfg = cfg.with_services(services),
            // Terminals keep working; SSH/SFTP/transfer calls are refused.
            Err(error) => tracing::error!(%error, "SSH services unavailable"),
        }
        let server = match Server::bind(cfg) {
            Ok(server) => server,
            Err(ServerError::AlreadyRunning) => return ExitCode::SUCCESS,
            Err(error) => {
                tracing::error!(%error, "cannot start host");
                return ExitCode::from(1);
            }
        };
        let handle = server.handle();
        tokio::spawn(async move {
            use tokio::signal::unix::{signal, SignalKind};
            let (Ok(mut term), Ok(mut hup)) = (
                signal(SignalKind::terminate()),
                signal(SignalKind::hangup()),
            ) else {
                return;
            };
            tokio::select! {
                _ = term.recv() => {}
                _ = hup.recv() => {}
            }
            handle.stop(ExitReason::Signal);
        });
        tracing::info!(pid = std::process::id(), "labonair-host started");
        let reason = server.run().await;
        tracing::info!(?reason, "labonair-host exiting");
        ExitCode::SUCCESS
    })
}

/// One `key: value` line per fact; exit 0 when a host answered, else 1.
#[cfg(unix)]
fn print_status(data_dir: &std::path::Path) -> std::process::ExitCode {
    use labonair_terminal_host::protocol::SkewDirection;
    use std::process::ExitCode;
    let Some(report) = labonair_terminal_host::spawn::host_report(data_dir) else {
        println!("not running");
        return ExitCode::from(1);
    };
    println!("running");
    println!("version: {}", report.build_id);
    println!("api_revision: {}", report.revision);
    println!("pid: {}", report.pid);
    println!("started_at: {}", report.started_at);
    println!(
        "helper_hash: {}",
        report.helper_hash.as_deref().unwrap_or("unknown")
    );
    println!("sessions: {}", report.sessions);
    println!(
        "compatible: {}",
        match report.skew {
            None => "yes",
            Some(SkewDirection::HostOlder) => "no (host older)",
            Some(SkewDirection::AppOlder) => "no (app older)",
        }
    );
    ExitCode::SUCCESS
}

/// stdin from /dev/null; stdout and stderr appended to the log file.
#[cfg(unix)]
fn redirect_stdio(log: &std::path::Path) {
    use std::os::unix::io::AsRawFd;
    let null = std::fs::File::open("/dev/null");
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log);
    unsafe {
        if let Ok(null) = &null {
            libc::dup2(null.as_raw_fd(), 0);
        }
        if let Ok(log) = &log {
            libc::dup2(log.as_raw_fd(), 1);
            libc::dup2(log.as_raw_fd(), 2);
        }
    }
}

#[cfg(not(unix))]
fn main() {
    eprintln!("labonair-host is not supported on this platform");
}

#[cfg(unix)]
/// The log can hold hostnames and user names, so it is created `0600` and an
/// existing one (from an older run) is tightened.
fn make_log_private(log: &std::path::Path) -> std::io::Result<()> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(log)?;
    std::fs::set_permissions(log, std::fs::Permissions::from_mode(0o600))
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn an_existing_world_readable_log_becomes_private() {
        let dir = std::env::temp_dir().join(format!("labonair-host-log-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("host.log");
        std::fs::write(&log, "old").unwrap();
        std::fs::set_permissions(&log, std::fs::Permissions::from_mode(0o644)).unwrap();
        super::make_log_private(&log).unwrap();
        let mode = std::fs::metadata(&log).unwrap().permissions().mode() & 0o777;
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(mode, 0o600);
    }
}
