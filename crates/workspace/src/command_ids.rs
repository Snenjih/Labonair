// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Workspace-owned command ids for Spaces, tabs, panes and session persistence (ADR 0005,
//! ADR 0005). The persisted names are the identity; they are defined here, not
//! in `labonair-command-palette-core`.

use labonair_command_palette_core::CommandSubmenu;
use labonair_commands_core::CommandId;

pub const SPACE_NEW: CommandId = CommandId::new("space::New");
pub const SPACE_LIST: CommandId = CommandId::new("space::List");
pub const SPACE_SWITCH: CommandId = CommandId::new("space::Switch");
pub const SPACE_JOIN: CommandId = CommandId::new("space::Join");
pub const SPACE_RENAME: CommandId = CommandId::new("space::Rename");
pub const SPACE_CLOSE: CommandId = CommandId::new("space::Close");
pub const SPACE_REORDER: CommandId = CommandId::new("space::Reorder");
pub const TAB_CLOSE: CommandId = CommandId::new("tab::Close");
pub const TAB_LIST: CommandId = CommandId::new("tab::List");
pub const TAB_CLOSE_OTHERS: CommandId = CommandId::new("tab::CloseOthers");
pub const TAB_CLOSE_LEFT: CommandId = CommandId::new("tab::CloseLeft");
pub const TAB_CLOSE_RIGHT: CommandId = CommandId::new("tab::CloseRight");
pub const TAB_CLOSE_CLEAN: CommandId = CommandId::new("tab::CloseClean");
pub const TAB_CLOSE_ALL: CommandId = CommandId::new("tab::CloseAll");
pub const TAB_CLOSE_KIND: CommandId = CommandId::new("tab::CloseKind");
pub const PANE_CLOSE: CommandId = CommandId::new("pane::Close");
pub const PANE_LIST: CommandId = CommandId::new("pane::List");
pub const PANE_GET: CommandId = CommandId::new("pane::Get");
pub const PANE_CAPTURE: CommandId = CommandId::new("pane::Capture");
pub const PANE_CLOSE_OTHERS: CommandId = CommandId::new("pane::CloseOthers");
pub const SESSION_SAVE_NOW: CommandId = CommandId::new("session::SaveNow");
pub const TOGGLE_SESSION_RESTORE: CommandId = CommandId::new("workspace::ToggleSessionRestore");

pub const OPEN_PROJECT: CommandId = CommandId::new("workspace::OpenProject");
pub const NEW_PROJECT_SPACE: CommandId = CommandId::new("workspace::NewProjectSpace");
pub const OPEN_RECENT_PROJECT: CommandId = CommandId::new("workspace::OpenRecentProject");
pub const SET_DOCK_VISIBLE: CommandId = CommandId::new("workspace::SetDockVisible");
pub const MOVE_DOCK_PANEL: CommandId = CommandId::new("workspace::MoveDockPanel");
pub const SET_DOCK_TOGGLE_VISIBLE: CommandId = CommandId::new("workspace::SetDockToggleVisible");
pub const SEARCH_TOGGLE: CommandId = CommandId::new("search::Toggle");
pub const SIDEBAR_TOGGLE: CommandId = CommandId::new("sidebar::Toggle");
pub const GIT_VIEW_UNCOMMITTED_CHANGES: CommandId = CommandId::new("git::ViewUncommittedChanges");
pub const GIT_VIEW_UNSTAGED_CHANGES: CommandId = CommandId::new("git::ViewUnstagedChanges");
pub const GIT_VIEW_STAGED_CHANGES: CommandId = CommandId::new("git::ViewStagedChanges");
pub const EDITOR_SELECT_FOR_COMPARE: CommandId = CommandId::new("editor::SelectForCompare");
pub const EDITOR_COMPARE_WITH_SELECTED: CommandId = CommandId::new("editor::CompareWithSelected");
pub const EDITOR_DIFF_CLIPBOARD_WITH_SELECTION: CommandId =
    CommandId::new("editor::DiffClipboardWithSelection");
pub const GIT_DIFF: CommandId = CommandId::new("git::Diff");
pub const GIT_TOGGLE_DIFF_BASE: CommandId = CommandId::new("git::ToggleDiffBase");
pub const GIT_DIFF_BRANCH: CommandId = CommandId::new("git::DiffBranch");
pub const GIT_OPEN_FILE_DIFF: CommandId = CommandId::new("git::OpenFileDiff");
pub const EDITOR_GO_TO_HUNK: CommandId = CommandId::new("editor::GoToHunk");
pub const EDITOR_GO_TO_PREVIOUS_HUNK: CommandId = CommandId::new("editor::GoToPreviousHunk");
pub const GIT_TOGGLE_STAGED: CommandId = CommandId::new("git::ToggleStaged");
pub const GIT_STAGE_AND_NEXT: CommandId = CommandId::new("git::StageAndNext");
pub const GIT_UNSTAGE_AND_NEXT: CommandId = CommandId::new("git::UnstageAndNext");
pub const GIT_RESTORE_AND_NEXT: CommandId = CommandId::new("git::RestoreAndNext");
pub const GIT_COPY_SELECTION: CommandId = CommandId::new("git::CopySelection");
pub const GIT_UNDO_RESTORE: CommandId = CommandId::new("git::UndoRestore");
pub const EDITOR_TOGGLE_SPLIT_DIFF: CommandId = CommandId::new("editor::ToggleSplitDiff");
pub const SNIPPETS_OPEN_PANEL: CommandId = CommandId::new("snippets::OpenPanel");

