// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Persisted terminal scrollback owned by the terminal capability.
//!
//! Local terminal sessions save their plain-text ANSI history as compressed
//! files under the application data directory. Workspace/session orchestration
//! supplies the stable pane id and retention policy; this module owns the file
//! format, size limits, and cleanup rules.

use flate2::{read::GzDecoder, write::GzEncoder, Compression};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

const MAX_UNCOMPRESSED_BYTES: usize = 10 * 1024 * 1024;
const HARD_MAX_UNCOMPRESSED_BYTES: usize = 100 * 1024 * 1024;
const OVERFLOW_NOTICE: &str =
    "\r\n\x1b[0m\x1b[2m[labonair: earlier scrollback was truncated to fit the size limit]\x1b[0m\r\n";

fn scrollback_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("scrollback")
}

fn valid_session_id(session_id: &str) -> bool {
    session_id.len() == 36
        && session_id
            .chars()
            .all(|character| character.is_ascii_hexdigit() || character == '-')
}

fn scrollback_path_in(dir: &Path, session_id: &str) -> Result<PathBuf, String> {
    if !valid_session_id(session_id) {
        return Err("invalid session_id".to_string());
    }
    Ok(dir.join(format!("{session_id}.ansi.gz")))
}

fn truncate_scrollback(ansi: &str, max_bytes: usize) -> String {
    if ansi.len() <= max_bytes {
        return ansi.to_string();
    }
    if OVERFLOW_NOTICE.len() >= max_bytes {
        return String::new();
    }
    let budget = max_bytes - OVERFLOW_NOTICE.len();
    let mut cut_start = ansi.len() - budget;
    while cut_start < ansi.len() && !ansi.is_char_boundary(cut_start) {
        cut_start += 1;
    }
    let start = ansi[cut_start..]
        .find('\n')
        .map_or(cut_start, |offset| cut_start + offset + 1);
    format!("{OVERFLOW_NOTICE}{}", &ansi[start..])
}

fn size_limit(max_bytes: Option<usize>) -> usize {
    max_bytes
        .unwrap_or(MAX_UNCOMPRESSED_BYTES)
        .min(HARD_MAX_UNCOMPRESSED_BYTES)
}

/// Save one local session's ANSI scrollback using an atomic compressed write.
pub fn save(
    data_dir: &Path,
    session_id: &str,
    ansi: &str,
    max_bytes: Option<usize>,
) -> Result<(), String> {
    save_in(&scrollback_dir(data_dir), session_id, ansi, max_bytes)
}

fn save_in(
    dir: &Path,
    session_id: &str,
    ansi: &str,
    max_bytes: Option<usize>,
) -> Result<(), String> {
    if ansi.trim().is_empty() {
        return Ok(());
    }
    let ansi = truncate_scrollback(ansi, size_limit(max_bytes));
    let path = scrollback_path_in(dir, session_id)?;
    labonair_util::fs::create_private_dir_all(dir).map_err(|error| error.to_string())?;
    let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
    encoder
        .write_all(ansi.as_bytes())
        .map_err(|error| error.to_string())?;
    let compressed = encoder.finish().map_err(|error| error.to_string())?;
    labonair_util::fs::atomic_write(&path, &compressed, Some(0o600))
        .map_err(|error| error.to_string())
}

/// Load one session's persisted scrollback, dropping corrupt or oversized data.
pub fn load(data_dir: &Path, session_id: &str, max_bytes: Option<usize>) -> Option<String> {
    load_in(&scrollback_dir(data_dir), session_id, max_bytes)
}

fn load_in(dir: &Path, session_id: &str, max_bytes: Option<usize>) -> Option<String> {
    let path = scrollback_path_in(dir, session_id).ok()?;
    if !path.exists() {
        return None;
    }
    let compressed = std::fs::read(&path).ok()?;
    let mut decoder = GzDecoder::new(&compressed[..]);
    let mut ansi = String::new();
    match decoder.read_to_string(&mut ansi) {
        Ok(_) if ansi.len() <= size_limit(max_bytes) => Some(ansi),
        _ => {
            let _ = std::fs::remove_file(path);
            None
        }
    }
}

