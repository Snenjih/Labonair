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

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::{Mutex, OnceLock, PoisonError};

/// A runtime command name that is not `user::Name` or `ext_<id>::Name`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandNameError(pub String);

impl fmt::Display for CommandNameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "`{}` is not a `user::Name` or `ext_<id>::Name` command name",
            self.0
        )
    }
}

impl std::error::Error for CommandNameError {}

/// Whether `name` is a well-formed id in a runtime namespace (ADR 0029 shape).
pub fn is_runtime_action_name(name: &str) -> bool {
    let Some((namespace, action)) = name.split_once("::") else {
        return false;
    };
    let runtime = namespace == "user"
        || namespace.strip_prefix("ext_").is_some_and(|id| {
            !id.is_empty() && id.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
        });
    runtime
        && action.starts_with(|c: char| c.is_ascii_uppercase())
        && action.bytes().all(|b| b.is_ascii_alphanumeric())
}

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

    /// Id of a runtime-defined command (`user::Name`, `ext_<id>::Name`). The
    /// name is leaked once per unique value and reused afterwards, so reloads
    /// do not grow memory (ADR 0034).
    pub fn intern(name: &str) -> Result<Self, CommandNameError> {
        if !is_runtime_action_name(name) {
            return Err(CommandNameError(name.to_string()));
        }
        static NAMES: OnceLock<Mutex<HashSet<&'static str>>> = OnceLock::new();
        // The set only ever gains complete entries, so a poisoned lock is safe.
        let mut names = NAMES
            .get_or_init(Mutex::default)
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(existing) = names.get(name) {
            return Ok(Self(existing));
        }
        let leaked: &'static str = Box::leak(name.to_string().into_boxed_str());
        names.insert(leaked);
        Ok(Self(leaked))
    }

    /// The persisted action name (also the keymap action string).
    pub const fn action_name(self) -> &'static str {
        self.0
    }

    /// Resolve a persisted name to a built-in id, including legacy aliases.
    /// Owner-defined ids are not listed here; resolve those against the
    /// [`crate::CommandRegistry`] (by [`canonical_action_name`]) instead.
    pub fn from_action_name(name: &str) -> Option<Self> {
        builtin_index().get(canonical_action_name(name)?).copied()
    }
}