pub const PANE_SPLIT_LEFT: CommandId = CommandId::new("pane::SplitLeft");
pub const PANE_SPLIT_RIGHT: CommandId = CommandId::new("pane::SplitRight");
pub const PANE_SPLIT_UP: CommandId = CommandId::new("pane::SplitUp");
pub const PANE_SPLIT_DOWN: CommandId = CommandId::new("pane::SplitDown");
pub const PANE_RESIZE_LEFT: CommandId = CommandId::new("pane::ResizeLeft");
pub const PANE_RESIZE_RIGHT: CommandId = CommandId::new("pane::ResizeRight");
pub const PANE_RESIZE_UP: CommandId = CommandId::new("pane::ResizeUp");
pub const PANE_RESIZE_DOWN: CommandId = CommandId::new("pane::ResizeDown");
pub const PANE_FOCUS: CommandId = CommandId::new("pane::Focus");
pub const PANE_ZOOM: CommandId = CommandId::new("pane::Zoom");
pub const PANE_TOGGLE_ZOOM: CommandId = CommandId::new("pane::ToggleZoom");
pub const PANE_FOCUS_NEXT: CommandId = CommandId::new("pane::FocusNext");
pub const PANE_FOCUS_PREV: CommandId = CommandId::new("pane::FocusPrev");
pub const PANE_FOCUS_LEFT: CommandId = CommandId::new("pane::FocusLeft");
pub const PANE_FOCUS_RIGHT: CommandId = CommandId::new("pane::FocusRight");
pub const PANE_FOCUS_UP: CommandId = CommandId::new("pane::FocusUp");
pub const PANE_FOCUS_DOWN: CommandId = CommandId::new("pane::FocusDown");
pub const PANE_MOVE_LEFT: CommandId = CommandId::new("pane::MoveLeft");
pub const PANE_MOVE_RIGHT: CommandId = CommandId::new("pane::MoveRight");
pub const PANE_MOVE_UP: CommandId = CommandId::new("pane::MoveUp");
pub const PANE_MOVE_DOWN: CommandId = CommandId::new("pane::MoveDown");
pub const PANE_MOVE_TO_NEW_TAB: CommandId = CommandId::new("pane::MoveToNewTab");
pub const PANE_RESET_SIZES: CommandId = CommandId::new("pane::ResetPaneSizes");
pub const PANE_SEND_TEXT: CommandId = CommandId::new("pane::SendText");
pub const PANE_SEND_KEY: CommandId = CommandId::new("pane::SendKey");
pub const PANE_SET_LABEL: CommandId = CommandId::new("pane::SetLabel");
pub const TAB_SELECT: CommandId = CommandId::new("tab::Select");
pub const TAB_RENAME: CommandId = CommandId::new("tab::Rename");
pub const TAB_NEW_TERMINAL: CommandId = CommandId::new("tab::NewTerminal");
pub const TAB_NEW_EDITOR: CommandId = CommandId::new("tab::NewEditor");
pub const TAB_DUPLICATE: CommandId = CommandId::new("tab::Duplicate");
pub const TAB_REOPEN: CommandId = CommandId::new("tab::Reopen");
pub const TAB_MOVE: CommandId = CommandId::new("tab::Move");
pub const TAB_PIN: CommandId = CommandId::new("tab::Pin");
pub const TAB_UNPIN: CommandId = CommandId::new("tab::Unpin");
pub const TAB_NEXT: CommandId = CommandId::new("tab::Next");
pub const TAB_PREV: CommandId = CommandId::new("tab::Prev");
pub const TAB_FOCUS: CommandId = CommandId::new("tab::Focus");
pub const TAB_SAVE: CommandId = CommandId::new("tab::Save");
pub const TAB_SELECT_1: CommandId = CommandId::new("tab::Select1");
pub const TAB_SELECT_2: CommandId = CommandId::new("tab::Select2");
pub const TAB_SELECT_3: CommandId = CommandId::new("tab::Select3");
pub const TAB_SELECT_4: CommandId = CommandId::new("tab::Select4");
pub const TAB_SELECT_5: CommandId = CommandId::new("tab::Select5");
pub const TAB_SELECT_6: CommandId = CommandId::new("tab::Select6");
pub const TAB_SELECT_7: CommandId = CommandId::new("tab::Select7");
pub const TAB_SELECT_8: CommandId = CommandId::new("tab::Select8");
pub const TAB_SELECT_9: CommandId = CommandId::new("tab::Select9");
pub const PREVIEW_IMAGE_ZOOM_IN: CommandId = CommandId::new("editor::PreviewImageZoomIn");
pub const PREVIEW_IMAGE_ZOOM_OUT: CommandId = CommandId::new("editor::PreviewImageZoomOut");
pub const PREVIEW_IMAGE_RESET_ZOOM: CommandId = CommandId::new("editor::PreviewImageResetZoom");
pub const PREVIEW_IMAGE_ZOOM_TO_ACTUAL_SIZE: CommandId =
    CommandId::new("editor::PreviewImageZoomToActualSize");
pub const PREVIEW_IMAGE_ZOOM_TO_FIT: CommandId = CommandId::new("editor::PreviewImageZoomToFit");
pub const RETURN_TO_STANDALONE: CommandId = CommandId::new("workspace::ReturnToStandalone");

/// Pages of the Spaces pickers.
pub const SPACES_SWITCH_PAGE: CommandSubmenu = CommandSubmenu::new("spaces-switch");
pub const SPACES_JOIN_PAGE: CommandSubmenu = CommandSubmenu::new("spaces-join");
