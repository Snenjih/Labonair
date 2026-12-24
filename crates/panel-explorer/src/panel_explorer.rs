// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Sidebar file explorer.
//!
//! A per-directory node map (`idle | loading | loaded | error`), a `generation`
//! counter that a slow `readDir` compares against so a stale response can't
//! overwrite a scope the user has since navigated away from, lazy loading of
//! only the visible subtree, a `showHidden` toggle that invalidates the cache,
//! and a flatten pass that turns the node map into an ordered row list. That
//! state machine lives in [`TreeModel`] (pure, unit-tested); [`ExplorerView`]
//! wraps it with the GPUI rendering, async filesystem calls and the watcher.
//!
//! The filesystem work runs in-process through [`labonair_filesystem`]
//! (`tree::read_dir_page` + `mutate::{create_file_sync, create_dir_sync,
//! rename_sync, delete_sync}`) on `cx.background_executor()`.
//!
//! * Rows render into a plain `overflow_y_scroll` column. The per-directory
//!   500-entry page cap and lazy loading keep the element count bounded.
//! * The directory watcher is embedded in this entity via
//!   `notify-debouncer-mini` (300 ms debounce, non-recursive, watch-set synced
//!   to the loaded directories).
//! * File and folder icons come from the active built-in icon theme.

// Crate root: this file is the `labonair-panel-explorer` lib root.
// The `theme` module resolves `crate::…` paths against its
// new home crate.

pub(crate) mod theme {
    pub(crate) use labonair_theme::store::*;
}

pub mod command_provider;
mod problems;
use labonair_git::{GitService, GitStatus};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui::{
    canvas, div, px, uniform_list, App, AppContext, ClickEvent, Context, Entity, EventEmitter,
    ExternalPaths, FocusHandle, Focusable, Hsla, InteractiveElement, IntoElement, KeyDownEvent,
    MouseButton, MouseDownEvent, ParentElement, Pixels, Point, Render, ScrollStrategy,
    SharedString, StatefulInteractiveElement, Styled, Task, UniformListScrollHandle, Window,
};

use labonair_settings::{ExplorerSettings, Settings as _};
use notify::{RecommendedWatcher, RecursiveMode};
use notify_debouncer_mini::{new_debouncer, Debouncer};

use labonair_filesystem::{mutate, tree};
use tokio::runtime::Handle as TokioHandle;

use crate::theme::ThemeStore;
use labonair_activity_ui::{try_activity_center, ActivityCenter, ActivityDraft, ActivityKind};
use labonair_commands_core::{CommandId, Decision};
use labonair_explorer_host::{ExplorerHost, ExplorerRootTarget, RemoteExplorerTarget};
use labonair_notifications::{notification_center, Notification, NotificationActionEvent};
use labonair_ui_kit::{
    button, chevron_icon_path, context_menu, icon_button_builder, icon_for_path,
    search_clear_button, search_field, search_input, svg_artwork, svg_path, text_input, tree_row,
    ButtonSize, ButtonVariant, IconName, InputEvent, InputState, MenuClick, MenuItem, Palette,
    PresenceSlot, TreeRowState,
};

const OPEN_DESTINATION_ACTION: &str = "explorer.open-destination";

#[derive(Clone, Debug)]
pub enum ExplorerEvent {
    OpenDestination,
}

/// A menu action expressed against the view + window (wrapped into a
/// [`MenuClick`] by `render_context_menu`).
type ExpAct = Box<dyn Fn(&mut ExplorerView, &mut Window, &mut Context<ExplorerView>)>;

const PAGE_LIMIT: usize = tree::DEFAULT_LOCAL_PAGE_LIMIT;
const INDENT: f32 = 12.0;
const WATCH_DEBOUNCE: Duration = Duration::from_millis(300);
const DRAIN_INTERVAL: Duration = Duration::from_millis(400);
/// Bounds for the project-wide search walk — deep enough for a
/// normal project, capped so a pathological tree can't stall the walk.
const SEARCH_MAX_DEPTH: usize = 8;
const SEARCH_MAX_VISITS: usize = 4000;

/// `DraggedPaths` / `shell_quote` / `quote_paths` live in the shared
/// `labonair-explorer-host` value crate so the terminal view can
/// accept explorer-row drops without either module depending on the other.
pub use labonair_explorer_host::{quote_paths, shell_quote, DraggedPaths};

fn path_argument(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn paths_argument(paths: Vec<PathBuf>) -> Vec<String> {
    paths.iter().map(|path| path_argument(path)).collect()
}

/// Build the Explorer contribution for the workspace-owned panel registry.
pub fn panel_registration(
    view: &Entity<ExplorerView>,
    cx: &App,
) -> labonair_panel::PanelRegistration {
    use labonair_panel::{AnyPanelHandle, Panel, PanelRegistration};

    let handle = view.clone();
    let registration = PanelRegistration {
        persistent_name: ExplorerView::persistent_name(),
        default_position: view.read(cx).position(cx),
        icon: view.read(cx).icon(),
        build: Arc::new(move |_window, _cx| Arc::new(handle.clone()) as AnyPanelHandle),
    };
    registration
}

/// The little chip that follows the pointer while dragging explorer rows.
pub struct DragPreview {
    label: SharedString,
    palette: Palette,
}

impl Render for DragPreview {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py(px(2.0))
            .rounded_sm()
            .bg(self.palette.popover)
            .text_color(self.palette.popover_fg)
            .text_size(labonair_ui_kit::ui_text(cx, 12.0))
            .child(self.label.clone())
    }
}

/// App-internal copy/cut buffer for the explorer (not the OS clipboard).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ClipOp {
    Copy,
    Cut,
}

#[derive(Clone)]
struct Clipboard {
    op: ClipOp,
    paths: Vec<PathBuf>,
}

/// A move/drop is a no-op (already in `dest_dir`) or invalid (into itself or a
/// descendant).
fn can_drop_into(src: &Path, dest_dir: &Path) -> bool {
    if src.parent() == Some(dest_dir) || dest_dir == src {
        return false;
    }
    !dest_dir.starts_with(src)
}

#[derive(Clone, PartialEq)]
struct Entry {
    name: String,
    is_dir: bool,
    is_ignored: bool,
}

#[derive(Clone, PartialEq)]
enum NodeState {
    Loading,
    Loaded { entries: Vec<Entry>, has_more: bool },
    Error,
}

struct PendingCreate {
    parent: PathBuf,
    is_dir: bool,
}

/// Whether the inline text field is creating a new entry or renaming one.
#[derive(Default)]
enum EditMode {
    #[default]
    None,
    Create,
    Rename(PathBuf),
}

/// One visible line of the flattened tree.
enum Row {
    Entry {
        path: PathBuf,
        depth: usize,
        entry: Entry,
    },
    PendingCreate {
        depth: usize,
        is_dir: bool,
    },
    Rename {
        depth: usize,
        name: String,
        is_dir: bool,
    },
    Loading {
        depth: usize,
    },
    LoadMore {
        parent: PathBuf,
        depth: usize,
    },
}

/// Pure explorer state machine. No GPUI, no IO; unit-tested below.
#[derive(Default)]
struct TreeModel {
    root: Option<PathBuf>,
    remote_target: Option<RemoteExplorerTarget>,
    nodes: HashMap<PathBuf, NodeState>,
    expanded: HashSet<PathBuf>,
    show_hidden: bool,
    /// Bumped on every root/show-hidden change; a slow `read_dir_page` response
    /// is discarded when it no longer matches.
    generation: u64,
    pending_create: Option<PendingCreate>,
    edit_mode: EditMode,
}

impl TreeModel {
    fn generation(&self) -> u64 {
        self.generation
    }

    /// Repoint at a new root. Returns `false` (no-op) when unchanged.
    fn set_root(&mut self, root: Option<PathBuf>) -> bool {
        if self.root == root {
            return false;
        }
        self.root = root;
        self.generation += 1;
        self.nodes.clear();
        self.expanded.clear();
        self.pending_create = None;
        self.edit_mode = EditMode::None;
        true
    }

    fn set_node(&mut self, path: PathBuf, state: NodeState) {
        self.nodes.insert(path, state);
    }

    fn mark_loading(&mut self, path: PathBuf) {
        self.nodes.insert(path, NodeState::Loading);
    }

    /// Lazy-load guard: a directory that is already loaded or in flight is not
    /// re-requested.
    fn needs_load(&self, path: &Path) -> bool {
        !matches!(
            self.nodes.get(path),
            Some(NodeState::Loaded { .. }) | Some(NodeState::Loading)
        )
    }

    /// Returns `true` when the directory became expanded (caller should load).
    fn toggle_expanded(&mut self, path: PathBuf) -> bool {
        if self.expanded.remove(&path) {
            false
        } else {
            self.expanded.insert(path);
            true
        }
    }

    /// Flips `show_hidden`, invalidates every cached node (each was read under
    /// the old flag) but keeps `expanded` so open folders don't collapse.
    /// Returns the directories that must be re-fetched.
    fn toggle_show_hidden(&mut self) -> Vec<PathBuf> {
        self.show_hidden = !self.show_hidden;
        self.generation += 1;
        let reload: Vec<PathBuf> = self
            .root
            .iter()
            .cloned()
            .chain(self.expanded.iter().cloned())
            .collect();
        self.nodes.clear();
        reload
    }

    /// Directories currently loaded or loading — the watch set.
    fn watch_targets(&self) -> Vec<PathBuf> {
        self.nodes
            .iter()
            .filter(|(_, s)| matches!(s, NodeState::Loaded { .. } | NodeState::Loading))
            .map(|(p, _)| p.clone())
            .collect()
    }

    fn rows(&self) -> Vec<Row> {
        let mut out = Vec::new();
        if let Some(root) = self.root.clone() {
            self.walk(&root, 0, &mut out);
        }
        out
    }

    /// Every entry in each loaded directory, including collapsed subtrees.
    /// Directories that have never been opened remain unloaded, so this avoids
    /// filesystem I/O on the render path.
    fn all_loaded_rows(&self) -> Vec<Row> {
        let mut out = Vec::new();
        if let Some(root) = self.root.clone() {
            self.walk_all(&root, 0, &mut out);
        }
        out
    }

    fn walk_all(&self, parent: &Path, depth: usize, out: &mut Vec<Row>) {
        if let Some(NodeState::Loaded { entries, .. }) = self.nodes.get(parent) {
            for entry in entries {
                let path = parent.join(&entry.name);
                out.push(Row::Entry {
                    path: path.clone(),
                    depth,
                    entry: entry.clone(),
                });
                if entry.is_dir {
                    self.walk_all(&path, depth + 1, out);
                }
            }
        }
    }

    fn walk(&self, parent: &Path, depth: usize, out: &mut Vec<Row>) {
        if let Some(pc) = &self.pending_create {
            if pc.parent == parent {
                out.push(Row::PendingCreate {
                    depth,
                    is_dir: pc.is_dir,
                });
            }
        }
        match self.nodes.get(parent) {
            None => {}
            Some(NodeState::Loading) => out.push(Row::Loading { depth }),
            // The failure is retained for retry/control flow and published to
            // Notifications. It must not become a second inline error row.
            Some(NodeState::Error) => {}
            Some(NodeState::Loaded { entries, has_more }) => {
                for entry in entries {
                    let path = parent.join(&entry.name);
                    if matches!(&self.edit_mode, EditMode::Rename(p) if *p == path) {
                        out.push(Row::Rename {
                            depth,
                            name: entry.name.clone(),
                            is_dir: entry.is_dir,
                        });
                    } else {
                        out.push(Row::Entry {
                            path: path.clone(),
                            depth,
                            entry: entry.clone(),
                        });
                    }
                    if entry.is_dir && self.expanded.contains(&path) {
                        self.walk(&path, depth + 1, out);
                    }
                }
                if *has_more {
                    out.push(Row::LoadMore {
                        parent: parent.to_path_buf(),
                        depth,
                    });
                }
            }
        }
    }
}

