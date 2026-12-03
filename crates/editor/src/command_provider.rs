// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Editor-owned command metadata.

use crate::command_ids;
use crate::editing::{DeleteTarget, EditIntent};
use crate::language::Language;
use crate::language_services::{Diagnostic, DiagnosticSeverity};
use crate::symbols::DocumentSymbol;
use labonair_command_palette_core::{
    ArgKind, ArgSpec, CommandContext, CommandDescriptor, CommandIcon, CommandId, CommandProvider,
    CommandSubmenu, PaletteAction, SubmenuAction, SubmenuDescriptor, SubmenuItem, SubmenuSnapshot,
};

/// Palette action owner name of the editor capability.
pub const PALETTE_OWNER: &str = "editor";

/// Row actions of the editor pages. The workspace executes them (it owns the
/// tabs); this crate owns the vocabulary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditorPaletteAction {
    /// Switch the active editor's language mode (`Language::id`, or
    /// [`LANGUAGE_AUTO_DETECT`]).
    SetLanguage(String),
    /// Activate an editor tab and jump to a 0-based line.
    GoToLine { tab_id: u64, line: usize },
}

impl EditorPaletteAction {
    pub fn into_submenu(self) -> SubmenuAction {
        SubmenuAction::Owner(match self {
            Self::SetLanguage(id) => PaletteAction::new(PALETTE_OWNER, "set-language").with_arg(id),
            Self::GoToLine { tab_id, line } => PaletteAction::new(PALETTE_OWNER, "go-to-line")
                .with_args([tab_id.to_string(), line.to_string()]),
        })
    }

    pub fn decode(action: &PaletteAction) -> Option<Self> {
        if action.owner() != PALETTE_OWNER {
            return None;
        }
        match action.kind() {
            "set-language" => Some(Self::SetLanguage(action.arg(0)?.to_string())),
            "go-to-line" => Some(Self::GoToLine {
                tab_id: action.arg(0)?.parse().ok()?,
                line: action.arg(1)?.parse().ok()?,
            }),
            _ => None,
        }
    }
}

/// Editor actions that require the language-service boundary rather than a
/// direct text transaction. The GPUI adapter supplies the current position or
/// selection and keeps protocol state inside the Editor owner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditorLanguageCommand {
    TriggerCompletion,
    GoToDefinition,
    GoToDeclaration,
    GoToReferences,
    ShowIncomingCalls,
    ToggleCallHierarchyDirection,
    GoToImplementation,
    GoToTypeDefinition,
    PeekDefinition,
    Rename,
    CodeAction,
    FormatDocument,
    FormatSelection,
    OrganizeImports,
    RestartLanguageServer,
    StopLanguageServer,
    ShowDiagnostics,
    NextDiagnostic,
    PreviousDiagnostic,
}

/// Commands for the editor's revision-bound Git projection. Git execution is
/// still delegated to the injected Workspace bridge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GitEditorCommand {
    NextChange,
    PreviousChange,
    OpenProjectDiff,
}

/// Editor UI actions that change a local navigation surface rather than
/// document content or a language-service request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditorUiCommand {
    GoToLineColumn,
    GoToWorkspaceSymbol,
    ExpandEmmetAbbreviation,
    GoBack,
    GoForward,
    ToggleSearchSelection,
    ToggleReadOnly,
    NextSnippetTabstop,
    PreviousSnippetTabstop,
    TogglePreview,
    ToggleBreadcrumb,
    ToggleInlayHints,
    Rewrap,
    KillRingCut,
    KillRingYank,
    ShowCharacterPalette,
    Fold,
    FoldAll,
    FoldAtLevel(u8),
    FoldRecursive,
    UnfoldAll,
    UnfoldLines,
    UnfoldRecursive,
}

/// Typed route selected by the Editor owner for an executable command ID.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditorCommandRoute {
    Edit(EditIntent),
    Language(EditorLanguageCommand),
    Git(GitEditorCommand),
    Ui(EditorUiCommand),
}

/// A symbol picker row collected from an open editor buffer in the active
/// workspace. Workspace supplies the tab identity and display label; symbol
/// extraction and row presentation remain owned by Editor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditorSymbolPickerRow {
    pub tab_id: u64,
    pub file_label: String,
    pub symbol: DocumentSymbol,
}

/// One diagnostic result from an open editor buffer in the active workspace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditorDiagnosticPickerRow {
    pub tab_id: u64,
    pub file_label: String,
    pub diagnostic: Diagnostic,
}

/// The language-server half of the language picker: a locally attached server
/// whose lifecycle the user can control.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LanguageServerPickerRow {
    pub name: String,
    /// Display label of the runtime status ("Running", "Crashed", …).
    pub status: String,
    /// Starting or running — i.e. there is something to stop.
    pub active: bool,
}

/// State of the active editor's language, projected for the palette's
/// language page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditorLanguagePicker {
    pub current: Language,
    /// The language detected from the file path (target of "Auto Detect").
    pub detected: Language,
    pub server: Option<LanguageServerPickerRow>,
}

/// Wire value of [`EditorPaletteAction::SetLanguage`] that resets the mode to
/// the path-detected language.
pub const LANGUAGE_AUTO_DETECT: &str = "auto";

/// Build the editor-owned language page: language-server controls first, then
/// the language mode (syntax grammar) choices. `None` (no active editor)
/// yields an empty page.
pub fn language_submenu(picker: Option<EditorLanguagePicker>) -> SubmenuSnapshot {
    let mut items = Vec::new();
    if let Some(picker) = picker {
        if let Some(server) = &picker.server {
            let restart = if server.active { "Restart" } else { "Start" };
            items.push(
                SubmenuItem::new(
                    "server-restart",
                    format!("{restart} Language Server"),
                    SubmenuAction::RunCommand(command_ids::RESTART_LANGUAGE_SERVER),
                )
                .with_subtitle(format!("{} \u{b7} {}", server.name, server.status))
                .with_section("Language Server")
                .with_icon(CommandIcon::Server),
            );
            if server.active {
                items.push(
                    SubmenuItem::new(
                        "server-stop",
                        "Stop Language Server",
                        SubmenuAction::RunCommand(command_ids::STOP_LANGUAGE_SERVER),
                    )
                    .with_subtitle(server.name.clone())
                    .with_section("Language Server")
                    .with_icon(CommandIcon::Server),
                );
            }
        }
        items.push(
            SubmenuItem::new(
                LANGUAGE_AUTO_DETECT,
                "Auto Detect",
                EditorPaletteAction::SetLanguage(LANGUAGE_AUTO_DETECT.to_string()).into_submenu(),
            )
            .with_subtitle(picker.detected.label()),
        );
        items.extend(Language::ALL.into_iter().map(|language| {
            SubmenuItem::new(
                language.id(),
                language.label(),
                EditorPaletteAction::SetLanguage(language.id().to_string()).into_submenu(),
            )
            .with_subtitle_opt((language != Language::PlainText).then(|| {
                if language.has_grammar() {
                    "Syntax highlighting"
                } else {
                    "No highlighting"
                }
                .to_string()
            }))
            .active(language == picker.current)
        }));
    }
    SubmenuSnapshot {
        descriptor: SubmenuDescriptor::new(
            "language",
            "Language Mode",
            CommandSubmenu::EditorLanguage,
        )
        .with_icon(CommandIcon::FileCode)
        .with_placeholder("Search languages\u{2026}")
        .with_empty_hint("Open a file to change its language"),
        items,
    }
}

