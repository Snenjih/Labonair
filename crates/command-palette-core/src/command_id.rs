// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Open command identity (ADR 0018).
//!
//! A [`CommandId`] is the stable, persisted action name of a command
//! (`"tab::NewTerminal"`). It is an open value: any owner crate may define its
//! own ids with [`CommandId::new`] without touching this crate, and the
//! name *is* the identity, so there is no second name table to keep in sync.
//!
//! The associated constants below are the pre-ADR-0018 built-in ids. They keep
//! existing call sites and `match` patterns valid. New commands must define
//! their id next to their provider in the owning crate instead of adding a
//! constant here; a built-in constant is removed once its owner crate defines
//! it (named removal condition for this compatibility block).

use std::collections::HashMap;
use std::fmt;
use std::sync::OnceLock;

/// Stable identity of a command. See the module docs.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CommandId(&'static str);

impl fmt::Debug for CommandId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "CommandId({})", self.0)
    }
}

impl fmt::Display for CommandId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

impl CommandId {
    /// Define an owner-local id. `name` is the persisted action name and must
    /// be `namespace::Action` shaped; uniqueness is enforced at registration.
    pub const fn new(name: &'static str) -> Self {
        Self(name)
    }

    /// The persisted action name (also the keymap action string).
    pub const fn action_name(self) -> &'static str {
        self.0
    }

    /// Resolve a persisted name to a built-in id, including legacy aliases.
    /// Owner-defined ids are not listed here; resolve those against the
    /// [`crate::CommandRegistry`] instead.
    pub fn from_action_name(name: &str) -> Option<Self> {
        if let Some(id) = builtin_index().get(name) {
            return Some(*id);
        }
        LEGACY_ALIASES
            .iter()
            .find(|(legacy, _)| *legacy == name)
            .map(|(_, id)| *id)
    }
}

