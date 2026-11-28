// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Workspace-level DiffView (`docs/parity/diff-view-spec.md`).
//!
//! One scrolling document lists every changed file: a file header (fold,
//! stage checkbox, icon, name, directory, `+N −M`, Open File), then its hunks
//! with line numbers, row tints, word diff and — on hover — the hunk controls
//! (Stage / Unstage / Restore). A toolbar carries the diff stat, hunk
//! navigation, stage actions, Commit and the Unified / Split switch.
//!
//! The Source-Control panel emits a [`ProjectDiffRequest`] whose
//! [`DiffSource`] decides where the base text comes from:
//!
//! * [`DiffSource::WorkingTree`] — per file the *staged* (index↔HEAD) and
//!   *unstaged* (worktree↔index) patches are merged into one section, each hunk
//!   tagged with its stage state; hunks can be staged, unstaged and restored.
//! * [`DiffSource::Commit`] / [`DiffSource::Stash`] / [`DiffSource::Branch`] —
//!   one whole patch, split per file, rendered read-only.
//!
//! Presentation data (ordering, numbering, word diff, split alignment, hunk
//! navigation, patch building) lives in `labonair_editor::diff_document`; this
//! file only loads, paints and routes actions.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::prelude::FluentBuilder;
use gpui::{
    canvas, combine_highlights, div, list, pattern_slash, percentage, px, Animation,
    AnimationExt as _, App, ClickEvent, Context, Entity, FocusHandle, Focusable, HighlightStyle,
    Hsla, InteractiveElement, IntoElement, ListAlignment, ListOffset, ListSizingBehavior,
    ListState, ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, StyledText,
    Transformation, Window,
};
use labonair_editor::conflict::Resolution;
use labonair_editor::diff_document::{
    hunk_context, DiffDocument, DiffLine, DiffStyle, ExpandKey, Expansion, FileInput, FileKind,
    FlatRow, HunkId, HunkOperation, HunkStage, HunkView, LineKind,
};
use labonair_editor::unified::{parse_diff_hunks, regroup_full_context, FileDiff};
use labonair_editor_ui::EditorPalette;
use labonair_git::GitService;
use labonair_notifications::{notification_center, notify_err, Notification};
use labonair_panel::{DiffSource, ProjectDiffFile, ProjectDiffRequest};
use labonair_settings::{
    enqueue_user_settings_write, EditorSettings, Settings as _, SettingsStore,
};
use labonair_ui_kit::{
    button, button_disabled, checkbox, context_menu, file_icon_path, icon_button_builder, svg_path,
    ButtonSize, ButtonVariant, IconName, MenuItem, Palette, Tooltip,
};
use tokio::runtime::Handle as TokioHandle;

use crate::theme::ThemeStore;
use labonair_theme::FontRole;

type OpenFileHook = Rc<dyn Fn(String, &mut Window, &mut App)>;
type CommitHook = Rc<dyn Fn(&mut Window, &mut App)>;
type CloseHook = Rc<dyn Fn(&mut Window, &mut App)>;
type ToolbarAction = Box<dyn Fn(&mut ProjectDiffView, &mut Context<ProjectDiffView>)>;

/// Height of a conflict-block header row.
const HUNK_H: f32 = 24.0;
/// Height of the excerpt separator: with the enclosing symbol / as a plain gap.
const SEP_H: f32 = 22.0;
const GAP_H: f32 = 8.0;
/// Width of the gutter slot that carries the expand arrows, and of the
/// change marker at the gutter's outer edge.
const ARROW_W: f32 = 20.0;
const MARKER_W: f32 = 4.0;
/// Height of a file header block.
const FILE_H: f32 = 32.0;
/// Width of one line-number column.
const NUM_W: f32 = 44.0;
/// Fallbacks for `editorDiffExcerptContextLines` / `editorDiffExpandExcerptLines`.
const DEFAULT_CONTEXT_LINES: usize = 2;
const DEFAULT_EXPAND_LINES: usize = 5;
/// Fallback for `editorMinimumSplitDiffWidth` when settings are unavailable.
const DEFAULT_MIN_SPLIT_COLUMNS: f32 = 100.0;

/// The hunk the last restore discarded, kept so it can be re-applied.
#[derive(Debug, Clone)]
struct LastRestore {
    path: String,
    patch: String,
    staged: bool,
}

/// Keyboard / command-palette operations on the DiffView (spec §8).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffAction {
    GoToHunk,
    GoToPreviousHunk,
    ToggleStaged,
    StageAndNext,
    UnstageAndNext,
    StageAll,
    UnstageAll,
    ToggleSplit,
    UndoRestore,
    RestoreAndNext,
    CopySelection,
}

/// The file whose header has scrolled above the viewport and must stay pinned
/// (spec §3 "Sticky"): the owner of the top visible row, unless that row is
/// the file's own header.
fn sticky_file(rows: &[FlatRow], top_row: usize) -> Option<usize> {
    let top_row = top_row.min(rows.len().checked_sub(1)?);
    if matches!(rows[top_row], FlatRow::File(_)) {
        return None;
    }
    rows[..top_row].iter().rev().find_map(|row| match row {
        FlatRow::File(file) => Some(*file),
        _ => None,
    })
}

/// Resolve which file a [`ProjectDiffRequest`] should focus: the requested path
/// if it is in the set, otherwise the first file (so a bare "View Diff" always
/// lands somewhere). Pure — unit-tested below.
pub fn resolve_selection(files: &[ProjectDiffFile], requested: Option<&str>) -> Option<String> {
    requested
        .filter(|p| files.iter().any(|f| f.path == *p))
        .map(str::to_string)
        .or_else(|| files.first().map(|f| f.path.clone()))
}

#[derive(Clone, Copy)]
struct Colors {
    bg: Hsla,
    fg: Hsla,
    muted: Hsla,
    border: Hsla,
    card: Hsla,
    accent: Hsla,
    success: Hsla,
    error: Hsla,
    warning: Hsla,
}

/// Everything a row needs to paint, shared by reference across the frame.
struct RowCtx {
    c: Colors,
    palette: Palette,
    syntax: EditorPalette,
    diff: labonair_theme::DiffHunkColors,
    surface: labonair_theme::DiffSurface,
    /// Code row height and font size, from the editor's font settings.
    line_h: f32,
    font_px: f32,
    /// Lines one expand arrow reveals (tooltip text).
    expand_lines: usize,
    doc: Rc<DiffDocument>,
    rows: Rc<Vec<FlatRow>>,
    folded: HashSet<String>,
    cursor: Option<HunkId>,
    confirm_restore: Option<HunkId>,
    busy: bool,
    /// Selected row range (inclusive), and its fill.
    selection: Option<(usize, usize)>,
    word_diff: bool,
    can_stage: bool,
    /// `editorDiffHunkStyle`: staged hunks hollow (default) or unstaged ones.
    staged_hollow: bool,
    /// `editorDiffShowStageRestoreButtons`.
    show_stage_restore: bool,
    /// The Staged diff offers Unstage only, no Restore (spec §5).
    can_restore: bool,
    icon_theme: labonair_theme::IconThemeContent,
    view: Entity<ProjectDiffView>,
}

/// Notifications the DiffView sends to its host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectDiffEvent {
    /// The user moved the cursor into a hunk of this repo-relative file
    /// (spec §9: the Git panel follows).
    CursorFile(String),
}

impl gpui::EventEmitter<ProjectDiffEvent> for ProjectDiffView {}

pub struct ProjectDiffView {
    theme: Entity<ThemeStore>,
    git: Arc<dyn GitService>,
    tokio: TokioHandle,
    focus: FocusHandle,

    repo_root: Option<String>,
    session_id: Option<String>,
    source: DiffSource,
    files: Vec<ProjectDiffFile>,
    /// The user's chosen layout; see [`Self::effective_style`].
    style: DiffStyle,
    /// `true` while the container is narrower than the split minimum.
    too_narrow_for_split: bool,
    last_width: Option<f32>,
    last_em: f32,
    /// `editorMinimumSplitDiffWidth`, in editor columns (0 = never suspend).
    min_split_columns: f32,
    /// `editorDiffExcerptContextLines` / `editorDiffExpandExcerptLines`.
    context_lines: usize,
    expand_lines: usize,
    /// `editorDiffCollapseUntracked`: auto-fold untracked files.
    collapse_untracked: bool,
    /// Context revealed beyond the base excerpt, per hunk.
    expansions: HashMap<ExpandKey, Expansion>,
    /// Single-file diffs: show the whole file instead of only the changes.
    show_full_file: bool,

    doc: Rc<DiffDocument>,
    rows: Rc<Vec<FlatRow>>,
    list: ListState,
    folded: HashSet<String>,
    /// Paths already seen, so only a file's *first* appearance auto-folds it.
    known_files: HashSet<String>,
    cursor: Option<HunkId>,
    confirm_restore: Option<HunkId>,
    last_restore: Option<LastRestore>,
    /// Row selection (anchor, head) as indices into `rows`.
    selection: Option<(usize, usize)>,
    pending_scroll: Option<String>,
    /// File whose header is currently pinned over the list.
    sticky: Option<usize>,

    /// Author / date / message block of a Commit source.
    commit_header: Option<labonair_git::CommitHeader>,
    /// Branches offered by the "Base" picker of a Since diff.
    branch_names: Vec<String>,
    base_menu: Option<gpui::Point<gpui::Pixels>>,
    loading: bool,
    busy: bool,
    /// Generation guard so a slow response for a previous load cannot
    /// overwrite a newer one.
    gen: u64,

    on_open_file: Option<OpenFileHook>,
    on_commit: Option<CommitHook>,
    on_close: Option<CloseHook>,
}