/// Resolve an editor-owned command ID without making Workspace understand
/// editor behavior.
pub fn route_for_command(id: CommandId) -> Option<EditorCommandRoute> {
    let route = match id {
        command_ids::ADD_CURSOR => EditorCommandRoute::Edit(EditIntent::AddCursorBelow),
        command_ids::ADD_CURSOR_ABOVE => EditorCommandRoute::Edit(EditIntent::AddCursorAbove),
        command_ids::SELECT_NEXT_OCCURRENCE => {
            EditorCommandRoute::Edit(EditIntent::SelectNextOccurrence)
        }
        command_ids::SELECT_PREVIOUS_OCCURRENCE => {
            EditorCommandRoute::Edit(EditIntent::SelectPreviousOccurrence)
        }
        command_ids::SELECT_ALL_OCCURRENCES => {
            EditorCommandRoute::Edit(EditIntent::SelectAllOccurrences)
        }
        command_ids::SELECT_LINE => EditorCommandRoute::Edit(EditIntent::SelectLine),
        command_ids::SELECT_ALL => EditorCommandRoute::Edit(EditIntent::SelectAll),
        command_ids::DUPLICATE_SELECTION => {
            EditorCommandRoute::Edit(EditIntent::DuplicateSelection)
        }
        command_ids::UNDO_SELECTION => EditorCommandRoute::Edit(EditIntent::UndoSelection),
        command_ids::REDO_SELECTION => EditorCommandRoute::Edit(EditIntent::RedoSelection),
        command_ids::NEXT_SNIPPET_TABSTOP => {
            EditorCommandRoute::Ui(EditorUiCommand::NextSnippetTabstop)
        }
        command_ids::PREVIOUS_SNIPPET_TABSTOP => {
            EditorCommandRoute::Ui(EditorUiCommand::PreviousSnippetTabstop)
        }
        command_ids::GO_TO_LINE_COLUMN => EditorCommandRoute::Ui(EditorUiCommand::GoToLineColumn),
        command_ids::GO_TO_WORKSPACE_SYMBOL => {
            EditorCommandRoute::Ui(EditorUiCommand::GoToWorkspaceSymbol)
        }
        command_ids::EXPAND_EMMET_ABBREVIATION => {
            EditorCommandRoute::Ui(EditorUiCommand::ExpandEmmetAbbreviation)
        }
        command_ids::GO_BACK => EditorCommandRoute::Ui(EditorUiCommand::GoBack),
        command_ids::GO_FORWARD => EditorCommandRoute::Ui(EditorUiCommand::GoForward),
        CommandId::SearchToggleSelection => {
            EditorCommandRoute::Ui(EditorUiCommand::ToggleSearchSelection)
        }
        command_ids::TOGGLE_READ_ONLY => EditorCommandRoute::Ui(EditorUiCommand::ToggleReadOnly),
        command_ids::TOGGLE_PREVIEW => EditorCommandRoute::Ui(EditorUiCommand::TogglePreview),
        command_ids::TOGGLE_BREADCRUMB => EditorCommandRoute::Ui(EditorUiCommand::ToggleBreadcrumb),
        command_ids::TOGGLE_INLAY_HINTS => {
            EditorCommandRoute::Ui(EditorUiCommand::ToggleInlayHints)
        }
        command_ids::DELETE_LINE => EditorCommandRoute::Edit(EditIntent::DeleteLine),
        command_ids::JOIN_LINES => EditorCommandRoute::Edit(EditIntent::JoinLines),
        command_ids::REWRAP => EditorCommandRoute::Ui(EditorUiCommand::Rewrap),
        command_ids::DELETE_TO_BEGINNING_OF_LINE => {
            EditorCommandRoute::Edit(EditIntent::DeleteTo(DeleteTarget::LineStart))
        }
        command_ids::DELETE_TO_END_OF_LINE => {
            EditorCommandRoute::Edit(EditIntent::DeleteTo(DeleteTarget::LineEnd))
        }
        command_ids::DELETE_TO_NEXT_WORD_END => {
            EditorCommandRoute::Edit(EditIntent::DeleteTo(DeleteTarget::NextWordEnd))
        }
        command_ids::DELETE_TO_PREVIOUS_WORD_START => {
            EditorCommandRoute::Edit(EditIntent::DeleteTo(DeleteTarget::PreviousWordStart))
        }
        command_ids::DELETE_TO_NEXT_SUBWORD_END => {
            EditorCommandRoute::Edit(EditIntent::DeleteTo(DeleteTarget::NextSubwordEnd))
        }
        command_ids::DELETE_TO_PREVIOUS_SUBWORD_START => {
            EditorCommandRoute::Edit(EditIntent::DeleteTo(DeleteTarget::PreviousSubwordStart))
        }
        command_ids::KILL_RING_CUT => EditorCommandRoute::Ui(EditorUiCommand::KillRingCut),
        command_ids::KILL_RING_YANK => EditorCommandRoute::Ui(EditorUiCommand::KillRingYank),
        command_ids::SHOW_CHARACTER_PALETTE => {
            EditorCommandRoute::Ui(EditorUiCommand::ShowCharacterPalette)
        }
        command_ids::FOLD => EditorCommandRoute::Ui(EditorUiCommand::Fold),
        command_ids::FOLD_ALL => EditorCommandRoute::Ui(EditorUiCommand::FoldAll),
        command_ids::FOLD_AT_LEVEL_1 => EditorCommandRoute::Ui(EditorUiCommand::FoldAtLevel(1)),
        command_ids::FOLD_AT_LEVEL_2 => EditorCommandRoute::Ui(EditorUiCommand::FoldAtLevel(2)),
        command_ids::FOLD_AT_LEVEL_3 => EditorCommandRoute::Ui(EditorUiCommand::FoldAtLevel(3)),
        command_ids::FOLD_AT_LEVEL_4 => EditorCommandRoute::Ui(EditorUiCommand::FoldAtLevel(4)),
        command_ids::FOLD_AT_LEVEL_5 => EditorCommandRoute::Ui(EditorUiCommand::FoldAtLevel(5)),
        command_ids::FOLD_AT_LEVEL_6 => EditorCommandRoute::Ui(EditorUiCommand::FoldAtLevel(6)),
        command_ids::FOLD_AT_LEVEL_7 => EditorCommandRoute::Ui(EditorUiCommand::FoldAtLevel(7)),
        command_ids::FOLD_AT_LEVEL_8 => EditorCommandRoute::Ui(EditorUiCommand::FoldAtLevel(8)),
        command_ids::FOLD_AT_LEVEL_9 => EditorCommandRoute::Ui(EditorUiCommand::FoldAtLevel(9)),
        command_ids::FOLD_RECURSIVE => EditorCommandRoute::Ui(EditorUiCommand::FoldRecursive),
        command_ids::UNFOLD_ALL => EditorCommandRoute::Ui(EditorUiCommand::UnfoldAll),
        command_ids::UNFOLD_LINES => EditorCommandRoute::Ui(EditorUiCommand::UnfoldLines),
        command_ids::UNFOLD_RECURSIVE => EditorCommandRoute::Ui(EditorUiCommand::UnfoldRecursive),
        command_ids::EXPAND_SELECTION => EditorCommandRoute::Edit(EditIntent::ExpandSelection),
        command_ids::SHRINK_SELECTION => EditorCommandRoute::Edit(EditIntent::ShrinkSelection),
        command_ids::DUPLICATE_LINES => EditorCommandRoute::Edit(EditIntent::DuplicateLines),
        command_ids::MOVE_LINES => EditorCommandRoute::Edit(EditIntent::MoveLines { down: true }),
        command_ids::MOVE_LINES_UP => {
            EditorCommandRoute::Edit(EditIntent::MoveLines { down: false })
        }
        command_ids::INDENT => EditorCommandRoute::Edit(EditIntent::Indent { unit: "  ".into() }),
        command_ids::OUTDENT => EditorCommandRoute::Edit(EditIntent::Outdent { unit: "  ".into() }),
        command_ids::TOGGLE_COMMENT => EditorCommandRoute::Edit(EditIntent::ToggleComment),
        command_ids::TRANSPOSE => EditorCommandRoute::Edit(EditIntent::Transpose),
        command_ids::TRIGGER_COMPLETION => {
            EditorCommandRoute::Language(EditorLanguageCommand::TriggerCompletion)
        }
        command_ids::GO_TO_DEFINITION => {
            EditorCommandRoute::Language(EditorLanguageCommand::GoToDefinition)
        }
        command_ids::GO_TO_DECLARATION => {
            EditorCommandRoute::Language(EditorLanguageCommand::GoToDeclaration)
        }
        command_ids::GO_TO_REFERENCES => {
            EditorCommandRoute::Language(EditorLanguageCommand::GoToReferences)
        }
        command_ids::SHOW_INCOMING_CALLS => {
            EditorCommandRoute::Language(EditorLanguageCommand::ShowIncomingCalls)
        }
        command_ids::TOGGLE_CALL_HIERARCHY_DIRECTION => {
            EditorCommandRoute::Language(EditorLanguageCommand::ToggleCallHierarchyDirection)
        }
        command_ids::GO_TO_IMPLEMENTATION => {
            EditorCommandRoute::Language(EditorLanguageCommand::GoToImplementation)
        }
        command_ids::GO_TO_TYPE_DEFINITION => {
            EditorCommandRoute::Language(EditorLanguageCommand::GoToTypeDefinition)
        }
        command_ids::PEEK_DEFINITION => {
            EditorCommandRoute::Language(EditorLanguageCommand::PeekDefinition)
        }
        command_ids::RENAME_SYMBOL => EditorCommandRoute::Language(EditorLanguageCommand::Rename),
        command_ids::CODE_ACTION => EditorCommandRoute::Language(EditorLanguageCommand::CodeAction),
        command_ids::FORMAT_DOCUMENT => {
            EditorCommandRoute::Language(EditorLanguageCommand::FormatDocument)
        }
        command_ids::FORMAT_SELECTION => {
            EditorCommandRoute::Language(EditorLanguageCommand::FormatSelection)
        }
        command_ids::ORGANIZE_IMPORTS => {
            EditorCommandRoute::Language(EditorLanguageCommand::OrganizeImports)
        }
        command_ids::RESTART_LANGUAGE_SERVER => {
            EditorCommandRoute::Language(EditorLanguageCommand::RestartLanguageServer)
        }
        command_ids::STOP_LANGUAGE_SERVER => {
            EditorCommandRoute::Language(EditorLanguageCommand::StopLanguageServer)
        }
        command_ids::SHOW_DIAGNOSTICS => {
            EditorCommandRoute::Language(EditorLanguageCommand::ShowDiagnostics)
        }
        command_ids::NEXT_DIAGNOSTIC => {
            EditorCommandRoute::Language(EditorLanguageCommand::NextDiagnostic)
        }
        command_ids::PREVIOUS_DIAGNOSTIC => {
            EditorCommandRoute::Language(EditorLanguageCommand::PreviousDiagnostic)
        }
        command_ids::NEXT_GIT_CHANGE => EditorCommandRoute::Git(GitEditorCommand::NextChange),
        command_ids::PREVIOUS_GIT_CHANGE => {
            EditorCommandRoute::Git(GitEditorCommand::PreviousChange)
        }
        command_ids::OPEN_PROJECT_DIFF => {
            EditorCommandRoute::Git(GitEditorCommand::OpenProjectDiff)
        }
        _ => return None,
    };
    Some(route)
}

