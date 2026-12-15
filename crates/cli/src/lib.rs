// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Argument dispatch and the headless local-control client for `labonair`.
#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "the `labonair` CLI reports results and errors on stdout/stderr; that output is its interface"
)]

pub mod agent_skill;
pub mod launch;
pub mod path_install;

use labonair_control::ControlClient;
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Dispatch {
    StartApp,
    RunCli(Vec<String>),
}

/// Decides whether the CLI should start the app or run a control command.
pub fn dispatch<I, S>(args: I) -> Result<Dispatch, String>
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    let args: Vec<String> = args.into_iter().map(Into::into).collect();
    let args: Vec<String> = args
        .into_iter()
        .filter(|arg| !arg.starts_with("-psn_"))
        .collect();
    if args.is_empty() || args.iter().all(|arg| arg == "--safe-mode") {
        return Ok(Dispatch::StartApp);
    }
    if args.iter().any(|arg| arg == "--safe-mode") {
        return Err("--safe-mode cannot be combined with CLI arguments".into());
    }
    let first_index = command_index(&args)?;
    let first = args
        .get(first_index.unwrap_or(args.len()))
        .map(String::as_str)
        .unwrap_or_default();
    let known = matches!(
        first,
        "help"
            | "--help"
            | "-h"
            | "version"
            | "--version"
            | "api"
            | "server"
            | "config"
            | "events"
            | "ls"
            | "new-tab"
            | "split"
            | "resize"
            | "run"
            | "__exec"
            | "send"
            | "send-key"
            | "capture"
            | "focus"
            | "zoom"
            | "close"
            | "rename"
            | "wait"
            | "do"
            | "keymap"
            | "resume"
            | "skill"
            | "completion"
    );
    if known {
        Ok(Dispatch::RunCli(args))
    } else {
        Err(format!("unknown argument or command: {first}"))
    }
}

fn command_index(args: &[String]) -> Result<Option<usize>, String> {
    let mut index = 0;
    while let Some(argument) = args.get(index) {
        match argument.as_str() {
            "--json" => index += 1,
            "-s" | "--space" | "-t" | "--tab" | "-p" | "--pane" | "--instance" => {
                if args.get(index + 1).is_none() {
                    return Err(format!("{argument} requires a value"));
                }
                index += 2;
            }
            _ => return Ok(Some(index)),
        }
    }
    Ok(None)
}

/// Runs a parsed CLI invocation. Returns the process exit code.
pub fn run(args: &[String]) -> i32 {
    if args.first().is_some_and(|argument| argument == "__exec") {
        return run_exec_helper(&args[1..]);
    }
    match run_inner(args) {
        Ok(()) => 0,
        Err(error) => {
            if let CliErrorKind::ProgramExit(code) = error.kind {
                return code;
            }
            eprintln!("labonair: {error}");
            match error.kind {
                CliErrorKind::Usage => 2,
                CliErrorKind::Failed => 1,
                CliErrorKind::Target => 3,
                CliErrorKind::Unreachable => 4,
                CliErrorKind::Denied => 5,
                CliErrorKind::ProgramExit(_) => unreachable!(),
            }
        }
    }
}

#[derive(Debug)]
struct CliError {
    kind: CliErrorKind,
    message: String,
}

#[derive(Debug, Clone, Copy)]
enum CliErrorKind {
    Usage,
    Failed,
    Target,
    Unreachable,
    Denied,
    ProgramExit(i32),
}

impl CliError {
    fn usage(message: impl Into<String>) -> Self {
        Self {
            kind: CliErrorKind::Usage,
            message: message.into(),
        }
    }

    fn failed(message: impl Into<String>) -> Self {
        Self {
            kind: CliErrorKind::Failed,
            message: message.into(),
        }
    }

    fn unreachable(message: impl Into<String>) -> Self {
        Self {
            kind: CliErrorKind::Unreachable,
            message: message.into(),
        }
    }

    fn from_control(error: labonair_control::ClientError) -> Self {
        match error {
            labonair_control::ClientError::Request(code, message) => {
                let kind = match code.as_str() {
                    "no_target" | "ambiguous_target" => CliErrorKind::Target,
                    "denied" => CliErrorKind::Denied,
                    _ => CliErrorKind::Failed,
                };
                Self { kind, message }
            }
            error @ labonair_control::ClientError::Io(_) => Self::unreachable(format!(
                "{error}. Enable general.controlSocket in Settings to use control commands"
            )),
            error @ (labonair_control::ClientError::Closed
            | labonair_control::ClientError::Incompatible(_)) => {
                Self::unreachable(error.to_string())
            }
            error => Self::failed(error.to_string()),
        }
    }
}

impl std::fmt::Display for CliError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

/// Control method behind `labonair wait` and `labonair run --wait`.
pub const WAIT_METHOD: &str = "terminal.wait";

fn control_method(command: &[String]) -> Result<&'static str, CliError> {
    let method = match command {
        [config, reload] if config == "config" && reload == "reload" => "command.run",
        [api, list, ..] if api == "api" && list == "list" => "api.list",
        [api, describe, _] if api == "api" && describe == "describe" => "api.describe",
        [api, call, _] if api == "api" && call == "call" => "api.call",
        [server, version] if server == "server" && version == "version" => "server.version",
        [events, ..] if events == "events" => "events.subscribe",
        [run, _, ..] if run == "do" => "command.run",
        [run, ..] if run == "run" => "command.run",
        [ls] if ls == "ls" => "command.run",
        [keymap] if keymap == "keymap" => "command.run",
        [new_tab, ..] if new_tab == "new-tab" => "command.run",
        [split, ..] if split == "split" => "command.run",
        [resize, ..] if resize == "resize" => "command.run",
        [send, ..] if send == "send" => "command.run",
        [send_key, ..] if send_key == "send-key" => "command.run",
        [capture, ..] if capture == "capture" => "command.run",
        [wait, ..] if wait == "wait" => WAIT_METHOD,
        [focus, ..] if focus == "focus" => "command.run",
        [close, ..] if close == "close" => "command.run",
        [zoom, ..] if zoom == "zoom" => "command.run",
        [rename, ..] if rename == "rename" => "command.run",
        [version] if version == "version" => "server.version",
        [resume, list] if resume == "resume" && list == "list" => "command.run",
        [resume, clear, ..] if resume == "resume" && clear == "clear" => "command.run",
        _ => {
            return Err(CliError::usage(format!(
                "unsupported command; see `labonair help`: {}",
                command.join(" ")
            )))
        }
    };
    Ok(method)
}