impl ProjectDiffView {
    pub fn new(
        theme: Entity<ThemeStore>,
        git: Arc<dyn GitService>,
        tokio: TokioHandle,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&theme, |_, _, cx| cx.notify()).detach();
        if cx.has_global::<SettingsStore>() {
            cx.observe_global::<SettingsStore>(|this, cx| this.sync_settings(cx))
                .detach();
        }
        let mut view = Self {
            theme,
            git,
            tokio,
            focus: cx.focus_handle(),
            repo_root: None,
            session_id: None,
            source: DiffSource::WorkingTree,
            files: Vec::new(),
            style: DiffStyle::Unified,
            too_narrow_for_split: false,
            last_width: None,
            last_em: 7.2,
            min_split_columns: DEFAULT_MIN_SPLIT_COLUMNS,
            context_lines: DEFAULT_CONTEXT_LINES,
            expand_lines: DEFAULT_EXPAND_LINES,
            collapse_untracked: false,
            expansions: HashMap::new(),
            show_full_file: true,
            doc: Rc::new(DiffDocument::default()),
            rows: Rc::new(Vec::new()),
            list: ListState::new(0, ListAlignment::Top, px(600.0)),
            folded: HashSet::new(),
            known_files: HashSet::new(),
            cursor: None,
            confirm_restore: None,
            last_restore: None,
            selection: None,
            pending_scroll: None,
            sticky: None,
            commit_header: None,
            branch_names: Vec::new(),
            base_menu: None,
            loading: false,
            busy: false,
            gen: 0,
            on_open_file: None,
            on_commit: None,
            on_close: None,
        };
        view.sync_settings(cx);
        view
    }

    /// Follow `editorDiffViewStyle` and `editorMinimumSplitDiffWidth`.
    fn sync_settings(&mut self, cx: &mut Context<Self>) {
        let Some(settings) = EditorSettings::try_get(cx) else {
            return;
        };
        let style = if settings.diff_view_split() {
            DiffStyle::Split
        } else {
            DiffStyle::Unified
        };
        let min_columns = settings.minimum_split_diff_width() as f32;
        let context_lines = settings.diff_excerpt_context_lines() as usize;
        let expand_lines = settings.diff_expand_excerpt_lines() as usize;
        self.expand_lines = expand_lines;
        self.collapse_untracked = settings.diff_collapse_untracked();
        if style == self.style
            && min_columns == self.min_split_columns
            && context_lines == self.context_lines
        {
            return;
        }
        self.style = style;
        self.min_split_columns = min_columns;
        if context_lines != self.context_lines {
            self.context_lines = context_lines;
            self.reapply_display();
        }
        self.refresh_narrowness();
        self.rebuild_rows();
        cx.notify();
    }

    fn refresh_narrowness(&mut self) {
        self.too_narrow_for_split = self.last_width.is_some_and(|w| {
            self.min_split_columns > 0.0 && w < self.min_split_columns * self.last_em
        });
    }

    /// Hook for the header's file name / Open File button (absolute path).
    pub fn set_on_open_file(&mut self, f: impl Fn(String, &mut Window, &mut App) + 'static) {
        self.on_open_file = Some(Rc::new(f));
    }

    /// Hook for the empty state's Close button.
    pub fn set_on_close(&mut self, f: impl Fn(&mut Window, &mut App) + 'static) {
        self.on_close = Some(Rc::new(f));
    }

    /// Hook for the toolbar's Commit button.
    pub fn set_on_commit(&mut self, f: impl Fn(&mut Window, &mut App) + 'static) {
        self.on_commit = Some(Rc::new(f));
    }

    /// Point the item at a (possibly new) review. Repeated requests for the
    /// same repository and source reload in place and re-point the scroll.
    pub fn apply_request(&mut self, req: ProjectDiffRequest, cx: &mut Context<Self>) {
        let repository_changed = !same_repository_context(
            self.repo_root.as_deref(),
            self.session_id.as_deref(),
            &req.repo_root,
            req.session_id.as_deref(),
        );
        let same_source = !repository_changed && same_source(&self.source, &req.source);
        self.repo_root = Some(req.repo_root);
        self.session_id = req.session_id;
        self.pending_scroll = match &req.source {
            DiffSource::WorkingTree
            | DiffSource::Staged
            | DiffSource::Unstaged
            | DiffSource::File { .. } => resolve_selection(&req.files, req.selected.as_deref()),
            _ => req.selected.clone(),
        };
        if !same_source {
            self.known_files.clear();
            self.expansions.clear();
            self.show_full_file =
                EditorSettings::try_get(cx).is_none_or(|s| s.diff_solo_show_full_file());
            self.folded.clear();
            self.cursor = None;
        }
        self.source = req.source;
        self.files = req.files;
        self.reload(cx);
    }

    /// Run a command-bound operation; actions that do not apply to the current
    /// source or cursor are ignored.
    pub fn perform(&mut self, action: DiffAction, cx: &mut Context<Self>) {
        let staging = self.supports_staging();
        match action {
            DiffAction::GoToHunk => self.go_to_hunk(true, cx),
            DiffAction::GoToPreviousHunk => self.go_to_hunk(false, cx),
            DiffAction::UndoRestore => self.undo_restore(cx),
            DiffAction::CopySelection => self.copy_selection(cx),
            DiffAction::ToggleSplit => {
                let next = match self.style {
                    DiffStyle::Split => DiffStyle::Unified,
                    DiffStyle::Unified => DiffStyle::Split,
                };
                self.set_style(next, cx);
            }
            _ if !staging => {}
            DiffAction::RestoreAndNext => {
                if let Some(id) = self.cursor {
                    let next = self.doc.step_hunk(Some(id), true);
                    self.restore_hunk(id, cx);
                    if let Some(next) = next {
                        self.cursor = Some(next);
                        self.reveal_hunk(next);
                    }
                }
            }
            DiffAction::ToggleStaged => {
                if let Some(id) = self.cursor {
                    self.apply_hunk(id, cx);
                }
            }
            DiffAction::StageAndNext => self.apply_cursor_and_next(HunkStage::Unstaged, cx),
            DiffAction::UnstageAndNext => self.apply_cursor_and_next(HunkStage::Staged, cx),
            DiffAction::StageAll => self.stage_all(true, cx),
            DiffAction::UnstageAll => self.stage_all(false, cx),
        }
    }

    /// Whether this is a "Changes since <ref>" diff.
    pub fn is_since(&self) -> bool {
        matches!(self.source, DiffSource::Since { .. })
    }

    fn is_solo(&self) -> bool {
        matches!(self.source, DiffSource::File { .. })
    }

    /// Unchanged lines shown around each change: the whole file for a solo
    /// diff in "Show Full File" mode.
    fn display_context(&self) -> usize {
        if self.is_solo() && self.show_full_file {
            usize::MAX / 4
        } else {
            self.context_lines
        }
    }

    /// Re-slice every excerpt for the current context, expansion and mode.
    fn reapply_display(&mut self) {
        let context = self.display_context();
        Rc::make_mut(&mut self.doc).apply_display(context, &self.expansions);
    }

    /// Re-point a "Changes since" diff at another base ref.
    fn set_base(&mut self, base: String, cx: &mut Context<Self>) {
        self.base_menu = None;
        if matches!(&self.source, DiffSource::Since { base: current } if *current == base) {
            cx.notify();
            return;
        }
        self.source = DiffSource::Since { base };
        self.known_files.clear();
        self.expansions.clear();
        self.folded.clear();
        self.cursor = None;
        self.reload(cx);
    }

    fn toggle_full_file(&mut self, cx: &mut Context<Self>) {
        self.show_full_file = !self.show_full_file;
        self.reapply_display();
        self.rebuild_rows();
        cx.notify();
    }

    fn effective_style(&self) -> DiffStyle {
        if self.style == DiffStyle::Split && self.too_narrow_for_split {
            DiffStyle::Unified
        } else {
            self.style
        }
    }

    fn supports_staging(&self) -> bool {
        self.source.supports_staging()
    }

    /// Fetch every file's patches and rebuild the document.
    fn reload(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.repo_root.clone() else {
            return;
        };
        self.gen += 1;
        let generation = self.gen;
        self.loading = true;
        let session = self.session_id.clone();
        let git = self.git.clone();
        let source = self.source.clone();
        let files = self.files.clone();
        let tokio = self.tokio.clone();
        self.commit_header = None;
        if matches!(self.source, DiffSource::Since { .. }) && self.branch_names.is_empty() {
            let (git, root, session) = (
                self.git.clone(),
                self.repo_root.clone().unwrap_or_default(),
                self.session_id.clone(),
            );
            let state = self
                .tokio
                .spawn(async move { git.workspace_state(root, session).await });
            cx.spawn(async move |this, cx| {
                if let Ok(Ok(state)) = state.await {
                    let _ = this.update(cx, |this, cx| {
                        this.branch_names = branch_choices(&state.branches);
                        cx.notify();
                    });
                }
            })
            .detach();
        }
        if let DiffSource::Commit { hash, .. } = &self.source {
            let (git, root, session, hash) = (
                self.git.clone(),
                self.repo_root.clone().unwrap_or_default(),
                self.session_id.clone(),
                hash.clone(),
            );
            let header = self
                .tokio
                .spawn(async move { git.commit_header(root, hash, session).await });
            cx.spawn(async move |this, cx| {
                if let Ok(Ok(header)) = header.await {
                    let _ = this.update(cx, |this, cx| {
                        if this.gen == generation {
                            this.commit_header = Some(header);
                            cx.notify();
                        }
                    });
                }
            })
            .detach();
        }
        // Parsing and syntax-highlighting the patches stays off the UI thread.
        let task = self.tokio.spawn(async move {
            let inputs = match source {
                DiffSource::WorkingTree
                | DiffSource::Staged
                | DiffSource::Unstaged
                | DiffSource::File { .. } => {
                    load_working_tree(git, tokio, root, session, files).await
                }
                DiffSource::Since { base } => {
                    let text = git.diff_since(root, base, session).await?;
                    Ok(read_only_inputs(&text))
                }
                DiffSource::Text { title, old, new } => {
                    Ok(labonair_editor::unified::text_file_diff(&title, &old, &new)
                        .map(|diff| {
                            vec![FileInput {
                                path: title.clone(),
                                untracked: false,
                                conflicted: false,
                                conflict_text: None,
                                diffs: vec![(HunkStage::ReadOnly, diff)],
                                raw: Vec::new(),
                            }]
                        })
                        .unwrap_or_default())
                }
                DiffSource::Commit { hash, .. } => {
                    let text = git.commit_diff(root, hash, session).await?;
                    Ok(read_only_inputs(&text))
                }
                DiffSource::Stash { hash, .. } => {
                    let text = git.stash_diff(root, hash, session).await?;
                    Ok(read_only_inputs(&text))
                }
                DiffSource::Branch { base, head, .. } => {
                    let text = git.branch_diff(root, base, head, session).await?;
                    Ok(read_only_inputs(&text))
                }
            };
            inputs.map(DiffDocument::build)
        });
        cx.spawn(async move |this, cx| {
            let res = task.await.unwrap_or_else(|e| Err(e.to_string()));
            let _ = this.update(cx, |this, cx| {
                if this.gen != generation {
                    return;
                }
                this.loading = false;
                match res {
                    Ok(doc) => this.set_document(doc),
                    Err(e) => {
                        this.set_document(DiffDocument::default());
                        notification_center(cx).update(cx, |center, cx| {
                            center.push(
                                Notification::error(
                                    "Diff load failed",
                                    "Could not load the changes for review.",
                                )
                                .source("project-diff")
                                .details(e)
                                .dedupe_key("project-diff:load".to_string())
                                .toast_for(Duration::from_secs(8)),
                                cx,
                            );
                        });
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn set_document(&mut self, mut doc: DiffDocument) {
        doc.apply_display(self.display_context(), &self.expansions);
        for section in &doc.files {
            // Spec §2: only a file's first appearance auto-folds it.
            let auto_fold = section.kind == FileKind::Deleted
                || (self.collapse_untracked && section.kind == FileKind::Untracked);
            if self.known_files.insert(section.path.clone()) && auto_fold {
                self.folded.insert(section.path.clone());
            }
        }
        self.doc = Rc::new(doc);
        let ids = self.doc.hunk_ids();
        self.cursor = self
            .cursor
            .filter(|id| ids.contains(id))
            .or_else(|| ids.first().copied());
        self.confirm_restore = None;
        self.rebuild_rows();
        if let Some(path) = self.pending_scroll.take() {
            self.scroll_to_file(&path);
        }
    }

    /// Re-flatten the document for the current fold set and style, keeping the
    /// scroll position.
    fn rebuild_rows(&mut self) {
        self.selection = None;
        let top = self.list.logical_scroll_top();
        self.rows = Rc::new(self.doc.flatten(self.effective_style(), &self.folded));
        self.list.reset(self.rows.len());
        self.list.scroll_to(top);
    }

    fn scroll_to_file(&mut self, path: &str) {
        let Some(file) = self.doc.file_index(path) else {
            return;
        };
        if let Some(ix) = self.rows.iter().position(|r| *r == FlatRow::File(file)) {
            self.list.scroll_to(ListOffset {
                item_ix: ix,
                offset_in_item: px(0.0),
            });
        }
    }

    fn reveal_hunk(&mut self, id: HunkId) {
        if let Some(path) = self.doc.files.get(id.file).map(|f| f.path.clone()) {
            self.folded.remove(&path);
        }
        self.rebuild_rows();
        let first_row = |r: &FlatRow| match r {
            FlatRow::HunkHeader(h) | FlatRow::Line { id: h, .. } | FlatRow::Split { id: h, .. } => {
                *h == id
            }
            _ => false,
        };
        if let Some(ix) = self.rows.iter().position(first_row) {
            self.list.scroll_to_reveal_item(ix);
        }
    }

    /// A click on code row `ix`: moves the cursor hunk and starts a row
    /// selection, or extends it with shift.
    fn click_row(&mut self, ix: usize, id: HunkId, extend: bool, cx: &mut Context<Self>) {
        self.selection = match (extend, self.selection) {
            (true, Some((anchor, _))) => Some((anchor, ix)),
            _ => Some((ix, ix)),
        };
        self.set_cursor(id, cx);
        cx.notify();
    }

    /// Text of the selected rows (the new side in a split row, the old side
    /// for deleted-only rows), one line per row.
    fn selected_text(&self) -> Option<String> {
        let (a, b) = self.selection?;
        let (lo, hi) = (a.min(b), a.max(b));
        let mut lines = Vec::new();
        for row in self
            .rows
            .get(lo..=hi.min(self.rows.len().checked_sub(1)?))?
        {
            match row {
                FlatRow::Line { id, line } => {
                    lines.push(self.doc.hunk(*id)?.lines.get(*line)?.text.clone());
                }
                FlatRow::Split { id, left, right } => {
                    let hunk = self.doc.hunk(*id)?;
                    if let Some(l) = right.or(*left).and_then(|i| hunk.lines.get(i)) {
                        lines.push(l.text.clone());
                    }
                }
                _ => {}
            }
        }
        (!lines.is_empty()).then(|| lines.join("\n"))
    }

    fn copy_selection(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = self.selected_text() {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        }
    }

    fn set_cursor(&mut self, id: HunkId, cx: &mut Context<Self>) {
        if self.cursor != Some(id) || self.confirm_restore.is_some() {
            self.cursor = Some(id);
            self.confirm_restore = None;
            self.emit_cursor_file(cx);
            cx.notify();
        }
    }

    /// Tell the host which file the cursor is in. Only user-driven moves call
    /// this, so a diff reloading in the background never steals the selection.
    fn emit_cursor_file(&self, cx: &mut Context<Self>) {
        if let Some(path) = self
            .cursor
            .and_then(|id| self.doc.files.get(id.file))
            .map(|file| file.path.clone())
        {
            cx.emit(ProjectDiffEvent::CursorFile(path));
        }
    }

    /// Reveal `expand_lines` more unchanged lines above or below a hunk.
    fn expand(&mut self, id: HunkId, up: bool, cx: &mut Context<Self>) {
        let Some(key) = self.doc.expand_key(id) else {
            return;
        };
        let step = self.expand_lines;
        let entry = self.expansions.entry(key).or_insert((0, 0));
        if up {
            entry.0 += step;
        } else {
            entry.1 += step;
        }
        self.reapply_display();
        self.rebuild_rows();
        cx.notify();
    }

    fn toggle_fold(&mut self, path: &str, all: bool, cx: &mut Context<Self>) {
        if all {
            // Fold everything unless everything is already folded.
            if self.folded.len() < self.doc.files.len() {
                self.folded = self.doc.files.iter().map(|f| f.path.clone()).collect();
            } else {
                self.folded.clear();
            }
        } else if !self.folded.remove(path) {
            self.folded.insert(path.to_string());
        }
        self.rebuild_rows();
        cx.notify();
    }

    fn set_style(&mut self, style: DiffStyle, cx: &mut Context<Self>) {
        if self.style == style {
            return;
        }
        self.style = style;
        self.rebuild_rows();
        self.queue_style_setting(style, cx);
        cx.notify();
    }

    /// Persist the chosen layout so every DiffView (and the next session)
    /// follows it.
    fn queue_style_setting(&mut self, style: DiffStyle, cx: &mut Context<Self>) {
        if !cx.has_global::<SettingsStore>() {
            return;
        }
        let value = match style {
            DiffStyle::Split => "split",
            DiffStyle::Unified => "unified",
        };
        let Ok(Some(request)) = cx
            .global_mut::<SettingsStore>()
            .update_user_settings_deferred(move |c| {
                c.editor.editor_diff_view_style = Some(value.to_string());
            })
        else {
            return;
        };
        let _ = enqueue_user_settings_write(request);
    }

    /// Spec §6: below the minimum width a Split style renders unified; the
    /// style itself is untouched, so widening restores the split.
    fn width_changed(&mut self, width: f32, em: f32, cx: &mut Context<Self>) {
        self.last_width = Some(width);
        self.last_em = em;
        let was_narrow = self.too_narrow_for_split;
        self.refresh_narrowness();
        if was_narrow != self.too_narrow_for_split {
            if self.style == DiffStyle::Split {
                self.rebuild_rows();
            }
            cx.notify();
        }
    }

    fn go_to_hunk(&mut self, forward: bool, cx: &mut Context<Self>) {
        if let Some(id) = self.doc.step_hunk(self.cursor, forward) {
            self.cursor = Some(id);
            self.confirm_restore = None;
            self.reveal_hunk(id);
            self.emit_cursor_file(cx);
            cx.notify();
        }
    }

    /// Run one git mutation, then reload so stage tags and counts refresh.
    fn run_git(
        &mut self,
        failure: &'static str,
        cx: &mut Context<Self>,
        op: impl FnOnce(Arc<dyn GitService>, String, Option<String>) -> labonair_git::GitFuture<()>
            + Send
            + 'static,
    ) {
        if self.busy {
            return;
        }
        let Some(root) = self.repo_root.clone() else {
            return;
        };
        self.busy = true;
        cx.notify();
        let fut = op(self.git.clone(), root, self.session_id.clone());
        let jh = self.tokio.spawn(fut);
        cx.spawn(async move |this, cx| {
            let res = jh.await.unwrap_or_else(|e| Err(e.to_string()));
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                notify_err(failure, res, cx);
                this.reload(cx);
            });
        })
        .detach();
    }

    fn apply_hunk(&mut self, id: HunkId, cx: &mut Context<Self>) {
        let Some(op) = self.doc.hunk_operation(id) else {
            return;
        };
        match op {
            HunkOperation::WholeFile { path, stage } => {
                let unstage = stage == HunkStage::Staged;
                self.run_git(stage_failure(unstage), cx, move |git, root, session| {
                    if unstage {
                        git.unstage_file(root, path, session)
                    } else {
                        git.stage_file(root, path, session)
                    }
                });
            }
            HunkOperation::Patch { path, patch, stage } => {
                let unstage = stage == HunkStage::Staged;
                self.run_git(stage_failure(unstage), cx, move |git, root, session| {
                    if unstage {
                        git.unstage_hunk(root, path, patch, session)
                    } else {
                        git.stage_hunk(root, path, patch, session)
                    }
                });
            }
        }
    }

    /// Stage / unstage the cursor hunk and move on to the next one
    /// (`StageAndNext` / `UnstageAndNext`).
    fn apply_cursor_and_next(&mut self, want: HunkStage, cx: &mut Context<Self>) {
        let Some(id) = self.cursor else {
            return;
        };
        if self.doc.hunk(id).map(|h| h.stage) != Some(want) {
            return;
        }
        let next = self.doc.step_hunk(Some(id), true);
        self.apply_hunk(id, cx);
        if let Some(next) = next {
            self.cursor = Some(next);
            self.reveal_hunk(next);
        }
    }

    /// Restore (discard) one hunk, immediately like the reference; the last
    /// restored hunk can be brought back with [`Self::undo_restore`]. A
    /// whole-file restore (new / deleted file) cannot be undone, so the first
    /// click only arms it.
    fn restore_hunk(&mut self, id: HunkId, cx: &mut Context<Self>) {
        match self.doc.hunk_operation(id) {
            Some(HunkOperation::Patch { path, patch, stage }) => {
                self.confirm_restore = None;
                let staged = stage == HunkStage::Staged;
                self.last_restore = Some(LastRestore {
                    path: path.clone(),
                    patch: patch.clone(),
                    staged,
                });
                self.run_git("Restore hunk failed", cx, move |git, root, session| {
                    git.discard_hunk(root, path, patch, staged, session)
                });
            }
            Some(HunkOperation::WholeFile { path, .. }) => {
                if self.confirm_restore != Some(id) {
                    self.cursor = Some(id);
                    self.confirm_restore = Some(id);
                    cx.notify();
                    return;
                }
                self.confirm_restore = None;
                self.run_git("Restore failed", cx, move |git, root, session| {
                    git.discard_file(root, path, session)
                });
            }
            None => {}
        }
    }

    /// Bring back the hunk the last restore discarded.
    fn undo_restore(&mut self, cx: &mut Context<Self>) {
        let Some(LastRestore {
            path,
            patch,
            staged,
        }) = self.last_restore.take()
        else {
            return;
        };
        self.run_git("Undo restore failed", cx, move |git, root, session| {
            git.restore_hunk_undo(root, path.clone(), patch, staged, session)
        });
    }

    /// Rewrite a conflicted (local) file with one conflict block resolved,
    /// then reload. Staging the file stays the user's decision.
    fn resolve_conflict(
        &mut self,
        file: usize,
        block: usize,
        resolution: Resolution,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = self.doc.files.get(file).map(|f| f.path.clone()) else {
            return;
        };
        self.run_git(
            "Resolve conflict failed",
            cx,
            move |_git, root, _session| {
                Box::pin(async move {
                    let full = std::path::Path::new(&root).join(&path);
                    let text = tokio::fs::read_to_string(&full)
                        .await
                        .map_err(|e| e.to_string())?;
                    let resolved = labonair_editor::conflict::resolve(&text, block, resolution)
                        .ok_or_else(|| {
                            "The conflict changed on disk; reload and retry.".to_string()
                        })?;
                    tokio::fs::write(&full, resolved)
                        .await
                        .map_err(|e| e.to_string())
                })
            },
        );
    }

    fn stage_file(&mut self, path: String, stage: bool, cx: &mut Context<Self>) {
        self.run_git(stage_failure(!stage), cx, move |git, root, session| {
            if stage {
                git.stage_file(root, path, session)
            } else {
                git.unstage_file(root, path, session)
            }
        });
    }

    fn stage_all(&mut self, stage: bool, cx: &mut Context<Self>) {
        self.run_git(
            if stage {
                "Stage all failed"
            } else {
                "Unstage all failed"
            },
            cx,
            move |git, root, session| {
                if stage {
                    git.stage_all(root, session)
                } else {
                    git.unstage_all(root, session)
                }
            },
        );
    }

    fn colors(&self, cx: &App) -> Colors {
        let t = self.theme.read(cx);
        Colors {
            bg: t.background(),
            fg: t.foreground(),
            muted: t.muted_foreground(),
            border: t.border(),
            card: t.card(),
            accent: t.accent(),
            success: t.status_success(),
            error: t.status_error(),
            warning: t.status_warning(),
        }
    }

    fn header_title(&self) -> String {
        match &self.source {
            DiffSource::Commit { hash, subject } | DiffSource::Stash { hash, subject } => {
                let short: String = hash.chars().take(7).collect();
                if subject.is_empty() {
                    short
                } else {
                    format!("{short}  {subject}")
                }
            }
            DiffSource::Branch { subject, .. } => subject.clone(),
            DiffSource::WorkingTree => "Uncommitted Changes".to_string(),
            DiffSource::Staged => "Staged Changes".to_string(),
            DiffSource::Unstaged => "Unstaged Changes".to_string(),
            DiffSource::File { path } => format!("Changes: {path}"),
            DiffSource::Text { title, .. } => title.clone(),
            DiffSource::Since { base } => format!("Changes since {base}"),
        }
    }

    fn empty_label(&self) -> &'static str {
        match self.source {
            DiffSource::WorkingTree => "No uncommitted changes",
            DiffSource::Staged => "No staged changes",
            DiffSource::Unstaged => "No unstaged changes",
            _ => "No changes",
        }
    }

    fn absolute_path(&self, relative: &str) -> Option<String> {
        let root = self.repo_root.as_deref()?;
        Some(format!("{}/{}", root.trim_end_matches('/'), relative))
    }
}

/// Branch names for the base picker: local branches first, then remotes,
/// each group alphabetical, `HEAD`-style aliases excluded.
fn branch_choices(branches: &[labonair_git::Branch]) -> Vec<String> {
    let mut names: Vec<(bool, String)> = branches
        .iter()
        .filter(|b| !b.name.ends_with("/HEAD"))
        .map(|b| (b.is_remote, b.name.clone()))
        .collect();
    names.sort();
    names.dedup();
    names.into_iter().map(|(_, name)| name).collect()
}

fn stage_failure(unstage: bool) -> &'static str {
    if unstage {
        "Unstage failed"
    } else {
        "Stage failed"
    }
}

fn same_repository_context(
    left_root: Option<&str>,
    left_session: Option<&str>,
    right_root: &str,
    right_session: Option<&str>,
) -> bool {
    left_root == Some(right_root) && left_session == right_session
}

/// Whether two requests review the same thing (a re-request then keeps fold
/// state and cursor instead of resetting them).
fn same_source(left: &DiffSource, right: &DiffSource) -> bool {
    match (left, right) {
        (DiffSource::WorkingTree, DiffSource::WorkingTree)
        | (DiffSource::Staged, DiffSource::Staged)
        | (DiffSource::Unstaged, DiffSource::Unstaged) => true,
        (DiffSource::File { path: l }, DiffSource::File { path: r }) => l == r,
        (DiffSource::Text { title: l, .. }, DiffSource::Text { title: r, .. }) => l == r,
        (DiffSource::Since { base: l }, DiffSource::Since { base: r }) => l == r,
        (DiffSource::Commit { hash: l, .. }, DiffSource::Commit { hash: r, .. })
        | (DiffSource::Stash { hash: l, .. }, DiffSource::Stash { hash: r, .. }) => l == r,
        (
            DiffSource::Branch {
                base: lb, head: lh, ..
            },
            DiffSource::Branch {
                base: rb, head: rh, ..
            },
        ) => lb == rb && lh == rh,
        _ => false,
    }
}

/// Splits a whole read-only patch into per-file inputs.
fn read_only_inputs(text: &str) -> Vec<FileInput> {
    parse_diff_hunks(text)
        .into_iter()
        .map(|diff: FileDiff| FileInput {
            path: diff.path.clone(),
            untracked: false,
            conflicted: false,
            conflict_text: None,
            diffs: vec![(HunkStage::ReadOnly, diff)],
            raw: Vec::new(),
        })
        .collect()
}

/// Fetches the staged / unstaged / untracked patch of every requested file
/// concurrently and groups them per path.
async fn load_working_tree(
    git: Arc<dyn GitService>,
    tokio: TokioHandle,
    root: String,
    session: Option<String>,
    files: Vec<ProjectDiffFile>,
) -> Result<Vec<FileInput>, String> {
    let mut jobs = Vec::new();
    for file in files {
        let (git, root, session) = (git.clone(), root.clone(), session.clone());
        jobs.push((
            file.clone(),
            tokio.spawn(async move {
                // Whole-file context feeds expandable excerpts; very large
                // files overflow the cap and fall back to the plain patch.
                let full = git
                    .diff_full(
                        root.clone(),
                        file.path.clone(),
                        file.staged,
                        Some(file.untracked),
                        session.clone(),
                    )
                    .await;
                match full {
                    Ok(text) if !text.contains("[diff truncated") => Ok(text),
                    _ => {
                        git.diff(
                            root,
                            file.path,
                            file.staged,
                            Some(false),
                            Some(file.untracked),
                            session,
                        )
                        .await
                    }
                }
            }),
        ));
    }
    let mut inputs: Vec<FileInput> = Vec::new();
    let mut first_error = None;
    for (file, job) in jobs {
        let text = match job.await.unwrap_or_else(|e| Err(e.to_string())) {
            Ok(text) => text,
            Err(e) => {
                first_error.get_or_insert(e);
                continue;
            }
        };
        let stage = if file.staged {
            HunkStage::Staged
        } else {
            HunkStage::Unstaged
        };
        let idx = match inputs.iter().position(|i| i.path == file.path) {
            Some(idx) => idx,
            None => {
                inputs.push(FileInput {
                    path: file.path.clone(),
                    untracked: file.untracked,
                    conflicted: file.conflicted,
                    // Local conflicted files list their blocks for resolution.
                    conflict_text: if file.conflicted && session.is_none() {
                        tokio::fs::read_to_string(std::path::Path::new(&root).join(&file.path))
                            .await
                            .ok()
                    } else {
                        None
                    },
                    diffs: Vec::new(),
                    raw: Vec::new(),
                });
                inputs.len() - 1
            }
        };
        match parse_diff_hunks(&text).into_iter().next() {
            Some(diff) if !diff.hunks.is_empty() => {
                inputs[idx].diffs.push((stage, regroup_full_context(diff)))
            }
            _ => inputs[idx]
                .raw
                .extend(text.lines().take(20_000).map(str::to_string)),
        }
    }
    match (inputs.is_empty(), first_error) {
        (true, Some(e)) => Err(e),
        _ => Ok(inputs),
    }
}

impl Focusable for ProjectDiffView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ProjectDiffView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _span = tracing::trace_span!(
            target: "labonair::perf",
            "render",
            view = "project_diff",
            files = self.doc.files.len()
        )
        .entered();
        let c = self.colors(cx);
        let theme = self.theme.read(cx);
        let font = theme.buffer_font();
        let palette = Palette::from_theme(theme);
        let syntax = EditorPalette::resolve(theme.editor_theme(), theme);
        let diff = theme.diff_hunk_colors();
        let surface = theme.diff_surface();
        let font_px = theme.buffer_font_size();
        let icon_theme = theme.icon_theme().clone();
        let view = cx.entity();
        let settings = EditorSettings::try_get(cx);
        let word_diff = settings.is_none_or(|s| s.git_word_diff());
        let staged_hollow = settings.is_none_or(|s| s.diff_staged_hollow());
        let show_stage_restore = settings.is_none_or(|s| s.diff_show_stage_restore_buttons());
        let line_h = theme.line_height_px(FontRole::Editor, font_px);

        let mut sticky: Option<gpui::AnyElement> = None;
        let body: gpui::AnyElement = if self.rows.is_empty() {
            self.render_empty(c, palette, cx).into_any_element()
        } else {
            let ctx = Rc::new(RowCtx {
                c,
                palette,
                syntax,
                diff,
                surface,
                line_h,
                font_px,
                expand_lines: self.expand_lines,
                doc: self.doc.clone(),
                rows: self.rows.clone(),
                folded: self.folded.clone(),
                cursor: self.cursor,
                confirm_restore: self.confirm_restore,
                busy: self.busy,
                selection: self.selection.map(|(a, b)| (a.min(b), a.max(b))),
                word_diff,
                can_stage: self.supports_staging(),
                staged_hollow,
                show_stage_restore,
                can_restore: !matches!(self.source, DiffSource::Staged),
                icon_theme,
                view: view.clone(),
            });
            // Re-render when scrolling moves a different file under the top edge.
            let scroll_view = view.clone();
            self.list.set_scroll_handler(move |event, _window, cx| {
                scroll_view.update(cx, |this, cx| {
                    let owner = sticky_file(&this.rows, event.visible_range.start);
                    if owner != this.sticky {
                        this.sticky = owner;
                        cx.notify();
                    }
                });
            });
            sticky = sticky_file(&self.rows, self.list.logical_scroll_top().item_ix).map(|file| {
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .bg(surface.code.alpha(1.0))
                    .shadow(palette.row_shadow())
                    .font(font.clone())
                    .text_size(px(font_px))
                    .child(render_file_header(&ctx, file, self.rows.len() + file, cx))
                    .into_any_element()
            });
            let ctx = ctx.clone();
            // The font goes on the wrapper: a `List` only applies its own text
            // style to its container, never to the rows it renders.
            div()
                .size_full()
                .font(font.clone())
                .text_size(px(font_px))
                .child(
                    list(self.list.clone(), move |ix, _window, cx| {
                        render_row(&ctx, ix, cx)
                    })
                    .with_sizing_behavior(ListSizingBehavior::Auto)
                    .size_full(),
                )
                .into_any_element()
        };

        // Width probe: the split suspends below `min_split_columns` columns.
        let probe_view = view.clone();
        let last_width = self.last_width;
        let probe = canvas(
            move |bounds, window, cx| {
                let width: f32 = bounds.size.width.into();
                if last_width == Some(width) {
                    return;
                }
                let font_size = px(font_px);
                let text_system = window.text_system().clone();
                let font_id = text_system.resolve_font(&font);
                let em: f32 = text_system
                    .em_advance(font_id, font_size)
                    .unwrap_or(font_size)
                    .into();
                let view = probe_view.clone();
                window.defer(cx, move |_window, cx| {
                    view.update(cx, |this, cx| this.width_changed(width, em, cx));
                });
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();

        div()
            .key_context("Diff")
            .track_focus(&self.focus)
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, window, _cx| window.focus(&this.focus)),
            )
            .flex()
            .flex_col()
            .size_full()
            .bg(surface.code)
            .text_color(c.fg)
            .child(self.render_toolbar(c, palette, cx))
            .children(self.render_base_menu(palette, cx))
            .children(self.render_commit_header(c, palette))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(body)
                    .children(sticky)
                    .child(probe),
            )
    }
}