/// Legacy action names (ADR 0029) that stay readable in existing user keymaps,
/// recents and learning history but must never become palette rows. Each maps
/// to the id that replaced it; writers always emit the new name. Removal
/// condition: see ADR 0029 (two minor releases after the rename, revisit
/// 2027-06-01).
const LEGACY_ALIASES: &[(&str, &str)] = &[
    ("settings::OpenShortcuts", "keymap::OpenKeymap"),
    ("connections::OpenHostSettings", "settings::OpenHosts"),
    ("connections::NewSshConnection", "tab::NewSsh"),
    ("connections::NewQuickSsh", "tab::NewSsh"),
    ("connections::Connect", "tab::NewSsh"),
    ("connections::OpenSftp", "tab::NewSftp"),
    // ADR 0029 renames.
    ("editor.add-cursor", "editor::AddCursor"),
    ("editor.add-cursor-above", "editor::AddCursorAbove"),
    (
        "editor.select-next-occurrence",
        "editor::SelectNextOccurrence",
    ),
    (
        "editor.select-previous-occurrence",
        "editor::SelectPreviousOccurrence",
    ),
    (
        "editor.select-all-occurrences",
        "editor::SelectAllOccurrences",
    ),
    ("editor.select-line", "editor::SelectLine"),
    ("editor.select-all", "editor::SelectAll"),
    ("editor.undo-selection", "editor::UndoSelection"),
    ("editor.redo-selection", "editor::RedoSelection"),
    ("editor.next-snippet-tabstop", "editor::NextSnippetTabstop"),
    (
        "editor.previous-snippet-tabstop",
        "editor::PreviousSnippetTabstop",
    ),
    ("editor.go-to-line-column", "editor::GoToLineColumn"),
    (
        "editor.go-to-workspace-symbol",
        "editor::GoToWorkspaceSymbol",
    ),
    ("editor.go-back", "editor::GoBack"),
    ("editor.go-forward", "editor::GoForward"),
    ("editor.toggle-read-only", "editor::ToggleReadOnly"),
    ("editor.toggle-breadcrumb", "editor::ToggleBreadcrumb"),
    ("editor.toggle-inlay-hints", "editor::ToggleInlayHints"),
    (
        "editor.expand-emmet-abbreviation",
        "editor::ExpandEmmetAbbreviation",
    ),
    ("editor.delete-line", "editor::DeleteLine"),
    ("editor.join-lines", "editor::JoinLines"),
    ("editor.rewrap", "editor::Rewrap"),
    (
        "editor.delete-to-beginning-of-line",
        "editor::DeleteToBeginningOfLine",
    ),
    ("editor.delete-to-end-of-line", "editor::DeleteToEndOfLine"),
    (
        "editor.delete-to-next-word-end",
        "editor::DeleteToNextWordEnd",
    ),
    (
        "editor.delete-to-previous-word-start",
        "editor::DeleteToPreviousWordStart",
    ),
    (
        "editor.delete-to-next-subword-end",
        "editor::DeleteToNextSubwordEnd",
    ),
    (
        "editor.delete-to-previous-subword-start",
        "editor::DeleteToPreviousSubwordStart",
    ),
    ("editor.kill-ring-cut", "editor::KillRingCut"),
    ("editor.kill-ring-yank", "editor::KillRingYank"),
    (
        "editor.show-character-palette",
        "editor::ShowCharacterPalette",
    ),
    ("editor.fold", "editor::Fold"),
    ("editor.fold-all", "editor::FoldAll"),
    ("editor.fold-at-level-1", "editor::FoldAtLevel1"),
    ("editor.fold-at-level-2", "editor::FoldAtLevel2"),
    ("editor.fold-at-level-3", "editor::FoldAtLevel3"),
    ("editor.fold-at-level-4", "editor::FoldAtLevel4"),
    ("editor.fold-at-level-5", "editor::FoldAtLevel5"),
    ("editor.fold-at-level-6", "editor::FoldAtLevel6"),
    ("editor.fold-at-level-7", "editor::FoldAtLevel7"),
    ("editor.fold-at-level-8", "editor::FoldAtLevel8"),
    ("editor.fold-at-level-9", "editor::FoldAtLevel9"),
    ("editor.fold-recursive", "editor::FoldRecursive"),
    ("editor.unfold-all", "editor::UnfoldAll"),
    ("editor.unfold-lines", "editor::UnfoldLines"),
    ("editor.unfold-recursive", "editor::UnfoldRecursive"),
    ("editor.expand-selection", "editor::ExpandSelection"),
    ("editor.shrink-selection", "editor::ShrinkSelection"),
    ("editor.duplicate-lines", "editor::DuplicateLines"),
    ("editor.duplicate-selection", "editor::DuplicateSelection"),
    ("editor.move-lines", "editor::MoveLines"),
    ("editor.move-lines-up", "editor::MoveLinesUp"),
    ("editor.indent", "editor::Indent"),
    ("editor.outdent", "editor::Outdent"),
    ("editor.toggle-comment", "editor::ToggleComment"),
    ("editor.transpose", "editor::Transpose"),
    ("editor.trigger-completion", "editor::TriggerCompletion"),
    ("editor.go-to-definition", "editor::GoToDefinition"),
    ("editor.go-to-declaration", "editor::GoToDeclaration"),
    ("editor.go-to-references", "editor::GoToReferences"),
    ("editor.show-incoming-calls", "editor::ShowIncomingCalls"),
    (
        "editor.toggle-call-hierarchy-direction",
        "editor::ToggleCallHierarchyDirection",
    ),
    ("editor.go-to-implementation", "editor::GoToImplementation"),
    ("editor.go-to-type-definition", "editor::GoToTypeDefinition"),
    ("editor.peek-definition", "editor::PeekDefinition"),
    ("editor.rename-symbol", "editor::RenameSymbol"),
    ("editor.code-action", "editor::CodeAction"),
    ("editor.format-document", "editor::FormatDocument"),
    ("editor.format-selection", "editor::FormatSelection"),
    ("editor.organize-imports", "editor::OrganizeImports"),
    (
        "editor.restart-language-server",
        "editor::RestartLanguageServer",
    ),
    ("editor.stop-language-server", "editor::StopLanguageServer"),
    ("editor.show-diagnostics", "editor::ShowDiagnostics"),
    ("editor.next-diagnostic", "editor::NextDiagnostic"),
    ("editor.previous-diagnostic", "editor::PreviousDiagnostic"),
    ("editor.next-git-change", "editor::NextGitChange"),
    ("editor.previous-git-change", "editor::PreviousGitChange"),
    ("editor.open-project-diff", "editor::OpenProjectDiff"),
    ("image_viewer::ZoomIn", "editor::PreviewImageZoomIn"),
    ("image_viewer::ZoomOut", "editor::PreviewImageZoomOut"),
    ("image_viewer::ResetZoom", "editor::PreviewImageResetZoom"),
    (
        "image_viewer::ZoomToActualSize",
        "editor::PreviewImageZoomToActualSize",
    ),
    ("image_viewer::ZoomToFit", "editor::PreviewImageZoomToFit"),
    ("diff::CopySelection", "git::CopySelection"),
    ("zed::OpenKeymap", "keymap::OpenKeymap"),
    ("connections::OpenHosts", "settings::OpenHosts"),
];

