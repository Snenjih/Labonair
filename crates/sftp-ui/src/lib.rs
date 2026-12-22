// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Dual-pane SFTP file browser.
//!
//! A resizable two-pane browser (local filesystem on the left, the connected
//! host's filesystem over SFTP on the right) with an address bar +
//! up/reload/hidden-toggle per pane, inline rename / new file / new folder, a
//! right-click context menu, a permissions (chmod/chown) dialog and a
//! properties dialog. The transfer *queue* UI lives in `labonair-transfers-ui`;
//! this module only *triggers* transfers (drag between panes + context-menu
//! upload/download) through registered commands.
//!
//! Remote work is injected through the focused SSH/SFTP capability contracts.
//! This view does not know about russh handles, backend state, or host storage.
//!
//! Constraints:
//! * Rows are virtualised with GPUI's [`uniform_list`]. The inline rename /
//!   new-file / new-folder text field is a pinned row above the list; during a
//!   rename the edited entry is hidden from the list so it isn't shown twice.
//! * The two panes are a draggable split (`split_ratio`, persisted); a header
//!   toggle shows both, only local or only remote (`sftpPaneLayout`,
//!   persisted). A hidden pane is not rendered but keeps its path, so
//!   context-menu transfers still target it;
//!   multi-select uses Cmd/Shift-click plus an index-based marquee, since only
//!   the on-screen row window is ever materialised.
//! * The `Created` column has no SFTP equivalent: SFTPv3 (what `russh-sftp`
//!   and OpenSSH servers speak) exposes no birth-time attribute, so it is
//!   local-pane-only.
//! * Remote-edit conflicts are detected by size and modification time
//!   (one-second resolution), not by content.
//!
//! A host constructs [`SftpView`] from [`SftpServices`], handles connection and
//! log state through [`SftpEvent`], and registers file actions through the
//! command provider.

pub mod command_provider;
pub mod problems;
mod view;

pub use view::{
    SftpCommandCallback, SftpCommandDispatch, SftpEvent, SftpLocation, SftpServices, SftpView,
    Side as SftpSide,
};