impl ProjectDiffView {
    /// Spec §1 Commit View: author, date, SHA copy button and the message.
    fn render_commit_header(&self, c: Colors, palette: Palette) -> Option<gpui::Div> {
        let header = self.commit_header.as_ref()?;
        let (subject, body) = header
            .message
            .split_once('\n')
            .map_or((header.message.as_str(), ""), |(s, b)| (s, b.trim()));
        let when = chrono::DateTime::from_timestamp(header.timestamp, 0)
            .map(|t| {
                t.with_timezone(&chrono::Local)
                    .format("%b %-d, %Y %H:%M")
                    .to_string()
            })
            .unwrap_or_default();
        let short: String = header.hash.chars().take(8).collect();
        let hash = header.hash.clone();
        Some(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .gap(px(4.0))
                .px(px(12.0))
                .py(px(8.0))
                .border_b_1()
                .border_color(c.border)
                .bg(c.card)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .text_size(palette.text(13.0))
                                .child(SharedString::from(subject.to_string())),
                        )
                        .child(div().flex_1())
                        .child(
                            button(
                                "pd-copy-sha",
                                palette,
                                ButtonVariant::Outlined,
                                ButtonSize::Xs,
                            )
                            .child(SharedString::from(short))
                            .tooltip(|window, cx| Tooltip::new("Copy Commit SHA").build(window, cx))
                            .on_click(move |_: &ClickEvent, _w, cx| {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                    hash.clone(),
                                ));
                            }),
                        ),
                )
                .child(
                    div()
                        .text_size(palette.text(11.0))
                        .text_color(c.muted)
                        .child(SharedString::from(format!(
                            "{} <{}> \u{b7} {when}",
                            header.author_name, header.author_email
                        ))),
                )
                .when(!body.is_empty(), |d| {
                    d.child(
                        div()
                            .text_size(palette.text(12.0))
                            .max_h(px(120.0))
                            .overflow_hidden()
                            .child(SharedString::from(body.to_string())),
                    )
                }),
        )
    }

    /// The "Base" branch picker popover of a Since diff.
    fn render_base_menu(
        &self,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let anchor = self.base_menu?;
        let view = cx.entity();
        let items: Vec<MenuItem> =
            self.branch_names
                .iter()
                .enumerate()
                .map(|(i, name)| {
                    let (view, name) = (view.clone(), name.clone());
                    MenuItem::new(format!("pd-base-{i}"), SharedString::from(name.clone()))
                        .on_click(move |_: &ClickEvent, _w: &mut Window, cx: &mut App| {
                            view.update(cx, |this, cx| this.set_base(name.clone(), cx));
                        })
                })
                .collect();
        let close = view.clone();
        Some(context_menu(
            anchor,
            palette,
            move |_w, cx| {
                close.update(cx, |this, cx| {
                    this.base_menu = None;
                    cx.notify();
                })
            },
            items,
        ))
    }

    fn render_empty(
        &self,
        c: Colors,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(8.0))
            .text_size(labonair_ui_kit::ui_text(cx, 13.0))
            .text_color(c.muted)
            .when(self.loading, |d| {
                d.child(
                    IconName::LoadCircle
                        .svg(c.accent)
                        .size(px(20.0))
                        .with_animation(
                            "pd-loading-spinner",
                            Animation::new(Duration::from_secs(2)).repeat(),
                            |svg, delta| {
                                svg.with_transformation(Transformation::rotate(percentage(delta)))
                            },
                        ),
                )
                .child(SharedString::from("Loading changes\u{2026}"))
            })
            .when(!self.loading, |d| {
                d.child(SharedString::from(self.empty_label())).child(
                    button(
                        "pd-empty-close",
                        palette,
                        ButtonVariant::Outlined,
                        ButtonSize::Xs,
                    )
                    .child(SharedString::from("Close"))
                    .on_click(cx.listener(
                        |this, _: &ClickEvent, window, cx| {
                            if let Some(f) = this.on_close.clone() {
                                f(window, cx);
                            }
                        },
                    )),
                )
            })
    }

    fn render_toolbar(&self, c: Colors, palette: Palette, cx: &mut Context<Self>) -> gpui::Div {
        let (added, removed) = self.doc.totals();
        let has_hunks = !self.doc.hunk_ids().is_empty();
        let can_stage = self.supports_staging();
        let cursor_stage = self
            .cursor
            .and_then(|id| self.doc.hunk(id))
            .map(|h| h.stage);
        let has_unstaged = self.doc.has_stage(HunkStage::Unstaged);
        let has_staged = self.doc.has_stage(HunkStage::Staged);
        // Spec §7: "Unstage All" replaces "Stage All" once everything is staged.
        let show_unstage_all = match self.source {
            DiffSource::Staged => true,
            DiffSource::Unstaged => false,
            _ => has_staged && !has_unstaged,
        };
        let offers_stage = !matches!(self.source, DiffSource::Staged);
        let offers_unstage = !matches!(self.source, DiffSource::Unstaged);
        let style = self.style;
        let suspended = style == DiffStyle::Split && self.too_narrow_for_split;

        let sep = || div().w(px(1.0)).h(px(16.0)).bg(c.border).mx(px(2.0));
        let text_button = |id: &'static str,
                           label: &'static str,
                           tip: &'static str,
                           enabled: bool,
                           on_click: ToolbarAction| {
            if enabled {
                button(id, palette, ButtonVariant::Outlined, ButtonSize::Xs)
                    .child(SharedString::from(label))
                    .tooltip(move |window, cx| Tooltip::new(tip).build(window, cx))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| on_click(this, cx)))
                    .into_any_element()
            } else {
                button_disabled(id, palette, ButtonVariant::Outlined, ButtonSize::Xs)
                    .child(SharedString::from(label))
                    .into_any_element()
            }
        };

        div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap(px(6.0))
            .px(px(10.0))
            .py(px(4.0))
            .min_h(px(36.0))
            .border_b_1()
            .border_color(c.border)
            .bg(c.card)
            .text_size(labonair_ui_kit::ui_text(cx, 12.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(SharedString::from(self.header_title())),
            )
            .when_some(
                match &self.source {
                    DiffSource::Since { base } => Some(base.clone()),
                    _ => None,
                },
                |d, base| {
                    d.child(
                        button(
                            "pd-base-picker",
                            palette,
                            ButtonVariant::Outlined,
                            ButtonSize::Xs,
                        )
                        .child(SharedString::from(format!("Base: {base}")))
                        .tooltip(|window, cx| Tooltip::new("Change base branch").build(window, cx))
                        .on_click(cx.listener(
                            |this, ev: &ClickEvent, _w, cx| {
                                this.base_menu = Some(ev.position());
                                cx.notify();
                            },
                        )),
                    )
                },
            )
            .when(self.last_restore.is_some(), |d| {
                d.child(text_button(
                    "pd-undo-restore",
                    "Undo Restore",
                    "Bring back the hunk you just restored",
                    !self.busy,
                    Box::new(|this, cx| this.undo_restore(cx)),
                ))
            })
            .when(self.is_solo(), |d| {
                d.child(text_button(
                    "pd-full-file",
                    if self.show_full_file {
                        "Show Changes Only"
                    } else {
                        "Show Full File"
                    },
                    "Toggle between the whole file and only the changes",
                    true,
                    Box::new(|this, cx| this.toggle_full_file(cx)),
                ))
            })
            .when(!can_stage, |d| {
                d.child(
                    div()
                        .px(px(6.0))
                        .text_size(labonair_ui_kit::ui_text(cx, 10.0))
                        .text_color(c.muted)
                        .child(SharedString::from("read-only")),
                )
            })
            .when(!self.doc.is_empty(), |d| {
                d.child(diff_stat(added, removed, c)).child(sep())
            })
            .child(
                icon_button_builder("pd-prev-hunk", palette, IconName::ArrowUp)
                    .variant(ButtonVariant::Subtle)
                    .size(ButtonSize::Xs)
                    .disabled(!has_hunks)
                    .tooltip("Go to Previous Hunk")
                    .render()
                    .on_click(
                        cx.listener(|this, _: &ClickEvent, _w, cx| this.go_to_hunk(false, cx)),
                    ),
            )
            .child(
                icon_button_builder("pd-next-hunk", palette, IconName::ArrowDown)
                    .variant(ButtonVariant::Subtle)
                    .size(ButtonSize::Xs)
                    .disabled(!has_hunks)
                    .tooltip("Go to Next Hunk")
                    .render()
                    .on_click(
                        cx.listener(|this, _: &ClickEvent, _w, cx| this.go_to_hunk(true, cx)),
                    ),
            )
            .when(can_stage, |d| {
                d.child(sep())
                    .when(offers_stage, |d| {
                        d.child(text_button(
                            "pd-stage",
                            "Stage",
                            "Stage and Go to Next Hunk",
                            cursor_stage == Some(HunkStage::Unstaged) && !self.busy,
                            Box::new(|this, cx| {
                                this.apply_cursor_and_next(HunkStage::Unstaged, cx)
                            }),
                        ))
                    })
                    .when(offers_unstage, |d| {
                        d.child(text_button(
                            "pd-unstage",
                            "Unstage",
                            "Unstage and Go to Next Hunk",
                            cursor_stage == Some(HunkStage::Staged) && !self.busy,
                            Box::new(|this, cx| this.apply_cursor_and_next(HunkStage::Staged, cx)),
                        ))
                    })
                    .child(sep())
                    .child(if show_unstage_all {
                        text_button(
                            "pd-unstage-all",
                            "Unstage All",
                            "Unstage All Changes",
                            has_staged && !self.busy,
                            Box::new(|this, cx| this.stage_all(false, cx)),
                        )
                    } else {
                        text_button(
                            "pd-stage-all",
                            "Stage All",
                            "Stage All Changes",
                            has_unstaged && !self.busy,
                            Box::new(|this, cx| this.stage_all(true, cx)),
                        )
                    })
                    .child(sep())
                    .child(
                        button(
                            "pd-commit",
                            palette,
                            ButtonVariant::Outlined,
                            ButtonSize::Xs,
                        )
                        .child(SharedString::from("Commit"))
                        .tooltip(|window, cx| Tooltip::new("Commit").build(window, cx))
                        .on_click(cx.listener(
                            |this, _: &ClickEvent, window, cx| {
                                if let Some(f) = this.on_commit.clone() {
                                    f(window, cx);
                                }
                            },
                        )),
                    )
            })
            .child(sep())
            .child(
                icon_button_builder("pd-style-unified", palette, IconName::DiffUnified)
                    .variant(ButtonVariant::Subtle)
                    .size(ButtonSize::Xs)
                    .selected(style == DiffStyle::Unified)
                    .tooltip("Unified")
                    .render()
                    .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                        this.set_style(DiffStyle::Unified, cx)
                    })),
            )
            .child(
                icon_button_builder(
                    "pd-style-split",
                    palette,
                    if suspended {
                        IconName::DiffSplitAuto
                    } else {
                        IconName::DiffSplit
                    },
                )
                .variant(ButtonVariant::Subtle)
                .size(ButtonSize::Xs)
                .selected(style == DiffStyle::Split)
                .tooltip(if suspended {
                    format!("Split when wider than {} columns", self.min_split_columns)
                } else {
                    "Split".to_string()
                })
                .render()
                .on_click(
                    cx.listener(|this, _: &ClickEvent, _w, cx| {
                        this.set_style(DiffStyle::Split, cx)
                    }),
                ),
            )
    }
}