/// Legacy action names (ADR 0029) that stay readable in existing user keymaps,
/// recents and learning history but must never become palette rows. Each maps
/// to the id that replaced it; writers always emit the new name. Removal
/// condition: see ADR 0029 (two minor releases after the rename, revisit
/// 2027-06-01).
const LEGACY_ALIASES: &[(&str, CommandId)] = &[
    ("settings::OpenShortcuts", CommandId::OpenKeymapJson),
    ("connections::OpenHostSettings", CommandId::OpenHosts),
    ("connections::NewSshConnection", CommandId::NewSshTab),
    ("connections::NewQuickSsh", CommandId::NewSshTab),
    ("connections::Connect", CommandId::NewSshTab),
    ("connections::OpenSftp", CommandId::NewSftpTab),
    // ADR 0029 renames.
    ("editor.add-cursor", CommandId::EditorAddCursor),
    ("editor.add-cursor-above", CommandId::EditorAddCursorAbove),
    (
        "editor.select-next-occurrence",
        CommandId::EditorSelectNextOccurrence,
    ),
    (
        "editor.select-previous-occurrence",
        CommandId::EditorSelectPreviousOccurrence,
    ),
    (
        "editor.select-all-occurrences",
        CommandId::EditorSelectAllOccurrences,
    ),
    ("editor.select-line", CommandId::EditorSelectLine),
    ("editor.select-all", CommandId::EditorSelectAll),
    ("editor.undo-selection", CommandId::EditorUndoSelection),
    ("editor.redo-selection", CommandId::EditorRedoSelection),
    (
        "editor.next-snippet-tabstop",
        CommandId::EditorNextSnippetTabstop,
    ),
    (
        "editor.previous-snippet-tabstop",
        CommandId::EditorPreviousSnippetTabstop,
    ),
    ("editor.go-to-line-column", CommandId::EditorGoToLineColumn),
    (
        "editor.go-to-workspace-symbol",
        CommandId::EditorGoToWorkspaceSymbol,
    ),
    ("editor.go-back", CommandId::EditorGoBack),
    ("editor.go-forward", CommandId::EditorGoForward),
    ("editor.toggle-read-only", CommandId::EditorToggleReadOnly),
    (
        "editor.toggle-breadcrumb",
        CommandId::EditorToggleBreadcrumb,
    ),
    (
        "editor.toggle-inlay-hints",
        CommandId::EditorToggleInlayHints,
    ),
    (
        "editor.expand-emmet-abbreviation",
        CommandId::EditorExpandEmmetAbbreviation,
    ),
    ("editor.delete-line", CommandId::EditorDeleteLine),
    ("editor.join-lines", CommandId::EditorJoinLines),
    ("editor.rewrap", CommandId::EditorRewrap),
    (
        "editor.delete-to-beginning-of-line",
        CommandId::EditorDeleteToBeginningOfLine,
    ),
    (
        "editor.delete-to-end-of-line",
        CommandId::EditorDeleteToEndOfLine,
    ),
    (
        "editor.delete-to-next-word-end",
        CommandId::EditorDeleteToNextWordEnd,
    ),
    (
        "editor.delete-to-previous-word-start",
        CommandId::EditorDeleteToPreviousWordStart,
    ),
    (
        "editor.delete-to-next-subword-end",
        CommandId::EditorDeleteToNextSubwordEnd,
    ),
    (
        "editor.delete-to-previous-subword-start",
        CommandId::EditorDeleteToPreviousSubwordStart,
    ),
    ("editor.kill-ring-cut", CommandId::EditorKillRingCut),
    ("editor.kill-ring-yank", CommandId::EditorKillRingYank),
    (
        "editor.show-character-palette",
        CommandId::EditorShowCharacterPalette,
    ),
    ("editor.fold", CommandId::EditorFold),
    ("editor.fold-all", CommandId::EditorFoldAll),
    ("editor.fold-at-level-1", CommandId::EditorFoldAtLevel1),
    ("editor.fold-at-level-2", CommandId::EditorFoldAtLevel2),
    ("editor.fold-at-level-3", CommandId::EditorFoldAtLevel3),
    ("editor.fold-at-level-4", CommandId::EditorFoldAtLevel4),
    ("editor.fold-at-level-5", CommandId::EditorFoldAtLevel5),
    ("editor.fold-at-level-6", CommandId::EditorFoldAtLevel6),
    ("editor.fold-at-level-7", CommandId::EditorFoldAtLevel7),
    ("editor.fold-at-level-8", CommandId::EditorFoldAtLevel8),
    ("editor.fold-at-level-9", CommandId::EditorFoldAtLevel9),
    ("editor.fold-recursive", CommandId::EditorFoldRecursive),
    ("editor.unfold-all", CommandId::EditorUnfoldAll),
    ("editor.unfold-lines", CommandId::EditorUnfoldLines),
    ("editor.unfold-recursive", CommandId::EditorUnfoldRecursive),
    ("editor.expand-selection", CommandId::EditorExpandSelection),
    ("editor.shrink-selection", CommandId::EditorShrinkSelection),
    ("editor.duplicate-lines", CommandId::EditorDuplicateLines),
    (
        "editor.duplicate-selection",
        CommandId::EditorDuplicateSelection,
    ),
    ("editor.move-lines", CommandId::EditorMoveLines),
    ("editor.move-lines-up", CommandId::EditorMoveLinesUp),
    ("editor.indent", CommandId::EditorIndent),
    ("editor.outdent", CommandId::EditorOutdent),
    ("editor.toggle-comment", CommandId::EditorToggleComment),
    ("editor.transpose", CommandId::EditorTranspose),
    (
        "editor.trigger-completion",
        CommandId::EditorTriggerCompletion,
    ),
    ("editor.go-to-definition", CommandId::EditorGoToDefinition),
    ("editor.go-to-declaration", CommandId::EditorGoToDeclaration),
    ("editor.go-to-references", CommandId::EditorGoToReferences),
    (
        "editor.show-incoming-calls",
        CommandId::EditorShowIncomingCalls,
    ),
    (
        "editor.toggle-call-hierarchy-direction",
        CommandId::EditorToggleCallHierarchyDirection,
    ),
    (
        "editor.go-to-implementation",
        CommandId::EditorGoToImplementation,
    ),
    (
        "editor.go-to-type-definition",
        CommandId::EditorGoToTypeDefinition,
    ),
    ("editor.peek-definition", CommandId::EditorPeekDefinition),
    ("editor.rename-symbol", CommandId::EditorRenameSymbol),
    ("editor.code-action", CommandId::EditorCodeAction),
    ("editor.format-document", CommandId::EditorFormatDocument),
    ("editor.format-selection", CommandId::EditorFormatSelection),
    ("editor.organize-imports", CommandId::EditorOrganizeImports),
    (
        "editor.restart-language-server",
        CommandId::EditorRestartLanguageServer,
    ),
    (
        "editor.stop-language-server",
        CommandId::EditorStopLanguageServer,
    ),
    ("editor.show-diagnostics", CommandId::EditorShowDiagnostics),
    ("editor.next-diagnostic", CommandId::EditorNextDiagnostic),
    (
        "editor.previous-diagnostic",
        CommandId::EditorPreviousDiagnostic,
    ),
    ("editor.next-git-change", CommandId::EditorNextGitChange),
    (
        "editor.previous-git-change",
        CommandId::EditorPreviousGitChange,
    ),
    ("editor.open-project-diff", CommandId::EditorOpenProjectDiff),
    ("image_viewer::ZoomIn", CommandId::PreviewImageZoomIn),
    ("image_viewer::ZoomOut", CommandId::PreviewImageZoomOut),
    ("image_viewer::ResetZoom", CommandId::PreviewImageResetZoom),
    (
        "image_viewer::ZoomToActualSize",
        CommandId::PreviewImageZoomToActualSize,
    ),
    ("image_viewer::ZoomToFit", CommandId::PreviewImageZoomToFit),
    ("diff::CopySelection", CommandId::GitCopySelection),
    ("zed::OpenKeymap", CommandId::OpenKeymapJson),
    ("connections::OpenHosts", CommandId::OpenHosts),
];

fn builtin_index() -> &'static HashMap<&'static str, CommandId> {
    static INDEX: OnceLock<HashMap<&'static str, CommandId>> = OnceLock::new();
    INDEX.get_or_init(|| BUILTIN.iter().map(|id| (id.0, *id)).collect())
}

/// Return the canonical action name for a persisted action, including legacy
/// aliases that must remain readable but must never become palette rows.
pub fn canonical_action_name(name: &str) -> Option<&'static str> {
    CommandId::from_action_name(name).map(CommandId::action_name)
}

/// Names accepted while validating existing user keymaps. Compatibility names
/// are deliberately separate from [`known_action_names`] so they cannot be
/// presented as discoverable commands.
pub fn compatibility_action_names() -> std::collections::BTreeSet<&'static str> {
    LEGACY_ALIASES.iter().map(|(name, _)| *name).collect()
}

/// Every built-in discoverable action name.
pub fn known_action_names() -> std::collections::BTreeSet<&'static str> {
    BUILTIN.iter().map(|id| id.0).collect()
}

