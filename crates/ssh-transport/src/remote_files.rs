// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The remote-file operations that move file content, behind a port so the
//! replace rules are testable without a server.

use std::future::Future;

use russh_sftp::client::{error::Error as SftpError, SftpSession};
use russh_sftp::protocol::{FileAttributes, OpenFlags, StatusCode};
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RemoteStat {
    pub is_dir: bool,
    pub is_symlink: bool,
    pub size: u64,
    pub mtime: u32,
    pub mode: Option<u32>,
}

#[derive(Debug, Clone)]
pub struct RemoteDirEntry {
    pub name: String,
    pub path: String,
    /// Not followed: a symlink reports itself.
    pub stat: RemoteStat,
}

pub trait RemoteFiles: Send + Sync {
    type Reader: AsyncRead + Unpin + Send;
    type Writer: AsyncWrite + Unpin + Send;

    /// `Ok(None)` only when the path does not exist.
    fn stat(&self, path: &str) -> impl Future<Output = Result<Option<RemoteStat>, String>> + Send;
    /// Like [`Self::stat`], without following a final symlink.
    fn lstat(&self, path: &str) -> impl Future<Output = Result<Option<RemoteStat>, String>> + Send;
    fn read_dir(
        &self,
        path: &str,
    ) -> impl Future<Output = Result<Vec<RemoteDirEntry>, String>> + Send;
    fn canonicalize(&self, path: &str) -> impl Future<Output = Result<String, String>> + Send;
    fn open_read(&self, path: &str) -> impl Future<Output = Result<Self::Reader, String>> + Send;
    /// Exclusive create: fails when the path exists.
    fn create_new(&self, path: &str) -> impl Future<Output = Result<Self::Writer, String>> + Send;
    fn mkdir(&self, path: &str) -> impl Future<Output = Result<(), String>> + Send;
    /// May refuse to replace an existing `to`.
    fn rename(&self, from: &str, to: &str) -> impl Future<Output = Result<(), String>> + Send;
    fn remove_file(&self, path: &str) -> impl Future<Output = Result<(), String>> + Send;
    fn set_mode(&self, path: &str, mode: u32) -> impl Future<Output = Result<(), String>> + Send;
}

fn stat_of(meta: &FileAttributes) -> RemoteStat {
    RemoteStat {
        is_dir: meta.is_dir(),
        is_symlink: meta.is_symlink(),
        size: meta.size.unwrap_or(0),
        mtime: meta.mtime.unwrap_or(0),
        mode: meta.permissions,
    }
}

fn optional(result: Result<FileAttributes, SftpError>) -> Result<Option<RemoteStat>, String> {
    match result {
        Ok(meta) => Ok(Some(stat_of(&meta))),
        Err(SftpError::Status(status)) if status.status_code == StatusCode::NoSuchFile => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

impl RemoteFiles for SftpSession {
    type Reader = russh_sftp::client::fs::File;
    type Writer = russh_sftp::client::fs::File;

    async fn stat(&self, path: &str) -> Result<Option<RemoteStat>, String> {
        optional(self.metadata(path).await)
    }

    async fn lstat(&self, path: &str) -> Result<Option<RemoteStat>, String> {
        optional(self.symlink_metadata(path).await)
    }

    async fn read_dir(&self, path: &str) -> Result<Vec<RemoteDirEntry>, String> {
        let entries = SftpSession::read_dir(self, path)
            .await
            .map_err(|e| e.to_string())?;
        Ok(entries
            .map(|entry| RemoteDirEntry {
                name: entry.file_name(),
                path: entry.path(),
                stat: stat_of(&entry.metadata()),
            })
            .collect())
    }

    async fn canonicalize(&self, path: &str) -> Result<String, String> {
        SftpSession::canonicalize(self, path)
            .await
            .map_err(|e| e.to_string())
    }

    async fn open_read(&self, path: &str) -> Result<Self::Reader, String> {
        self.open(path).await.map_err(|e| e.to_string())
    }

    async fn create_new(&self, path: &str) -> Result<Self::Writer, String> {
        self.open_with_flags(
            path,
            OpenFlags::CREATE | OpenFlags::EXCLUDE | OpenFlags::WRITE,
        )
        .await
        .map_err(|e| e.to_string())
    }

    async fn mkdir(&self, path: &str) -> Result<(), String> {
        self.create_dir(path).await.map_err(|e| e.to_string())
    }

    async fn rename(&self, from: &str, to: &str) -> Result<(), String> {
        SftpSession::rename(self, from, to)
            .await
            .map_err(|e| e.to_string())
    }

    async fn remove_file(&self, path: &str) -> Result<(), String> {
        SftpSession::remove_file(self, path)
            .await
            .map_err(|e| e.to_string())
    }

    async fn set_mode(&self, path: &str, mode: u32) -> Result<(), String> {
        let attributes = FileAttributes {
            permissions: Some(mode),
            ..FileAttributes::default()
        };
        self.set_metadata(path, attributes)
            .await
            .map_err(|e| e.to_string())
    }
}

/// Whether finishing a staged write may replace an existing target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Existing {
    Replace,
    Keep,
}

/// A unique sibling of `target` to stage content in.
pub fn part_path(target: &str) -> String {
    let (dir, name) = target.split_at(target.rfind('/').map_or(0, |i| i + 1));
    // Most filesystems cap a name at 255 bytes.
    let mut end = name.len().min(200);
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    format!(
        "{dir}{}.{}.part",
        &name[..end],
        uuid::Uuid::new_v4().simple()
    )
}

/// The path to write for `path`: a symlink is written through, not replaced.
pub async fn resolve_link<R: RemoteFiles>(remote: &R, path: &str) -> Result<String, String> {
    match remote.lstat(path).await? {
        Some(stat) if stat.is_symlink => remote
            .canonicalize(path)
            .await
            .map_err(|e| format!("resolve link({path}) failed: {e}")),
        _ => Ok(path.to_string()),
    }
}

/// Move the finished `part` onto `target`. The old target survives any failure.
pub async fn promote<R: RemoteFiles>(
    remote: &R,
    part: &str,
    target: &str,
    existing: Existing,
) -> Result<(), String> {
    let failed = |e: String| format!("rename to {target} failed: {e}");
    let Some(old) = remote.stat(target).await? else {
        return remote.rename(part, target).await.map_err(failed);
    };
    if existing == Existing::Keep {
        return Err(format!("{target} already exists"));
    }
    if old.is_dir {
        return Err(format!("{target} is a directory"));
    }
    if let Some(mode) = old.mode {
        if let Err(e) = remote.set_mode(part, mode & 0o7777).await {
            tracing::warn!("[sftp] could not keep permissions of {target}: {e}");
        }
    }
    if remote.rename(part, target).await.is_ok() {
        return Ok(());
    }
    // SFTP rename refuses to overwrite on many servers: move the old file
    // aside and put it back if the second rename fails.
    let backup = part_path(target);
    remote.rename(target, &backup).await.map_err(failed)?;
    if let Err(e) = remote.rename(part, target).await {
        return Err(match remote.rename(&backup, target).await {
            Ok(()) => failed(e),
            Err(restore) => format!(
                "{}; the previous file is at {backup} (restore failed: {restore})",
                failed(e)
            ),
        });
    }
    if let Err(e) = remote.remove_file(&backup).await {
        tracing::warn!("[sftp] could not remove {backup}: {e}");
    }
    Ok(())
}

/// Best-effort removal of a staged file after a failure.
pub async fn discard<R: RemoteFiles>(remote: &R, part: &str) {
    if let Err(e) = remote.remove_file(part).await {
        tracing::warn!("[sftp] could not remove partial file {part}: {e}");
    }
}

/// What identifies the server copy an edit was based on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EditStamp {
    pub size: u64,
    pub mtime: u32,
}