fn diff_stat(added: u32, removed: u32, c: Colors) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(
            div()
                .text_color(c.success)
                .child(SharedString::from(format!("+{added}"))),
        )
        .child(
            div()
                .text_color(c.error)
                .child(SharedString::from(format!("\u{2212}{removed}"))),
        )
}

fn render_row(ctx: &Rc<RowCtx>, ix: usize, cx: &mut App) -> gpui::AnyElement {
    let Some(row) = ctx.rows.get(ix) else {
        return div().into_any_element();
    };
    match row {
        FlatRow::File(file) => render_file_header(ctx, *file, ix, cx),
        FlatRow::HunkHeader(id) => render_separator(ctx, *id, ix),
        FlatRow::ConflictHeader { file, block } => render_conflict_header(ctx, *file, *block, ix),
        FlatRow::ConflictLine {
            file,
            block,
            ours,
            line,
        } => {
            let text = ctx
                .doc
                .files
                .get(*file)
                .and_then(|f| f.conflicts.get(*block))
                .and_then(|b| {
                    if *ours {
                        b.ours.get(*line)
                    } else {
                        b.theirs.get(*line)
                    }
                })
                .cloned()
                .unwrap_or_default();
            let tint = if *ours { ctx.c.success } else { ctx.c.warning };
            div()
                .flex()
                .h(px(ctx.line_h))
                .w_full()
                .bg(tint.opacity(0.12))
                .child(
                    div()
                        .w(px(NUM_W))
                        .flex_none()
                        .pr(px(8.0))
                        .flex()
                        .justify_end()
                        .text_size(labonair_ui_kit::ui_text(cx, 10.0))
                        .text_color(ctx.c.muted)
                        .child(SharedString::from(if *ours { "ours" } else { "theirs" })),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .child(SharedString::from(text.replace('\t', "    "))),
                )
                .into_any_element()
        }
        FlatRow::Line { id, line } => {
            let Some(hunk) = ctx.doc.hunk(*id) else {
                return div().into_any_element();
            };
            let Some(l) = hunk.lines.get(*line) else {
                return div().into_any_element();
            };
            let hollow = is_hollow(ctx, hunk);
            let tint = line_tint(ctx, hunk, l);
            let edges = run_edges(ctx, ix);
            let view = ctx.view.clone();
            let id = *id;
            let (row, controls) = with_hunk_controls(
                div()
                    .id(("pd-line", ix))
                    .relative()
                    .flex()
                    .h(px(ctx.line_h))
                    .w_full(),
                ctx,
                id,
                ix,
            );
            row.child(gutter(
                ctx,
                ix,
                id,
                &[l.old_no, l.new_no],
                l.kind,
                hollow,
                0,
            ))
            .child(code_cell(ctx, l, tint, edges))
            .children(controls)
            .children(selection_overlay(ctx, ix))
            .on_click(move |event: &ClickEvent, _w, cx| {
                let extend = event.modifiers().shift;
                view.update(cx, |this, cx| this.click_row(ix, id, extend, cx));
            })
            .into_any_element()
        }
        FlatRow::Split { id, left, right } => {
            let Some(hunk) = ctx.doc.hunk(*id) else {
                return div().into_any_element();
            };
            let view = ctx.view.clone();
            let id = *id;
            let (row, controls) = with_hunk_controls(
                div()
                    .id(("pd-split", ix))
                    .relative()
                    .flex()
                    .h(px(ctx.line_h))
                    .w_full(),
                ctx,
                id,
                ix,
            );
            let edges = run_edges(ctx, ix);
            row.child(split_cell(
                ctx,
                ix,
                id,
                hunk,
                left.and_then(|i| hunk.lines.get(i)),
                true,
                edges,
            ))
            .child(div().w(px(1.0)).h_full().bg(ctx.surface.gutter_border))
            .child(split_cell(
                ctx,
                ix,
                id,
                hunk,
                right.and_then(|i| hunk.lines.get(i)),
                false,
                edges,
            ))
            .children(controls)
            .children(selection_overlay(ctx, ix))
            .on_click(move |event: &ClickEvent, _w, cx| {
                let extend = event.modifiers().shift;
                view.update(cx, |this, cx| this.click_row(ix, id, extend, cx));
            })
            .into_any_element()
        }
        FlatRow::Raw { file, line } => {
            let text = ctx
                .doc
                .files
                .get(*file)
                .and_then(|f| f.raw.get(*line))
                .cloned()
                .unwrap_or_default();
            let color = match text.chars().next() {
                Some('+') => ctx.c.success,
                Some('-') => ctx.c.error,
                _ => ctx.c.fg,
            };
            div()
                .h(px(ctx.line_h))
                .px(px(8.0))
                .whitespace_nowrap()
                .text_color(color)
                .child(SharedString::from(text))
                .into_any_element()
        }
    }
}

