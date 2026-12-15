// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Finding, installing and starting the `labonair-host` daemon, and the
//! process-wide [`shared_client`] (ADR 0006, "OS notes").
//!
//! The app never spawns the daemon through launchd (TCC attribution would
//! move to launchd): it copies the helper binary to a versioned path inside
//! the data dir -- so neither the `.app` nor a mounted DMG stays pinned by a
//! long-lived daemon -- and starts that copy detached (own session, stdio to
//! `/dev/null`; the daemon logs to `<data_dir>/host/host.log` itself) with the
//! app's normal environment.

use std::fs;
use std::io;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use labonair_util::hash::fnv1a;

use crate::client::HostClient;
use crate::link::Link;
use crate::protocol::{Hello, SkewDirection};
use crate::server::{ensure_private_dir, HostPaths};

const HELPER_NAME: &str = "labonair-host";
/// Overrides the helper location (tests, unusual layouts).
pub const HELPER_ENV: &str = "LABONAIR_HOST_BIN";
/// Where the helper may live: the `LABONAIR_HOST_BIN` override, next to the
/// running executable (`target/{debug,release}`, `Contents/MacOS`), or in the
/// bundle's `Contents/Resources`.
fn helper_candidates() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(path) = std::env::var_os(HELPER_ENV) {
        out.push(PathBuf::from(path));
    }
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
    {
        out.push(dir.join(HELPER_NAME));
        out.push(dir.join("../Resources").join(HELPER_NAME));
    }
    out
}