#[derive(Clone, Copy, Debug, Default)]
pub struct EditorCommandProvider;

/// Editor command IDs that have an executable handler at the Workspace
/// composition boundary. Keeping this list next to the owner metadata avoids
/// a second, drifting command inventory in the shell.
pub const EXECUTABLE_EDITOR_COMMAND_IDS: &[CommandId] = &[
    command_ids::ADD_CURSOR,
    command_ids::ADD_CURSOR_ABOVE,
    command_ids::SELECT_NEXT_OCCURRENCE,
    command_ids::SELECT_PREVIOUS_OCCURRENCE,
    command_ids::SELECT_ALL_OCCURRENCES,
    command_ids::SELECT_LINE,
    command_ids::SELECT_ALL,
    command_ids::UNDO_SELECTION,
    command_ids::REDO_SELECTION,
    command_ids::NEXT_SNIPPET_TABSTOP,
    command_ids::PREVIOUS_SNIPPET_TABSTOP,
    command_ids::GO_TO_LINE_COLUMN,
    command_ids::GO_TO_WORKSPACE_SYMBOL,
    command_ids::EXPAND_EMMET_ABBREVIATION,
    command_ids::GO_BACK,
    command_ids::GO_FORWARD,
    CommandId::SearchToggleSelection,
    command_ids::TOGGLE_READ_ONLY,
    command_ids::TOGGLE_PREVIEW,
    command_ids::TOGGLE_BREADCRUMB,
    command_ids::TOGGLE_INLAY_HINTS,
    command_ids::DELETE_LINE,
    command_ids::JOIN_LINES,
    command_ids::REWRAP,
    command_ids::DELETE_TO_BEGINNING_OF_LINE,
    command_ids::DELETE_TO_END_OF_LINE,
    command_ids::DELETE_TO_NEXT_WORD_END,
    command_ids::DELETE_TO_PREVIOUS_WORD_START,
    command_ids::DELETE_TO_NEXT_SUBWORD_END,
    command_ids::DELETE_TO_PREVIOUS_SUBWORD_START,
    command_ids::KILL_RING_CUT,
    command_ids::KILL_RING_YANK,
    command_ids::SHOW_CHARACTER_PALETTE,
    command_ids::FOLD,
    command_ids::FOLD_ALL,
    command_ids::FOLD_AT_LEVEL_1,
    command_ids::FOLD_AT_LEVEL_2,
    command_ids::FOLD_AT_LEVEL_3,
    command_ids::FOLD_AT_LEVEL_4,
    command_ids::FOLD_AT_LEVEL_5,
    command_ids::FOLD_AT_LEVEL_6,
    command_ids::FOLD_AT_LEVEL_7,
    command_ids::FOLD_AT_LEVEL_8,
    command_ids::FOLD_AT_LEVEL_9,
    command_ids::FOLD_RECURSIVE,
    command_ids::UNFOLD_ALL,
    command_ids::UNFOLD_LINES,
    command_ids::UNFOLD_RECURSIVE,
    command_ids::EXPAND_SELECTION,
    command_ids::SHRINK_SELECTION,
    command_ids::DUPLICATE_LINES,
    command_ids::DUPLICATE_SELECTION,
    command_ids::MOVE_LINES,
    command_ids::MOVE_LINES_UP,
    command_ids::INDENT,
    command_ids::OUTDENT,
    command_ids::TOGGLE_COMMENT,
    command_ids::TRANSPOSE,
    command_ids::TRIGGER_COMPLETION,
    command_ids::GO_TO_DEFINITION,
    command_ids::GO_TO_DECLARATION,
    command_ids::GO_TO_REFERENCES,
    command_ids::SHOW_INCOMING_CALLS,
    command_ids::TOGGLE_CALL_HIERARCHY_DIRECTION,
    command_ids::GO_TO_IMPLEMENTATION,
    command_ids::GO_TO_TYPE_DEFINITION,
    command_ids::PEEK_DEFINITION,
    command_ids::RENAME_SYMBOL,
    command_ids::CODE_ACTION,
    command_ids::FORMAT_DOCUMENT,
    command_ids::FORMAT_SELECTION,
    command_ids::ORGANIZE_IMPORTS,
    command_ids::RESTART_LANGUAGE_SERVER,
    command_ids::STOP_LANGUAGE_SERVER,
    command_ids::SHOW_DIAGNOSTICS,
    command_ids::NEXT_DIAGNOSTIC,
    command_ids::PREVIOUS_DIAGNOSTIC,
    command_ids::NEXT_GIT_CHANGE,
    command_ids::PREVIOUS_GIT_CHANGE,
    command_ids::OPEN_PROJECT_DIFF,
];

pub fn outline_submenu(rows: impl IntoIterator<Item = EditorSymbolPickerRow>) -> SubmenuSnapshot {
    SubmenuSnapshot {
        descriptor: SubmenuDescriptor::new("outline", "Symbols", CommandSubmenu::Outline)
            .with_icon(CommandIcon::FileCode)
            .with_empty_hint("No symbols found"),
        items: rows
            .into_iter()
            .enumerate()
            .map(|(index, row)| {
                SubmenuItem::new(
                    format!("{}:{index}", row.tab_id),
                    row.symbol.name,
                    EditorPaletteAction::GoToLine {
                        tab_id: row.tab_id,
                        line: row.symbol.line,
                    }
                    .into_submenu(),
                )
                .with_subtitle(format!(
                    "{}  ·  {}  ·  line {}",
                    row.file_label,
                    row.symbol.kind.label(),
                    row.symbol.line + 1
                ))
            })
            .collect(),
    }
}

/// Build the editor-owned searchable diagnostics page from current buffer
/// snapshots. Workspace contributes rows; the picker only renders and routes.
pub fn diagnostics_submenu(
    rows: impl IntoIterator<Item = EditorDiagnosticPickerRow>,
) -> SubmenuSnapshot {
    SubmenuSnapshot {
        descriptor: SubmenuDescriptor::new(
            "diagnostics",
            "Diagnostics",
            CommandSubmenu::Diagnostics,
        )
        .with_icon(CommandIcon::FileCode)
        .with_empty_hint("No diagnostics"),
        items: rows
            .into_iter()
            .enumerate()
            .map(|(index, row)| {
                let line = row.diagnostic.range.start.line;
                let severity = match row.diagnostic.severity {
                    DiagnosticSeverity::Error => "error",
                    DiagnosticSeverity::Warning => "warning",
                    DiagnosticSeverity::Information => "information",
                    DiagnosticSeverity::Hint => "hint",
                };
                SubmenuItem::new(
                    format!("{}:{index}", row.tab_id),
                    row.diagnostic.message,
                    EditorPaletteAction::GoToLine {
                        tab_id: row.tab_id,
                        line,
                    }
                    .into_submenu(),
                )
                .with_subtitle(format!(
                    "{}  ·  {}  ·  line {}",
                    row.file_label,
                    severity,
                    line + 1
                ))
            })
            .collect(),
    }
}