/// Translucent fill over a selected code row.
fn selection_overlay(ctx: &RowCtx, ix: usize) -> Option<gpui::Div> {
    let (lo, hi) = ctx.selection?;
    (lo..=hi).contains(&ix).then(|| {
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .bg(ctx.palette.primary.opacity(0.16))
    })
}

/// How a changed row paints: filled, or an outline with a faint fill.
#[derive(Clone, Copy)]
struct Tint {
    bg: Hsla,
    /// `Some` for a hollow row (spec §4): the 1px outline color.
    outline: Option<Hsla>,
}

/// Whether a hunk renders hollow under `editorDiffHunkStyle`. Read-only
/// sources (commit, stash, branch) are always filled.
fn is_hollow(ctx: &RowCtx, hunk: &HunkView) -> bool {
    match hunk.stage {
        HunkStage::ReadOnly => false,
        HunkStage::Staged => ctx.staged_hollow,
        HunkStage::Unstaged => !ctx.staged_hollow,
    }
}

/// Row tint of a changed line, or `None` for context (spec §4).
fn line_tint(ctx: &RowCtx, hunk: &HunkView, line: &DiffLine) -> Option<Tint> {
    let side = match line.kind {
        LineKind::Added => ctx.diff.added,
        LineKind::Deleted => ctx.diff.deleted,
        LineKind::Context => return None,
    };
    Some(if is_hollow(ctx, hunk) {
        Tint {
            bg: side.hollow_background,
            outline: Some(side.hollow_border),
        }
    } else {
        Tint {
            bg: side.background,
            outline: None,
        }
    })
}