fn command_request(
    command: &[String],
    target: serde_json::Value,
) -> Result<Option<serde_json::Value>, CliError> {
    let request = match command {
        [name] if name == "ls" => {
            Some(serde_json::json!({"command":"pane::List","args":{},"target":target}))
        }
        [name] if name == "keymap" => {
            Some(serde_json::json!({"command":"keymap::List","args":{},"target":target}))
        }
        [name, action] if name == "config" && action == "reload" => {
            Some(serde_json::json!({"command":"config::Reload","args":{},"target":target}))
        }
        [name, action] if name == "resume" && action == "list" => Some(
            serde_json::json!({"command":"terminal::ListResumeReports","args":{},"target":target}),
        ),
        [name, action, session, owner_pid] if name == "resume" && action == "clear" => {
            let session = session
                .parse::<u64>()
                .ok()
                .filter(|id| *id > 0)
                .ok_or_else(|| CliError::usage("resume clear requires a positive session id"))?;
            let owner_pid = owner_pid
                .parse::<u32>()
                .ok()
                .filter(|pid| *pid > 0)
                .ok_or_else(|| CliError::usage("resume clear requires a positive owner PID"))?;
            Some(
                serde_json::json!({"command":"terminal::ClearResumeReport","args":{"session":session,"ownerPid":owner_pid},"target":target}),
            )
        }
        [name, action, ..] if name == "resume" => {
            return Err(CliError::usage(
                "usage: labonair resume list | resume clear <session-id> <owner-pid>",
            ));
        }
        [name, rest @ ..] if name == "capture" => {
            let params = parse_capture_params(rest, target)?;
            let args = serde_json::json!({
                "lines": params.get("lines").cloned().unwrap_or(serde_json::json!(200)),
                "trim": params.get("trim").cloned().unwrap_or(serde_json::json!(false)),
            });
            let target = params.get("target").cloned().unwrap_or_default();
            let unwrap = params.get("unwrap").and_then(serde_json::Value::as_bool) == Some(true);
            Some(
                serde_json::json!({"command":"pane::Capture","args":args,"target":target,"unwrap":unwrap}),
            )
        }
        [name, rest @ ..] if name == "resize" => {
            let parsed = parse_resize_params(rest, target)?;
            let direction = parsed
                .get("direction")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let command = match direction {
                "left" => "pane::ResizeLeft",
                "right" => "pane::ResizeRight",
                "up" => "pane::ResizeUp",
                "down" => "pane::ResizeDown",
                _ => return Err(CliError::usage("resize requires one direction")),
            };
            let args = serde_json::json!({
                "amount": parsed.get("amount").cloned().unwrap_or(serde_json::json!(0.1)),
            });
            let target = parsed.get("target").cloned().unwrap_or_default();
            Some(serde_json::json!({"command":command,"args":args,"target":target}))
        }
        _ => None,
    };
    Ok(request)
}

fn format_cli_output(
    json_mode: bool,
    command_id: Option<&str>,
    quiet_api_list: bool,
    result: &serde_json::Value,
) -> Result<String, CliError> {
    if json_mode {
        return serde_json::to_string(result)
            .map(|line| format!("{line}\n"))
            .map_err(|error| CliError::failed(error.to_string()));
    }
    if command_id == Some("pane::Capture") {
        let text = result
            .as_str()
            .or_else(|| result.get("text").and_then(serde_json::Value::as_str))
            .unwrap_or_default();
        return Ok(format!("{text}\n"));
    }
    if quiet_api_list {
        let names = result
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|method| method.get("name").and_then(serde_json::Value::as_str));
        return Ok(names.map(|name| format!("{name}\n")).collect());
    }
    match result {
        serde_json::Value::Array(items) => items
            .iter()
            .map(serde_json::to_string)
            .collect::<Result<Vec<_>, _>>()
            .map(|lines| {
                if lines.is_empty() {
                    String::new()
                } else {
                    format!("{}\n", lines.join("\n"))
                }
            })
            .map_err(|error| CliError::failed(error.to_string())),
        value => serde_json::to_string_pretty(value)
            .map(|line| format!("{line}\n"))
            .map_err(|error| CliError::failed(error.to_string())),
    }
}

fn run_wait_request(pane: &str) -> (&'static str, serde_json::Value) {
    (
        WAIT_METHOD,
        serde_json::json!({"target":{"pane":pane},"timeoutMs":86_400_000}),
    )
}