fn locate_helper() -> Result<PathBuf, String> {
    let candidates = helper_candidates();
    candidates
        .iter()
        .find(|path| path.is_file())
        .cloned()
        .ok_or_else(|| {
            format!(
                "the `{HELPER_NAME}` helper was not found (looked in {}). Run the app with \
                 `scripts/dev.sh`, which builds it first, or bundle it next to the app \
                 executable.",
                candidates
                    .iter()
                    .map(|p| p.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        })
}

/// Older helper copies younger than this are kept: another app version may have
/// installed one just now and not spawned it yet (B-09).
const PRUNE_GRACE: Duration = Duration::from_secs(24 * 60 * 60);

/// Copy `source` to `<host dir>/bin/labonair-host-<content hash>` (skipped when
/// that file already exists with the same size) and drop copies older than
/// [`PRUNE_GRACE`].
fn install_helper(source: &Path, paths: &HostPaths) -> io::Result<PathBuf> {
    let bytes = fs::read(source)?;
    let bin_dir = paths.dir.join("bin");
    ensure_private_dir(&bin_dir)?;
    let name = format!("{HELPER_NAME}-{:016x}", fnv1a(&bytes));
    let dest = bin_dir.join(&name);
    let up_to_date = fs::metadata(&dest).is_ok_and(|m| m.len() == bytes.len() as u64);
    if !up_to_date {
        labonair_util::fs::atomic_write(&dest, &bytes, Some(0o755))?;
    }
    // Older versions: a running daemon keeps its (unlinked) inode.
    if let Ok(entries) = fs::read_dir(&bin_dir) {
        for entry in entries.flatten() {
            let file = entry.file_name();
            let file = file.to_string_lossy();
            let stale = entry
                .metadata()
                .and_then(|m| m.modified())
                .is_ok_and(|t| t.elapsed().is_ok_and(|age| age > PRUNE_GRACE));
            if file.starts_with(HELPER_NAME) && file != name && stale {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
    Ok(dest)
}

/// Identity of a helper binary: the hash its installed copy is named by.
pub fn helper_hash(path: &Path) -> Option<String> {
    fs::read(path)
        .ok()
        .map(|bytes| format!("{:016x}", fnv1a(&bytes)))
}

/// Hash of the helper this build ships. Read each time: a rebuild while the
/// app runs changes what the next start installs.
pub(crate) fn bundled_helper_hash() -> Option<String> {
    locate_helper().ok().and_then(|path| helper_hash(&path))
}

/// What `labonair-host status` reports about a running host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostReport {
    pub revision: u32,
    pub build_id: String,
    pub pid: u32,
    /// Unix milliseconds.
    pub started_at: u64,
    pub helper_hash: Option<String>,
    pub sessions: u32,
    /// Which side is out of date; `None` when the revisions are equal.
    pub skew: Option<SkewDirection>,
}

/// Ask the host of `data_dir` who it is; `None` when no host answers. Never
/// starts a host.
pub fn host_report(data_dir: &Path) -> Option<HostReport> {
    let client = HostClient::new(
        data_dir.to_path_buf(),
        Hello::current(env!("CARGO_PKG_VERSION"), None),
    );
    client.reconnect().ok()?;
    let (info, sessions, skew) = match client.current_link() {
        Link::Connected { host, .. } => (
            host,
            client.list_sessions().map_or(0, |s| s.len() as u32),
            None,
        ),
        Link::Incompatible {
            host,
            sessions,
            direction,
        } => (host, sessions, Some(direction)),
        _ => return None,
    };
    client.disconnect();
    Some(HostReport {
        revision: info.revision,
        build_id: info.build_id,
        pid: info.pid,
        started_at: info.started_at,
        helper_hash: info.helper_hash,
        sessions,
        skew,
    })
}

/// Install the bundled helper and start it detached for `data_dir`. The
/// receiver yields when that process ends.
pub(crate) fn launch(data_dir: &Path) -> Result<Receiver<Result<(), String>>, String> {
    let paths = HostPaths::new(data_dir);
    ensure_private_dir(&paths.dir)
        .map_err(|e| format!("cannot prepare {}: {e}", paths.dir.display()))?;
    let source = locate_helper()?;
    let helper = install_helper(&source, &paths)
        .map_err(|e| format!("cannot install the session host helper: {e}"))?;
    let mut command = Command::new(&helper);
    command
        .arg("--data-dir")
        .arg(data_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // SAFETY: `setsid` is async-signal-safe and touches no shared state; it
    // detaches the daemon from the app's session so it survives the app.
    unsafe {
        command.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let mut child = command
        .spawn()
        .map_err(|e| format!("cannot start {}: {e}", helper.display()))?;
    let (ended, receiver) = mpsc::channel();
    let log = paths.log;
    // Also reaps the child whenever the daemon exits (no zombie).
    std::thread::spawn(move || {
        let outcome = match child.wait() {
            Ok(status) if status.success() => Ok(()),
            Ok(status) => Err(format!(
                "the session host exited ({status}); see {}",
                log.display()
            )),
            Err(error) => Err(error.to_string()),
        };
        let _ = ended.send(outcome);
    });
    Ok(receiver)
}

/// `general.serverLifetime = tiedToApp`, announced in the shared client's
/// handshake. The first value set before the first [`shared_client`] call
/// stays for the whole process, so a change applies from the next app start.
static TIED_TO_APP: OnceLock<bool> = OnceLock::new();

/// Fix whether the shared client asks the host to exit with the last client.
pub fn set_tied_to_app(tied: bool) {
    let _ = TIED_TO_APP.set(tied);
}

/// What the shared client announces (`false` until set).
pub fn tied_to_app() -> bool {
    TIED_TO_APP.get().copied().unwrap_or(false)
}

/// The cached client. Held only to read or replace it, never across I/O.
static SHARED: Mutex<Option<HostClient>> = Mutex::new(None);

/// The process-wide client for `data_dir`. Its supervisor looks for an existing
/// host without starting one; this call never waits for a connection.
pub fn shared_handle(data_dir: &Path, scrollback_lines: u32) -> HostClient {
    let client = {
        let mut slot = SHARED.lock().unwrap_or_else(|p| p.into_inner());
        match slot.as_ref() {
            Some(client) if client.data_dir() == data_dir => client.clone(),
            _ => {
                let hello = Hello::current(env!("CARGO_PKG_VERSION"), Some(scrollback_lines))
                    .tied_to_app(tied_to_app());
                let client = HostClient::new(data_dir.to_path_buf(), hello);
                *slot = Some(client.clone());
                client
            }
        }
    };
    client.supervise();
    client
}

/// The process-wide client, connected: [`HostClient::ensure`] with `start`,
/// otherwise [`HostClient::observe`].
pub fn shared_client(
    data_dir: &Path,
    scrollback_lines: u32,
    start: bool,
) -> Result<HostClient, String> {
    let client = shared_handle(data_dir, scrollback_lines);
    if start {
        client.ensure()?;
    } else {
        client.observe()?;
    }
    Ok(client)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("labonair-spawn-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn installing_b_keeps_a_fresh_a_and_prunes_a_stale_one() {
        let dir = temp_dir("install");
        let paths = HostPaths::new(&dir);
        let (a, b) = (dir.join("a"), dir.join("b"));
        fs::write(&a, b"version a").unwrap();
        fs::write(&b, b"version b").unwrap();

        let a_installed = install_helper(&a, &paths).unwrap();
        let b_installed = install_helper(&b, &paths).unwrap();
        assert!(
            a_installed.is_file(),
            "fresh helper of another version survived"
        );
        assert!(b_installed.is_file());
        let mode = fs::metadata(&b_installed).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o755);

        let old = std::time::SystemTime::now() - PRUNE_GRACE - Duration::from_secs(60);
        fs::File::options()
            .write(true)
            .open(&a_installed)
            .unwrap()
            .set_modified(old)
            .unwrap();
        install_helper(&b, &paths).unwrap();
        assert!(!a_installed.exists(), "stale helper pruned");
        assert!(b_installed.is_file());
        let _ = fs::remove_dir_all(&dir);
    }
}