fn builtin_index() -> &'static HashMap<&'static str, CommandId> {
    static INDEX: OnceLock<HashMap<&'static str, CommandId>> = OnceLock::new();
    INDEX.get_or_init(|| BUILTIN.iter().map(|id| (id.0, *id)).collect())
}

/// Return the canonical action name for a persisted action, including legacy
/// aliases that must remain readable but must never become palette rows. The
/// target may be an owner-defined id that core does not know; callers resolve
/// it against the live registry.
pub fn canonical_action_name(name: &str) -> Option<&'static str> {
    if let Some(id) = builtin_index().get(name) {
        return Some(id.0);
    }
    LEGACY_ALIASES
        .iter()
        .find(|(legacy, _)| *legacy == name)
        .map(|(_, new)| *new)
}

/// Names accepted while validating existing user keymaps. Compatibility names
/// are deliberately separate from [`known_action_names`] so they cannot be
/// presented as discoverable commands.
pub fn compatibility_action_names() -> std::collections::BTreeSet<&'static str> {
    LEGACY_ALIASES
        .iter()
        .map(|(name, _)| *name)
        .chain(REMOVED_ACTIONS.iter().copied())
        .collect()
}

/// Commands that no longer exist. Old keymaps naming them stay valid; the
/// binding does nothing. Same removal condition as [`LEGACY_ALIASES`].
const REMOVED_ACTIONS: &[&str] = &["view::ToggleZenModeHeader"];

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
    pub const SearchToggleSelection: Self = Self("search::ToggleSelection");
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
    CommandId::SearchToggleSelection,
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
        for (legacy, new) in LEGACY_ALIASES {
            assert!(is_conforming(new), "alias target {new} not conforming");
            assert!(
                !is_conforming(legacy) || legacy != new,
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
        for (legacy, new) in LEGACY_ALIASES {
            assert!(seen.insert(*legacy), "duplicate alias {legacy}");
            assert!(
                !builtin_index().contains_key(legacy),
                "alias {legacy} shadows a built-in"
            );
            assert_eq!(canonical_action_name(legacy), Some(*new));
            // Owner-defined targets (e.g. `editor::*`) are verified by the
            // owner crate against its provider; built-in ones resolve here.
            if let Some(id) = builtin_index().get(new) {
                assert_eq!(CommandId::from_action_name(legacy), Some(*id));
            } else {
                assert_eq!(CommandId::from_action_name(legacy), None);
            }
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

    /// Ratchet (ADR 0018/0030): built-in constants only ever decrease. Do not
    /// add a core constant; define the id in the owning crate and, when
    /// migrating one out, lower this number.
    #[test]
    fn builtin_constant_count_only_decreases() {
        const MAX_BUILTIN_CONSTANTS: usize = 158;
        assert!(
            BUILTIN.len() <= MAX_BUILTIN_CONSTANTS,
            "core gained built-in command ids ({} > {MAX_BUILTIN_CONSTANTS}); define new ids in the owner crate",
            BUILTIN.len()
        );
        let defined = include_str!("command_id.rs")
            .lines()
            .filter(|l| l.trim().starts_with("pub const ") && l.contains(": Self ="))
            .count();
        assert!(defined <= MAX_BUILTIN_CONSTANTS, "{defined} constants");
    }

    #[test]
    fn owner_defined_ids_need_no_core_change() {
        const OWNED: CommandId = CommandId::new("example::Owned");
        assert_eq!(OWNED.action_name(), "example::Owned");
        assert_eq!(CommandId::from_action_name("example::Owned"), None);
    }
}
