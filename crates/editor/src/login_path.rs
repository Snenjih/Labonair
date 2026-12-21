// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The `PATH` a terminal would give a language server.
//!
//! An app started from Finder or the Dock inherits a minimal `PATH`, so tools
//! installed through Homebrew, npm or mise are invisible. The user's login
//! shell knows the full one.

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use tokio::process::Command;

const START: &str = "__LABONAIR_PATH_START__";
const END: &str = "__LABONAIR_PATH_END__";
const TIMEOUT: Duration = Duration::from_secs(5);

/// The process `PATH` followed by the login shell's entries that it lacks.
/// Without a usable login shell the process `PATH` alone is returned.
pub(crate) async fn search_path() -> Option<OsString> {
    let process = std::env::var_os("PATH");
    let Some(shell_path) = login_shell_path().await else {
        return process;
    };
    Some(merge(process.as_deref(), &shell_path))
}

fn merge(process: Option<&std::ffi::OsStr>, shell: &std::ffi::OsStr) -> OsString {
    let mut entries: Vec<PathBuf> = process
        .map(|p| std::env::split_paths(p).collect())
        .unwrap_or_default();
    for entry in std::env::split_paths(shell) {
        if !entries.contains(&entry) {
            entries.push(entry);
        }
    }
    std::env::join_paths(entries).unwrap_or_else(|_| shell.to_owned())
}

async fn login_shell_path() -> Option<OsString> {
    let shell = std::env::var_os("SHELL").unwrap_or_else(|| "/bin/zsh".into());
    let script = format!("printf '%s%s%s' {START} \"$PATH\" {END}");
    let mut command = Command::new(shell);
    command
        .args(["-l", "-i", "-c", &script])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let output = match tokio::time::timeout(TIMEOUT, command.output()).await {
        Ok(Ok(output)) if output.status.success() => output,
        Ok(Ok(output)) => {
            tracing::debug!(status = %output.status, "login shell PATH lookup failed");
            return None;
        }
        Ok(Err(error)) => {
            tracing::debug!(%error, "login shell could not be started");
            return None;
        }
        Err(_) => {
            tracing::debug!("login shell PATH lookup timed out");
            return None;
        }
    };
    parse(&String::from_utf8_lossy(&output.stdout)).map(OsString::from)
}

/// Shell start-up files may print before the marker; only the text between
/// the markers is the `PATH`.
fn parse(stdout: &str) -> Option<&str> {
    let start = stdout.rfind(START)? + START.len();
    let end = start + stdout[start..].find(END)?;
    Some(&stdout[start..end]).filter(|path| !path.is_empty())
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        reason = "test code: a panic is the failure signal"
    )]

    use super::*;

    #[test]
    fn noise_around_the_markers_is_ignored() {
        let out = format!("welcome\n{START}/opt/homebrew/bin:/usr/bin{END}\n");
        assert_eq!(parse(&out), Some("/opt/homebrew/bin:/usr/bin"));
        assert_eq!(parse("no markers"), None);
        assert_eq!(parse(&format!("{START}{END}")), None);
    }

    #[test]
    fn shell_entries_follow_the_process_entries_without_duplicates() {
        let merged = merge(
            Some("/usr/bin:/bin".as_ref()),
            "/opt/homebrew/bin:/usr/bin".as_ref(),
        );
        assert_eq!(merged, OsString::from("/usr/bin:/bin:/opt/homebrew/bin"));
    }

    #[tokio::test]
    async fn the_login_shell_of_this_machine_yields_a_path() {
        let path = login_shell_path().await.unwrap();
        assert!(std::env::split_paths(&path).any(|dir| dir.is_absolute()));
    }
}