fn run_inner(args: &[String]) -> Result<(), CliError> {
    let (json, command, target, instance) = parse_global_options(args)?;
    if command.is_empty() || command[0] == "help" || command[0] == "--help" || command[0] == "-h" {
        println!("{}", HELP);
        return Ok(());
    }
    if command[0] == "version" || command[0] == "--version" {
        println!("{}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let command = command.as_slice();
    if command.first().is_some_and(|arg| arg == "resume")
        && command.get(1).is_some_and(|arg| arg == "report")
    {
        return run_resume_report(&command[2..]);
    }
    if command.first().is_some_and(|arg| arg == "resume")
        && command.get(1).is_some_and(|arg| arg == "wrap")
    {
        return run_resume_wrap(&command[2..]);
    }
    if command.first().is_some_and(|arg| arg == "skill") {
        return run_skill_command(&command[1..], json);
    }
    if command.first().is_some_and(|arg| arg == "completion") {
        let Some(shell) = command.get(1).map(String::as_str) else {
            return Err(CliError::usage("completion requires bash, zsh, or fish"));
        };
        let script = completion_script(shell)
            .ok_or_else(|| CliError::usage("completion supports bash, zsh, or fish"))?;
        print!("{script}");
        return Ok(());
    }
    if command.first().is_some_and(|arg| arg == "config")
        && command.get(1).map(String::as_str) == Some("check")
    {
        let path = command
            .get(2)
            .map(PathBuf::from)
            .unwrap_or_else(default_settings_path);
        return check_settings(&path, json);
    }
    let method = control_method(command)?;

    let params = if let Some(params) = command_request(command, target.clone())? {
        params
    } else {
        match command {
            [_, list, rest @ ..]
                if list == "list" && command.first().is_some_and(|name| name == "api") =>
            {
                if !(rest.is_empty() || rest.len() == 1 && rest[0] == "-q") {
                    return Err(CliError::usage("usage: labonair api list [-q]"));
                }
                serde_json::json!({})
            }
            [_, describe, name] if describe == "describe" => serde_json::json!({"method": name}),
            [_, call, name, rest @ ..] if call == "call" => {
                let payload = rest
                    .first()
                    .map(|value| parse_json_arg(value))
                    .transpose()?;
                let value = serde_json::json!({"method": name, "params": payload.unwrap_or_else(|| serde_json::json!({}))});
                // api.call is a client convenience and is translated below.
                value
            }
            [events, rest @ ..] if events == "events" => {
                let mut names = None;
                let mut index = 0;
                while index < rest.len() {
                    match rest[index].as_str() {
                        "--all" => index += 1,
                        "--filter" => {
                            let Some(name) = rest.get(index + 1) else {
                                return Err(CliError::usage("--filter requires an event name"));
                            };
                            names.get_or_insert_with(Vec::new).push(name.clone());
                            index += 2;
                        }
                        other => {
                            return Err(CliError::usage(format!(
                                "unexpected events option: {other}"
                            )))
                        }
                    }
                }
                serde_json::json!({"names": names})
            }
            [name, rest @ ..] if name == "new-tab" => {
                let (name, args) = parse_terminal_creation(rest, false)?;
                serde_json::json!({"command": name, "args": args, "target": target})
            }
            [name, rest @ ..] if name == "run" => parse_run_params(rest, target.clone())?,
            [name, rest @ ..] if name == "split" => {
                let (name, args) = parse_terminal_creation(rest, true)?;
                serde_json::json!({"command": name, "args": args, "target": target})
            }
            [name] if name == "send" => {
                let mut text = String::new();
                std::io::Read::read_to_string(&mut std::io::stdin().lock(), &mut text).map_err(
                    |error| CliError::failed(format!("could not read text from stdin: {error}")),
                )?;
                serde_json::json!({"command": "pane::SendText", "args": {"text": text}, "target": target})
            }
            [name, text] if name == "send" => {
                let text = if text == "-" {
                    let mut text = String::new();
                    std::io::Read::read_to_string(&mut std::io::stdin().lock(), &mut text)
                        .map_err(|error| {
                            CliError::failed(format!("could not read text from stdin: {error}"))
                        })?;
                    text
                } else {
                    text.clone()
                };
                serde_json::json!({"command": "pane::SendText", "args": {"text": text}, "target": target})
            }
            [name, keys @ ..] if name == "send-key" && !keys.is_empty() => {
                serde_json::json!({"command": "pane::SendKey", "args": {"key": keys.join(" ")}, "target": target})
            }
            [name, rest @ ..] if name == "wait" => parse_wait_params(rest, target.clone())?,
            [name, pane] if name == "focus" || name == "close" => {
                let (target, action) = if pane.starts_with("tab:") {
                    let target = target_with_tab(target, pane)?;
                    let action = if name == "focus" {
                        "tab::Focus"
                    } else {
                        "tab::Close"
                    };
                    (target, action)
                } else {
                    let target = target_with_pane(target, pane)?;
                    let action = if name == "focus" {
                        "pane::Focus"
                    } else {
                        "pane::Close"
                    };
                    (target, action)
                };
                serde_json::json!({"command": action, "args": {}, "target": target})
            }
            [name] if name == "zoom" => {
                serde_json::json!({"command": "pane::Zoom", "args": {}, "target": target})
            }
            [name, flag] if name == "zoom" && (flag == "--on" || flag == "--off") => {
                serde_json::json!({"command": "pane::Zoom", "args": {"on": flag == "--on"}, "target": target})
            }
            [name, label] if name == "rename" => {
                serde_json::json!({"command": "tab::Rename", "args": {"label": label}, "target": target})
            }
            [name, ..]
                if ["focus", "close", "zoom", "rename", "send-key"].contains(&name.as_str()) =>
            {
                return Err(CliError::usage(format!(
                    "invalid arguments for `{name}`; see `labonair help`"
                )))
            }
            [_, name, rest @ ..] => {
                let args = parse_command_args(rest)?;
                if !args.is_object() {
                    return Err(CliError::usage("command arguments must be a JSON object"));
                }
                serde_json::json!({"command": name, "args": args, "target": target})
            }
            _ => serde_json::json!({}),
        }
    };

    let wait_after_run = command.first().is_some_and(|name| name == "run")
        && params.get("wait").and_then(serde_json::Value::as_bool) == Some(true);
    let mut params = params;
    let capture_unwrap = params
        .get("unwrap")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    if let Some(object) = params.as_object_mut() {
        object.remove("wait");
        object.remove("unwrap");
    }
    let command_id = params
        .get("command")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| CliError::failed(format!("could not start CLI runtime: {error}")))?;
    let socket = runtime.block_on(resolve_socket_path(instance.as_deref()))?;
    if method == "events.subscribe" {
        return runtime.block_on(async move {
            let mut client = ControlClient::connect(&socket, "labonair-cli")
                .await
                .map_err(CliError::from_control)?;
            client
                .call(method, params)
                .await
                .map_err(CliError::from_control)?;
            loop {
                let event = client.next_event().await.map_err(CliError::from_control)?;
                println!(
                    "{}",
                    serde_json::to_string(&event)
                        .map_err(|error| CliError::failed(error.to_string()))?
                );
            }
        });
    }
    let result = runtime.block_on(async move {
        let mut client = ControlClient::connect(&socket, "labonair-cli")
            .await
            .map_err(CliError::from_control)?;
        if method == "api.call" {
            let target = params
                .get("method")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let body = params
                .get("params")
                .cloned()
                .unwrap_or_else(|| serde_json::json!({}));
            client
                .call(target, body)
                .await
                .map_err(CliError::from_control)
        } else {
            let result = client
                .call(method, params)
                .await
                .map_err(CliError::from_control)?;
            if wait_after_run {
                let pane = result
                    .get("pane")
                    .and_then(serde_json::Value::as_str)
                    .ok_or_else(|| CliError::failed("run did not return a pane id"))?;
                let (wait_method, wait_params) = run_wait_request(pane);
                client
                    .call(wait_method, wait_params)
                    .await
                    .map_err(CliError::from_control)
            } else {
                Ok(result)
            }
        }
    })?;
    let result = if capture_unwrap {
        result
            .get("text")
            .cloned()
            .unwrap_or(serde_json::Value::String(String::new()))
    } else {
        result
    };
    let quiet_api_list = command.first().is_some_and(|name| name == "api")
        && command.get(1).is_some_and(|name| name == "list")
        && command.iter().any(|arg| arg == "-q");
    print!(
        "{}",
        format_cli_output(json, command_id.as_deref(), quiet_api_list, &result,)?
    );
    if command.first().is_some_and(|name| name == "run") && result.get("event").is_some() {
        let code = result
            .pointer("/event/data/exit_code")
            .and_then(serde_json::Value::as_i64)
            .and_then(|code| i32::try_from(code).ok())
            .unwrap_or(1);
        if code != 0 {
            return Err(CliError {
                kind: CliErrorKind::ProgramExit(code),
                message: String::new(),
            });
        }
    }
    Ok(())
}

fn parse_run_params(
    args: &[String],
    target: serde_json::Value,
) -> Result<serde_json::Value, CliError> {
    let mut wait = false;
    let mut keep_open = false;
    let mut cwd = None;
    let mut index = 0;
    while index < args.len() && args[index] != "--" {
        match args[index].as_str() {
            "--wait" => {
                wait = true;
                index += 1;
            }
            "--keep-open" => {
                keep_open = true;
                index += 1;
            }
            "--cwd" => {
                let Some(value) = args.get(index + 1) else {
                    return Err(CliError::usage("--cwd requires a path"));
                };
                cwd = Some(value.clone());
                index += 2;
            }
            other => return Err(CliError::usage(format!("unexpected run option: {other}"))),
        }
    }
    if args.get(index).is_none_or(|arg| arg != "--") {
        return Err(CliError::usage(
            "run requires `--` followed by a program and arguments",
        ));
    }
    index += 1;
    let program = args.get(index..).unwrap_or_default();
    if program.is_empty() {
        return Err(CliError::usage("run requires a program after `--`"));
    }
    let executable = std::env::current_exe().map_err(|error| {
        CliError::failed(format!("could not resolve Labonair executable: {error}"))
    })?;
    let mut argv = vec![executable.to_string_lossy().into_owned(), "__exec".into()];
    if keep_open {
        argv.push("--keep-open".into());
    }
    argv.push("--".into());
    argv.extend(program.iter().cloned());
    let mut command_args = serde_json::Map::new();
    command_args.insert(
        "argv".into(),
        serde_json::Value::Array(argv.into_iter().map(serde_json::Value::String).collect()),
    );
    if let Some(cwd) = cwd {
        command_args.insert("cwd".into(), serde_json::Value::String(cwd));
    }
    Ok(
        serde_json::json!({"command":"tab::NewTerminal", "args":command_args, "target":target, "wait":wait}),
    )
}

fn run_exec_helper(args: &[String]) -> i32 {
    let mut keep_open = false;
    let mut index = 0;
    while let Some(arg) = args.get(index) {
        if arg == "--keep-open" {
            keep_open = true;
            index += 1;
        } else if arg == "--" {
            index += 1;
            break;
        } else {
            eprintln!("labonair: invalid internal run arguments");
            return 2;
        }
    }
    let Some(program) = args.get(index..) else {
        eprintln!("labonair: missing program");
        return 2;
    };
    let Some((executable, rest)) = program.split_first() else {
        eprintln!("labonair: missing program");
        return 2;
    };
    let status = match std::process::Command::new(executable).args(rest).status() {
        Ok(status) => status,
        Err(error) => {
            eprintln!("labonair: could not run {executable}: {error}");
            return 127;
        }
    };
    let code = status.code().unwrap_or_else(|| {
        #[cfg(unix)]
        {
            use std::os::unix::process::ExitStatusExt;
            128 + status.signal().unwrap_or(0)
        }
        #[cfg(not(unix))]
        {
            1
        }
    });
    if keep_open {
        use std::io::Write;
        print!("\n[process exited with {code}; press Enter to close this pane] ");
        let _ = std::io::stdout().flush();
        let mut line = String::new();
        let _ = std::io::stdin().read_line(&mut line);
    }
    code
}

fn parse_resize_params(
    args: &[String],
    target: serde_json::Value,
) -> Result<serde_json::Value, CliError> {
    let mut direction = None;
    let mut amount = None;
    for arg in args {
        match arg.as_str() {
            "--left" | "--right" | "--up" | "--down" => {
                if direction.replace(&arg[2..]).is_some() {
                    return Err(CliError::usage("resize accepts exactly one direction"));
                }
            }
            value if value.starts_with("--amount=") => {
                let parsed = value[9..]
                    .parse::<f64>()
                    .map_err(|_| CliError::usage("--amount must be a number"))?;
                if !parsed.is_finite() || !(0.0..=1.0).contains(&parsed) || parsed == 0.0 {
                    return Err(CliError::usage(
                        "--amount must be greater than 0 and at most 1",
                    ));
                }
                amount = Some(parsed);
            }
            other => {
                return Err(CliError::usage(format!(
                    "unexpected resize option: {other}"
                )))
            }
        }
    }
    let direction = direction
        .ok_or_else(|| CliError::usage("resize requires --left, --right, --up, or --down"))?;
    let mut params = serde_json::json!({"direction": direction, "target": target});
    if let Some(amount) = amount {
        params["amount"] = serde_json::json!(amount);
    }
    Ok(params)
}

fn parse_wait_params(
    args: &[String],
    target: serde_json::Value,
) -> Result<serde_json::Value, CliError> {
    let mut target = target;
    let mut timeout_ms = 30_000_u64;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--for" => {
                let Some(duration) = args.get(index + 1) else {
                    return Err(CliError::usage("--for requires a duration such as 30s"));
                };
                timeout_ms = parse_duration_ms(duration)?;
                index += 2;
            }
            value if value.starts_with('-') => {
                return Err(CliError::usage(format!("unexpected wait option: {value}")))
            }
            pane => {
                target = serde_json::json!({"pane": pane});
                index += 1;
                if index < args.len() && args[index] != "--for" {
                    return Err(CliError::usage("wait accepts one pane target"));
                }
            }
        }
    }
    if target
        .get("pane")
        .and_then(serde_json::Value::as_str)
        .is_none()
    {
        return Err(CliError::usage(
            "wait requires a pane target via TARGET or -p/--pane",
        ));
    }
    Ok(serde_json::json!({"target": target, "timeoutMs": timeout_ms}))
}