/// Presentation-ready, cheap-to-clone snapshot of one visible tree line,
/// built without filesystem access. The `uniform_list` render closure turns a `&[ExplorerRowData]`
/// viewport window into elements. Visual state (`selected` / `cut` /
/// `drop_target`) is resolved here once, not re-derived per row during render.
/// Optional diagnostic severity for an Explorer row. This is a typed hook —
/// no in-repo diagnostic source feeds it yet, so the
/// provider is always empty: no LSP or build diagnostics source is wired up yet.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DiagnosticSeverity {
    Error,
    Warning,
    Info,
    Hint,
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) enum ExplorerRowData {
    Entry {
        path: PathBuf,
        name: String,
        depth: usize,
        is_dir: bool,
        is_ignored: bool,
        expanded: bool,
        selected: bool,
        cut: bool,
        drop_target: bool,
        drag_paths: Vec<PathBuf>,
        drag_label: String,
        /// The file open in the active editor (auto-reveal channel).
        active_file: bool,
        /// Merged Git status letter, `None` for clean / untracked-
        /// ignored paths and for remote roots.
        git: Option<char>,
        /// Merged diagnostic severity (always `None`: no source feeds it).
        diag: Option<DiagnosticSeverity>,
    },
    PendingCreate {
        depth: usize,
        is_dir: bool,
    },
    Rename {
        depth: usize,
        name: String,
        is_dir: bool,
    },
    Loading {
        depth: usize,
    },
    LoadMore {
        parent: PathBuf,
        depth: usize,
    },
}

/// Turn a flattened [`Row`] list into presentation data. Pure — unit-tested
/// below; no `self`, no GPUI, no IO.
pub(crate) fn flatten_rows(
    rows: Vec<Row>,
    expanded: &HashSet<PathBuf>,
    selection: &[PathBuf],
    cut: &[PathBuf],
    drop_target: Option<&Path>,
) -> Vec<ExplorerRowData> {
    let _span = tracing::trace_span!(
        target: "labonair::perf",
        "explorer_flatten",
        rows = rows.len()
    )
    .entered();
    let multi = selection.len() > 1;
    rows.into_iter()
        .map(|row| match row {
            Row::Entry { path, depth, entry } => {
                let selected = selection.iter().any(|p| p == &path);
                let drag_paths = if selected && multi {
                    selection.to_vec()
                } else {
                    vec![path.clone()]
                };
                let drag_label = if drag_paths.len() > 1 {
                    format!("{} items", drag_paths.len())
                } else {
                    entry.name.clone()
                };
                ExplorerRowData::Entry {
                    expanded: entry.is_dir && expanded.contains(&path),
                    selected,
                    cut: cut.iter().any(|p| p == &path),
                    drop_target: entry.is_dir && drop_target == Some(path.as_path()),
                    name: entry.name,
                    is_dir: entry.is_dir,
                    is_ignored: entry.is_ignored,
                    depth,
                    drag_paths,
                    drag_label,
                    active_file: false,
                    git: None,
                    diag: None,
                    path,
                }
            }
            Row::PendingCreate { depth, is_dir } => {
                ExplorerRowData::PendingCreate { depth, is_dir }
            }
            Row::Rename {
                depth,
                name,
                is_dir,
            } => ExplorerRowData::Rename {
                depth,
                name,
                is_dir,
            },
            Row::Loading { depth } => ExplorerRowData::Loading { depth },
            Row::LoadMore { parent, depth } => ExplorerRowData::LoadMore { parent, depth },
        })
        .collect()
}

/// Depth of any flattened row (pseudo-rows included).
fn row_depth(r: &ExplorerRowData) -> usize {
    match r {
        ExplorerRowData::Entry { depth, .. }
        | ExplorerRowData::PendingCreate { depth, .. }
        | ExplorerRowData::Rename { depth, .. }
        | ExplorerRowData::Loading { depth }
        | ExplorerRowData::LoadMore { depth, .. } => *depth,
    }
}

/// Merge optional Git / diagnostic decorations and the active-file marker into
/// flattened rows. This is pure; decorations never change row geometry.
pub(crate) fn decorate_rows(
    rows: &mut [ExplorerRowData],
    active_file: Option<&Path>,
    git: &HashMap<PathBuf, char>,
    diag: &HashMap<PathBuf, DiagnosticSeverity>,
) {
    let _span = tracing::trace_span!(
        target: "labonair::perf",
        "explorer_decorate",
        rows = rows.len()
    )
    .entered();
    for row in rows.iter_mut() {
        if let ExplorerRowData::Entry {
            path,
            active_file: af,
            git: g,
            diag: d,
            ..
        } = row
        {
            *af = active_file == Some(path.as_path());
            *g = git.get(path).copied();
            *d = diag.get(path).copied();
        }
    }
}

/// Collapse single-child directory *chains* (`a/b/c` where every link has
/// exactly one child and that child is a directory) into one compressed row.
/// The input is consumed and a new list returned, so it is trivially reversible (re-run
/// [`flatten_rows`] without this pass). The surviving row keeps the *real*
/// deepest path, so selection, drag/drop and context menus are unaffected.
pub(crate) fn fold_chains(mut rows: Vec<Row>) -> Vec<Row> {
    let _span = tracing::trace_span!(
        target: "labonair::perf",
        "explorer_fold_chains",
        rows = rows.len()
    )
    .entered();
    let mut i = 0;
    while i < rows.len() {
        let Row::Entry {
            depth: d,
            entry: parent_entry,
            ..
        } = &rows[i]
        else {
            i += 1;
            continue;
        };
        if !parent_entry.is_dir {
            i += 1;
            continue;
        }
        let d = *d;
        let parent_name = parent_entry.name.clone();
        // The parent's descendant run: rows after i until depth drops back.
        let run_end = rows[i + 1..]
            .iter()
            .position(|r| row_depth_model(r) <= d)
            .map(|p| i + 1 + p)
            .unwrap_or(rows.len());
        let direct: Vec<usize> = (i + 1..run_end)
            .filter(|&k| row_depth_model(&rows[k]) == d + 1)
            .collect();
        let [only] = direct[..] else {
            i += 1;
            continue;
        };
        let Row::Entry {
            entry: child_entry, ..
        } = &rows[only]
        else {
            i += 1;
            continue;
        };
        if !child_entry.is_dir {
            i += 1;
            continue;
        }
        // Fold: drop the parent row, pull the child (and its subtree) up one
        // level, and prefix the parent's name onto the child's label.
        if let Row::Entry { entry, .. } = &mut rows[only] {
            entry.name = format!("{parent_name}/{}", entry.name);
        }
        for row in rows[only..run_end].iter_mut() {
            decrement_depth(row);
        }
        rows.remove(i);
        // Re-examine the same index — the folded row may chain further.
    }
    rows
}

fn row_depth_model(r: &Row) -> usize {
    match r {
        Row::Entry { depth, .. }
        | Row::PendingCreate { depth, .. }
        | Row::Rename { depth, .. }
        | Row::Loading { depth }
        | Row::LoadMore { depth, .. } => *depth,
    }
}

fn decrement_depth(r: &mut Row) {
    let d = match r {
        Row::Entry { depth, .. }
        | Row::PendingCreate { depth, .. }
        | Row::Rename { depth, .. }
        | Row::Loading { depth }
        | Row::LoadMore { depth, .. } => depth,
    };
    *d = d.saturating_sub(1);
}

/// The ancestor directory rows of the row at `first_visible`, ordered from
/// shallow to deep over the flattened model. The caller pins them above the list.
pub(crate) fn sticky_ancestor_indices(
    rows: &[ExplorerRowData],
    first_visible: usize,
) -> Vec<usize> {
    if first_visible == 0 || first_visible >= rows.len() {
        return Vec::new();
    }
    let target_depth = row_depth(&rows[first_visible]);
    let mut stack: Vec<usize> = Vec::new();
    for (k, row) in rows.iter().enumerate().take(first_visible) {
        let dk = row_depth(row);
        while stack
            .last()
            .is_some_and(|&last| row_depth(&rows[last]) >= dk)
        {
            stack.pop();
        }
        if matches!(
            row,
            ExplorerRowData::Entry {
                is_dir: true,
                expanded: true,
                ..
            }
        ) {
            stack.push(k);
        }
    }
    while stack
        .last()
        .is_some_and(|&last| row_depth(&rows[last]) >= target_depth)
    {
        stack.pop();
    }
    stack
}

/// Return the active file's row index. `None` — and therefore a no-op reveal — when the file is not
/// currently in the flattened tree.
pub(crate) fn reveal_target_index(rows: &[ExplorerRowData], active: &Path) -> Option<usize> {
    rows.iter()
        .position(|r| matches!(r, ExplorerRowData::Entry { path, .. } if path == active))
}

/// Bounded, blocking filesystem walk for project-wide Explorer search
/// Capped at `max_depth` levels and `max_visits` directory reads so an
/// enormous tree can't stall the walk; returns `(path, name, depth)` for
/// every entry whose name contains `query` (already lowercased by the caller).
pub(crate) fn bounded_fs_search(
    root: &Path,
    query: &str,
    show_hidden: bool,
    max_depth: usize,
    max_visits: usize,
) -> Vec<(PathBuf, String, usize, bool)> {
    let mut out = Vec::new();
    let mut visits = 0usize;
    let mut stack: Vec<(PathBuf, usize)> = vec![(root.to_path_buf(), 0)];
    while let Some((dir, depth)) = stack.pop() {
        if depth > max_depth || visits >= max_visits {
            continue;
        }
        visits += 1;
        let Ok(page) = tree::read_dir_page(&dir.to_string_lossy(), 0, PAGE_LIMIT, show_hidden)
        else {
            continue;
        };
        for e in page.entries {
            let path = dir.join(&e.name);
            let is_dir = matches!(e.kind, tree::EntryKind::Dir);
            if e.name.to_lowercase().contains(query) {
                out.push((path.clone(), e.name.clone(), depth, is_dir));
            }
            if is_dir {
                stack.push((path, depth + 1));
            }
        }
    }
    out
}

/// One decoration per path: the worktree side wins over the index side.
pub(crate) fn status_map(status: &GitStatus) -> HashMap<PathBuf, char> {
    let staged = status.staged.iter().map(|f| (&f.path, f.index_status));
    let unstaged = status.unstaged.iter().map(|f| (&f.path, f.worktree_status));
    let untracked = status.untracked.iter().map(|f| (&f.path, '?'));
    staged
        .chain(unstaged)
        .chain(untracked)
        .map(|(path, ch)| (PathBuf::from(path), ch))
        .collect()
}

/// Decorations keyed by paths under `root`. Git reports paths relative to the
/// repository root, which `prefix` (the opened folder inside it) strips off.
pub(crate) fn decorations(
    status: &GitStatus,
    prefix: &Path,
    root: &Path,
) -> HashMap<PathBuf, char> {
    let below = status_map(status)
        .into_iter()
        .filter_map(|(path, ch)| Some((path.strip_prefix(prefix).ok()?.to_path_buf(), ch)))
        .collect();
    with_ancestor_status(below)
        .into_iter()
        .map(|(path, ch)| (root.join(path), ch))
        .collect()
}

/// Severity used when several changed descendants fold into one folder
/// status — conflicts win, untracked loses.
fn git_rank(ch: char) -> u8 {
    match ch {
        'U' => 6,
        'M' | 'T' => 5,
        'D' => 4,
        'A' => 3,
        'R' | 'C' => 2,
        _ => 1,
    }
}

