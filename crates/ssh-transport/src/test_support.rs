// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! A directory-backed [`RemoteFiles`] with injectable faults, for tests.

use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::task::{Context, Poll};

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio_util::sync::CancellationToken;

use crate::remote_files::{RemoteDirEntry, RemoteFiles, RemoteStat};

/// What happens once a stream has moved its first chunk.
#[derive(Clone)]
pub enum Fault {
    Disconnect,
    Cancel(CancellationToken),
}

/// Like many SFTP servers, `rename` never overwrites.
#[derive(Default)]
pub struct DirRemote {
    pub read_fault: Option<Fault>,
    pub write_fault: Option<Fault>,
    pub refuse_create: bool,
    pub refuse_mkdir: bool,
    pub refuse_part_rename: bool,
    /// Extra name reported by every `read_dir`.
    pub extra_name: Option<String>,
}

pub struct Stream {
    file: tokio::fs::File,
    fault: Option<Fault>,
    moved: bool,
}

impl Stream {
    fn trip(&self) -> Option<Poll<std::io::Result<()>>> {
        match self.fault.as_ref().filter(|_| self.moved)? {
            Fault::Disconnect => Some(Poll::Ready(Err(std::io::Error::other("connection lost")))),
            Fault::Cancel(token) => {
                token.cancel();
                Some(Poll::Pending)
            }
        }
    }
}

impl AsyncRead for Stream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        if let Some(tripped) = self.trip() {
            return tripped;
        }
        let poll = Pin::new(&mut self.file).poll_read(cx, buf);
        self.moved |= poll.is_ready();
        poll
    }
}

impl AsyncWrite for Stream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        if let Some(tripped) = self.trip() {
            return tripped.map(|r| r.map(|()| 0));
        }
        let poll = Pin::new(&mut self.file).poll_write(cx, buf);
        self.moved |= poll.is_ready();
        poll
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.file).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.file).poll_shutdown(cx)
    }
}

fn stat_of(meta: &std::fs::Metadata) -> RemoteStat {
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs() as u32);
    RemoteStat {
        is_dir: meta.is_dir(),
        is_symlink: meta.is_symlink(),
        size: meta.len(),
        mtime,
        mode: None,
    }
}

fn optional(result: std::io::Result<std::fs::Metadata>) -> Result<Option<RemoteStat>, String> {
    match result {
        Ok(meta) => Ok(Some(stat_of(&meta))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

fn text(e: std::io::Error) -> String {
    e.to_string()
}

impl RemoteFiles for DirRemote {
    type Reader = Stream;
    type Writer = Stream;

    async fn stat(&self, path: &str) -> Result<Option<RemoteStat>, String> {
        optional(std::fs::metadata(path))
    }

    async fn lstat(&self, path: &str) -> Result<Option<RemoteStat>, String> {
        optional(std::fs::symlink_metadata(path))
    }

    async fn read_dir(&self, path: &str) -> Result<Vec<RemoteDirEntry>, String> {
        let mut out = Vec::new();
        for entry in std::fs::read_dir(path).map_err(text)? {
            let entry = entry.map_err(text)?;
            out.push(RemoteDirEntry {
                name: entry.file_name().to_string_lossy().into_owned(),
                path: entry.path().to_string_lossy().into_owned(),
                stat: stat_of(&entry.metadata().map_err(text)?),
            });
        }
        if let (Some(name), Some(first)) = (&self.extra_name, out.first().cloned()) {
            out.push(RemoteDirEntry {
                name: name.clone(),
                ..first
            });
        }
        Ok(out)
    }

    async fn canonicalize(&self, path: &str) -> Result<String, String> {
        std::fs::canonicalize(path)
            .map(|p| p.to_string_lossy().into_owned())
            .map_err(text)
    }

    async fn open_read(&self, path: &str) -> Result<Stream, String> {
        Ok(Stream {
            file: tokio::fs::File::open(path).await.map_err(text)?,
            fault: self.read_fault.clone(),
            moved: false,
        })
    }

    async fn create_new(&self, path: &str) -> Result<Stream, String> {
        if self.refuse_create {
            return Err("permission denied".into());
        }
        let file = tokio::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .await
            .map_err(text)?;
        Ok(Stream {
            file,
            fault: self.write_fault.clone(),
            moved: false,
        })
    }

    async fn mkdir(&self, path: &str) -> Result<(), String> {
        if self.refuse_mkdir {
            return Err("permission denied".into());
        }
        std::fs::create_dir(path).map_err(text)
    }

    async fn rename(&self, from: &str, to: &str) -> Result<(), String> {
        let from_part = from.ends_with(".part") && !to.ends_with(".part");
        if Path::new(to).exists() || (self.refuse_part_rename && from_part && !is_restore(from)) {
            return Err("failure".into());
        }
        std::fs::rename(from, to).map_err(text)
    }

    async fn remove_file(&self, path: &str) -> Result<(), String> {
        std::fs::remove_file(path).map_err(text)
    }

    async fn set_mode(&self, _: &str, _: u32) -> Result<(), String> {
        Ok(())
    }
}

/// The moved-aside original also ends in `.part`; only it holds `old`.
fn is_restore(from: &str) -> bool {
    std::fs::read(from).is_ok_and(|content| content == b"old")
}

/// A temporary directory removed on drop.
pub struct Scratch(PathBuf);

impl Default for Scratch {
    fn default() -> Self {
        Self::new()
    }
}

impl Scratch {
    pub fn new() -> Self {
        let dir =
            std::env::temp_dir().join(format!("labonair-remote-{}", uuid::Uuid::new_v4().simple()));
        if let Err(e) = std::fs::create_dir_all(&dir) {
            tracing::error!("scratch dir: {e}");
        }
        Self(dir)
    }

    pub fn path(&self, name: &str) -> String {
        self.0.join(name).to_string_lossy().into_owned()
    }

    pub fn file(&self, name: &str, content: &str) -> String {
        let path = self.path(name);
        if let Err(e) = std::fs::write(&path, content) {
            tracing::error!("scratch file: {e}");
        }
        path
    }

    pub fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.path(name)).unwrap_or_default()
    }

    pub fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(&self.0)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
