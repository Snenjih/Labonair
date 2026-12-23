// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Labonair code editor core.
//!
//! Framework-free editing model: a rope-backed [`buffer::EditorBuffer`], a
//! [`document::Document`] wrapping it with caret / selection / undo history /
//! dirty-baseline tracking, literal [`search`] find-replace, and lightweight
//! [`language`] identification. The GPUI view that renders and drives this
//! lives in `labonair-ui` (`editor.rs`). Syntax highlighting, Vim
//! mode, Helix mode, and diff view build on top.

pub mod breadcrumbs;
pub mod buffer;
pub mod command_ids;
pub mod command_provider;
pub mod conflict;
pub mod diagnostics;
pub mod diff;
pub mod diff_document;
pub mod display;
pub mod document;
pub mod editing;
pub mod emmet;
pub mod file_finder;
pub mod git;
pub mod groups;
pub mod helix;
pub mod history;
pub mod kill_ring;
pub mod language;
pub mod language_services;
pub mod lifecycle;
mod login_path;
pub mod lsp_frame;
pub mod lsp_process;
pub mod multibuffer;
pub mod navigation;
pub mod policy;
pub mod runtime;
pub mod search;
mod servers;
pub mod session;
pub mod symbols;
pub mod syntax;
mod trust;
pub mod unified;
pub mod vim;

pub use breadcrumbs::{
    build_breadcrumb_state, truncate_middle, BreadcrumbPath, BreadcrumbState, BreadcrumbSymbol,
};
pub use buffer::{
    Anchor, AnchorAffinity, AnchorRange, AppliedTransaction, BufferEvent, BufferSnapshot, Edit,
    EditDelta, EditSource, EditorBuffer, EditorError, Position, Revision, Selection, SelectionSet,
    TextRange, Transaction,
};
pub use command_provider::{EditorLanguageCommand, GitEditorCommand};
pub use diagnostics::{ProjectDiagnosticLocation, ProjectDiagnosticRegistry};
pub use diff::{side_by_side, ChangeTag, Diff, DiffLine, Hunk, RowKind, SideCell, SideRow};
pub use display::{
    DisplayConfig, DisplayDiagnostic, DisplayDocumentColor, DisplayInlineHint, DisplayMap,
    DisplayRow, DisplayRowKind, DisplaySemanticToken, DisplaySnapshot, DisplayTextProjection,
    FoldRange, Viewport, WhitespaceMode, WhitespaceToken,
};
pub use document::{Document, EditorEditability, Motion};
pub use editing::{
    auto_indent, matching_bracket, EditIntent, EditorCommand, EditorCommandResult,
    EditorCommandSink, EditorSnapshotStream, EditorState, EditorViewEvent, EditorViewSnapshot,
    SnippetSession,
};
pub use emmet::{expand_emmet_abbreviation, EmmetError};
pub use file_finder::{
    FileFinderCandidate, FileFinderQuery, FileFinderResult, FileFinderSession, FileFinderSnapshot,
    FileFinderStatus, DEFAULT_FILE_FINDER_MAX_RESULTS, MAX_FILE_FINDER_RESULTS,
};
pub use git::{
    DisplayGitDecoration, GitBlameRequest, GitBlameSnapshot, GitDecorationProvider,
    GitDecorationRequest, GitDiscardPreview, GitGutterError, GitGutterSnapshot, GitGutterState,
    GitHunk, GitHunkAction, GitHunkActionKind, GitHunkStatus, GitHunkTarget, GitLineDecoration,
    GitProviderFuture, HunkActionSink,
};
pub use groups::{EditorGroupId, EditorGroups, GroupError};
pub use helix::{Helix, HelixKey, HelixMode};
pub use kill_ring::{KillRing, KILL_RING_CAPACITY};
pub use language::Language;
pub use language_services::{
    default_registry, BackgroundRequest, CallHierarchyCall, CallHierarchyItem, CancellationToken,
    CodeAction, CodeLens, CompletionItem, CompletionKind, CompletionList, CompletionTextFormat,
    Diagnostic, DiagnosticSeverity, DocumentColor, DocumentColorValue, DocumentLink,
    DocumentVersion, FoldingRange, HoverContent, InlayHint, InlayHintKind, LanguageId,
    LanguageServerId, LanguageServiceCapabilities, LanguageServiceCapability,
    LanguageServiceCommand, LanguageServiceEditCapabilities, LanguageServiceEditCapability,
    LanguageServiceEditRequest, LanguageServiceEditResponse, LanguageServiceError,
    LanguageServiceRegistry, LanguageServiceRequest, LanguageServiceResponse,
    LanguageServiceResult, LanguageServiceSnapshot, LanguageServiceState, LocalLanguageService,
    LspPosition, LspRange, NavigationTarget, SemanticToken, SignatureHelp, SyntaxLanguageService,
};
pub use lsp_process::{
    ContentLengthFramer, FrameError, LanguageServerTimeoutPolicy, LanguageServiceEvent,
    LocalLanguageServerConfig, LocalLanguageServiceEditRequest, LocalLanguageServiceEditResult,
    LocalLanguageServiceProcess, LocalLanguageServiceRequest, ProcessLifecycleState,
    ProcessServerConfig, ProjectRootPolicy,
};
pub use multibuffer::{
    ExcerptId, MultiBuffer, MultiBufferEdit, MultiBufferError, MultiBufferExcerptSnapshot,
    MultiBufferFileContent, MultiBufferFileSnapshot, MultiBufferLocation, MultiBufferSaveOutcome,
    MultiBufferSaveRequest, MultiBufferSavedFile, MultiBufferSnapshot, MultiBufferSource,
};
pub use navigation::{NavigationHistory, NavigationLocation};
pub use policy::{apply_text_policies, SavePolicy};
pub use runtime::{
    BackgroundEditRequest, LanguageServiceEditResult, LanguageServiceRuntime,
    LanguageServiceRuntimePolicy, LanguageServiceRuntimeSnapshot, LanguageServiceRuntimeSource,
    LanguageServiceRuntimeStatus,
};
pub use search::{
    find, find_all, map_range_through_edits, next_match, next_match_with_wrap,
    plan_project_replace, replace_all, replace_all_checked, replace_one,
    replace_project_all_checked, word_at_cursor, Match, ProjectBufferCandidate, ProjectReplacePlan,
    ProjectReplaceRequest, ProjectReplaceResult, ProjectReplaceStatus, ProjectReplaceTarget,
    ProjectSearchHit, ProjectSearchOptions, ProjectSearchQuery, ProjectSearchRequest,
    ProjectSearchResult, ProjectSearchSession, ProjectSearchSnapshot, ProjectSearchStatus,
    SearchCaseMode, SearchError, SearchOptions, SearchQuery, SearchResult, SearchScope,
};
pub use session::{
    decode_session, encode_session, EditorPersistenceEvent, EditorSessionId, EditorSessionSnapshot,
    EditorSessionStore, EditorViewSession, PersistenceError, UnsavedBufferRecovery,
    EDITOR_SESSION_SCHEMA_VERSION,
};
pub use symbols::{document_symbols, document_syntax, DocumentSymbol, DocumentSyntax, SymbolKind};
pub use syntax::{HighlightKind, HighlightSpan, StyledRun, SyntaxHighlighter};
pub use unified::{
    build_hunk_patch, is_whole_file_single_hunk, parse_diff_hunks, DiffHunk, FileDiff,
};
pub use vim::{Vim, VimKey, VimMode, VimOptions, VimResponse};

pub use lsp_process::file_uri;
pub use servers::{LanguageServers, ServerLease, ServerSpec, ServerStartError};