/// Propagate every status up to its ancestor directories (below the root), so
/// a changed file also decorates the folders that contain it. Pure — tested.
pub(crate) fn with_ancestor_status(map: HashMap<PathBuf, char>) -> HashMap<PathBuf, char> {
    let mut out = map.clone();
    for (path, ch) in &map {
        for dir in path.ancestors().skip(1) {
            if dir.as_os_str().is_empty() {
                break;
            }
            out.entry(dir.to_path_buf())
                .and_modify(|c| {
                    if git_rank(*ch) > git_rank(*c) {
                        *c = *ch;
                    }
                })
                .or_insert(*ch);
        }
    }
    out
}

/// The label tint for a Git status char.
fn git_tint(ch: char, c: &Colors) -> Hsla {
    match ch {
        'M' | 'T' => c.palette.warning,
        'A' | '?' => c.palette.success,
        'D' | 'U' => c.err,
        'R' | 'C' => c.accent,
        _ => c.muted,
    }
}

pub struct ExplorerView {
    git: Option<Arc<dyn GitService>>,
    theme: Entity<ThemeStore>,
    /// Narrow open-file / open-terminal / open-preview / active-file contract.
    /// The composition root wires it to the active workspace; this view never
    /// holds the workspace entity.
    host: ExplorerHost,
    tokio: TokioHandle,
    model: TreeModel,
    selection: Vec<PathBuf>,
    clipboard: Option<Clipboard>,
    drop_target: Option<PathBuf>,
    edit_buffer: String,
    /// Real text field backing the inline create/rename row.
    /// Lazily created on `begin_create` / `begin_rename` (needs a `Window`).
    edit_field: Option<Entity<InputState>>,
    /// Collapsible file-name filter below the Explorer toolbar. Keep the native input entity alive while
    /// it is visible so it retains focus, selection and IME state.
    search_open: bool,
    search_field: Option<Entity<InputState>>,
    context_menu: Option<(PathBuf, Point<Pixels>)>,
    /// The compact root row's `…` overflow menu anchor.
    overflow_menu: Option<Point<Pixels>>,
    /// Last painted panel width — decides whether the toolbar actions render
    /// as inline icon buttons or collapse into the `…` overflow menu.
    measured_width: Option<Pixels>,
    /// Delete confirmation dialog (paths + exit-fade state).
    confirm_delete: PresenceSlot<Vec<PathBuf>>,
    pending_delete: Option<labonair_commands::DecisionSender>,
    focus: FocusHandle,
    /// Virtual-list scroll handle — drives sticky-ancestor computation and
    /// active-file reveal.
    scroll: UniformListScrollHandle,
    /// The file open in the active editor (for auto-reveal).
    active_file: Option<PathBuf>,
    notification_destinations: HashMap<u64, PathBuf>,
    /// A pending "scroll the tree to this path" request, serviced in `render`.
    pending_reveal: Option<PathBuf>,
    /// `absolute path → git status char`, local roots only.
    git_status: HashMap<PathBuf, char>,
    /// Typed diagnostic hook — no source feeds it yet.
    diagnostics: HashMap<PathBuf, DiagnosticSeverity>,
    /// Extra project-wide search hits from the bounded async FS walk
    /// beyond what the lazily-loaded model already holds.
    search_hits: Vec<(PathBuf, String, usize, bool)>,
    /// Bumped per walk so a slow response for a stale query is discarded.
    search_gen: u64,
    /// A bounded FS walk is in flight — drives the in-panel progress hint.
    search_walking: bool,
    /// Parent directories flagged dirty by the watcher, drained on a timer.
    dirty: Arc<Mutex<HashSet<PathBuf>>>,
    watched: HashSet<PathBuf>,
    debouncer: Option<Debouncer<RecommendedWatcher>>,
    _drain: Task<()>,
}

impl EventEmitter<ExplorerEvent> for ExplorerView {}

impl ExplorerView {
    /// Enables Git status decorations for local roots.
    pub fn with_git(mut self, git: Arc<dyn GitService>) -> Self {
        self.git = Some(git);
        self
    }

    pub fn new(
        theme: Entity<ThemeStore>,
        host: ExplorerHost,
        tokio: TokioHandle,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&theme, |_, _, cx| cx.notify()).detach();
        // Auto-reveal follows the host's active editor. The
        // composition root re-notifies this view when that changes, since the
        // view no longer observes the workspace entity directly.

        let drain = cx.spawn(async move |view, cx| loop {
            cx.background_executor().timer(DRAIN_INTERVAL).await;
            if view
                .update(cx, |this, cx| this.drain_watch_events(cx))
                .is_err()
            {
                break;
            }
        });

