//! Validation and execution of the host calls a user script may request.

use std::io::Read;

use labonair_commands_core::CommandTarget;

use crate::ScriptHostRequest;

/// Validates a `workspace.list` host request.
pub fn script_workspace_list_kind(params: &serde_json::Value) -> Result<&'static str, String> {
    let object = params
        .as_object()
        .ok_or_else(|| "workspace list request must be an object".to_owned())?;
    if object.len() != 1 || !object.contains_key("kind") {
        return Err("workspace list request accepts only kind".into());
    }
    match object.get("kind").and_then(serde_json::Value::as_str) {
        Some("pane") => Ok("pane"),
        Some("tab") => Ok("tab"),
        Some("space") => Ok("space"),
        _ => Err("workspace list kind must be pane, tab, or space".into()),
    }
}

/// Validates a `process.exec` host request.
pub fn script_exec_args(
    params: &serde_json::Value,
) -> Result<(Vec<String>, Option<std::path::PathBuf>, std::time::Duration), String> {
    let object = params
        .as_object()
        .ok_or_else(|| "script process request must be an object".to_owned())?;
    if object
        .keys()
        .any(|key| !["argv", "cwd", "timeout_ms"].contains(&key.as_str()))
    {
        return Err("script process request has unexpected fields".into());
    }
    let values = object
        .get("argv")
        .and_then(serde_json::Value::as_array)
        .filter(|argv| !argv.is_empty() && argv.len() <= 256)
        .ok_or_else(|| "script process argv must contain 1 to 256 strings".to_owned())?;
    let argv = values
        .iter()
        .map(|value| {
            value
                .as_str()
                .filter(|value| value.len() <= 32 * 1024)
                .map(str::to_owned)
                .ok_or_else(|| {
                    "script process argv entries must be strings under 32 KiB".to_owned()
                })
        })
        .collect::<Result<Vec<_>, _>>()?;
    if argv[0].trim().is_empty() {
        return Err("script process executable cannot be empty".into());
    }
    let cwd = match object.get("cwd") {
        None | Some(serde_json::Value::Null) => None,
        Some(serde_json::Value::String(path)) if !path.is_empty() && path.len() <= 4096 => {
            let path = std::path::PathBuf::from(path);
            let path = if path.is_absolute() {
                path
            } else {
                std::env::current_dir()
                    .map_err(|error| error.to_string())?
                    .join(path)
            };
            let path = path.canonicalize().map_err(|error| error.to_string())?;
            if !path.is_dir() {
                return Err("script process cwd must be a directory".into());
            }
            Some(path)
        }
        _ => return Err("script process cwd is invalid".into()),
    };
    let timeout_ms = object
        .get("timeout_ms")
        .and_then(serde_json::Value::as_u64)
        .filter(|timeout| (100..=25_000).contains(timeout))
        .ok_or_else(|| "script process timeout must be between 100 and 25000 ms".to_owned())?;
    Ok((argv, cwd, std::time::Duration::from_millis(timeout_ms)))
}

/// Runs the validated command, killing its process group on cancel or timeout.
pub fn run_script_process(
    request: &ScriptHostRequest,
    argv: &[String],
    cwd: Option<&std::path::Path>,
    timeout: std::time::Duration,
) -> Result<serde_json::Value, String> {
    use std::process::{Command, Stdio};
    const OUTPUT_LIMIT: usize = 1024 * 1024;
    let mut command = Command::new(&argv[0]);
    command
        .args(&argv[1..])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    let mut child = command.spawn().map_err(|error| error.to_string())?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "stdout pipe unavailable".to_owned())?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| "stderr pipe unavailable".to_owned())?;
    let stdout_reader = std::thread::spawn(move || read_capped_output(stdout, OUTPUT_LIMIT));
    let stderr_reader = std::thread::spawn(move || read_capped_output(stderr, OUTPUT_LIMIT));
    let deadline = std::time::Instant::now() + timeout;
    let status = loop {
        if request.is_cancelled() {
            terminate_script_process(&mut child);
            return Err("script process cancelled with its callback".into());
        }
        if let Some(status) = child.try_wait().map_err(|error| error.to_string())? {
            #[cfg(unix)]
            terminate_script_process(&mut child);
            break status;
        }
        if std::time::Instant::now() >= deadline {
            terminate_script_process(&mut child);
            return Err("script process timed out".into());
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    let (stdout, stdout_truncated) = stdout_reader
        .join()
        .map_err(|_| "stdout reader failed".to_owned())?;
    let (stderr, stderr_truncated) = stderr_reader
        .join()
        .map_err(|_| "stderr reader failed".to_owned())?;
    Ok(serde_json::json!({
        "success": status.success(),
        "code": status.code(),
        "stdout": String::from_utf8_lossy(&stdout),
        "stderr": String::from_utf8_lossy(&stderr),
        "output_truncated": stdout_truncated || stderr_truncated,
    }))
}

fn terminate_script_process(child: &mut std::process::Child) {
    #[cfg(unix)]
    unsafe {
        let process_group = -(child.id() as i32);
        let _ = libc::kill(process_group, libc::SIGKILL);
    }
    let _ = child.kill();
    let _ = child.wait();
}

fn read_capped_output(mut reader: impl Read, limit: usize) -> (Vec<u8>, bool) {
    let mut output = Vec::with_capacity(limit.min(8192));
    let mut buffer = [0; 8192];
    let mut truncated = false;
    loop {
        match reader.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(read) => {
                let remaining = limit.saturating_sub(output.len());
                truncated |= read > remaining;
                output.extend_from_slice(&buffer[..read.min(remaining)]);
            }
        }
    }
    (output, truncated)
}

