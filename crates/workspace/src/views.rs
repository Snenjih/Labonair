// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Workspace-hosted views that remain part of Workspace orchestration.
//!
//! `git_graph` lives in `labonair-panel-git-graph`; `hosts` reaches the Hosts UI through the narrow
//! `labonair-hosts-host::HostView` contract; the connection-status store is
//! `crate::ssh_connection`. The editor module is a re-export; its implementation belongs to
//! `labonair-editor-ui`.

pub mod terminal;
pub(crate) mod terminal_activity;