        let this = Self {
            theme,
            host,
            tokio,
            git: None,
            model: TreeModel {
                show_hidden: Self::settings(cx).show_hidden_by_default(),
                ..TreeModel::default()
            },
            selection: Vec::new(),
            clipboard: None,
            drop_target: None,
            edit_buffer: String::new(),
            edit_field: None,
            search_open: false,
            search_field: None,
            context_menu: None,
            overflow_menu: None,
            measured_width: None,
            confirm_delete: PresenceSlot::new(),
            pending_delete: None,
            focus: cx.focus_handle(),
            scroll: UniformListScrollHandle::new(),
            active_file: None,
            notification_destinations: HashMap::new(),
            pending_reveal: None,
            git_status: HashMap::new(),
            diagnostics: HashMap::new(),
            search_hits: Vec::new(),
            search_gen: 0,
            search_walking: false,
            dirty: Arc::new(Mutex::new(HashSet::new())),
            watched: HashSet::new(),
            debouncer: None,
            _drain: drain,
        };
        let center = notification_center(cx);
        cx.subscribe(&center, |this, _, event: &NotificationActionEvent, cx| {
            if event.action_id == OPEN_DESTINATION_ACTION {
                if let Some(path) = this
                    .notification_destinations
                    .remove(&event.notification_id)
                {
                    this.load_dir(path, true, cx);
                    cx.emit(ExplorerEvent::OpenDestination);
                }
            }
        })
        .detach();
        this
    }

    /// Point the Explorer at the active working directory and retain the host
    /// identity when that path belongs to an SSH session. No-op if neither
    /// root nor remote session changed.
    pub fn set_root(&mut self, target: Option<ExplorerRootTarget>, cx: &mut Context<Self>) {
        let root = target.as_ref().map(|target| PathBuf::from(&target.path));
        let remote = target.and_then(|target| target.remote);
        let remote_changed = self.model.remote_target != remote;
        self.model.remote_target = remote;
        let root_changed = self.model.set_root(root);
        if !root_changed {
            if !remote_changed {
                return;
            }
            // Path string unchanged but local/remote flipped underneath it —
            // force the same reset `set_root` does on an actual path change.
            self.model.generation += 1;
            self.model.nodes.clear();
            self.model.expanded.clear();
            self.model.pending_create = None;
            self.model.edit_mode = EditMode::None;
        }
        if let Some(reply) = self.pending_delete.take() {
            reply.send(Decision::Cancelled);
        }
        self.selection.clear();
        self.clipboard = None;
        self.drop_target = None;
        self.context_menu = None;
        self.overflow_menu = None;
        self.confirm_delete = PresenceSlot::new();
        self.edit_buffer.clear();
        self.edit_field = None;
        self.git_status.clear();
        self.search_hits.clear();
        if let Some(root) = self.model.root.clone() {
            self.load_dir(root, false, cx);
        }
        self.sync_watchers();
        self.poll_git(cx);
        self.reveal_active_file(cx);
        cx.notify();
    }

    /// Resolved Explorer settings, falling back to the shipped defaults when
    /// the settings store isn't up yet (headless tests).
    fn settings(cx: &App) -> ExplorerSettings {
        ExplorerSettings::try_get(cx)
            .cloned()
            .unwrap_or_else(|| ExplorerSettings::from_settings(&Default::default()))
    }

    /// The host's active editor changed — re-evaluate auto-reveal. Called by
    /// the composition root, which observes the workspace on this view's behalf.
    pub fn notify_active_file_changed(&mut self, cx: &mut Context<Self>) {
        self.reveal_active_file(cx);
    }

    /// When auto-reveal is on, expand the active file's ancestor
    /// directories, mark it, and queue a scroll. No-op when the setting is
    /// off or the file is not under the current root.
    fn reveal_active_file(&mut self, cx: &mut Context<Self>) {
        if !Self::settings(cx).auto_reveal_active_file() {
            if self.active_file.take().is_some() {
                cx.notify();
            }
            return;
        }
        let Some(root) = self.model.root.clone() else {
            return;
        };
        let path = self.host.active_file_path(cx).map(PathBuf::from);
        let Some(path) = path.filter(|p| p.starts_with(&root)) else {
            if self.active_file.take().is_some() {
                cx.notify();
            }
            return;
        };
        if self.active_file.as_deref() == Some(path.as_path()) {
            return;
        }
        // Expand + lazily load every ancestor directory between root and file.
        if let Ok(rel) = path.strip_prefix(&root) {
            let mut cur = root.clone();
            for comp in rel.components() {
                let next = cur.join(comp.as_os_str());
                if next != path {
                    self.model.expanded.insert(next.clone());
                    self.load_dir(next.clone(), false, cx);
                }
                cur = next;
            }
        }
        self.active_file = Some(path.clone());
        self.pending_reveal = Some(path);
        cx.notify();
    }

    fn dispatch_command(&self, id: CommandId, mut args: serde_json::Value, cx: &mut Context<Self>) {
        let Some(root) = self.model.root.as_ref() else {
            return;
        };
        let Some(object) = args.as_object_mut() else {
            return;
        };
        object.insert(
            "root".to_string(),
            serde_json::Value::String(root.to_string_lossy().into_owned()),
        );
        if let Some(remote) = &self.model.remote_target {
            object.insert(
                "host".to_string(),
                serde_json::Value::String(remote.host_id.clone()),
            );
        }
        labonair_commands::dispatch_user(cx, id, args);
    }

    fn dispatch_delete(&self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        self.dispatch_command(
            command_provider::DELETE,
            serde_json::json!({"paths": paths_argument(paths)}),
            cx,
        );
    }

    /// Refresh Git status decorations for a local root off the GPUI thread. Remote roots degrade
    /// gracefully — no decorations, same row geometry.
    fn poll_git(&mut self, cx: &mut Context<Self>) {
        if !Self::settings(cx).git_decorations() || self.is_remote() {
            self.git_status.clear();
            return;
        }
        let Some(root) = self.model.root.clone() else {
            return;
        };
        if !root.is_absolute() {
            return;
        }
        let Some(git) = self.git.clone() else {
            return;
        };
        let request = self.tokio.spawn(async move {
            let path = root.to_string_lossy().into_owned();
            let repo = git.repo_root(path.clone(), None).await.ok()?;
            let status = git.status(path, None).await.ok()?;
            // Git resolves symlinks in the top level it reports.
            let real = tokio::fs::canonicalize(&root).await.ok()?;
            let prefix = real.strip_prefix(repo.trim_end()).ok()?.to_path_buf();
            Some((root, prefix, status))
        });
        cx.spawn(async move |view, cx| {
            let result = request.await.ok().flatten();
            let _ = view.update(cx, |this, cx| {
                let map = match result {
                    Some((root, prefix, status)) if this.model.root.as_ref() == Some(&root) => {
                        decorations(&status, &prefix, &root)
                    }
                    Some(_) => return,
                    None => HashMap::new(),
                };
                if map != this.git_status {
                    this.git_status = map;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Kick off a bounded, off-thread FS walk for the current
    /// query so search reaches directories lazy loading never opened.
    fn spawn_search_walk(&mut self, cx: &mut Context<Self>) {
        let query = self.search_query(cx);
        self.search_gen += 1;
        let gen = self.search_gen;
        if query.is_empty() {
            self.search_hits.clear();
            self.search_walking = false;
            cx.notify();
            return;
        }
        if self.is_remote() {
            return;
        }
        let Some(root) = self.model.root.clone() else {
            return;
        };
        if !root.is_absolute() {
            return;
        }
        let show_hidden = self.model.show_hidden;
        self.search_walking = true;
        cx.notify();
        cx.spawn(async move |view, cx| {
            let hits = cx
                .background_executor()
                .spawn(async move {
                    bounded_fs_search(
                        &root,
                        &query,
                        show_hidden,
                        SEARCH_MAX_DEPTH,
                        SEARCH_MAX_VISITS,
                    )
                })
                .await;
            let _ = view.update(cx, |this, cx| {
                if this.search_gen != gen {
                    return;
                }
                this.search_hits = hits;
                this.search_walking = false;
                cx.notify();
            });
        })
        .detach();
    }

    /// Whether the current root lives on a remote host rather than the local
    /// disk. Gates local-only Git decorations, project-wide search, paste and
    /// drag/drop so a remote path can't be mistaken for a local one.
    fn is_remote(&self) -> bool {
        self.model.remote_target.is_some()
    }

    /// Whether "Open in Terminal" lands in a terminal that already exists
    /// (remote root with a connected SSH terminal of its host) rather than
    /// opening a new one.
    fn reveals_existing_terminal(&self, cx: &App) -> bool {
        self.model
            .remote_target
            .as_ref()
            .is_some_and(|target| self.host.has_remote_terminal(&target.host_id, cx))
    }

    fn remote_session_id(&self) -> Option<String> {
        self.model
            .remote_target
            .as_ref()
            .map(|target| target.session_id.clone())
    }

    fn notify_remote_unsupported(&self, action: &str, cx: &mut Context<Self>) {
        notification_center(cx).update(cx, |center, cx| {
            center.push(
                Notification::problem(
                    &crate::problems::NOT_SUPPORTED_OVER_SSH_YET,
                    format!("{action} isn't supported for remote folders yet."),
                )
                .source("explorer")
                .dedupe_key(format!("explorer:remote-unsupported:{action}")),
                cx,
            );
        });
    }

    fn notify_file_operation_success(
        &mut self,
        title: &'static str,
        summary: String,
        destination: PathBuf,
        cx: &mut Context<Self>,
    ) {
        let center = notification_center(cx);
        let id = center.update(cx, |center, cx| {
            center.push(
                Notification::success(title, summary)
                    .source("explorer")
                    .action(OPEN_DESTINATION_ACTION, "Open destination")
                    .toast_for(Duration::from_secs(8)),
                cx,
            )
        });
        let retained_ids: HashSet<_> = center
            .read(cx)
            .snapshots()
            .into_iter()
            .map(|notification| notification.id)
            .collect();
        self.notification_destinations
            .retain(|notification_id, _| retained_ids.contains(notification_id));
        if let Some(id) = id {
            self.notification_destinations.insert(id, destination);
        }
    }

    /// Announce a remote Explorer job. Hidden for the first 300ms so quick
    /// listings never flash the statusbar.
    fn begin_activity(
        message: String,
        cx: &mut Context<Self>,
    ) -> Option<(Entity<ActivityCenter>, u64)> {
        let center = try_activity_center(cx)?;
        let draft = ActivityDraft::new(ActivityKind::FileJob, "explorer", message)
            .show_after(Duration::from_millis(300));
        let id = center.update(cx, |center, cx| center.begin(draft, cx));
        Some((center, id))
    }

    fn end_activity(activity: Option<(Entity<ActivityCenter>, u64)>, cx: &mut gpui::AsyncApp) {
        if let Some((center, id)) = activity {
            center.update(cx, |center, cx| center.finish(id, cx)).ok();
        }
    }

    fn load_dir(&mut self, path: PathBuf, force: bool, cx: &mut Context<Self>) {
        if !force && !self.model.needs_load(&path) {
            return;
        }
        // A refresh of an already-loaded directory (fs-watch churn, manual
        // "Refresh") keeps showing its current entries until the re-fetch
        // lands instead of flashing a `Row::Loading` placeholder over the
        // whole subtree — that collapse/repopulate was the Explorer flicker.
        let already_loaded = matches!(self.model.nodes.get(&path), Some(NodeState::Loaded { .. }));
        if !already_loaded {
            self.model.mark_loading(path.clone());
            cx.notify();
        }

        let gen = self.model.generation();
        let show_hidden = self.model.show_hidden;
        let path_str = path.to_string_lossy().to_string();

        if let Some(ssh_id) = self.remote_session_id() {
            let remote = self.host.remote_service();
            let label = path.file_name().map_or_else(
                || path_str.clone(),
                |name| name.to_string_lossy().to_string(),
            );
            let activity = Self::begin_activity(format!("Loading {label}\u{2026}"), cx);
            let jh = self
                .tokio
                .spawn(async move { remote.read_dir(ssh_id, path_str).await });
            cx.spawn(async move |view, cx| {
                let result = jh.await.unwrap_or_else(|e| Err(e.to_string()));
                Self::end_activity(activity, cx);
                let _ = view.update(cx, |this, cx| {
                    if this.model.generation() != gen {
                        return;
                    }
                    let new_state = match result {
                        Ok(list) => {
                            let mut entries: Vec<Entry> = list
                                .into_iter()
                                .filter(|e| show_hidden || !e.name.starts_with('.'))
                                .map(|e| Entry {
                                    name: e.name,
                                    is_dir: e.is_dir,
                                    is_ignored: false,
                                })
                                .collect();
                            entries.sort_by(|a, b| {
                                b.is_dir
                                    .cmp(&a.is_dir)
                                    .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                            });
                            NodeState::Loaded {
                                entries,
                                has_more: false,
                            }
                        }
                        Err(message) => {
                            let path_label = path.display().to_string();
                            notification_center(cx).update(cx, |center, cx| {
                                center.push(
                                    Notification::problem(
                                        &crate::problems::FOLDER_LOAD_FAILED,
                                        "Could not read the remote directory.",
                                    )
                                    .source("explorer")
                                    .details(message.clone())
                                    .dedupe_key(format!("explorer:load:{path_label}")),
                                    cx,
                                );
                            });
                            NodeState::Error
                        }
                    };
                    // Skip the write + notify entirely when a background
                    // refresh came back identical to what's already shown.
                    if this.model.nodes.get(&path) != Some(&new_state) {
                        this.model.set_node(path.clone(), new_state);
                        cx.notify();
                    }
                });
            })
            .detach();
            return;
        }

        cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { tree::read_dir_page(&path_str, 0, PAGE_LIMIT, show_hidden) })
                .await;
            let _ = view.update(cx, |this, cx| {
                if this.model.generation() != gen {
                    return;
                }
                let new_state = match result {
                    Ok(page) => {
                        let entries = page
                            .entries
                            .into_iter()
                            .map(|e| Entry {
                                name: e.name,
                                is_dir: matches!(e.kind, tree::EntryKind::Dir),
                                is_ignored: e.is_ignored,
                            })
                            .collect();
                        NodeState::Loaded {
                            entries,
                            has_more: page.has_more,
                        }
                    }
                    Err(message) => {
                        let path_label = path.display().to_string();
                        notification_center(cx).update(cx, |center, cx| {
                            center.push(
                                Notification::problem(
                                    &crate::problems::FOLDER_LOAD_FAILED,
                                    "Could not read the directory.",
                                )
                                .source("explorer")
                                .details(message.clone())
                                .dedupe_key(format!("explorer:load:{path_label}")),
                                cx,
                            );
                        });
                        NodeState::Error
                    }
                };
                // Skip the write + notify entirely when a background refresh
                // (fs-watch debounce, manual Refresh) came back identical to
                // what's already on screen — this is what stops the sidebar
                // from flashing empty/"Loading" on every no-op checkup.
                if this.model.nodes.get(&path) != Some(&new_state) {
                    this.model.set_node(path.clone(), new_state);
                    this.sync_watchers();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn toggle_expanded(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.model.toggle_expanded(path.clone()) {
            self.load_dir(path, false, cx);
        }
        cx.notify();
    }

    fn toggle_show_hidden(&mut self, cx: &mut Context<Self>) {
        for path in self.model.toggle_show_hidden() {
            self.load_dir(path, true, cx);
        }
        cx.notify();
    }

    fn toggle_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_open = !self.search_open;
        if self.search_open {
            let field = self.search_field.get_or_insert_with(|| {
                let field =
                    cx.new(|cx| InputState::new(window, cx).placeholder("Search files\u{2026}"));
                cx.subscribe(&field, |this, _, ev: &InputEvent, cx| {
                    if matches!(ev, InputEvent::Change) {
                        this.spawn_search_walk(cx);
                        cx.notify();
                    }
                })
                .detach();
                field
            });
            field.update(cx, |state, cx| state.focus(window, cx));
        } else {
            // Closing search drops the transient overlay + its extra hits.
            self.search_hits.clear();
            self.search_walking = false;
        }
        cx.notify();
    }

    fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(field) = &self.search_field {
            field.update(cx, |state, cx| state.set_value("", window, cx));
        }
        self.search_hits.clear();
        self.search_walking = false;
        cx.notify();
    }

    fn select(&mut self, path: PathBuf, additive: bool, cx: &mut Context<Self>) {
        if additive {
            if let Some(i) = self.selection.iter().position(|p| p == &path) {
                self.selection.remove(i);
            } else {
                self.selection.push(path);
            }
        } else {
            self.selection.clear();
            self.selection.push(path);
        }
        cx.notify();
    }

    fn is_selected(&self, path: &Path) -> bool {
        self.selection.iter().any(|p| p == path)
    }

    /// Paths a drag/copy/cut acts on: the whole selection when `path` is part
    /// of it, otherwise just `path`.
    fn action_paths(&self, path: &Path) -> Vec<PathBuf> {
        if self.is_selected(path) && self.selection.len() > 1 {
            self.selection.clone()
        } else {
            vec![path.to_path_buf()]
        }
    }

    fn clip_set(&mut self, op: ClipOp, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        self.context_menu = None;
        if paths.is_empty() {
            return;
        }
        self.clipboard = Some(Clipboard { op, paths });
        cx.notify();
    }

    fn clip_clear(&mut self, cx: &mut Context<Self>) {
        self.clipboard = None;
        cx.notify();
    }

    /// Drop of a dragged row (or rows) onto a directory — move.
    fn drop_move(&mut self, srcs: Vec<PathBuf>, dest_dir: PathBuf, cx: &mut Context<Self>) {
        self.drop_target = None;
        if self.is_remote() {
            self.notify_remote_unsupported("Moving files", cx);
            return;
        }
        let srcs: Vec<PathBuf> = srcs
            .into_iter()
            .filter(|s| can_drop_into(s, &dest_dir))
            .collect();
        if srcs.is_empty() {
            return;
        }
        let mut reload: Vec<PathBuf> = vec![dest_dir.clone()];
        let mut paths = Vec::new();
        for s in &srcs {
            if let Some(parent) = s.parent() {
                reload.push(parent.to_path_buf());
            }
            self.model.expanded.remove(s);
            paths.push(s.to_string_lossy().to_string());
        }
        self.selection.clear();
        let count = paths.len();
        let action_destination = dest_dir.clone();
        let dir_s = dest_dir.to_string_lossy().to_string();
        cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    for p in &paths {
                        mutate::move_into_sync(p, &dir_s)?;
                    }
                    Ok::<(), String>(())
                })
                .await;
            let _ = view.update(cx, |this, cx| match result {
                Ok(()) => {
                    for d in reload {
                        this.load_dir(d, true, cx);
                    }
                    this.notify_file_operation_success(
                        "Files moved",
                        format!("{count} item{} moved.", if count == 1 { "" } else { "s" }),
                        action_destination,
                        cx,
                    );
                }
                Err(message) => {
                    notification_center(cx).update(cx, |c, cx| {
                        c.push(
                            Notification::problem(&crate::problems::MOVE_FAILED, message)
                                .source("explorer")
                                .toast_for(Duration::from_secs(8)),
                            cx,
                        );
                    });
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// External OS file drop into the tree — copy into the target directory.
    fn drop_external(&mut self, srcs: Vec<PathBuf>, dest_dir: PathBuf, cx: &mut Context<Self>) {
        self.drop_target = None;
        if srcs.is_empty() {
            return;
        }
        if self.is_remote() {
            self.notify_remote_unsupported("Copying files in", cx);
            return;
        }
        let paths: Vec<String> = srcs
            .iter()
            .map(|p| p.to_string_lossy().to_string())
            .collect();
        let dir_s = dest_dir.to_string_lossy().to_string();
        cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { mutate::copy_into_sync(&paths, &dir_s).map(|v| v.len()) })
                .await;
            let _ = view.update(cx, |this, cx| match result {
                Ok(n) => {
                    let action_destination = dest_dir.clone();
                    this.load_dir(dest_dir, true, cx);
                    this.notify_file_operation_success(
                        "Files copied",
                        format!("{n} item{} copied.", if n == 1 { "" } else { "s" }),
                        action_destination,
                        cx,
                    );
                }
                Err(message) => {
                    notification_center(cx).update(cx, |c, cx| {
                        c.push(
                            Notification::problem(&crate::problems::COPY_FAILED, message)
                                .source("explorer")
                                .toast_for(Duration::from_secs(8)),
                            cx,
                        );
                    });
                }
            });
        })
        .detach();
        cx.notify();
    }

    // --- inline create / rename ---

    /// Spins up the real [`InputState`] for the inline row, seeds it with
    /// `initial`, focuses it and wires Enter → commit.
    fn open_edit_field(&mut self, initial: &str, window: &mut Window, cx: &mut Context<Self>) {
        let initial = initial.to_string();
        let field = cx.new(|cx| InputState::new(window, cx).default_value(initial));
        let view = cx.entity();
        window
            .subscribe(&field, cx, move |_, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    view.update(cx, |this, cx| {
                        this.commit_edit(cx);
                        window.focus(&this.focus);
                    });
                }
            })
            .detach();
        field.update(cx, |state, cx| state.focus(window, cx));
        self.edit_field = Some(field);
    }

    fn begin_create(
        &mut self,
        parent: PathBuf,
        is_dir: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = None;
        self.model.expanded.insert(parent.clone());
        self.load_dir(parent.clone(), false, cx);
        self.model.pending_create = Some(PendingCreate { parent, is_dir });
        self.model.edit_mode = EditMode::Create;
        self.edit_buffer.clear();
        self.open_edit_field("", window, cx);
        cx.notify();
    }

    fn begin_rename(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.context_menu = None;
        self.edit_buffer = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        self.model.edit_mode = EditMode::Rename(path);
        self.model.pending_create = None;
        let seed = self.edit_buffer.clone();
        self.open_edit_field(&seed, window, cx);
        cx.notify();
    }

    fn cancel_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.model.edit_mode = EditMode::None;
        self.model.pending_create = None;
        self.edit_buffer.clear();
        self.edit_field = None;
        window.focus(&self.focus);
        cx.notify();
    }

    fn commit_edit(&mut self, cx: &mut Context<Self>) {
        if let Some(field) = &self.edit_field {
            self.edit_buffer = field.read(cx).value().to_string();
        }
        let name = self.edit_buffer.trim().to_string();
        let edit_mode = std::mem::replace(&mut self.model.edit_mode, EditMode::None);
        let pending_create = self.model.pending_create.take();
        self.edit_buffer.clear();
        self.edit_field = None;

        match edit_mode {
            EditMode::None => {}
            EditMode::Create => {
                if !name.is_empty() {
                    if let Some(pending) = pending_create {
                        let id = if pending.is_dir {
                            command_provider::NEW_FOLDER
                        } else {
                            command_provider::NEW_FILE
                        };
                        self.dispatch_command(
                            id,
                            serde_json::json!({"dir": path_argument(&pending.parent), "name": name}),
                            cx,
                        );
                    }
                }
            }
            EditMode::Rename(from) => {
                if !name.is_empty()
                    && Some(name.as_str()) != from.file_name().and_then(|n| n.to_str())
                {
                    self.dispatch_command(
                        command_provider::RENAME,
                        serde_json::json!({"path": path_argument(&from), "name": name}),
                        cx,
                    );
                }
            }
        }
        cx.notify();
    }

    fn request_delete(
        &mut self,
        paths: Vec<PathBuf>,
        reply: labonair_commands::DecisionSender,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = None;
        if let Some(pending) = self.pending_delete.take() {
            pending.send(Decision::Cancelled);
        }
        self.pending_delete = Some(reply);
        self.confirm_delete.open(paths);
        cx.notify();
    }

    /// Dismiss the delete confirmation with an exit fade (idempotent).
    fn close_delete_confirm(&mut self, cx: &mut Context<Self>) {
        let motion = Palette::from_theme(self.theme.read(cx)).motion;
        self.confirm_delete.close(&motion);
        if let Some(reply) = self.pending_delete.take() {
            reply.send(Decision::Cancelled);
        }
        cx.notify();
    }

    fn confirm_delete_now(&mut self, cx: &mut Context<Self>) {
        let Some(_) = self
            .confirm_delete
            .mounted()
            .filter(|(_, closing)| !closing)
        else {
            return;
        };
        let motion = Palette::from_theme(self.theme.read(cx)).motion;
        self.confirm_delete.close(&motion);
        if let Some(reply) = self.pending_delete.take() {
            reply.send(Decision::Confirmed);
        }
        cx.notify();
    }

    // --- context-menu actions ---

    /// The current local root directory, if any.
    pub fn root(&self) -> Option<PathBuf> {
        self.model.root.clone()
    }

    fn sync_watchers(&mut self) {
        let target: HashSet<PathBuf> = self
            .model
            .watch_targets()
            .into_iter()
            .filter(|p| p.is_dir())
            .collect();

        if target == self.watched {
            return;
        }

        if self.debouncer.is_none() {
            let dirty = self.dirty.clone();
            match new_debouncer(
                WATCH_DEBOUNCE,
                move |res: notify_debouncer_mini::DebounceEventResult| {
                    if let Ok(events) = res {
                        let mut set = dirty
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        for ev in events {
                            if let Some(parent) = ev.path.parent() {
                                set.insert(parent.to_path_buf());
                            }
                        }
                    }
                },
            ) {
                Ok(d) => self.debouncer = Some(d),
                Err(err) => {
                    tracing::warn!(%err, "explorer: failed to create fs watcher");
                    return;
                }
            }
        }

        let Some(debouncer) = self.debouncer.as_mut() else {
            return;
        };
        for path in target.difference(&self.watched) {
            let _ = debouncer.watcher().watch(path, RecursiveMode::NonRecursive);
        }
        for path in self.watched.difference(&target) {
            let _ = debouncer.watcher().unwatch(path);
        }
        self.watched = target;
    }

    fn drain_watch_events(&mut self, cx: &mut Context<Self>) {
        let dirs: Vec<PathBuf> = {
            let mut set = self
                .dirty
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if set.is_empty() {
                return;
            }
            set.drain().collect()
        };
        let mut changed = false;
        for dir in dirs {
            if self.model.nodes.contains_key(&dir) {
                self.load_dir(dir, true, cx);
                changed = true;
            }
        }
        // A filesystem change under the root may also change Git status.
        if changed {
            self.poll_git(cx);
        }
    }
}

impl Focusable for ExplorerView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

#[derive(Clone, Copy)]
struct Colors {
    fg: Hsla,
    muted: Hsla,
    accent: Hsla,
    border: Hsla,
    card: Hsla,
    err: Hsla,
    palette: Palette,
}

impl Render for ExplorerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _span =
            tracing::trace_span!(target: "labonair::perf", "render", view = "explorer_panel")
                .entered();
        let probe = labonair_render_diagnostics::render_probe("explorer_panel", window, cx);
        let motion = Palette::from_theme(self.theme.read(cx)).motion;
        self.confirm_delete.tick(&motion);
        let c = {
            let t = self.theme.read(cx);
            Colors {
                fg: t.foreground(),
                muted: t.muted_foreground(),
                accent: t.accent(),
                border: t.border(),
                card: t.card(),
                err: t.status_error(),
                palette: Palette::from_theme(t),
            }
        };

        let Some(root) = self.model.root.clone() else {
            return div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .px_3()
                .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                .text_color(c.muted)
                .child("No working directory")
                .into_any_element();
        };

        let root_name = root
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| root.to_string_lossy().to_string());

        let (root_icon, color_icons) = {
            let theme = self.theme.read(cx);
            let icon_theme = theme.icon_theme();
            (
                icon_for_path(icon_theme, &root_name, true, false),
                icon_theme.color_icons,
            )
        };
        let show_inline_actions = self.measured_width.is_none_or(|w| w >= px(232.0));

        let mut toolbar = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_1()
            .px_2()
            .py_1()
            .border_b_1()
            .border_color(c.border)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                    .text_color(c.fg)
                    .child(if color_icons {
                        svg_artwork(root_icon)
                            .size(px(15.0))
                            .flex_none()
                            .into_any_element()
                    } else {
                        svg_path(root_icon, c.muted)
                            .size(px(15.0))
                            .into_any_element()
                    })
                    .child(
                        div()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(SharedString::from(root_name)),
                    ),
            )
            .child(
                icon_button_builder("search", c.palette, IconName::MagnifyingGlass)
                    .size(ButtonSize::IconXs)
                    .tooltip("Search")
                    .render()
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.toggle_search(window, cx)
                    })),
            );
        if let Some(follows) = self.host.follows(cx) {
            toolbar =
                toolbar.child(
                    icon_button_builder("explorer-follow", c.palette, IconName::Link)
                        .size(ButtonSize::IconXs)
                        .selected(follows)
                        .tooltip(if follows {
                            "Following this pane's folder — click to stay here"
                        } else {
                            "Staying put — click to follow this pane's folder"
                        })
                        .render()
                        .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                            this.host.toggle_follow(cx)
                        })),
                );
        }

        if show_inline_actions {
            let nf_root = root.clone();
            let nd_root = root.clone();
            let rf_root = root.clone();
            let show_hidden = self.model.show_hidden;
            toolbar = toolbar
                .child(
                    icon_button_builder("explorer-new-file", c.palette, IconName::File)
                        .size(ButtonSize::IconXs)
                        .tooltip("New File")
                        .render()
                        .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                            this.dispatch_command(
                                command_provider::NEW_FILE,
                                serde_json::json!({"dir": path_argument(&nf_root)}),
                                cx,
                            )
                        })),
                )
                .child(
                    icon_button_builder("explorer-new-folder", c.palette, IconName::Folder)
                        .size(ButtonSize::IconXs)
                        .tooltip("New Folder")
                        .render()
                        .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                            this.dispatch_command(
                                command_provider::NEW_FOLDER,
                                serde_json::json!({"dir": path_argument(&nd_root)}),
                                cx,
                            )
                        })),
                )
                .child(
                    icon_button_builder("explorer-refresh", c.palette, IconName::RotateCw)
                        .size(ButtonSize::IconXs)
                        .tooltip("Refresh")
                        .render()
                        .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                            this.dispatch_command(
                                command_provider::REFRESH,
                                serde_json::json!({"root": path_argument(&rf_root)}),
                                cx,
                            )
                        })),
                )
                .child(
                    icon_button_builder(
                        "explorer-toggle-hidden",
                        c.palette,
                        if show_hidden {
                            IconName::EyeOff
                        } else {
                            IconName::Eye
                        },
                    )
                    .size(ButtonSize::IconXs)
                    .tooltip("Toggle Hidden Files")
                    .render()
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, _window, cx| this.toggle_show_hidden(cx),
                    )),
                );
        } else {
            toolbar = toolbar.child(
                icon_button_builder("explorer-overflow", c.palette, IconName::Ellipsis)
                    .size(ButtonSize::IconXs)
                    .tooltip("More")
                    .render()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, ev: &MouseDownEvent, _window, cx| {
                            this.overflow_menu = Some(ev.position);
                            cx.notify();
                        }),
                    ),
            );
        }

        let search = self.render_search(c, window, cx);

        let root_drop = root.clone();
        let root_ext = root.clone();
        let root_over = root.clone();
        let settings = Self::settings(cx);
        let query = self.search_query(cx);
        let searching = !query.is_empty();
        let mut rows = if searching {
            self.search_rows(&query)
        } else {
            self.model.rows()
        };
        if settings.fold_single_child_dirs() && !searching {
            rows = fold_chains(rows);
        }
        let cut_paths: Vec<PathBuf> = self
            .clipboard
            .as_ref()
            .filter(|c| c.op == ClipOp::Cut)
            .map(|c| c.paths.clone())
            .unwrap_or_default();
        let mut data = flatten_rows(
            rows,
            &self.model.expanded,
            &self.selection,
            &cut_paths,
            self.drop_target.as_deref(),
        );
        // Merge Git / diagnostic decorations + the active-file
        // marker at the presentation boundary (never changes row geometry).
        decorate_rows(
            &mut data,
            self.active_file.as_deref(),
            &self.git_status,
            &self.diagnostics,
        );
        let empty_search = data.is_empty() && searching;
        let view = cx.entity();
        let theme = self.theme.clone();
        let edit_field = self.edit_field.clone();

        // Service a queued active-file reveal now that `data` is
        // final — expand happened in `reveal_active_file`, this just scrolls.
        if let Some(target) = self.pending_reveal.take() {
            if let Some(ix) = reveal_target_index(&data, &target) {
                self.scroll.scroll_to_item(ix, ScrollStrategy::Center);
            }
        }

        // Ancestor rows for the current scroll position, pinned
        // above the virtual list. Independent computation over `data`.
        let indent_guides = settings.indent_guides();
        let sticky: Vec<gpui::AnyElement> = if settings.sticky_ancestors() && !empty_search {
            let row_h: f32 = c.palette.density_tokens().tree_row_height().into();
            let first_visible = if row_h > 0.0 {
                (f32::from(-self.scroll.0.borrow().base_handle.offset().y) / row_h).floor() as usize
            } else {
                0
            };
            sticky_ancestor_indices(&data, first_visible.min(data.len().saturating_sub(1)))
                .into_iter()
                .map(|ix| {
                    explorer_row_element(
                        &data[ix],
                        c,
                        indent_guides,
                        &view,
                        &theme,
                        &edit_field,
                        cx,
                    )
                })
                .collect()
        } else {
            Vec::new()
        };

        let list_body: gpui::AnyElement = if empty_search && !self.search_walking {
            div()
                .px_3()
                .py_2()
                .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                .text_color(c.muted)
                .child("No matches")
                .into_any_element()
        } else {
            // Virtualised: only the visible `[start..end]`
            // window is turned into elements. The closure gets only
            // `&mut Window, &mut App` — handlers go through `view.update(..)`.
            uniform_list("explorer-rows", data.len(), move |range, _win, cx| {
                let _span = tracing::trace_span!(
                    target: "labonair::perf",
                    "explorer_viewport_build",
                    built = range.len(),
                    total = data.len()
                )
                .entered();
                range
                    .map(|i| {
                        explorer_row_element(
                            &data[i],
                            c,
                            indent_guides,
                            &view,
                            &theme,
                            &edit_field,
                            cx,
                        )
                    })
                    .collect::<Vec<_>>()
            })
            .track_scroll(self.scroll.clone())
            .flex_1()
            .into_any_element()
        };

        // Transient in-panel progress hint while the bounded FS
        // walk runs (walk is off-thread — see `spawn_search_walk`).
        let walk_hint = self.search_walking.then(|| {
            div()
                .px_3()
                .py_1()
                .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                .text_color(c.muted)
                .child("Searching project\u{2026}")
        });

        // Sticky ancestor strip with a subtle bottom boundary.
        let sticky_strip = (!sticky.is_empty()).then(|| {
            div()
                .flex()
                .flex_col()
                .bg(c.palette.bg)
                .border_b_1()
                .border_color(c.border)
                .children(sticky)
        });

        let list = div()
            .id("explorer-list")
            .flex_1()
            .flex()
            .flex_col()
            .min_h_0()
            .children(sticky_strip)
            .children(walk_hint)
            .on_drag_move(cx.listener(
                move |this, _: &gpui::DragMoveEvent<DraggedPaths>, _w, cx| {
                    // Empty space / non-folder rows → drop into the root.
                    if this.drop_target.as_deref() != Some(root_over.as_path()) {
                        this.drop_target = Some(root_over.clone());
                        cx.notify();
                    }
                },
            ))
            .on_drop(cx.listener(move |this, d: &DraggedPaths, _w, cx| {
                this.drop_move(d.paths.clone(), root_drop.clone(), cx);
            }))
            .on_drop(cx.listener(move |this, d: &ExternalPaths, _w, cx| {
                this.drop_external(d.paths().to_vec(), root_ext.clone(), cx);
            }))
            .child(list_body);

        let mut container = div()
            .id("explorer")
            .track_focus(&self.focus)
            .relative()
            .flex_1()
            .flex()
            .flex_col()
            .text_color(c.fg)
            .on_key_down(cx.listener(Self::on_key))
            .child({
                let probe = cx.weak_entity();
                canvas(
                    move |bounds, _window, cx| {
                        let _ = probe.update(cx, |this, cx| {
                            if this.measured_width != Some(bounds.size.width) {
                                this.measured_width = Some(bounds.size.width);
                                cx.notify();
                            }
                        });
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full()
            })
            .child(toolbar)
            .children(search)
            .children(self.render_clip_banner(c, cx))
            .child(list);

        if let Some((target, pos)) = self.context_menu.clone() {
            container = container.child(self.render_context_menu(target, pos, c, cx));
        }
        if let Some(pos) = self.overflow_menu {
            container = container.child(self.render_overflow_menu(pos, root.clone(), cx));
        }
        if let Some((target, closing)) = self
            .confirm_delete
            .mounted()
            .map(|(path, closing)| (path.clone(), closing))
        {
            container = container.child(self.render_delete_confirm(target, closing, c, cx));
        }

        container.children(probe.flash_layer()).into_any_element()
    }
}