/// Whether row `ix` is a changed code row.
fn is_changed_row(ctx: &RowCtx, ix: usize) -> bool {
    let kind = |id: &HunkId, line: usize| {
        ctx.doc
            .hunk(*id)
            .and_then(|h| h.lines.get(line))
            .is_some_and(|l| l.kind != LineKind::Context)
    };
    match ctx.rows.get(ix) {
        Some(FlatRow::Line { id, line }) => kind(id, *line),
        Some(FlatRow::Split { id, left, right }) => {
            left.is_some_and(|l| kind(id, l)) || right.is_some_and(|r| kind(id, r))
        }
        _ => false,
    }
}

/// `(first, last)` row of a contiguous changed run, so a hollow hunk gets one
/// outline around the whole run instead of one per row.
fn run_edges(ctx: &RowCtx, ix: usize) -> (bool, bool) {
    (
        ix == 0 || !is_changed_row(ctx, ix - 1),
        !is_changed_row(ctx, ix + 1),
    )
}

fn paint_tint<E: Styled>(mut d: E, tint: Tint, edges: (bool, bool)) -> E {
    d = d.bg(tint.bg);
    if let Some(color) = tint.outline {
        d = d.border_l_1().border_r_1().border_color(color);
        if edges.0 {
            d = d.border_t_1();
        }
        if edges.1 {
            d = d.border_b_1();
        }
    }
    d
}

fn num_cell(n: Option<u32>, color: Hsla) -> gpui::Div {
    div()
        .w(px(NUM_W))
        .flex_none()
        .pr(px(8.0))
        .flex()
        .justify_end()
        .text_color(color)
        .child(SharedString::from(
            n.map(|n| n.to_string()).unwrap_or_default(),
        ))
}

/// The hunk a code row belongs to (`None` for separators and file headers).
fn hunk_of(row: Option<&FlatRow>) -> Option<HunkId> {
    match row? {
        FlatRow::Line { id, .. } | FlatRow::Split { id, .. } => Some(*id),
        _ => None,
    }
}

/// Whether row `ix` opens the excerpt of hunk `id`.
fn is_excerpt_start(ctx: &RowCtx, ix: usize, id: HunkId) -> bool {
    ix == 0 || hunk_of(ctx.rows.get(ix - 1)) != Some(id)
}

/// One expand arrow in the gutter: reveals more unchanged lines above (`up`)
/// or below the hunk's excerpt.
fn expand_arrow(
    ctx: &Rc<RowCtx>,
    ix: usize,
    id: HunkId,
    up: bool,
    hidden: usize,
    slot: usize,
    size: f32,
) -> gpui::AnyElement {
    let view = ctx.view.clone();
    let hover = ctx.surface.header_hover;
    let tip = SharedString::from(format!(
        "Expand {} lines {} ({hidden} hidden)",
        ctx.expand_lines,
        if up { "above" } else { "below" }
    ));
    div()
        .id(("pd-expand", ix * 4 + slot * 2 + usize::from(up)))
        .flex()
        .items_center()
        .justify_center()
        .size(px(size + 2.0))
        .rounded(px(3.0))
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .child(
            if up {
                IconName::ExpandUp
            } else {
                IconName::ExpandDown
            }
            .svg(ctx.surface.line_number_changed)
            .size(px(size)),
        )
        .on_click(move |_: &ClickEvent, _w, cx| {
            view.update(cx, |this, cx| this.expand(id, up, cx));
        })
        .into_any_element()
}