/// Delete one session's persisted scrollback.
pub fn delete(data_dir: &Path, session_id: &str) -> bool {
    if let Ok(path) = scrollback_path_in(&scrollback_dir(data_dir), session_id) {
        return match std::fs::remove_file(path) {
            Ok(()) => true,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => true,
            Err(_) => false,
        };
    }
    false
}

/// Return scrollback keys eligible for owner-approved cleanup. The Workspace
/// owner still checks shared tab references and live Detached host sessions
/// before it issues a generation-fenced delete permit.
pub fn stale_keys(data_dir: &Path, max_age_secs: Option<u64>) -> Vec<String> {
    let dir = scrollback_dir(data_dir);
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let age_limit = max_age_secs
        .filter(|seconds| *seconds > 0)
        .map(Duration::from_secs);
    let now = std::time::SystemTime::now();
    entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name();
            let stem = name.to_string_lossy().strip_suffix(".ansi.gz")?.to_string();
            if !valid_session_id(&stem) {
                return None;
            }
            if let Some(age_limit) = age_limit {
                let modified = entry.metadata().ok()?.modified().ok()?;
                if now.duration_since(modified).ok()? < age_limit {
                    return None;
                }
            }
            Some(stem)
        })
        .collect()
}

/// Most lines a disconnected pane keeps as its preview (ADR 0004).
pub const PREVIEW_MAX_LINES: usize = 40;
/// How much of the ANSI tail is looked at; older text cannot show up.
const PREVIEW_TAIL_BYTES: usize = 64 * 1024;

/// The last `max_lines` lines of `lines`, right-trimmed, without trailing
/// blank lines.
pub fn tail_lines(mut lines: Vec<String>, max_lines: usize) -> Vec<String> {
    for line in &mut lines {
        line.truncate(line.trim_end().len());
    }
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    let skip = lines.len().saturating_sub(max_lines);
    lines.drain(..skip);
    lines
}

/// Plain-text lines for the tail of persisted ANSI scrollback: escape
/// sequences are dropped, `\r` rewrites the line and backspace erases. Not an
/// emulator; cursor addressing is ignored.
pub fn preview_lines(ansi: &str, max_lines: usize) -> Vec<String> {
    let mut start = ansi.len().saturating_sub(PREVIEW_TAIL_BYTES);
    while !ansi.is_char_boundary(start) {
        start += 1;
    }
    let mut lines = Vec::new();
    let mut line = String::new();
    let mut chars = ansi[start..].chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\x1b' => match chars.next() {
                Some('[') => {
                    for c in chars.by_ref() {
                        if ('\x40'..='\x7e').contains(&c) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    while let Some(c) = chars.next() {
                        if c == '\x07' {
                            break;
                        }
                        if c == '\x1b' {
                            chars.next();
                            break;
                        }
                    }
                }
                // Charset designation takes one more byte.
                Some('(' | ')' | '*' | '+') => {
                    chars.next();
                }
                _ => {}
            },
            '\n' => lines.push(std::mem::take(&mut line)),
            '\r' => {
                if chars.peek() != Some(&'\n') {
                    line.clear();
                }
            }
            '\u{8}' => {
                line.pop();
            }
            '\t' => {
                let pad = 8 - line.chars().count() % 8;
                line.extend(std::iter::repeat_n(' ', pad));
            }
            c if c.is_control() => {}
            c => line.push(c),
        }
    }
    lines.push(line);
    tail_lines(lines, max_lines)
}

/// The preview of one session's persisted scrollback, `None` when there is no
/// file. Reads and decompresses the whole file: call it off the UI thread.
pub fn load_preview(data_dir: &Path, session_id: &str, max_lines: usize) -> Option<Vec<String>> {
    load(data_dir, session_id, None).map(|ansi| preview_lines(&ansi, max_lines))
}

/// Remove orphaned files, stale temporary files, and expired known sessions.
pub fn cleanup(data_dir: &Path, known_session_ids: &[String], max_age_secs: Option<u64>) {
    cleanup_in(&scrollback_dir(data_dir), known_session_ids, max_age_secs);
}