impl ExplorerView {
    /// Reference-aligned compact search strip. The native tree is already
    /// lazy-loaded, so filtering the loaded rows is instantaneous and does
    /// not turn a toolbar gesture into filesystem I/O.
    fn render_search(
        &self,
        c: Colors,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        if !self.search_open {
            return None;
        }
        let field = self.search_field.as_ref()?.clone();
        let has_query = !field.read(cx).value().trim().is_empty();
        let clear = has_query.then(|| {
            search_clear_button(
                "clear-search",
                c.palette,
                cx.listener(|this, _: &ClickEvent, window, cx| this.clear_search(window, cx)),
            )
            .into_any_element()
        });
        let focused = field.read(cx).focus_handle(cx).is_focused(window);

        Some(
            search_field(
                "explorer-search",
                c.palette,
                focused,
                search_input(&field, c.palette),
                clear,
            )
            .w_full()
            .items_center()
            .mx_2()
            .my(px(6.0))
            .into_any_element(),
        )
    }

    fn search_query(&self, cx: &App) -> String {
        self.search_field
            .as_ref()
            .map(|field| field.read(cx).value().trim().to_lowercase())
            .unwrap_or_default()
    }

    /// Search results combine loaded directory matches with bounded async
    /// filesystem-walk hits for unloaded subtrees. Results are de-duplicated by path.
    fn search_rows(&self, query: &str) -> Vec<Row> {
        let mut seen: HashSet<PathBuf> = HashSet::new();
        let mut out: Vec<Row> = Vec::new();
        for row in self.model.all_loaded_rows() {
            if let Row::Entry { path, entry, depth } = row {
                if entry.name.to_lowercase().contains(query) {
                    seen.insert(path.clone());
                    out.push(Row::Entry { path, depth, entry });
                }
            }
        }
        for (path, name, depth, is_dir) in &self.search_hits {
            if seen.insert(path.clone()) {
                out.push(Row::Entry {
                    path: path.clone(),
                    depth: *depth,
                    entry: Entry {
                        name: name.clone(),
                        is_dir: *is_dir,
                        is_ignored: false,
                    },
                });
            }
        }
        out
    }