/// Gutter of one code row: the change marker at the outer edge, the expand
/// arrows on the first / last row of an excerpt, then the line numbers. It
/// sits on its own surface, so the row tint only paints the code.
fn gutter(
    ctx: &Rc<RowCtx>,
    ix: usize,
    id: HunkId,
    numbers: &[Option<u32>],
    kind: LineKind,
    hollow: bool,
    slot: usize,
) -> gpui::Div {
    let s = ctx.surface;
    let (marker, number_color) = match kind {
        LineKind::Added => (Some(ctx.diff.added.marker), s.line_number_changed),
        LineKind::Deleted => (Some(ctx.diff.deleted.marker), s.line_number_changed),
        LineKind::Context => (None, s.line_number),
    };
    let hunk = ctx.doc.hunk(id);
    let last = hunk_of(ctx.rows.get(ix + 1)) != Some(id);
    let up = hunk
        .map(|h| h.more_above)
        .filter(|n| *n > 0 && is_excerpt_start(ctx, ix, id));
    let down = hunk.map(|h| h.more_below).filter(|n| *n > 0 && last);
    let size = if up.is_some() && down.is_some() {
        9.0
    } else {
        12.0
    };
    let bg = if ctx.cursor == Some(id) {
        s.gutter.blend(ctx.palette.primary.opacity(0.10))
    } else {
        s.gutter
    };
    div()
        .relative()
        .flex()
        .flex_none()
        .h_full()
        .bg(bg)
        .border_r_1()
        .border_color(s.gutter_border)
        .when_some(marker, |d, color| {
            d.child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left_0()
                    .w(px(MARKER_W))
                    .bg(color.opacity(if hollow { 0.55 } else { 1.0 })),
            )
        })
        .child(
            div()
                .w(px(ARROW_W))
                .flex_none()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .children(up.map(|n| expand_arrow(ctx, ix, id, true, n, slot, size)))
                .children(down.map(|n| expand_arrow(ctx, ix, id, false, n, slot, size))),
        )
        .children(numbers.iter().map(|n| num_cell(*n, number_color)))
}

/// Code part of a row: tinted (or hollow-outlined) when the line changed.
fn code_cell(ctx: &RowCtx, line: &DiffLine, tint: Option<Tint>, edges: (bool, bool)) -> gpui::Div {
    div()
        .flex()
        .flex_1()
        .min_w_0()
        .h_full()
        .overflow_hidden()
        .when_some(tint, |d, tint| paint_tint(d, tint, edges))
        .child(code_text(ctx, line))
}

/// For the first row of a hunk's excerpt: makes it the hover group of the
/// hunk controls and builds them. Other rows come back untouched.
fn with_hunk_controls(
    row: gpui::Stateful<gpui::Div>,
    ctx: &Rc<RowCtx>,
    id: HunkId,
    ix: usize,
) -> (gpui::Stateful<gpui::Div>, Option<gpui::Div>) {
    let can_act = ctx.can_stage
        && ctx.show_stage_restore
        && ctx
            .doc
            .hunk(id)
            .is_some_and(|h| h.stage != HunkStage::ReadOnly);
    if !(can_act && is_excerpt_start(ctx, ix, id)) {
        return (row, None);
    }
    let group = SharedString::from(format!("pd-hunk-{ix}"));
    let controls = hunk_controls(ctx, id, ix, group.clone());
    (row.group(group), Some(controls))
}

/// Stage / Unstage / Restore of a hunk, floating at the right edge of its
/// first row: shown for the cursor hunk and while that row is hovered.
fn hunk_controls(ctx: &Rc<RowCtx>, id: HunkId, ix: usize, group: SharedString) -> gpui::Div {
    let staged = ctx
        .doc
        .hunk(id)
        .is_some_and(|h| h.stage == HunkStage::Staged);
    let is_cursor = ctx.cursor == Some(id);
    let armed = ctx.confirm_restore == Some(id);
    let (view_a, view_b) = (ctx.view.clone(), ctx.view.clone());
    div()
        .absolute()
        .top_0()
        .right(px(12.0))
        .h(px(ctx.line_h))
        .flex()
        .items_center()
        .gap(px(4.0))
        .px(px(2.0))
        .rounded(px(4.0))
        .bg(ctx.surface.header)
        .opacity(if ctx.busy { 0.66 } else { 1.0 })
        .when(!is_cursor, |d| d.invisible())
        .group_hover(group, |d| d.visible())
        .child(
            button(
                ("pd-hunk-stage", ix),
                ctx.palette,
                ButtonVariant::Outlined,
                ButtonSize::Xxs,
            )
            .child(SharedString::from(if staged { "Unstage" } else { "Stage" }))
            .tooltip(move |window, cx| {
                Tooltip::new(if staged { "Unstage Hunk" } else { "Stage Hunk" }).build(window, cx)
            })
            .on_click(move |_: &ClickEvent, _w, cx| {
                view_a.update(cx, |this, cx| this.apply_hunk(id, cx));
            }),
        )
        .when(ctx.can_restore, |d| {
            d.child(
                button(
                    ("pd-hunk-restore", ix),
                    ctx.palette,
                    if armed {
                        ButtonVariant::TintedError
                    } else {
                        ButtonVariant::Outlined
                    },
                    ButtonSize::Xxs,
                )
                .child(SharedString::from(if armed {
                    "Confirm Restore"
                } else {
                    "Restore"
                }))
                .tooltip(|window, cx| Tooltip::new("Restore Hunk").build(window, cx))
                .on_click(move |_: &ClickEvent, _w, cx| {
                    view_b.update(cx, |this, cx| this.restore_hunk(id, cx));
                }),
            )
        })
}

/// A syntax color that would be hard to read on the diff background (some
/// app-theme roles are neutral fills) falls back to the foreground.
fn readable(color: Hsla, c: Colors) -> Hsla {
    const MIN_CONTRAST: f64 = 3.0;
    if labonair_theme::contrast::contrast_ratio(color, c.bg) < MIN_CONTRAST {
        c.fg
    } else {
        color
    }
}

/// Line text with syntax colors and the matched word range emphasized.
fn code_text(ctx: &RowCtx, line: &DiffLine) -> gpui::Div {
    let text = line.text.replace('\t', "    ");
    let word_color = match line.kind {
        LineKind::Added => Some(ctx.diff.added.word),
        LineKind::Deleted => Some(ctx.diff.deleted.word),
        LineKind::Context => None,
    };
    // Tabs were widened to four spaces: shift every byte offset to match.
    let shift = |pos: usize| {
        let pos = pos.min(line.text.len());
        pos + 3 * line.text.as_bytes()[..pos]
            .iter()
            .filter(|b| **b == b'\t')
            .count()
    };
    let syntax: Vec<_> = line
        .spans
        .iter()
        .map(|(range, kind)| {
            (
                shift(range.start)..shift(range.end),
                HighlightStyle {
                    color: Some(readable(ctx.syntax.color(*kind), ctx.c)),
                    ..Default::default()
                },
            )
        })
        .collect();
    let word: Vec<_> = line
        .word
        .iter()
        .filter(|_| ctx.word_diff)
        .map(|range| {
            (
                shift(range.start)..shift(range.end),
                HighlightStyle {
                    background_color: word_color,
                    ..Default::default()
                },
            )
        })
        .collect();
    div()
        .flex_1()
        .min_w_0()
        .pl(px(10.0))
        .overflow_hidden()
        .whitespace_nowrap()
        .child(
            StyledText::new(SharedString::from(text))
                .with_highlights(combine_highlights(syntax, word)),
        )
}

fn split_cell(
    ctx: &Rc<RowCtx>,
    ix: usize,
    id: HunkId,
    hunk: &HunkView,
    line: Option<&DiffLine>,
    left: bool,
    edges: (bool, bool),
) -> gpui::Div {
    let cell = div().flex().flex_1().min_w_0().h_full().overflow_hidden();
    let slot = usize::from(!left);
    let Some(line) = line else {
        // Missing side: hatched, so the gap reads as deliberate and both
        // sides stay aligned.
        return cell
            .child(gutter(ctx, ix, id, &[None], LineKind::Context, false, slot))
            .child(div().flex_1().h_full().bg(pattern_slash(
                ctx.surface.filler,
                1.0,
                ctx.line_h / 2.0,
            )));
    };
    let number = if left { line.old_no } else { line.new_no };
    cell.child(gutter(
        ctx,
        ix,
        id,
        &[number],
        line.kind,
        is_hollow(ctx, hunk),
        slot,
    ))
    .child(code_cell(ctx, line, line_tint(ctx, hunk, line), edges))
}

/// Header of one conflict block: labels plus Ours / Theirs / Both buttons.
fn render_conflict_header(
    ctx: &Rc<RowCtx>,
    file: usize,
    block: usize,
    ix: usize,
) -> gpui::AnyElement {
    let Some(conflict) = ctx.doc.files.get(file).and_then(|f| f.conflicts.get(block)) else {
        return div().into_any_element();
    };
    let c = ctx.c;
    let choice = |id: &'static str, label: &'static str, resolution: Resolution| {
        let view = ctx.view.clone();
        button(
            (id, ix),
            ctx.palette,
            ButtonVariant::Outlined,
            ButtonSize::Xs,
        )
        .child(SharedString::from(label))
        .on_click(move |_: &ClickEvent, _w, cx| {
            view.update(cx, |this, cx| {
                this.resolve_conflict(file, block, resolution, cx)
            });
        })
    };
    div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .h(px(HUNK_H))
        .w_full()
        .px(px(8.0))
        .text_size(ctx.palette.text(11.0))
        .text_color(c.warning)
        .bg(c.warning.opacity(0.10))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .child(SharedString::from(format!(
                    "Conflict {} \u{b7} {} \u{2194} {}",
                    block + 1,
                    conflict.ours_label,
                    conflict.theirs_label
                ))),
        )
        .child(choice("pd-use-ours", "Use Ours", Resolution::Ours))
        .child(choice("pd-use-theirs", "Use Theirs", Resolution::Theirs))
        .child(choice("pd-use-both", "Use Both", Resolution::Both))
        .into_any_element()
}

