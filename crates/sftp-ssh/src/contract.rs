// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Backend adapters for the UI-free SFTP capability contracts.

use crate::connection;
use labonair_errors::LabonairError;
use labonair_events::EventBus;
use labonair_sftp::{
    BoxFuture, RemoteEntry, SftpBrowserService, SftpSessionHandle, SftpSessionService,
};
use labonair_ssh::SshSessionId;
use labonair_ssh_transport::sftp::{get_sftp_session_arc, handle_sftp_error};
use russh_sftp::protocol::OpenFlags;
use tokio::io::AsyncWriteExt;

#[derive(Clone)]
pub struct SftpTransportService {
    state: labonair_ssh_transport::SshState,
    events: EventBus,
}

impl SftpTransportService {
    pub fn new(state: labonair_ssh_transport::SshState, events: EventBus) -> Self {
        Self { state, events }
    }
}

impl SftpSessionService for SftpTransportService {
    fn open<'a>(
        &'a self,
        ssh_session: SshSessionId,
    ) -> BoxFuture<'a, Result<SftpSessionHandle, LabonairError>> {
        let state = self.state.clone();
        let events = self.events.clone();
        Box::pin(async move {
            connection::sftp_open_session(ssh_session.clone().into(), &state, events).await?;
            Ok(SftpSessionHandle::from_ssh_session(ssh_session))
        })
    }

    fn close<'a>(&'a self, session: SftpSessionHandle) -> BoxFuture<'a, Result<(), String>> {
        let state = self.state.clone();
        Box::pin(async move {
            connection::sftp_disconnect(session.as_str().to_string(), &state)
                .map_err(|error| error.to_string())
        })
    }
}

