// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Detached session host (ADR 0006): wire [`protocol`] and the daemon
//! [`server`]. GPUI-free; the daemon hosts the SSH stack through [`stack`].

#[cfg(unix)]
pub mod client;
#[cfg(unix)]
mod instance_lock;
#[cfg(unix)]
pub mod limits;
pub mod link;
pub mod protocol;
#[cfg(unix)]
pub mod proxy;
mod resume_storage;
#[cfg(unix)]
pub mod server;
#[cfg(unix)]
mod session_snapshot;
mod skew;
#[cfg(unix)]
pub mod spawn;
#[cfg(unix)]
pub mod stack;