fn parse_duration_ms(value: &str) -> Result<u64, CliError> {
    let (number, scale) = if let Some(value) = value.strip_suffix("ms") {
        (value, 1_u64)
    } else if let Some(value) = value.strip_suffix('s') {
        (value, 1_000)
    } else if let Some(value) = value.strip_suffix('m') {
        (value, 60_000)
    } else {
        return Err(CliError::usage("duration must use ms, s, or m"));
    };
    let duration = number
        .parse::<u64>()
        .ok()
        .and_then(|n| n.checked_mul(scale))
        .filter(|duration| (1..=600_000).contains(duration))
        .ok_or_else(|| CliError::usage("duration must be from 1ms to 10m"))?;
    Ok(duration)
}

fn parse_json_arg(input: &str) -> Result<serde_json::Value, CliError> {
    let content = if input == "-" {
        let mut content = String::new();
        std::io::Read::read_to_string(&mut std::io::stdin().lock(), &mut content).map_err(
            |error| CliError::failed(format!("could not read JSON from stdin: {error}")),
        )?;
        content
    } else if let Some(path) = input.strip_prefix('@') {
        std::fs::read_to_string(path)
            .map_err(|error| CliError::failed(format!("could not read {path}: {error}")))?
    } else {
        input.to_owned()
    };
    serde_json::from_str(&content)
        .map_err(|error| CliError::usage(format!("invalid JSON parameters: {error}")))
}

fn parse_terminal_creation(
    args: &[String],
    split: bool,
) -> Result<(&'static str, serde_json::Value), CliError> {
    let mut direction = None;
    let mut cwd = None;
    let mut label = None;
    let mut ratio = None;
    let mut argv = None;
    let mut focus = None;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--" => {
                argv = Some(args[index + 1..].to_vec());
                break;
            }
            "--focus=false" => {
                focus = Some(false);
                index += 1;
            }
            "--focus=true" => {
                focus = Some(true);
                index += 1;
            }
            "--cwd" | "--label" | "--ratio" => {
                let flag = args[index].as_str();
                let Some(value) = args.get(index + 1) else {
                    return Err(CliError::usage(format!("{flag} requires a value")));
                };
                match flag {
                    "--cwd" => cwd = Some(value.clone()),
                    "--label" => label = Some(value.clone()),
                    "--ratio" => {
                        let parsed = value
                            .parse::<f64>()
                            .map_err(|_| CliError::usage("--ratio must be a number"))?;
                        if !parsed.is_finite() {
                            return Err(CliError::usage("--ratio must be finite"));
                        }
                        ratio = Some(parsed);
                    }
                    _ => unreachable!(),
                }
                index += 2;
            }
            "--right" | "--left" | "--up" | "--down" if split => {
                if direction.is_some() {
                    return Err(CliError::usage("choose only one split direction"));
                }
                direction = Some(args[index].trim_start_matches("--"));
                index += 1;
            }
            other => return Err(CliError::usage(format!("unexpected argument: {other}"))),
        }
    }
    if split && direction.is_none() {
        return Err(CliError::usage(
            "split requires --right, --left, --up, or --down",
        ));
    }
    let command = match direction {
        Some("left") => "pane::SplitLeft",
        Some("right") => "pane::SplitRight",
        Some("up") => "pane::SplitUp",
        Some("down") => "pane::SplitDown",
        _ => "tab::NewTerminal",
    };
    let mut object = serde_json::Map::new();
    if let Some(cwd) = cwd {
        object.insert("cwd".into(), cwd.into());
    }
    if let Some(label) = label {
        object.insert("label".into(), label.into());
    }
    if let Some(ratio) = ratio {
        object.insert("ratio".into(), ratio.into());
    }
    if let Some(focus) = focus {
        object.insert("focus".into(), focus.into());
    }
    if let Some(argv) = argv.filter(|argv| !argv.is_empty()) {
        object.insert(
            "argv".into(),
            serde_json::Value::Array(argv.into_iter().map(serde_json::Value::String).collect()),
        );
    }
    Ok((command, serde_json::Value::Object(object)))
}

fn parse_command_args(args: &[String]) -> Result<serde_json::Value, CliError> {
    let mut object = serde_json::Map::new();
    let mut index = 0;
    while index < args.len() {
        if args[index] == "--args" {
            let Some(encoded) = args.get(index + 1) else {
                return Err(CliError::usage("--args requires JSON, @FILE, or -"));
            };
            let extra = parse_json_arg(encoded)?;
            let Some(extra) = extra.as_object() else {
                return Err(CliError::usage("--args must contain a JSON object"));
            };
            for (key, value) in extra {
                if object.insert(key.clone(), value.clone()).is_some() {
                    return Err(CliError::usage(format!(
                        "argument `{key}` was supplied more than once"
                    )));
                }
            }
            index += 2;
            continue;
        }
        let Some((key, raw)) = args[index].split_once('=') else {
            return Err(CliError::usage(
                "command arguments must use key=value or --args JSON",
            ));
        };
        if key.is_empty() {
            return Err(CliError::usage("argument names cannot be empty"));
        }
        let value =
            serde_json::from_str(raw).unwrap_or_else(|_| serde_json::Value::String(raw.into()));
        if object.insert(key.into(), value).is_some() {
            return Err(CliError::usage(format!(
                "argument `{key}` was supplied more than once"
            )));
        }
        index += 1;
    }
    Ok(serde_json::Value::Object(object))
}

fn parse_capture_params(
    args: &[String],
    target: serde_json::Value,
) -> Result<serde_json::Value, CliError> {
    let mut lines = 200_u64;
    let mut trim = false;
    let mut unwrap = false;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--lines" => {
                let Some(value) = args.get(index + 1) else {
                    return Err(CliError::usage("--lines requires a value"));
                };
                lines = value
                    .parse::<u64>()
                    .map_err(|_| CliError::usage("--lines must be an integer"))?;
                if !(1..=10_000).contains(&lines) {
                    return Err(CliError::usage("--lines must be from 1 to 10000"));
                }
                index += 2;
            }
            "--trim" => {
                trim = true;
                index += 1;
            }
            "--unwrap" => {
                unwrap = true;
                index += 1;
            }
            other => {
                return Err(CliError::usage(format!(
                    "unexpected capture option: {other}"
                )))
            }
        }
    }
    Ok(serde_json::json!({"lines": lines, "trim": trim, "target": target, "unwrap": unwrap}))
}

