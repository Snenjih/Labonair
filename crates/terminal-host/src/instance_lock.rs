// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The single-instance lock of a host: its holder is the host, and whether one
//! exists is read from the lock, not from the socket (ADR 0006).

use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::time::{Duration, Instant};

use crate::server::{HostPaths, ServerError};

/// Holds the `flock` for the daemon's lifetime (released on drop / exit).
pub(crate) struct InstanceLock(
    #[allow(dead_code, reason = "the file is held only for its flock")] std::fs::File,
);

/// How long [`InstanceLock::acquire`] waits out a presence check.
const LOCK_RETRY: Duration = Duration::from_millis(300);

/// The pid of the process holding the host lock, if one does. Creates nothing.
pub(crate) fn running_pid(paths: &HostPaths) -> Option<u32> {
    let mut file = std::fs::File::open(&paths.lock).ok()?;
    // SAFETY: `flock` on an open descriptor; closing it releases the lock.
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_SH | libc::LOCK_NB) } == 0 {
        return None;
    }
    let mut text = String::new();
    io::Read::read_to_string(&mut file, &mut text).ok()?;
    Some(text.trim().parse().unwrap_or(0))
}

impl InstanceLock {
    pub(crate) fn acquire(path: &Path) -> Result<Self, ServerError> {
        use std::io::Write;
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .mode(0o600)
            .open(path)?;
        let deadline = Instant::now() + LOCK_RETRY;
        while unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::WouldBlock {
                return Err(error.into());
            }
            if Instant::now() >= deadline {
                return Err(ServerError::AlreadyRunning);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = file.set_len(0);
        let _ = write!(file, "{}", std::process::id());
        Ok(Self(file))
    }
}
