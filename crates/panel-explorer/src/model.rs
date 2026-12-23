// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Pure tree model: nodes, row flattening, folding, decorations and search.

use super::*;

/// App-internal copy/cut buffer for the explorer (not the OS clipboard).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum ClipOp {
    Copy,
    Cut,
}

#[derive(Clone)]
pub(super) struct Clipboard {
    pub(super) op: ClipOp,
    pub(super) paths: Vec<PathBuf>,
}

/// A move/drop is a no-op (already in `dest_dir`) or invalid (into itself or a
/// descendant).
pub(super) fn can_drop_into(src: &Path, dest_dir: &Path) -> bool {
    if src.parent() == Some(dest_dir) || dest_dir == src {
        return false;
    }
    !dest_dir.starts_with(src)
}

#[derive(Clone, PartialEq)]
pub(super) struct Entry {
    pub(super) name: String,
    pub(super) is_dir: bool,
    pub(super) is_ignored: bool,
}

#[derive(Clone, PartialEq)]
pub(super) enum NodeState {
    Loading,
    Loaded { entries: Vec<Entry>, has_more: bool },
    Error,
}

pub(super) struct PendingCreate {
    pub(super) parent: PathBuf,
    pub(super) is_dir: bool,
}

/// Whether the inline text field is creating a new entry or renaming one.
#[derive(Default)]
pub(super) enum EditMode {
    #[default]
    None,
    Create,
    Rename(PathBuf),
}

/// One visible line of the flattened tree.
pub(super) enum Row {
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
pub(super) struct TreeModel {
    pub(super) root: Option<PathBuf>,
    pub(super) remote_target: Option<RemoteExplorerTarget>,
    pub(super) nodes: HashMap<PathBuf, NodeState>,
    pub(super) expanded: HashSet<PathBuf>,
    pub(super) show_hidden: bool,
    /// Bumped on every root/show-hidden change; a slow `read_dir_page` response
    /// is discarded when it no longer matches.
    pub(super) generation: u64,
    pub(super) pending_create: Option<PendingCreate>,
    pub(super) edit_mode: EditMode,
}

impl TreeModel {
    pub(super) fn generation(&self) -> u64 {
        self.generation
    }

    /// Repoint at a new root. Returns `false` (no-op) when unchanged.
    pub(super) fn set_root(&mut self, root: Option<PathBuf>) -> bool {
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

    pub(super) fn set_node(&mut self, path: PathBuf, state: NodeState) {
        self.nodes.insert(path, state);
    }

    pub(super) fn mark_loading(&mut self, path: PathBuf) {
        self.nodes.insert(path, NodeState::Loading);
    }

    /// Lazy-load guard: a directory that is already loaded or in flight is not
    /// re-requested.
    pub(super) fn needs_load(&self, path: &Path) -> bool {
        !matches!(
            self.nodes.get(path),
            Some(NodeState::Loaded { .. }) | Some(NodeState::Loading)
        )
    }

    /// Returns `true` when the directory became expanded (caller should load).
    pub(super) fn toggle_expanded(&mut self, path: PathBuf) -> bool {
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
    pub(super) fn toggle_show_hidden(&mut self) -> Vec<PathBuf> {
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
    pub(super) fn watch_targets(&self) -> Vec<PathBuf> {
        self.nodes
            .iter()
            .filter(|(_, s)| matches!(s, NodeState::Loaded { .. } | NodeState::Loading))
            .map(|(p, _)| p.clone())
            .collect()
    }

    pub(super) fn rows(&self) -> Vec<Row> {
        let mut out = Vec::new();
        if let Some(root) = self.root.clone() {
            self.walk(&root, 0, &mut out);
        }
        out
    }

    /// Every entry in each loaded directory, including collapsed subtrees.
    /// Directories that have never been opened remain unloaded, so this avoids
    /// filesystem I/O on the render path.
    pub(super) fn all_loaded_rows(&self) -> Vec<Row> {
        let mut out = Vec::new();
        if let Some(root) = self.root.clone() {
            self.walk_all(&root, 0, &mut out);
        }
        out
    }

    pub(super) fn walk_all(&self, parent: &Path, depth: usize, out: &mut Vec<Row>) {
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

    pub(super) fn walk(&self, parent: &Path, depth: usize, out: &mut Vec<Row>) {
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
pub(crate) struct RowDrag {
    pub(super) paths: Vec<PathBuf>,
    pub(super) label: String,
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
        /// `None` when the root cannot move files (remote roots): the row is neither draggable
        /// nor a drop target.
        drag: Option<RowDrag>,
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
    draggable: bool,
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
                let drag = draggable.then_some(RowDrag {
                    paths: drag_paths,
                    label: drag_label,
                });
                ExplorerRowData::Entry {
                    expanded: entry.is_dir && expanded.contains(&path),
                    selected,
                    cut: cut.iter().any(|p| p == &path),
                    drop_target: entry.is_dir && drop_target == Some(path.as_path()),
                    name: entry.name,
                    is_dir: entry.is_dir,
                    is_ignored: entry.is_ignored,
                    depth,
                    drag,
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
pub(super) fn row_depth(r: &ExplorerRowData) -> usize {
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

pub(super) fn row_depth_model(r: &Row) -> usize {
    match r {
        Row::Entry { depth, .. }
        | Row::PendingCreate { depth, .. }
        | Row::Rename { depth, .. }
        | Row::Loading { depth }
        | Row::LoadMore { depth, .. } => *depth,
    }
}

pub(super) fn decrement_depth(r: &mut Row) {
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
pub(super) fn git_rank(ch: char) -> u8 {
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
pub(super) fn git_tint(ch: char, c: &Palette) -> Hsla {
    match ch {
        'M' | 'T' => c.warning,
        'A' | '?' => c.success,
        'D' | 'U' => c.error,
        'R' | 'C' => c.accent,
        _ => c.muted,
    }
}