fn target_with_pane(target: serde_json::Value, pane: &str) -> Result<serde_json::Value, CliError> {
    let mut target = target.as_object().cloned().unwrap_or_default();
    if target.contains_key("pane") {
        return Err(CliError::usage(
            "use either the positional target or -p/--pane, not both",
        ));
    }
    target.insert("pane".into(), pane.into());
    Ok(serde_json::Value::Object(target))
}

fn target_with_tab(target: serde_json::Value, tab: &str) -> Result<serde_json::Value, CliError> {
    let mut target = target.as_object().cloned().unwrap_or_default();
    if target.contains_key("tab") {
        return Err(CliError::usage(
            "use either the positional tab target or -t/--tab, not both",
        ));
    }
    target.insert("tab".into(), tab.into());
    Ok(serde_json::Value::Object(target))
}

fn completion_script(shell: &str) -> Option<&'static str> {
    match shell {
        "bash" => Some(
            "_labonair() {\n  local cur=\"${COMP_WORDS[COMP_CWORD]}\"\n  COMPREPLY=( $(compgen -W 'help version api server config events ls new-tab split resize run send send-key capture focus zoom close rename wait do keymap resume completion' -- \"$cur\") )\n}\ncomplete -F _labonair labonair\n",
        ),
        "zsh" => Some(
            "#compdef labonair\n_arguments '1:command:(help version api server config events ls new-tab split resize run send send-key capture focus zoom close rename wait do keymap resume completion)' '*::argument:->args'\n",
        ),
        "fish" => Some(
            "complete -c labonair -f -a 'help version api server config events ls new-tab split resize run send send-key capture focus zoom close rename wait do keymap resume completion'\n",
        ),
        _ => None,
    }
}

fn parse_global_options(
    args: &[String],
) -> Result<(bool, Vec<String>, serde_json::Value, Option<String>), CliError> {
    let mut json = false;
    let mut space = None;
    let mut tab = None;
    let mut pane = None;
    let mut instance = None;
    let mut command = Vec::new();
    let mut index = 0;
    while let Some(argument) = args.get(index) {
        if argument == "--" {
            command.push(argument.clone());
            command.extend_from_slice(&args[index + 1..]);
            break;
        }
        match argument.as_str() {
            "--json" => {
                json = true;
                index += 1;
            }
            "-s" | "--space" | "-t" | "--tab" | "-p" | "--pane" | "--instance" => {
                let Some(value) = args.get(index + 1) else {
                    return Err(CliError::usage(format!("{argument} requires a value")));
                };
                match argument.as_str() {
                    "-s" | "--space" => space = Some(value.clone()),
                    "-t" | "--tab" => tab = Some(value.clone()),
                    "-p" | "--pane" => pane = Some(value.clone()),
                    "--instance" => instance = Some(value.clone()),
                    _ => unreachable!(),
                }
                index += 2;
            }
            _ => {
                command.push(argument.clone());
                index += 1;
            }
        }
    }
    let mut target = serde_json::Map::new();
    if let Some(space) = space {
        target.insert("space".into(), serde_json::Value::String(space));
    }
    if let Some(tab) = tab {
        target.insert("tab".into(), serde_json::Value::String(tab));
    }
    if let Some(pane) = pane {
        target.insert("pane".into(), serde_json::Value::String(pane));
    }
    Ok((json, command, serde_json::Value::Object(target), instance))
}

fn run_resume_report(args: &[String]) -> Result<(), CliError> {
    let mut pid = None;
    let mut cwd = None;
    let mut clear = false;
    let mut index = 0;
    while index < args.len() && args[index] != "--" {
        match args[index].as_str() {
            "--pid" => {
                let value = args
                    .get(index + 1)
                    .ok_or_else(|| CliError::usage("--pid requires a process id"))?;
                pid = value.parse::<u32>().ok().filter(|pid| *pid > 0);
                if pid.is_none() {
                    return Err(CliError::usage(
                        "--pid must be a positive 32-bit process id",
                    ));
                }
                index += 2;
            }
            "--cwd" => {
                cwd = Some(
                    args.get(index + 1)
                        .ok_or_else(|| CliError::usage("--cwd requires a path"))?
                        .clone(),
                );
                index += 2;
            }
            "--clear" => {
                clear = true;
                index += 1;
            }
            other => {
                return Err(CliError::usage(format!(
                    "unexpected resume report option: {other}"
                )))
            }
        }
    }
    if args.get(index).map(String::as_str) != Some("--") {
        return Err(CliError::usage(
            "usage: labonair resume report --pid PID [--cwd DIR] [--clear | -- PROGRAM ARG...]",
        ));
    }
    index += 1;
    let argv = args.get(index..).unwrap_or_default();
    if clear && !argv.is_empty() || !clear && argv.is_empty() {
        return Err(CliError::usage(
            "resume report requires exactly one of --clear or -- PROGRAM ARG...",
        ));
    }
    let token = std::env::var("OSC7577_TOKEN").map_err(|_| {
        CliError::failed("OSC7577_TOKEN is unavailable; run this command inside the target PTY")
    })?;
    let time = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| CliError::failed("system clock is before the Unix epoch"))?
        .as_secs();
    let report = labonair_terminal_core::resume_protocol::ResumeReport {
        pid: pid.ok_or_else(|| CliError::usage("--pid is required"))?,
        time,
        argv: (!clear).then(|| argv.to_vec()),
        cwd,
        clear,
    };
    let sequence = labonair_terminal_core::resume_protocol::build_resume_sequence(&report, &token)
        .map_err(CliError::usage)?;
    #[cfg(unix)]
    {
        use std::fs::OpenOptions;
        use std::io::Write;
        let mut tty = OpenOptions::new()
            .write(true)
            .open("/dev/tty")
            .map_err(|error| {
                CliError::failed(format!("could not open target terminal: {error}"))
            })?;
        tty.write_all(&sequence).map_err(|error| {
            CliError::failed(format!("could not report resume command: {error}"))
        })?;
    }
    #[cfg(not(unix))]
    return Err(CliError::failed(
        "OSC 7577 reporting is available on Unix terminals only",
    ));
    Ok(())
}

/// Report the wrapped process through the current PTY, then replace this
/// process with it so the reported PID remains the process PID. The token is
/// removed before exec so the wrapped program cannot pass it to its children.
fn run_resume_wrap(args: &[String]) -> Result<(), CliError> {
    let argv = wrapped_program(args)?;
    let program = &argv[0];
    let cwd = std::env::current_dir()
        .map_err(|error| CliError::failed(format!("could not read current directory: {error}")))?;
    let mut report_args = vec![
        "--pid".into(),
        std::process::id().to_string(),
        "--cwd".into(),
    ];
    report_args.push(cwd.to_string_lossy().into_owned());
    report_args.push("--".into());
    report_args.extend(argv.iter().cloned());
    run_resume_report(&report_args)?;

    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let error = std::process::Command::new(program)
            .args(&argv[1..])
            .env_remove("OSC7577_TOKEN")
            .exec();
        Err(CliError::failed(format!(
            "could not start wrapped program {program:?}: {error}"
        )))
    }
    #[cfg(not(unix))]
    {
        Err(CliError::failed(
            "OSC 7577 resume wrapping is available on Unix only",
        ))
    }
}

