// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Stable identities for the snippets capability commands.

use labonair_commands_core::CommandId;

pub const RUN: CommandId = CommandId::new("snippets::Run");
pub const INSERT: CommandId = CommandId::new("snippets::Insert");
pub const DUPLICATE: CommandId = CommandId::new("snippets::Duplicate");
pub const DELETE: CommandId = CommandId::new("snippets::Delete");
pub const DELETE_GROUP: CommandId = CommandId::new("snippets::DeleteGroup");
pub const CANCEL_RUN: CommandId = CommandId::new("snippets::CancelRun");
