// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

use crate::net_error::is_network_error;
use crate::remote_files::{upload_edit, EditStamp, EditUpload};
use crate::SshState;
use labonair_errors::LabonairError;
use labonair_events::EventBus;
use labonair_ssh::SshRemoteSave;
use labonair_util::shell;
use std::sync::Arc;
use tokio::io::AsyncReadExt;

/// Same size cap `prepare_remote_edit` uses — shared convention for
/// "reasonable to pull an entire remote file into memory over SFTP" across
/// both the remote-edit and one-shot-read (AI attach) code paths.
const MAX_REMOTE_READ_BYTES: u64 = 5 * 1024 * 1024;

/// Classifies a raw SFTP error. SFTP handles carry no session identity, so
/// unlike [`crate::exec::report_transport_failure`] this cannot tell a stale
/// session from a reconnected one and removes whatever is registered under
/// `session_id`. Network-level failures remove the dead
/// session from the unified `SshState` and emit `ssh_connection_lost` — the
/// same event `pty.rs` emits for PTY sessions and the transfer worker emits
/// for failed jobs — so every browsing surface (sidebar tree, SFTP tab)
/// reacts the same way to a dropped connection instead of just showing a
/// one-off error notification.
pub fn handle_sftp_error(
    events: &EventBus,
    state: &SshState,
    session_id: &str,
    e: String,
) -> LabonairError {
    if is_network_error(&e) {
        if let Ok(mut map) = state.0.lock() {
            map.remove(session_id);
        }
        let _ = events.emit(
            "ssh_connection_lost",
            serde_json::json!({ "session_id": session_id, "reason": e }),
        );
        LabonairError::NetworkError(e)
    } else {
        LabonairError::Internal(e)
    }
}

/// Extracts the session's lazily-opened SFTP subsystem handle. Reads out of the
/// unified `SshState` map: the session itself is
/// looked up and its `Arc` clone released from the outer lock immediately, so
/// no long-held lock blocks other sessions' operations.
pub fn get_sftp_session_arc(
    state: &SshState,
    session_id: &str,
) -> Result<Arc<russh_sftp::client::SftpSession>, String> {
    let map = state.0.lock().map_err(|e| e.to_string())?;
    let session = map
        .get(session_id)
        .ok_or_else(|| format!("no SSH session for tab {session_id}"))?;
    session
        .sftp
        .get()
        .cloned()
        .ok_or_else(|| "no SFTP session for tab".to_string())
}

pub async fn prepare_remote_edit(
    session_id: String,
    remote_path: String,
    max_bytes: Option<u64>,
    state: &SshState,
    events: EventBus,
) -> Result<String, LabonairError> {
    let limit = max_bytes.unwrap_or(MAX_REMOTE_READ_BYTES);
    let (file_data, stamp) = async {
        let sftp = get_sftp_session_arc(state, &session_id)?;
        let meta = sftp
            .metadata(remote_path.clone())
            .await
            .map_err(|e| e.to_string())?;
        let size = meta.size.unwrap_or(0);
        let stamp = EditStamp {
            size,
            mtime: meta.mtime.unwrap_or(0),
        };
        if size > limit {
            return Err(format!(
                "File is too large for in-app editing ({size} bytes). Max {} MB.",
                limit / (1024 * 1024)
            ));
        }
        let mut remote_file = sftp
            .open(remote_path.clone())
            .await
            .map_err(|e| e.to_string())?;
        let mut buf = Vec::with_capacity(size as usize);
        remote_file
            .read_to_end(&mut buf)
            .await
            .map_err(|e| e.to_string())?;
        Ok::<_, String>((buf, stamp))
    }
    .await
    .map_err(|e| handle_sftp_error(&events, state, &session_id, e))?;

    let temp_dir = std::env::temp_dir().join("labonair_remote_edits");
    std::fs::create_dir_all(&temp_dir).map_err(|e| LabonairError::Internal(e.to_string()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&temp_dir, std::fs::Permissions::from_mode(0o700))
            .map_err(|e| LabonairError::Internal(e.to_string()))?;
    }
    let file_name = std::path::Path::new(&remote_path)
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "file".to_string());
    let unique_id = uuid::Uuid::new_v4().to_string();
    let temp_path = temp_dir.join(format!("{}_{}", unique_id, file_name));
    // Staged copy of a remote file's contents, potentially sensitive —
    // create with restricted permissions from the start rather than a
    // separate chmod afterward (same TOCTOU concern as generated keys).
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&temp_path)
            .map_err(|e| LabonairError::Internal(e.to_string()))?;
        std::io::Write::write_all(&mut f, &file_data)
            .map_err(|e| LabonairError::Internal(e.to_string()))?;
    }
    #[cfg(not(unix))]
    {
        std::fs::write(&temp_path, &file_data)
            .map_err(|e| LabonairError::Internal(e.to_string()))?;
    }
    write_stamp(&temp_path, Some(stamp));
    Ok(temp_path.to_string_lossy().to_string())
}

