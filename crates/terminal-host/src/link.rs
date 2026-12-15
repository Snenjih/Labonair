// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The one owner of the app <-> host link (ADR 0006): finding, starting,
//! replacing, restarting and watching the host of a data directory all happen
//! here, and everything else follows the published [`Link`].
//!
//! Whether a host exists is decided by its `host.lock`, never by the socket: a
//! hung host still holds the lock and is [`Link::Unresponsive`], not absent.

use std::collections::VecDeque;
use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use labonair_util::sync::lock;

use crate::client::{ClientError, DaemonInfo, HostClient, Inner};
use crate::instance_lock::running_pid;
use crate::protocol::{Message, SkewDirection};

/// What this process knows about the host of its data directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Link {
    /// No host process exists.
    Absent,
    /// A host is being started or a lost connection restored.
    Starting,
    /// Connected to a host of the same API revision. `generation` changes with
    /// every connection: leases and subscriptions are bound to one.
    Connected { host: DaemonInfo, generation: u64 },
    /// Connected to a host of another revision; only recovery requests work.
    Incompatible {
        host: DaemonInfo,
        sessions: u32,
        direction: SkewDirection,
    },
    /// A host process exists but does not answer.
    Unresponsive { pid: u32 },
    /// The host could not be started or keeps stopping.
    Failed(String),
}

impl Link {
    /// The host line shared by the status item and Settings.
    pub fn describe(&self) -> String {
        match self {
            Self::Absent => "No host is running".into(),
            Self::Starting => "The host is starting".into(),
            Self::Connected { host, .. } => format!(
                "Host version {} (API revision {}, pid {})",
                host.build_id, host.revision, host.pid
            ),
            Self::Incompatible { host, sessions, .. } => format!(
                "Host version {} (API revision {}), {sessions} sessions",
                host.build_id, host.revision
            ),
            Self::Unresponsive { pid } => format!("Host process {pid} does not answer"),
            Self::Failed(reason) => reason.clone(),
        }
    }
}

/// Starts a host process for a data directory. The receiver yields once, when
/// that process ends.
pub type Launcher =
    Arc<dyn Fn(&Path) -> Result<Receiver<Result<(), String>>, String> + Send + Sync>;

/// Waits and bounds of the link; tests shorten them.
#[derive(Debug, Clone, Copy)]
pub struct Timing {
    /// How often a host is looked for while not connected.
    pub look: Duration,
    /// Pause between liveness probes; two unanswered ones end the connection.
    pub ping: Duration,
    /// How long a running host gets to answer a handshake.
    pub settle: Duration,
    /// How long a started host gets to answer.
    pub start: Duration,
    /// How long a stopping host gets to release its lock.
    pub stop: Duration,
    /// Automatic restarts within [`Self::restart_window`] before giving up.
    pub restarts: usize,
    pub restart_window: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            look: Duration::from_secs(2),
            ping: Duration::from_secs(10),
            settle: Duration::from_secs(2),
            start: Duration::from_secs(10),
            stop: Duration::from_secs(3),
            restarts: 3,
            restart_window: Duration::from_secs(60),
        }
    }
}

const POLL: Duration = Duration::from_millis(25);

/// What wakes the supervising thread early.
pub(crate) enum Wake {
    /// The connection ended without anyone asking for it.
    Crashed,
    /// A shared handle was created and an existing host should be looked for.
    Look,
}

impl HostClient {
    /// The published link; the receiver sees every later change.
    pub fn link(&self) -> tokio::sync::watch::Receiver<Link> {
        self.inner.link.subscribe()
    }

    pub fn current_link(&self) -> Link {
        self.inner.link.borrow().clone()
    }

    /// Connect, starting a host when none exists and replacing an idle one of
    /// another build. From now on a crashed host is started again. Blocking.
    pub fn ensure(&self) -> Result<(), String> {
        let _driving = lock(&self.inner.driving);
        self.inner.wanted.store(true, Ordering::SeqCst);
        // An explicit request gets a fresh restart budget.
        lock(&self.inner.restarts).clear();
        self.supervise();
        self.establish(true)
    }

    /// Connect to an existing host. Never starts, stops or replaces one.
    pub fn observe(&self) -> Result<(), String> {
        let _driving = lock(&self.inner.driving);
        self.supervise();
        self.establish(false)
    }

    /// [`Self::observe`] with the failure as a [`ClientError`]: a host that
    /// exists but does not answer is a timeout, none at all is not connected.
    pub fn reach(&self) -> Result<(), ClientError> {
        self.observe().map_err(|error| match self.current_link() {
            Link::Unresponsive { .. } => ClientError::Timeout,
            Link::Absent | Link::Failed(_) => ClientError::NotConnected,
            Link::Starting | Link::Connected { .. } | Link::Incompatible { .. } => {
                ClientError::Host(error)
            }
        })
    }

    /// Stop the host with all its sessions and start a fresh one. A hung host
    /// is killed. A newer host is left alone.
    pub fn restart(&self) -> Result<(), String> {
        let _driving = lock(&self.inner.driving);
        self.supervise();
        self.halt()?;
        self.inner.wanted.store(true, Ordering::SeqCst);
        lock(&self.inner.restarts).clear();
        self.start_host()
    }