/// Validates a `command.invoke` host request.
pub fn script_command_args(
    params: &serde_json::Value,
) -> Result<(String, serde_json::Value, CommandTarget), String> {
    let object = params
        .as_object()
        .ok_or_else(|| "script command request must be an object".to_owned())?;
    if object
        .keys()
        .any(|key| !["command", "args", "target"].contains(&key.as_str()))
    {
        return Err("script command request has unexpected fields".into());
    }
    let command = object
        .get("command")
        .and_then(serde_json::Value::as_str)
        .filter(|command| !command.trim().is_empty() && command.len() <= 128)
        .ok_or_else(|| "script command name is invalid".to_owned())?
        .to_owned();
    let args = object
        .get("args")
        .cloned()
        .unwrap_or_else(|| serde_json::json!({}));
    if !args.is_object() {
        return Err("script command arguments must be an object".into());
    }
    let target_value = object
        .get("target")
        .cloned()
        .unwrap_or_else(|| serde_json::json!({}));
    let target_object = target_value
        .as_object()
        .ok_or_else(|| "script command target must be an object".to_owned())?;
    if target_object
        .keys()
        .any(|key| !["space", "tab", "pane"].contains(&key.as_str()))
    {
        return Err("script command target has unexpected fields".into());
    }
    let parse_id = |name: &str| -> Result<Option<String>, String> {
        match target_object.get(name) {
            None | Some(serde_json::Value::Null) => Ok(None),
            Some(serde_json::Value::String(value))
                if !value.trim().is_empty() && value.len() <= 256 =>
            {
                Ok(Some(value.clone()))
            }
            _ => Err(format!("script command target `{name}` is invalid")),
        }
    };
    Ok((
        command,
        args,
        CommandTarget {
            space: parse_id("space")?,
            tab: parse_id("tab")?,
            pane: parse_id("pane")?,
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_command_bridge_validates_args_and_explicit_targets() {
        let (command, args, target) = script_command_args(&serde_json::json!({
            "command": "pane::Capture",
            "args": {"lines": 20},
            "target": {"pane": "pane:1234"}
        }))
        .expect("valid command request");
        assert_eq!(command, "pane::Capture");
        assert_eq!(args, serde_json::json!({"lines": 20}));
        assert_eq!(target.pane.as_deref(), Some("pane:1234"));

        assert!(script_command_args(&serde_json::json!({
            "command": "pane::Capture",
            "args": [],
            "target": {}
        }))
        .is_err());
        assert!(script_command_args(&serde_json::json!({
            "command": "pane::Capture",
            "args": {},
            "target": {"pane": "pane:1234", "secret": "value"}
        }))
        .is_err());
    }

    #[test]
    fn script_exec_bridge_accepts_only_bounded_argv_requests() {
        let (argv, cwd, timeout) = script_exec_args(&serde_json::json!({
            "argv": ["git", "status", "--short"],
            "cwd": null,
            "timeout_ms": 1000
        }))
        .expect("valid argv request");
        assert_eq!(argv, ["git", "status", "--short"]);
        assert!(cwd.is_none());
        assert_eq!(timeout, std::time::Duration::from_secs(1));

        assert!(script_exec_args(&serde_json::json!({
            "argv": "git status",
            "cwd": null,
            "timeout_ms": 1000
        }))
        .is_err());
        assert!(script_exec_args(&serde_json::json!({
            "argv": ["git"],
            "cwd": null,
            "timeout_ms": 30000
        }))
        .is_err());
        assert!(script_exec_args(&serde_json::json!({
            "argv": ["git"],
            "cwd": null,
            "timeout_ms": 1000,
            "shell": true
        }))
        .is_err());
    }

    #[test]
    fn script_workspace_list_bridge_rejects_unexpected_fields() {
        assert_eq!(
            script_workspace_list_kind(&serde_json::json!({"kind":"pane"})),
            Ok("pane")
        );
        assert!(script_workspace_list_kind(&serde_json::json!({
            "kind":"pane",
            "target":{"pane":"pane:1234"}
        }))
        .is_err());
        assert!(script_workspace_list_kind(&serde_json::json!({"kind":"host"})).is_err());
    }

    #[test]
    fn script_process_output_is_capped_and_reports_truncation() {
        let input = std::io::Cursor::new(b"0123456789".to_vec());
        let (output, truncated) = read_capped_output(input, 6);
        assert_eq!(output, b"012345");
        assert!(truncated);
        let (output, truncated) = read_capped_output(std::io::Cursor::new(b"123".to_vec()), 6);
        assert_eq!(output, b"123");
        assert!(!truncated);
    }

    #[cfg(unix)]
    #[test]
    fn script_process_reports_output_and_times_out() {
        let (request, _reply) = ScriptHostRequest::for_test("process.exec");
        let result = run_script_process(
            &request,
            &[
                "/bin/sh".into(),
                "-c".into(),
                "printf out; printf err >&2".into(),
            ],
            None,
            std::time::Duration::from_secs(5),
        )
        .expect("process runs");
        assert_eq!(result["stdout"], "out");
        assert_eq!(result["stderr"], "err");
        assert_eq!(result["success"], true);
        assert_eq!(
            run_script_process(
                &request,
                &["/bin/sleep".into(), "5".into()],
                None,
                std::time::Duration::from_millis(100),
            ),
            Err("script process timed out".to_owned())
        );
        request.cancel();
        assert!(run_script_process(
            &request,
            &["/bin/sleep".into(), "5".into()],
            None,
            std::time::Duration::from_secs(5),
        )
        .is_err());
    }
}