fn stamp_path(temp_path: &std::path::Path) -> std::path::PathBuf {
    let mut path = temp_path.as_os_str().to_os_string();
    path.push(".stamp");
    path.into()
}

/// A missing stamp makes the next save report the server copy as changed.
fn write_stamp(temp_path: &std::path::Path, stamp: Option<EditStamp>) {
    let path = stamp_path(temp_path);
    let result = match stamp {
        Some(s) => labonair_util::fs::atomic_write(
            &path,
            format!("{} {}", s.size, s.mtime).as_bytes(),
            Some(0o600),
        ),
        None => std::fs::remove_file(&path),
    };
    if let Err(e) = result {
        tracing::warn!("[sftp] could not update remote-edit stamp: {e}");
    }
}

fn read_stamp(temp_path: &std::path::Path) -> Option<EditStamp> {
    let text = std::fs::read_to_string(stamp_path(temp_path)).ok()?;
    let (size, mtime) = text.split_once(' ')?;
    Some(EditStamp {
        size: size.parse().ok()?,
        mtime: mtime.parse().ok()?,
    })
}

/// Validates that `local_temp_path` is actually inside the
/// `labonair_remote_edits` temp dir `prepare_remote_edit` stages files into, so
/// no caller can point an upload-back or a cleanup at an arbitrary local file.
/// Shared by `save_remote_edit` and `cleanup_remote_edit_temp`.
fn validate_remote_edit_temp_path(local_temp_path: &str) -> Result<std::path::PathBuf, String> {
    let temp_dir = std::fs::canonicalize(std::env::temp_dir().join("labonair_remote_edits"))
        .unwrap_or_else(|_| std::env::temp_dir().join("labonair_remote_edits"));
    let canonical =
        std::fs::canonicalize(local_temp_path).map_err(|e| format!("invalid temp path: {e}"))?;
    if !canonical.starts_with(&temp_dir) {
        return Err("temp path is outside the allowed directory".to_string());
    }
    Ok(canonical)
}

pub async fn save_remote_edit(
    session_id: String,
    remote_path: String,
    local_temp_path: String,
    overwrite_changed: bool,
    state: &SshState,
    events: EventBus,
) -> Result<SshRemoteSave, LabonairError> {
    // Overlapping saves would compare against each other's half-recorded stamp.
    static SAVING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _saving = SAVING.lock().await;

    let canonical =
        validate_remote_edit_temp_path(&local_temp_path).map_err(LabonairError::Internal)?;
    let data = std::fs::read(&canonical).map_err(|e| LabonairError::Internal(e.to_string()))?;

    let upload = async {
        let sftp = get_sftp_session_arc(state, &session_id)?;
        upload_edit(
            sftp.as_ref(),
            &remote_path,
            &data,
            read_stamp(&canonical),
            overwrite_changed,
        )
        .await
    }
    .await
    .map_err(|e| handle_sftp_error(&events, state, &session_id, e))?;

    Ok(match upload {
        EditUpload::Saved(stamp) => {
            write_stamp(&canonical, stamp);
            SshRemoteSave::Saved
        }
        EditUpload::ChangedOnServer => SshRemoteSave::ChangedOnServer,
    })
}