    /// Stop the host with all its sessions and keep it stopped.
    pub fn stop(&self) -> Result<(), String> {
        // First, so a recovery in progress does not start the host again.
        self.inner.wanted.store(false, Ordering::SeqCst);
        let _driving = lock(&self.inner.driving);
        if !self.is_connected() && running_pid(&self.inner.paths).is_none() {
            return Err("no background session host is running".into());
        }
        self.halt()
    }

    pub(crate) fn publish(&self, link: Link) {
        let changed = self.inner.link.send_if_modified(|current| {
            let changed = *current != link;
            if changed {
                *current = link.clone();
            }
            changed
        });
        if changed && !matches!(link, Link::Connected { .. } | Link::Starting) {
            for sink in self.sinks() {
                sink.unavailable(&link);
            }
        }
    }

    fn establish(&self, may_start: bool) -> Result<(), String> {
        if !self.is_connected() {
            match running_pid(&self.inner.paths) {
                Some(pid) => {
                    if let Err(error) = self.join(pid) {
                        // The host was on its way out: its lock is free now.
                        if may_start && running_pid(&self.inner.paths).is_none() {
                            return self.start_host();
                        }
                        return Err(error);
                    }
                }
                None if may_start => return self.start_host(),
                None => {
                    // A recovery in progress or a failure is not undone by looking.
                    if !matches!(self.current_link(), Link::Failed(_) | Link::Starting) {
                        self.publish(Link::Absent);
                    }
                    return Err("no background session host is running".into());
                }
            }
        }
        if may_start {
            self.replace_if_idle()?;
        }
        Ok(())
    }

    /// Connect to the existing host process `pid`.
    fn join(&self, pid: u32) -> Result<(), String> {
        let deadline = Instant::now() + self.inner.timing().settle;
        loop {
            let error = match self.reconnect() {
                Ok(()) => return Ok(()),
                Err(error) => error,
            };
            if running_pid(&self.inner.paths).is_none() {
                self.publish(Link::Absent);
                return Err(format!("the session host stopped: {error}"));
            }
            if Instant::now() >= deadline {
                self.publish(Link::Unresponsive { pid });
                return Err(format!("the session host does not answer: {error}"));
            }
            std::thread::sleep(POLL);
        }
    }

    fn start_host(&self) -> Result<(), String> {
        self.publish(Link::Starting);
        self.launch_and_connect().inspect_err(|error| {
            self.publish(Link::Failed(error.clone()));
        })
    }

    fn launch_and_connect(&self) -> Result<(), String> {
        let launcher = Arc::clone(&lock(&self.inner.launcher));
        let mut exited = launcher(&self.inner.data_dir)?;
        let deadline = Instant::now() + self.inner.timing().start;
        loop {
            if self.reconnect().is_ok() {
                return Ok(());
            }
            match exited.try_recv() {
                // Exit 0: another host held the lock. If it is gone by now,
                // it was on its way out and this one has to be started again.
                Ok(Ok(())) => {
                    if running_pid(&self.inner.paths).is_none() {
                        exited = launcher(&self.inner.data_dir)?;
                    }
                }
                Ok(Err(error)) => return Err(error),
                Err(TryRecvError::Empty | TryRecvError::Disconnected) => {}
            }
            if Instant::now() >= deadline {
                return Err(format!(
                    "the session host did not start in time; see {}",
                    self.inner.paths.log.display()
                ));
            }
            std::thread::sleep(POLL);
        }
    }

    /// Once per connection: a host that holds nothing and was built from
    /// another helper, or speaks an older revision, is exchanged (ADR 0006).
    fn replace_if_idle(&self) -> Result<(), String> {
        let generation = match self.current_link() {
            Link::Connected { host, generation } => {
                let bundled = (*lock(&self.inner.bundled_hash))();
                if bundled.is_none() || host.helper_hash == bundled {
                    return Ok(());
                }
                generation
            }
            Link::Incompatible {
                direction: SkewDirection::HostOlder,
                ..
            } => self.generation(),
            _ => return Ok(()),
        };
        if self.inner.checked.swap(generation, Ordering::SeqCst) == generation {
            return Ok(());
        }
        self.shutdown_if_idle();
        if self.released(self.inner.timing().stop) {
            return self.start_host();
        }
        tracing::debug!("the session host is busy; keeping it");
        Ok(())
    }

    /// Whether the connection ended and the lock became free within `bound`.
    /// A host that refuses an idle stop keeps the connection open.
    fn released(&self, bound: Duration) -> bool {
        let deadline = Instant::now() + bound;
        while Instant::now() < deadline {
            if !self.is_connected() && running_pid(&self.inner.paths).is_none() {
                return true;
            }
            std::thread::sleep(POLL);
        }
        false
    }