fn wrapped_program(args: &[String]) -> Result<&[String], CliError> {
    let usage = || CliError::usage("usage: labonair resume wrap -- PROGRAM ARG...");
    let Some(separator) = args.iter().position(|arg| arg == "--") else {
        return Err(usage());
    };
    let argv = &args[separator + 1..];
    if argv.first().is_none_or(String::is_empty) {
        return Err(usage());
    }
    Ok(argv)
}

fn run_skill_command(args: &[String], json: bool) -> Result<(), CliError> {
    use agent_skill::{Agent, SkillEnvironment};
    let Some(action) = args.first().map(String::as_str) else {
        return Err(CliError::usage(
            "usage: labonair skill setup|status|remove|show [--agent claude|codex|all] [--dry-run] [--project] [--force] [--json]",
        ));
    };
    if action == "show" {
        if args.len() != 1 {
            return Err(CliError::usage("usage: labonair skill show [--json]"));
        }
        if json {
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "name": "labonair",
                    "content": agent_skill::SKILL_TEXT
                }))
                .map_err(|error| CliError::failed(error.to_string()))?
            );
        } else {
            print!("{}", agent_skill::SKILL_TEXT);
        }
        return Ok(());
    }
    if !matches!(action, "setup" | "status" | "remove") {
        return Err(CliError::usage(format!(
            "unknown skill action {action:?}; expected setup, status, remove, or show"
        )));
    }
    let mut agents = vec![Agent::Claude, Agent::Codex];
    let mut dry_run = false;
    let mut project = false;
    let mut force = false;
    let mut index = 1;
    while index < args.len() {
        match args[index].as_str() {
            "--agent" => {
                let value = args
                    .get(index + 1)
                    .ok_or_else(|| CliError::usage("--agent requires claude, codex, or all"))?;
                agents = match value.as_str() {
                    "all" => vec![Agent::Claude, Agent::Codex],
                    "claude" => vec![Agent::Claude],
                    "codex" => vec![Agent::Codex],
                    other => {
                        return Err(CliError::usage(format!(
                            "unsupported agent {other:?}; choose claude, codex, or all"
                        )))
                    }
                };
                index += 2;
            }
            "--dry-run" => {
                dry_run = true;
                index += 1;
            }
            "--project" => {
                project = true;
                index += 1;
            }
            "--force" => {
                force = true;
                index += 1;
            }
            other => {
                return Err(CliError::usage(format!(
                    "unexpected skill option {other:?}"
                )))
            }
        }
    }
    if force && action != "setup" {
        return Err(CliError::usage("--force is supported only by skill setup"));
    }
    let current = std::env::current_dir()
        .map_err(|error| CliError::failed(format!("could not read current directory: {error}")))?;
    let project_root = if project {
        find_project_root(&current)
    } else {
        current
    };
    let environment = SkillEnvironment::from_process(project_root)
        .map_err(|error| CliError::failed(error.to_string()))?;
    let targets = environment
        .targets(project, &agents)
        .map_err(|error| CliError::failed(error.to_string()))?;
    let result = match action {
        "setup" => agent_skill::setup(&targets, force, dry_run),
        "remove" => agent_skill::remove(&targets, dry_run),
        _ => targets,
    };
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&result)
                .map_err(|error| CliError::failed(error.to_string()))?
        );
    } else {
        for target in result {
            println!(
                "{}\t{}\t{}",
                target.agent.as_str(),
                target.status.as_str(),
                target.path.display()
            );
        }
    }
    Ok(())
}

fn find_project_root(start: &std::path::Path) -> PathBuf {
    let mut current = start;
    loop {
        if current.join(".git").exists() {
            return current.to_owned();
        }
        let Some(parent) = current.parent() else {
            return start.to_owned();
        };
        current = parent;
    }
}

fn default_settings_path() -> PathBuf {
    labonair_filesystem::paths::config_dir().join(labonair_settings_json::config_file::CONFIG_FILE)
}

fn check_settings(path: &std::path::Path, json: bool) -> Result<(), CliError> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| CliError::failed(format!("could not read {}: {error}", path.display())))?;
    let parsed = jsonc_parser::parse_to_serde_value(&text, &Default::default())
        .map_err(|error| CliError::failed(format!("{}: invalid JSONC: {error}", path.display())))?;
    if !parsed.as_ref().is_some_and(serde_json::Value::is_object) {
        return Err(CliError::failed(format!(
            "{}: settings root must be an object",
            path.display()
        )));
    }
    let (_, errors) = labonair_settings_content::parse(&text);
    if errors.is_empty() {
        if json {
            println!("{}", serde_json::json!({"valid": true, "path": path}));
        } else {
            println!("{}: valid", path.display());
        }
        Ok(())
    } else {
        if json {
            println!(
                "{}",
                serde_json::json!({"valid": false, "errors": errors.iter().map(|error| serde_json::json!({"area": error.area, "message": error.message})).collect::<Vec<_>>()})
            );
        } else {
            for error in errors {
                eprintln!("{}: {}", error.area, error.message);
            }
        }
        Err(CliError::failed("settings validation failed"))
    }
}

fn control_dir() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("Labonair")
        .join("control")
}

async fn socket_is_live(path: &std::path::Path) -> bool {
    let Ok(mut client) = ControlClient::connect(path, "labonair-discovery").await else {
        return false;
    };
    client
        .call("server.version", serde_json::json!({}))
        .await
        .is_ok()
}

async fn resolve_socket_path(instance: Option<&str>) -> Result<PathBuf, CliError> {
    if let Some(instance) = instance {
        if instance.is_empty() || !instance.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(CliError::usage("--instance must be a process id"));
        }
        let path = control_dir().join(format!("c-{instance}.sock"));
        if socket_is_live(&path).await {
            return Ok(path);
        }
        return Err(CliError::unreachable(format!(
            "no live Labonair instance with pid {instance}"
        )));
    }

    if let Some(path) = std::env::var_os("LABONAIR_SOCKET").map(PathBuf::from) {
        if socket_is_live(&path).await {
            return Ok(path);
        }
    }

    let directory = control_dir();
    let mut candidates = std::fs::read_dir(&directory)
        .ok()
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| {
                    name == "c.sock" || (name.starts_with("c-") && name.ends_with(".sock"))
                })
        })
        .collect::<Vec<_>>();
    candidates.sort();
    let mut live = Vec::new();
    for path in candidates {
        if socket_is_live(&path).await {
            live.push(path);
        }
    }
    match live.as_slice() {
        [path] => Ok(path.clone()),
        [] => Ok(std::env::var_os("LABONAIR_SOCKET")
            .map(PathBuf::from)
            .unwrap_or_else(|| directory.join("c.sock"))),
        paths => {
            let instances = paths
                .iter()
                .filter_map(|path| {
                    path.file_name()?
                        .to_str()?
                        .strip_prefix("c-")?
                        .strip_suffix(".sock")
                })
                .collect::<Vec<_>>()
                .join(", ");
            Err(CliError::usage(format!("multiple Labonair instances are live (pids: {instances}); select one with --instance PID")))
        }
    }
}

const HELP: &str = "Labonair CLI\n\nUSAGE:\n  labonair ls | version\n  labonair new-tab [--cwd DIR] [--label L] [--focus=false] [-- CMD...]\n  labonair split --right|--left|--up|--down [--ratio PCT] [--cwd DIR] [-- CMD...]\n  labonair resize --right|--left|--up|--down [--amount=FRACTION]\n  labonair run [--wait] [--keep-open] [--cwd DIR] -- CMD...\n  labonair send [TEXT | -] | send-key KEY... | capture [--lines N] [--trim] [--unwrap]\n  labonair focus TARGET | zoom [--on|--off] | close TARGET | rename LABEL\n  labonair wait [--for DURATION] TARGET\n  labonair do COMMAND::Name [key=value...] [--args JSON]\n  labonair events [--all] [--filter NAME]\n  labonair api list [-q] | describe METHOD | call METHOD [JSON|@FILE|-]\n  labonair config check [PATH] | reload\n  labonair keymap | resume list | resume clear SESSION OWNER_PID\n  labonair resume report --pid PID [--cwd DIR] [--clear | -- PROGRAM ARG...]\n  labonair resume wrap -- PROGRAM ARG...\n  labonair skill setup|status|remove|show [--agent claude|codex|all] [--dry-run] [--project] [--force]\n  labonair completion bash|zsh|fish\n\nGLOBAL OPTIONS: --json, -s/--space, -t/--tab, -p/--pane, --instance PID\n";

