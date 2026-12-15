// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

use std::process::Command;

/// The CLI binary with an empty home, so socket discovery (ADR 0011) can never
/// reach a Labonair instance the developer has running.
fn labonair() -> Command {
    let home = std::env::temp_dir().join(format!("labonair-cli-home-{}", std::process::id()));
    let mut command = Command::new(env!("CARGO_BIN_EXE_labonair-cli"));
    command
        .env("HOME", &home)
        .env("XDG_DATA_HOME", home.join("data"));
    command
}

#[test]
fn cli_help_and_version_exit_without_starting_the_app() {
    let help = labonair().arg("help").output().expect("run help");
    assert!(help.status.success());
    assert!(String::from_utf8_lossy(&help.stdout).contains("Labonair CLI"));
    assert!(help.stderr.is_empty());

    let version = labonair().arg("--version").output().expect("run version");
    assert!(version.status.success());
    assert_eq!(
        String::from_utf8_lossy(&version.stdout).trim(),
        env!("CARGO_PKG_VERSION")
    );
    assert!(version.stderr.is_empty());

    let completion = labonair()
        .args(["completion", "fish"])
        .output()
        .expect("run completion");
    assert!(completion.status.success());
    assert!(String::from_utf8_lossy(&completion.stdout).contains("complete -c labonair"));
}

#[test]
fn unknown_arguments_are_usage_errors_and_never_launch_the_app() {
    let output = labonair()
        .arg("--not-a-command")
        .output()
        .expect("run unknown arg");
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("unknown argument or command"));
    assert!(output.stdout.is_empty());
}

#[test]
fn settings_check_runs_in_a_headless_process() {
    let path = std::env::temp_dir().join(format!(
        "labonair-cli-integration-{}.json",
        std::process::id()
    ));
    std::fs::write(&path, "{\"general\":{}} ").expect("write temporary settings");
    let output = labonair()
        .arg("config")
        .arg("check")
        .arg(&path)
        .output()
        .expect("run config check");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("valid"));

    let json = labonair()
        .arg("--json")
        .arg("config")
        .arg("check")
        .arg(&path)
        .output()
        .expect("run JSON config check");
    assert!(json.status.success());
    let value: serde_json::Value =
        serde_json::from_slice(&json.stdout).expect("machine-readable output");
    assert_eq!(value["valid"], true);
    std::fs::remove_file(path).expect("remove temporary settings");
}

#[test]
fn do_command_reaches_the_control_client_without_starting_the_window() {
    let socket = std::env::temp_dir().join(format!(
        "labonair-cli-no-server-{}.sock",
        std::process::id()
    ));
    let output = labonair()
        .env("LABONAIR_SOCKET", &socket)
        .args([
            "-p",
            "build",
            "--json",
            "do",
            "pane::SendText",
            "--args",
            r#"{"text":"echo ok"}"#,
        ])
        .output()
        .expect("run do command");
    assert_eq!(output.status.code(), Some(4));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("control socket I/O error"), "{stderr}");
    assert!(!stderr.contains("unsupported command"), "{stderr}");
    assert!(output.stdout.is_empty());
}

#[test]
fn config_reload_uses_the_control_client_without_starting_the_window() {
    let socket = std::env::temp_dir().join(format!(
        "labonair-cli-reload-no-server-{}.sock",
        std::process::id()
    ));
    let output = labonair()
        .env("LABONAIR_SOCKET", &socket)
        .args(["config", "reload"])
        .output()
        .expect("run config reload");
    assert_eq!(output.status.code(), Some(4));
    assert!(String::from_utf8_lossy(&output.stderr).contains("control socket I/O error"));
    assert!(output.stdout.is_empty());
}

#[cfg(unix)]
#[test]
fn internal_run_helper_preserves_argument_boundaries_and_exit_status() {
    let output = labonair()
        .args(["__exec", "--", "/bin/sh", "-c", "exit 23"])
        .output()
        .expect("run internal process helper");
    assert_eq!(output.status.code(), Some(23));
    assert!(output.stdout.is_empty());
    assert!(output.stderr.is_empty());
}

#[test]
fn instance_selector_rejects_non_pid_values_before_socket_access() {
    let output = labonair()
        .args(["--instance", "../foreign", "ls"])
        .output()
        .expect("run with invalid instance selector");
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("--instance must be a process id"));
    assert!(output.stdout.is_empty());
}