impl SftpBrowserService for SftpTransportService {
    fn read_dir<'a>(
        &'a self,
        session: SftpSessionHandle,
        path: String,
    ) -> BoxFuture<'a, Result<Vec<RemoteEntry>, LabonairError>> {
        let state = self.state.clone();
        let events = self.events.clone();
        Box::pin(async move {
            let session_id = session.as_str().to_string();
            tracing::debug!("[SFTP] read_dir: tab={} path={}", session_id, path);
            async {
                let sftp = get_sftp_session_arc(&state, &session_id)?;
                let files = list_dir_entries(&sftp, &path).await?;
                tracing::debug!("[SFTP] readdir complete — {} entries.", files.len());
                Ok(files)
            }
            .await
            .map_err(|e| handle_sftp_error(&events, &state, &session_id, e))
        })
    }

    fn rename<'a>(
        &'a self,
        session: SftpSessionHandle,
        old_path: String,
        new_path: String,
    ) -> BoxFuture<'a, Result<(), LabonairError>> {
        let state = self.state.clone();
        let events = self.events.clone();
        Box::pin(async move {
            let session_id = session.as_str().to_string();
            async {
                let sftp = get_sftp_session_arc(&state, &session_id)?;
                sftp.rename(old_path, new_path)
                    .await
                    .map_err(|e| e.to_string())
            }
            .await
            .map_err(|e| handle_sftp_error(&events, &state, &session_id, e))
        })
    }

    fn delete<'a>(
        &'a self,
        session: SftpSessionHandle,
        paths: Vec<String>,
    ) -> BoxFuture<'a, Result<(), LabonairError>> {
        let state = self.state.clone();
        let events = self.events.clone();
        Box::pin(async move {
            let session_id = session.as_str().to_string();
            async {
                let sftp = get_sftp_session_arc(&state, &session_id)?;
                for path in &paths {
                    // Try SFTP unlink (files), then rmdir (empty dirs).
                    // Non-empty dirs are not supported via SFTP alone — caller should
                    // recursively delete children first.
                    if sftp.remove_file(path.clone()).await.is_err() {
                        sftp.remove_dir(path.clone())
                            .await
                            .map_err(|e| e.to_string())?;
                    }
                }
                Ok(())
            }
            .await
            .map_err(|e| handle_sftp_error(&events, &state, &session_id, e))
        })
    }

    fn mkdir<'a>(
        &'a self,
        session: SftpSessionHandle,
        path: String,
        recursive: bool,
    ) -> BoxFuture<'a, Result<(), LabonairError>> {
        let state = self.state.clone();
        let events = self.events.clone();
        Box::pin(async move {
            let session_id = session.as_str().to_string();
            async {
                let sftp = get_sftp_session_arc(&state, &session_id)?;
                if !recursive {
                    return sftp
                        .create_dir(path.clone())
                        .await
                        .map_err(|e| e.to_string());
                }
                // mkdir -p semantics: create every missing ancestor, tolerate ones
                // that already exist (including `path` itself) instead of failing.
                for ancestor in mkdir_ancestors(&path) {
                    if sftp.metadata(ancestor.clone()).await.is_ok() {
                        continue;
                    }
                    if let Err(e) = sftp.create_dir(ancestor.clone()).await {
                        // A concurrent mkdir (or a race with the stat() above) can still
                        // land on "already exists" here — only surface a real failure.
                        if sftp.metadata(ancestor.clone()).await.is_err() {
                            return Err(format!("mkdir({ancestor}) failed: {e}"));
                        }
                    }
                }
                Ok(())
            }
            .await
            .map_err(|e| handle_sftp_error(&events, &state, &session_id, e))
        })
    }

    /// Creates a new empty file. Fails if the file already exists — matches
    /// `fs_create_file`'s local semantics so the "New File" tree action behaves
    /// identically regardless of provider.
    ///
    /// Uses an atomic `CREATE|EXCLUDE` open (mapping server-side to
    /// `OpenOptions::create_new(true)`) instead of the old stat-then-create race —
    /// closes the TOCTOU window where a file created between the existence check
    /// and the create call would be silently overwritten.
    fn create_file<'a>(
        &'a self,
        session: SftpSessionHandle,
        path: String,
    ) -> BoxFuture<'a, Result<(), LabonairError>> {
        let state = self.state.clone();
        let events = self.events.clone();
        Box::pin(async move {
            let session_id = session.as_str().to_string();
            async {
                let sftp = get_sftp_session_arc(&state, &session_id)?;
                let file = sftp
                    .open_with_flags(
                        path.clone(),
                        OpenFlags::CREATE | OpenFlags::EXCLUDE | OpenFlags::WRITE,
                    )
                    .await
                    .map_err(|e| e.to_string());
                let mut file = match file {
                    Ok(file) => file,
                    Err(e) if sftp.metadata(path.clone()).await.is_ok() => {
                        return Err(format!("already exists: {path} ({e})"))
                    }
                    Err(e) => return Err(format!("create({path}) failed: {e}")),
                };
                file.shutdown().await.map_err(|e| e.to_string())
            }
            .await
            .map_err(|e| handle_sftp_error(&events, &state, &session_id, e))
        })
    }

    fn chmod<'a>(
        &'a self,
        session: SftpSessionHandle,
        path: String,
        permissions: u32,
    ) -> BoxFuture<'a, Result<(), LabonairError>> {
        let state = self.state.clone();
        let events = self.events.clone();
        Box::pin(async move {
            let session_id = session.as_str().to_string();
            async {
                let sftp = get_sftp_session_arc(&state, &session_id)?;
                let mut meta = sftp
                    .metadata(path.clone())
                    .await
                    .map_err(|e| e.to_string())?;
                meta.permissions = Some(permissions);
                sftp.set_metadata(path.clone(), meta)
                    .await
                    .map_err(|e| e.to_string())
            }
            .await
            .map_err(|e| handle_sftp_error(&events, &state, &session_id, e))
        })
    }
}

fn mode_to_string(mode: u32) -> String {
    let chars = [
        (0o400, 'r'),
        (0o200, 'w'),
        (0o100, 'x'),
        (0o040, 'r'),
        (0o020, 'w'),
        (0o010, 'x'),
        (0o004, 'r'),
        (0o002, 'w'),
        (0o001, 'x'),
    ];
    chars
        .iter()
        .map(|(bit, ch)| if mode & bit != 0 { *ch } else { '-' })
        .collect()
}