fn cleanup_in(dir: &Path, known_session_ids: &[String], max_age_secs: Option<u64>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let known: std::collections::HashSet<&str> =
        known_session_ids.iter().map(String::as_str).collect();
    let max_age = max_age_secs
        .filter(|seconds| *seconds > 0)
        .map(Duration::from_secs);
    let now = std::time::SystemTime::now();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.ends_with(".tmp") && name.contains(".ansi.gz") {
            let _ = std::fs::remove_file(entry.path());
            continue;
        }
        let Some(stem) = name.strip_suffix(".ansi.gz") else {
            continue;
        };
        if !known.contains(stem) {
            let _ = std::fs::remove_file(entry.path());
            continue;
        }
        if let Some(max_age) = max_age {
            let age = entry
                .metadata()
                .and_then(|metadata| metadata.modified())
                .ok()
                .and_then(|modified| now.duration_since(modified).ok());
            if age.is_some_and(|age| age > max_age) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "labonair-terminal-scrollback-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn session_id() -> String {
        uuid::Uuid::new_v4().to_string()
    }

    #[test]
    fn save_and_load_round_trip() {
        let dir = temp_dir();
        let id = session_id();
        save_in(&dir, &id, "line one\r\nline two", None).unwrap();
        assert_eq!(
            load_in(&dir, &id, None).as_deref(),
            Some("line one\r\nline two")
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn save_reports_invalid_keys_instead_of_dropping_silently() {
        let dir = temp_dir();
        assert!(save_in(&dir, "persist-1", "history", None).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn save_truncates_oldest_content() {
        let dir = temp_dir();
        let id = session_id();
        let content = "old\n".repeat(1024) + "TAIL";
        let limit = OVERFLOW_NOTICE.len() + 16;
        save_in(&dir, &id, &content, Some(limit)).unwrap();
        let loaded = load_in(&dir, &id, Some(limit)).unwrap();
        assert!(loaded.starts_with(OVERFLOW_NOTICE));
        assert!(loaded.contains("TAIL"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn cleanup_removes_orphans_and_temporary_files() {
        let dir = temp_dir();
        let keep = session_id();
        let orphan = session_id();
        save_in(&dir, &keep, "keep", None).unwrap();
        save_in(&dir, &orphan, "drop", None).unwrap();
        std::fs::write(dir.join("stale.ansi.gz.tmp"), b"junk").unwrap();
        cleanup_in(&dir, std::slice::from_ref(&keep), None);
        assert!(load_in(&dir, &keep, None).is_some());
        assert!(load_in(&dir, &orphan, None).is_none());
        assert!(!dir.join("stale.ansi.gz.tmp").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[test]
    fn save_in_uses_private_modes_and_tightens_existing_dir() {
        use std::os::unix::fs::PermissionsExt;
        let base = temp_dir();
        let dir = base.join("scrollback");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        let id = session_id();
        save_in(&dir, &id, "hello", None).unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&dir), 0o700);
        assert_eq!(mode(&dir.join(format!("{id}.ansi.gz"))), 0o600);
        let fresh = base.join("fresh");
        save_in(&fresh, &id, "hello", None).unwrap();
        assert_eq!(mode(&fresh), 0o700);
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn preview_drops_escapes_and_keeps_the_last_lines() {
        let ansi = "\x1b[1;32mok\x1b[0m first\r\nsecond\x1b]0;title\x07\r\n\x1b(Bthird\r\n\r\n";
        assert_eq!(preview_lines(ansi, 10), ["ok first", "second", "third"]);
        assert_eq!(preview_lines(ansi, 2), ["second", "third"]);
        assert!(preview_lines("\x1b[2J \r\n", 5).is_empty());
    }

    #[test]
    fn preview_handles_carriage_return_backspace_and_tabs() {
        assert_eq!(
            preview_lines("50%\r100%\r\nab\u{8}c\r\na\tb", 9),
            ["100%", "ac", "a       b"]
        );
    }

    #[test]
    fn preview_only_reads_the_tail_and_loads_from_disk() {
        let long = format!("{}\r\nTAIL", "x".repeat(PREVIEW_TAIL_BYTES * 2));
        assert_eq!(
            preview_lines(&long, 3).last().map(String::as_str),
            Some("TAIL")
        );
        let dir = temp_dir();
        let id = session_id();
        assert!(load_preview(&dir.join("scrollback"), &id, 3).is_none());
        save(&dir, &id, "one\r\ntwo\r\nthree\r\n", None).unwrap();
        assert_eq!(
            load_preview(&dir, &id, 2),
            Some(vec!["two".into(), "three".into()])
        );
        let _ = std::fs::remove_dir_all(dir);
    }
}