    /// The `…` overflow menu — the actions dropped from the
    /// permanent toolbar. Tree-option toggles live in Settings (typed fields,
    /// generated UI) per the settings design contract.
    fn render_overflow_menu(
        &self,
        pos: Point<Pixels>,
        root: PathBuf,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let view = cx.entity();
        let win = move |v: &Entity<Self>, f: ExpAct| -> MenuClick {
            let v = v.clone();
            Box::new(move |_ev: &ClickEvent, w: &mut Window, cx: &mut App| {
                v.update(cx, |this, cx| {
                    this.overflow_menu = None;
                    f(this, w, cx);
                    cx.notify();
                });
            })
        };
        let r1 = root.clone();
        let r2 = root.clone();
        let r3 = root.clone();
        let items: Vec<MenuItem> = vec![
            MenuItem::new("of-new-file", "New File")
                .icon(IconName::File)
                .on_click(win(
                    &view,
                    Box::new(move |this, _w, cx| {
                        this.dispatch_command(
                            command_provider::NEW_FILE,
                            serde_json::json!({"dir": path_argument(&r1)}),
                            cx,
                        )
                    }),
                )),
            MenuItem::new("of-new-dir", "New Folder")
                .icon(IconName::Folder)
                .on_click(win(
                    &view,
                    Box::new(move |this, _w, cx| {
                        this.dispatch_command(
                            command_provider::NEW_FOLDER,
                            serde_json::json!({"dir": path_argument(&r2)}),
                            cx,
                        )
                    }),
                )),
            MenuItem::new("of-refresh", "Refresh")
                .icon(IconName::RotateCw)
                .on_click(win(
                    &view,
                    Box::new(move |this, _w, cx| {
                        this.dispatch_command(
                            command_provider::REFRESH,
                            serde_json::json!({"root": path_argument(&r3)}),
                            cx,
                        )
                    }),
                )),
            MenuItem::separator(),
            MenuItem::new(
                "of-hidden",
                if self.model.show_hidden {
                    "Hide Hidden Files"
                } else {
                    "Show Hidden Files"
                },
            )
            .icon(if self.model.show_hidden {
                IconName::EyeOff
            } else {
                IconName::Eye
            })
            .on_click(win(
                &view,
                Box::new(move |this, _w, cx| this.toggle_show_hidden(cx)),
            )),
        ];
        let v = view.clone();
        let dismiss = move |_w: &mut Window, cx: &mut App| {
            v.update(cx, |this, cx| {
                this.overflow_menu = None;
                cx.notify()
            });
        };
        context_menu(
            pos,
            Palette::from_theme(self.theme.read(cx)),
            dismiss,
            items,
        )
    }