#[allow(non_upper_case_globals)]
impl CommandId {
    pub const NewTerminalTab: Self = Self("tab::NewTerminal");
    pub const NewEditorTab: Self = Self("tab::NewEditor");
    pub const DuplicateTab: Self = Self("tab::Duplicate");
    pub const CloseOtherTabs: Self = Self("tab::CloseOthers");
    pub const SplitLeft: Self = Self("pane::SplitLeft");
    pub const SplitRight: Self = Self("pane::SplitRight");
    pub const SplitUp: Self = Self("pane::SplitUp");
    pub const SplitDown: Self = Self("pane::SplitDown");
    pub const ResetPaneSizes: Self = Self("pane::ResetPaneSizes");
    pub const ResizePaneLeft: Self = Self("pane::ResizeLeft");
    pub const ResizePaneRight: Self = Self("pane::ResizeRight");
    pub const ResizePaneUp: Self = Self("pane::ResizeUp");
    pub const ResizePaneDown: Self = Self("pane::ResizeDown");
    pub const TerminalFontIncrease: Self = Self("terminal::IncreaseFontSize");
    pub const TerminalFontDecrease: Self = Self("terminal::DecreaseFontSize");
    pub const TerminalFontReset: Self = Self("terminal::ResetFontSize");
    pub const ClosePane: Self = Self("pane::Close");
    pub const CloseTab: Self = Self("tab::Close");
    pub const NextTab: Self = Self("tab::Next");
    pub const PrevTab: Self = Self("tab::Prev");
    pub const SwitchTab: Self = Self("tab::Switch");
    pub const Find: Self = Self("search::Toggle");
    pub const OpenFile: Self = Self("editor::OpenFile");
    pub const ToggleSidebar: Self = Self("sidebar::Toggle");
    pub const ToggleFullScreen: Self = Self("view::ToggleFullScreen");
    pub const OpenSnippetsPanel: Self = Self("snippets::OpenPanel");
    pub const OpenGitGraph: Self = Self("git::OpenGraph");
    pub const FocusSourceControl: Self = Self("git::FocusSourceControl");
    pub const OpenHosts: Self = Self("settings::OpenHosts");
    pub const ClearTerminal: Self = Self("terminal::Clear");
    pub const OpenShortcuts: Self = Self("settings::OpenShortcuts");
    pub const OpenSettings: Self = Self("settings::Open");
    pub const OpenProject: Self = Self("workspace::OpenProject");
    pub const ReturnToStandalone: Self = Self("workspace::ReturnToStandalone");
    pub const OpenProjectSettings: Self = Self("settings::OpenProjectJson");
    pub const OpenSettingsJson: Self = Self("settings::OpenUserJson");
    pub const CheckForUpdates: Self = Self("app::CheckForUpdates");
    pub const OpenOnboarding: Self = Self("app::OpenOnboarding");
    pub const ToggleZenModeHeader: Self = Self("view::ToggleZenModeHeader");
    pub const ToggleZenModeStatusbar: Self = Self("view::ToggleZenModeStatusbar");
    pub const ToggleZenMode: Self = Self("view::ToggleZenMode");
    pub const ChangeAppTheme: Self = Self("view::ChangeAppTheme");
    pub const ChangeIconTheme: Self = Self("view::ChangeIconTheme");
    pub const ChangeColorMode: Self = Self("view::ChangeColorMode");
    pub const ChangeEditorTheme: Self = Self("view::ChangeEditorTheme");
    pub const RunSnippet: Self = Self("snippets::Run");
    pub const GitSwitchBranch: Self = Self("git::SwitchBranch");
    pub const GoToSymbol: Self = Self("editor::GoToSymbol");
    pub const ShowStatusBarItem: Self = Self("view::ShowStatusBarItem");
    pub const ToggleEditorWordWrap: Self = Self("editor::ToggleWordWrap");
    pub const ToggleLineNumbers: Self = Self("editor::ToggleLineNumbers");
    pub const ToggleCursorBlink: Self = Self("terminal::ToggleCursorBlink");
    pub const ToggleVimMode: Self = Self("editor::ToggleVimMode");
    pub const ToggleHelixMode: Self = Self("editor::ToggleHelixMode");
    pub const OpenCommandPalette: Self = Self("command_palette::Toggle");
    pub const PreviewImageZoomIn: Self = Self("editor::PreviewImageZoomIn");
    pub const PreviewImageZoomOut: Self = Self("editor::PreviewImageZoomOut");
    pub const PreviewImageResetZoom: Self = Self("editor::PreviewImageResetZoom");
    pub const PreviewImageZoomToActualSize: Self = Self("editor::PreviewImageZoomToActualSize");
    pub const PreviewImageZoomToFit: Self = Self("editor::PreviewImageZoomToFit");
    pub const GitViewUncommittedChanges: Self = Self("git::ViewUncommittedChanges");
    pub const GitViewUnstagedChanges: Self = Self("git::ViewUnstagedChanges");
    pub const GitViewStagedChanges: Self = Self("git::ViewStagedChanges");
    pub const GitOpenFileDiff: Self = Self("git::OpenFileDiff");
    pub const GitDiffBranch: Self = Self("git::DiffBranch");
    pub const GitDiff: Self = Self("git::Diff");
    pub const GitToggleDiffBase: Self = Self("git::ToggleDiffBase");
    pub const EditorDiffClipboardWithSelection: Self = Self("editor::DiffClipboardWithSelection");
    pub const EditorSelectForCompare: Self = Self("editor::SelectForCompare");
    pub const EditorCompareWithSelected: Self = Self("editor::CompareWithSelected");
    pub const EditorGoToHunk: Self = Self("editor::GoToHunk");
    pub const EditorGoToPreviousHunk: Self = Self("editor::GoToPreviousHunk");
    pub const GitToggleStaged: Self = Self("git::ToggleStaged");
    pub const GitStageAndNext: Self = Self("git::StageAndNext");
    pub const GitUnstageAndNext: Self = Self("git::UnstageAndNext");
    pub const GitStageAll: Self = Self("git::StageAll");
    pub const GitUnstageAll: Self = Self("git::UnstageAll");
    pub const EditorToggleSplitDiff: Self = Self("editor::ToggleSplitDiff");
    pub const GitUndoRestore: Self = Self("git::UndoRestore");
    pub const GitCopySelection: Self = Self("git::CopySelection");
    pub const GitRestoreAndNext: Self = Self("git::RestoreAndNext");
    pub const Save: Self = Self("tab::Save");
    pub const NewSshTab: Self = Self("tab::NewSsh");
    pub const NewSftpTab: Self = Self("tab::NewSftp");
    pub const FocusNextPane: Self = Self("pane::FocusNext");
    pub const FocusPrevPane: Self = Self("pane::FocusPrev");
    pub const FocusPaneLeft: Self = Self("pane::FocusLeft");
    pub const FocusPaneRight: Self = Self("pane::FocusRight");
    pub const FocusPaneUp: Self = Self("pane::FocusUp");
    pub const FocusPaneDown: Self = Self("pane::FocusDown");
    pub const TogglePaneZoom: Self = Self("pane::ToggleZoom");
    pub const MovePaneLeft: Self = Self("pane::MoveLeft");
    pub const MovePaneRight: Self = Self("pane::MoveRight");
    pub const MovePaneUp: Self = Self("pane::MoveUp");
    pub const MovePaneDown: Self = Self("pane::MoveDown");
    pub const MovePaneToNewTab: Self = Self("pane::MoveToNewTab");
    pub const CloseOtherPanes: Self = Self("pane::CloseOthers");
    pub const SelectTab1: Self = Self("tab::Select1");
    pub const SelectTab2: Self = Self("tab::Select2");
    pub const SelectTab3: Self = Self("tab::Select3");
    pub const SelectTab4: Self = Self("tab::Select4");
    pub const SelectTab5: Self = Self("tab::Select5");
    pub const SelectTab6: Self = Self("tab::Select6");
    pub const SelectTab7: Self = Self("tab::Select7");
    pub const SelectTab8: Self = Self("tab::Select8");
    pub const SelectTab9: Self = Self("tab::Select9");
    pub const DebugCyclePanelDock: Self = Self("debug::CyclePanelDock");
    pub const DebugToggleDockZoom: Self = Self("debug::ToggleDockZoom");
    pub const OpenKeymapJson: Self = Self("keymap::OpenKeymap");
    pub const OpenComponentGallery: Self = Self("debug::OpenComponentGallery");
    pub const EditorAddCursor: Self = Self("editor::AddCursor");
    pub const EditorAddCursorAbove: Self = Self("editor::AddCursorAbove");
    pub const EditorSelectNextOccurrence: Self = Self("editor::SelectNextOccurrence");
    pub const EditorSelectPreviousOccurrence: Self = Self("editor::SelectPreviousOccurrence");
    pub const EditorSelectAllOccurrences: Self = Self("editor::SelectAllOccurrences");
    pub const EditorSelectLine: Self = Self("editor::SelectLine");
    pub const EditorSelectAll: Self = Self("editor::SelectAll");
    pub const EditorUndoSelection: Self = Self("editor::UndoSelection");
    pub const EditorRedoSelection: Self = Self("editor::RedoSelection");
    pub const EditorNextSnippetTabstop: Self = Self("editor::NextSnippetTabstop");
    pub const EditorPreviousSnippetTabstop: Self = Self("editor::PreviousSnippetTabstop");
    pub const EditorGoToLineColumn: Self = Self("editor::GoToLineColumn");
    pub const EditorGoToWorkspaceSymbol: Self = Self("editor::GoToWorkspaceSymbol");
    pub const EditorGoBack: Self = Self("editor::GoBack");
    pub const EditorGoForward: Self = Self("editor::GoForward");
    pub const SearchToggleSelection: Self = Self("search::ToggleSelection");
    pub const EditorToggleReadOnly: Self = Self("editor::ToggleReadOnly");
    pub const EditorTogglePreview: Self = Self("editor::TogglePreview");
    pub const EditorToggleBreadcrumb: Self = Self("editor::ToggleBreadcrumb");
    pub const EditorToggleInlayHints: Self = Self("editor::ToggleInlayHints");
    pub const EditorExpandEmmetAbbreviation: Self = Self("editor::ExpandEmmetAbbreviation");
    pub const EditorDeleteLine: Self = Self("editor::DeleteLine");
    pub const EditorJoinLines: Self = Self("editor::JoinLines");
    pub const EditorRewrap: Self = Self("editor::Rewrap");
    pub const EditorDeleteToBeginningOfLine: Self = Self("editor::DeleteToBeginningOfLine");
    pub const EditorDeleteToEndOfLine: Self = Self("editor::DeleteToEndOfLine");
    pub const EditorDeleteToNextWordEnd: Self = Self("editor::DeleteToNextWordEnd");
    pub const EditorDeleteToPreviousWordStart: Self = Self("editor::DeleteToPreviousWordStart");
    pub const EditorDeleteToNextSubwordEnd: Self = Self("editor::DeleteToNextSubwordEnd");
    pub const EditorDeleteToPreviousSubwordStart: Self =
        Self("editor::DeleteToPreviousSubwordStart");
    pub const EditorKillRingCut: Self = Self("editor::KillRingCut");
    pub const EditorKillRingYank: Self = Self("editor::KillRingYank");
    pub const EditorShowCharacterPalette: Self = Self("editor::ShowCharacterPalette");
    pub const EditorFold: Self = Self("editor::Fold");
    pub const EditorFoldAll: Self = Self("editor::FoldAll");
    pub const EditorFoldAtLevel1: Self = Self("editor::FoldAtLevel1");
    pub const EditorFoldAtLevel2: Self = Self("editor::FoldAtLevel2");
    pub const EditorFoldAtLevel3: Self = Self("editor::FoldAtLevel3");
    pub const EditorFoldAtLevel4: Self = Self("editor::FoldAtLevel4");
    pub const EditorFoldAtLevel5: Self = Self("editor::FoldAtLevel5");
    pub const EditorFoldAtLevel6: Self = Self("editor::FoldAtLevel6");
    pub const EditorFoldAtLevel7: Self = Self("editor::FoldAtLevel7");
    pub const EditorFoldAtLevel8: Self = Self("editor::FoldAtLevel8");
    pub const EditorFoldAtLevel9: Self = Self("editor::FoldAtLevel9");
    pub const EditorFoldRecursive: Self = Self("editor::FoldRecursive");
    pub const EditorUnfoldAll: Self = Self("editor::UnfoldAll");
    pub const EditorUnfoldLines: Self = Self("editor::UnfoldLines");
    pub const EditorUnfoldRecursive: Self = Self("editor::UnfoldRecursive");
    pub const EditorExpandSelection: Self = Self("editor::ExpandSelection");
    pub const EditorShrinkSelection: Self = Self("editor::ShrinkSelection");
    pub const EditorDuplicateLines: Self = Self("editor::DuplicateLines");
    pub const EditorDuplicateSelection: Self = Self("editor::DuplicateSelection");
    pub const EditorMoveLines: Self = Self("editor::MoveLines");
    pub const EditorMoveLinesUp: Self = Self("editor::MoveLinesUp");
    pub const EditorIndent: Self = Self("editor::Indent");
    pub const EditorOutdent: Self = Self("editor::Outdent");
    pub const EditorToggleComment: Self = Self("editor::ToggleComment");
    pub const EditorTranspose: Self = Self("editor::Transpose");
    pub const EditorTriggerCompletion: Self = Self("editor::TriggerCompletion");
    pub const EditorGoToDefinition: Self = Self("editor::GoToDefinition");
    pub const EditorGoToDeclaration: Self = Self("editor::GoToDeclaration");
    pub const EditorGoToReferences: Self = Self("editor::GoToReferences");
    pub const EditorShowIncomingCalls: Self = Self("editor::ShowIncomingCalls");
    pub const EditorToggleCallHierarchyDirection: Self =
        Self("editor::ToggleCallHierarchyDirection");
    pub const EditorGoToImplementation: Self = Self("editor::GoToImplementation");
    pub const EditorGoToTypeDefinition: Self = Self("editor::GoToTypeDefinition");
    pub const EditorPeekDefinition: Self = Self("editor::PeekDefinition");
    pub const EditorRenameSymbol: Self = Self("editor::RenameSymbol");
    pub const EditorCodeAction: Self = Self("editor::CodeAction");
    pub const EditorFormatDocument: Self = Self("editor::FormatDocument");
    pub const EditorFormatSelection: Self = Self("editor::FormatSelection");
    pub const EditorOrganizeImports: Self = Self("editor::OrganizeImports");
    pub const EditorRestartLanguageServer: Self = Self("editor::RestartLanguageServer");
    pub const EditorStopLanguageServer: Self = Self("editor::StopLanguageServer");
    pub const EditorShowDiagnostics: Self = Self("editor::ShowDiagnostics");
    pub const EditorNextDiagnostic: Self = Self("editor::NextDiagnostic");
    pub const EditorPreviousDiagnostic: Self = Self("editor::PreviousDiagnostic");
    pub const EditorNextGitChange: Self = Self("editor::NextGitChange");
    pub const EditorPreviousGitChange: Self = Self("editor::PreviousGitChange");
    pub const EditorOpenProjectDiff: Self = Self("editor::OpenProjectDiff");
    // Settings toggles (owned by `labonair-settings`, one row per setting).
    pub const ToggleDimInactivePanes: Self = Self("view::ToggleDimInactivePanes");
    pub const TogglePaneHighlight: Self = Self("view::TogglePaneHighlight");
    pub const ToggleReduceMotion: Self = Self("view::ToggleReduceMotion");
    pub const ToggleTranslucentSurfaces: Self = Self("view::ToggleTranslucentSurfaces");
    pub const ToggleRelativeLineNumbers: Self = Self("editor::ToggleRelativeLineNumbers");
    pub const ToggleIndentGuides: Self = Self("editor::ToggleIndentGuides");
    pub const ToggleStickyContext: Self = Self("editor::ToggleStickyContext");
    pub const ToggleFormatOnSave: Self = Self("editor::ToggleFormatOnSave");
    pub const ToggleAutoSave: Self = Self("editor::ToggleAutoSave");
    pub const ToggleGitGutter: Self = Self("editor::ToggleGitGutter");
    pub const ToggleErrorLens: Self = Self("editor::ToggleErrorLens");
    pub const ToggleTrimTrailingWhitespace: Self = Self("editor::ToggleTrimTrailingWhitespace");
    pub const ToggleBracketMatching: Self = Self("editor::ToggleBracketMatching");
    pub const ToggleGitBlame: Self = Self("editor::ToggleGitBlame");
    pub const ToggleDiagnostics: Self = Self("editor::ToggleDiagnostics");
    pub const ToggleSemanticTokens: Self = Self("editor::ToggleSemanticTokens");
    pub const ToggleCopyOnSelect: Self = Self("terminal::ToggleCopyOnSelect");
    pub const ToggleRightClickPastes: Self = Self("terminal::ToggleRightClickPastes");
    pub const ToggleTerminalBell: Self = Self("terminal::ToggleBell");
    pub const ToggleConfirmCloseTerminalTab: Self = Self("terminal::ToggleConfirmClose");
    // Settings pickers (open a palette sub-page).
    pub const ChangeUiDensity: Self = Self("view::ChangeUiDensity");
    pub const ChangeTerminalCursorStyle: Self = Self("terminal::ChangeCursorStyle");
    // Editor language mode / syntax / language-server sub-page.
    pub const EditorChangeLanguage: Self = Self("editor::ChangeLanguage");
    // Terminal pane actions.
    pub const TerminalCopySelection: Self = Self("terminal::Copy");
    pub const TerminalPaste: Self = Self("terminal::Paste");
    pub const TerminalScrollToTop: Self = Self("terminal::ScrollToTop");
    pub const TerminalScrollToBottom: Self = Self("terminal::ScrollToBottom");
    pub const TerminalReset: Self = Self("terminal::Reset");
    pub const RestartTerminalShell: Self = Self("terminal::RestartShell");
    pub const TerminalScrollPageUp: Self = Self("terminal::ScrollPageUp");
    pub const TerminalScrollPageDown: Self = Self("terminal::ScrollPageDown");
    pub const TerminalScrollLineUp: Self = Self("terminal::ScrollLineUp");
    pub const TerminalScrollLineDown: Self = Self("terminal::ScrollLineDown");
    pub const TerminalPasteText: Self = Self("terminal::PasteText");
    pub const TerminalShowCharacterPalette: Self = Self("terminal::ShowCharacterPalette");
    pub const TerminalRename: Self = Self("terminal::Rename");
    // Detached session host (ADR 0009).
    pub const TerminalRecoverBackgroundSessions: Self = Self("terminal::RecoverBackgroundSessions");
    pub const TerminalQuitAndStopAllSessions: Self = Self("terminal::QuitAndStopAllSessions");
    /// Stop the background host (ending its sessions) and start a fresh one.
    pub const TerminalRestartBackgroundHost: Self = Self("terminal::RestartBackgroundHost");
    /// Submenu listing every terminal in the background host.
    pub const TerminalManage: Self = Self("terminal::Manage");
    // Port forwards and jump routes (ADR 0016).
    pub const ForwardsNew: Self = Self("forwards::New");
    pub const ForwardsStartSaved: Self = Self("forwards::StartSaved");
    pub const ForwardsStop: Self = Self("forwards::Stop");
    pub const ForwardsStopAll: Self = Self("forwards::StopAll");
    pub const ForwardsManage: Self = Self("forwards::Manage");
    pub const JumpEditRoute: Self = Self("connections::EditJumpRoute");
    pub const OpenSshVia: Self = Self("connections::OpenSshVia");
}

