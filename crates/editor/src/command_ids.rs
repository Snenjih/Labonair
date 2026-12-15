// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Editor-owned command ids (ADR 0005). The persisted names are the identity;
//! `editor::*` ids resolve through the command registry, not core.

use labonair_commands_core::CommandId;

pub const ADD_CURSOR: CommandId = CommandId::new("editor::AddCursor");
pub const ADD_CURSOR_ABOVE: CommandId = CommandId::new("editor::AddCursorAbove");
pub const CODE_ACTION: CommandId = CommandId::new("editor::CodeAction");
pub const DELETE_LINE: CommandId = CommandId::new("editor::DeleteLine");
pub const DELETE_TO_BEGINNING_OF_LINE: CommandId =
    CommandId::new("editor::DeleteToBeginningOfLine");
pub const DELETE_TO_END_OF_LINE: CommandId = CommandId::new("editor::DeleteToEndOfLine");
pub const DELETE_TO_NEXT_SUBWORD_END: CommandId = CommandId::new("editor::DeleteToNextSubwordEnd");
pub const DELETE_TO_NEXT_WORD_END: CommandId = CommandId::new("editor::DeleteToNextWordEnd");
pub const DELETE_TO_PREVIOUS_SUBWORD_START: CommandId =
    CommandId::new("editor::DeleteToPreviousSubwordStart");
pub const DELETE_TO_PREVIOUS_WORD_START: CommandId =
    CommandId::new("editor::DeleteToPreviousWordStart");
pub const DUPLICATE_LINES: CommandId = CommandId::new("editor::DuplicateLines");
pub const DUPLICATE_SELECTION: CommandId = CommandId::new("editor::DuplicateSelection");
pub const EXPAND_EMMET_ABBREVIATION: CommandId = CommandId::new("editor::ExpandEmmetAbbreviation");
pub const EXPAND_SELECTION: CommandId = CommandId::new("editor::ExpandSelection");
pub const FOLD: CommandId = CommandId::new("editor::Fold");
pub const FOLD_ALL: CommandId = CommandId::new("editor::FoldAll");
pub const FOLD_AT_LEVEL_1: CommandId = CommandId::new("editor::FoldAtLevel1");
pub const FOLD_AT_LEVEL_2: CommandId = CommandId::new("editor::FoldAtLevel2");
pub const FOLD_AT_LEVEL_3: CommandId = CommandId::new("editor::FoldAtLevel3");
pub const FOLD_AT_LEVEL_4: CommandId = CommandId::new("editor::FoldAtLevel4");
pub const FOLD_AT_LEVEL_5: CommandId = CommandId::new("editor::FoldAtLevel5");
pub const FOLD_AT_LEVEL_6: CommandId = CommandId::new("editor::FoldAtLevel6");
pub const FOLD_AT_LEVEL_7: CommandId = CommandId::new("editor::FoldAtLevel7");
pub const FOLD_AT_LEVEL_8: CommandId = CommandId::new("editor::FoldAtLevel8");
pub const FOLD_AT_LEVEL_9: CommandId = CommandId::new("editor::FoldAtLevel9");
pub const FOLD_RECURSIVE: CommandId = CommandId::new("editor::FoldRecursive");
pub const FORMAT_DOCUMENT: CommandId = CommandId::new("editor::FormatDocument");
pub const FORMAT_SELECTION: CommandId = CommandId::new("editor::FormatSelection");
pub const GO_BACK: CommandId = CommandId::new("editor::GoBack");
pub const GO_FORWARD: CommandId = CommandId::new("editor::GoForward");
pub const GO_TO_DECLARATION: CommandId = CommandId::new("editor::GoToDeclaration");
pub const GO_TO_DEFINITION: CommandId = CommandId::new("editor::GoToDefinition");
pub const GO_TO_IMPLEMENTATION: CommandId = CommandId::new("editor::GoToImplementation");
pub const GO_TO_LINE: CommandId = CommandId::new("editor::GoToLine");
pub const GO_TO_REFERENCES: CommandId = CommandId::new("editor::GoToReferences");
pub const GO_TO_TYPE_DEFINITION: CommandId = CommandId::new("editor::GoToTypeDefinition");
pub const GO_TO_WORKSPACE_SYMBOL: CommandId = CommandId::new("editor::GoToWorkspaceSymbol");
pub const INDENT: CommandId = CommandId::new("editor::Indent");
pub const JOIN_LINES: CommandId = CommandId::new("editor::JoinLines");
pub const KILL_RING_CUT: CommandId = CommandId::new("editor::KillRingCut");
pub const KILL_RING_YANK: CommandId = CommandId::new("editor::KillRingYank");
pub const MOVE_LINES: CommandId = CommandId::new("editor::MoveLines");
pub const MOVE_LINES_UP: CommandId = CommandId::new("editor::MoveLinesUp");
pub const NEXT_DIAGNOSTIC: CommandId = CommandId::new("editor::NextDiagnostic");
pub const NEXT_GIT_CHANGE: CommandId = CommandId::new("editor::NextGitChange");
pub const NEXT_SNIPPET_TABSTOP: CommandId = CommandId::new("editor::NextSnippetTabstop");
pub const OPEN_FILE: CommandId = CommandId::new("editor::OpenFile");
pub const OPEN_PROJECT_DIFF: CommandId = CommandId::new("editor::OpenProjectDiff");
pub const ORGANIZE_IMPORTS: CommandId = CommandId::new("editor::OrganizeImports");
pub const OUTDENT: CommandId = CommandId::new("editor::Outdent");
pub const PEEK_DEFINITION: CommandId = CommandId::new("editor::PeekDefinition");
pub const PREVIOUS_DIAGNOSTIC: CommandId = CommandId::new("editor::PreviousDiagnostic");
pub const PREVIOUS_GIT_CHANGE: CommandId = CommandId::new("editor::PreviousGitChange");
pub const PREVIOUS_SNIPPET_TABSTOP: CommandId = CommandId::new("editor::PreviousSnippetTabstop");
pub const REDO_SELECTION: CommandId = CommandId::new("editor::RedoSelection");
pub const RENAME_SYMBOL: CommandId = CommandId::new("editor::RenameSymbol");
pub const RESTART_LANGUAGE_SERVER: CommandId = CommandId::new("editor::RestartLanguageServer");
pub const REWRAP: CommandId = CommandId::new("editor::Rewrap");
pub const SELECT_ALL: CommandId = CommandId::new("editor::SelectAll");
pub const SELECT_ALL_OCCURRENCES: CommandId = CommandId::new("editor::SelectAllOccurrences");
pub const SELECT_LINE: CommandId = CommandId::new("editor::SelectLine");
pub const SELECT_NEXT_OCCURRENCE: CommandId = CommandId::new("editor::SelectNextOccurrence");
pub const SELECT_PREVIOUS_OCCURRENCE: CommandId =
    CommandId::new("editor::SelectPreviousOccurrence");