#[cfg(test)]
mod tests {
    use super::*;

    fn cli_output_golden(name: &str, ordered: bool) -> String {
        let outputs: serde_json::Value =
            serde_json::from_str(include_str!("../tests/golden/control-cli-output.json"))
                .expect("CLI output goldens");
        let variant = match (name, ordered) {
            ("keymap", true) => "keymap_preserved_order",
            ("keymap", false) => "keymap_sorted",
            ("resume_list", true) => "resume_list_preserved_order",
            ("resume_list", false) => "resume_list_sorted",
            ("config_reload", true) => "config_reload_preserved_order",
            ("config_reload", false) => "config_reload_sorted",
            _ => name,
        };
        outputs[variant]
            .as_str()
            .expect("named CLI output golden")
            .to_owned()
    }

    fn serde_json_preserves_object_order() -> bool {
        let object = serde_json::json!({"second": 2, "first": 1});
        object
            .as_object()
            .and_then(|object| object.keys().next().map(String::as_str))
            == Some("second")
    }

    #[test]
    fn the_default_settings_path_is_the_apps_config_file() {
        let path = default_settings_path();
        assert!(path.starts_with(labonair_filesystem::paths::config_dir()));
        #[cfg(not(target_os = "windows"))]
        assert!(path.ends_with(".config/labonair/config.json"), "{path:?}");
    }

    #[test]
    fn resume_wrap_requires_program_and_preserves_argument_vector() {
        let args = [
            "--".into(),
            "claude".into(),
            "--resume".into(),
            "session id".into(),
        ];
        assert_eq!(
            wrapped_program(&args).expect("wrapped argv"),
            &["claude", "--resume", "session id"]
        );
        assert!(wrapped_program(&[]).is_err());
        assert!(wrapped_program(&["--".into()]).is_err());
    }

    #[test]
    fn dispatch_preserves_gui_start_and_routes_cli() {
        assert_eq!(
            dispatch(Vec::<String>::new()).expect("dispatch"),
            Dispatch::StartApp
        );
        assert_eq!(
            dispatch(["--safe-mode"]).expect("dispatch"),
            Dispatch::StartApp
        );
        assert_eq!(
            dispatch(["-psn_0_123"]).expect("dispatch"),
            Dispatch::StartApp
        );
        assert_eq!(
            dispatch(["api", "list"]).expect("dispatch"),
            Dispatch::RunCli(vec!["api".into(), "list".into()])
        );
        assert_eq!(
            dispatch(["-p", "watch", "--json", "do", "pane::SendText"])
                .expect("dispatch with global options"),
            Dispatch::RunCli(vec![
                "-p".into(),
                "watch".into(),
                "--json".into(),
                "do".into(),
                "pane::SendText".into()
            ])
        );
        assert!(matches!(
            dispatch(["ls"]).expect("dispatch"),
            Dispatch::RunCli(_)
        ));
        assert!(dispatch(["--unknown"]).is_err());
    }

    #[test]
    fn global_target_options_are_parsed_anywhere_before_the_separator() {
        let args = [
            "do".to_string(),
            "tab::NewTerminal".to_string(),
            "--pane".to_string(),
            "terminal".to_string(),
            "--json".to_string(),
        ];
        let (json, command, target, _instance) =
            parse_global_options(&args).expect("parse options");
        assert!(json);
        assert_eq!(command, ["do", "tab::NewTerminal"]);
        assert_eq!(target["pane"], "terminal");
    }

    #[test]
    fn run_cli_preserves_argv_and_instance_selection() {
        let args = [
            "--instance".to_owned(),
            "4242".to_owned(),
            "run".to_owned(),
            "--wait".to_owned(),
            "--keep-open".to_owned(),
            "--".to_owned(),
            "tool with spaces".to_owned(),
            "--flag".to_owned(),
        ];
        let (json, command, target, instance) = parse_global_options(&args).expect("parse");
        assert!(!json);
        assert_eq!(
            command,
            [
                "run",
                "--wait",
                "--keep-open",
                "--",
                "tool with spaces",
                "--flag"
            ]
        );
        assert_eq!(instance.as_deref(), Some("4242"));
        assert!(target.as_object().expect("target").is_empty());
        let params = parse_run_params(&command[1..], target).expect("run params");
        assert_eq!(params["wait"], true);
        assert_eq!(params["args"]["argv"][1], "__exec");
        assert_eq!(params["args"]["argv"][3], "--");
        assert_eq!(params["args"]["argv"][4], "tool with spaces");
        assert_eq!(params["args"]["argv"][5], "--flag");
    }

    #[test]
    fn do_command_requires_an_object_for_arguments() {
        let error = run_inner(&[
            "do".into(),
            "tab::NewTerminal".into(),
            "--args".into(),
            "[]".into(),
        ])
        .expect_err("array args rejected");
        assert!(error.to_string().contains("JSON object"));
    }

    #[test]
    fn ls_capture_resize_map_to_commands() {
        let target = serde_json::json!({"pane":"build"});
        assert_eq!(
            control_method(&["ls".into()]).expect("ls method"),
            "command.run"
        );
        assert_eq!(
            command_request(&["ls".into()], target.clone()).expect("ls request"),
            Some(serde_json::json!({"command":"pane::List","args":{},"target":{"pane":"build"}}))
        );
        assert_eq!(
            command_request(
                &["capture".into(), "--lines".into(), "10".into()],
                target.clone(),
            )
            .expect("capture request"),
            Some(
                serde_json::json!({"command":"pane::Capture","args":{"lines":10,"trim":false},"target":{"pane":"build"},"unwrap":false})
            )
        );
        assert_eq!(
            command_request(
                &["resize".into(), "--right".into(), "--amount=0.25".into()],
                target,
            )
            .expect("resize request"),
            Some(
                serde_json::json!({"command":"pane::ResizeRight","args":{"amount":0.25},"target":{"pane":"build"}})
            )
        );
    }

    #[test]
    fn ls_json_output_is_unchanged() {
        let value = serde_json::json!([{"id":"pane:abcd","label":"build"}]);
        assert_eq!(
            format_cli_output(true, Some("pane::List"), false, &value).expect("format"),
            cli_output_golden("ls_json", false)
        );
    }

    #[test]
    fn capture_text_output_is_unchanged() {
        let value = serde_json::json!({"pane":"pane:abcd","lines":["hello"],"text":"hello"});
        assert_eq!(
            format_cli_output(false, Some("pane::Capture"), false, &value).expect("format"),
            cli_output_golden("capture_text", false)
        );
    }

    #[test]
    fn keymap_output_is_unchanged() {
        let value = serde_json::json!([{"keystrokes":"cmd-k","command":"palette::Toggle"}]);
        assert_eq!(
            format_cli_output(false, Some("keymap::List"), false, &value).expect("format"),
            cli_output_golden("keymap", serde_json_preserves_object_order())
        );
    }

    #[test]
    fn resume_list_output_is_unchanged() {
        let value = serde_json::json!([{"session":7,"ownerPid":42,"program":"cargo"}]);
        assert_eq!(
            format_cli_output(false, Some("terminal::ListResumeReports"), false, &value)
                .expect("format"),
            cli_output_golden("resume_list", serde_json_preserves_object_order())
        );
    }