/// Best-effort deletion of a `prepare_remote_edit` temp file, called when the
/// editor/preview tab backed by it closes. Neither `prepare_remote_edit` nor
/// `save_remote_edit` has a matching cleanup command, so without this function these
/// temp files would accumulate in the OS temp dir for the life of the app.
pub async fn cleanup_remote_edit_temp(local_temp_path: String) -> Result<(), LabonairError> {
    let canonical =
        validate_remote_edit_temp_path(&local_temp_path).map_err(LabonairError::Internal)?;
    write_stamp(&canonical, None);
    std::fs::remove_file(&canonical).map_err(|e| LabonairError::Internal(e.to_string()))
}

/// Runs one remote command on the session registered under `session_id`. A
/// transport failure drops that session only while it is still the registered
/// one (see [`crate::exec::report_transport_failure`]).
async fn run_remote(
    state: &SshState,
    events: &EventBus,
    session_id: &str,
    command: String,
) -> Result<labonair_ssh::SshExecOutput, LabonairError> {
    let session = (|| -> Result<_, String> { Ok(crate::get_session_arc!(state, session_id)) })()
        .map_err(LabonairError::Internal)?;
    crate::exec::exec_collect(&session, command, None)
        .await
        .map_err(|error| {
            let error =
                crate::exec::report_transport_failure(state, events, session_id, &session, error);
            if is_network_error(&error) {
                LabonairError::NetworkError(error)
            } else {
                LabonairError::Internal(error)
            }
        })
}

/// Run `du -sh '<path>'` on the remote server and return the human-readable size.
pub async fn sftp_calculate_size(
    session_id: String,
    path: String,
    state: &SshState,
    events: EventBus,
) -> Result<String, LabonairError> {
    let out = run_remote(
        state,
        &events,
        &session_id,
        format!("du -sh {}", shell::quote(&path)),
    )
    .await?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    Ok(stdout.split_whitespace().next().unwrap_or("?").to_string())
}

/// Run `cp -R -n -- '<from>' '<to>'` on the remote server. `-n` keeps an
/// existing target from being overwritten if the caller's listing was stale.
pub async fn sftp_copy(
    session_id: String,
    from: String,
    to: String,
    state: &SshState,
    events: EventBus,
) -> Result<(), LabonairError> {
    let out = run_remote(
        state,
        &events,
        &session_id,
        format!("cp -R -n -- {} {}", shell::quote(&from), shell::quote(&to)),
    )
    .await?;
    if out.exit_code != 0 {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(LabonairError::Internal(stderr.trim().to_string()));
    }
    Ok(())
}

/// Execute `chown owner:group '<path>'` on the remote server.
pub async fn sftp_chown(
    session_id: String,
    path: String,
    owner: String,
    group: String,
    state: &SshState,
    events: EventBus,
) -> Result<(), LabonairError> {
    let spec = match (owner.is_empty(), group.is_empty()) {
        (true, true) => return Ok(()),
        (false, false) => format!("{}:{}", shell::quote(&owner), shell::quote(&group)),
        (false, true) => format!("{}:", shell::quote(&owner)),
        (true, false) => format!(":{}", shell::quote(&group)),
    };
    let out = run_remote(
        state,
        &events,
        &session_id,
        format!("chown {} {}", spec, shell::quote(&path)),
    )
    .await?;
    let stderr = String::from_utf8_lossy(&out.stderr);
    if out.exit_code != 0 && !stderr.is_empty() {
        return Err(LabonairError::Internal(stderr.trim().to_string()));
    }
    Ok(())
}