    /// Explorer-level keyboard: preview / open, copy / cut / paste
    /// buffer + clear.
    ///
    /// Preview vs permanent open is an explicit contract: single-click and
    /// `Space` open a **preview** (transient / peek tab, reused for the next
    /// preview); double-click and `Enter` open a **permanent** tab. Directories
    /// toggle on either key.
    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        if !matches!(&self.model.edit_mode, EditMode::None) {
            if ks.key == "escape" {
                self.cancel_edit(window, cx);
            }
            cx.stop_propagation();
            return;
        }
        if ks.key == "escape" {
            if self.clipboard.is_some() {
                self.clip_clear(cx);
            } else {
                self.selection.clear();
                cx.notify();
            }
            return;
        }
        if (ks.key == "space" || ks.key == "enter") && !ks.modifiers.secondary() {
            let Some(primary) = self.selection.last().cloned() else {
                return;
            };
            if self.path_is_dir(&primary) {
                self.toggle_expanded(primary, cx);
            } else {
                let peek = ks.key == "space";
                self.dispatch_command(
                    command_provider::OPEN,
                    serde_json::json!({"path": path_argument(&primary), "preview": peek}),
                    cx,
                );
            }
            cx.stop_propagation();
            return;
        }
        if !ks.modifiers.secondary() {
            return;
        }
        let Some(primary) = self.selection.last().cloned() else {
            if ks.key == "v" {
                if let Some(root) = self.paste_dir() {
                    self.dispatch_command(
                        command_provider::PASTE,
                        serde_json::json!({"dir": path_argument(&root)}),
                        cx,
                    );
                }
            }
            return;
        };
        match ks.key.as_str() {
            "c" => self.dispatch_command(
                command_provider::COPY,
                serde_json::json!({"paths": paths_argument(self.action_paths(&primary))}),
                cx,
            ),
            "x" => self.dispatch_command(
                command_provider::CUT,
                serde_json::json!({"paths": paths_argument(self.action_paths(&primary))}),
                cx,
            ),
            "v" => {
                if let Some(dir) = self.paste_dir() {
                    self.dispatch_command(
                        command_provider::PASTE,
                        serde_json::json!({"dir": path_argument(&dir)}),
                        cx,
                    );
                }
            }
            _ => {}
        }
    }

    /// Whether `path` is a directory *according to the loaded model* — avoids
    /// a filesystem stat on the keypress path.
    fn path_is_dir(&self, path: &Path) -> bool {
        if self.model.expanded.contains(path) || self.model.nodes.contains_key(path) {
            return true;
        }
        path.parent()
            .and_then(|parent| match self.model.nodes.get(parent) {
                Some(NodeState::Loaded { entries, .. }) => entries
                    .iter()
                    .find(|e| Some(e.name.as_str()) == path.file_name().and_then(|n| n.to_str()))
                    .map(|e| e.is_dir),
                _ => None,
            })
            .unwrap_or(false)
    }

    /// Where a keyboard/banner paste lands: the selected directory (or the
    /// selected file's parent), else the root.
    fn paste_dir(&self) -> Option<PathBuf> {
        if let Some(p) = self.selection.last() {
            if p.is_dir() {
                return Some(p.clone());
            }
            if let Some(parent) = p.parent() {
                return Some(parent.to_path_buf());
            }
        }
        self.model.root.clone()
    }

    fn render_clip_banner(&self, c: Colors, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let clip = self.clipboard.as_ref()?;
        let verb = match clip.op {
            ClipOp::Copy => "copied",
            ClipOp::Cut => "cut",
        };
        let text = format!(
            "{} item{} {verb}",
            clip.paths.len(),
            if clip.paths.len() == 1 { "" } else { "s" }
        );
        Some(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .px_2()
                .py(px(2.0))
                .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                .bg(c.card)
                .border_b_1()
                .border_color(c.border)
                .child(
                    div()
                        .flex_1()
                        .text_color(c.muted)
                        .child(SharedString::from(text)),
                )
                .child(
                    button("clip-paste", c.palette, ButtonVariant::Link, ButtonSize::Xs)
                        .child("Paste")
                        .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                            if let Some(dir) = this.paste_dir() {
                                this.dispatch_command(
                                    command_provider::PASTE,
                                    serde_json::json!({"dir": path_argument(&dir)}),
                                    cx,
                                );
                            }
                        })),
                )
                .child(
                    button(
                        "clip-clear",
                        c.palette,
                        ButtonVariant::Subtle,
                        ButtonSize::Xs,
                    )
                    .child("Clear")
                    .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| this.clip_clear(cx))),
                )
                .into_any_element(),
        )
    }

    fn render_context_menu(
        &self,
        target: PathBuf,
        pos: Point<Pixels>,
        _c: Colors,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_remote = self.is_remote();
        let is_dir = matches!(
            self.model.nodes.get(&target),
            Some(NodeState::Loaded { .. })
        ) || self.model.expanded.contains(&target)
            || (!is_remote && target.is_dir());
        let dir_for_ops = if is_dir {
            target.clone()
        } else {
            target
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| target.clone())
        };
        let name = target
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let can_preview = !is_remote
            && !is_dir
            && labonair_explorer_host::is_previewable(&target.to_string_lossy());
        let has_clip = self.clipboard.is_some();
        let view = cx.entity();

        // Each entry: capture a fresh clone of the path(s) it needs, then run
        // inside `view.update` (which supplies `&mut Self` + `Context`).
        let win = move |v: &Entity<Self>, f: ExpAct| -> MenuClick {
            let v = v.clone();
            Box::new(move |_ev: &ClickEvent, w: &mut Window, cx: &mut App| {
                v.update(cx, |this, cx| {
                    this.context_menu = None;
                    f(this, w, cx);
                    cx.notify();
                });
            })
        };

        let mut items: Vec<MenuItem> = vec![MenuItem::label(name)];
        if !is_dir {
            let t = target.clone();
            items.push(
                MenuItem::new("cm-open", "Open")
                    .icon(IconName::File)
                    .on_click(win(
                        &view,
                        Box::new(move |this, _w, cx| {
                            this.dispatch_command(
                                command_provider::OPEN,
                                serde_json::json!({"path": path_argument(&t), "preview": false}),
                                cx,
                            )
                        }),
                    )),
            );
        }
        if can_preview {
            let t = target.clone();
            items.push(
                MenuItem::new("cm-preview", "Open Preview")
                    .icon(IconName::Public)
                    .on_click(win(
                        &view,
                        Box::new(move |this, _w, cx| {
                            this.dispatch_command(
                                command_provider::PREVIEW,
                                serde_json::json!({"path": path_argument(&t)}),
                                cx,
                            )
                        }),
                    )),
            );
        }
        items.push(MenuItem::separator());
        let d = dir_for_ops.clone();
        items.push(
            MenuItem::new("cm-new-file", "New File")
                .icon(IconName::File)
                .on_click(win(
                    &view,
                    Box::new(move |this, _w, cx| {
                        this.dispatch_command(
                            command_provider::NEW_FILE,
                            serde_json::json!({"dir": path_argument(&d)}),
                            cx,
                        )
                    }),
                )),
        );
        let d = dir_for_ops.clone();
        items.push(
            MenuItem::new("cm-new-dir", "New Folder")
                .icon(IconName::Folder)
                .on_click(win(
                    &view,
                    Box::new(move |this, _w, cx| {
                        this.dispatch_command(
                            command_provider::NEW_FOLDER,
                            serde_json::json!({"dir": path_argument(&d)}),
                            cx,
                        )
                    }),
                )),
        );
        let d = dir_for_ops.clone();
        let terminal_label = if self.reveals_existing_terminal(cx) {
            "Reveal in Terminal"
        } else {
            "Open in Terminal"
        };
        items.push(
            MenuItem::new("cm-terminal", terminal_label)
                .icon(IconName::Terminal)
                .on_click(win(
                    &view,
                    Box::new(move |this, _w, cx| {
                        this.dispatch_command(
                            command_provider::OPEN_IN_TERMINAL,
                            serde_json::json!({"path": path_argument(&d)}),
                            cx,
                        )
                    }),
                )),
        );
        if !is_remote {
            let t = target.clone();
            items.push(MenuItem::new("cm-finder", "Reveal in Finder").on_click(win(
                &view,
                Box::new(move |this, _w, cx| {
                    this.dispatch_command(
                        command_provider::REVEAL,
                        serde_json::json!({"path": path_argument(&t)}),
                        cx,
                    )
                }),
            )));
        }
        items.push(MenuItem::separator());
        let t = target.clone();
        items.push(
            MenuItem::new("cm-copy-path", "Copy Path")
                .icon(IconName::Copy)
                .on_click(win(
                    &view,
                    Box::new(move |this, _w, cx| {
                        this.dispatch_command(
                            command_provider::COPY_PATH,
                            serde_json::json!({"path": path_argument(&t), "relative": false}),
                            cx,
                        )
                    }),
                )),
        );
        {
            let t = target.clone();
            let v = view.clone();
            items.push(
                MenuItem::new("cm-copy-rel", "Copy Relative Path")
                    .icon(IconName::Copy)
                    .on_click(move |_, _w, cx| {
                        v.update(cx, |this, cx| {
                            this.dispatch_command(
                                command_provider::COPY_PATH,
                                serde_json::json!({"path": path_argument(&t), "relative": true}),
                                cx,
                            );
                            this.context_menu = None;
                            cx.notify();
                        });
                    }),
            );
        }
        let cc = self.action_paths(&target);
        items.push(MenuItem::new("cm-clip-copy", "Copy").on_click(win(
            &view,
            Box::new(move |this, _w, cx| {
                this.dispatch_command(
                    command_provider::COPY,
                    serde_json::json!({"paths": paths_argument(cc.clone())}),
                    cx,
                )
            }),
        )));
        let cc = self.action_paths(&target);
        items.push(MenuItem::new("cm-clip-cut", "Cut").on_click(win(
            &view,
            Box::new(move |this, _w, cx| {
                this.dispatch_command(
                    command_provider::CUT,
                    serde_json::json!({"paths": paths_argument(cc.clone())}),
                    cx,
                )
            }),
        )));
        if has_clip {
            let d = dir_for_ops.clone();
            items.push(MenuItem::new("cm-clip-paste", "Paste").on_click(win(
                &view,
                Box::new(move |this, _w, cx| {
                    this.dispatch_command(
                        command_provider::PASTE,
                        serde_json::json!({"dir": path_argument(&d)}),
                        cx,
                    )
                }),
            )));
        }
        items.push(MenuItem::separator());
        let t = target.clone();
        items.push(
            MenuItem::new("cm-rename", "Rename")
                .icon(IconName::Pencil)
                .on_click(win(
                    &view,
                    Box::new(move |this, _w, cx| {
                        this.dispatch_command(
                            command_provider::RENAME,
                            serde_json::json!({"path": path_argument(&t)}),
                            cx,
                        )
                    }),
                )),
        );
        let t = target.clone();
        items.push(
            MenuItem::new("cm-delete", "Delete")
                .icon(IconName::Trash)
                .destructive()
                .on_click(win(
                    &view,
                    Box::new(move |this, _w, cx| this.dispatch_delete(vec![t.clone()], cx)),
                )),
        );

        let v = view.clone();
        let dismiss = move |_w: &mut Window, cx: &mut App| {
            v.update(cx, |this, cx| {
                this.context_menu = None;
                cx.notify()
            });
        };
        context_menu(
            pos,
            Palette::from_theme(self.theme.read(cx)),
            dismiss,
            items,
        )
    }

    fn render_delete_confirm(
        &self,
        targets: Vec<PathBuf>,
        closing: bool,
        c: Colors,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let label = if targets.len() == 1 {
            targets[0]
                .file_name()
                .map(|name| format!("\u{201C}{}\u{201D}", name.to_string_lossy()))
                .unwrap_or_else(|| "this item".to_string())
        } else {
            format!("{} items", targets.len())
        };
        let prompt = labonair_ui_kit::ConfirmPrompt::destructive(
            format!("Delete {label}?"),
            "This cannot be undone.",
            "Delete",
        );
        let this = cx.entity();
        let cancel = this.clone();
        labonair_ui_kit::confirm_dialog(
            "explorer-delete",
            c.palette,
            closing,
            &prompt,
            move |_, _, cx| cancel.update(cx, |v, cx| v.close_delete_confirm(cx)),
            move |_, _, cx| this.update(cx, |v, cx| v.confirm_delete_now(cx)),
            cx,
        )
    }
}

