// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Stable command ids owned by the Hosts capability.

use labonair_commands_core::CommandId;

pub const NEW_SSH_TAB: CommandId = CommandId::new("tab::NewSsh");
pub const NEW_SFTP_TAB: CommandId = CommandId::new("tab::NewSftp");
pub const HOST_EDIT: CommandId = CommandId::new("host::Edit");
pub const HOST_DUPLICATE: CommandId = CommandId::new("host::Duplicate");
pub const HOST_DELETE: CommandId = CommandId::new("host::Delete");
pub const HOST_DELETE_GROUP: CommandId = CommandId::new("host::DeleteGroup");
pub const HOST_DELETE_CREDENTIAL: CommandId = CommandId::new("host::DeleteCredential");
