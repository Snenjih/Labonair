// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Terminal-owned command ids (ADR 0005).

use labonair_commands_core::CommandId;

pub const KILL_SESSION: CommandId = CommandId::new("terminal::KillSession");
pub const CLEAR: CommandId = CommandId::new("terminal::Clear");
pub const RESET: CommandId = CommandId::new("terminal::Reset");
pub const COPY: CommandId = CommandId::new("terminal::Copy");
pub const PASTE: CommandId = CommandId::new("terminal::Paste");
pub const PASTE_TEXT: CommandId = CommandId::new("terminal::PasteText");
pub const SCROLL_TO_TOP: CommandId = CommandId::new("terminal::ScrollToTop");
pub const SCROLL_TO_BOTTOM: CommandId = CommandId::new("terminal::ScrollToBottom");
pub const SCROLL_PAGE_UP: CommandId = CommandId::new("terminal::ScrollPageUp");
pub const SCROLL_PAGE_DOWN: CommandId = CommandId::new("terminal::ScrollPageDown");
pub const SCROLL_LINE_UP: CommandId = CommandId::new("terminal::ScrollLineUp");
pub const SCROLL_LINE_DOWN: CommandId = CommandId::new("terminal::ScrollLineDown");
pub const SHOW_CHARACTER_PALETTE: CommandId = CommandId::new("terminal::ShowCharacterPalette");
pub const RENAME: CommandId = CommandId::new("terminal::Rename");
pub const RESTART_SHELL: CommandId = CommandId::new("terminal::RestartShell");
pub const TAKE_RESIZE_CONTROL: CommandId = CommandId::new("terminal::TakeResizeControl");
pub const RECONNECT_TO_HOST: CommandId = CommandId::new("terminal::ReconnectToHost");
pub const START_HOST_NEW_SHELL: CommandId = CommandId::new("terminal::StartHostNewShell");
pub const START_HOST: CommandId = CommandId::new("terminal::StartHost");
pub const SHOW_HOST_STATUS: CommandId = CommandId::new("terminal::ShowHostStatus");
pub const SHOW_HOST_LOG: CommandId = CommandId::new("terminal::ShowHostLog");
pub const REMOVE_EXITED_BACKGROUND_SESSIONS: CommandId =
    CommandId::new("terminal::RemoveExitedBackgroundSessions");
pub const RESTART_BACKGROUND_HOST: CommandId = CommandId::new("terminal::RestartBackgroundHost");
pub const QUIT_AND_STOP_ALL_SESSIONS: CommandId =
    CommandId::new("terminal::QuitAndStopAllSessions");
pub const OPEN_BACKGROUND_SESSION: CommandId = CommandId::new("terminal::OpenBackgroundSession");
pub const KILL_BACKGROUND_SESSION: CommandId = CommandId::new("terminal::KillBackgroundSession");
pub const LIST_RESUME_REPORTS: CommandId = CommandId::new("terminal::ListResumeReports");
pub const CLEAR_RESUME_REPORT: CommandId = CommandId::new("terminal::ClearResumeReport");
