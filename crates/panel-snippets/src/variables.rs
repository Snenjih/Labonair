// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Snippet variable extraction/substitution, tags and the run log model.

use super::*;

/// A `${VAR_NAME}` (or `${VAR_NAME:-default}`) placeholder found in a command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnippetVariable {
    pub name: String,
    pub default_value: Option<String>,
}

/// Shell / POSIX environment variable names excluded from placeholder
/// extraction even though they match the `${UPPER_SNAKE_CASE}` pattern: a user
/// writing `${PATH}` almost always wants the real shell variable, not a prompt.
pub(super) const SHELL_RESERVED_VAR_NAMES: &[&str] = &[
    "PATH",
    "HOME",
    "USER",
    "LOGNAME",
    "SHELL",
    "PWD",
    "OLDPWD",
    "TERM",
    "TMPDIR",
    "TZ",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "DISPLAY",
    "MAIL",
    "EDITOR",
    "VISUAL",
    "CDPATH",
    "PS1",
    "PS2",
    "PS3",
    "PS4",
    "IFS",
    "RANDOM",
    "SECONDS",
    "LINENO",
    "PPID",
    "UID",
    "EUID",
    "SHLVL",
    "HISTFILE",
    "HISTSIZE",
    "HISTCONTROL",
    "BASH",
    "BASH_VERSION",
    "ZSH_VERSION",
    "FUNCNAME",
    "OSTYPE",
    "HOSTTYPE",
    "MACHTYPE",
    "SSH_AUTH_SOCK",
    "SSH_AGENT_PID",
    "SSH_CONNECTION",
    "SSH_CLIENT",
    "SSH_TTY",
];

/// One matched `${…}` occurrence: byte range in the source, name, optional
/// default. Hand-rolled scanner replacing the JS regex
/// `/\$\{([A-Z_][A-Z0-9_]*)(?::-([^}]*))?\}/g` (no `regex` dep in this crate).
pub(super) struct VarMatch {
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) name: String,
    pub(super) default_value: Option<String>,
}

pub(super) fn scan_variables(command: &str) -> Vec<VarMatch> {
    let bytes = command.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i + 1 < bytes.len() {
        if bytes[i] != b'$' || bytes[i + 1] != b'{' {
            i += 1;
            continue;
        }
        let start = i;
        let name_start = i + 2;
        let mut j = name_start;
        let is_head = |b: u8| b.is_ascii_uppercase() || b == b'_';
        let is_tail = |b: u8| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_';
        if j >= bytes.len() || !is_head(bytes[j]) {
            i += 1;
            continue;
        }
        j += 1;
        while j < bytes.len() && is_tail(bytes[j]) {
            j += 1;
        }
        let name = command[name_start..j].to_string();
        if j < bytes.len() && bytes[j] == b'}' {
            out.push(VarMatch {
                start,
                end: j + 1,
                name,
                default_value: None,
            });
            i = j + 1;
            continue;
        }
        if j + 1 < bytes.len() && bytes[j] == b':' && bytes[j + 1] == b'-' {
            let d_start = j + 2;
            let mut k = d_start;
            while k < bytes.len() && bytes[k] != b'}' {
                k += 1;
            }
            if k < bytes.len() {
                out.push(VarMatch {
                    start,
                    end: k + 1,
                    name,
                    default_value: Some(command[d_start..k].to_string()),
                });
                i = k + 1;
                continue;
            }
        }
        i += 1;
    }
    out
}

/// Extracts the unique `${VAR_NAME}` / `${VAR_NAME:-default}` placeholders from
/// a command, in first-occurrence order. Duplicates collapse to their first
/// occurrence (its default wins); reserved shell names are skipped.
pub fn extract_snippet_variables(command: &str) -> Vec<SnippetVariable> {
    let mut out: Vec<SnippetVariable> = Vec::new();
    for m in scan_variables(command) {
        if SHELL_RESERVED_VAR_NAMES.contains(&m.name.as_str()) {
            continue;
        }
        if out.iter().any(|v| v.name == m.name) {
            continue;
        }
        out.push(SnippetVariable {
            name: m.name,
            default_value: m.default_value,
        });
    }
    out
}

/// Substitutes resolved values back into a command. Placeholders whose name is
/// absent from `values` (reserved names, or anything not prompted) are left
/// untouched. This is a raw textual replacement (no shell-quoting).
pub fn substitute_snippet_variables(command: &str, values: &HashMap<String, String>) -> String {
    let matches = scan_variables(command);
    if matches.is_empty() {
        return command.to_string();
    }
    let mut result = String::with_capacity(command.len());
    let mut cursor = 0;
    for m in matches {
        result.push_str(&command[cursor..m.start]);
        match values.get(&m.name) {
            Some(v) => result.push_str(v),
            None => result.push_str(&command[m.start..m.end]),
        }
        cursor = m.end;
    }
    result.push_str(&command[cursor..]);
    result
}

/// Parses a snippet's `tags` column (a JSON array string) into a `Vec<String>`.
/// Any non-array / invalid JSON yields an empty vec.
pub fn parse_tags(tags_json: Option<&str>) -> Vec<String> {
    let Some(raw) = tags_json.filter(|s| !s.is_empty()) else {
        return Vec::new();
    };
    serde_json::from_str::<Vec<String>>(raw).unwrap_or_default()
}

/// Serializes tags back to a JSON array string, or `None` when empty.
pub fn serialize_tags(tags: &[String]) -> Option<String> {
    if tags.is_empty() {
        return None;
    }
    serde_json::to_string(tags).ok()
}

pub(super) fn new_run_id() -> String {
    format!("run_{}_{}", now_millis(), uuid::Uuid::new_v4().simple())
}

pub(super) fn complete_run(
    completion: Option<tokio::sync::oneshot::Sender<labonair_commands::CommandResult>>,
    result: labonair_commands::CommandResult,
) -> Option<labonair_commands::CommandResult> {
    if let Some(completion) = completion {
        let _ = completion.send(result.clone());
    }
    Some(result)
}

// ── Run log ─────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunStatus {
    Running,
    Done,
    Error,
    Cancelled,
}

#[derive(Debug, Clone)]
pub struct RunLine {
    pub data: String,
    pub is_err: bool,
}

/// One recorded snippet execution.
#[derive(Debug, Clone)]
pub struct SnippetRunLog {
    pub run_id: String,
    pub snippet_name: String,
    pub started_at: i64,
    pub status: RunStatus,
    pub exit_code: Option<i32>,
    pub lines: Vec<RunLine>,
}

/// Newest-first, capped at 50 entries.
pub(super) fn push_run_log(logs: &mut Vec<SnippetRunLog>, log: SnippetRunLog) {
    logs.insert(0, log);
    logs.truncate(50);
}
