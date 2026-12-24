// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The `RemoteServices` handles: the injected SSH and SFTP services every
//! remote pane, connection and transfer of this window goes through.

use std::sync::Arc;

use labonair_sftp::{SftpBrowserService, SftpSessionService};
use labonair_ssh::{SshConnectionService, SshRemoteCommandService};

pub(crate) struct RemoteServices {
    pub(crate) ssh: Arc<dyn SshConnectionService>,
    pub(crate) ssh_remote: Arc<dyn SshRemoteCommandService>,
    pub(crate) sftp_session: Arc<dyn SftpSessionService>,
    pub(crate) sftp_browser: Arc<dyn SftpBrowserService>,
}