/// Lists and normalizes one directory's entries: resolves symlinks and sorts.
async fn list_dir_entries(
    sftp: &russh_sftp::client::SftpSession,
    path: &str,
) -> Result<Vec<RemoteEntry>, String> {
    let entries = sftp.read_dir(path).await.map_err(|e| e.to_string())?;

    let mut files: Vec<RemoteEntry> = Vec::new();
    for entry in entries {
        let name = entry.file_name();
        if !labonair_util::fs::is_safe_component(&name) {
            tracing::warn!("ignoring unsafe file name from server in {path}: {name:?}");
            continue;
        }
        let full_path = entry.path();
        let metadata = entry.metadata();
        let is_symlink = metadata.is_symlink();
        let (symlink_target, resolved_is_dir) = if is_symlink {
            // readlink gives the raw target (may be relative).
            let raw_target = sftp.read_link(full_path.as_str()).await.ok();
            // Resolve relative targets against the entry's parent directory
            // so navigation works regardless of how the symlink was created.
            let abs_target = raw_target.as_deref().map(|t| {
                if t.starts_with('/') {
                    t.to_string()
                } else {
                    let parent = std::path::Path::new(&full_path)
                        .parent()
                        .map(|p| p.to_string_lossy().to_string())
                        .unwrap_or_else(|| "/".to_string());
                    format!("{}/{}", parent.trim_end_matches('/'), t)
                }
            });
            // stat() follows the symlink; tells us if the target is a dir.
            let is_target_dir = match abs_target.as_deref() {
                Some(t) => sftp.metadata(t).await.map(|m| m.is_dir()).unwrap_or(false),
                None => false,
            };
            (abs_target, is_target_dir)
        } else {
            (None, metadata.is_dir())
        };
        files.push(RemoteEntry {
            path: full_path,
            name,
            size: metadata.size.unwrap_or(0),
            modified_at: metadata.mtime.unwrap_or(0) as i64,
            is_dir: resolved_is_dir,
            is_symlink,
            symlink_target,
            permissions: mode_to_string(metadata.permissions.unwrap_or(0)),
        });
    }

    files.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then(a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });

    Ok(files)
}

/// Splits an absolute (or relative) POSIX path into its ordered ancestor
/// directories, closest-root-first, ending with `path` itself — e.g.
/// `/a/b/c` -> `["/a", "/a/b", "/a/b/c"]`. Used to emulate `mkdir -p`, which
/// the SFTP subsystem has no direct equivalent for (its `mkdir` only ever
/// creates a single level and errors if any parent is missing).
fn mkdir_ancestors(path: &str) -> Vec<String> {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        return Vec::new();
    }
    let is_absolute = trimmed.starts_with('/');
    let mut out = Vec::new();
    let mut acc = String::new();
    for segment in trimmed.trim_start_matches('/').split('/') {
        if segment.is_empty() {
            continue;
        }
        acc = if acc.is_empty() {
            if is_absolute {
                format!("/{segment}")
            } else {
                segment.to_string()
            }
        } else {
            format!("{acc}/{segment}")
        };
        out.push(acc.clone());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn operations_on_a_vanished_session_report_the_connection_as_lost() {
        let events = EventBus::new();
        let mut seen = events.subscribe();
        let service = SftpTransportService::new(Default::default(), events);
        let handle = SftpSessionHandle::from_ssh_session(SshSessionId::new("t"));
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("runtime");
        let results = runtime.block_on(async {
            [
                service.read_dir(handle.clone(), "/".into()).await.map(drop),
                service
                    .rename(handle.clone(), "/a".into(), "/b".into())
                    .await,
                service.delete(handle.clone(), vec!["/a".into()]).await,
                service.mkdir(handle.clone(), "/a".into(), true).await,
                service.create_file(handle.clone(), "/a".into()).await,
                service.chmod(handle.clone(), "/a".into(), 0o600).await,
            ]
        });
        for result in results {
            assert_eq!(
                result,
                Err(LabonairError::NetworkError(
                    "no SSH session for tab t".into()
                ))
            );
            let event = seen.try_recv().expect("event");
            assert_eq!(event.name, "ssh_connection_lost");
            assert_eq!(event.payload["session_id"], "t");
        }
    }

    #[test]
    fn mkdir_ancestors_splits_absolute_path() {
        assert_eq!(
            mkdir_ancestors("/a/b/c"),
            vec!["/a".to_string(), "/a/b".to_string(), "/a/b/c".to_string()]
        );
    }

    #[test]
    fn mkdir_ancestors_handles_single_segment() {
        assert_eq!(mkdir_ancestors("/a"), vec!["/a".to_string()]);
    }

    #[test]
    fn mkdir_ancestors_handles_relative_path() {
        assert_eq!(
            mkdir_ancestors("a/b"),
            vec!["a".to_string(), "a/b".to_string()]
        );
    }

    #[test]
    fn mkdir_ancestors_strips_trailing_slash() {
        assert_eq!(
            mkdir_ancestors("/a/b/"),
            vec!["/a".to_string(), "/a/b".to_string()]
        );
    }

    #[test]
    fn mkdir_ancestors_root_is_empty() {
        assert_eq!(mkdir_ancestors("/"), Vec::<String>::new());
    }

    #[test]
    fn mkdir_ancestors_empty_string_is_empty() {
        assert_eq!(mkdir_ancestors(""), Vec::<String>::new());
    }

    #[test]
    fn mkdir_ancestors_collapses_repeated_slashes() {
        assert_eq!(
            mkdir_ancestors("/a//b"),
            vec!["/a".to_string(), "/a/b".to_string()]
        );
    }
}