    #[test]
    fn config_reload_output_is_unchanged() {
        let value = serde_json::json!({"settings":"reloaded","keymap":"reloaded"});
        assert_eq!(
            format_cli_output(false, Some("config::Reload"), false, &value).expect("format"),
            cli_output_golden("config_reload", serde_json_preserves_object_order())
        );
    }

    #[test]
    fn terminal_creation_cli_maps_arguments_to_registered_commands() {
        let (command, args) = parse_terminal_creation(
            &[
                "--cwd".into(),
                "/tmp/work".into(),
                "--label".into(),
                "build".into(),
                "--".into(),
                "cargo".into(),
                "check".into(),
            ],
            false,
        )
        .expect("new tab parse");
        assert_eq!(command, "tab::NewTerminal");
        assert_eq!(args["cwd"], "/tmp/work");
        assert_eq!(args["label"], "build");
        assert_eq!(args["argv"], serde_json::json!(["cargo", "check"]));

        let (command, args) =
            parse_terminal_creation(&["--left".into(), "--ratio".into(), "0.4".into()], true)
                .expect("split parse");
        assert_eq!(command, "pane::SplitLeft");
        assert_eq!(args["ratio"], 0.4);
    }

    #[test]
    fn split_cli_requires_one_direction_and_rejects_bad_options() {
        assert!(parse_terminal_creation(&[], true).is_err());
        assert!(parse_terminal_creation(&["--left".into(), "--right".into()], true).is_err());
        assert!(parse_terminal_creation(&["--cwd".into()], false).is_err());
    }

    #[test]
    fn terminal_creation_accepts_focus_false_and_keeps_program_arguments() {
        let (_, args) = parse_terminal_creation(
            &[
                "--focus=false".into(),
                "--cwd".into(),
                "/tmp".into(),
                "--".into(),
                "echo".into(),
                "hello world".into(),
            ],
            false,
        )
        .expect("new tab args");
        assert_eq!(args["focus"], false);
        assert_eq!(args["cwd"], "/tmp");
        assert_eq!(args["argv"], serde_json::json!(["echo", "hello world"]));
    }

    #[test]
    fn do_arguments_support_key_value_and_json_object_forms() {
        assert_eq!(
            parse_command_args(&["cwd=/tmp".into(), "focus=false".into(), "count=3".into()])
                .expect("key values"),
            serde_json::json!({"cwd":"/tmp", "focus":false, "count":3})
        );
        assert!(parse_command_args(&["x=1".into(), "--args".into(), "{\"x\":2}".into()]).is_err());
        assert!(parse_command_args(&["not-a-pair".into()]).is_err());
    }

    #[test]
    fn capture_cli_parses_bounds_and_target() {
        let params = parse_capture_params(
            &["--lines".into(), "120".into(), "--trim".into()],
            serde_json::json!({"pane": "build"}),
        )
        .expect("capture options");
        assert_eq!(params["lines"], 120);
        assert_eq!(params["trim"], true);
        assert_eq!(params["target"]["pane"], "build");
        let unwrapped =
            parse_capture_params(&["--unwrap".into()], serde_json::json!({"pane":"build"}))
                .expect("capture unwrap option");
        assert_eq!(unwrapped["unwrap"], true);
        assert!(
            parse_capture_params(&["--lines".into(), "10001".into()], serde_json::json!({}))
                .is_err()
        );
    }

    #[test]
    fn resize_cli_requires_one_direction_and_bounds_amount() {
        let params = parse_resize_params(
            &["--left".into(), "--amount=0.25".into()],
            serde_json::json!({"pane":"build"}),
        )
        .expect("resize params");
        assert_eq!(params["direction"], "left");
        assert_eq!(params["amount"], 0.25);
        assert_eq!(params["target"]["pane"], "build");
        assert!(parse_resize_params(&[], serde_json::json!({})).is_err());
        assert!(
            parse_resize_params(&["--left".into(), "--right".into()], serde_json::json!({}))
                .is_err()
        );
        assert!(parse_resize_params(
            &["--left".into(), "--amount=2".into()],
            serde_json::json!({})
        )
        .is_err());
    }

    #[test]
    fn wait_cli_uses_the_terminal_wait_method() {
        let command = ["wait".to_owned(), "pane:abcd1234".to_owned()];
        assert_eq!(control_method(&command).expect("method"), "terminal.wait");
    }

    #[test]
    fn run_wait_uses_the_terminal_wait_method() {
        let command = [
            "run".to_owned(),
            "--wait".to_owned(),
            "--".to_owned(),
            "ls".to_owned(),
        ];
        assert_eq!(control_method(&command).expect("method"), "command.run");
        let (method, params) = run_wait_request("pane:abcd1234");
        assert_eq!(method, "terminal.wait");
        assert_eq!(params["target"]["pane"], "pane:abcd1234");
    }

    #[test]
    fn wait_cli_parses_target_and_bounded_duration() {
        let params = parse_wait_params(
            &["--for".into(), "2m".into(), "pane:abcd1234".into()],
            serde_json::json!({}),
        )
        .expect("wait params");
        assert_eq!(params["timeoutMs"], 120_000);
        assert_eq!(params["target"]["pane"], "pane:abcd1234");
        assert_eq!(parse_duration_ms("50ms").expect("milliseconds"), 50);
        assert!(parse_duration_ms("11m").is_err());
        assert!(parse_wait_params(&[], serde_json::json!({})).is_err());
    }

    #[test]
    fn positional_pane_target_cannot_conflict_with_global_pane_option() {
        assert_eq!(
            target_with_pane(serde_json::json!({"tab": "tab:a"}), "build").expect("target"),
            serde_json::json!({"tab": "tab:a", "pane": "build"})
        );
        assert!(target_with_pane(serde_json::json!({"pane": "first"}), "second").is_err());
    }

    #[test]
    fn completion_scripts_are_available_without_a_control_socket() {
        for shell in ["bash", "zsh", "fish"] {
            assert!(completion_script(shell).is_some());
        }
        assert!(completion_script("powershell").is_none());
    }

    #[test]
    fn control_errors_map_to_documented_exit_classes() {
        assert!(matches!(
            CliError::from_control(labonair_control::ClientError::Request(
                "ambiguous_target".into(),
                "multiple panes match".into()
            ))
            .kind,
            CliErrorKind::Target
        ));
        assert!(matches!(
            CliError::from_control(labonair_control::ClientError::Request(
                "denied".into(),
                "blocked host".into()
            ))
            .kind,
            CliErrorKind::Denied
        ));
        assert!(matches!(
            CliError::from_control(labonair_control::ClientError::Io(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "no socket"
            )))
            .kind,
            CliErrorKind::Unreachable
        ));
    }

    #[test]
    fn cli_json_argument_accepts_inline_and_file_input() {
        assert_eq!(
            parse_json_arg("{\"x\":1}").expect("inline"),
            serde_json::json!({"x":1})
        );
        let path = std::env::temp_dir().join(format!("labonair-cli-{}.json", std::process::id()));
        std::fs::write(&path, "{\"y\":2}").expect("write temp input");
        let input = format!("@{}", path.display());
        assert_eq!(
            parse_json_arg(&input).expect("file"),
            serde_json::json!({"y":2})
        );
        std::fs::remove_file(path).expect("remove temp input");
    }

    #[test]
    fn config_check_validates_temporary_jsonc_without_app_startup() {
        let path = std::env::temp_dir().join(format!(
            "labonair-settings-check-{}.json",
            std::process::id()
        ));
        std::fs::write(&path, "{\n // supported comment\n \"general\": {}\n}")
            .expect("write valid config");
        assert!(check_settings(&path, false).is_ok());
        std::fs::write(&path, "{ invalid").expect("write invalid config");
        assert!(check_settings(&path, false).is_err());
        std::fs::remove_file(path).expect("remove temporary config");
    }
}