/// Every built-in id (excludes the legacy `OpenShortcuts` constant).
const BUILTIN: &[CommandId] = &[
    CommandId::NewTerminalTab,
    CommandId::NewEditorTab,
    CommandId::DuplicateTab,
    CommandId::CloseOtherTabs,
    CommandId::SplitLeft,
    CommandId::SplitRight,
    CommandId::SplitUp,
    CommandId::SplitDown,
    CommandId::ResetPaneSizes,
    CommandId::ResizePaneLeft,
    CommandId::ResizePaneRight,
    CommandId::ResizePaneUp,
    CommandId::ResizePaneDown,
    CommandId::TerminalFontIncrease,
    CommandId::TerminalFontDecrease,
    CommandId::TerminalFontReset,
    CommandId::ClosePane,
    CommandId::CloseTab,
    CommandId::NextTab,
    CommandId::PrevTab,
    CommandId::SwitchTab,
    CommandId::Find,
    CommandId::OpenFile,
    CommandId::ToggleSidebar,
    CommandId::ToggleFullScreen,
    CommandId::OpenSnippetsPanel,
    CommandId::OpenGitGraph,
    CommandId::FocusSourceControl,
    CommandId::OpenHosts,
    CommandId::ClearTerminal,
    CommandId::OpenSettings,
    CommandId::OpenProject,
    CommandId::ReturnToStandalone,
    CommandId::OpenProjectSettings,
    CommandId::OpenSettingsJson,
    CommandId::CheckForUpdates,
    CommandId::OpenOnboarding,
    CommandId::ToggleZenModeHeader,
    CommandId::ToggleZenModeStatusbar,
    CommandId::ToggleZenMode,
    CommandId::ChangeAppTheme,
    CommandId::ChangeIconTheme,
    CommandId::ChangeColorMode,
    CommandId::ChangeEditorTheme,
    CommandId::RunSnippet,
    CommandId::GitSwitchBranch,
    CommandId::GoToSymbol,
    CommandId::ShowStatusBarItem,
    CommandId::ToggleEditorWordWrap,
    CommandId::ToggleLineNumbers,
    CommandId::ToggleCursorBlink,
    CommandId::ToggleVimMode,
    CommandId::ToggleHelixMode,
    CommandId::OpenCommandPalette,
    CommandId::PreviewImageZoomIn,
    CommandId::PreviewImageZoomOut,
    CommandId::PreviewImageResetZoom,
    CommandId::PreviewImageZoomToActualSize,
    CommandId::PreviewImageZoomToFit,
    CommandId::GitViewUncommittedChanges,
    CommandId::GitViewUnstagedChanges,
    CommandId::GitViewStagedChanges,
    CommandId::GitOpenFileDiff,
    CommandId::GitDiffBranch,
    CommandId::GitDiff,
    CommandId::GitToggleDiffBase,
    CommandId::EditorDiffClipboardWithSelection,
    CommandId::EditorSelectForCompare,
    CommandId::EditorCompareWithSelected,
    CommandId::EditorGoToHunk,
    CommandId::EditorGoToPreviousHunk,
    CommandId::GitToggleStaged,
    CommandId::GitStageAndNext,
    CommandId::GitUnstageAndNext,
    CommandId::GitStageAll,
    CommandId::GitUnstageAll,
    CommandId::EditorToggleSplitDiff,
    CommandId::GitUndoRestore,
    CommandId::GitCopySelection,
    CommandId::GitRestoreAndNext,
    CommandId::Save,
    CommandId::NewSshTab,
    CommandId::NewSftpTab,
    CommandId::FocusNextPane,
    CommandId::FocusPrevPane,
    CommandId::FocusPaneLeft,
    CommandId::FocusPaneRight,
    CommandId::FocusPaneUp,
    CommandId::FocusPaneDown,
    CommandId::TogglePaneZoom,
    CommandId::MovePaneLeft,
    CommandId::MovePaneRight,
    CommandId::MovePaneUp,
    CommandId::MovePaneDown,
    CommandId::MovePaneToNewTab,
    CommandId::CloseOtherPanes,
    CommandId::SelectTab1,
    CommandId::SelectTab2,
    CommandId::SelectTab3,
    CommandId::SelectTab4,
    CommandId::SelectTab5,
    CommandId::SelectTab6,
    CommandId::SelectTab7,
    CommandId::SelectTab8,
    CommandId::SelectTab9,
    CommandId::DebugCyclePanelDock,
    CommandId::DebugToggleDockZoom,
    CommandId::OpenKeymapJson,
    CommandId::OpenComponentGallery,
    CommandId::EditorAddCursor,
    CommandId::EditorAddCursorAbove,
    CommandId::EditorSelectNextOccurrence,
    CommandId::EditorSelectPreviousOccurrence,
    CommandId::EditorSelectAllOccurrences,
    CommandId::EditorSelectLine,
    CommandId::EditorSelectAll,
    CommandId::EditorUndoSelection,
    CommandId::EditorRedoSelection,
    CommandId::EditorNextSnippetTabstop,
    CommandId::EditorPreviousSnippetTabstop,
    CommandId::EditorGoToLineColumn,
    CommandId::EditorGoToWorkspaceSymbol,
    CommandId::EditorGoBack,
    CommandId::EditorGoForward,
    CommandId::SearchToggleSelection,
    CommandId::EditorToggleReadOnly,
    CommandId::EditorTogglePreview,
    CommandId::EditorToggleBreadcrumb,
    CommandId::EditorToggleInlayHints,
    CommandId::EditorExpandEmmetAbbreviation,
    CommandId::EditorDeleteLine,
    CommandId::EditorJoinLines,
    CommandId::EditorRewrap,
    CommandId::EditorDeleteToBeginningOfLine,
    CommandId::EditorDeleteToEndOfLine,
    CommandId::EditorDeleteToNextWordEnd,
    CommandId::EditorDeleteToPreviousWordStart,
    CommandId::EditorDeleteToNextSubwordEnd,
    CommandId::EditorDeleteToPreviousSubwordStart,
    CommandId::EditorKillRingCut,
    CommandId::EditorKillRingYank,
    CommandId::EditorShowCharacterPalette,
    CommandId::EditorFold,
    CommandId::EditorFoldAll,
    CommandId::EditorFoldAtLevel1,
    CommandId::EditorFoldAtLevel2,
    CommandId::EditorFoldAtLevel3,
    CommandId::EditorFoldAtLevel4,
    CommandId::EditorFoldAtLevel5,
    CommandId::EditorFoldAtLevel6,
    CommandId::EditorFoldAtLevel7,
    CommandId::EditorFoldAtLevel8,
    CommandId::EditorFoldAtLevel9,
    CommandId::EditorFoldRecursive,
    CommandId::EditorUnfoldAll,
    CommandId::EditorUnfoldLines,
    CommandId::EditorUnfoldRecursive,
    CommandId::EditorExpandSelection,
    CommandId::EditorShrinkSelection,
    CommandId::EditorDuplicateLines,
    CommandId::EditorDuplicateSelection,
    CommandId::EditorMoveLines,
    CommandId::EditorMoveLinesUp,
    CommandId::EditorIndent,
    CommandId::EditorOutdent,
    CommandId::EditorToggleComment,
    CommandId::EditorTranspose,
    CommandId::EditorTriggerCompletion,
    CommandId::EditorGoToDefinition,
    CommandId::EditorGoToDeclaration,
    CommandId::EditorGoToReferences,
    CommandId::EditorShowIncomingCalls,
    CommandId::EditorToggleCallHierarchyDirection,
    CommandId::EditorGoToImplementation,
    CommandId::EditorGoToTypeDefinition,
    CommandId::EditorPeekDefinition,
    CommandId::EditorRenameSymbol,
    CommandId::EditorCodeAction,
    CommandId::EditorFormatDocument,
    CommandId::EditorFormatSelection,
    CommandId::EditorOrganizeImports,
    CommandId::EditorRestartLanguageServer,
    CommandId::EditorStopLanguageServer,
    CommandId::EditorShowDiagnostics,
    CommandId::EditorNextDiagnostic,
    CommandId::EditorPreviousDiagnostic,
    CommandId::EditorNextGitChange,
    CommandId::EditorPreviousGitChange,
    CommandId::EditorOpenProjectDiff,
    CommandId::ToggleDimInactivePanes,
    CommandId::TogglePaneHighlight,
    CommandId::ToggleReduceMotion,
    CommandId::ToggleTranslucentSurfaces,
    CommandId::ToggleRelativeLineNumbers,
    CommandId::ToggleIndentGuides,
    CommandId::ToggleStickyContext,
    CommandId::ToggleFormatOnSave,
    CommandId::ToggleAutoSave,
    CommandId::ToggleGitGutter,
    CommandId::ToggleErrorLens,
    CommandId::ToggleTrimTrailingWhitespace,
    CommandId::ToggleBracketMatching,
    CommandId::ToggleGitBlame,
    CommandId::ToggleDiagnostics,
    CommandId::ToggleSemanticTokens,
    CommandId::ToggleCopyOnSelect,
    CommandId::ToggleRightClickPastes,
    CommandId::ToggleTerminalBell,
    CommandId::ToggleConfirmCloseTerminalTab,
    CommandId::ChangeUiDensity,
    CommandId::ChangeTerminalCursorStyle,
    CommandId::EditorChangeLanguage,
    CommandId::TerminalCopySelection,
    CommandId::TerminalPaste,
    CommandId::TerminalScrollToTop,
    CommandId::TerminalScrollToBottom,
    CommandId::TerminalReset,
    CommandId::RestartTerminalShell,
    CommandId::TerminalScrollPageUp,
    CommandId::TerminalScrollPageDown,
    CommandId::TerminalScrollLineUp,
    CommandId::TerminalScrollLineDown,
    CommandId::TerminalPasteText,
    CommandId::TerminalShowCharacterPalette,
    CommandId::TerminalRename,
    CommandId::TerminalRecoverBackgroundSessions,
    CommandId::TerminalQuitAndStopAllSessions,
    CommandId::TerminalRestartBackgroundHost,
    CommandId::TerminalManage,
    CommandId::ForwardsNew,
    CommandId::ForwardsStartSaved,
    CommandId::ForwardsStop,
    CommandId::ForwardsStopAll,
    CommandId::ForwardsManage,
    CommandId::JumpEditRoute,
    CommandId::OpenSshVia,
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_names_are_unique_and_round_trip() {
        let mut seen = std::collections::HashSet::new();
        for id in BUILTIN {
            assert!(!id.0.is_empty());
            assert!(seen.insert(id.0), "duplicate action name {}", id.0);
            assert_eq!(CommandId::from_action_name(id.0), Some(*id));
        }
        assert_eq!(builtin_index().len(), BUILTIN.len());
    }

    /// `namespace::PascalCase`, i.e. `^[a-z_]+::[A-Z][A-Za-z0-9]*$` (ADR 0029).
    fn is_conforming(name: &str) -> bool {
        let Some((ns, action)) = name.split_once("::") else {
            return false;
        };
        !ns.is_empty()
            && ns.chars().all(|c| c.is_ascii_lowercase() || c == '_')
            && action.starts_with(|c: char| c.is_ascii_uppercase())
            && action.chars().all(|c| c.is_ascii_alphanumeric())
    }

    #[test]
    fn every_builtin_id_is_namespace_pascal_case() {
        for id in BUILTIN {
            assert!(is_conforming(id.0), "non-conforming id {}", id.0);
        }
        for (legacy, id) in LEGACY_ALIASES {
            assert!(is_conforming(id.0), "alias target {} not conforming", id.0);
            assert!(
                !is_conforming(legacy) || *legacy != id.0,
                "no-op alias {legacy}"
            );
        }
    }

    #[test]
    fn constant_prefix_matches_the_id_namespace() {
        // Constants whose name starts with a namespace word must live in it.
        let mut namespaces: std::collections::BTreeSet<&str> = BUILTIN
            .iter()
            .filter_map(|id| id.0.split_once("::"))
            .map(|(n, _)| n)
            .collect();
        namespaces.extend(["diff", "image_viewer", "zed"]); // stale namespaces
        let pascal = |ns: &str| -> String {
            ns.split('_')
                .map(|w| w[..1].to_uppercase() + &w[1..])
                .collect()
        };
        for line in include_str!("command_id.rs").lines() {
            let Some(rest) = line.trim().strip_prefix("pub const ") else {
                continue;
            };
            let Some((name, tail)) = rest.split_once(": Self = ") else {
                continue;
            };
            let Some(id) = tail.trim().strip_prefix("Self(\"") else {
                continue;
            };
            let id_ns = id.split("::").next().unwrap();
            for ns in &namespaces {
                if name.starts_with(&pascal(ns)) {
                    assert_eq!(
                        *ns, id_ns,
                        "constant {name} has prefix of `{ns}` but id {id}"
                    );
                }
            }
        }
    }

    #[test]
    fn legacy_aliases_resolve_to_the_new_ids() {
        assert!(!LEGACY_ALIASES.is_empty());
        let mut seen = std::collections::HashSet::new();
        for (legacy, id) in LEGACY_ALIASES {
            assert!(seen.insert(*legacy), "duplicate alias {legacy}");
            assert!(
                BUILTIN.contains(id),
                "alias {legacy} targets non-builtin {}",
                id.0
            );
            assert!(
                !builtin_index().contains_key(legacy),
                "alias {legacy} shadows a built-in"
            );
            assert_eq!(CommandId::from_action_name(legacy), Some(*id));
            assert_eq!(canonical_action_name(legacy), Some(id.0));
            assert!(!known_action_names().contains(legacy));
        }
        for (old, new) in [
            ("editor.add-cursor", "editor::AddCursor"),
            ("editor.fold-at-level-3", "editor::FoldAtLevel3"),
            ("editor.go-to-line-column", "editor::GoToLineColumn"),
            ("zed::OpenKeymap", "keymap::OpenKeymap"),
            ("connections::OpenHosts", "settings::OpenHosts"),
            ("image_viewer::ZoomToFit", "editor::PreviewImageZoomToFit"),
            ("diff::CopySelection", "git::CopySelection"),
        ] {
            assert_eq!(canonical_action_name(old), Some(new));
        }
    }

    #[test]
    fn owner_defined_ids_need_no_core_change() {
        const OWNED: CommandId = CommandId::new("example::Owned");
        assert_eq!(OWNED.action_name(), "example::Owned");
        assert_eq!(CommandId::from_action_name("example::Owned"), None);
    }
}