    fn halt(&self) -> Result<(), String> {
        if !self.is_connected() {
            if let Some(pid) = running_pid(&self.inner.paths) {
                // A hung host cannot be asked; it is killed below.
                let _ = self.join(pid);
            }
        }
        if let Link::Incompatible {
            sessions,
            direction,
            ..
        } = self.current_link()
        {
            if !direction.can_restart() {
                return Err(direction.notice(sessions));
            }
        }
        let bound = self.inner.timing().stop;
        self.shutdown();
        if !self.released(bound) {
            if let Some(pid) = running_pid(&self.inner.paths) {
                kill_host(pid)?;
                self.drop_connection();
                if !self.released(bound) {
                    return Err(format!("session host process {pid} could not be stopped"));
                }
            }
        }
        self.publish(Link::Absent);
        Ok(())
    }

    /// Start the supervising thread once.
    pub(crate) fn supervise(&self) {
        let Some(wake) = lock(&self.inner.wake_rx).take() else {
            return;
        };
        let inner = Arc::downgrade(&self.inner);
        let spawned = std::thread::Builder::new()
            .name("labonair-host-link".into())
            .spawn(move || supervisor(inner, wake));
        match spawned {
            Ok(_) => {
                let _ = self.inner.wake.send(Wake::Look);
            }
            Err(error) => tracing::error!(%error, "the session host is not supervised"),
        }
    }

    /// Start a crashed host again, a bounded number of times. The link
    /// operations stay available between the attempts.
    fn recover(&self) {
        let timing = self.inner.timing();
        loop {
            let _driving = lock(&self.inner.driving);
            if self.is_connected() || !self.inner.wanted.load(Ordering::SeqCst) {
                return;
            }
            {
                let mut restarts = lock(&self.inner.restarts);
                restarts.retain(|at| at.elapsed() < timing.restart_window);
                if restarts.len() >= timing.restarts {
                    break;
                }
                restarts.push_back(Instant::now());
            }
            if let Err(error) = self.establish(true) {
                tracing::warn!(%error, "restarting the session host failed");
                drop(_driving);
                std::thread::sleep(timing.look);
            }
        }
        self.publish(Link::Failed(format!(
            "The session host keeps stopping; see {}",
            self.inner.paths.log.display()
        )));
    }

    /// Look for a host that appeared, without starting one.
    fn look(&self) {
        if self.inner.closed.load(Ordering::SeqCst) {
            return;
        }
        let Ok(_driving) = self.inner.driving.try_lock() else {
            return;
        };
        if !self.is_connected() {
            if let Some(pid) = running_pid(&self.inner.paths) {
                if let Err(error) = self.join(pid) {
                    tracing::debug!(%error, "no answer from the session host");
                }
            }
        }
    }

    /// Send a liveness probe; end a connection that ignored two of them.
    fn ping(&self, missed: &mut u32, sent: &mut Option<Instant>) {
        // Not while another operation changes the connection.
        let Ok(_driving) = self.inner.driving.try_lock() else {
            return;
        };
        if !self.is_connected() {
            return;
        }
        let heard = *lock(&self.inner.heard);
        match *sent {
            Some(at) if heard < at => *missed += 1,
            _ => *missed = 0,
        }
        if *missed >= 2 {
            if let Some(pid) = running_pid(&self.inner.paths) {
                self.drop_connection();
                self.publish(Link::Unresponsive { pid });
            }
            (*missed, *sent) = (0, None);
            return;
        }
        *sent = Some(Instant::now());
        self.send_control(&Message::Ping);
    }
}

fn supervisor(inner: Weak<Inner>, wake: Receiver<Wake>) {
    let (mut missed, mut sent) = (0, None);
    loop {
        let Some(pause) = inner.upgrade().map(|inner| {
            let client = HostClient { inner };
            let timing = client.inner.timing();
            if client.is_connected() {
                timing.ping
            } else {
                timing.look
            }
        }) else {
            return;
        };
        let woken = wake.recv_timeout(pause);
        let Some(client) = inner.upgrade().map(|inner| HostClient { inner }) else {
            return;
        };
        match woken {
            Ok(Wake::Crashed) => {
                (missed, sent) = (0, None);
                if client.inner.wanted.load(Ordering::SeqCst) {
                    client.recover();
                } else {
                    client.look();
                }
            }
            Ok(Wake::Look) => {
                (missed, sent) = (0, None);
                client.look();
            }
            Err(RecvTimeoutError::Timeout) if client.is_connected() => {
                client.ping(&mut missed, &mut sent);
            }
            Err(RecvTimeoutError::Timeout) => {
                (missed, sent) = (0, None);
                client.look();
            }
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

/// SIGKILL the holder of the host lock. Never this process (in-process hosts).
fn kill_host(pid: u32) -> Result<(), String> {
    let target = i32::try_from(pid).ok().filter(|pid| *pid > 1);
    match target {
        Some(target) if pid != std::process::id() => {
            // SAFETY: plain syscall on the pid read from the held host lock.
            unsafe { libc::kill(target, libc::SIGKILL) };
            Ok(())
        }
        _ => Err(format!("session host process {pid} cannot be killed")),
    }
}

/// The restart history of one client.
pub(crate) type Restarts = VecDeque<Instant>;