/// Separator between two excerpts of a file: a thin recessed band, carrying
/// the enclosing symbol when git named one.
fn render_separator(ctx: &Rc<RowCtx>, id: HunkId, ix: usize) -> gpui::AnyElement {
    let Some(hunk) = ctx.doc.hunk(id) else {
        return div().into_any_element();
    };
    let s = ctx.surface;
    let label = hunk_context(&hunk.header);
    let view = ctx.view.clone();
    div()
        .id(("pd-hunk", ix))
        .flex()
        .items_center()
        .w_full()
        .h(px(if label.is_empty() { GAP_H } else { SEP_H }))
        .pl(px(ARROW_W + 2.0 * NUM_W + 10.0))
        .text_size(px((ctx.font_px - 2.0).max(10.0)))
        .text_color(s.line_number_changed)
        .bg(s.separator)
        .border_t_1()
        .border_b_1()
        .border_color(s.separator_border)
        .whitespace_nowrap()
        .overflow_hidden()
        .child(SharedString::from(label.to_string()))
        .on_click(move |_: &ClickEvent, _w, cx| {
            view.update(cx, |this, cx| this.set_cursor(id, cx));
        })
        .into_any_element()
}

fn render_file_header(
    ctx: &Rc<RowCtx>,
    file_ix: usize,
    ix: usize,
    _cx: &mut App,
) -> gpui::AnyElement {
    let Some(file) = ctx.doc.files.get(file_ix) else {
        return div().into_any_element();
    };
    let c = ctx.c;
    let folded = ctx.folded.contains(&file.path);
    let (dir, name) = match file.path.rsplit_once('/') {
        Some((dir, name)) => (Some(format!("{dir}/")), name.to_string()),
        None => (None, file.path.clone()),
    };
    let name_color = match file.kind {
        FileKind::Added | FileKind::Untracked => c.success,
        FileKind::Deleted => c.error,
        FileKind::Modified => c.fg,
        FileKind::Conflicted => c.warning,
    };
    let all_staged =
        !file.hunks.is_empty() && file.hunks.iter().all(|h| h.stage == HunkStage::Staged);
    let icon = file_icon_path(&ctx.icon_theme, &name);
    let path = file.path.clone();
    let (fold_view, check_view, open_view) = (ctx.view.clone(), ctx.view.clone(), ctx.view.clone());
    let (fold_path, check_path, open_path) = (path.clone(), path.clone(), path.clone());
    let (open_button_view, open_button_path) = (ctx.view.clone(), path.clone());
    let header_group = SharedString::from(format!("pd-file-group-{ix}"));
    let chevron = if folded {
        IconName::ChevronRight
    } else {
        IconName::ChevronDown
    };

    div()
        .w_full()
        .pt(px(if file_ix == 0 { 0.0 } else { 10.0 }))
        .pb(px(4.0))
        .child(
            div()
                .id(("pd-file", ix))
                .group(header_group.clone())
                .flex()
                .items_center()
                .gap(px(6.0))
                .h(px(FILE_H))
                .px(px(6.0))
                .rounded(px(6.0))
                .border_1()
                .border_color(ctx.surface.header_border)
                .bg(ctx.surface.header)
                .hover({
                    let hover = ctx.surface.header_hover;
                    move |s| s.bg(hover)
                })
                .child(
                    icon_button_builder(("pd-fold", ix), ctx.palette, chevron)
                        .variant(ButtonVariant::Transparent)
                        .size(ButtonSize::Xs)
                        .tooltip(if folded {
                            "Unfold Excerpt"
                        } else {
                            "Fold Excerpt (\u{2325} click toggles all)"
                        })
                        .render()
                        .on_click(move |event: &ClickEvent, _w, cx| {
                            let all = event.modifiers().alt;
                            fold_view.update(cx, |this, cx| this.toggle_fold(&fold_path, all, cx));
                        }),
                )
                .when(ctx.can_stage && !file.hunks.is_empty(), |d| {
                    d.child(
                        checkbox(("pd-stage-file", ix), ctx.palette, all_staged)
                            .disabled(ctx.busy)
                            .on_click(move |checked: &bool, _w, cx| {
                                let stage = *checked;
                                check_view.update(cx, |this, cx| {
                                    this.stage_file(check_path.clone(), stage, cx)
                                });
                            }),
                    )
                })
                .when(file.kind == FileKind::Conflicted, |d| {
                    d.child(div().size(px(6.0)).rounded_full().bg(c.warning))
                })
                .child(svg_path(icon, c.muted))
                .child(
                    div()
                        .id(("pd-file-name", ix))
                        .cursor_pointer()
                        .whitespace_nowrap()
                        .text_color(name_color)
                        .when(file.kind == FileKind::Deleted, |d| d.line_through())
                        .child(SharedString::from(name))
                        .on_click(move |_: &ClickEvent, window, cx| {
                            let path = open_path.clone();
                            let handler = open_view.update(cx, |this, _| {
                                this.absolute_path(&path).zip(this.on_open_file.clone())
                            });
                            if let Some((abs, f)) = handler {
                                f(abs, window, cx);
                            }
                        }),
                )
                .when_some(dir, |d, dir| {
                    d.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_color(c.muted)
                            .child(SharedString::from(dir)),
                    )
                })
                .when(!ctx.can_stage, |d| {
                    d.child(IconName::Lock.svg(c.muted).size(px(12.0)))
                })
                .when(file.added > 0 || file.removed > 0, |d| {
                    d.child(
                        div()
                            .flex_none()
                            .child(diff_stat(file.added, file.removed, c)),
                    )
                })
                .child(
                    // Spec §3.7: shown while the header is hovered.
                    div()
                        .flex_none()
                        .invisible()
                        .group_hover(header_group, |d| d.visible())
                        .child(
                            button(
                                ("pd-open-file", ix),
                                ctx.palette,
                                ButtonVariant::Outlined,
                                ButtonSize::Xs,
                            )
                            .child(SharedString::from("Open File"))
                            .tooltip(|window, cx| Tooltip::new("Open File").build(window, cx))
                            .on_click(
                                move |_: &ClickEvent, window, cx| {
                                    let handler = open_button_view.update(cx, |this, _| {
                                        this.absolute_path(&open_button_path)
                                            .zip(this.on_open_file.clone())
                                    });
                                    if let Some((abs, f)) = handler {
                                        f(abs, window, cx);
                                    }
                                },
                            ),
                        ),
                ),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(path: &str) -> ProjectDiffFile {
        ProjectDiffFile {
            path: path.into(),
            staged: false,
            untracked: false,
            conflicted: false,
        }
    }

    #[test]
    fn resolve_selection_prefers_requested_then_first() {
        let files = vec![f("a.rs"), f("b.rs"), f("c.rs")];
        assert_eq!(resolve_selection(&files, None).as_deref(), Some("a.rs"));
        assert_eq!(
            resolve_selection(&files, Some("b.rs")).as_deref(),
            Some("b.rs")
        );
        assert_eq!(
            resolve_selection(&files, Some("zzz")).as_deref(),
            Some("a.rs")
        );
        assert_eq!(resolve_selection(&[], Some("a.rs")), None);
    }

    #[test]
    fn base_picker_lists_local_branches_before_remotes() {
        let branch = |name: &str, remote| labonair_git::Branch {
            name: name.into(),
            is_current: false,
            is_remote: remote,
            upstream: None,
            ahead: 0,
            behind: 0,
            author: None,
            committed_relative: None,
            subject: None,
        };
        let names = branch_choices(&[
            branch("origin/main", true),
            branch("origin/HEAD", true),
            branch("main", false),
            branch("dev", false),
        ]);
        assert_eq!(names, ["dev", "main", "origin/main"]);
    }

    #[test]
    fn hunk_context_is_the_text_after_the_range() {
        assert_eq!(hunk_context("@@ -1,3 +1,3 @@ fn main() {"), "fn main() {");
        assert_eq!(hunk_context("@@ -1 +1 @@"), "");
        assert_eq!(hunk_context("not a header"), "");
    }

    #[test]
    fn sticky_header_pins_the_owner_of_the_top_row() {
        let id = |file, hunk| HunkId { file, hunk };
        let rows = vec![
            FlatRow::File(0),
            FlatRow::HunkHeader(id(0, 0)),
            FlatRow::Line {
                id: id(0, 0),
                line: 0,
            },
            FlatRow::File(1),
            FlatRow::HunkHeader(id(1, 0)),
        ];
        // A header at the top is its own header: nothing to pin.
        assert_eq!(sticky_file(&rows, 0), None);
        assert_eq!(sticky_file(&rows, 3), None);
        assert_eq!(sticky_file(&rows, 2), Some(0));
        assert_eq!(sticky_file(&rows, 4), Some(1));
        assert_eq!(sticky_file(&rows, 99), Some(1));
        assert_eq!(sticky_file(&[], 0), None);
    }

    #[test]
    fn source_identity_includes_kind_and_hash() {
        let commit = DiffSource::Commit {
            hash: "abc".into(),
            subject: "subject changed in place".into(),
        };
        let same_commit = DiffSource::Commit {
            hash: "abc".into(),
            subject: "updated subject".into(),
        };
        let other_commit = DiffSource::Commit {
            hash: "def".into(),
            subject: "subject".into(),
        };
        let stash = DiffSource::Stash {
            hash: "abc".into(),
            subject: "Stash".into(),
        };
        let branch = DiffSource::Branch {
            base: "main".into(),
            head: "feature".into(),
            subject: "main → feature".into(),
        };
        let same_branch = DiffSource::Branch {
            base: "main".into(),
            head: "feature".into(),
            subject: "updated subject".into(),
        };

        assert!(same_source(&commit, &same_commit));
        assert!(!same_source(&commit, &other_commit));
        assert!(!same_source(&commit, &stash));
        assert!(same_source(&stash, &stash));
        assert!(same_source(&branch, &same_branch));
        assert!(!same_source(&branch, &commit));
        assert!(same_source(
            &DiffSource::WorkingTree,
            &DiffSource::WorkingTree
        ));
    }

    #[test]
    fn repository_context_identity_includes_root_and_remote_session() {
        assert!(same_repository_context(
            Some("/work/project"),
            Some("ssh-session"),
            "/work/project",
            Some("ssh-session"),
        ));
        assert!(!same_repository_context(
            Some("/work/project"),
            Some("ssh-session"),
            "/work/other",
            Some("ssh-session"),
        ));
        assert!(!same_repository_context(
            Some("/work/project"),
            Some("ssh-session"),
            "/work/project",
            Some("other-session"),
        ));
    }

    #[test]
    fn read_only_patch_splits_into_one_input_per_file() {
        let patch = [
            "diff --git a/a.rs b/a.rs",
            "--- a/a.rs",
            "+++ b/a.rs",
            "@@ -1 +1 @@",
            "-x",
            "+y",
            "diff --git a/b.rs b/b.rs",
            "--- a/b.rs",
            "+++ b/b.rs",
            "@@ -1 +1 @@",
            "-p",
            "+q",
            "",
        ]
        .join("\n");
        let inputs = read_only_inputs(&patch);
        assert_eq!(inputs.len(), 2);
        assert_eq!(inputs[0].path, "a.rs");
        assert_eq!(inputs[0].diffs[0].0, HunkStage::ReadOnly);
    }
}

#[cfg(test)]
mod render_tests;
