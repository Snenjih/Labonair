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

/// Legacy action names that stay readable in existing user keymaps / recents
/// but must never become palette rows. Removal condition: drop an entry once
/// the keymap migrator (`settings::legacy_migrations`) rewrites it on load.
const LEGACY_ALIASES: &[(&str, CommandId)] = &[
    ("settings::OpenShortcuts", CommandId::OpenKeymapJson),
    ("connections::OpenHostSettings", CommandId::OpenHosts),
    ("connections::NewSshConnection", CommandId::NewSshTab),
    ("connections::NewQuickSsh", CommandId::NewSshTab),
    ("connections::Connect", CommandId::NewSshTab),
    ("connections::OpenSftp", CommandId::NewSftpTab),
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
    pub const OpenHosts: Self = Self("connections::OpenHosts");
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
    pub const PreviewImageZoomIn: Self = Self("image_viewer::ZoomIn");
    pub const PreviewImageZoomOut: Self = Self("image_viewer::ZoomOut");
    pub const PreviewImageResetZoom: Self = Self("image_viewer::ResetZoom");
    pub const PreviewImageZoomToActualSize: Self = Self("image_viewer::ZoomToActualSize");
    pub const PreviewImageZoomToFit: Self = Self("image_viewer::ZoomToFit");
    pub const GitViewUncommittedChanges: Self = Self("git::ViewUncommittedChanges");
    pub const GitViewUnstagedChanges: Self = Self("git::ViewUnstagedChanges");
    pub const GitViewStagedChanges: Self = Self("git::ViewStagedChanges");
    pub const GitOpenFileDiff: Self = Self("git::OpenFileDiff");
    pub const GitDiffBranch: Self = Self("git::DiffBranch");
    pub const GitDiff: Self = Self("git::Diff");
    pub const GitToggleDiffBase: Self = Self("git::ToggleDiffBase");
    pub const DiffClipboardWithSelection: Self = Self("editor::DiffClipboardWithSelection");
    pub const DiffSelectForCompare: Self = Self("editor::SelectForCompare");
    pub const DiffCompareWithSelected: Self = Self("editor::CompareWithSelected");
    pub const DiffGoToHunk: Self = Self("editor::GoToHunk");
    pub const DiffGoToPreviousHunk: Self = Self("editor::GoToPreviousHunk");
    pub const DiffToggleStaged: Self = Self("git::ToggleStaged");
    pub const DiffStageAndNext: Self = Self("git::StageAndNext");
    pub const DiffUnstageAndNext: Self = Self("git::UnstageAndNext");
    pub const DiffStageAll: Self = Self("git::StageAll");
    pub const DiffUnstageAll: Self = Self("git::UnstageAll");
    pub const DiffToggleSplit: Self = Self("editor::ToggleSplitDiff");
    pub const DiffUndoRestore: Self = Self("git::UndoRestore");
    pub const DiffCopySelection: Self = Self("diff::CopySelection");
    pub const DiffRestoreAndNext: Self = Self("git::RestoreAndNext");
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
    pub const OpenKeymapJson: Self = Self("zed::OpenKeymap");
    pub const OpenComponentGallery: Self = Self("debug::OpenComponentGallery");
    pub const EditorAddCursor: Self = Self("editor.add-cursor");
    pub const EditorAddCursorAbove: Self = Self("editor.add-cursor-above");
    pub const EditorSelectNextOccurrence: Self = Self("editor.select-next-occurrence");
    pub const EditorSelectPreviousOccurrence: Self = Self("editor.select-previous-occurrence");
    pub const EditorSelectAllOccurrences: Self = Self("editor.select-all-occurrences");
    pub const EditorSelectLine: Self = Self("editor.select-line");
    pub const EditorSelectAll: Self = Self("editor.select-all");
    pub const EditorUndoSelection: Self = Self("editor.undo-selection");
    pub const EditorRedoSelection: Self = Self("editor.redo-selection");
    pub const EditorNextSnippetTabstop: Self = Self("editor.next-snippet-tabstop");
    pub const EditorPreviousSnippetTabstop: Self = Self("editor.previous-snippet-tabstop");
    pub const EditorGoToLineColumn: Self = Self("editor.go-to-line-column");
    pub const EditorGoToWorkspaceSymbol: Self = Self("editor.go-to-workspace-symbol");
    pub const EditorGoBack: Self = Self("editor.go-back");
    pub const EditorGoForward: Self = Self("editor.go-forward");
    pub const EditorToggleSearchSelection: Self = Self("search::ToggleSelection");
    pub const EditorToggleReadOnly: Self = Self("editor.toggle-read-only");
    pub const EditorTogglePreview: Self = Self("editor::TogglePreview");
    pub const EditorToggleBreadcrumb: Self = Self("editor.toggle-breadcrumb");
    pub const EditorToggleInlayHints: Self = Self("editor.toggle-inlay-hints");
    pub const EditorExpandEmmetAbbreviation: Self = Self("editor.expand-emmet-abbreviation");
    pub const EditorDeleteLine: Self = Self("editor.delete-line");
    pub const EditorJoinLines: Self = Self("editor.join-lines");
    pub const EditorRewrap: Self = Self("editor.rewrap");
    pub const EditorDeleteToBeginningOfLine: Self = Self("editor.delete-to-beginning-of-line");
    pub const EditorDeleteToEndOfLine: Self = Self("editor.delete-to-end-of-line");
    pub const EditorDeleteToNextWordEnd: Self = Self("editor.delete-to-next-word-end");
    pub const EditorDeleteToPreviousWordStart: Self = Self("editor.delete-to-previous-word-start");
    pub const EditorDeleteToNextSubwordEnd: Self = Self("editor.delete-to-next-subword-end");
    pub const EditorDeleteToPreviousSubwordStart: Self =
        Self("editor.delete-to-previous-subword-start");
    pub const EditorKillRingCut: Self = Self("editor.kill-ring-cut");
    pub const EditorKillRingYank: Self = Self("editor.kill-ring-yank");
    pub const EditorShowCharacterPalette: Self = Self("editor.show-character-palette");
    pub const EditorFold: Self = Self("editor.fold");
    pub const EditorFoldAll: Self = Self("editor.fold-all");
    pub const EditorFoldAtLevel1: Self = Self("editor.fold-at-level-1");
    pub const EditorFoldAtLevel2: Self = Self("editor.fold-at-level-2");
    pub const EditorFoldAtLevel3: Self = Self("editor.fold-at-level-3");
    pub const EditorFoldAtLevel4: Self = Self("editor.fold-at-level-4");
    pub const EditorFoldAtLevel5: Self = Self("editor.fold-at-level-5");
    pub const EditorFoldAtLevel6: Self = Self("editor.fold-at-level-6");
    pub const EditorFoldAtLevel7: Self = Self("editor.fold-at-level-7");
    pub const EditorFoldAtLevel8: Self = Self("editor.fold-at-level-8");
    pub const EditorFoldAtLevel9: Self = Self("editor.fold-at-level-9");
    pub const EditorFoldRecursive: Self = Self("editor.fold-recursive");
    pub const EditorUnfoldAll: Self = Self("editor.unfold-all");
    pub const EditorUnfoldLines: Self = Self("editor.unfold-lines");
    pub const EditorUnfoldRecursive: Self = Self("editor.unfold-recursive");
    pub const EditorExpandSelection: Self = Self("editor.expand-selection");
    pub const EditorShrinkSelection: Self = Self("editor.shrink-selection");
    pub const EditorDuplicateLines: Self = Self("editor.duplicate-lines");
    pub const EditorDuplicateSelection: Self = Self("editor.duplicate-selection");
    pub const EditorMoveLines: Self = Self("editor.move-lines");
    pub const EditorMoveLinesUp: Self = Self("editor.move-lines-up");
    pub const EditorIndent: Self = Self("editor.indent");
    pub const EditorOutdent: Self = Self("editor.outdent");
    pub const EditorToggleComment: Self = Self("editor.toggle-comment");
    pub const EditorTranspose: Self = Self("editor.transpose");
    pub const EditorTriggerCompletion: Self = Self("editor.trigger-completion");
    pub const EditorGoToDefinition: Self = Self("editor.go-to-definition");
    pub const EditorGoToDeclaration: Self = Self("editor.go-to-declaration");
    pub const EditorGoToReferences: Self = Self("editor.go-to-references");
    pub const EditorShowIncomingCalls: Self = Self("editor.show-incoming-calls");
    pub const EditorToggleCallHierarchyDirection: Self =
        Self("editor.toggle-call-hierarchy-direction");
    pub const EditorGoToImplementation: Self = Self("editor.go-to-implementation");
    pub const EditorGoToTypeDefinition: Self = Self("editor.go-to-type-definition");
    pub const EditorPeekDefinition: Self = Self("editor.peek-definition");
    pub const EditorRenameSymbol: Self = Self("editor.rename-symbol");
    pub const EditorCodeAction: Self = Self("editor.code-action");
    pub const EditorFormatDocument: Self = Self("editor.format-document");
    pub const EditorFormatSelection: Self = Self("editor.format-selection");
    pub const EditorOrganizeImports: Self = Self("editor.organize-imports");
    pub const EditorRestartLanguageServer: Self = Self("editor.restart-language-server");
    pub const EditorStopLanguageServer: Self = Self("editor.stop-language-server");
    pub const EditorShowDiagnostics: Self = Self("editor.show-diagnostics");
    pub const EditorNextDiagnostic: Self = Self("editor.next-diagnostic");
    pub const EditorPreviousDiagnostic: Self = Self("editor.previous-diagnostic");
    pub const EditorNextGitChange: Self = Self("editor.next-git-change");
    pub const EditorPreviousGitChange: Self = Self("editor.previous-git-change");
    pub const EditorOpenProjectDiff: Self = Self("editor.open-project-diff");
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
    CommandId::DiffClipboardWithSelection,
    CommandId::DiffSelectForCompare,
    CommandId::DiffCompareWithSelected,
    CommandId::DiffGoToHunk,
    CommandId::DiffGoToPreviousHunk,
    CommandId::DiffToggleStaged,
    CommandId::DiffStageAndNext,
    CommandId::DiffUnstageAndNext,
    CommandId::DiffStageAll,
    CommandId::DiffUnstageAll,
    CommandId::DiffToggleSplit,
    CommandId::DiffUndoRestore,
    CommandId::DiffCopySelection,
    CommandId::DiffRestoreAndNext,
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
    CommandId::EditorToggleSearchSelection,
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

    #[test]
    fn owner_defined_ids_need_no_core_change() {
        const OWNED: CommandId = CommandId::new("example::Owned");
        assert_eq!(OWNED.action_name(), "example::Owned");
        assert_eq!(CommandId::from_action_name("example::Owned"), None);
    }
}