pub const SET_ENCODING: CommandId = CommandId::new("editor::SetEncoding");
pub const SET_EOL: CommandId = CommandId::new("editor::SetEol");
pub const SET_LANGUAGE: CommandId = CommandId::new("editor::SetLanguage");
pub const SHOW_CHARACTER_PALETTE: CommandId = CommandId::new("editor::ShowCharacterPalette");
pub const SHOW_DIAGNOSTICS: CommandId = CommandId::new("editor::ShowDiagnostics");
pub const SHOW_INCOMING_CALLS: CommandId = CommandId::new("editor::ShowIncomingCalls");
pub const SHRINK_SELECTION: CommandId = CommandId::new("editor::ShrinkSelection");
pub const STOP_LANGUAGE_SERVER: CommandId = CommandId::new("editor::StopLanguageServer");
pub const TOGGLE_BREADCRUMB: CommandId = CommandId::new("editor::ToggleBreadcrumb");
pub const TOGGLE_CALL_HIERARCHY_DIRECTION: CommandId =
    CommandId::new("editor::ToggleCallHierarchyDirection");
pub const TOGGLE_COMMENT: CommandId = CommandId::new("editor::ToggleComment");
pub const TOGGLE_INLAY_HINTS: CommandId = CommandId::new("editor::ToggleInlayHints");
pub const TOGGLE_PREVIEW: CommandId = CommandId::new("editor::TogglePreview");
pub const TOGGLE_READ_ONLY: CommandId = CommandId::new("editor::ToggleReadOnly");
pub const TOGGLE_SEARCH_SELECTION: CommandId = CommandId::new("search::ToggleSelection");
pub const TRANSPOSE: CommandId = CommandId::new("editor::Transpose");
pub const TRIGGER_COMPLETION: CommandId = CommandId::new("editor::TriggerCompletion");
pub const UNDO_SELECTION: CommandId = CommandId::new("editor::UndoSelection");
pub const UNFOLD_ALL: CommandId = CommandId::new("editor::UnfoldAll");
pub const UNFOLD_LINES: CommandId = CommandId::new("editor::UnfoldLines");
pub const UNFOLD_RECURSIVE: CommandId = CommandId::new("editor::UnfoldRecursive");