impl CommandProvider for EditorCommandProvider {
    fn commands(&self) -> Vec<CommandDescriptor> {
        vec![
            CommandDescriptor::new(CommandId::OpenFile, "Open File…", "Editor")
                .with_arg(ArgSpec::optional(
                    "path",
                    ArgKind::String,
                    "Absolute file path; absent opens the file finder",
                ))
                .with_search_terms(&["browse files", "file picker", "find file"])
                .with_default_binding("cmd-shift-o", None)
                .with_icon(CommandIcon::File),
            CommandDescriptor::new(CommandId::Find, "Find in Current Pane", "Search")
                .with_search_terms(&["search text", "find text", "search in file"])
                .with_default_binding("cmd-f", None)
                .with_icon(CommandIcon::Search),
            CommandDescriptor::new(
                CommandId::SearchToggleSelection,
                "Toggle Search Selection",
                "Search",
            )
            .with_contexts(&[CommandContext::Editor])
            .with_default_binding("cmd-alt-l", Some(CommandContext::Editor)),
            CommandDescriptor::new(command_ids::TOGGLE_READ_ONLY, "Toggle Read Only", "Editor")
                .with_contexts(&[CommandContext::Editor]),
            CommandDescriptor::new(
                command_ids::TOGGLE_PREVIEW,
                "Toggle Source / Preview",
                "Editor",
            )
            .with_contexts(&[CommandContext::Editor])
            .with_aliases(&["preview", "markdown", "svg", "image"])
            .with_search_terms(&["render preview", "document preview"])
            .with_default_binding("cmd-shift-v", Some(CommandContext::Editor)),
            CommandDescriptor::new(
                command_ids::CHANGE_LANGUAGE,
                "Change Language Mode…",
                "Editor",
            )
            .with_contexts(&[CommandContext::Editor])
            .with_aliases(&["syntax", "highlighting", "language server", "lsp"])
            .with_icon(CommandIcon::FileCode)
            .with_submenu(CommandSubmenu::EditorLanguage),
            CommandDescriptor::new(CommandId::GoToSymbol, "Go to Symbol…", "Editor")
                .with_contexts(&[CommandContext::Editor])
                .with_search_terms(&["symbol search", "function", "method", "outline"])
                .with_icon(CommandIcon::FileCode)
                .with_submenu(CommandSubmenu::Outline),
            CommandDescriptor::new(command_ids::ADD_CURSOR, "Add Cursor Below", "Editor")
                .with_contexts(&[CommandContext::Editor])
                .with_default_binding("cmd-alt-down", Some(CommandContext::Editor))
                .with_default_binding("cmd-ctrl-n", Some(CommandContext::Editor)),
            CommandDescriptor::new(command_ids::ADD_CURSOR_ABOVE, "Add Cursor Above", "Editor")
                .with_contexts(&[CommandContext::Editor])
                .with_default_binding("cmd-alt-up", Some(CommandContext::Editor))
                .with_default_binding("cmd-ctrl-p", Some(CommandContext::Editor)),
            CommandDescriptor::new(
                command_ids::SELECT_NEXT_OCCURRENCE,
                "Select Next Occurrence",
                "Editor",
            )
            .with_contexts(&[CommandContext::Editor])
            .with_default_binding("cmd-d", Some(CommandContext::Editor)),
            CommandDescriptor::new(
                command_ids::SELECT_PREVIOUS_OCCURRENCE,
                "Select Previous Occurrence",
                "Editor",
            )
            .with_contexts(&[CommandContext::Editor])
            .with_default_binding("ctrl-cmd-d", Some(CommandContext::Editor)),
            CommandDescriptor::new(
                command_ids::SELECT_ALL_OCCURRENCES,
                "Select All Occurrences",
                "Editor",
            )
            .with_contexts(&[CommandContext::Editor])
            .with_default_binding("cmd-shift-l", Some(CommandContext::Editor)),
            CommandDescriptor::new(command_ids::SELECT_ALL, "Select All", "Editor")
                .with_contexts(&[CommandContext::Editor])
                .with_default_binding("cmd-a", Some(CommandContext::Editor)),
            CommandDescriptor::new(command_ids::SELECT_LINE, "Select Line", "Editor")
                .with_contexts(&[CommandContext::Editor])
                .with_default_binding("cmd-l", Some(CommandContext::Editor)),
            CommandDescriptor::new(command_ids::UNDO_SELECTION, "Undo Selection", "Editor")
                .with_contexts(&[CommandContext::Editor])
                .with_default_binding("cmd-u", Some(CommandContext::Editor)),
            CommandDescriptor::new(command_ids::REDO_SELECTION, "Redo Selection", "Editor")
                .with_contexts(&[CommandContext::Editor])
                .with_default_binding("cmd-shift-u", Some(CommandContext::Editor)),
            CommandDescriptor::new(
                command_ids::NEXT_SNIPPET_TABSTOP,
                "Next Snippet Tabstop",
                "Editor",
            )
            .with_contexts(&[CommandContext::Editor])
            .with_default_binding("tab", Some(CommandContext::EditorSnippetNext)),
            CommandDescriptor::new(
                command_ids::PREVIOUS_SNIPPET_TABSTOP,
                "Previous Snippet Tabstop",
                "Editor",
            )
            .with_contexts(&[CommandContext::Editor])
            .with_default_binding("shift-tab", Some(CommandContext::EditorSnippetPrevious)),
            CommandDescriptor::new(
                command_ids::GO_TO_LINE_COLUMN,
                "Go to Line/Column…",
                "Editor",
            )
            .with_contexts(&[CommandContext::Editor]),
            CommandDescriptor::new(
                command_ids::GO_TO_WORKSPACE_SYMBOL,
                "Go to Workspace Symbol…",
                "Editor",
            )
            .with_contexts(&[CommandContext::Editor]),
            CommandDescriptor::new(
                command_ids::EXPAND_EMMET_ABBREVIATION,
                "Expand Emmet Abbreviation…",
                "Editor",
            )
            .with_contexts(&[CommandContext::Editor]),
            CommandDescriptor::new(command_ids::GO_BACK, "Go Back", "Editor")
                .with_contexts(&[CommandContext::Editor])
                .with_default_binding("ctrl-alt-left", Some(CommandContext::Editor)),
            CommandDescriptor::new(command_ids::GO_FORWARD, "Go Forward", "Editor")
                .with_contexts(&[CommandContext::Editor])
                .with_default_binding("ctrl-alt-right", Some(CommandContext::Editor)),
            CommandDescriptor::new(
                command_ids::TOGGLE_BREADCRUMB,
                "Toggle Breadcrumbs",
                "Editor",
            )
            .with_contexts(&[CommandContext::Editor]),
            CommandDescriptor::new(
                command_ids::TOGGLE_INLAY_HINTS,
                "Toggle Inlay Hints",
                "Editor",
            )
            .with_contexts(&[CommandContext::Editor])
            .with_default_binding("ctrl-:", Some(CommandContext::Editor)),
            CommandDescriptor::new(command_ids::DELETE_LINE, "Delete Line", "Editor")
                .with_contexts(&[CommandContext::Editor])
                .with_default_binding("cmd-shift-k", Some(CommandContext::Editor)),
            CommandDescriptor::new(
                command_ids::DELETE_TO_BEGINNING_OF_LINE,
                "Delete to Beginning of Line",
                "Editor",
            )
            .with_contexts(&[CommandContext::Editor])
            .with_default_binding("cmd-backspace", Some(CommandContext::Editor)),
            CommandDescriptor::new(
                command_ids::DELETE_TO_END_OF_LINE,
                "Delete to End of Line",
                "Editor",
            )
            .with_contexts(&[CommandContext::Editor])
            .with_default_binding("cmd-delete", Some(CommandContext::Editor)),
            CommandDescriptor::new(
                command_ids::DELETE_TO_NEXT_WORD_END,
                "Delete to Next Word End",
                "Editor",
            )
            .with_contexts(&[CommandContext::Editor])
            .with_default_binding("alt-delete", Some(CommandContext::Editor)),
            CommandDescriptor::new(
                command_ids::DELETE_TO_PREVIOUS_WORD_START,
                "Delete to Previous Word Start",
                "Editor",
            )
            .with_contexts(&[CommandContext::Editor])
            .with_default_binding("alt-backspace", Some(CommandContext::Editor))
            .with_default_binding("ctrl-w", Some(CommandContext::Editor)),
            CommandDescriptor::new(
                command_ids::DELETE_TO_NEXT_SUBWORD_END,
                "Delete to Next Subword End",
                "Editor",
            )
            .with_contexts(&[CommandContext::Editor])
            .with_default_binding("ctrl-alt-delete", Some(CommandContext::Editor))
            .with_default_binding("ctrl-alt-d", Some(CommandContext::Editor)),
            CommandDescriptor::new(
                command_ids::DELETE_TO_PREVIOUS_SUBWORD_START,
                "Delete to Previous Subword Start",
                "Editor",
            )
            .with_contexts(&[CommandContext::Editor])
            .with_default_binding("ctrl-alt-backspace", Some(CommandContext::Editor))
            .with_default_binding("ctrl-alt-h", Some(CommandContext::Editor)),
            CommandDescriptor::new(command_ids::KILL_RING_CUT, "Kill Ring Cut", "Editor")
                .with_contexts(&[CommandContext::Editor])
                .with_default_binding("ctrl-k", Some(CommandContext::Editor)),
            CommandDescriptor::new(command_ids::KILL_RING_YANK, "Kill Ring Yank", "Editor")
                .with_contexts(&[CommandContext::Editor])
                .with_default_binding("ctrl-y", Some(CommandContext::Editor)),
            CommandDescriptor::new(
                command_ids::SHOW_CHARACTER_PALETTE,
                "Show Character Palette",
                "Editor",
            )
            .with_contexts(&[CommandContext::Editor])
            .with_default_binding("ctrl-cmd-space", Some(CommandContext::Editor)),
            CommandDescriptor::new(command_ids::JOIN_LINES, "Join Lines", "Editor")
                .with_contexts(&[CommandContext::Editor])
                .with_default_binding("ctrl-j", Some(CommandContext::Editor)),
            CommandDescriptor::new(command_ids::REWRAP, "Rewrap Paragraphs", "Editor")
                .with_contexts(&[CommandContext::Editor])
                .with_default_binding("cmd-k cmd-q", Some(CommandContext::Editor))
                .with_default_binding("cmd-k q", Some(CommandContext::Editor)),
            CommandDescriptor::new(command_ids::EXPAND_SELECTION, "Expand Selection", "Editor")
                .with_contexts(&[CommandContext::Editor])
                .with_default_binding("ctrl-shift-right", Some(CommandContext::Editor)),
            CommandDescriptor::new(command_ids::SHRINK_SELECTION, "Shrink Selection", "Editor")
                .with_contexts(&[CommandContext::Editor])
                .with_default_binding("ctrl-shift-left", Some(CommandContext::Editor)),
            CommandDescriptor::new(command_ids::DUPLICATE_LINES, "Duplicate Lines", "Editor")
                .with_contexts(&[CommandContext::Editor])
                .with_default_binding("cmd-shift-d", Some(CommandContext::Editor)),
            CommandDescriptor::new(
                command_ids::DUPLICATE_SELECTION,
                "Duplicate Selection",
                "Editor",
            )
            .with_contexts(&[CommandContext::Editor]),
            CommandDescriptor::new(command_ids::MOVE_LINES_UP, "Move Line Up", "Editor")
                .with_contexts(&[CommandContext::Editor])
                .with_default_binding("alt-up", Some(CommandContext::Editor)),
            CommandDescriptor::new(command_ids::MOVE_LINES, "Move Line Down", "Editor")
                .with_contexts(&[CommandContext::Editor])
                .with_default_binding("alt-down", Some(CommandContext::Editor)),
            CommandDescriptor::new(command_ids::INDENT, "Indent", "Editor")
                .with_contexts(&[CommandContext::Editor])
                .with_default_binding("cmd-]", Some(CommandContext::Editor)),
            CommandDescriptor::new(command_ids::OUTDENT, "Outdent", "Editor")
                .with_contexts(&[CommandContext::Editor])
                .with_default_binding("cmd-[", Some(CommandContext::Editor)),
            CommandDescriptor::new(command_ids::TOGGLE_COMMENT, "Toggle Comment", "Editor")
                .with_contexts(&[CommandContext::Editor])
                .with_default_binding("cmd-/", Some(CommandContext::Editor)),
            CommandDescriptor::new(command_ids::TRANSPOSE, "Transpose Characters", "Editor")
                .with_contexts(&[CommandContext::Editor]),
            CommandDescriptor::new(
                command_ids::TRIGGER_COMPLETION,
                "Trigger Completion",
                "Editor",
            )
            .with_contexts(&[CommandContext::Editor])
            .with_default_binding("ctrl-space", Some(CommandContext::Editor)),
            CommandDescriptor::new(command_ids::GO_TO_DEFINITION, "Go to Definition", "Editor")
                .with_contexts(&[CommandContext::Editor])
                .with_default_binding("f12", Some(CommandContext::Editor)),
            CommandDescriptor::new(
                command_ids::GO_TO_DECLARATION,
                "Go to Declaration",
                "Editor",
            )
            .with_contexts(&[CommandContext::Editor]),
            CommandDescriptor::new(command_ids::GO_TO_REFERENCES, "Go to References", "Editor")
                .with_contexts(&[CommandContext::Editor]),
            CommandDescriptor::new(
                command_ids::SHOW_INCOMING_CALLS,
                "Show Incoming Calls",
                "Editor",
            )
            .with_contexts(&[CommandContext::Editor])
            .with_default_binding("cmd-k cmd-h", Some(CommandContext::Editor)),
            CommandDescriptor::new(
                command_ids::TOGGLE_CALL_HIERARCHY_DIRECTION,
                "Toggle Call Hierarchy Direction",
                "Editor",
            )
            .with_contexts(&[CommandContext::Editor, CommandContext::CallHierarchyPicker])
            .with_default_binding("cmd-k cmd-h", Some(CommandContext::CallHierarchyPicker)),
            CommandDescriptor::new(
                command_ids::GO_TO_IMPLEMENTATION,
                "Go to Implementation",
                "Editor",
            )
            .with_contexts(&[CommandContext::Editor]),
            CommandDescriptor::new(
                command_ids::GO_TO_TYPE_DEFINITION,
                "Go to Type Definition",
                "Editor",
            )
            .with_contexts(&[CommandContext::Editor]),
            CommandDescriptor::new(command_ids::PEEK_DEFINITION, "Peek Definition", "Editor")
                .with_contexts(&[CommandContext::Editor]),
            CommandDescriptor::new(command_ids::RENAME_SYMBOL, "Rename Symbol", "Editor")
                .with_contexts(&[CommandContext::Editor])
                .with_default_binding("f2", Some(CommandContext::Editor)),
            CommandDescriptor::new(command_ids::CODE_ACTION, "Code Action", "Editor")
                .with_contexts(&[CommandContext::Editor])
                .with_default_binding("cmd-.", Some(CommandContext::Editor)),
            CommandDescriptor::new(command_ids::FORMAT_DOCUMENT, "Format Document", "Editor")
                .with_search_terms(&["format code", "formatter"])
                .with_contexts(&[CommandContext::Editor])
                .with_default_binding("shift-alt-f", Some(CommandContext::Editor)),
            CommandDescriptor::new(command_ids::FORMAT_SELECTION, "Format Selection", "Editor")
                .with_contexts(&[CommandContext::Editor]),
            CommandDescriptor::new(command_ids::ORGANIZE_IMPORTS, "Organize Imports", "Editor")
                .with_contexts(&[CommandContext::Editor]),
            CommandDescriptor::new(
                command_ids::RESTART_LANGUAGE_SERVER,
                "Restart Language Server",
                "Editor",
            )
            .with_contexts(&[CommandContext::Editor]),
            CommandDescriptor::new(
                command_ids::STOP_LANGUAGE_SERVER,
                "Stop Language Server",
                "Editor",
            )
            .with_contexts(&[CommandContext::Editor]),
            CommandDescriptor::new(command_ids::SHOW_DIAGNOSTICS, "Show Diagnostics", "Editor")
                .with_contexts(&[CommandContext::Editor])
                .with_submenu(CommandSubmenu::Diagnostics),
            CommandDescriptor::new(command_ids::NEXT_DIAGNOSTIC, "Next Diagnostic", "Editor")
                .with_contexts(&[CommandContext::Editor])
                .with_default_binding("f8", Some(CommandContext::Editor)),
            CommandDescriptor::new(
                command_ids::PREVIOUS_DIAGNOSTIC,
                "Previous Diagnostic",
                "Editor",
            )
            .with_contexts(&[CommandContext::Editor])
            .with_default_binding("shift-f8", Some(CommandContext::Editor)),
            CommandDescriptor::new(command_ids::NEXT_GIT_CHANGE, "Next Git Change", "Editor")
                .with_contexts(&[CommandContext::Editor])
                .with_default_binding("cmd-f8", Some(CommandContext::Editor)),
            CommandDescriptor::new(
                command_ids::PREVIOUS_GIT_CHANGE,
                "Previous Git Change",
                "Editor",
            )
            .with_contexts(&[CommandContext::Editor])
            .with_default_binding("cmd-shift-f8", Some(CommandContext::Editor)),
            CommandDescriptor::new(
                command_ids::OPEN_PROJECT_DIFF,
                "Open Project Diff",
                "Editor",
            )
            .with_contexts(&[CommandContext::Editor]),
            CommandDescriptor::new(command_ids::FOLD, "Fold Region", "Editor")
                .with_contexts(&[CommandContext::Editor])
                .with_default_binding("cmd-alt-[", Some(CommandContext::Editor)),
            CommandDescriptor::new(command_ids::FOLD_ALL, "Fold All", "Editor")
                .with_contexts(&[CommandContext::Editor])
                .with_default_binding("cmd-k cmd-0", Some(CommandContext::Editor)),
            CommandDescriptor::new(command_ids::FOLD_AT_LEVEL_1, "Fold at Level 1", "Editor")
                .with_contexts(&[CommandContext::Editor])
                .with_default_binding("cmd-k cmd-1", Some(CommandContext::Editor)),
            CommandDescriptor::new(command_ids::FOLD_AT_LEVEL_2, "Fold at Level 2", "Editor")
                .with_contexts(&[CommandContext::Editor])
                .with_default_binding("cmd-k cmd-2", Some(CommandContext::Editor)),
            CommandDescriptor::new(command_ids::FOLD_AT_LEVEL_3, "Fold at Level 3", "Editor")
                .with_contexts(&[CommandContext::Editor])
                .with_default_binding("cmd-k cmd-3", Some(CommandContext::Editor)),
            CommandDescriptor::new(command_ids::FOLD_AT_LEVEL_4, "Fold at Level 4", "Editor")
                .with_contexts(&[CommandContext::Editor])
                .with_default_binding("cmd-k cmd-4", Some(CommandContext::Editor)),
            CommandDescriptor::new(command_ids::FOLD_AT_LEVEL_5, "Fold at Level 5", "Editor")
                .with_contexts(&[CommandContext::Editor])
                .with_default_binding("cmd-k cmd-5", Some(CommandContext::Editor)),
            CommandDescriptor::new(command_ids::FOLD_AT_LEVEL_6, "Fold at Level 6", "Editor")
                .with_contexts(&[CommandContext::Editor])
                .with_default_binding("cmd-k cmd-6", Some(CommandContext::Editor)),
            CommandDescriptor::new(command_ids::FOLD_AT_LEVEL_7, "Fold at Level 7", "Editor")
                .with_contexts(&[CommandContext::Editor])
                .with_default_binding("cmd-k cmd-7", Some(CommandContext::Editor)),
            CommandDescriptor::new(command_ids::FOLD_AT_LEVEL_8, "Fold at Level 8", "Editor")
                .with_contexts(&[CommandContext::Editor])
                .with_default_binding("cmd-k cmd-8", Some(CommandContext::Editor)),
            CommandDescriptor::new(command_ids::FOLD_AT_LEVEL_9, "Fold at Level 9", "Editor")
                .with_contexts(&[CommandContext::Editor])
                .with_default_binding("cmd-k cmd-9", Some(CommandContext::Editor)),
            CommandDescriptor::new(command_ids::FOLD_RECURSIVE, "Fold Recursively", "Editor")
                .with_contexts(&[CommandContext::Editor])
                .with_default_binding("cmd-k cmd-[", Some(CommandContext::Editor)),
            CommandDescriptor::new(command_ids::UNFOLD_ALL, "Unfold All", "Editor")
                .with_contexts(&[CommandContext::Editor])
                .with_default_binding("cmd-k cmd-j", Some(CommandContext::Editor)),
            CommandDescriptor::new(command_ids::UNFOLD_LINES, "Unfold Lines", "Editor")
                .with_contexts(&[CommandContext::Editor])
                .with_default_binding("cmd-alt-]", Some(CommandContext::Editor)),
            CommandDescriptor::new(
                command_ids::UNFOLD_RECURSIVE,
                "Unfold Recursively",
                "Editor",
            )
            .with_contexts(&[CommandContext::Editor])
            .with_default_binding("cmd-k cmd-]", Some(CommandContext::Editor)),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use labonair_command_palette_core::{canonical_action_name, compatibility_action_names};

    /// Owner ids resolve by name through the registry path (ADR 0018): every
    /// `command_ids` constant is registered, and each legacy `editor.*` alias
    /// canonicalizes to a registered editor id.
    #[test]
    fn editor_ids_and_legacy_aliases_resolve_to_registered_commands() {
        let registered: Vec<CommandId> = EditorCommandProvider
            .commands()
            .iter()
            .map(|d| d.id)
            .collect();
        for id in [
            command_ids::ADD_CURSOR,
            command_ids::SELECT_LINE,
            command_ids::FOLD_AT_LEVEL_3,
            command_ids::GO_TO_LINE_COLUMN,
        ] {
            assert!(registered.contains(&id), "{id} not registered");
        }
        let legacy: Vec<_> = compatibility_action_names()
            .into_iter()
            .filter(|n| n.starts_with("editor."))
            .collect();
        assert!(!legacy.is_empty());
        for old in legacy {
            let new = canonical_action_name(old).expect("alias resolves");
            assert!(
                registered.iter().any(|id| id.action_name() == new),
                "alias {old} -> {new} targets an unregistered editor command"
            );
        }
    }

    #[test]
    fn language_submenu_lists_server_controls_then_every_language() {
        let snapshot = language_submenu(Some(EditorLanguagePicker {
            current: Language::Rust,
            detected: Language::Python,
            server: Some(LanguageServerPickerRow {
                name: "rust-analyzer".to_string(),
                status: "Running".to_string(),
                active: true,
            }),
        }));
        let actions: Vec<_> = snapshot
            .items
            .iter()
            .map(|item| item.action.clone())
            .collect();
        assert_eq!(
            actions[..2],
            [
                SubmenuAction::RunCommand(command_ids::RESTART_LANGUAGE_SERVER),
                SubmenuAction::RunCommand(command_ids::STOP_LANGUAGE_SERVER),
            ]
        );
        assert_eq!(snapshot.items.len(), 2 + 1 + Language::ALL.len());
        let active: Vec<_> = snapshot.items.iter().filter(|item| item.active).collect();
        assert_eq!(active.len(), 1);
        assert_eq!(
            active[0].action,
            EditorPaletteAction::SetLanguage("rust".to_string()).into_submenu()
        );
        assert!(language_submenu(None).items.is_empty());
    }

    #[test]
    fn outline_submenu_targets_the_source_editor_and_line() {
        let snapshot = outline_submenu([EditorSymbolPickerRow {
            tab_id: 17,
            file_label: "src/main.rs".to_string(),
            symbol: DocumentSymbol {
                name: "main".to_string(),
                kind: crate::SymbolKind::Function,
                line: 8,
                range: crate::TextRange::new(0, 12),
                name_range: crate::TextRange::new(3, 7),
            },
        }]);

        assert_eq!(snapshot.items.len(), 1);
        assert_eq!(snapshot.items[0].title, "main");
        assert_eq!(
            snapshot.items[0].subtitle.as_deref(),
            Some("src/main.rs  ·  function  ·  line 9")
        );
        assert_eq!(
            snapshot.items[0].action,
            EditorPaletteAction::GoToLine {
                tab_id: 17,
                line: 8
            }
            .into_submenu()
        );
    }

    #[test]
    fn diagnostics_submenu_targets_the_diagnostic_buffer_and_line() {
        let snapshot = diagnostics_submenu([EditorDiagnosticPickerRow {
            tab_id: 23,
            file_label: "src/lib.rs".to_string(),
            diagnostic: Diagnostic {
                range: crate::LspRange {
                    start: crate::LspPosition {
                        line: 11,
                        character: 2,
                    },
                    end: crate::LspPosition {
                        line: 11,
                        character: 8,
                    },
                },
                severity: DiagnosticSeverity::Warning,
                message: "unused value".to_string(),
                source: crate::LanguageServerId::new("rust-analyzer"),
                code: None,
            },
        }]);

        assert_eq!(snapshot.descriptor.id, "diagnostics");
        assert_eq!(snapshot.items.len(), 1);
        assert_eq!(snapshot.items[0].title, "unused value");
        assert_eq!(
            snapshot.items[0].subtitle.as_deref(),
            Some("src/lib.rs  ·  warning  ·  line 12")
        );
        assert_eq!(
            snapshot.items[0].action,
            EditorPaletteAction::GoToLine {
                tab_id: 23,
                line: 11
            }
            .into_submenu()
        );
    }

    #[test]
    fn diagnostic_navigation_commands_use_the_standard_editor_bindings() {
        let commands = EditorCommandProvider.commands();
        for (id, binding) in [
            (command_ids::NEXT_DIAGNOSTIC, "f8"),
            (command_ids::PREVIOUS_DIAGNOSTIC, "shift-f8"),
        ] {
            let command = commands
                .iter()
                .find(|command| command.id == id)
                .expect("diagnostic navigation descriptor");
            assert_eq!(command.default_bindings.len(), 1);
            assert_eq!(command.default_bindings[0].keystrokes, binding);
            assert_eq!(
                command.default_bindings[0].context,
                Some(CommandContext::Editor)
            );
            assert!(route_for_command(id).is_some());
        }
    }

    #[test]
    fn emmet_expansion_is_an_editor_palette_command() {
        let command = EditorCommandProvider
            .commands()
            .into_iter()
            .find(|command| command.id == command_ids::EXPAND_EMMET_ABBREVIATION)
            .expect("Emmet command descriptor");

        assert_eq!(command.title, "Expand Emmet Abbreviation…");
        assert_eq!(command.contexts, vec![CommandContext::Editor]);
        assert!(command.default_bindings.is_empty());
        assert_eq!(
            route_for_command(command_ids::EXPAND_EMMET_ABBREVIATION),
            Some(EditorCommandRoute::Ui(
                EditorUiCommand::ExpandEmmetAbbreviation
            ))
        );
    }

    #[test]
    fn git_change_navigation_commands_use_the_standard_editor_bindings() {
        let commands = EditorCommandProvider.commands();
        for (id, binding) in [
            (command_ids::NEXT_GIT_CHANGE, "cmd-f8"),
            (command_ids::PREVIOUS_GIT_CHANGE, "cmd-shift-f8"),
        ] {
            let command = commands
                .iter()
                .find(|command| command.id == id)
                .expect("Git change navigation descriptor");
            assert_eq!(command.default_bindings.len(), 1);
            assert_eq!(command.default_bindings[0].keystrokes, binding);
            assert_eq!(
                command.default_bindings[0].context,
                Some(CommandContext::Editor)
            );
            assert!(route_for_command(id).is_some());
        }
    }

    #[test]
    fn executable_editor_ids_have_one_owner_descriptor() {
        let commands = EditorCommandProvider.commands();
        let mut ids = EXECUTABLE_EDITOR_COMMAND_IDS.to_vec();
        ids.sort_by_key(|id| format!("{id:?}"));
        ids.dedup();
        assert_eq!(ids.len(), EXECUTABLE_EDITOR_COMMAND_IDS.len());
        for id in EXECUTABLE_EDITOR_COMMAND_IDS {
            assert!(
                commands.iter().any(|command| command.id == *id),
                "missing editor descriptor for {id:?}"
            );
        }
    }

    #[test]
    fn route_contract_rejects_non_editor_commands_and_preserves_typed_actions() {
        assert!(route_for_command(CommandId::NewEditorTab).is_none());
        for id in EXECUTABLE_EDITOR_COMMAND_IDS {
            assert!(
                route_for_command(*id).is_some(),
                "executable editor command {id:?} must have an owner route"
            );
        }
        assert_eq!(
            route_for_command(command_ids::SELECT_NEXT_OCCURRENCE),
            Some(EditorCommandRoute::Edit(EditIntent::SelectNextOccurrence))
        );
        assert_eq!(
            route_for_command(CommandId::SearchToggleSelection),
            Some(EditorCommandRoute::Ui(
                EditorUiCommand::ToggleSearchSelection
            ))
        );
        assert_eq!(
            route_for_command(command_ids::GO_BACK),
            Some(EditorCommandRoute::Ui(EditorUiCommand::GoBack))
        );
        assert_eq!(
            route_for_command(command_ids::GO_TO_WORKSPACE_SYMBOL),
            Some(EditorCommandRoute::Ui(EditorUiCommand::GoToWorkspaceSymbol))
        );
        assert_eq!(
            route_for_command(command_ids::GO_FORWARD),
            Some(EditorCommandRoute::Ui(EditorUiCommand::GoForward))
        );
        assert_eq!(
            route_for_command(command_ids::ADD_CURSOR_ABOVE),
            Some(EditorCommandRoute::Edit(EditIntent::AddCursorAbove))
        );
        assert_eq!(
            route_for_command(command_ids::SELECT_PREVIOUS_OCCURRENCE),
            Some(EditorCommandRoute::Edit(
                EditIntent::SelectPreviousOccurrence
            ))
        );
        assert_eq!(
            route_for_command(command_ids::UNDO_SELECTION),
            Some(EditorCommandRoute::Edit(EditIntent::UndoSelection))
        );
        assert_eq!(
            route_for_command(command_ids::NEXT_GIT_CHANGE),
            Some(EditorCommandRoute::Git(GitEditorCommand::NextChange))
        );
        assert_eq!(
            route_for_command(command_ids::GO_TO_TYPE_DEFINITION),
            Some(EditorCommandRoute::Language(
                EditorLanguageCommand::GoToTypeDefinition
            ))
        );
        assert_eq!(
            route_for_command(command_ids::TOGGLE_INLAY_HINTS),
            Some(EditorCommandRoute::Ui(EditorUiCommand::ToggleInlayHints))
        );
        let inlay_command = EditorCommandProvider
            .commands()
            .into_iter()
            .find(|command| command.id == command_ids::TOGGLE_INLAY_HINTS)
            .expect("Toggle Inlay Hints descriptor");
        assert_eq!(inlay_command.default_bindings[0].keystrokes, "ctrl-:");
        assert!(EditorCommandProvider
            .commands()
            .iter()
            .any(|command| command.id == command_ids::GO_TO_TYPE_DEFINITION
                && command.title == "Go to Type Definition"));
    }

    #[test]
    fn selection_search_toggle_is_editor_owned_with_its_pinned_binding() {
        let command = EditorCommandProvider
            .commands()
            .into_iter()
            .find(|command| command.id == CommandId::SearchToggleSelection)
            .expect("selection search command");

        assert_eq!(command.title, "Toggle Search Selection");
        assert_eq!(command.section, "Search");
        assert_eq!(command.id.action_name(), "search::ToggleSelection");
        assert_eq!(command.default_bindings[0].keystrokes, "cmd-alt-l");
        assert_eq!(
            command.default_bindings[0].context,
            Some(CommandContext::Editor)
        );
    }

    #[test]
    fn toggle_preview_is_editor_owned_and_uses_its_pinned_binding() {
        let command = EditorCommandProvider
            .commands()
            .into_iter()
            .find(|command| command.id == command_ids::TOGGLE_PREVIEW)
            .expect("Toggle Preview descriptor");

        assert_eq!(command.title, "Toggle Source / Preview");
        assert_eq!(command.id.action_name(), "editor::TogglePreview");
        assert_eq!(command.default_bindings[0].keystrokes, "cmd-shift-v");
        assert_eq!(
            command.default_bindings[0].context,
            Some(CommandContext::Editor)
        );
        assert_eq!(
            route_for_command(command_ids::TOGGLE_PREVIEW),
            Some(EditorCommandRoute::Ui(EditorUiCommand::TogglePreview))
        );
    }

    #[test]
    fn multi_selection_commands_expose_cursor_and_selection_history_bindings() {
        let commands = EditorCommandProvider.commands();
        let bindings = |id| {
            commands
                .iter()
                .find(|command| command.id == id)
                .expect("editor command descriptor")
                .default_bindings
                .iter()
                .map(|binding| binding.keystrokes.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            bindings(command_ids::ADD_CURSOR_ABOVE),
            vec!["cmd-alt-up", "cmd-ctrl-p"]
        );
        assert_eq!(
            bindings(command_ids::ADD_CURSOR),
            vec!["cmd-alt-down", "cmd-ctrl-n"]
        );
        assert_eq!(
            bindings(command_ids::SELECT_PREVIOUS_OCCURRENCE),
            vec!["ctrl-cmd-d"]
        );
        assert_eq!(bindings(command_ids::UNDO_SELECTION), vec!["cmd-u"]);
        assert_eq!(bindings(command_ids::REDO_SELECTION), vec!["cmd-shift-u"]);
    }

    #[test]
    fn snippet_tabstop_commands_are_bound_only_in_their_live_contexts() {
        let commands = EditorCommandProvider.commands();
        let next = commands
            .iter()
            .find(|command| command.id == command_ids::NEXT_SNIPPET_TABSTOP)
            .expect("next snippet tabstop command");
        let previous = commands
            .iter()
            .find(|command| command.id == command_ids::PREVIOUS_SNIPPET_TABSTOP)
            .expect("previous snippet tabstop command");

        assert_eq!(next.default_bindings[0].keystrokes, "tab");
        assert_eq!(
            next.default_bindings[0].context,
            Some(CommandContext::EditorSnippetNext)
        );
        assert_eq!(previous.default_bindings[0].keystrokes, "shift-tab");
        assert_eq!(
            previous.default_bindings[0].context,
            Some(CommandContext::EditorSnippetPrevious)
        );
        assert_eq!(
            route_for_command(command_ids::NEXT_SNIPPET_TABSTOP),
            Some(EditorCommandRoute::Ui(EditorUiCommand::NextSnippetTabstop))
        );
    }

    #[test]
    fn navigation_history_commands_have_editor_scoped_shortcuts() {
        let commands = EditorCommandProvider.commands();
        for (id, binding) in [
            (command_ids::GO_BACK, "ctrl-alt-left"),
            (command_ids::GO_FORWARD, "ctrl-alt-right"),
        ] {
            let command = commands.iter().find(|command| command.id == id).unwrap();
            assert_eq!(command.default_bindings.len(), 1);
            assert_eq!(command.default_bindings[0].keystrokes, binding);
            assert_eq!(
                command.default_bindings[0].context,
                Some(CommandContext::Editor)
            );
        }
    }

    #[test]
    fn delete_line_is_an_editor_owned_command_with_the_macos_default() {
        let command = EditorCommandProvider
            .commands()
            .into_iter()
            .find(|command| command.id == command_ids::DELETE_LINE)
            .expect("Delete Line descriptor");
        assert_eq!(command.id.action_name(), "editor::DeleteLine");
        assert_eq!(command.default_bindings.len(), 1);
        assert_eq!(command.default_bindings[0].keystrokes, "cmd-shift-k");
        assert_eq!(
            route_for_command(command_ids::DELETE_LINE),
            Some(EditorCommandRoute::Edit(EditIntent::DeleteLine))
        );
    }

    #[test]
    fn join_lines_is_an_editor_owned_command_with_the_default_binding() {
        let command = EditorCommandProvider
            .commands()
            .into_iter()
            .find(|command| command.id == command_ids::JOIN_LINES)
            .expect("Join Lines descriptor");
        assert_eq!(command.id.action_name(), "editor::JoinLines");
        assert_eq!(command.default_bindings.len(), 1);
        assert_eq!(command.default_bindings[0].keystrokes, "ctrl-j");
        assert_eq!(
            route_for_command(command_ids::JOIN_LINES),
            Some(EditorCommandRoute::Edit(EditIntent::JoinLines))
        );
    }

    #[test]
    fn rewrap_is_an_editor_owned_command_with_both_chord_bindings() {
        let command = EditorCommandProvider
            .commands()
            .into_iter()
            .find(|command| command.id == command_ids::REWRAP)
            .expect("Rewrap descriptor");
        assert_eq!(command.id.action_name(), "editor::Rewrap");
        assert_eq!(
            command
                .default_bindings
                .iter()
                .map(|binding| binding.keystrokes.as_str())
                .collect::<Vec<_>>(),
            vec!["cmd-k cmd-q", "cmd-k q"]
        );
        assert_eq!(
            route_for_command(command_ids::REWRAP),
            Some(EditorCommandRoute::Ui(EditorUiCommand::Rewrap))
        );
    }

    #[test]
    fn delete_to_boundary_commands_are_editor_owned_and_have_mac_defaults() {
        let commands = EditorCommandProvider.commands();
        let cases = [
            (
                command_ids::DELETE_TO_BEGINNING_OF_LINE,
                "cmd-backspace",
                DeleteTarget::LineStart,
            ),
            (
                command_ids::DELETE_TO_END_OF_LINE,
                "cmd-delete",
                DeleteTarget::LineEnd,
            ),
            (
                command_ids::DELETE_TO_NEXT_WORD_END,
                "alt-delete",
                DeleteTarget::NextWordEnd,
            ),
            (
                command_ids::DELETE_TO_PREVIOUS_WORD_START,
                "alt-backspace",
                DeleteTarget::PreviousWordStart,
            ),
            (
                command_ids::DELETE_TO_NEXT_SUBWORD_END,
                "ctrl-alt-delete",
                DeleteTarget::NextSubwordEnd,
            ),
            (
                command_ids::DELETE_TO_PREVIOUS_SUBWORD_START,
                "ctrl-alt-backspace",
                DeleteTarget::PreviousSubwordStart,
            ),
        ];
        for (id, binding, target) in cases {
            let command = commands
                .iter()
                .find(|command| command.id == id)
                .expect("delete to boundary descriptor");
            assert_eq!(command.default_bindings[0].keystrokes, binding);
            assert_eq!(
                route_for_command(id),
                Some(EditorCommandRoute::Edit(EditIntent::DeleteTo(target)))
            );
        }
    }

    #[test]
    fn select_line_is_an_editor_owned_command_with_its_mac_default() {
        let command = EditorCommandProvider
            .commands()
            .into_iter()
            .find(|command| command.id == command_ids::SELECT_LINE)
            .expect("Select Line descriptor");
        assert_eq!(command.id.action_name(), "editor::SelectLine");
        assert_eq!(command.default_bindings[0].keystrokes, "cmd-l");
        assert_eq!(
            route_for_command(command_ids::SELECT_LINE),
            Some(EditorCommandRoute::Edit(EditIntent::SelectLine))
        );
    }

    #[test]
    fn kill_ring_commands_are_editor_owned_with_spec_bindings() {
        let commands = EditorCommandProvider.commands();
        for (id, binding, route) in [
            (
                command_ids::KILL_RING_CUT,
                "ctrl-k",
                EditorUiCommand::KillRingCut,
            ),
            (
                command_ids::KILL_RING_YANK,
                "ctrl-y",
                EditorUiCommand::KillRingYank,
            ),
        ] {
            let command = commands
                .iter()
                .find(|command| command.id == id)
                .expect("Kill Ring descriptor");
            assert_eq!(command.default_bindings[0].keystrokes, binding);
            assert_eq!(route_for_command(id), Some(EditorCommandRoute::Ui(route)));
        }
    }

    #[test]
    fn character_palette_is_an_editor_owned_command_with_its_spec_binding() {
        let command = EditorCommandProvider
            .commands()
            .into_iter()
            .find(|command| command.id == command_ids::SHOW_CHARACTER_PALETTE)
            .expect("Character Palette descriptor");
        assert_eq!(command.id.action_name(), "editor::ShowCharacterPalette");
        assert_eq!(command.default_bindings[0].keystrokes, "ctrl-cmd-space");
        assert_eq!(
            command.default_bindings[0].context,
            Some(CommandContext::Editor)
        );
        assert_eq!(
            route_for_command(command_ids::SHOW_CHARACTER_PALETTE),
            Some(EditorCommandRoute::Ui(
                EditorUiCommand::ShowCharacterPalette
            ))
        );
        assert!(EXECUTABLE_EDITOR_COMMAND_IDS.contains(&command_ids::SHOW_CHARACTER_PALETTE));
    }

    #[test]
    fn call_hierarchy_commands_have_editor_and_picker_bindings() {
        let commands = EditorCommandProvider.commands();
        let incoming = commands
            .iter()
            .find(|command| command.id == command_ids::SHOW_INCOMING_CALLS)
            .expect("incoming calls command");
        assert_eq!(incoming.default_bindings[0].keystrokes, "cmd-k cmd-h");
        assert_eq!(
            incoming.default_bindings[0].context,
            Some(CommandContext::Editor)
        );
        assert_eq!(
            route_for_command(command_ids::SHOW_INCOMING_CALLS),
            Some(EditorCommandRoute::Language(
                EditorLanguageCommand::ShowIncomingCalls
            ))
        );

        let toggle = commands
            .iter()
            .find(|command| command.id == command_ids::TOGGLE_CALL_HIERARCHY_DIRECTION)
            .expect("call hierarchy direction command");
        assert_eq!(toggle.default_bindings[0].keystrokes, "cmd-k cmd-h");
        assert_eq!(
            toggle.default_bindings[0].context,
            Some(CommandContext::CallHierarchyPicker)
        );
        assert!(toggle.contexts.contains(&CommandContext::Editor));
        assert!(
            EXECUTABLE_EDITOR_COMMAND_IDS.contains(&command_ids::TOGGLE_CALL_HIERARCHY_DIRECTION)
        );
        assert_eq!(
            route_for_command(command_ids::TOGGLE_CALL_HIERARCHY_DIRECTION),
            Some(EditorCommandRoute::Language(
                EditorLanguageCommand::ToggleCallHierarchyDirection
            ))
        );
    }

    #[test]
    fn fold_and_unfold_commands_are_editor_owned_with_spec_bindings() {
        let commands = EditorCommandProvider.commands();
        let cases = [
            (command_ids::FOLD, "cmd-alt-["),
            (command_ids::FOLD_ALL, "cmd-k cmd-0"),
            (command_ids::FOLD_AT_LEVEL_1, "cmd-k cmd-1"),
            (command_ids::FOLD_AT_LEVEL_2, "cmd-k cmd-2"),
            (command_ids::FOLD_AT_LEVEL_3, "cmd-k cmd-3"),
            (command_ids::FOLD_AT_LEVEL_4, "cmd-k cmd-4"),
            (command_ids::FOLD_AT_LEVEL_5, "cmd-k cmd-5"),
            (command_ids::FOLD_AT_LEVEL_6, "cmd-k cmd-6"),
            (command_ids::FOLD_AT_LEVEL_7, "cmd-k cmd-7"),
            (command_ids::FOLD_AT_LEVEL_8, "cmd-k cmd-8"),
            (command_ids::FOLD_AT_LEVEL_9, "cmd-k cmd-9"),
            (command_ids::FOLD_RECURSIVE, "cmd-k cmd-["),
            (command_ids::UNFOLD_ALL, "cmd-k cmd-j"),
            (command_ids::UNFOLD_LINES, "cmd-alt-]"),
            (command_ids::UNFOLD_RECURSIVE, "cmd-k cmd-]"),
        ];
        for (id, binding) in cases {
            let command = commands
                .iter()
                .find(|command| command.id == id)
                .expect("fold command descriptor");
            assert_eq!(command.default_bindings[0].keystrokes, binding);
            assert!(matches!(
                route_for_command(id),
                Some(EditorCommandRoute::Ui(_))
            ));
        }
    }

    #[test]
    fn open_file_is_editor_owned_and_uses_a_palette_safe_default_binding() {
        let command = EditorCommandProvider
            .commands()
            .into_iter()
            .find(|command| command.id == CommandId::OpenFile)
            .expect("Open File descriptor");
        assert_eq!(command.id.action_name(), "editor::OpenFile");
        assert_eq!(command.default_bindings[0].keystrokes, "cmd-shift-o");
    }
}
