// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Platform sleep-prevention requests, managed off the UI thread.

#[cfg(target_os = "macos")]
use std::process::{Command, Stdio};
use std::{
    io,
    process::Child,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError, Sender},
        Arc,
    },
    time::Duration,
};

pub struct KeepAwakeController {
    requests: Option<Sender<bool>>,
    active: Arc<AtomicBool>,
}

impl KeepAwakeController {
    pub fn new() -> Self {
        let (requests, receiver) = mpsc::channel();
        let active = Arc::new(AtomicBool::new(false));
        let requests = match std::thread::Builder::new()
            .name("labonair-keep-awake".into())
            .spawn(move || run_worker(receiver))
        {
            Ok(_) => Some(requests),
            Err(error) => {
                tracing::warn!(%error, "could not start keep-awake worker");
                None
            }
        };
        Self { requests, active }
    }

    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::Relaxed)
    }

    pub fn set_active(&self, active: bool) {
        let Some(requests) = &self.requests else {
            return;
        };
        if self.active.swap(active, Ordering::Relaxed) != active && requests.send(active).is_err() {
            self.active.store(false, Ordering::Relaxed);
            tracing::warn!("keep-awake worker is unavailable");
        }
    }
}

impl Default for KeepAwakeController {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for KeepAwakeController {
    fn drop(&mut self) {
        if let Some(requests) = &self.requests {
            let _ = requests.send(false);
        }
    }
}

fn run_worker(requests: mpsc::Receiver<bool>) {
    let mut desired = false;
    let mut request: Option<KeepAwakeRequest> = None;
    loop {
        if desired
            && !request
                .as_mut()
                .is_some_and(|request| request.is_active().unwrap_or(false))
        {
            request = match KeepAwakeRequest::acquire() {
                Ok(request) => Some(request),
                Err(error) => {
                    tracing::warn!(%error, "could not prevent idle system sleep for active agent");
                    None
                }
            };
        } else if !desired {
            request = None;
        }

        let message = if desired {
            requests.recv_timeout(Duration::from_secs(10))
        } else {
            match requests.recv() {
                Ok(active) => {
                    desired = active;
                    continue;
                }
                Err(_) => break,
            }
        };
        match message {
            Ok(active) => desired = active,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
}

struct KeepAwakeRequest(Child);

impl KeepAwakeRequest {
    fn acquire() -> io::Result<Self> {
        #[cfg(target_os = "macos")]
        let mut command = {
            let mut command = Command::new("caffeinate");
            command.arg("-i");
            command
        };

        #[cfg(not(target_os = "macos"))]
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "keep-awake is unsupported on this platform",
        ));

        #[cfg(target_os = "macos")]
        {
            let child = command
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()?;
            Ok(Self(child))
        }
    }

    fn is_active(&mut self) -> io::Result<bool> {
        self.0.try_wait().map(|status| status.is_none())
    }
}

impl Drop for KeepAwakeRequest {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