fn text_row(depth: usize, row_h: Pixels, text: &str, color: Hsla, cx: &App) -> gpui::AnyElement {
    div()
        .flex()
        .items_center()
        .h(row_h)
        .pl(px(8.0 + depth as f32 * INDENT))
        .pr_2()
        .text_size(labonair_ui_kit::ui_text(cx, 12.0))
        .text_color(color)
        .child(SharedString::from(text.to_string()))
        .into_any_element()
}

/// Resolve the active theme's icon for the inline file or folder row.
fn inline_row_icon(
    name: &str,
    is_dir: bool,
    theme: &Entity<ThemeStore>,
    cx: &App,
) -> (SharedString, bool) {
    let (glyph, color_icons) = {
        let theme = theme.read(cx);
        let icon_theme = theme.icon_theme();
        (
            icon_for_path(icon_theme, name, is_dir, false),
            icon_theme.color_icons,
        )
    };
    (glyph, color_icons)
}

/// The inline create/rename text-field row. Rendered inside the `uniform_list`
/// closure, so it wires Escape through `view.update(..)` rather than a
/// `cx.listener` (which needs `&mut Context`).
fn inline_input_row(
    depth: usize,
    row_h: Pixels,
    palette: Palette,
    glyph: SharedString,
    color_icons: bool,
    view: &Entity<ExplorerView>,
    field: &Option<Entity<InputState>>,
) -> gpui::AnyElement {
    let v = view.clone();
    let mut row = div()
        .flex()
        .flex_row()
        .items_center()
        .w_full()
        .h(row_h)
        .overflow_hidden()
        .pl(px(8.0 + depth as f32 * INDENT))
        .pr_2()
        .gap(px(4.0))
        .border_1()
        .border_color(palette.ring)
        .bg(palette.field_bg)
        .on_key_down(move |ev: &KeyDownEvent, window, cx| {
            if ev.keystroke.key == "escape" {
                v.update(cx, |this, cx| this.cancel_edit(window, cx));
                cx.stop_propagation();
            }
        });
    row = row.child(div().w(px(10.0)).flex_none());
    row = row.child(if color_icons {
        svg_artwork(glyph)
            .size(px(14.0))
            .flex_none()
            .into_any_element()
    } else {
        gpui::svg()
            .path(glyph)
            .size(px(14.0))
            .flex_none()
            .text_color(palette.muted)
            .into_any_element()
    });
    if let Some(field) = field {
        row = row.child(
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .child(text_input(field, palette)),
        );
    }
    row.into_any_element()
}

/// Turn one [`ExplorerRowData`] into an element. Free function so it can run
/// inside the `uniform_list` render closure (which only has `&mut Window,
/// &mut App`); every handler goes through `view.update(..)`.
fn explorer_row_element(
    data: &ExplorerRowData,
    c: Colors,
    indent_guides: bool,
    view: &Entity<ExplorerView>,
    theme: &Entity<ThemeStore>,
    edit_field: &Option<Entity<InputState>>,
    cx: &mut App,
) -> gpui::AnyElement {
    let row_h = c.palette.density_tokens().tree_row_height();
    match data {
        ExplorerRowData::PendingCreate { depth, is_dir } => {
            let (glyph, color_icons) = inline_row_icon("", *is_dir, theme, cx);
            inline_input_row(
                depth + 1,
                row_h,
                c.palette,
                glyph,
                color_icons,
                view,
                edit_field,
            )
        }
        ExplorerRowData::Rename {
            depth,
            name,
            is_dir,
            ..
        } => {
            let (glyph, color_icons) = inline_row_icon(name, *is_dir, theme, cx);
            inline_input_row(
                *depth,
                row_h,
                c.palette,
                glyph,
                color_icons,
                view,
                edit_field,
            )
        }
        ExplorerRowData::Loading { depth } => {
            text_row(*depth, row_h, "Loading\u{2026}", c.muted, cx)
        }
        ExplorerRowData::LoadMore { parent, depth } => {
            let id: SharedString = format!("more:{}", parent.display()).into();
            let v = view.clone();
            let p = parent.clone();
            button(id, c.palette, ButtonVariant::Link, ButtonSize::Xs)
                .h(row_h)
                .pl(px(8.0 + (*depth as f32 + 1.0) * INDENT))
                .justify_start()
                .child("Load more\u{2026}")
                .on_click(move |_: &ClickEvent, _w, cx| {
                    v.update(cx, |this, cx| this.load_dir(p.clone(), true, cx));
                })
                .into_any_element()
        }
        ExplorerRowData::Entry {
            path,
            name,
            depth,
            is_dir,
            is_ignored,
            expanded,
            selected,
            cut,
            drop_target,
            drag_paths,
            drag_label,
            active_file,
            git,
            diag: _diag,
        } => {
            let (glyph, chevron, color_icons) = {
                // Not `view.read(..)`: sticky rows are built inside `render`, while the view is leased.
                let store = theme.read(cx);
                let it = store.icon_theme();
                (
                    icon_for_path(it, name, *is_dir, *expanded),
                    is_dir.then(|| chevron_icon_path(it, *expanded)),
                    it.color_icons,
                )
            };

            let id: SharedString = format!("row:{}", path.display()).into();
            let is_dir = *is_dir;
            let (cut, drop_target) = (*cut, *drop_target);

            let on_click = {
                let v = view.clone();
                let p = path.clone();
                move |ev: &ClickEvent, _window: &mut Window, cx: &mut App| {
                    let additive = ev.modifiers().secondary() || ev.modifiers().shift;
                    let peek = ev.click_count() < 2;
                    v.update(cx, |this, cx| {
                        this.select(p.clone(), additive, cx);
                        if additive {
                            return;
                        }
                        if is_dir {
                            this.toggle_expanded(p.clone(), cx);
                        } else {
                            this.dispatch_command(
                                command_provider::OPEN,
                                serde_json::json!({"path": path_argument(&p), "preview": peek}),
                                cx,
                            );
                        }
                    });
                }
            };
            let on_right = {
                let v = view.clone();
                let p = path.clone();
                move |ev: &MouseDownEvent, _w: &mut Window, cx: &mut App| {
                    v.update(cx, |this, cx| {
                        this.context_menu = Some((p.clone(), ev.position));
                        cx.notify();
                    });
                }
            };

            let drag_paths = drag_paths.clone();
            let drag_label: SharedString = drag_label.clone().into();
            let over_v = view.clone();
            let over_p = path.clone();
            let drop_v = view.clone();
            let drop_p = path.clone();
            let ext_v = view.clone();
            let ext_p = path.clone();

            let mut tr = tree_row(id, c.palette, SharedString::from(name.clone()))
                .depth(*depth)
                .indent_step(INDENT)
                .indent_guides(indent_guides)
                .chevron_path(chevron)
                .icon_path(Some(glyph))
                .color_icon(color_icons)
                .tooltip(SharedString::from(path.to_string_lossy().to_string()))
                .state(TreeRowState {
                    selected: *selected && !drop_target,
                    active_file: *active_file,
                    cut,
                    drop_target,
                    ..Default::default()
                })
                .on_click(on_click)
                .on_secondary_down(on_right);
            // Git status wins the label-tint channel + a trailing
            // status letter; otherwise ignored files stay muted.
            if let Some(ch) = git {
                if !cut {
                    tr = tr.label_tint(git_tint(*ch, &c));
                }
                // Folders only inherit their descendants' status: tint + dot.
                let mark = if is_dir { "●" } else { &ch.to_string() };
                tr = tr.trailing(
                    div()
                        .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                        .text_color(git_tint(*ch, &c))
                        .child(SharedString::from(mark.to_string())),
                );
            } else if *is_ignored && !cut {
                tr = tr.label_tint(c.muted);
            }
            tr.extra(move |mut row| {
                row = row.on_drag(DraggedPaths { paths: drag_paths }, move |_, _, _, cx| {
                    cx.new(|_| DragPreview {
                        label: drag_label.clone(),
                        palette: c.palette,
                    })
                });
                if is_dir {
                    row = row
                        .on_drag_move(move |_: &gpui::DragMoveEvent<DraggedPaths>, _w, cx| {
                            over_v.update(cx, |this, cx| {
                                if this.drop_target.as_deref() != Some(over_p.as_path()) {
                                    this.drop_target = Some(over_p.clone());
                                    cx.notify();
                                }
                            });
                        })
                        .on_drop(move |d: &DraggedPaths, _w, cx| {
                            drop_v.update(cx, |this, cx| {
                                this.drop_move(d.paths.clone(), drop_p.clone(), cx)
                            });
                        })
                        .on_drop(move |d: &ExternalPaths, _w, cx| {
                            ext_v.update(cx, |this, cx| {
                                this.drop_external(d.paths().to_vec(), ext_p.clone(), cx)
                            });
                        });
                }
                row
            })
            .into_any_element()
        }
    }
}

/// [`Panel`](labonair_panel::Panel) wiring.
///
/// The explorer docks on the **left** at **260 px**, comfortably above the
/// shell's 180 px `SIDEBAR_MIN` floor (also the
/// [`min_size`](labonair_panel::Panel::min_size) here). A vertical file tree is
/// only meaningful in a side dock, so the bottom dock is rejected. Dock
/// move/persistence is owned by the dock model; [`set_position`] is a no-op and
/// [`position`] reports the compile-time default.
impl labonair_panel::Panel for ExplorerView {
    fn persistent_name() -> &'static str {
        "explorer"
    }

    fn title(&self, _cx: &App) -> SharedString {
        "Explorer".into()
    }

    fn icon(&self) -> labonair_panel::PanelIcon {
        labonair_panel::PanelIcon::Explorer
    }

    fn position(&self, _cx: &App) -> labonair_panel::DockPosition {
        labonair_panel::DockPosition::Left
    }

    fn position_is_valid(&self, position: labonair_panel::DockPosition) -> bool {
        matches!(
            position,
            labonair_panel::DockPosition::Left | labonair_panel::DockPosition::Right
        )
    }

    fn set_position(
        &mut self,
        _position: labonair_panel::DockPosition,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
        // The dock model owns the position; nothing to persist here.
    }

    fn default_size(&self, _cx: &App) -> gpui::Pixels {
        gpui::px(260.0)
    }

    fn min_size(&self) -> Option<gpui::Pixels> {
        Some(gpui::px(180.0))
    }
}

#[cfg(test)]
mod tests;
