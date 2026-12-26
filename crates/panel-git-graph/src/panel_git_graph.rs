// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Git-Graph — commit-graph view.
//!
//! [`GitGraphView`] renders the commit graph rail and the commit detail panel.
//!
//! The lane-assignment algorithm ([`build_graph_layout`]) is a stateful
//! left-to-right sweep that assigns every commit a lane (column) and emits the
//! top/bottom half graph edges (straight pass-throughs, merge collapses, branch
//! fan-outs) needed to paint the rail.
//!
//! The rail itself is painted with plain absolutely-positioned GPUI `div`s
//! (vertical lane segments + horizontal connectors + a node dot) rather than a
//! `<canvas>`; the row list is virtualised with [`uniform_list`] so tens of
//! thousands of commits stay cheap (only visible rows build elements).
//!
//! Git access is provided through the injected `GitGraphService` contract.
//! Every call is dispatched onto the tokio runtime and folded back on the GPUI
//! thread; a generation guard (`gen`, bumped on every root/session/reload
//! change) drops stale responses.

mod actions;
pub mod command_provider;
mod layout;
mod problems;
mod render;
mod rows;

use layout::*;
pub use layout::{
    build_graph_layout, classify_ref, format_commit_date, initial_graph_page_size, initials,
    is_no_repo_error, parse_numstat, FileStat, GraphEdge, LayoutCommit, RefKind,
};
use rows::*;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::prelude::FluentBuilder;
use gpui::{
    div, px, uniform_list, App, AppContext as _, ClickEvent, Context, Div, Entity, FocusHandle,
    Focusable, Font, Hsla, InteractiveElement, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, ParentElement, Pixels, Point, Render, SharedString, Stateful,
    StatefulInteractiveElement, Styled, Subscription, Window,
};
use labonair_commands::dispatch_user;
use labonair_commands_core::CommandId;
use labonair_git::{CommitInfo, GitGraphService};
use serde_json::json;
use tokio::runtime::Handle as TokioHandle;

use labonair_theme::store::ThemeStore;
use labonair_ui_kit::{
    button, context_menu, icon_button_builder, keybinding_hint, text_field, text_field_surface,
    text_input, ButtonSize, ButtonVariant, HeaderAction, HeaderContribution, IconName, InputEvent,
    InputState, ListItem, MenuItem, Palette, TextFieldState, Tooltip,
};

const ROW_H: f32 = 32.0;
const LANE_W: f32 = 14.0;
const DOT: f32 = 9.0;
const RAIL_PAD: f32 = 9.0;
/// Beyond this the rail stops widening — deep merge storms don't push the
/// commit text off-screen.
const MAX_VISIBLE_LANES: usize = 12;
const PAGE_INCREMENT: u32 = 200;
const AGE_TICK: Duration = Duration::from_secs(30);

/// The ui-kit [`Palette`] plus the theme's chart ramp, which colours lanes and avatars.
#[derive(Debug, Clone, Copy)]
struct GraphColors {
    palette: Palette,
    charts: [Hsla; 5],
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum GraphState {
    /// No working directory selected yet.
    Idle,
    Loading,
    NoRepo,
    Error(String),
    Loaded,
}

pub struct GitGraphView {
    git: Arc<dyn GitGraphService>,
    tokio: TokioHandle,
    theme: Entity<ThemeStore>,
    focus: FocusHandle,

    /// The active terminal's cwd (fed from the app shell).
    root: Option<String>,
    /// Absolute file path when the graph is filtered to one file's history.
    file_history_path: Option<String>,
    /// Remote SSH session backing `root`, if any.
    session_id: Option<String>,
    host_id: Option<String>,
    /// Resolved repository root (`git rev-parse --show-toplevel`).
    repo_path: Option<String>,

    state: GraphState,
    /// Bumped on every genuine target change / reload; stale responses drop.
    gen: u64,
    loading: bool,

    /// Undecorated commits as fetched — `load_more` appends here.
    raw: Vec<CommitInfo>,
    commits: Arc<Vec<LayoutCommit>>,
    max_lane_count: usize,
    total_loaded: u32,
    has_more: bool,
    /// Current branch name (`None` when detached / unknown) — drives the
    /// `HEAD` badge marker.
    head_branch: Option<String>,
    last_refreshed: Option<Instant>,

