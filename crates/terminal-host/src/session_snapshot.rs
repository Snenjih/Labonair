//! The host's snapshot of its local sessions, `<host dir>/sessions.json`
//! (ADR 0008): pure encode/decode plus the file operations. It holds no
//! environment values, no scrollback and no resume reports.

use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

/// Schema this build writes and reads. A larger one is never touched.
pub(crate) const SCHEMA: u32 = 1;
const FILE_NAME: &str = "sessions.json";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Snapshot {
    pub schema: u32,
    /// The `general.sessionRestore` value of the latest workspace claim.
    pub restore: bool,
    pub sessions: Vec<Entry>,
}

/// One local session the host recreates after a restart.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Entry {
    /// Restore key: the session's `pane_tag`.
    pub key: String,
    pub shell: Option<String>,
    #[serde(default)]
    pub args: Vec<String>,
    pub cwd: Option<String>,
    pub cols: u16,
    pub rows: u16,
    pub label: Option<String>,
    #[serde(default)]
    pub blocks: bool,
    pub scrollback_lines: u32,
}

#[derive(Debug, PartialEq)]
pub(crate) enum Loaded {
    /// No usable snapshot: absent, unparseable, or an older schema than 1.
    Absent,
    /// Written by a newer build; leave the file alone.
    Newer(u64),
    Snapshot(Snapshot),
}

pub(crate) fn encode(snapshot: &Snapshot) -> Vec<u8> {
    // A struct of strings and numbers cannot fail to serialize.
    serde_json::to_vec_pretty(snapshot).unwrap_or_default()
}

pub(crate) fn decode(bytes: &[u8]) -> Loaded {
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(bytes) else {
        return Loaded::Absent;
    };
    match value.get("schema").and_then(serde_json::Value::as_u64) {
        Some(schema) if schema > u64::from(SCHEMA) => Loaded::Newer(schema),
        Some(schema) if schema == u64::from(SCHEMA) => {
            serde_json::from_value(value).map_or(Loaded::Absent, Loaded::Snapshot)
        }
        _ => Loaded::Absent,
    }
}

pub(crate) fn read(dir: &Path) -> io::Result<Option<Vec<u8>>> {
    match std::fs::read(dir.join(FILE_NAME)) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

pub(crate) fn write(dir: &Path, bytes: &[u8]) -> io::Result<()> {
    labonair_util::fs::atomic_write(&dir.join(FILE_NAME), bytes, Some(0o600))
}

pub(crate) fn remove(dir: &Path) -> io::Result<()> {
    match std::fs::remove_file(dir.join(FILE_NAME)) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

/// A session spawned as a program instead of a shell (the resume launcher
/// runs `/usr/bin/env <argv>`) restores as the login shell: programs are
/// never restarted (ADR 0008).
pub(crate) fn restorable_program(
    shell: Option<&str>,
    args: &[String],
) -> (Option<String>, Vec<String>) {
    match shell {
        Some(shell)
            if Path::new(shell)
                .file_name()
                .is_some_and(|name| name == "env") =>
        {
            (None, Vec::new())
        }
        shell => (shell.map(str::to_owned), args.to_vec()),
    }
}

/// The saved directory, else `home`, else `None` (the host's own).
pub(crate) fn restore_cwd(saved: Option<&str>, home: Option<&str>) -> Option<String> {
    [saved, home]
        .into_iter()
        .flatten()
        .find(|dir| Path::new(dir).is_dir())
        .map(str::to_owned)
}

/// The environment of a restored shell: an allowlist of the host's own.
pub(crate) fn restore_env(
    host: impl IntoIterator<Item = (String, String)>,
) -> Vec<(String, String)> {
    const ALLOWED: [&str; 8] = [
        "PATH",
        "HOME",
        "USER",
        "LOGNAME",
        "SHELL",
        "LANG",
        "TMPDIR",
        "SSH_AUTH_SOCK",
    ];
    host.into_iter()
        .filter(|(name, _)| ALLOWED.contains(&name.as_str()) || name.starts_with("LC_"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(key: &str) -> Entry {
        Entry {
            key: key.into(),
            shell: Some("/bin/zsh".into()),
            args: vec!["-l".into()],
            cwd: Some("/tmp".into()),
            cols: 100,
            rows: 30,
            label: Some("build".into()),
            blocks: false,
            scrollback_lines: 5000,
        }
    }

    fn snapshot() -> Snapshot {
        Snapshot {
            schema: SCHEMA,
            restore: true,
            sessions: vec![entry("a"), entry("b")],
        }
    }

    #[test]
    fn encode_decode_round_trips() {
        assert_eq!(decode(&encode(&snapshot())), Loaded::Snapshot(snapshot()));
    }

    #[test]
    fn unusable_files_read_as_absent() {
        assert_eq!(decode(b"not json"), Loaded::Absent);
        assert_eq!(decode(b"{}"), Loaded::Absent);
        assert_eq!(
            decode(br#"{"schema":0,"restore":true,"sessions":[]}"#),
            Loaded::Absent
        );
        assert_eq!(decode(br#"{"schema":1,"sessions":"x"}"#), Loaded::Absent);
    }

    #[test]
    fn a_newer_schema_is_reported_even_in_an_unknown_shape() {
        assert_eq!(decode(br#"{"schema":2,"tabs":[1]}"#), Loaded::Newer(2));
    }

    #[test]
    fn the_snapshot_carries_no_environment_or_startup_command() {
        let text = String::from_utf8(encode(&snapshot())).unwrap();
        for forbidden in ["env", "startup", "token", "scrollback\":"] {
            assert!(!text.contains(forbidden), "{forbidden} in {text}");
        }
    }

    #[test]
    fn files_are_private_and_removable() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("labonair-snap-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(read(&dir).unwrap(), None);
        write(&dir, &encode(&snapshot())).unwrap();
        let mode = std::fs::metadata(dir.join(FILE_NAME))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
        assert_eq!(
            decode(&read(&dir).unwrap().unwrap()),
            Loaded::Snapshot(snapshot())
        );
        remove(&dir).unwrap();
        remove(&dir).unwrap();
        assert_eq!(read(&dir).unwrap(), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn programs_restore_as_the_login_shell() {
        let args = vec!["nvim".to_string()];
        assert_eq!(
            restorable_program(Some("/usr/bin/env"), &args),
            (None, vec![])
        );
        assert_eq!(
            restorable_program(Some("/bin/zsh"), &["-l".into()]),
            (Some("/bin/zsh".into()), vec!["-l".into()])
        );
        assert_eq!(restorable_program(None, &[]), (None, vec![]));
    }

    #[test]
    fn a_vanished_directory_falls_back_to_home() {
        assert_eq!(restore_cwd(Some("/tmp"), Some("/")), Some("/tmp".into()));
        assert_eq!(
            restore_cwd(Some("/definitely/not/here"), Some("/")),
            Some("/".into())
        );
        assert_eq!(restore_cwd(None, Some("/definitely/not/here")), None);
    }

    #[test]
    fn only_allowlisted_variables_are_restored() {
        let host = [
            ("PATH", "/bin"),
            ("LC_ALL", "C"),
            ("AWS_SECRET", "x"),
            ("SSH_AUTH_SOCK", "/s"),
        ]
        .map(|(k, v)| (k.to_string(), v.to_string()));
        let names: Vec<_> = restore_env(host).into_iter().map(|(k, _)| k).collect();
        assert_eq!(names, ["PATH", "LC_ALL", "SSH_AUTH_SOCK"]);
    }
}