impl From<RemoteStat> for EditStamp {
    fn from(stat: RemoteStat) -> Self {
        Self {
            size: stat.size,
            mtime: stat.mtime,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum EditUpload {
    /// Carries the stamp of the new server copy, when it could be read.
    Saved(Option<EditStamp>),
    ChangedOnServer,
}

/// Replace `path` with `data`, unless the server copy no longer matches `base`.
pub async fn upload_edit<R: RemoteFiles>(
    remote: &R,
    path: &str,
    data: &[u8],
    base: Option<EditStamp>,
    overwrite_changed: bool,
) -> Result<EditUpload, String> {
    let target = resolve_link(remote, path).await?;
    if !overwrite_changed {
        let current = remote.stat(&target).await?.map(EditStamp::from);
        if base.is_none() || current != base {
            return Ok(EditUpload::ChangedOnServer);
        }
    }
    let part = part_path(&target);
    let mut writer = remote
        .create_new(&part)
        .await
        .map_err(|e| format!("create remote({part}) failed: {e}"))?;
    let result = async {
        writer.write_all(data).await.map_err(|e| e.to_string())?;
        writer.shutdown().await.map_err(|e| e.to_string())?;
        promote(remote, &part, &target, Existing::Replace).await
    }
    .await;
    if let Err(e) = result {
        discard(remote, &part).await;
        return Err(e);
    }
    let stamp = remote.stat(&target).await.ok().flatten();
    Ok(EditUpload::Saved(stamp.map(EditStamp::from)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{DirRemote, Scratch};

    async fn base(remote: &DirRemote, path: &str) -> Option<EditStamp> {
        remote.stat(path).await.unwrap().map(EditStamp::from)
    }

    #[tokio::test]
    async fn changed_on_server_is_detected_and_not_overwritten() {
        let dir = Scratch::new();
        let remote = DirRemote::default();
        let path = dir.file("f", "old");
        let stamp = base(&remote, &path).await;
        std::fs::write(&path, "changed elsewhere").unwrap();

        let result = upload_edit(&remote, &path, b"mine", stamp, false).await;
        assert_eq!(result, Ok(EditUpload::ChangedOnServer));
        assert_eq!(dir.read("f"), "changed elsewhere");

        let forced = upload_edit(&remote, &path, b"mine", stamp, true).await;
        assert!(matches!(forced, Ok(EditUpload::Saved(Some(_)))));
        assert_eq!(dir.read("f"), "mine");
        assert_eq!(dir.names(), ["f"]);
    }

    #[tokio::test]
    async fn unchanged_server_copy_is_saved_even_without_overwriting_rename() {
        let dir = Scratch::new();
        let remote = DirRemote::default();
        let path = dir.file("f", "old");
        let stamp = base(&remote, &path).await;

        let result = upload_edit(&remote, &path, b"new", stamp, false).await;
        assert!(matches!(result, Ok(EditUpload::Saved(Some(_)))));
        assert_eq!(dir.read("f"), "new");
        assert_eq!(dir.names(), ["f"]);
    }

    #[tokio::test]
    async fn failed_final_rename_keeps_the_old_target() {
        let dir = Scratch::new();
        let remote = DirRemote {
            refuse_part_rename: true,
            ..DirRemote::default()
        };
        let path = dir.file("f", "old");

        assert!(upload_edit(&remote, &path, b"new", None, true)
            .await
            .is_err());
        assert_eq!(dir.read("f"), "old");
        assert_eq!(dir.names(), ["f"]);
    }
}