    /// Selected row index into `commits`.
    selected: Option<usize>,
    /// Lightweight per-commit summary (`git show --numstat`) shown in the side
    /// detail panel. The full patch opens in the workspace Diff tab, not here.
    detail_numstat: Option<Vec<FileStat>>,
    /// Open commit right-click menu: `(commit row index, cursor anchor)`.
    commit_menu: Option<(usize, Point<Pixels>)>,
    branch_prompt: Option<BranchPrompt>,
    branch_prompt_focused: bool,
    _branch_prompt_input_subscription: Option<Subscription>,
}

struct BranchPrompt {
    hash: String,
    repo: String,
    host: Option<String>,
    input: Entity<InputState>,
}

impl GitGraphView {
    pub fn new(
        git: Arc<dyn GitGraphService>,
        tokio: TokioHandle,
        theme: Entity<ThemeStore>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&theme, |_, _, cx| cx.notify()).detach();

        // Repaint the "refreshed Ns ago" label periodically. Stops when dropped.
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(AGE_TICK).await;
            if this
                .update(cx, |this, cx| {
                    if this.last_refreshed.is_some() {
                        cx.notify();
                    }
                })
                .is_err()
            {
                break;
            }
        })
        .detach();

        Self {
            git,
            tokio,
            theme,
            focus: cx.focus_handle(),
            root: None,
            file_history_path: None,
            session_id: None,
            host_id: None,
            repo_path: None,
            state: GraphState::Idle,
            gen: 0,
            loading: false,
            raw: Vec::new(),
            commits: Arc::new(Vec::new()),
            max_lane_count: 1,
            total_loaded: 0,
            has_more: false,
            head_branch: None,
            last_refreshed: None,
            selected: None,
            detail_numstat: None,
            commit_menu: None,
            branch_prompt: None,
            branch_prompt_focused: false,
            _branch_prompt_input_subscription: None,
        }
    }

    /// Point the graph at a new working directory (app-shell driven).
    pub fn set_root(&mut self, root: Option<String>, cx: &mut Context<Self>) {
        if self.file_history_path.is_some() {
            return;
        }
        if self.root == root {
            return;
        }
        self.root = root;
        self.reset_and_load(cx);
    }

    /// Show the commit history that touched `path`, following file renames.
    pub fn set_file_history(&mut self, path: String, cx: &mut Context<Self>) -> Result<(), String> {
        let (root, _) = file_history_query(&path)?;
        self.file_history_path = Some(path);
        self.root = Some(root);
        self.reset_and_load(cx);
        Ok(())
    }

    /// Return to the repository-wide graph when the tab is opened normally.
    pub fn clear_file_history(&mut self, cx: &mut Context<Self>) {
        if self.file_history_path.take().is_some() {
            self.reset_and_load(cx);
        }
    }

    /// Point the graph at a remote SSH target (or back to local with `None`).
    pub fn set_remote_target(&mut self, remote: Option<(String, String)>, cx: &mut Context<Self>) {
        let host_id = remote.as_ref().map(|(host, _)| host.clone());
        let session_id = remote.map(|(_, session)| session);
        if self.session_id == session_id && self.host_id == host_id {
            return;
        }
        self.session_id = session_id;
        self.host_id = host_id;
        self.reset_and_load(cx);
    }

    fn reset_and_load(&mut self, cx: &mut Context<Self>) {
        self.gen += 1;
        self.raw.clear();
        self.commits = Arc::new(Vec::new());
        self.max_lane_count = 1;
        self.selected = None;
        self.detail_numstat = None;
        self.total_loaded = 0;
        self.has_more = false;
        self.repo_path = None;
        if self.root.is_some() {
            let size = initial_graph_page_size(self.session_id.as_deref());
            self.load(size, false, cx);
        } else {
            self.state = GraphState::Idle;
        }
        cx.notify();
    }

    /// Re-walk from HEAD keeping the currently-loaded depth (catches new commits).
    fn reload(&mut self, cx: &mut Context<Self>) {
        if self.root.is_none() {
            return;
        }
        self.gen += 1;
        let n = if self.total_loaded == 0 {
            initial_graph_page_size(self.session_id.as_deref())
        } else {
            self.total_loaded
        };
        self.load(n, false, cx);
        cx.notify();
    }

    fn load_more(&mut self, cx: &mut Context<Self>) {
        if self.loading || !self.has_more {
            return;
        }
        self.load(PAGE_INCREMENT, true, cx);
    }

    fn load(&mut self, limit: u32, append: bool, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        self.loading = true;
        if !append {
            self.state = GraphState::Loading;
        }
        let generation = self.gen;
        let session = self.session_id.clone();
        let git = self.git.clone();
        let file_history_path = self.file_history_path.clone();
        let skip = Some(if append {
            self.total_loaded as usize
        } else {
            0
        });
        // Over-fetch by one so `has_more` is exact even when the repo has
        // exactly `limit` commits left.
        let fetch = limit + 1;

        let jh = self.tokio.spawn(async move {
            let is_repo = git.is_repo(root.clone(), session.clone()).await?;
            if !is_repo {
                return Ok::<_, String>(None);
            }
            let repo_root = git.repo_root(root.clone(), session.clone()).await?;
            let head = git
                .current_branch(repo_root.clone(), session.clone())
                .await
                .ok();
            let page = if let Some(file_path) = file_history_path {
                let (file_root, file_name) = file_history_query(&file_path)?;
                git.file_log(file_root, file_name, Some(fetch), session.clone(), skip)
                    .await?
            } else {
                git.log(repo_root.clone(), Some(fetch), true, session.clone(), skip)
                    .await?
            };
            Ok(Some((repo_root, head, page)))
        });

        cx.spawn(async move |this, cx| {
            let res = jh.await.unwrap_or_else(|e| Err(e.to_string()));
            let _ = this.update(cx, |this, cx| {
                if this.gen != generation {
                    return;
                }
                this.loading = false;
                this.last_refreshed = Some(Instant::now());
                match res {
                    Ok(Some((repo_root, head, mut page))) => {
                        this.repo_path = Some(repo_root);
                        this.head_branch =
                            head.filter(|h| !h.is_empty() && !h.starts_with("HEAD detached"));
                        let has_more = page.len() as u32 > limit;
                        if has_more {
                            page.truncate(limit as usize);
                        }
                        if append {
                            this.total_loaded += page.len() as u32;
                            this.raw.extend(page);
                        } else {
                            this.total_loaded = limit;
                            this.raw = page;
                            this.selected = None;
                            this.detail_numstat = None;
                        }
                        this.has_more = has_more;
                        this.rebuild_layout();
                        this.state = GraphState::Loaded;
                    }
                    Ok(None) => {
                        this.state = GraphState::NoRepo;
                        this.raw.clear();
                        this.commits = Arc::new(Vec::new());
                    }
                    Err(e) => {
                        this.state = if is_no_repo_error(&e) {
                            GraphState::NoRepo
                        } else {
                            let root = this.root.clone().unwrap_or_default();
                            let session = this.session_id.clone().unwrap_or_default();
                            labonair_notifications::notification_center(cx).update(
                                cx,
                                |center, cx| {
                                    center.push(
                                        labonair_notifications::Notification::problem(
                                            &crate::problems::GIT_HISTORY_LOAD_FAILED,
                                            "Could not load the repository history.",
                                        )
                                        .source("git-graph")
                                        .details(e.clone())
                                        .dedupe_key(format!("git-graph:load:{root}:{session}"))
                                        .toast_for(Duration::from_secs(8)),
                                        cx,
                                    );
                                },
                            );
                            GraphState::Error(e)
                        };
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn rebuild_layout(&mut self) {
        let commits = build_graph_layout(&self.raw);
        self.max_lane_count = commits
            .iter()
            .map(|c| c.lane_count)
            .max()
            .unwrap_or(1)
            .max(1);
        self.commits = Arc::new(commits);
    }

    fn select(&mut self, idx: usize, cx: &mut Context<Self>) {
        if idx >= self.commits.len() {
            return;
        }
        self.selected = Some(idx);
        self.detail_numstat = None;
        cx.notify();

        let (Some(repo), Some(commit)) = (self.repo_path.clone(), self.commits.get(idx).cloned())
        else {
            return;
        };
        let hash = commit.info.hash.clone();
        let session = self.session_id.clone();
        let git = self.git.clone();
        let generation = self.gen;

        let jh = self
            .tokio
            .spawn(async move { git.commit_numstat(repo, hash, session).await });
        cx.spawn(async move |this, cx| {
            let res = jh.await.unwrap_or_else(|e| Err(e.to_string()));
            let _ = this.update(cx, |this, cx| {
                if this.gen != generation || this.selected != Some(idx) {
                    return;
                }
                match res {
                    Ok(text) => this.detail_numstat = Some(parse_numstat(&text)),
                    Err(error) => {
                        labonair_notifications::notification_center(cx).update(cx, |center, cx| {
                            center.push(
                                labonair_notifications::Notification::problem(
                                    &crate::problems::COMMIT_STATISTICS_FAILED,
                                    "Could not load the selected commit statistics.",
                                )
                                .source("git-graph")
                                .details(error.clone())
                                .dedupe_key(format!(
                                    "git-graph:numstat:{}",
                                    this.commit_hash(idx).unwrap_or_default()
                                ))
                                .toast_for(Duration::from_secs(8)),
                                cx,
                            );
                        });
                        this.detail_numstat = Some(Vec::new());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn colors(&self, cx: &App) -> GraphColors {
        let t = self.theme.read(cx);
        GraphColors {
            palette: Palette::from_theme(t),
            charts: t.theme().core.charts,
        }
    }

    fn mono(&self, cx: &App) -> Font {
        self.theme.read(cx).buffer_font()
    }

    // ── rendering ──────────────────────────────────────────────────────────
}

impl Focusable for GitGraphView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for GitGraphView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _span =
            tracing::trace_span!(target: "labonair::perf", "render", view = "git_graph_panel")
                .entered();
        let c = self.colors(cx);
        let probe = labonair_ui_kit::render_probe::enter("git_graph_panel", cx);
        div()
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .size_full()
            // Framed docks: the card supplies the (glass) surface; Compact paints it.
            .when(
                self.theme.read(cx).metrics().pane_layout
                    != labonair_theme::PaneLayout::Comfortable,
                |el| el.bg(c.palette.bg),
            )
            .text_color(c.palette.fg)
            .font(self.theme.read(cx).ui_font())
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h(px(0.0))
                    .child(self.render_center(c, cx))
                    .child(self.render_detail(c, cx)),
            )
            .children(self.render_commit_menu(c, cx))
            .children(self.render_branch_prompt(c, cx))
            .children(probe)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commit(hash: &str, parents: &[&str]) -> CommitInfo {
        CommitInfo {
            hash: hash.to_string(),
            short_hash: hash.chars().take(7).collect(),
            parent_hashes: parents.iter().map(|s| s.to_string()).collect(),
            author_name: "Ada Lovelace".to_string(),
            author_email: "ada@example.com".to_string(),
            timestamp: 1_700_000_000,
            subject: format!("commit {hash}"),
            refs: vec![],
            files_changed: 1,
            insertions: 2,
            deletions: 1,
        }
    }

    #[test]
    fn initial_page_size_matches_reference() {
        assert_eq!(initial_graph_page_size(None), 500);
        assert_eq!(initial_graph_page_size(Some("explorer:host-1")), 200);
    }

    #[test]
    fn file_history_uses_the_file_parent_as_git_working_directory() {
        assert_eq!(
            file_history_query("/repo/src/lib.rs"),
            Ok(("/repo/src".to_string(), "lib.rs".to_string()))
        );
        assert!(file_history_query("src/lib.rs").is_err());
    }

    #[test]
    fn graph_and_author_colors_follow_theme_chart_tokens() {
        let charts = labonair_theme::Theme::dark().core.charts;
        for index in 0..charts.len() * 2 {
            assert_eq!(lane_color(index, &charts), charts[index % charts.len()]);
        }

        let name = "Ada Lovelace";
        let hash = name.bytes().fold(0u32, |hash, byte| {
            hash.wrapping_mul(31).wrapping_add(byte as u32) & 0xffff
        });
        assert_eq!(
            avatar_color(name, &charts),
            charts[(hash % charts.len() as u32) as usize]
        );
    }

    #[test]
    fn linear_history_stays_in_one_lane() {
        let commits = vec![commit("c", &["b"]), commit("b", &["a"]), commit("a", &[])];
        let layout = build_graph_layout(&commits);
        assert_eq!(layout.len(), 3);
        assert!(layout.iter().all(|lc| lc.lane == 0));
        assert!(layout.iter().all(|lc| lc.lane_count == 1));
        // No merge/branch edges in linear history.
        for lc in &layout {
            assert!(lc
                .top_edges
                .iter()
                .chain(&lc.bottom_edges)
                .all(|e| matches!(e, GraphEdge::Straight { .. })));
        }
    }

    #[test]
    fn feature_branch_gets_its_own_lane_then_merges_back() {
        // main:   M ── C ── A
        //          \       /
        // feature:   F ────
        // log order (newest first): M, C, F, A
        let commits = vec![
            commit("M", &["C", "F"]), // merge commit
            commit("C", &["A"]),
            commit("F", &["A"]),
            commit("A", &[]),
        ];
        let layout = build_graph_layout(&commits);

        let m = &layout[0];
        assert_eq!(m.lane, 0);
        // Merge commit fans a second parent (F) into a new lane below.
        assert!(m.bottom_edges.iter().any(
            |e| matches!(e, GraphEdge::Branch { from_lane: 0, to_lane, .. } if *to_lane != 0)
        ));

        let f = &layout[2];
        assert_ne!(f.lane, 0, "feature commit must not sit in main's lane");

        // A is claimed by both lane 0 (from C) and F's lane → it collapses
        // back to a single lane with an incoming merge edge.
        let a = &layout[3];
        assert_eq!(a.lane, 0);
        assert!(a
            .top_edges
            .iter()
            .any(|e| matches!(e, GraphEdge::Merge { to_lane: 0, .. })));

        // Lanes never grow unbounded: at most 2 here.
        assert!(layout.iter().all(|lc| lc.lane_count <= 2));
    }

    #[test]
    fn lanes_are_reused_after_a_branch_ends() {
        // Two independent roots — the second must reuse lane 0 after the first
        // terminates, not pile onto lane 1 forever.
        let commits = vec![
            commit("y2", &["y1"]),
            commit("y1", &[]),
            commit("x2", &["x1"]),
            commit("x1", &[]),
        ];
        let layout = build_graph_layout(&commits);
        assert!(layout.iter().all(|lc| lc.lane == 0));
        assert!(layout.iter().all(|lc| lc.lane_count == 1));
    }

    #[test]
    fn parse_numstat_handles_binary_and_tabs_in_path() {
        let raw = "3\t1\tsrc/main.rs\n-\t-\tlogo.png\n0\t5\tpath\twith\ttab.txt\n\n";
        let stats = parse_numstat(raw);
        assert_eq!(
            stats,
            vec![
                FileStat {
                    path: "src/main.rs".into(),
                    added: 3,
                    removed: 1
                },
                FileStat {
                    path: "logo.png".into(),
                    added: 0,
                    removed: 0
                },
                FileStat {
                    path: "path\twith\ttab.txt".into(),
                    added: 0,
                    removed: 5
                },
            ]
        );
    }

    #[test]
    fn classify_ref_distinguishes_tags_remotes_and_local_branches() {
        assert_eq!(classify_ref("v1.2.0"), RefKind::Tag);
        assert_eq!(classify_ref("origin/main"), RefKind::Remote);
        assert_eq!(classify_ref("someuser/topic"), RefKind::Remote);
        assert_eq!(classify_ref("feat/git-graph"), RefKind::Local);
        assert_eq!(classify_ref("main"), RefKind::Local);
    }

    #[test]
    fn is_no_repo_error_matches_reference_phrases() {
        assert!(is_no_repo_error("fatal: not a git repository"));
        assert!(is_no_repo_error(
            "fatal: your current branch 'main' does not have any commits yet"
        ));
        assert!(!is_no_repo_error(
            "could not read Username for 'https://github.com'"
        ));
    }

    #[test]
    fn format_commit_date_is_utc_civil() {
        // 1700000000 = 2023-11-14T22:13:20Z
        assert_eq!(format_commit_date(1_700_000_000), "Nov 14 2023");
        assert_eq!(format_commit_date(0), "\u{2014}");
    }

    #[test]
    fn octopus_merge_fans_every_extra_parent() {
        let commits = vec![
            commit("O", &["a", "b", "c"]),
            commit("a", &[]),
            commit("b", &[]),
            commit("c", &[]),
        ];
        let layout = build_graph_layout(&commits);
        let o = &layout[0];
        let branch_targets: Vec<usize> = o
            .bottom_edges
            .iter()
            .filter_map(|e| match e {
                GraphEdge::Branch { to_lane, .. } => Some(*to_lane),
                _ => None,
            })
            .collect();
        // Two extra parents → two distinct new lanes.
        assert_eq!(branch_targets.len(), 2);
        assert_ne!(branch_targets[0], branch_targets[1]);
    }
}
