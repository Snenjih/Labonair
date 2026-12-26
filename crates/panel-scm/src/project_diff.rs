// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Workspace-level DiffView.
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

mod actions;
mod render;
pub mod request;
mod row;
mod source;

use row::{diff_stat, render_file_header, render_row};
use source::{
    branch_choices, load_working_tree, read_only_inputs, same_repository_context, same_source,
    stage_failure, title_parts, TitleParts,
};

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
    button, checkbox, context_menu, file_icon_path, icon_button_builder, svg_path, ButtonSize,
    ButtonVariant, HeaderAction, HeaderContribution, IconName, MenuItem, Palette, Tooltip,
};
use tokio::runtime::Handle as TokioHandle;

use labonair_theme::store::ThemeStore;
use labonair_theme::FontRole;

type OpenFileHook = Rc<dyn Fn(String, &mut Window, &mut App)>;
type CommitHook = Rc<dyn Fn(&mut Window, &mut App)>;
type CloseHook = Rc<dyn Fn(&mut Window, &mut App)>;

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

/// Keyboard / command-palette operations on the DiffView.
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
///: the owner of the top visible row, unless that row is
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

/// Everything a row needs to paint, shared by reference across the frame.
struct RowCtx {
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
    /// The Staged diff offers Unstage only, no Restore.
    can_restore: bool,
    icon_theme: labonair_theme::IconThemeContent,
    view: Entity<ProjectDiffView>,
}

/// Notifications the DiffView sends to its host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectDiffEvent {
    /// The user moved the cursor into a hunk of this repo-relative file
    ///.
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
                DiffSource::Branch { base, head } => {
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
                                Notification::problem(
                                    &crate::problems::DIFF_LOAD_FAILED,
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
            // Only a file's first appearance auto-folds it.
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

    /// Below the minimum width a Split style renders unified; the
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

    fn title_parts(&self) -> TitleParts {
        title_parts(&self.source)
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
    fn header_title_names_the_commit_stash_or_branches() {
        let commit = title_parts(&DiffSource::Commit {
            hash: "0123456789abcdef".into(),
            subject: "fix: thing".into(),
        });
        assert_eq!(
            commit,
            TitleParts::Revision {
                kind: "Commit",
                short: "0123456".into(),
                subject: "fix: thing".into(),
            }
        );
        assert_eq!(commit.plain(), "Commit 0123456  fix: thing");

        let stash = title_parts(&DiffSource::Stash {
            hash: "fedcba9876543210".into(),
            subject: String::new(),
        });
        assert_eq!(stash.plain(), "Stash fedcba9");

        let branch = title_parts(&DiffSource::Branch {
            base: "main".into(),
            head: "feat/x".into(),
        });
        assert_eq!(
            branch,
            TitleParts::Branches {
                base: "main".into(),
                head: "feat/x".into()
            }
        );
        assert_eq!(branch.plain(), "Branch main \u{2192} feat/x");
        assert_eq!(
            title_parts(&DiffSource::WorkingTree).plain(),
            "Uncommitted Changes"
        );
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
        };
        let same_branch = DiffSource::Branch {
            base: "main".into(),
            head: "feature".into(),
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
