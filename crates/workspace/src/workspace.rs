// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Workspace: tab bar + split-pane content.
//!
//! [`Workspace`] owns the [`TabStore`], the shared [`TerminalRegistry`], the
//! per-workspace-tab [`WorkspaceLayout`] (its split-pane tree) and the content
//! view for every open pane. It renders the tab bar over the active tab's
//! split-pane tree; the window chrome around it (header, sidebar, status bar,
//! native titlebar) is composed by `AppShell` (in `labonair-ui`),
//! which queries this view for the data it surfaces (active cwd, tab label,
//! pane count) and forwards the header's inline search here.
//!
//! Panes, tabs and sessions are three distinct things: a *session* is a PTY
//! that lives in the [`TerminalRegistry`] and never pauses; a *pane* is one
//! slot in a workspace tab's [`WorkspaceLayout`] tree, bound to one session; a
//! *tab* selects which pane tree is on screen. Splitting a pane (`Cmd-D` /
//! `Cmd-Shift-D`) spawns a new session in the active pane's cwd; closing the
//! last pane of a tab closes the tab; closing any tab tears down every session
//! in its layout so no shell is orphaned.
//!
//! Crate root (`labonair-workspace`). Besides [`Workspace`]
//! it hosts the pane tree, session snapshot/replay, the tab store, the AI live
//! bridge, the per-workspace stores (`agent_access`, `background`) and every
//! workspace-owned tab-content view under [`views`]. Transfer state and UI are
//! owned by `labonair-transfers` / `labonair-transfers-ui`; Workspace only
//! forwards transfer requests from SFTP views to the injected service.

pub mod agent_access;
pub(crate) mod agent_integration;
pub mod bell;
mod close_commands;
pub mod command_args;
mod command_exec;
pub mod command_ids;
pub mod command_provider;
mod command_registry;
mod confirm_dialogs;
pub mod context;
pub mod cwd_breadcrumb;
pub mod cwd_status_item;
pub mod dock;
pub mod dock_reveal;
pub mod dock_status_item;
mod editor_commands;
pub mod editor_git_bridge;
pub mod file_finder;
mod focus_follows_mouse;
pub(crate) mod forward_attachments;
pub(crate) mod forward_notify;
pub mod frame_insets;
mod git_diff_commands;
mod host_sessions;
mod host_sessions_notices;
pub mod host_status_item;
pub mod layout;
pub mod mcp_event_bridge;
pub mod menu_slot;
pub mod modal_layer;
mod problems;
pub use labonair_layout::pane;
pub mod pane_actions;
mod pane_commands;
mod query_commands;
pub(crate) use labonair_layout::pane_dnd;
pub(crate) mod pane_drop;
pub use labonair_layout::pane_group;
pub mod pane_group_naming;
mod pane_intents;
pub mod pane_items;
pub mod pane_kind;
pub(crate) mod pane_menu;
pub mod pane_motion;
mod pane_record;
mod pane_registry;
pub mod port_forwards;
pub use labonair_layout::pane_ops;
pub mod pane_view;
mod program_label;
mod program_notifications;
pub mod project_multibuffer;
pub mod project_search;
mod project_trust;
pub mod recent_projects;
mod remote_edits;
mod resume;
pub mod search_overlay;
pub mod server_workspace;
pub mod session_io;
mod session_lifecycle;
pub mod session_v3;
mod sftp_commands;
mod shared_session;
mod shared_workspace;
mod space_commands;
pub mod spaces;
pub mod spaces_ui;
mod ssh_connect;
pub mod ssh_connection;
pub mod ssh_event_bridge;
pub mod status_bar;
pub mod status_items;
pub mod status_placements;
mod surface_commands;
mod tab_commands;
pub(crate) mod tab_hover;
pub mod tab_icons;
mod tab_intents;
mod tab_publish;
pub mod tab_strip;
mod targets;
pub use command_registry::{command_descriptors, register_commands};
pub use targets::WorkspaceTargets;
mod workspace_events;
pub use workspace_events::WorkspaceEvent;
pub mod tabs;
pub mod tabs_panel;
pub use labonair_layout::tiling;
pub mod views;
pub mod window_corner;
pub mod zoom;

pub use pane_view::{DraggedPane, PaneDragChip};

/// The runtime theme store lives
/// in `labonair_theme::store`.
pub mod theme {
    pub use labonair_theme::store::*;
}

use crate::pane_kind::PaneKind;
use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::agent_access::{AgentAccessStore, GrantChange};
use crate::mcp_event_bridge::McpEventBridge;
use crate::ssh_event_bridge::SshEventBridge;
use gpui::prelude::FluentBuilder;
use gpui::{
    div, px, App, AppContext, ClickEvent, Context, DragMoveEvent, Entity, EventEmitter,
    ExternalPaths, FocusHandle, Focusable, InteractiveElement, IntoElement, KeyDownEvent,
    MouseButton, MouseDownEvent, ParentElement, Render, SharedString, StatefulInteractiveElement,
    Styled, Subscription, Task, Window,
};
use labonair_commands_core::{CommandError, CommandId, CommandResult, CommandTarget};
use labonair_git::{GitGraphService, GitService};
use labonair_mcp_core::{
    McpEvent, McpEventSource, McpSessionAccessService, McpTabOperationService, SessionGrantRequest,
    SessionKind, TabOpResult,
};
use labonair_sftp::{SftpBrowserService, SftpSessionService};
use labonair_ssh::{
    SshConnectionEvent, SshConnectionService, SshEventSource, SshForwardService,
    SshRemoteCommandService, SshRemoteFileService, SshSessionId,
};
use labonair_terminal::{
    DaemonHost, RemoteFeed, SessionHandle, SessionId, SessionOptions, SshHostedHost,
    TermDimensions, TerminalColors, TerminalColorsExt, TerminalRegistry,
};
use labonair_terminal_host::proxy::DaemonServices;
use labonair_transfers::{TransferDirection, TransferService};
use tokio::runtime::Handle as TokioHandle;

use crate::dock::{position_slug, RESIZE_HANDLE_SIZE};
use crate::editor_git_bridge::{EditorGitContext, WorkspaceGitBridge};
use crate::menu_slot::MenuSlot;
use crate::pane::{PaneId, WorkspaceLayout};
use crate::pane_record::Panes;
use crate::port_forwards::{PortForwards, PortForwardsEvent};
use crate::project_search::{root_safe_path, ProjectSearch};
use crate::remote_edits::{
    complete_remote_edit_open, RemoteEditEvent, RemoteEditOpenAck, RemoteEdits,
};
use crate::spaces::{SpaceId, SpaceStore, DEFAULT_SPACE_ID};
use crate::ssh_connect::{SshConnect, SshConnectEvent};
use crate::ssh_connection::{ConnectionKind, ConnectionState, ConnectionStatusStore};
use crate::tabs::{Tab, TabData, TabDiagnosticStatus, TabGitStatus, TabStore};
use crate::theme::ThemeStore;
use crate::views::terminal::TerminalView;
use labonair_background_host::BackgroundHost;
use labonair_editor::{
    FileFinderCandidate, FileFinderQuery, FileFinderResult, GitGutterSnapshot, GitGutterState,
    GitHunkStatus, LanguageServers, LanguageServiceRuntime, MultiBuffer, MultiBufferSaveOutcome,
    MultiBufferSaveRequest, Position, ProjectDiagnosticRegistry, ProjectSearchHit,
    ProjectSearchQuery, ProjectSearchSnapshot, Revision, SearchError, SearchQuery, TextRange,
};
use labonair_editor_ui::{EditorEvent, EditorView};
use labonair_hosts::HostPickerRow;
use labonair_hosts_host::{HostStatus, HostView};
use labonair_hosts_ui::HostManagerView;
use labonair_panel_git_graph::GitGraphView;
use labonair_settings::content::general::StartupTab;
use labonair_settings::content::terminal::CursorStyle as PrefCursorStyle;
use labonair_settings::{ConnectionsSettings, GeneralSettings, Settings as _, TerminalSettings};
use labonair_sftp_ui::SftpEvent;
use labonair_ui_kit::{ButtonSize, ButtonVariant, InputEvent, InputState, Palette};

fn editor_tab_git_status(
    snapshot: &GitGutterSnapshot,
    revision: Revision,
    path: &str,
) -> Option<TabGitStatus> {
    if snapshot.revision != revision
        || snapshot.path != path
        || !matches!(
            snapshot.state,
            GitGutterState::Ready | GitGutterState::Empty
        )
        || snapshot.hunks.is_empty()
    {
        return None;
    }

    let mut added = false;
    let mut modified = false;
    let mut deleted = false;
    for hunk in &snapshot.hunks {
        match hunk.status {
            GitHunkStatus::Added | GitHunkStatus::Untracked => added = true,
            GitHunkStatus::Modified => modified = true,
            GitHunkStatus::Deleted => deleted = true,
        }
    }

    if modified || (added && deleted) {
        Some(TabGitStatus::Modified)
    } else if deleted {
        Some(TabGitStatus::Deleted)
    } else if added {
        Some(TabGitStatus::Added)
    } else {
        None
    }
}

fn editor_tab_diagnostic_status(
    diagnostics: &[labonair_editor::Diagnostic],
) -> Option<TabDiagnosticStatus> {
    use labonair_editor::language_services::DiagnosticSeverity;

    if diagnostics
        .iter()
        .any(|diagnostic| diagnostic.severity == DiagnosticSeverity::Error)
    {
        Some(TabDiagnosticStatus::Error)
    } else if diagnostics
        .iter()
        .any(|diagnostic| diagnostic.severity == DiagnosticSeverity::Warning)
    {
        Some(TabDiagnosticStatus::Warning)
    } else {
        None
    }
}

fn relative_path_under_root(path: &Path, root: &Path) -> Option<String> {
    let relative = path.strip_prefix(root).ok()?;
    if relative.components().any(|component| {
        matches!(
            component,
            std::path::Component::ParentDir
                | std::path::Component::RootDir
                | std::path::Component::Prefix(_)
        )
    }) {
        return None;
    }
    Some(relative.to_string_lossy().into_owned())
}

fn decode_local_file_uri(uri: &str) -> Result<std::path::PathBuf, String> {
    let encoded_path = uri
        .strip_prefix("file://")
        .ok_or_else(|| "Language server returned a non-file URI.".to_string())?;
    let local_path = if encoded_path.starts_with('/') {
        encoded_path.to_string()
    } else if let Some(path) = encoded_path.strip_prefix("localhost/") {
        format!("/{path}")
    } else {
        return Err("Language server returned a non-local file URI.".to_string());
    };
    if local_path.contains('?') || local_path.contains('#') {
        return Err("Language server returned an invalid file URI.".to_string());
    }

    fn hex_digit(byte: u8) -> Option<u8> {
        match byte {
            b'0'..=b'9' => Some(byte - b'0'),
            b'a'..=b'f' => Some(byte - b'a' + 10),
            b'A'..=b'F' => Some(byte - b'A' + 10),
            _ => None,
        }
    }

    let bytes = local_path.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let high = bytes
                .get(index + 1)
                .and_then(|byte| hex_digit(*byte))
                .ok_or_else(|| "Language server returned a malformed file URI.".to_string())?;
            let low = bytes
                .get(index + 2)
                .and_then(|byte| hex_digit(*byte))
                .ok_or_else(|| "Language server returned a malformed file URI.".to_string())?;
            decoded.push((high << 4) | low);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    let path = String::from_utf8(decoded)
        .map_err(|_| "Language server returned a non-UTF-8 file path.".to_string())?;
    if path.contains('\0') {
        return Err("Language server returned an invalid file path.".to_string());
    }
    Ok(std::path::PathBuf::from(path))
}

fn is_supported_external_document_link(uri: &str) -> bool {
    let Some((scheme, rest)) = uri.split_once(':') else {
        return false;
    };
    if uri.chars().any(char::is_whitespace) {
        return false;
    }
    if scheme.eq_ignore_ascii_case("mailto") {
        return !rest.is_empty();
    }
    if scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https") {
        return rest
            .strip_prefix("//")
            .and_then(|authority| authority.split(['/', '?', '#']).next())
            .is_some_and(|authority| !authority.is_empty());
    }
    false
}

/// Which surface the `Cmd+F` search overlay drives for the active tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchTarget {
    /// A code editor tab — literal in-buffer search.
    Editor,
    /// A terminal pane — literal scrollback search.
    Terminal,
    /// SFTP list, git graph, host manager, … — search is not offered.
    Unavailable,
}

/// Outcome of resolving and dispatching a command to an editor pane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EditorCommandDispatchResult {
    Forwarded,
    NoActiveEditor,
    Position(Position),
    Unsupported(CommandId),
}

/// The branch "Changes since…" compares against by default.
fn default_base_branch(branches: &[labonair_git::Branch]) -> Option<String> {
    let local = |name: &str| {
        branches
            .iter()
            .any(|b| !b.is_remote && !b.is_current && b.name == name)
    };
    ["main", "master"]
        .into_iter()
        .find(|name| local(name))
        .map(str::to_string)
        .or_else(|| {
            branches
                .iter()
                .find(|b| !b.is_remote && !b.is_current)
                .map(|b| b.name.clone())
        })
}

/// Build a working-tree style [`ProjectDiffRequest`](labonair_panel::ProjectDiffRequest)
/// for `source`. A `target` (path under or relative to the repo) is guaranteed
/// to be in the file list and becomes the initial selection.
async fn working_tree_diff_request(
    git: Arc<dyn GitService>,
    root: String,
    session: Option<String>,
    source: labonair_panel::DiffSource,
    target: Option<String>,
) -> Result<labonair_panel::ProjectDiffRequest, CommandError> {
    if !git
        .is_repo(root.clone(), session.clone())
        .await
        .map_err(CommandError::failed)?
    {
        return Err(CommandError::unavailable(
            "the active workspace is not a Git repository",
        ));
    }
    let repo_root = git
        .repo_root(root, session.clone())
        .await
        .map_err(CommandError::failed)?;
    let state = git
        .workspace_state(repo_root.clone(), session.clone())
        .await
        .map_err(CommandError::failed)?;
    let mut files = editor_git_files(&state);
    match source {
        labonair_panel::DiffSource::Staged => files.retain(|file| file.staged),
        labonair_panel::DiffSource::Unstaged => files.retain(|file| !file.staged),
        _ => {}
    }
    let selected = target.map(|target| {
        let selected = crate::editor_git_bridge::relative_path(&repo_root, &target);
        if !files.iter().any(|file| file.path == selected) {
            files.push(labonair_panel::ProjectDiffFile {
                path: selected.clone(),
                staged: false,
                untracked: false,
                conflicted: false,
            });
        }
        selected
    });
    Ok(labonair_panel::ProjectDiffRequest {
        repo_root,
        session_id: session,
        source,
        files,
        selected,
        mode: labonair_panel::ProjectDiffMode::Unified,
    })
}

fn editor_git_files(
    state: &labonair_git::WorkspaceGitState,
) -> Vec<labonair_panel::ProjectDiffFile> {
    let mut files = Vec::new();
    files.extend(
        state
            .status
            .staged
            .iter()
            .map(|file| labonair_panel::ProjectDiffFile {
                path: file.path.clone(),
                staged: true,
                untracked: false,
                conflicted: file.conflicted,
            }),
    );
    files.extend(
        state
            .status
            .unstaged
            .iter()
            .map(|file| labonair_panel::ProjectDiffFile {
                path: file.path.clone(),
                staged: false,
                untracked: false,
                conflicted: file.conflicted,
            }),
    );
    files.extend(
        state
            .status
            .untracked
            .iter()
            .map(|file| labonair_panel::ProjectDiffFile {
                path: file.path.clone(),
                staged: false,
                untracked: true,
                conflicted: false,
            }),
    );
    files
}

/// Yields whether a worker thread attached a hosted session.
pub(crate) type AttachOutcome = tokio::sync::oneshot::Receiver<Result<(), String>>;

/// A registry session for a host session that is still being attached.
pub(crate) struct AdoptedSession {
    pub session_id: SessionId,
    pub handle: SessionHandle,
    pub scrollback_id: String,
    pub attached: AttachOutcome,
}

/// A freshly created SSH session about to be shown in a terminal pane.
pub(crate) struct SshPaneSession {
    pub(crate) host_id: String,
    pub(crate) ssh_id: String,
    pub(crate) session_id: SessionId,
    pub(crate) feed: RemoteFeed,
    pub(crate) handle: SessionHandle,
}

/// The SSH connection behind a terminal pane.
pub(crate) struct SshTab {
    pub(crate) ssh_id: String,
    pub(crate) host_id: String,
    pub(crate) tab_id: u64,
    /// The terminal pane showing this session.
    pub(crate) pane_id: PaneId,
}

/// A tab-lifecycle request from the MCP bridge (`labonair-mcp-server`), queued
/// off the event bus and drained in `render` where a `&mut Window` is available
/// — the bridge itself cannot touch tab state (tabs are pure UI), so it emits a
/// request event and waits on a `oneshot` for [`mcp_tab_op_response`].
/// `(session_id, label, kind, host_id)` for a tab that can be
/// granted MCP agent access — see [`Workspace::mcp_grant_target`].
type McpGrantTarget = (String, String, SessionKind, Option<String>);

enum McpTabOp {
    Open {
        request_id: String,
        host_id: String,
    },
    Close {
        request_id: String,
        session_id: String,
    },
}

/// Why no session can be created while the server is down (ADR 0007).
const SERVER_STOPPED_REASON: &str =
    "The Labonair server is stopped. Start it again from the workspace or in Settings > Sessions & Host.";

/// Tell the user that a session could not be created because the host server
/// could not be started or reached (`what` says which session; `err` is the
/// reason).
fn report_session_host_unavailable(
    what: &'static str,
    source: &'static str,
    err: String,
    cx: &mut App,
) {
    labonair_notifications::notification_center(cx).update(cx, |center, cx| {
        center.push(
            labonair_notifications::Notification::problem(
                &crate::problems::BACKGROUND_SESSION_HOST_UNAVAILABLE,
                what,
            )
            .source(source)
            .details(err)
            .dedupe_key("terminal:session-host-unavailable"),
            cx,
        );
    });
}

/// Title for an SSH terminal tab, annotated with the jump route (outermost
/// hop first): `host  ⇢ a › b`, or `host  ⇢ N hops` for three or more.
fn ssh_route_title(host_label: &str, route: &[String]) -> String {
    match route {
        [] => host_label.to_string(),
        [a] => format!("{host_label}  \u{21e2} {a}"),
        [a, b] => format!("{host_label}  \u{21e2} {a} \u{203a} {b}"),
        _ => format!("{host_label}  \u{21e2} {} hops", route.len()),
    }
}

/// Interval for syncing terminal cwd/title into their tab labels.
const META_SYNC_INTERVAL: Duration = Duration::from_millis(400);
const AGENT_SYNC_INTERVAL: Duration = Duration::from_millis(200);

/// The new-tab dropdown's two host submenus.
#[derive(Clone, Copy, PartialEq, Eq)]
enum NewTabSubmenu {
    Ssh,
    Sftp,
}

/// The layered `terminal` settings slice, or its all-defaults value if the
/// `SettingsStore` global was never installed (headless test).
fn terminal_settings(cx: &App) -> TerminalSettings {
    TerminalSettings::try_get(cx).cloned().unwrap_or_else(|| {
        TerminalSettings::from_settings(&labonair_settings::SettingsContent::default())
    })
}

/// The layered `connections` settings slice, or its all-defaults value if the
/// `SettingsStore` global was never installed (headless test).
fn connections_settings(cx: &App) -> ConnectionsSettings {
    ConnectionsSettings::try_get(cx)
        .cloned()
        .unwrap_or_else(|| {
            ConnectionsSettings::from_settings(&labonair_settings::SettingsContent::default())
        })
}

/// The live-tunable emulator parameters derived from the `terminal` settings —
/// applied to new sessions at spawn and to open sessions on a settings change.
fn terminal_emulator_config(cx: &App) -> labonair_terminal::EmulatorConfig {
    let ts = terminal_settings(cx);
    labonair_terminal::EmulatorConfig {
        scrollback: ts.scrollback().max(1) as usize,
        cursor_shape: match ts.cursor_style() {
            PrefCursorStyle::Block => labonair_terminal::CursorShape::Block,
            PrefCursorStyle::Underline => labonair_terminal::CursorShape::Underline,
            PrefCursorStyle::Bar => labonair_terminal::CursorShape::Beam,
        },
        cursor_blink: ts.cursor_blink(),
        force_cursor_style: ts.cursor_force_style(),
        word_separators: ts.word_separator().to_string(),
    }
}

/// Make the running native binary available to commands started in local
/// terminals, including a packaged app whose executable is inside its bundle.
fn local_terminal_environment(mut environment: Vec<(String, String)>) -> Vec<(String, String)> {
    let Ok(executable) = std::env::current_exe() else {
        return environment;
    };
    let Some(exe_dir) = executable.parent() else {
        return environment;
    };
    // A packaged app keeps the `labonair` command (a link to the CLI) apart
    // from its own GUI executable of the same name.
    let bundled = exe_dir.join("../Resources/bin");
    let binary_dir = if bundled.join("labonair").exists() {
        bundled
    } else {
        exe_dir.to_path_buf()
    };
    let binary_dir = binary_dir.to_string_lossy().into_owned();
    let old_path = environment
        .iter()
        .rev()
        .find(|(key, _)| key == "PATH")
        .map(|(_, value)| value.clone())
        .or_else(|| std::env::var("PATH").ok())
        .unwrap_or_default();
    let path = if old_path.is_empty() {
        binary_dir.clone()
    } else {
        format!("{binary_dir}:{}", old_path)
    };
    if let Some((_, value)) = environment.iter_mut().rev().find(|(key, _)| key == "PATH") {
        *value = path;
    } else {
        environment.push(("PATH".into(), path));
    }
    if let Some((_, value)) = environment
        .iter_mut()
        .rev()
        .find(|(key, _)| key == "LABONAIR_BIN_DIR")
    {
        *value = binary_dir;
    } else {
        environment.push(("LABONAIR_BIN_DIR".into(), binary_dir));
    }
    environment
}

/// Session options carrying `config`, for panes that attach to a session
/// instead of spawning a shell (SSH panes, reattached host sessions).
fn emulator_session_options(config: labonair_terminal::EmulatorConfig) -> SessionOptions {
    SessionOptions {
        scrollback: Some(config.scrollback),
        cursor_shape: Some(config.cursor_shape),
        cursor_blink: Some(config.cursor_blink),
        cursor_force_style: config.force_cursor_style,
        word_separators: Some(config.word_separators),
        ..SessionOptions::default()
    }
}

/// [`emulator_session_options`] for a reattached host session. The host replays
/// its history into the new emulator, so the scrollback depth is never below
/// what the host keeps (nor the engine default); the configured depth applies
/// again with the next settings change, as for every open pane.
fn adopted_session_options(
    mut config: labonair_terminal::EmulatorConfig,
    detached_scrollback_lines: u32,
) -> SessionOptions {
    config.scrollback = config
        .scrollback
        .max(detached_scrollback_lines as usize)
        .max(labonair_terminal::DEFAULT_SCROLLBACK_LINES);
    emulator_session_options(config)
}

/// Value carried by a tab drag.
struct DraggedTab {
    id: u64,
    label: SharedString,
    icon: labonair_ui_kit::TabIcon,
}

/// Value carried while dragging a split divider: which axis, and which
/// boundary within it (between members `boundary` and `boundary + 1`).
struct PaneResize {
    axis_id: PaneId,
    boundary: usize,
}

/// Minimal drag preview for the resize handles (the cursor does the work).
struct DragGhost;

impl Render for DragGhost {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// One pane's backing session + content view.
pub(crate) struct PaneEntry {
    pub(crate) session_id: SessionId,
    pub(crate) view: Entity<TerminalView>,
    /// Stable UUID keying this pane's persisted scrollback file.
    pub(crate) scrollback_id: String,
}

/// A remote edit queued until its temporary file is ready to open in a Window.
enum PendingOpen {
    RemoteEdit {
        session_id: String,
        remote_path: String,
        host_id: String,
        temp_path: String,
        opened: RemoteEditOpenAck,
    },
}

pub(crate) enum SftpOpen {
    Ready(u64, PaneId),
    Pending(labonair_workspace_storage::TabId),
}

/// What the user asked to end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuitKind {
    /// The window's close button.
    Window,
    /// `Quit Labonair`.
    App,
    /// `Terminal: Quit and Stop All Sessions`.
    StopAll,
    /// Quit and relaunch the installed update.
    Restart,
}

#[derive(Clone)]
struct ClosedTab {
    kind: PaneKind,
    data: TabData,
    custom_title: Option<String>,
    pinned: bool,
}

/// The tabbed, split-pane workspace shell.
pub struct Workspace {
    daemon_services: DaemonServices,
    pub(crate) context: context::WorkspaceContext,
    pub(crate) registry: Arc<TerminalRegistry>,
    automation_events: labonair_automation_core::EventHub,
    pub(crate) tabs: Entity<TabStore>,
    closed_tabs: VecDeque<ClosedTab>,
    /// Named, switchable groups of tabs. Exactly one is
    /// visible in the tab strip at a time; the others' tabs are simply not
    /// the ones `TabStore` currently reports — their sessions/views stay
    /// alive in `layouts`/`panes`/`editors`/etc. unchanged.
    pub(crate) spaces: Entity<SpaceStore>,
    /// Client of the session server's Workspace API (ADR 0007): the server
    /// holds the Spaces and tabs, this window sends changes and applies pushes.
    pub server_workspace: Entity<crate::server_workspace::ServerWorkspace>,
    /// The held Space as of the last reconciliation with the server.
    shared_base: Option<labonair_workspace_storage::StoredSpace>,
    shared_sync: shared_workspace::SharedSync,
    /// Per open tab: the stored pane tree it follows and the map between its
    /// payload ids and this window's pane ids.
    pub(crate) pane_sync: HashMap<u64, crate::shared_workspace::TabPanes>,
    /// Which pane takes focus when the push of this window's own pane action
    /// (split, close, move) is applied, by tab.
    pub(crate) pane_focus_after_push: HashMap<u64, crate::pane_intents::PushFocus>,
    /// Commands waiting for their pane split to arrive in the server's push.
    pub(crate) awaited_pane_splits: HashMap<
        labonair_workspace_storage::TabId,
        VecDeque<crate::pane_commands::AwaitedPaneSplit>,
    >,
    /// A divider drag in this tab is in progress or just ended: its sizes are
    /// sent to the server when the pointer is released.
    pub(crate) resize_pending: Option<u64>,
    /// Saved tab to activate once the pending Space join lands.
    pending_shared_tab: Option<labonair_workspace_storage::TabId>,
    shared_unopened_tabs:
        HashMap<labonair_workspace_storage::SpaceId, Vec<labonair_workspace_storage::StoredTab>>,
    /// Revision of each other Space's saved tabs last read from the server.
    space_read_cache: HashMap<labonair_workspace_storage::SpaceId, u64>,
    space_reads_inflight: std::collections::HashSet<labonair_workspace_storage::SpaceId>,
    pub(crate) shared_ready: bool,
    shared_release_started: bool,
    /// The startup claim's active tab is being read.
    shared_bootstrapping: bool,
    /// A Space join/create/leave is running on the server.
    shared_transition_pending: bool,
    pending_shared_bootstrap: Option<shared_workspace::BootstrapState>,
    pending_shared_error: Option<String>,
    /// Notification offering `Retry` after the session server became unreachable.
    pending_shared_join: Option<shared_workspace::JoinState>,
    /// The background host's session list for the restore pass about to run
    /// (ADR 0006): fetched once, off the UI thread, by
    /// `apply_pending_shared_state`, read by every restored hosted pane and
    /// cleared afterwards. `None` = not fetched: panes replay.
    pub(crate) restore_alive: Option<Vec<labonair_terminal::BackgroundSession>>,
    restore_alive_inflight: bool,
    /// The SSH half of `restore_alive`, fetched by the same pass.
    pub(crate) restore_alive_ssh: Vec<labonair_terminal::HostedSshSession>,
    /// Host sessions a tab is being opened for; no sweep may end them.
    pub(crate) attaching_sessions: std::collections::HashSet<u64>,
    /// Anchor position of the open Spaces popover, if any (mirrors
    /// `new_tab_menu`).
    pub(crate) spaces_menu: MenuSlot<gpui::Point<gpui::Pixels>>,
    /// The per-space "..." actions menu: `(space id, anchor)`.
    pub(crate) space_actions_menu: MenuSlot<(SpaceId, gpui::Point<gpui::Pixels>)>,
    /// Which spaces are collapsed in the Spaces popover / Tabs sidebar.
    /// Shared by both presentations — one data model, two views.
    pub(crate) collapsed_spaces: std::collections::HashSet<SpaceId>,
    /// Space whose name is being edited in `rename_input`.
    pub(crate) space_rename: Option<SpaceId>,
    /// MRU list of project folders opened via Spaces — independent of
    /// `spaces` itself so a closed Space's project is still one click away.
    pub(crate) recent_projects: recent_projects::RecentProjectsList,
    /// Whether the "Recent Projects" section is expanded in the Spaces
    /// popover / Tabs sidebar footer.
    pub(crate) recent_projects_open: bool,
    /// Anchor position of the Tabs sidebar's "New Space" dropdown (search +
    /// Recent Projects + New Space / Open Local Folder), if open.
    pub(crate) new_space_menu: MenuSlot<gpui::Point<gpui::Pixels>>,
    /// Filter field of the New Space dropdown.
    pub(crate) new_space_search: Entity<InputState>,
    pub(crate) theme: Entity<ThemeStore>,
    pub(crate) background: BackgroundHost,
    /// Split-pane tree per `Workspace` tab id — survives tab switches so the
    /// layout is never lost.
    pub(crate) layouts: HashMap<u64, WorkspaceLayout>,
    /// Window-local recency of panes for each tab's stacked icon display.
    pub(crate) pane_icon_recency: HashMap<u64, Vec<PaneId>>,
    /// Everything each pane owns, by pane id (pane ids are process-unique).
    pub(crate) panes: Panes,
    pub(crate) agent_keep_awake: labonair_power::KeepAwakeController,
    pub(crate) agent_dock_badge: labonair_notifications::DockBadge,
    pub(crate) agent_keep_awake_until: Option<Instant>,
    pub(crate) agent_notification_targets: HashMap<u64, PaneId>,
    /// Last Explorer target a following pane reported, kept for panes that
    /// have no live cwd (editors).
    explorer_sticky: std::cell::RefCell<Option<context::ExplorerTarget>>,
    /// Last local cwd/anchor seen, for focused panes that have neither
    /// (SFTP): Git and file surfaces keep their root instead of
    /// going blank.
    cwd_sticky: std::cell::RefCell<Option<String>>,
    /// Per-tab zoom overlay (runtime only).
    pub(crate) zoom: crate::zoom::ZoomState,
    /// The pane created by the last split: the only one that fades in (the
    /// split source must stay visible, it was fullscreen a frame ago).
    pub(crate) fresh_pane: Option<crate::pane::PaneId>,
    /// Drag-over state of tab / pane drags (drop zones, tab hints).
    pub(crate) pane_dnd: crate::pane_drop::PaneDnd,
    /// Last pointer position seen over a pane (`focus_follows_mouse`).
    pub(crate) hover_pointer: Option<gpui::Point<gpui::Pixels>>,
    /// Hover list of a pane-group tab (one shared popover).
    pub(crate) tab_hover: crate::tab_hover::TabHover,
    /// Pane area of the active tab in window coordinates, measured during
    /// paint and read by split / focus / resize logic.
    pub(crate) pane_area: std::rc::Rc<std::cell::Cell<Option<gpui::Bounds<gpui::Pixels>>>>,
    /// Editor view per `Editor` tab id.
    pub(crate) editors: HashMap<u64, Entity<EditorView>>,
    /// The shared commit-graph view, lazily created for the `GitGraph` tab.
    pub(crate) git_graph: Option<Entity<GitGraphView>>,
    /// The onboarding page and its focus handle for the single `Onboarding`
    /// tab. The shell supplies the view (the workspace must not depend on the
    /// onboarding crate); the workspace owns the tab lifecycle.
    pub(crate) onboarding: Option<(gpui::AnyView, FocusHandle)>,
    /// The host-management view for Settings. The composition root constructs it eagerly
    /// because it also serves as the live host-data hub (tunnel status,
    /// picker rows) via `host_view`, independent of whether its tab is open.
    pub(crate) hosts: Entity<HostManagerView>,
    /// The single workspace Diff item, lazily created for the `Diff` tab.
    /// Git commands re-point this view (working tree ↔ commit) rather than
    /// opening duplicate Diff tabs.
    pub(crate) project_diff: Option<Entity<labonair_panel_scm::project_diff::ProjectDiffView>>,
    project_diff_host_id: Option<String>,
    project_diff_target: Option<crate::git_diff_commands::GitCommandTarget>,
    /// File marked by "Select for Compare" (absolute path).
    diff_compare_mark: Option<String>,
    /// Panel-type registry — populated once by
    /// the shell. The shell's dock rendering
    /// and status-bar toggles read it instead of a hard-coded `enum`.
    pub(crate) panel_registry: labonair_panel::PanelRegistry,
    /// Status-bar item registry — populated once by
    /// `labonair_shell::register_builtin_status_items`. The `StatusBar`
    /// component reads it instead of a hard-coded `render_bar_item` match.
    pub(crate) status_item_registry: labonair_panel::StatusItemRegistry,
    /// Pending trailing write of [`Workspace::persist_docks`].
    pub(crate) dock_save: Option<gpui::Task<()>>,
    /// Primary dock edge used when a panel has no current membership.
    pub(crate) primary_dock_position: labonair_panel::DockPosition,
    /// The three edge docks. Empty at construction; populated by
    /// [`Workspace::init_docks`] once the shell has registered the builtin
    /// panels.
    pub(crate) left_dock: crate::dock::Dock,
    pub(crate) right_dock: crate::dock::Dock,
    pub(crate) bottom_dock: crate::dock::Dock,
    /// Handle to the Tabs sidebar panel, kept so [`Workspace::sync_tabs_in_sidebar`]
    /// can add it back to a dock at runtime when `tabsLocation` flips to
    /// `"sidebar"`. Set once by [`Workspace::init_docks`].
    pub(crate) tabs_panel: Option<labonair_panel::AnyPanelHandle>,
    /// Titlebar duties lent by the composition root, used while the tabs live
    /// in the sidebar (ADR 0002).
    pub(crate) window_chrome: Option<crate::window_corner::WindowChrome>,
    pub(crate) pane_registry: crate::pane_registry::PaneRegistry,
    /// This frame's window-controls inset; `None` while the titlebar is shown.
    pub(crate) corner: Option<crate::window_corner::CornerInset>,
    pub(crate) remote_edits: Entity<RemoteEdits>,
    /// SFTP tabs queued by the host manager, drained in `render`.
    pub(crate) pending_sftp: Vec<String>,
    /// File-open requests queued by SFTP views, drained in `render`.
    pub(crate) pending_open: Vec<PendingOpen>,
    /// Closes waiting for an answer. The front one owns the open close
    /// dialog; the others follow in order.
    pub(crate) pending_close: VecDeque<crate::close_commands::PendingClose>,
    /// Set while `close_space` is confirming the tabs of that Space: accepted
    /// tabs are not closed one by one, the Space is left as a whole afterwards.
    pub(crate) closing_space: Option<SpaceId>,
    /// The open quit confirmation (`None` = not asking).
    pending_quit: Option<QuitKind>,
    /// A terminal host command waiting for the user's confirmation.
    pub(crate) pending_host_confirmation: Option<host_sessions::PendingHostConfirmation>,
    /// Open tab context menu: `(tab id, anchor position)`.
    pub(crate) context_menu: MenuSlot<(u64, gpui::Point<gpui::Pixels>)>,
    /// Anchor position of the open "+" new-tab dropdown, if any.
    pub(crate) new_tab_menu: MenuSlot<gpui::Point<gpui::Pixels>>,
    /// Strip scroll handles and the tab drag-over marker.
    pub(crate) tab_strip: crate::tab_strip::TabStripState,
    /// Open/close reveal state of the left, right and bottom docks.
    pub(crate) dock_reveal: [crate::dock_reveal::DockReveal; 3],
    /// Open/move/close transition state of each tab's panes.
    pub(crate) pane_motion: HashMap<u64, crate::pane_motion::PaneMotion>,
    /// Which of the new-tab dropdown's `SSH ▸` / `SFTP ▸` submenus is open.
    /// Held here (not as pure `:hover` state) so the two flyouts are mutually
    /// exclusive and can't overlap. Only meaningful while `new_tab_menu`.
    pub(crate) new_tab_submenu: Option<NewTabSubmenu>,
    /// Tab whose title is being edited in `rename_input`.
    pub(crate) rename_tab: Option<u64>,
    /// The one inline name field: a tab and a Space are never renamed at once.
    pub(crate) rename_input: Entity<InputState>,
    _input_subs: [Subscription; 2],
    pub(crate) focus_handle: FocusHandle,
    /// Cached active-terminal preview URL. Statusbar `is_empty` and render
    /// both read this value, so terminal grid-to-text conversion happens at
    /// most once per metadata refresh rather than twice per statusbar pass.
    pub(crate) preview_url_cache: Option<Option<String>>,
    pub(crate) _meta_sync: Task<()>,
    pub(crate) _agent_sync: Task<()>,
    /// Panes whose lost session is resumed on the next render (needs a window).
    pub(crate) pending_resume: Vec<PaneId>,
    /// A server reconnect was requested for the pending resumes.
    pub(crate) resume_waits_for_server: bool,

    pub(crate) ssh: Arc<dyn SshConnectionService>,
    pub(crate) ssh_remote: Arc<dyn SshRemoteCommandService>,
    port_forwards: Entity<PortForwards>,
    pub(crate) ssh_connect: Entity<SshConnect>,
    pub(crate) project_search: ProjectSearch,
    pub(crate) sftp_session: Arc<dyn SftpSessionService>,
    pub(crate) sftp_browser: Arc<dyn SftpBrowserService>,
    pub(crate) git: Arc<dyn GitService>,
    /// Workspace-owned adapter for editor Git projections and typed hunk
    /// actions. Git remains the sole repository/index owner.
    pub(crate) editor_git_bridge: Arc<WorkspaceGitBridge>,
    /// Shared Editor-owned language-service composition runtime. Workspace
    /// stores only the injected handle; process/document state stays in the
    /// editor capability.
    pub(crate) editor_language_services: Arc<LanguageServiceRuntime>,
    pub(crate) language_servers: LanguageServers,
    pub(crate) project_trust: project_trust::ProjectTrust,
    /// Shared typed projection of diagnostics from the open Editor buffers.
    pub(crate) editor_diagnostics: HashMap<SpaceId, ProjectDiagnosticRegistry>,
    pub(crate) git_graph_service: Arc<dyn GitGraphService>,
    pub(crate) mcp_access: Arc<dyn McpSessionAccessService>,
    pub(crate) mcp_tab_operations: Arc<dyn McpTabOperationService>,
    pub(crate) tokio: TokioHandle,
    pub(crate) host_view: HostView,
    /// Host ids queued by the host manager for connection, drained in `render`
    /// (where a `&mut Window` is available).
    pub(crate) pending_connect: Vec<String>,
    pub(crate) prompt_shown: bool,
    /// Injected SSH connection-event source → UI bridge. The source
    /// owns transport translation; Workspace receives typed events only.
    pub(crate) _ssh_event_bridge: Entity<SshEventBridge>,
    /// Injected MCP event source → UI bridge. MCP requests and activity are
    /// delivered separately from the SSH connection lifecycle.
    pub(crate) _mcp_event_bridge: Entity<McpEventBridge>,
    /// Periodic session-snapshot writer — covers force-quit; the
    /// window-close hook in `AppShell` covers the normal path.
    pub(crate) transfer_service: Arc<dyn TransferService>,

    /// Tab open/close requests from the MCP bridge, drained in `render`.
    pub(crate) pending_mcp: Vec<McpTabOp>,
    /// Client-side mirror of the bridge's per-tab agent-access grants
    /// — shared with the header badge in `AppShell`.
    pub(crate) agent_access: Entity<AgentAccessStore>,

    /// Signature of the rejected project-settings keys already reported for
    /// the current explicit project transition. This is only notification
    /// deduplication; project settings are synchronized by transitions, never
    /// from the render path.
    pub(crate) last_project_settings_rejection_signature: Option<String>,
}

/// Where a [`Workspace`] keeps its state. Injected so tests never touch the
/// user's directories.
#[derive(Clone, Debug)]
pub struct WorkspaceDirs {
    pub data: std::path::PathBuf,
    pub config: std::path::PathBuf,
}

impl gpui::Global for WorkspaceDirs {}

impl WorkspaceDirs {
    /// The directories of the installed app.
    pub fn user() -> Self {
        Self {
            data: labonair_filesystem::paths::data_dir(),
            config: labonair_filesystem::paths::config_dir(),
        }
    }

    pub(crate) fn data(cx: &App) -> std::path::PathBuf {
        cx.try_global::<Self>()
            .map_or_else(labonair_filesystem::paths::data_dir, |d| d.data.clone())
    }

    pub(crate) fn config(cx: &App) -> std::path::PathBuf {
        cx.try_global::<Self>()
            .map_or_else(labonair_filesystem::paths::config_dir, |d| d.config.clone())
    }
}

/// Terminal registry, automation hub, background layer and async runtime a
/// [`Workspace`] runs on.
pub struct WorkspaceRuntime {
    pub registry: Arc<TerminalRegistry>,
    pub automation_events: labonair_automation_core::EventHub,
    pub background: BackgroundHost,
    pub tokio: TokioHandle,
    pub dirs: WorkspaceDirs,
}

/// The capabilities a [`Workspace`] consumes, injected by the composition root.
pub struct WorkspaceServices {
    pub ssh: Arc<dyn SshConnectionService>,
    pub ssh_remote: Arc<dyn SshRemoteCommandService>,
    pub ssh_remote_file: Arc<dyn SshRemoteFileService>,
    pub ssh_forwards: Arc<dyn SshForwardService>,
    pub sftp_session: Arc<dyn SftpSessionService>,
    pub sftp_browser: Arc<dyn SftpBrowserService>,
    pub git: Arc<dyn GitService>,
    pub git_graph_service: Arc<dyn GitGraphService>,
    pub ssh_event_source: Arc<dyn SshEventSource>,
    pub mcp_event_source: Arc<dyn McpEventSource>,
    pub mcp_access: Arc<dyn McpSessionAccessService>,
    pub mcp_tab_operations: Arc<dyn McpTabOperationService>,
    pub transfer_service: Arc<dyn TransferService>,
    pub daemon_services: DaemonServices,
}

/// Entities and the host contract a [`Workspace`] shares with other surfaces.
pub struct WorkspaceShared {
    pub theme: Entity<ThemeStore>,
    pub agent_access: Entity<AgentAccessStore>,
    pub host_view: HostView,
    pub hosts: Entity<HostManagerView>,
}

impl EventEmitter<WorkspaceEvent> for Workspace {}

impl Workspace {
    pub fn new(
        runtime: WorkspaceRuntime,
        services: WorkspaceServices,
        shared: WorkspaceShared,
        restore: Option<crate::session_v3::SpacesSnapshotV3>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let WorkspaceRuntime {
            registry,
            automation_events,
            background,
            tokio,
            dirs,
        } = runtime;
        let data_dir = dirs.data.clone();
        cx.set_global(dirs);
        let WorkspaceServices {
            ssh,
            ssh_remote,
            ssh_remote_file,
            ssh_forwards,
            sftp_session,
            sftp_browser,
            git,
            git_graph_service,
            ssh_event_source,
            mcp_event_source,
            mcp_access,
            mcp_tab_operations,
            transfer_service,
            daemon_services,
        } = services;
        let WorkspaceShared {
            theme,
            agent_access,
            host_view,
            hosts,
        } = shared;
        let tabs = cx.new(|_| TabStore::new());
        let spaces = cx.new(|_| SpaceStore::new());
        let server_workspace =
            cx.new(|_| crate::server_workspace::ServerWorkspace::new(data_dir.clone()));
        cx.observe(&tabs, |this, _, cx| {
            this.save_session_soon(cx);
            cx.notify()
        })
        .detach();
        cx.observe(&spaces, |this, _, cx| {
            this.sync_project_trust(cx);
            this.save_session_soon(cx);
            cx.notify()
        })
        .detach();
        cx.subscribe(
            &server_workspace,
            |this, _, event: &crate::server_workspace::ServerWorkspaceEvent, cx| {
                this.on_server_event(event, cx)
            },
        )
        .detach();
        if cx.has_global::<labonair_settings::SettingsStore>() {
            cx.observe_global::<labonair_settings::SettingsStore>(|this, cx| {
                this.port_forwards.read(cx).sync_policy(cx);
                cx.notify()
            })
            .detach();
        }
        cx.subscribe(&tabs, |this, _, ev: &crate::tabs::ActiveTabChanged, cx| {
            this.acknowledge_agent_badges(ev.0, cx);
            if let Some(editor) = this.editors.get(&this.editor_slot_for_tab(ev.0)).cloned() {
                editor.update(cx, |e, cx| e.check_external(cx));
            }
            // Keep the active space's "resume here" tab current live, so a
            // later `switch_space` away and back lands on the right tab
            // without a separate save step.
            let active_space = this.spaces.read(cx).active_id();
            let active_tab = this
                .tabs
                .read(cx)
                .get(ev.0)
                .filter(|tab| tab.space_id == active_space)
                .map(|tab| tab.id);
            this.spaces.update(cx, |s, _| {
                s.record_last_active_tab(active_space, active_tab);
            });
        })
        .detach();
        cx.observe(&theme, |_, _, cx| cx.notify()).detach();
        cx.observe(background.pulse(), |_, _, cx| cx.notify())
            .detach();

        let meta_sync = cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(META_SYNC_INTERVAL).await;
            if this.update(cx, |this, cx| this.sync_meta(cx)).is_err() {
                break;
            }
        });
        let agent_sync = cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(AGENT_SYNC_INTERVAL).await;
            if this.update(cx, |this, cx| this.sync_agents(cx)).is_err() {
                break;
            }
        });

        // SSH connection events → UI: one injected source and one
        // foreground bridge. No backend event bus reaches Workspace.
        let ssh_event_bridge = {
            let workspace = cx.entity().downgrade();
            cx.new(|cx| SshEventBridge::new(ssh_event_source, workspace, cx))
        };
        let mcp_event_bridge = {
            let workspace = cx.entity().downgrade();
            cx.new(|cx| McpEventBridge::new(mcp_event_source, workspace, cx))
        };

        let search_tokio = tokio.clone();
        let ssh_connect =
            cx.new(|cx| SshConnect::new(ssh.clone(), tokio.clone(), theme.clone(), cx));
        cx.observe(&ssh_connect, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&ssh_connect, |this, _, event, cx| {
            this.on_ssh_connect_event(event, cx)
        })
        .detach();
        let remote_edits =
            cx.new(|cx| RemoteEdits::new(ssh_remote_file.clone(), tokio.clone(), cx));
        cx.subscribe(&remote_edits, |this, _, event, cx| match event {
            RemoteEditEvent::Staged {
                session_id,
                remote_path,
                host_id,
                temp_path,
                opened,
            } => {
                this.pending_open.push(PendingOpen::RemoteEdit {
                    session_id: session_id.clone(),
                    remote_path: remote_path.clone(),
                    host_id: host_id.clone(),
                    temp_path: temp_path.clone(),
                    opened: opened.clone(),
                });
                cx.notify();
            }
            RemoteEditEvent::Accepted { slot } => this.refresh_unsaved_markers(*slot, cx),
        })
        .detach();
        let port_forwards =
            cx.new(|cx| PortForwards::new(ssh_forwards, tokio.clone(), host_view.clone(), cx));
        cx.observe(&port_forwards, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&port_forwards, |this, _, event, cx| {
            this.on_port_forwards_event(event, cx)
        })
        .detach();

        let rename_input = cx.new(|cx| InputState::new(window, cx));
        let new_space_search =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search projects\u{2026}"));
        let _input_subs = [
            cx.subscribe(&rename_input, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    this.commit_tab_rename(cx);
                    this.commit_space_rename(cx);
                }
            }),
            cx.subscribe(
                &new_space_search,
                |this, _, event: &InputEvent, cx| match event {
                    InputEvent::Change => cx.notify(),
                    InputEvent::PressEnter { .. } => this.open_first_recent_match(cx),
                    _ => {}
                },
            ),
        ];

        let editor_git_bridge = Arc::new(WorkspaceGitBridge::new(git.clone(), tokio.clone()));
        let editor_language_services = Arc::new(LanguageServiceRuntime::default());
        editor_language_services.set_tokio_handle(tokio.clone());
        let language_servers =
            LanguageServers::system(tokio.clone(), data_dir.join("trusted_projects.json"));
        let editor_diagnostics = HashMap::new();
        let mut this = Self {
            daemon_services,
            registry,
            automation_events,
            tabs,
            spaces,
            server_workspace,
            shared_base: None,
            shared_sync: shared_workspace::SharedSync::default(),
            pane_sync: HashMap::new(),
            pane_focus_after_push: HashMap::new(),
            awaited_pane_splits: HashMap::new(),
            resize_pending: None,
            pending_shared_tab: None,
            closed_tabs: VecDeque::new(),
            shared_unopened_tabs: HashMap::new(),
            space_read_cache: HashMap::new(),
            space_reads_inflight: std::collections::HashSet::new(),
            shared_ready: false,
            shared_release_started: false,
            shared_bootstrapping: false,
            shared_transition_pending: false,
            pending_shared_bootstrap: None,
            pending_shared_error: None,
            pending_shared_join: None,
            restore_alive: None,
            restore_alive_inflight: false,
            restore_alive_ssh: Vec::new(),
            attaching_sessions: Default::default(),
            spaces_menu: MenuSlot::new(),
            space_actions_menu: MenuSlot::new(),
            collapsed_spaces: std::collections::HashSet::new(),
            space_rename: None,
            recent_projects: recent_projects::load(&data_dir),
            recent_projects_open: false,
            new_space_menu: MenuSlot::new(),
            new_space_search,
            theme,
            background,
            layouts: HashMap::new(),
            pane_icon_recency: HashMap::new(),
            panes: Panes::default(),
            agent_keep_awake: labonair_power::KeepAwakeController::new(),
            agent_dock_badge: labonair_notifications::DockBadge::new(),
            agent_keep_awake_until: None,
            agent_notification_targets: HashMap::new(),
            editors: HashMap::new(),
            explorer_sticky: std::cell::RefCell::new(None),
            cwd_sticky: std::cell::RefCell::new(None),
            zoom: crate::zoom::ZoomState::default(),
            fresh_pane: None,
            pane_dnd: crate::pane_drop::PaneDnd::default(),
            hover_pointer: None,
            tab_hover: crate::tab_hover::TabHover::default(),
            pane_area: std::rc::Rc::new(std::cell::Cell::new(None)),
            git_graph: None,
            onboarding: None,
            hosts,
            project_diff: None,
            project_diff_host_id: None,
            project_diff_target: None,
            diff_compare_mark: None,
            port_forwards,
            ssh_connect,
            project_search: ProjectSearch::new(search_tokio),
            panel_registry: labonair_panel::PanelRegistry::new(),
            status_item_registry: labonair_panel::StatusItemRegistry::new(),
            context: context::WorkspaceContext::standalone(),
            dock_save: None,
            primary_dock_position: labonair_panel::DockPosition::Left,
            left_dock: crate::dock::Dock::new(labonair_panel::DockPosition::Left),
            right_dock: crate::dock::Dock::new(labonair_panel::DockPosition::Right),
            bottom_dock: crate::dock::Dock::new(labonair_panel::DockPosition::Bottom),
            tabs_panel: None,
            window_chrome: None,
            pane_registry: Default::default(),
            corner: None,
            remote_edits,
            pending_sftp: Vec::new(),
            pending_open: Vec::new(),
            pending_close: VecDeque::new(),
            closing_space: None,
            pending_quit: None,
            pending_host_confirmation: None,
            context_menu: MenuSlot::new(),
            new_tab_menu: MenuSlot::new(),
            tab_strip: Default::default(),
            dock_reveal: Default::default(),
            pane_motion: Default::default(),
            new_tab_submenu: None,
            rename_tab: None,
            rename_input,
            _input_subs,
            focus_handle: cx.focus_handle(),
            preview_url_cache: None,
            _meta_sync: meta_sync,
            _agent_sync: agent_sync,
            pending_resume: Vec::new(),
            resume_waits_for_server: false,
            git,
            editor_git_bridge,
            editor_language_services,
            language_servers,
            project_trust: project_trust::ProjectTrust::new(cx),
            editor_diagnostics,
            git_graph_service,
            mcp_access,
            mcp_tab_operations,
            ssh,
            ssh_remote,
            sftp_session,
            sftp_browser,
            tokio,
            host_view,
            pending_connect: Vec::new(),
            prompt_shown: false,
            _ssh_event_bridge: ssh_event_bridge,
            _mcp_event_bridge: mcp_event_bridge,
            transfer_service,
            pending_mcp: Vec::new(),
            agent_access,
            last_project_settings_rejection_signature: None,
        };
        cx.on_app_quit(|this, cx| {
            this.flush_docks(cx);
            let servers = this.language_servers.shutdown_all();
            async move {
                let _ = servers.await;
            }
        })
        .detach();
        cx.observe(&this.agent_access, |_, _, cx| cx.notify())
            .detach();

        // Startup. A passed-in snapshot
        // means session restore is on *and* a snapshot was found — replay
        // every space it carried, even if a space restores zero tabs (an
        // empty space is a valid state). With no snapshot, honour the
        // `startup_tab` preference in the single seeded Default space:
        // `terminal` opens one local terminal, `empty` opens nothing. There
        // is no automatic host-manager tab any more.
        match restore {
            Some(snapshot) => {
                let mut space_ids = Vec::with_capacity(snapshot.spaces.len());
                for (index, entry) in snapshot.spaces.iter().enumerate() {
                    let id = this.spaces.update(cx, |s, cx| {
                        s.restore_entry(
                            index == 0,
                            labonair_workspace_storage::SpaceId::new(),
                            entry.name.clone(),
                            entry.session.identity.clone(),
                            cx,
                        )
                    });
                    space_ids.push(id);
                    this.tabs.update(cx, |s, _| s.set_current_space(id));

                    let result = this.restore_session(&entry.session, window, cx);
                    for (title, reason) in &result.failed {
                        tracing::warn!(title, reason, "session tab not restored");
                    }

                    // Record this space's "resume here" tab now, while
                    // `current_space` is still pinned to it — the very next
                    // space's restore would otherwise overwrite
                    // `TabStore::active_id` before we get a chance to read it.
                    let last_tab = this.tabs.read(cx).active_id();
                    let belongs = this.tabs.read(cx).get(last_tab).map(|t| t.space_id) == Some(id);
                    this.spaces.update(cx, |s, _| {
                        s.record_last_active_tab(id, belongs.then_some(last_tab));
                    });
                }

                let active_space_id = space_ids
                    .get(snapshot.active_space_index)
                    .copied()
                    .unwrap_or(DEFAULT_SPACE_ID);
                this.apply_space_switch(active_space_id, cx);
            }
            None => {
                let startup = GeneralSettings::try_get(cx)
                    .map(|s| s.default_startup_tab())
                    .unwrap_or_default();
                match startup {
                    StartupTab::Terminal => this.open_terminal_tab(window, cx),
                    StartupTab::Empty => {}
                }
            }
        }
        // Scrollback cleanup: drop files for panes that no longer
        // exist plus anything past the retention window. Runs once on startup,
        // after restore has re-registered the panes it could bring back.
        this.cleanup_scrollback(cx);
        this.save_session_soon(cx);
        // Orphaned daemon sessions are opened by `apply_shared_bootstrap`, after
        // the async restore has adopted its panes. Doing it here (nothing adopted
        // yet) opened every live session as an extra tab on top of the restored one.
        cx.subscribe_in(
            &labonair_notifications::notification_center(cx),
            window,
            |this, _, event: &labonair_notifications::NotificationActionEvent, window, cx| {
                if event.action_id == forward_notify::SHOW_ACTION {
                    cx.emit(WorkspaceEvent::ManageForwards);
                } else if event.action_id == "workspace.open-script-error-file" {
                    let path = labonair_notifications::notification_center(cx)
                        .read(cx)
                        .snapshots()
                        .into_iter()
                        .find(|notification| notification.id == event.notification_id)
                        .and_then(|notification| notification.details)
                        .map(|path| path.to_string());
                    if let Some(path) = path {
                        this.open_file(path, false, window, cx);
                    }
                } else if let Some(id) = event
                    .action_id
                    .strip_prefix(forward_notify::AUTH_ACTION_PREFIX)
                {
                    cx.emit(WorkspaceEvent::OpenForwardPrompt(labonair_ssh::ForwardId(
                        id.to_string(),
                    )));
                } else if event.action_id == agent_integration::OPEN_RESULT_ACTION
                    || event.action_id == program_notifications::SHOW_PANE_ACTION
                {
                    this.open_agent_result(event.notification_id, window, cx);
                }
            },
        )
        .detach();
        this.port_forwards.read(cx).sync_policy(cx);
        this
    }

    fn open_agent_result(
        &mut self,
        notification_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pane_id) = self.agent_notification_targets.remove(&notification_id) else {
            return;
        };
        self.focus_pane_tab(pane_id, window, cx);
    }

    /// Focus the tab holding `pane_id`; false when the pane is gone.
    pub fn open_os_notification_target(
        &mut self,
        target: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match agent_integration::decode_pane_target(target) {
            Some(pane_id) => self.focus_pane_tab(pane_id, window, cx),
            None => false,
        }
    }

    fn focus_pane_tab(
        &mut self,
        pane_id: PaneId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(tab_id) = self
            .layouts
            .iter()
            .find_map(|(tab_id, layout)| layout.leaves().contains(&pane_id).then_some(*tab_id))
        else {
            return false;
        };
        let Some(tab) = self.tabs.read(cx).get(tab_id).cloned() else {
            return false;
        };
        if self.spaces.read(cx).active_id() != tab.space_id {
            self.switch_space(tab.space_id, cx);
        }
        self.select_tab(tab_id, window, cx);
        true
    }

    /// Remove orphaned / stale persisted scrollback files: stale
    /// files that no stored tab of any Space references (the server answers
    /// that) and no live host session owns.
    pub(crate) fn cleanup_scrollback(&self, cx: &mut Context<Self>) {
        // Without the server's view of every Space nothing can be called
        // unreferenced; retain the files rather than delete someone's.
        if !self.shared_ready {
            return;
        }
        let retention = terminal_settings(cx).scrollback_retention_secs();
        let data_dir = WorkspaceDirs::data(cx);
        let scrollback_lines = terminal_settings(cx).detached_scrollback_lines();
        let referenced = self
            .server_workspace
            .update(cx, |server, cx| server.scrollback_keys(None, cx));
        cx.spawn(async move |_this, cx| {
            let referenced = match referenced.await {
                Ok(keys) => keys.into_iter().collect::<std::collections::HashSet<_>>(),
                Err(error) => {
                    tracing::warn!(%error, "cannot check Workspace scrollback references");
                    return;
                }
            };
            cx.background_executor()
                .spawn(async move {
                    let sessions = match labonair_terminal::HostControl::new(
                        data_dir.clone(),
                        scrollback_lines,
                    )
                    .list()
                    .await
                    {
                        Ok(sessions) => sessions,
                        Err(error) => {
                            tracing::debug!(%error, "skip scrollback cleanup while the host is unavailable");
                            return;
                        }
                    };
                    let live_host_keys = sessions
                        .into_iter()
                        .flat_map(|session| {
                            session
                                .pane_tag
                                .into_iter()
                                .chain(std::iter::once(session.persist_key))
                        })
                        .collect::<std::collections::HashSet<_>>();
                    for key in labonair_terminal::scrollback::stale_keys(&data_dir, retention) {
                        if referenced.contains(&key) || live_host_keys.contains(&key) {
                            continue;
                        }
                        labonair_terminal::scrollback::delete(&data_dir, &key);
                    }
                })
                .await;
        })
        .detach();
    }

    /// Return the filesystem root for workspace-owned file surfaces.
    ///
    /// The workspace owns the project/standalone precedence rule. Shell
    /// composition roots should consume this contract instead of rebuilding
    /// it for individual panels.
    pub(crate) fn filesystem_root(&self, cx: &App) -> Option<String> {
        context::resolve_filesystem_root(
            self.context
                .identity()
                .project_root()
                .map(std::path::Path::to_path_buf),
            self.context_cwd(cx),
            dirs::home_dir(),
        )
    }

    /// The root and remote host identity the sidebar Explorer should browse.
    /// Whether it follows the pane's cwd or stays put is decided per pane
    /// (`context::resolve_explorer_root`).
    pub fn explorer_root(&self, cx: &App) -> Option<context::ExplorerTarget> {
        self.explorer_resolve(cx).0
    }

    /// Whether the Explorer currently follows the focused pane's cwd.
    pub fn explorer_follows(&self, cx: &App) -> bool {
        self.explorer_resolve(cx).1
    }

    /// Flip the focused pane between following and staying at its current root.
    pub fn toggle_explorer_follow(&mut self, cx: &mut Context<Self>) {
        let Some((_, pane)) = self.active_pane(cx) else {
            return;
        };
        let (target, follows) = self.explorer_resolve(cx);
        let mode = if follows {
            context::ExplorerMode::Pinned(target)
        } else {
            context::ExplorerMode::Follow
        };
        self.panes.record_mut(pane).explorer_mode = Some(mode);
        cx.notify();
    }

    fn explorer_resolve(&self, cx: &App) -> (Option<context::ExplorerTarget>, bool) {
        let mode = self
            .active_pane(cx)
            .and_then(|(_, pane)| self.panes.record(pane)?.explorer_mode.as_ref());
        let remote = self.active_remote_target(cx).map(|(host_id, session_id)| {
            labonair_explorer_host::RemoteExplorerTarget {
                host_id,
                session_id,
            }
        });
        let live = self
            .active_cwd(cx)
            .map(|path| labonair_explorer_host::ExplorerRootTarget { path, remote });
        let (target, follows) = context::resolve_explorer_root(
            mode,
            self.context
                .identity()
                .project_root()
                .map(std::path::Path::to_path_buf),
            live.clone(),
            self.explorer_sticky.borrow().clone(),
            dirs::home_dir(),
        );
        if follows && live.is_some() {
            *self.explorer_sticky.borrow_mut() = live;
        }
        (target, follows)
    }

    /// The live SSH connection id backing the active tab's terminal, if any.
    fn active_ssh_session_id(&self, cx: &App) -> Option<String> {
        let (_, pane) = self.active_pane(cx)?;
        self.panes.ssh(pane).map(|ssh| ssh.ssh_id.clone())
    }

    /// Spawn the Workspace filesystem adapter for one Editor-owned finder
    /// generation. The root is passed explicitly and all traversal and
    /// canonicalization happen on the blocking runtime, never on GPUI's
    /// foreground thread.
    pub(crate) fn file_finder_listing(
        &self,
        filesystem_root: std::path::PathBuf,
        query: FileFinderQuery,
        generation: u64,
    ) -> tokio::task::JoinHandle<Result<FileFinderResult, String>> {
        crate::file_finder::spawn_listing(&self.tokio, filesystem_root, query, generation)
    }

    /// Return the repository root for workspace-owned Git surfaces.
    pub fn git_root(&self, cx: &App) -> Option<String> {
        context::resolve_git_root(
            self.context
                .identity()
                .project_root()
                .map(std::path::Path::to_path_buf),
            self.context_cwd(cx),
        )
    }

    /// Apply one explicit project/standalone identity transition.
    ///
    /// Also writes the resulting identity back onto the currently active
    /// Space. `apply_space_switch` already left the active Space's stored
    /// identity in sync before calling this, so that write is a harmless
    /// no-op there; for the direct "Open Project…" / "Return to Standalone"
    /// commands (which retarget the active Space in place rather than
    /// creating a new one) it is the fix that keeps `SpaceStore` from going
    /// stale — without it, switching away and back to that Space would
    /// silently revert the retarget.
    pub(crate) fn apply_transition(
        &mut self,
        transition: context::WorkspaceTransition,
        cx: &mut Context<Self>,
    ) {
        if !self.context.apply_transition(&transition) {
            return;
        }
        self.sync_editor_git_context();
        self.defer_project_trust_sync(cx);
        let active_space = self.spaces.read(cx).active_id();
        match transition {
            context::WorkspaceTransition::OpenProject { root } => {
                self.last_project_settings_rejection_signature = None;
                labonair_settings::set_active_project_root(cx, Some(root.clone()));
                self.spaces.update(cx, |s, cx| {
                    s.set_identity(active_space, context::WorkspaceIdentity::project(root), cx)
                });
                self.notify_project_settings_rejections(cx);
                cx.notify();
            }
            context::WorkspaceTransition::ReturnToStandalone => {
                self.last_project_settings_rejection_signature = None;
                labonair_settings::set_active_project_root(cx, None);
                self.spaces.update(cx, |s, cx| {
                    s.set_identity(active_space, context::WorkspaceIdentity::Standalone, cx)
                });
                cx.notify();
            }
        }
    }

    /// Explicit "Open Project…" action: re-roots the *active* Space at
    /// `root` in place (unlike `create_space_from_project`, which opens a
    /// new Space for it) and records it in Recent Projects. The shell's
    /// project-folder picker calls this once a folder is chosen, rather than
    /// `apply_transition` directly, so a bare internal resync (Space switch)
    /// never bumps Recent Projects on its own.
    pub fn open_project_in_place(&mut self, root: std::path::PathBuf, cx: &mut Context<Self>) {
        self.apply_transition(
            context::WorkspaceTransition::OpenProject { root: root.clone() },
            cx,
        );
        self.record_recent_project(root, cx);
    }

    /// Switch which Space is visible. No-op if `target` is already active or
    /// unknown. Reuses `apply_transition` for Explorer/Git/settings-root
    /// retargeting — the same path "Open Project…" already uses — so a Space
    /// switch changes both which tabs are shown *and* which project scope is
    /// live, in one step.
    pub(crate) fn switch_space(&mut self, target: SpaceId, cx: &mut Context<Self>) {
        if target == self.spaces.read(cx).active_id() {
            return;
        }
        let Some(target_space) = self.spaces.read(cx).get(target).cloned() else {
            return;
        };
        let current_shared = self.shared_base.as_ref().map(|base| base.id);
        if self.shared_ready
            && (!target_space.loaded || current_shared != Some(target_space.shared_id))
        {
            self.request_shared_space_join(target, cx);
            return;
        }
        self.apply_space_switch(target, cx);
    }

    /// The actual switch, without the "already active" guard — also used to
    /// land on the right space/tab once startup restore has recreated every
    /// space's tabs (see `Workspace::new`), where the freshly-seeded
    /// `SpaceStore` may already *report* `DEFAULT_SPACE_ID` as active even
    /// though its identity/active-tab still need to be applied.
    fn apply_space_switch(&mut self, target: SpaceId, cx: &mut Context<Self>) {
        let Some(target_space) = self.spaces.read(cx).get(target).cloned() else {
            return;
        };
        let outgoing = self.spaces.read(cx).active_id();
        let current_tab = self.tabs.read(cx).active_id();
        let current_belongs =
            self.tabs.read(cx).get(current_tab).map(|t| t.space_id) == Some(outgoing);
        let resume_tab = self.spaces.update(cx, |s, cx| {
            s.switch_recording(outgoing, current_belongs.then_some(current_tab), target, cx)
        });
        self.tabs.update(cx, |s, _| s.set_current_space(target));
        self.defer_project_trust_sync(cx);

        // Edge case: the target space's project root was deleted from disk
        // since it was last active. Don't silently point Explorer/Git at a
        // dead root — switch the tabs but leave the current identity as-is
        // and tell the user why.
        match &target_space.identity {
            context::WorkspaceIdentity::Project { root } if root.is_dir() => {
                self.apply_transition(
                    context::WorkspaceTransition::OpenProject { root: root.clone() },
                    cx,
                );
            }
            context::WorkspaceIdentity::Project { root } => {
                labonair_notifications::notify_err::<()>(
                    "Switch Space",
                    Err(format!(
                        "\"{}\"'s project folder no longer exists ({}).",
                        target_space.name,
                        root.display()
                    )),
                    cx,
                );
            }
            context::WorkspaceIdentity::Standalone => {
                self.apply_transition(context::WorkspaceTransition::ReturnToStandalone, cx);
            }
        }

        let next_tab = resume_tab
            .filter(|id| self.tabs.read(cx).get(*id).map(|t| t.space_id) == Some(target))
            .or_else(|| {
                self.tabs
                    .read(cx)
                    .tabs_in_space(target)
                    .first()
                    .map(|t| t.id)
            });
        if let Some(id) = next_tab {
            self.tabs.update(cx, |s, cx| s.set_active(id, cx));
        } else {
            self.tabs.update(cx, |s, cx| s.clear_active(cx));
        }
        cx.notify();
    }

    /// Create a new Standalone space (auto-numbered name) and switch to it.
    pub(crate) fn create_space_standalone(&mut self, cx: &mut Context<Self>) -> SpaceId {
        let n = self.spaces.read(cx).len() + 1;
        let id = self.spaces.update(cx, |s, cx| {
            s.create(
                format!("Space {n}"),
                context::WorkspaceIdentity::Standalone,
                cx,
            )
        });
        if self.shared_ready {
            self.request_shared_space_create(id, cx);
        } else {
            self.switch_space(id, cx);
        }
        id
    }

    /// Create a new Project-backed space rooted at `root` and switch to it.
    /// Called by the shell once the native folder picker resolves (mirrors
    /// `request_open_project`'s split: Workspace owns the identity, the shell
    /// owns the platform picker).
    pub fn create_space_from_project(
        &mut self,
        root: std::path::PathBuf,
        cx: &mut Context<Self>,
    ) -> SpaceId {
        let name = root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| root.display().to_string());
        let id = self.spaces.update(cx, |s, cx| {
            s.create(name, context::WorkspaceIdentity::project(root.clone()), cx)
        });
        if self.shared_ready {
            self.request_shared_space_create(id, cx);
        } else {
            self.switch_space(id, cx);
        }
        self.record_recent_project(root, cx);
        id
    }

    /// Reopen a project from "Recent Projects": switches to the existing
    /// Space already rooted there if one is open, otherwise creates a new
    /// one — avoids piling up duplicate Spaces for the same folder.
    pub(crate) fn open_or_create_project_space(
        &mut self,
        root: std::path::PathBuf,
        cx: &mut Context<Self>,
    ) -> SpaceId {
        let existing = self
            .spaces
            .read(cx)
            .spaces()
            .iter()
            .find(|s| s.identity.project_root() == Some(root.as_path()))
            .map(|s| s.id);
        if let Some(id) = existing {
            self.switch_space(id, cx);
            self.record_recent_project(root, cx);
            id
        } else {
            self.create_space_from_project(root, cx)
        }
    }

    /// Record `root` in the persisted Recent Projects list (best-effort disk
    /// write) — shared by every path that roots a Space at a project folder.
    fn record_recent_project(&mut self, root: std::path::PathBuf, cx: &App) {
        self.recent_projects.record(root);
        recent_projects::save(&WorkspaceDirs::data(cx), &self.recent_projects);
    }

    /// Recent project folders opened via Spaces, most-recent first — feeds
    /// the "Recent Projects" section of the Spaces popover / Tabs sidebar.
    pub(crate) fn recent_projects(&self) -> &[recent_projects::RecentProject] {
        self.recent_projects.entries()
    }

    /// Ask the application shell to present the native folder picker for a
    /// *new* space (as opposed to `request_open_project`, which re-roots the
    /// current space).
    pub(crate) fn request_new_project_space(&self, cx: &mut Context<Self>) {
        cx.emit(WorkspaceEvent::NewProjectSpace);
    }

    fn sync_editor_git_context(&self) {
        self.editor_git_bridge.set_context(EditorGitContext {
            root: self
                .context
                .identity()
                .project_root()
                .map(|root| root.to_string_lossy().into_owned()),
            session_id: None,
        });
    }

    /// Request an explicit project-folder selection from the application
    /// composition root. Workspace owns the resulting identity; the shell
    /// only supplies the platform picker because it owns the application
    /// window and platform services.
    pub(crate) fn request_open_project(&self, cx: &mut Context<Self>) {
        cx.emit(WorkspaceEvent::OpenProject);
    }

    /// The working directory of the active pane's shell, if known — feeds the
    /// status-bar cwd breadcrumb.
    pub(crate) fn active_cwd(&self, cx: &App) -> Option<String> {
        let (_, pane) = self.active_pane(cx)?;
        self.panes
            .terminal(pane)
            .and_then(|entry| entry.view.read(cx).cwd())
            .or_else(|| self.panes.record(pane).and_then(|r| r.anchor.clone()))
    }

    /// [`Self::active_cwd`], falling back to the last local one for focused
    /// panes that have neither a live cwd nor an anchor. Remote (SSH) cwds
    /// are never remembered: the fallback feeds local-only surfaces.
    fn context_cwd(&self, cx: &App) -> Option<String> {
        let live = self.active_cwd(cx);
        if live.is_some() && self.active_ssh_session_id(cx).is_none() {
            *self.cwd_sticky.borrow_mut() = live.clone();
        }
        live.or_else(|| self.cwd_sticky.borrow().clone())
    }

    /// The directory a pane opened right now is anchored to: the current
    /// workspace context (project root, else the focused pane's cwd/anchor),
    /// falling back to the opened file's own directory.
    fn anchor_dir(&self, file: Option<&str>, cx: &App) -> Option<String> {
        self.git_root(cx).or_else(|| {
            let parent = std::path::Path::new(file?).parent()?;
            Some(parent.to_string_lossy().into_owned())
        })
    }

    /// Pin `pane` to `dir` (see [`PaneRecord::anchor`]).
    pub(crate) fn set_pane_anchor(&mut self, pane: PaneId, dir: Option<String>) {
        match dir {
            Some(dir) => {
                self.panes.record_mut(pane).anchor = Some(dir);
            }
            None => {
                if let Some(record) = self.panes.existing_mut(pane) {
                    record.anchor = None;
                }
            }
        }
    }

    /// The working directory to seed a freshly spawned local terminal with.
    /// Prefers the active pane's live cwd, so splits/new tabs keep following
    /// wherever the user already `cd`-ed to; falls back to the active space's
    /// project root when there is no live cwd yet (e.g. the first terminal
    /// opened in a brand-new Project space), and finally to the shell's own
    /// default (home) when there is no project scope either.
    pub(crate) fn terminal_spawn_cwd(&self, cx: &App) -> Option<String> {
        context::resolve_terminal_cwd(
            self.context_cwd(cx),
            self.context
                .identity()
                .project_root()
                .map(std::path::Path::to_path_buf),
        )
    }

    /// Report project-settings keys rejected by the project whitelist once per
    /// explicit project transition. This is deliberately called after a
    /// transition or an explicit project-settings refresh, never during
    /// rendering.
    fn notify_project_settings_rejections(&mut self, cx: &mut Context<Self>) {
        let rejected = cx
            .global::<labonair_settings::SettingsStore>()
            .project_rejected_keys();
        if !rejected.is_empty() {
            let signature = rejected.join("\u{1f}");
            if self.last_project_settings_rejection_signature.as_deref() == Some(&signature) {
                return;
            }
            self.last_project_settings_rejection_signature = Some(signature);
            let body = format!(
                "Ignored (not allowed from a project settings file): {}",
                rejected.join(", ")
            );
            labonair_notifications::notify_err::<()>("Project settings", Err(body), cx);
        }
    }

    /// Command: create (if missing) `<project root>/.labonair/settings.json`
    /// from the commented scaffold and open it as an editor tab. The root comes from the
    /// explicit workspace identity;
    /// terminal cwd is intentionally not used as an implicit project choice.
    pub fn open_or_create_project_settings(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(root) = self
            .context
            .identity()
            .project_root()
            .map(std::path::Path::to_path_buf)
        else {
            labonair_notifications::notify_err::<()>(
                "Project settings",
                Err("Open a project before opening project settings.".to_string()),
                cx,
            );
            return false;
        };
        let path = match labonair_settings::ensure_project_settings_file(&root) {
            Ok(path) => path,
            Err(err) => {
                labonair_notifications::notify_err::<()>("Project settings", Err(err), cx);
                return false;
            }
        };
        // The directory may not have existed (and thus not been watchable)
        // before `ensure_project_settings_file` created it — force a
        // reload + fresh watch rather than relying on the next render.
        labonair_settings::refresh_project_watch(cx);
        self.notify_project_settings_rejections(cx);
        self.open_file(path.to_string_lossy().into_owned(), false, window, cx);
        true
    }

    /// Command: "Open Settings (JSON)" — create (if
    /// missing) `~/.config/labonair/config.json` from the
    /// commented scaffold and open it as an editor tab. Unlike the project
    /// settings command above, this always succeeds (the user settings path
    /// doesn't depend on an active pane's cwd).
    pub fn open_or_create_user_settings_json(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let path = match labonair_settings::ensure_user_settings_file() {
            Ok(path) => path,
            Err(err) => {
                labonair_notifications::notify_err::<()>("Settings", Err(err), cx);
                return;
            }
        };
        self.open_file(path.to_string_lossy().into_owned(), false, window, cx);
    }

    /// Create (if missing) `~/.config/labonair/keymap.json` and open it as an
    /// editor tab, the raw-edit action from Settings' Keymap page.
    pub fn open_or_create_user_keymap_json(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let path = match labonair_keymap::file::ensure_user_keymap_file() {
            Ok(path) => path,
            Err(err) => {
                labonair_notifications::notify_err::<()>("Keymap", Err(err), cx);
                return;
            }
        };
        self.open_file(path.to_string_lossy().into_owned(), false, window, cx);
    }

    /// The file path of the active editor tab, if the active tab is an editor
    /// with a saved file — feeds the breadcrumb's "file mode" + the
    /// `cursorPosition` bar item.
    pub fn active_file_path(&self, cx: &App) -> Option<String> {
        let active = self.tabs.read(cx).active()?.clone();
        if active.kind != PaneKind::Editor {
            return None;
        }
        self.editors
            .get(&self.editor_slot_for_tab(active.id))?
            .read(cx)
            .path()
            .map(|p| p.to_string_lossy().into_owned())
    }

    /// The active Editor view, if the current tab is owned by Editor. This is
    /// the typed statusbar contribution seam; Workspace exposes the view while
    /// all status controls and behavior stay in the Editor owner.
    pub fn active_editor_view(&self, cx: &App) -> Option<Entity<EditorView>> {
        let active = self.tabs.read(cx).active()?;
        if active.kind != PaneKind::Editor {
            return None;
        }
        self.editors
            .get(&self.editor_slot_for_tab(active.id))
            .cloned()
    }

    /// Language state of the active editor, for the Editor-owned language page.
    pub fn active_editor_language_picker(
        &self,
        cx: &App,
    ) -> Option<labonair_editor::command_provider::EditorLanguagePicker> {
        let slot = self.active_editor_slot(cx)?;
        Some(self.editors.get(&slot)?.read(cx).language_picker())
    }

    /// Symbols from every editor tab in the active space, for the Editor-owned
    /// Go to Symbol palette. This is a live open-buffer projection; it does
    /// not scan closed files or build a second project index.
    pub fn editor_symbol_picker_rows(
        &self,
        cx: &App,
    ) -> Vec<labonair_editor::command_provider::EditorSymbolPickerRow> {
        let active_space = self.spaces.read(cx).active_id();
        let editors = self
            .tabs
            .read(cx)
            .tabs_in_space(active_space)
            .into_iter()
            .filter(|tab| tab.kind == PaneKind::Editor)
            .map(|tab| (tab.id, tab.shared_id, tab.label()))
            .collect::<Vec<_>>();

        let mut rows = Vec::new();
        for (tab_id, shared_id, file_label) in editors {
            let Some(editor) = self.editors.get(&self.editor_slot_for_tab(tab_id)) else {
                continue;
            };
            rows.extend(
                editor
                    .read(cx)
                    .document_symbols()
                    .into_iter()
                    .map(
                        |symbol| labonair_editor::command_provider::EditorSymbolPickerRow {
                            tab_id,
                            target: labonair_commands_core::CommandTarget {
                                tab: Some(crate::command_exec::tab_public(shared_id)),
                                ..labonair_commands_core::CommandTarget::default()
                            },
                            file_label: file_label.clone(),
                            symbol,
                        },
                    ),
            );
        }
        rows
    }

    /// Current diagnostics from each editor tab in the active space, for the
    /// Editor-owned diagnostics palette page.
    pub fn editor_diagnostic_picker_rows(
        &self,
        cx: &App,
    ) -> Vec<labonair_editor::command_provider::EditorDiagnosticPickerRow> {
        let active_space = self.spaces.read(cx).active_id();
        let editors = self
            .tabs
            .read(cx)
            .tabs_in_space(active_space)
            .into_iter()
            .filter(|tab| tab.kind == PaneKind::Editor)
            .map(|tab| (tab.id, tab.shared_id, tab.label()))
            .collect::<Vec<_>>();

        let mut rows = Vec::new();
        for (tab_id, shared_id, file_label) in editors {
            let Some(editor) = self.editors.get(&self.editor_slot_for_tab(tab_id)) else {
                continue;
            };
            rows.extend(editor.read(cx).diagnostics().into_iter().map(|diagnostic| {
                labonair_editor::command_provider::EditorDiagnosticPickerRow {
                    tab_id,
                    target: labonair_commands_core::CommandTarget {
                        tab: Some(crate::command_exec::tab_public(shared_id)),
                        ..labonair_commands_core::CommandTarget::default()
                    },
                    file_label: file_label.clone(),
                    diagnostic,
                }
            }));
        }
        rows
    }

    /// `{hostId, sshId}` of the SSH connection backing the active pane, when
    /// it's remote — lets remote capability adapters reuse that connection.
    pub fn active_remote_target(&self, cx: &App) -> Option<(String, String)> {
        let (_, pane) = self.active_pane(cx)?;
        let ssh = self.panes.ssh(pane)?;
        Some((ssh.host_id.clone(), ssh.ssh_id.clone()))
    }

    /// Which surface the `Cmd+F` search overlay targets for the
    /// active tab.
    pub(crate) fn active_search_target(&self, cx: &App) -> SearchTarget {
        if self.active_editor_slot(cx).is_some() {
            SearchTarget::Editor
        } else if self.active_pane_view(cx).is_some() {
            SearchTarget::Terminal
        } else {
            SearchTarget::Unavailable
        }
    }

    /// One-line pre-fill for the search overlay (editor selection only).
    pub(crate) fn search_seed(&self, cx: &App) -> Option<String> {
        let id = self.tabs.read(cx).active_id();
        self.editors
            .get(&self.editor_slot_for_tab(id))
            .and_then(|e| e.read(cx).search_seed())
    }

    /// Original active-buffer selection captured when the search overlay opens.
    pub(crate) fn search_selection_range(&self, cx: &App) -> Option<TextRange> {
        let id = self.tabs.read(cx).active_id();
        self.editors
            .get(&self.editor_slot_for_tab(id))
            .and_then(|editor| editor.read(cx).search_selection_range())
    }

    /// Active range for the Editor-owned buffer-search selection toggle.
    pub(crate) fn search_selection_scope(&self, cx: &App) -> Option<TextRange> {
        let id = self.tabs.read(cx).active_id();
        self.editors
            .get(&self.editor_slot_for_tab(id))
            .and_then(|editor| editor.read(cx).search_selection_scope())
    }

    /// Current `(match_index, total)` for the active Editor buffer query.
    pub(crate) fn buffer_search_count(&self, cx: &App) -> Option<(usize, usize)> {
        let id = self.tabs.read(cx).active_id();
        self.editors
            .get(&self.editor_slot_for_tab(id))
            .map(|editor| editor.read(cx).search_count())
    }

    /// Toggle the Editor-owned buffer-search selection scope.
    pub(crate) fn toggle_search_selection_scope(&mut self, cx: &mut Context<Self>) -> bool {
        let id = self.tabs.read(cx).active_id();
        let Some(editor) = self.editors.get(&self.editor_slot_for_tab(id)).cloned() else {
            return false;
        };
        editor.update(cx, |editor, cx| editor.toggle_search_selection_scope(cx))
    }

    /// Start / update the search against whichever surface the active tab owns.
    /// Returns `(current_1_based, total)`; `None` when the tab is not searchable.
    pub(crate) fn search_set(
        &mut self,
        query: SearchQuery,
        cx: &mut Context<Self>,
    ) -> Option<Result<(usize, usize), SearchError>> {
        self.project_search.cancel();
        let id = self.tabs.read(cx).active_id();
        if let Some(e) = self.editors.get(&self.editor_slot_for_tab(id)).cloned() {
            return Some(e.update(cx, |e, cx| e.search_set(query, cx)));
        }
        let view = self.active_pane_view(cx)?;
        Some(Ok(view.update(cx, |v, cx| {
            v.search_set(&query.text, query.case_sensitive_for_matching(), cx)
        })))
    }

    /// Saved editor file paths in the active space for the open-files search
    /// filter. Unsaved buffers have no filesystem path to pass to the provider.
    fn open_editor_paths_in_active_space(&self, cx: &App) -> Vec<std::path::PathBuf> {
        let active_space = self.spaces.read(cx).active_id();
        self.tabs
            .read(cx)
            .tabs_in_space(active_space)
            .into_iter()
            .filter(|tab| tab.kind == PaneKind::Editor)
            .filter_map(|tab| self.editors.get(&self.editor_slot_for_tab(tab.id)))
            .filter_map(|editor| editor.read(cx).path())
            .collect()
    }

    /// Search the project for the active editor.
    pub(crate) fn project_search_set(
        &mut self,
        query: ProjectSearchQuery,
        cx: &mut Context<Self>,
    ) -> Option<()> {
        let tab_id = self.tabs.read(cx).active_id();
        let slot = self.editor_slot_for_tab(tab_id);
        let editor = self.editors.get(&slot).cloned()?;
        let root = self.filesystem_root(cx).map(std::path::PathBuf::from);
        let open_files = if query.options.only_open_files {
            self.open_editor_paths_in_active_space(cx)
        } else {
            Vec::new()
        };
        self.project_search
            .start(slot, editor, query, root, open_files, cx);
        Some(())
    }

    pub(crate) fn load_project_multibuffer(
        &mut self,
        hits: Vec<ProjectSearchHit>,
        callback: impl FnOnce(Result<MultiBuffer, String>, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) {
        let root = self.filesystem_root(cx).map(std::path::PathBuf::from);
        self.project_search
            .load_multibuffer(root, hits, callback, cx);
    }

    pub(crate) fn save_project_multibuffer(
        &self,
        requests: Vec<MultiBufferSaveRequest>,
        callback: impl FnOnce(Result<MultiBufferSaveOutcome, String>, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) {
        let root = self.filesystem_root(cx).map(std::path::PathBuf::from);
        self.project_search
            .save_multibuffer(root, requests, callback, cx);
    }

    pub(crate) fn project_search_snapshot(&self, cx: &App) -> Option<ProjectSearchSnapshot> {
        self.project_search.snapshot(cx)
    }

    pub(crate) fn project_search_move(
        &mut self,
        delta: isize,
        cx: &mut Context<Self>,
    ) -> Option<ProjectSearchHit> {
        let hit = self.project_search.move_selection(delta, cx);
        if hit.is_some() {
            cx.notify();
        }
        hit
    }

    /// Open a selected project result through the canonical file route and
    /// move the Editor caret to its reported line/column.
    pub(crate) fn open_project_search_hit(
        &mut self,
        hit: ProjectSearchHit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self.filesystem_root(cx).map(std::path::PathBuf::from) else {
            labonair_notifications::notify_err::<()>(
                "Open search result",
                Err("No filesystem root is available for this workspace.".to_string()),
                cx,
            );
            return;
        };
        let path = match root_safe_path(&root, std::path::Path::new(&hit.path)) {
            Ok(path) => path,
            Err(error) => {
                labonair_notifications::notify_err::<()>("Open search result", Err(error), cx);
                return;
            }
        };
        self.open_file(path.to_string_lossy().into_owned(), false, window, cx);
        let id = self.tabs.read(cx).active_id();
        if let Some(editor) = self.editors.get(&self.editor_slot_for_tab(id)).cloned() {
            editor.update(cx, |editor, cx| {
                editor.goto_position(
                    Position::new(hit.line.saturating_sub(1) as usize, hit.start_column),
                    cx,
                )
            });
        }
    }

    /// Step to the next / previous match. Returns `(current, total)`.
    pub(crate) fn search_step(
        &mut self,
        forward: bool,
        cx: &mut Context<Self>,
    ) -> Option<Result<(usize, usize), SearchError>> {
        let id = self.tabs.read(cx).active_id();
        if let Some(e) = self.editors.get(&self.editor_slot_for_tab(id)).cloned() {
            return Some(e.update(cx, |e, cx| e.search_step(forward, cx)));
        }
        let view = self.active_pane_view(cx)?;
        Some(Ok(view.update(cx, |v, cx| v.search_step(forward, cx))))
    }

    /// Forward Editor-owned replacement actions without exposing the document
    /// or its mutable structures to Workspace.
    pub(crate) fn search_replace_one(
        &mut self,
        replacement: &str,
        cx: &mut Context<Self>,
    ) -> Option<Result<bool, SearchError>> {
        let id = self.tabs.read(cx).active_id();
        let editor = self.editors.get(&self.editor_slot_for_tab(id)).cloned()?;
        Some(editor.update(cx, |editor, cx| editor.search_replace_one(replacement, cx)))
    }

    pub(crate) fn search_replace_all(
        &mut self,
        replacement: &str,
        cx: &mut Context<Self>,
    ) -> Option<Result<usize, SearchError>> {
        let id = self.tabs.read(cx).active_id();
        let editor = self.editors.get(&self.editor_slot_for_tab(id)).cloned()?;
        Some(editor.update(cx, |editor, cx| editor.search_replace_all(replacement, cx)))
    }

    /// Replace matches from the active project search in matching open editor
    /// buffers. Each buffer change is one Editor-owned undoable transaction;
    /// closed files remain untouched until the project result view can review
    /// and save cross-file changes safely.
    pub(crate) fn search_can_replace(&self, cx: &App) -> bool {
        let id = self.tabs.read(cx).active_id();
        self.editors
            .get(&self.editor_slot_for_tab(id))
            .is_some_and(|editor| editor.read(cx).search_can_replace())
    }

    /// Clear search state on the active surface and pinned project-search owner.
    pub(crate) fn search_end(&mut self, cx: &mut Context<Self>) {
        let active_id = self.tabs.read(cx).active_id();
        let active = self
            .editors
            .get(&self.editor_slot_for_tab(active_id))
            .cloned();
        let owner = self.project_search.end();
        if let Some(editor) = &owner {
            editor.update(cx, |e, cx| e.search_close(cx));
        }
        if let Some(editor) = active.filter(|active| Some(active) != owner.as_ref()) {
            editor.update(cx, |e, cx| e.search_close(cx));
        }
        if let Some(view) = self.active_pane_view(cx) {
            view.update(cx, |v, cx| v.search_end(cx));
        }
    }

    /// Focus the active pane (called by the app shell after closing an overlay).
    pub fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_active(window, cx);
    }

    // Thin `pub` wrappers so the native menu and keyboard shortcuts drive the
    // exact same code path.

    /// Open a new local terminal tab.
    pub(crate) fn new_terminal_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_terminal_tab(window, cx);
    }

    /// Open a new local terminal tab rooted at `cwd` — the Explorer's
    /// "Open in Terminal" context action.
    pub fn new_terminal_tab_in(
        &mut self,
        cwd: Option<String>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_publish_tab(cx) {
            return;
        }
        let Some(session) = self.spawn_session(cwd.clone(), None, cx) else {
            return;
        };
        self.publish_terminal_tab(session, cwd, cx);
    }

    /// Type `command` (without executing beyond the trailing newline the caller
    /// includes, if any) into the active terminal pane — snippet "inject" mode.
    /// No-op when the active pane is not a terminal.
    /// Local dev-server URL detected in the active terminal's output, if any
    /// (statusbar `previewUrl` item).
    pub(crate) fn active_preview_url(&self, cx: &App) -> Option<String> {
        self.preview_url_cache
            .clone()
            .unwrap_or_else(|| self.active_pane_view(cx)?.read(cx).preview_url())
    }

    pub fn inject_into_terminal(&self, pane_id: &str, text: &str, cx: &App) -> Result<(), String> {
        let (_, pane) = self
            .pane_with_public_id(pane_id, cx)
            .map_err(|error| error.message)?;
        let terminal = self
            .panes
            .terminal(pane)
            .ok_or_else(|| "the target pane is not a terminal".to_string())?;
        terminal
            .view
            .read(cx)
            .handle()
            .write(text.as_bytes())
            .map_err(|error| error.to_string())
    }

    /// Execute `command` in the active terminal (appends a newline). If no
    /// terminal is focused, opens a new local tab in the active cwd and runs it
    /// there. Used by `cd_ssh_terminal` to change the active remote directory.
    pub(crate) fn run_in_active_terminal(
        &mut self,
        command: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cmd = command.trim_end().to_string();
        if cmd.is_empty() {
            return;
        }
        if let Some(view) = self.active_pane_view(cx) {
            let _ = view.read(cx).handle().write(format!("{cmd}\n").as_bytes());
            self.focus_active(window, cx);
        } else {
            let cwd = self.terminal_spawn_cwd(cx);
            self.run_snippet_local(cwd, cmd, window, cx);
        }
    }

    /// Explorer "Open terminal here" for a remote root: `cd` the active SSH
    /// terminal into `dir`. Only when that terminal belongs to `ssh_id`.
    pub fn cd_ssh_terminal(
        &mut self,
        ssh_id: &str,
        dir: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active_ssh_session_id(cx).as_deref() == Some(ssh_id) {
            let quoted = labonair_explorer_host::shell_quote(std::path::Path::new(dir));
            self.run_in_active_terminal(format!("cd {quoted}"), window, cx);
        }
    }

    /// Open a new local terminal tab in `cwd` and run `command` in it —
    /// snippet "terminal" mode, local target.
    pub fn run_snippet_local(
        &mut self,
        cwd: Option<String>,
        command: String,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        if !self.can_publish_tab(cx) {
            return None;
        }
        let session = self.spawn_session(cwd.clone(), None, cx)?;
        let _ = session
            .1
            .write(format!("{}\n", command.trim_end()).as_bytes());
        self.publish_terminal_tab(session, cwd, cx)
            .map(|tab| tab.to_string())
    }

    /// Open (or reuse a connection to) an SSH tab for `host_id` and run
    /// `command` in it once the session is established — snippet "terminal"
    /// mode, SSH target.
    pub fn run_snippet_ssh_terminal(
        &mut self,
        host_id: String,
        command: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        if let Some(ssh_id) = self.connect_host(host_id, window, cx) {
            self.ssh_connect
                .update(cx, |c, _| c.run_when_connected(&ssh_id, command));
            Some(ssh_id)
        } else {
            None
        }
    }

    /// The `ssh_id` of a live SSH session for `host_id`, if one is open — used
    /// by snippet "silent" mode against SSH targets.
    pub fn ssh_session_for_host(&self, host_id: &str) -> Option<String> {
        self.panes
            .ssh_links()
            .find(|t| t.host_id == host_id)
            .map(|t| t.ssh_id.clone())
    }

    /// Open a file from the Explorer in the code editor. `peek` opens it as a
    /// reusable preview tab (single click); a non-peek call (double click, or a
    /// file already open) makes/keeps it permanent. Clicking a different file
    /// while a peek tab is open replaces that tab's content instead of piling
    /// up tabs — the VS Code / Labonair "peek" behaviour.
    pub fn open_file(
        &mut self,
        path: String,
        peek: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pathbuf = std::path::PathBuf::from(&path);
        let title = pathbuf
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(path.as_str())
            .to_string();

        // Already open (permanent) → just activate it.
        let existing = self.editors.iter().find_map(|(tab_id, view)| {
            (view.read(cx).path().as_deref() == Some(pathbuf.as_path())).then_some(*tab_id)
        });
        if let Some(slot) = existing {
            let pane = self
                .layouts
                .values()
                .flat_map(|l| l.leaves())
                .find(|p| self.editor_slot_of_pane(*p) == Some(slot))
                .unwrap_or(slot);
            if let Some(tab_id) = self.tab_of_pane(pane).or(Some(slot)) {
                self.tabs.update(cx, |s, cx| {
                    if !peek {
                        s.set_peek(tab_id, false, cx);
                    }
                });
            }
            self.activate_pane(pane, window, cx);
            return;
        }

        // Taken before the new tab becomes active, while the context it was
        // opened from is still the focused one.
        let anchor = self.anchor_dir(Some(&path), cx);

        // Reuse an existing peek tab if present.
        let peek_tab = self
            .tabs
            .read(cx)
            .tabs_by_kind(PaneKind::Editor)
            .iter()
            .find(|t| t.peek)
            .map(|t| t.id);

        let tab_id = if let Some(tab_id) = peek_tab {
            self.tabs.update(cx, |s, cx| {
                s.set_path(tab_id, Some(path.clone()), cx);
                s.set_custom_title(tab_id, Some(title.clone()), cx);
                s.set_peek(tab_id, peek, cx);
                s.set_active(tab_id, cx);
            });
            tab_id
        } else {
            let tab_id = self.tabs.update(cx, |s, cx| {
                let id = s.open(
                    PaneKind::Editor,
                    TabData {
                        path: Some(path.clone()),
                        ..TabData::default()
                    },
                    cx,
                );
                s.set_custom_title(id, Some(title.clone()), cx);
                s.set_peek(id, peek, cx);
                id
            });
            let view = self.new_editor_view(tab_id, cx);
            self.watch_editor(tab_id, &view, cx);
            self.editors.insert(tab_id, view);
            tab_id
        };
        self.set_pane_anchor(tab_id, anchor);

        let view = self.editors.get(&self.editor_slot_for_tab(tab_id)).cloned();
        if let Some(view) = view {
            view.update(cx, |e, cx| e.open_path(pathbuf, cx));
        }
        self.focus_active(window, cx);
    }

    fn open_document_link(&mut self, uri: String, window: &mut Window, cx: &mut Context<Self>) {
        if uri.starts_with("file://") {
            let path = match decode_local_file_uri(&uri) {
                Ok(path) => path,
                Err(error) => {
                    labonair_notifications::notify_err::<()>("Open document link", Err(error), cx);
                    return;
                }
            };
            let path = if let Some(root) = self.filesystem_root(cx).map(std::path::PathBuf::from) {
                match root_safe_path(&root, &path) {
                    Ok(path) => path,
                    Err(error) => {
                        labonair_notifications::notify_err::<()>(
                            "Open document link",
                            Err(error),
                            cx,
                        );
                        return;
                    }
                }
            } else {
                match std::fs::canonicalize(&path) {
                    Ok(path) => path,
                    Err(error) => {
                        labonair_notifications::notify_err::<()>(
                            "Open document link",
                            Err(format!("cannot resolve file link: {error}")),
                            cx,
                        );
                        return;
                    }
                }
            };
            if !path.is_file() {
                labonair_notifications::notify_err::<()>(
                    "Open document link",
                    Err("The linked path is not a file.".to_string()),
                    cx,
                );
                return;
            }
            self.open_file(path.to_string_lossy().into_owned(), false, window, cx);
        } else if is_supported_external_document_link(&uri) {
            cx.open_url(&uri);
        } else {
            labonair_notifications::notify_err::<()>(
                "Open document link",
                Err("The linked URI scheme is not supported.".to_string()),
                cx,
            );
        }
    }

    fn open_call_hierarchy_location(
        &mut self,
        uri: String,
        position: labonair_editor::LspPosition,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let path = match decode_local_file_uri(&uri) {
            Ok(path) => path,
            Err(error) => {
                labonair_notifications::notify_err::<()>(
                    "Call hierarchy navigation",
                    Err(error),
                    cx,
                );
                return;
            }
        };
        let path = if let Some(root) = self.filesystem_root(cx).map(std::path::PathBuf::from) {
            match root_safe_path(&root, &path) {
                Ok(path) => path,
                Err(error) => {
                    labonair_notifications::notify_err::<()>("Language navigation", Err(error), cx);
                    return;
                }
            }
        } else {
            path
        };
        let path_string = path.to_string_lossy().into_owned();
        self.open_file(path_string, false, window, cx);
        if let Some(editor) = self
            .editors
            .iter()
            .find(|(_, editor)| editor.read(cx).path().as_deref() == Some(path.as_path()))
            .map(|(_, editor)| editor.clone())
        {
            editor.update(cx, |editor, cx| editor.goto_lsp_position(position, cx));
        }
    }

    /// Open one Finder result only after re-validating it against the current
    /// explicit workspace root. Finder results may outlive a root transition
    /// or a file deletion, so the adapter never trusts stale UI metadata.
    pub(crate) fn open_file_finder_candidate(
        &mut self,
        candidate: FileFinderCandidate,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let root = self
            .filesystem_root(cx)
            .map(std::path::PathBuf::from)
            .ok_or_else(|| "No filesystem root is available for this workspace.".to_string())?;
        let path = root_safe_path(&root, &candidate.path)?;
        if !path.is_file() {
            return Err(format!(
                "File finder result is not a file: {}",
                path.display()
            ));
        }
        self.open_file(path.to_string_lossy().into_owned(), false, window, cx);
        Ok(())
    }

    /// `Cmd-E` / File ▸ New Editor Tab — an empty, pathless editor.
    pub(crate) fn new_editor_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) -> u64 {
        let tab_id = self
            .tabs
            .update(cx, |s, cx| s.open(PaneKind::Editor, TabData::default(), cx));
        let view = self.new_editor_view(tab_id, cx);
        self.watch_editor(tab_id, &view, cx);
        self.editors.insert(tab_id, view);
        self.focus_active(window, cx);
        tab_id
    }

    /// Open `target` in the Editor in Preview mode when its type has a preview.
    /// URLs open in the system browser.
    pub fn open_preview(&mut self, target: String, window: &mut Window, cx: &mut Context<Self>) {
        if target.contains("://") {
            cx.open_url(&target);
            return;
        }
        {
            self.open_file(target.clone(), false, window, cx);
            let path = std::path::PathBuf::from(&target);
            if let Some(editor) = self
                .editors
                .values()
                .find(|e| e.read(cx).path().as_deref() == Some(path.as_path()))
                .cloned()
            {
                editor.update(cx, |e, cx| {
                    if e.preview_kind().is_some() {
                        e.set_view_mode(labonair_editor_ui::ViewMode::Preview, cx);
                    }
                });
            }
        }
    }

    /// Resolve the canonical command id to the Editor view bound to `pane_id`.
    /// Command meaning and execution remain in `EditorView`/`labonair-editor`.
    pub(crate) fn dispatch_editor_command(
        &mut self,
        id: CommandId,
        pane_id: &str,
        cx: &mut Context<Self>,
    ) -> Result<EditorCommandDispatchResult, CommandError> {
        let (_, pane) = self.pane_with_public_id(pane_id, cx)?;
        let Some((editor, group)) = self.editor_binding(pane, cx) else {
            return Ok(EditorCommandDispatchResult::NoActiveEditor);
        };
        if editor.update(cx, |editor, cx| {
            editor.dispatch_registered_command_in_group(id, group, cx)
        }) {
            Ok(EditorCommandDispatchResult::Forwarded)
        } else {
            Ok(EditorCommandDispatchResult::Unsupported(id))
        }
    }

    pub(crate) fn dispatch_editor_invocation(
        &mut self,
        invocation: labonair_editor::command_provider::EditorCommandInvocation,
        pane_id: &str,
        cx: &mut Context<Self>,
    ) -> Result<EditorCommandDispatchResult, CommandError> {
        let (_, pane) = self.pane_with_public_id(pane_id, cx)?;
        let Some((editor, group)) = self.editor_binding(pane, cx) else {
            return Ok(EditorCommandDispatchResult::NoActiveEditor);
        };
        editor
            .update(cx, |editor, cx| {
                editor.dispatch_command_invocation_in_group(invocation, group, cx)
            })
            .map(|position| {
                position.map_or(
                    EditorCommandDispatchResult::Forwarded,
                    EditorCommandDispatchResult::Position,
                )
            })
    }

    fn new_editor_view(&mut self, tab_id: u64, cx: &mut Context<Self>) -> Entity<EditorView> {
        let theme = self.theme.clone();
        let bridge = self.editor_git_bridge.clone();
        let language_services = self.editor_language_services.clone();
        let space_id = self
            .tabs
            .read(cx)
            .get(tab_id)
            .map(|tab| tab.space_id)
            .unwrap_or_else(|| self.spaces.read(cx).active_id());
        let diagnostics = self.editor_diagnostics.entry(space_id).or_default().clone();
        let workspace = cx.entity();
        let language_servers = self.language_servers.clone();
        language_servers.set_open_projects(self.project_folders(cx));
        cx.new(|cx| {
            let mut view =
                EditorView::new_with_project_diagnostics(theme, language_services, diagnostics, cx);
            view.set_language_servers(language_servers);
            view.set_git_bridge(bridge.clone(), bridge.clone());
            let call_hierarchy_workspace = workspace.clone();
            view.set_call_hierarchy_navigator(move |uri, position, window, app| {
                call_hierarchy_workspace.update(app, |this, cx| {
                    this.open_call_hierarchy_location(uri, position, window, cx);
                });
            });
            let document_link_workspace = workspace.clone();
            view.set_document_link_navigator(move |uri, window, app| {
                document_link_workspace.update(app, |this, cx| {
                    this.open_document_link(uri, window, cx);
                });
            });
            view
        })
    }

    /// Drain editor review intents and resolve them through the one canonical
    /// Project Diff item. Git state discovery runs on the injected service's
    /// async boundary; no Git I/O occurs while rendering.
    fn drain_editor_git_actions(&mut self, cx: &mut Context<Self>) {
        for queued in self.editor_git_bridge.take_review_actions() {
            let action = queued.action;
            let target = match &action {
                labonair_editor::GitHunkAction::OpenProjectDiff { target }
                | labonair_editor::GitHunkAction::ShowChange { target } => target.clone(),
                _ => continue,
            };
            let context = queued.context;
            let Some(root) =
                crate::editor_git_bridge::root_or_file_dir(context.root.clone(), &target.path)
            else {
                labonair_notifications::notify_err::<()>(
                    "Open Project Diff",
                    Err("Git actions require an explicit repository workspace.".to_string()),
                    cx,
                );
                continue;
            };
            let git = self.git.clone();
            let session = context.session_id.clone();
            let relative_target = target.path.clone();
            let task = self.tokio.spawn(async move {
                working_tree_diff_request(
                    git,
                    root,
                    session,
                    labonair_panel::DiffSource::WorkingTree,
                    Some(relative_target),
                )
                .await
            });
            cx.spawn(async move |this, cx| {
                let result = match task.await {
                    Ok(result) => result.map_err(|error| error.message),
                    Err(error) => Err(error.to_string()),
                };
                let _ = this.update(cx, |this, cx| {
                    if this.editor_git_bridge.context() != context {
                        return;
                    }
                    match result {
                        Ok(request) => this.open_project_diff(request, None, cx),
                        Err(error) => {
                            labonair_notifications::notify_err::<()>(
                                "Open Project Diff",
                                Err(error),
                                cx,
                            );
                        }
                    }
                });
            })
            .detach();
        }
    }

    fn watch_editor(&self, tab_id: u64, view: &Entity<EditorView>, cx: &mut Context<Self>) {
        let tabs = self.tabs.clone();
        cx.observe(view, move |_this, editor, cx| {
            let editor = editor.read(cx);
            let path = editor
                .path()
                .map(|path| path.to_string_lossy().into_owned());
            let status = path.as_deref().and_then(|path| {
                editor_tab_git_status(editor.git_gutter_snapshot(), editor.editor_revision(), path)
            });
            let diagnostic_status = path
                .as_ref()
                .and_then(|_| editor_tab_diagnostic_status(&editor.diagnostics()));
            tabs.update(cx, |tabs, cx| {
                tabs.set_git_status(tab_id, status, cx);
                tabs.set_diagnostic_status(tab_id, diagnostic_status, cx);
            });
            cx.notify();
        })
        .detach();

        cx.subscribe(view, move |this, view, ev: &EditorEvent, cx| {
            if matches!(ev, EditorEvent::CloseRequested) {
                let tab = this
                    .pane_candidates(cx)
                    .into_iter()
                    .find(|candidate| this.editor_slot_of_pane(candidate.pane) == Some(tab_id))
                    .map(|candidate| candidate.tab_key)
                    .unwrap_or(tab_id);
                if let Some(shared_id) = this.tabs.read(cx).get(tab).map(|tab| tab.shared_id) {
                    labonair_commands::dispatch_user_to(
                        cx,
                        crate::command_ids::TAB_CLOSE,
                        serde_json::Value::Null,
                        CommandTarget {
                            tab: Some(crate::command_exec::tab_public(shared_id)),
                            ..CommandTarget::default()
                        },
                    );
                }
                return;
            }
            match ev {
                EditorEvent::GroupFocused(group) => {
                    this.on_editor_group_focused(tab_id, *group, cx);
                }
                EditorEvent::ProjectDiagnosticsChanged => cx.notify(),
                EditorEvent::ProjectDiagnosticsRefreshRequested => {
                    let source_space = this.tabs.read(cx).get(tab_id).map(|tab| tab.space_id);
                    let editors = this
                        .editors
                        .iter()
                        .filter_map(|(editor_tab_id, editor)| {
                            let editor_space = this
                                .tabs
                                .read(cx)
                                .get(*editor_tab_id)
                                .map(|tab| tab.space_id);
                            (source_space.is_some() && source_space == editor_space)
                                .then(|| editor.clone())
                        })
                        .collect::<Vec<_>>();
                    for editor in editors {
                        let _ =
                            editor.update(cx, |editor, cx| editor.refresh_project_diagnostics(cx));
                    }
                }
                _ => {}
            }
            let dirty = view.read(cx).is_dirty();
            let is_remote_edit = this.remote_edits.read(cx).contains(tab_id);
            this.tabs.update(cx, |s, cx| {
                if matches!(ev, EditorEvent::Edited) {
                    s.set_peek(tab_id, false, cx);
                }
                if !is_remote_edit {
                    if let Some(title) = view
                        .read(cx)
                        .path()
                        .and_then(|p| p.file_name().and_then(|n| n.to_str()).map(str::to_string))
                    {
                        s.set_custom_title(tab_id, Some(title), cx);
                    }
                }
            });

            let wrote = matches!(ev, EditorEvent::Saved);
            this.remote_edits.update(cx, |edits, cx| {
                edits.editor_changed(tab_id, dirty, wrote, cx)
            });
            this.refresh_unsaved_markers(tab_id, cx);
            cx.notify();
        })
        .detach();
    }

    /// Whether the document of `slot` holds changes that closing would lose: an
    /// unsaved buffer, or a remote copy the server has not accepted.
    pub(crate) fn editor_unsaved(&self, slot: u64, cx: &App) -> bool {
        self.editors
            .get(&slot)
            .is_some_and(|editor| editor.read(cx).is_dirty())
            || self.remote_edits.read(cx).awaits_server(slot)
    }

    fn refresh_unsaved_markers(&mut self, slot: u64, cx: &mut Context<Self>) {
        let showing: Vec<u64> = self
            .layouts
            .iter()
            .filter(|(_, l)| {
                l.leaves()
                    .iter()
                    .any(|p| self.editor_slot_of_pane(*p) == Some(slot))
            })
            .map(|(tab, _)| *tab)
            .collect();
        for tab in showing {
            self.sync_tab_dirty(tab, cx);
        }
        let unsaved = self.editor_unsaved(slot, cx);
        self.tabs
            .update(cx, |tabs, cx| tabs.set_dirty(slot, unsaved, cx));
    }

    /// Evenly redistribute every divider in `tab`'s pane tree.
    pub(crate) fn reset_pane_sizes_of(&mut self, tab: u64, cx: &mut Context<Self>) -> bool {
        let changed = self
            .layouts
            .get_mut(&tab)
            .is_some_and(WorkspaceLayout::reset_sizes);
        if changed {
            cx.notify();
        }
        changed
    }

    /// `Close Tab`: close the focused pane if the tab is split, else the tab.
    pub(crate) fn close_active(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_active_pane_or_tab(window, cx);
    }

    /// Cycle to the next (`forward`) or previous tab.
    pub(crate) fn cycle(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.cycle_tab(forward, window, cx);
    }

    fn active_editor_history_state(&self, cx: &App) -> Option<(bool, bool)> {
        let tab = self.tabs.read(cx).active()?;
        if tab.kind != PaneKind::Editor {
            return None;
        }
        Some(
            self.editors
                .get(&self.editor_slot_for_tab(tab.id))
                .map_or((false, false), |editor| {
                    let editor = editor.read(cx);
                    (
                        editor.can_navigate_history_back(),
                        editor.can_navigate_history_forward(),
                    )
                }),
        )
    }

    /// Whether the active tab holds two or more panes.
    pub fn active_has_split(&self, cx: &App) -> bool {
        self.active_layout(cx).map(|l| l.len() > 1).unwrap_or(false)
    }

    /// Whether the focused pane can be split (gates the split menu items).
    pub fn active_can_split(&self, cx: &App) -> bool {
        self.active_pane(cx)
            .is_some_and(|(_, pane)| self.pane_can_split(pane, cx))
    }

    fn theme_colors(&self, cx: &App) -> TerminalColors {
        TerminalColors::from_theme(self.theme.read(cx).theme())
    }

    fn alloc_pane(&mut self) -> PaneId {
        crate::pane::next_id()
    }

    /// Spawn a local terminal session in `cwd` and return its id + handle +
    /// scrollback-file UUID. When `replay_scrollback_id` is `Some`, that id is
    /// reused (session restore) and its persisted scrollback — if any — is fed
    /// into the emulator before the shell starts; otherwise a fresh
    /// id is minted.
    fn spawn_session(
        &self,
        cwd: Option<String>,
        replay_scrollback_id: Option<&str>,
        cx: &mut App,
    ) -> Option<(SessionId, SessionHandle, String)> {
        self.spawn_session_with(cwd, replay_scrollback_id, None, None, cx)
    }

    /// [`Self::spawn_session`] that also types `startup_command` into the new
    /// shell (session-restore resume).
    pub(crate) fn spawn_session_with(
        &self,
        cwd: Option<String>,
        replay_scrollback_id: Option<&str>,
        startup_command: Option<String>,
        argv: Option<&[String]>,
        cx: &mut App,
    ) -> Option<(SessionId, SessionHandle, String)> {
        let ts = terminal_settings(cx);
        let shell = (!ts.shell().trim().is_empty()).then(|| ts.shell().to_string());
        let cursor_shape = Some(match ts.cursor_style() {
            PrefCursorStyle::Block => labonair_terminal::CursorShape::Block,
            PrefCursorStyle::Underline => labonair_terminal::CursorShape::Underline,
            PrefCursorStyle::Bar => labonair_terminal::CursorShape::Beam,
        });
        let scrollback_id = replay_scrollback_id
            .map(str::to_string)
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        let replay_scrollback = replay_scrollback_id.and_then(|id| {
            labonair_terminal::scrollback::load(
                &WorkspaceDirs::data(cx),
                id,
                Some(ts.scrollback_max_bytes()),
            )
        });
        let options = SessionOptions {
            working_directory: cwd,
            shell,
            args: ts.shell_args(),
            env: local_terminal_environment(ts.environment_variables()),
            scrollback: Some(ts.scrollback().max(1) as usize),
            replay_scrollback,
            cursor_shape,
            cursor_blink: Some(ts.cursor_blink()),
            cursor_force_style: ts.cursor_force_style(),
            word_separators: Some(ts.word_separator().to_string()),
            startup_command,
            ..SessionOptions::default()
        };
        let mut options = options;
        if let Some(argv) = argv {
            // `env` executes the vector as is; naming it as the program also
            // keeps shell integration from appending shell flags.
            options.shell = Some("/usr/bin/env".to_string());
            options.args = argv.to_vec();
        }
        let session_id = match self.create_registry_session(&ts, &scrollback_id, options, cx) {
            Ok(id) => id,
            Err(err) => {
                tracing::error!(%err, "failed to spawn terminal session");
                return None;
            }
        };
        let handle = self.registry.handle(session_id)?;
        Some((session_id, handle, scrollback_id))
    }

    /// Create the registry session of a new pane in the host server, starting
    /// it when it is not running (ADR 0006, ADR 0007). The server is only asked
    /// on a worker thread; a failure ends the pane's session and is reported.
    fn create_registry_session(
        &self,
        ts: &TerminalSettings,
        scrollback_id: &str,
        options: SessionOptions,
        cx: &mut App,
    ) -> Result<SessionId, String> {
        let report = |err: String, cx: &mut App| {
            report_session_host_unavailable(
                "The terminal could not be started.",
                "terminal",
                err,
                cx,
            );
        };
        if self.session_server_down(cx) {
            let err = SERVER_STOPPED_REASON.to_string();
            report(err.clone(), cx);
            return Err(err);
        }
        let (host, outcome) =
            DaemonHost::deferred(&WorkspaceDirs::data(cx), ts.detached_scrollback_lines());
        let session = self.registry.create_with_host(
            &host.for_pane(scrollback_id),
            self.theme_colors(cx),
            TermDimensions::new(80, 24),
            options,
        );
        match &session {
            Err(err) => report(err.clone(), cx),
            Ok(_) => cx
                .spawn(async move |cx| {
                    if let Ok(Err(err)) = outcome.await {
                        cx.update(|cx| report(err, cx)).ok();
                    }
                })
                .detach(),
        }
        session
    }

    /// Attach the daemon session `host_session_id` (session restore, recovered
    /// sessions) instead of spawning a shell. `scrollback_id` keys the pane's
    /// persisted scrollback. The attach runs on a worker thread; the receiver
    /// yields its outcome.
    fn adopt_hosted_session(
        &self,
        host_session_id: u64,
        scrollback_id: String,
        cx: &mut App,
    ) -> Result<AdoptedSession, String> {
        let ts = terminal_settings(cx);
        let (host, attached) =
            DaemonHost::deferred(&WorkspaceDirs::data(cx), ts.detached_scrollback_lines());
        let host = host
            .for_pane(scrollback_id.clone())
            .adopting(host_session_id);
        let session_id = self.registry.create_with_host(
            &host,
            self.theme_colors(cx),
            TermDimensions::new(80, 24),
            adopted_session_options(terminal_emulator_config(cx), ts.detached_scrollback_lines()),
        )?;
        let handle = self
            .registry
            .handle(session_id)
            .ok_or_else(|| "session vanished".to_string())?;
        Ok(AdoptedSession {
            session_id,
            handle,
            scrollback_id,
            attached,
        })
    }

    pub(crate) fn new_terminal_view(
        &mut self,
        handle: SessionHandle,
        tab_id: u64,
        pane_id: PaneId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TerminalView> {
        let theme = self.theme.clone();
        let background = self.background.clone();
        let identity = self.automation_identity(pane_id, tab_id, cx);
        let automation_events = self.automation_events.clone();
        let view = cx.new(|cx| {
            TerminalView::new(
                handle,
                theme,
                background,
                automation_events,
                identity,
                window,
                cx,
            )
        });
        cx.observe(&view, |this, _, cx| this.save_session_lazily(cx))
            .detach();
        cx.subscribe_in(
            &view,
            window,
            |this, view, ev: &crate::views::terminal::HostedMenuAction, window, cx| {
                let pane = this
                    .panes
                    .terminals()
                    .find(|(_, e)| e.view == *view)
                    .map(|(p, _)| p);
                if let Some(pane) = pane {
                    this.run_hosted_action(pane, ev.0, window, cx);
                }
            },
        )
        .detach();
        cx.subscribe_in(
            &view,
            window,
            |this, view, ev: &crate::views::terminal::ProgramNotification, _, cx| {
                let pane = this
                    .panes
                    .terminals()
                    .find(|(_, e)| e.view == *view)
                    .map(|(p, _)| p);
                if let Some(pane) = pane {
                    this.publish_program_notification(pane, &ev.0, cx);
                }
            },
        )
        .detach();
        view
    }

    pub(crate) fn automation_identity(
        &mut self,
        pane_id: PaneId,
        tab_id: u64,
        cx: &Context<Self>,
    ) -> labonair_automation_core::EventIdentity {
        let (space, tab) = {
            let tabs = self.tabs.read(cx);
            let spaces = self.spaces.read(cx);
            let tab = tabs.get(tab_id);
            (
                tab.and_then(|tab| spaces.get(tab.space_id).map(|space| space.shared_id)),
                tab.map(|tab| tab.shared_id),
            )
        };
        let pane = self.public_pane_id(pane_id);
        labonair_automation_core::EventIdentity {
            space: space.map(|id| format!("space:{}", id.as_uuid())),
            tab: tab.map(|id| format!("tab:{}", id.as_uuid())),
            pane: Some(pane),
        }
    }

    /// Spawn a new local terminal session and add a workspace tab for it.
    fn open_terminal_tab(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_publish_tab(cx) {
            return;
        }
        let cwd = self.terminal_spawn_cwd(cx);
        self.start_terminal_tab(cwd, cx);
    }

    /// Start a local shell in `cwd` and add its tab through the server.
    /// `None` when the shell could not start; the tab appears with the push.
    pub(crate) fn start_terminal_tab(
        &mut self,
        cwd: Option<String>,
        cx: &mut Context<Self>,
    ) -> Option<labonair_workspace_storage::TabId> {
        let session = self.spawn_session(cwd.clone(), None, cx)?;
        self.publish_terminal_tab(session, cwd, cx)
    }

    /// `Cmd-W`: close the focused pane if the tab is split, otherwise close
    /// the whole tab.
    fn close_active_pane_or_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_has_split(cx) {
            self.close_focused_pane(window, cx);
            return;
        }
        let id = self.tabs.read(cx).active_id();
        self.request_close(id, window, cx);
    }

    pub(crate) fn reset_axis(&mut self, axis_id: PaneId, cx: &mut Context<Self>) {
        let tab_id = self.tabs.read(cx).active_id();
        if self.reset_axis_through_server(tab_id, axis_id, cx) {
            return;
        }
        if let Some(layout) = self.layouts.get_mut(&tab_id) {
            if layout.reset_axis(axis_id) {
                cx.notify();
            }
        }
    }

    // ── Lookups ─────────────────────────────────────────────────────────────

    fn active_layout<'a>(&'a self, cx: &App) -> Option<&'a WorkspaceLayout> {
        let (tab, _) = self.active_pane(cx)?;
        self.layouts.get(&tab)
    }

    /// The terminal view of the focused pane, when the focused pane is one.
    fn active_pane_view(&self, cx: &App) -> Option<Entity<TerminalView>> {
        let (_, pane) = self.active_pane(cx)?;
        self.panes.terminal(pane).map(|e| e.view.clone())
    }

    /// The active editor / terminal selection, tagged with its source label,
    /// for "Ask AI about Selection".
    pub(crate) fn active_selection(&self, cx: &App) -> Option<(&'static str, String)> {
        if let Some(editor) = self
            .active_editor_slot(cx)
            .and_then(|slot| self.editors.get(&slot))
        {
            return editor.read(cx).selected_text().map(|t| ("editor", t));
        }
        self.active_pane_view(cx)
            .and_then(|v| v.read(cx).selection_text())
            .map(|t| ("terminal", t))
    }

    fn select_tab(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self.rename_tab.is_some() {
            self.commit_tab_rename(cx);
        }
        self.tabs.update(cx, |s, cx| s.set_active(id, cx));
        self.focus_active(window, cx);
    }

    pub(crate) fn focus_active(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.active_pane(cx) {
            Some((_, pane)) => self.focus_pane(pane, window, cx),
            None => window.focus(&self.focus_handle),
        }
    }

    fn cycle_tab(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.tabs.update(cx, |s, cx| s.cycle(forward, cx));
        self.focus_active(window, cx);
    }

    pub(crate) fn close_requires_confirmation(&self, id: u64, cx: &App) -> bool {
        // Unsaved edits are per document: any editor document shown by this
        // tab that no pane outside the tab keeps alive asks first.
        let panes = self.tab_pane_ids(id);
        let dirty_document = self.tab_has_dirty_document(id, cx);
        dirty_document
            || (terminal_settings(cx).confirm_close_terminal_tab()
                && self.tab_has_running_shell(id, cx))
            || panes
                .iter()
                .any(|pane| self.pane_close_ends_foreground_job(*pane, cx))
    }

    /// An editor document shown by this tab that no pane outside it keeps alive
    /// has unsaved edits.
    pub(crate) fn tab_has_dirty_document(&self, id: u64, cx: &App) -> bool {
        self.tab_pane_ids(id).iter().any(|pane| {
            self.editor_slot_of_pane(*pane).is_some_and(|slot| {
                self.editor_unsaved(slot, cx)
                    && !self
                        .layouts
                        .iter()
                        .filter(|(tab, _)| **tab != id)
                        .flat_map(|(_, l)| l.leaves())
                        .any(|p| self.editor_slot_of_pane(p) == Some(slot))
            })
        })
    }

    /// Whether a live host session is open in this window.
    fn has_live_sessions(&self, cx: &App) -> bool {
        self.panes.terminals().map(|(_, e)| e).any(|entry| {
            matches!(
                entry.view.read(cx).handle().status(),
                labonair_terminal::SessionStatus::Running
            )
        })
    }

    /// Remote copies holding changes the server has not accepted, by file
    /// path on the server.
    pub(crate) fn unsent_remote_edits(&self, cx: &App) -> Vec<String> {
        let mut paths: Vec<String> = self
            .remote_edits
            .read(cx)
            .paths()
            .filter(|(slot, _)| self.editor_unsaved(*slot, cx))
            .map(|(_, path)| path.to_string())
            .collect();
        paths.sort();
        paths
    }

    /// Window close / quit hook: opens the quit confirmation and returns
    /// `true` (the quit is vetoed) when it would discard unsent remote edits,
    /// or when `confirmQuitWithActiveSessions` asks for one (only with a
    /// server tied to the app, ADR 0007); `false` means quit now.
    pub fn request_quit(
        &mut self,
        kind: QuitKind,
        confirm_setting: bool,
        tied_to_app: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let sessions_end = kind != QuitKind::StopAll
            && crate::session_lifecycle::quit_needs_confirmation(
                tied_to_app,
                self.has_live_sessions(cx),
                confirm_setting,
            );
        if !sessions_end && self.unsent_remote_edits(cx).is_empty() {
            return false;
        }
        self.pending_quit = Some(kind);
        window.focus(&self.focus_handle);
        cx.notify();
        true
    }

    fn cancel_quit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pending_quit = None;
        self.focus_active(window, cx);
        cx.notify();
    }

    fn confirm_quit(&mut self, cx: &mut Context<Self>) {
        if let Some(kind) = self.pending_quit.take() {
            cx.emit(WorkspaceEvent::QuitConfirmed(kind));
        }
        cx.notify();
    }

    /// Whether a workspace (terminal) tab has at least one local pane whose
    /// shell process is still alive — gates `confirmCloseTerminalTab`.
    fn tab_has_running_shell(&self, id: u64, cx: &App) -> bool {
        let Some(layout) = self.layouts.get(&id) else {
            return false;
        };
        layout.leaves().iter().any(|leaf| {
            self.panes.terminal(*leaf).is_some_and(|entry| {
                matches!(
                    entry.view.read(cx).handle().status(),
                    labonair_terminal::SessionStatus::Running
                )
            })
        })
    }

    /// Re-apply the live-tunable terminal settings (scrollback depth, cursor
    /// shape/blink, word separators) to every open terminal pane, and repaint
    /// them so a `terminalOpacity` / `terminalCursorBlinkInterval` change is
    /// visible immediately. Called from the shell's `SettingsStore` observer.
    pub fn reapply_terminal_settings(&mut self, cx: &mut Context<Self>) {
        let cfg = terminal_emulator_config(cx);
        let views: Vec<Entity<TerminalView>> = self
            .panes
            .terminals()
            .map(|(_, e)| e)
            .map(|e| e.view.clone())
            .collect();
        for view in views {
            let handle = view.read(cx).handle().clone();
            let _ = handle.with(|s| s.apply_runtime_config(cfg.clone()));
            view.update(cx, |_, cx| cx.notify());
        }
    }

    pub(crate) fn do_close(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let waited = self.forget_pending_close(crate::close_commands::CloseTarget::Tab(id));
        if let Some(tab) = self.tabs.read(cx).get(id) {
            if matches!(tab.kind, PaneKind::Editor | PaneKind::Terminal) {
                self.closed_tabs.push_back(ClosedTab {
                    kind: tab.kind,
                    data: tab.data.clone(),
                    custom_title: tab.custom_title.clone(),
                    pinned: tab.pinned,
                });
                while self.closed_tabs.len() > 20 {
                    self.closed_tabs.pop_front();
                }
            }
        }
        self.close_tab_now(id, window, cx);
        if waited {
            self.advance_pending_close(window, cx);
        }
    }

    fn close_tab_now(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        // A tab the server stores closes when the server's push says so; the
        // push also moves focus on (`apply_shared_space`).
        if let Some(shared) = self.server_tab_id(id, cx) {
            self.shared_sync.refocus = true;
            self.submit_tab_intent(crate::tab_intents::TabIntent::Close(shared), cx);
            return;
        }
        if let Some(removed) = self.tabs.update(cx, |s, cx| s.close(id, cx)) {
            self.retire_closed_tab(&removed, cx);
        }
        self.focus_active(window, cx);
    }

    /// Rename tab `id` (`None` clears the user title). A terminal tab's title
    /// is stored by the server, so the rename goes through it; other tabs
    /// derive their label locally.
    pub(crate) fn set_tab_title(&mut self, id: u64, title: Option<String>, cx: &mut Context<Self>) {
        let stored = self
            .tabs
            .read(cx)
            .get(id)
            .is_some_and(|tab| tab.kind == PaneKind::Terminal)
            .then(|| self.server_tab_id(id, cx))
            .flatten();
        match stored {
            Some(tab) => {
                self.submit_tab_intent(crate::tab_intents::TabIntent::Rename { tab, title }, cx)
            }
            None => {
                self.tabs
                    .update(cx, |s, cx| s.set_custom_title(id, title, cx));
                self.save_session_soon(cx);
            }
        }
    }

    /// Drop tab `dragged` at the slot of `target` (tab strip drag).
    pub(crate) fn move_tab(&mut self, dragged: u64, target: u64, cx: &mut Context<Self>) {
        match (
            self.server_tab_id(dragged, cx),
            self.server_tab_id(target, cx),
        ) {
            (Some(dragged), Some(target)) => {
                self.submit_tab_intent(crate::tab_intents::TabIntent::Move { dragged, target }, cx)
            }
            _ => self.tabs.update(cx, |s, cx| s.reorder(dragged, target, cx)),
        }
    }

    /// Pin or unpin tab `id`.
    pub(crate) fn set_tab_pinned(&mut self, id: u64, pinned: bool, cx: &mut Context<Self>) {
        match self.server_tab_id(id, cx) {
            Some(tab) => {
                self.submit_tab_intent(crate::tab_intents::TabIntent::Pin { tab, pinned }, cx)
            }
            None => self.tabs.update(cx, |s, cx| s.set_pinned(id, pinned, cx)),
        }
    }

    /// The `CommandContext` the active tab exposes, driving which
    /// context-scoped palette commands are offered.
    pub(crate) fn active_context(
        &self,
        cx: &App,
    ) -> Option<labonair_commands_core::CommandContext> {
        let (_, pane) = self.active_pane(cx)?;
        let kind = self.pane_kind(pane, cx);
        let is_ssh = self.panes.ssh(pane).is_some();
        command_context(kind, is_ssh)
    }

    pub(crate) fn ssh_store(&self, cx: &App) -> Entity<ConnectionStatusStore> {
        self.ssh_connect.read(cx).store()
    }

    pub(crate) fn handle_ssh_event(&mut self, ev: SshConnectionEvent, cx: &mut Context<Self>) {
        self.ssh_connect
            .update(cx, |c, cx| c.handle_event(ev.clone(), cx));
        match ev {
            SshConnectionEvent::SessionEstablished { session_id, .. } => {
                if let Some(host) = self.panes.ssh_by_id(&session_id).map(|t| t.host_id.clone()) {
                    self.set_host_status(&host, HostStatus::Connected, cx);
                    self.port_forwards
                        .update(cx, |f, cx| f.attach_host(&session_id, &host, cx));
                }
                let queued = self
                    .ssh_connect
                    .update(cx, |c, _| c.take_queued_input(&session_id));
                let handle = self
                    .panes
                    .ssh_by_id(&session_id)
                    .and_then(|t| self.panes.terminal(t.pane_id))
                    .and_then(|e| self.registry.handle(e.session_id));
                if let Some(handle) = handle {
                    for input in queued {
                        let _ = handle.write(input.as_bytes());
                    }
                }
            }
            SshConnectionEvent::ConnectionLost { session_id } => {
                if let Some(host) = self.panes.ssh_by_id(&session_id).map(|t| t.host_id.clone()) {
                    self.set_host_status(&host, HostStatus::Failed, cx);
                }
                self.port_forwards
                    .update(cx, |f, _| f.release_host(&session_id));
                if let Some(view) = self.sftp_view_of(&session_id) {
                    view.update(cx, |view, cx| view.connection_lost(cx));
                }
            }
            _ => {}
        }
        cx.notify();
    }

    fn on_ssh_connect_event(&mut self, event: &SshConnectEvent, cx: &mut Context<Self>) {
        match event {
            SshConnectEvent::Failed { host_id } => {
                self.set_host_status(host_id, HostStatus::Failed, cx)
            }
            SshConnectEvent::Close { ssh_id } => {
                let pane = self.panes.ssh_by_id(ssh_id).map(|t| t.pane_id).or_else(|| {
                    self.panes
                        .sftps()
                        .find(|(_, s)| s.session_id == *ssh_id)
                        .map(|(pane, _)| pane)
                });
                if let Some(pane) = pane {
                    let pane = self.public_pane_id(pane);
                    labonair_commands::dispatch_user_to(
                        cx,
                        crate::command_ids::PANE_CLOSE,
                        serde_json::Value::Null,
                        labonair_commands_core::CommandTarget {
                            pane: Some(pane),
                            ..labonair_commands_core::CommandTarget::default()
                        },
                    );
                }
            }
            SshConnectEvent::EditHost { host_id } => {
                labonair_commands::dispatch_user(
                    cx,
                    labonair_hosts::command_ids::HOST_EDIT,
                    serde_json::json!({"host": host_id}),
                );
            }
            SshConnectEvent::RetrySftp { ssh_id } => {
                if let Some(view) = self.sftp_view_of(ssh_id) {
                    view.update(cx, |v, cx| v.reconnect(cx));
                }
            }
            SshConnectEvent::RestartHostThenRetry { ssh_id, is_sftp } => {
                let retry_id = ssh_id.clone();
                let is_sftp = *is_sftp;
                let ssh_connect = self.ssh_connect.clone();
                let task = labonair_commands::dispatch(
                    cx,
                    labonair_terminal::command_ids::RESTART_BACKGROUND_HOST,
                    serde_json::Value::Null,
                    labonair_commands_core::Actor::User,
                    labonair_commands_core::CommandTarget::default(),
                );
                cx.spawn(async move |_, cx| match task.await {
                    Ok(_) => {
                        ssh_connect
                            .update(cx, |connect, cx| connect.retry(&retry_id, is_sftp, cx))
                            .ok();
                    }
                    Err(error)
                        if error.code == labonair_commands_core::CommandErrorCode::Cancelled => {}
                    Err(error) => {
                        let note = if labonair_terminal::SkewDirection::from_text(&error.message)
                            == Some(labonair_terminal::SkewDirection::AppOlder)
                        {
                            crate::host_sessions_notices::app_older(error.message)
                        } else {
                            crate::host_sessions_notices::host_restart_failed(error.message)
                        };
                        cx.update(|cx| {
                            labonair_notifications::notification_center(cx)
                                .update(cx, |center, cx| center.push(note, cx))
                        })
                        .ok();
                    }
                })
                .detach();
            }
        }
        cx.notify();
    }

    /// The port-forward controller.
    pub fn port_forwards(&self) -> Entity<PortForwards> {
        self.port_forwards.clone()
    }

    fn on_port_forwards_event(&mut self, event: &PortForwardsEvent, cx: &mut Context<Self>) {
        match event {
            PortForwardsEvent::Prompt(id) => cx.emit(WorkspaceEvent::OpenForwardPrompt(id.clone())),
        }
    }

    /// Canonical rows for every known host — feeds palette host choices.
    pub fn host_picker_rows(&self, cx: &App) -> Vec<HostPickerRow> {
        self.host_view.picker_rows(cx)
    }

    /// Recent hosts for palette providers; ordering and labels belong to Hosts.
    pub fn recent_host_picker_rows(&self, cx: &App, n: usize) -> Vec<HostPickerRow> {
        self.host_view.recent_picker_rows(n, cx)
    }

    /// Open (or re-focus) an SFTP browser tab for `host_id`.
    pub(crate) fn open_sftp_tab(
        &mut self,
        host_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Err(error) = self.open_sftp_target(host_id, window, cx) {
            labonair_notifications::notify_err::<()>("Workspace", Err(error.to_string()), cx);
        }
    }

    /// Queue a Hosts request emitted by the management window, which has no
    /// access to the workspace window handle.
    /// Open (or reuse) an SSH terminal tab for `host_id` (`+` dropdown / menu).
    #[cfg(test)]
    pub(crate) fn open_ssh_tab(
        &mut self,
        host_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let _ = self.connect_host(host_id, window, cx);
    }

    /// Open (or focus) the commit-graph tab (`+` dropdown / command palette).
    /// Share the app-shell's `GitGraphView` entity so the Git Graph tab and
    /// the shell's CWD feed operate on the same view.
    pub fn set_git_graph(&mut self, view: Entity<GitGraphView>) {
        self.git_graph = Some(view);
    }

    fn ensure_git_graph_view(&mut self, cx: &mut Context<Self>) -> Entity<GitGraphView> {
        if let Some(view) = &self.git_graph {
            return view.clone();
        }
        let view = cx.new(|cx| {
            GitGraphView::new(
                self.git_graph_service.clone(),
                self.tokio.clone(),
                self.theme.clone(),
                cx,
            )
        });
        cx.observe(&view, |_, _, cx| cx.notify()).detach();
        self.git_graph = Some(view.clone());
        view
    }

    /// The app's [`PanelRegistry`](labonair_panel::PanelRegistry). Populated
    /// once by the shell right after the
    /// `Workspace` is constructed; read by the shell's dock rendering and
    /// status-bar toggles so adding a panel never touches a `match`.
    pub(crate) fn panel_registry(&self) -> &labonair_panel::PanelRegistry {
        &self.panel_registry
    }

    /// Mutable access, for the one-time builtin-panel registration in the shell.
    pub fn panel_registry_mut(&mut self) -> &mut labonair_panel::PanelRegistry {
        &mut self.panel_registry
    }

    /// The app's [`StatusItemRegistry`](labonair_panel::StatusItemRegistry).
    /// Populated once by `labonair_shell::register_builtin_status_items`; read
    /// by the [`StatusBar`](crate::status_bar::StatusBar) component.
    pub(crate) fn status_item_registry(&self) -> &labonair_panel::StatusItemRegistry {
        &self.status_item_registry
    }

    /// Mutable access, for the one-time builtin status-item registration.
    pub fn status_item_registry_mut(&mut self) -> &mut labonair_panel::StatusItemRegistry {
        &mut self.status_item_registry
    }

    /// Hidden status-bar items exposed to owner registries such as the
    /// command palette. The workspace owns visibility state and labels; the
    /// shell only composes the resulting snapshot.
    pub fn hidden_status_bar_items(&self) -> Vec<(String, String)> {
        self.status_item_registry
            .iter()
            .filter(|registration| self.status_item_registry.is_hidden(registration.id))
            .map(|registration| {
                (
                    registration.id.to_string(),
                    crate::command_provider::status_item_label(registration.id).to_string(),
                )
            })
            .collect()
    }

    /// Re-reads the persisted `statusBarItemPlacements` blob from disk and
    /// applies it to the [`StatusItemRegistry`](labonair_panel::StatusItemRegistry)
    /// overrides. Called once at startup and whenever another
    /// window bumps [`status_placements::StatusBarLayoutTick`].
    pub fn reload_status_bar_placements(&mut self) {
        let blob = status_placements::status_bar_item_placements_load();
        let overrides = status_placements::overrides_from_blob(&blob);
        self.status_item_registry.set_overrides(overrides);
    }

    /// The right-click "move left/right" / "hide" action on a status-bar item
    ///: applies the change to the local registry immediately (so
    /// this window's `StatusBar` re-renders without waiting on the write),
    /// then persists it through the workspace owner's atomic read-merge-write and, on
    /// completion, bumps [`status_placements::StatusBarLayoutTick`] so every
    /// *other* window's `StatusBar` reloads the blob and picks up the change
    /// too. The tick bump is deliberately deferred until after the write
    /// lands — bumping it eagerly would race the still-in-flight write, and
    /// this window's own tick observer would reload the pre-write blob from
    /// disk and clobber the override just set above.
    pub(crate) fn set_status_bar_placement(
        &mut self,
        id: &'static str,
        side: Option<labonair_panel::StatusSide>,
        hidden: Option<bool>,
        cx: &mut Context<Self>,
    ) {
        self.status_item_registry.set_override(id, side, hidden);
        cx.notify();

        let patch = status_placements::placement_patch(side, hidden);
        let item_id = id.to_string();
        let jh = self.tokio.spawn(async move {
            status_placements::set_status_bar_item_placement(item_id, patch).await
        });
        cx.spawn(async move |_this, cx| {
            let _ = jh.await;
            let _ = cx.update(|app| {
                app.default_global::<status_placements::StatusBarLayoutTick>()
                    .0 += 1;
            });
        })
        .detach();
    }

    pub(crate) fn show_status_bar_item(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(item_id) = self.status_item_registry().get(id).map(|item| item.id) {
            self.set_status_bar_placement(item_id, None, Some(false), cx);
        }
    }

    /// The single write path for panel-toggle visibility: both the
    /// status bar's own "Hide from toggle bar" right-click action and the
    /// Personalization settings pane's per-panel switch call this. Persists
    /// through the workspace owner's atomic read-merge-write and bumps
    /// [`status_placements::StatusBarLayoutTick`] so every window's panel
    /// toggle cluster (which observes that global) re-reads the blob and
    /// reflects the change live.
    pub(crate) fn set_panel_toggle_visible(
        &mut self,
        name: String,
        visible: bool,
        cx: &mut Context<Self>,
    ) {
        let config_dir = WorkspaceDirs::config(cx);
        let panel_name = name.clone();
        let jh = self.tokio.spawn(async move {
            status_placements::set_panel_toggle_visibility_in(&config_dir, panel_name, visible)
        });
        cx.spawn(async move |_this, cx| {
            let _ = jh.await;
            let _ = cx.update(|app| {
                app.default_global::<status_placements::StatusBarLayoutTick>()
                    .0 += 1;
            });
        })
        .detach();
    }

    /// Set the primary edge restored from the workspace-owned layout file.
    pub fn set_primary_dock(&mut self, position: labonair_panel::DockPosition) {
        self.primary_dock_position = position;
    }

    /// The primary edge restored from workspace layout state.
    pub fn primary_dock(&self) -> labonair_panel::DockPosition {
        self.primary_dock_position
    }

    /// Which dock hosts `name` — live membership, falling back to the primary
    /// edge when the panel is somehow unregistered.
    pub(crate) fn dock_for_panel(&self, name: &str) -> labonair_panel::DockPosition {
        self.dock_of_panel(name)
            .unwrap_or_else(|| self.primary_dock())
    }

    pub(crate) fn set_dock_visible(&mut self, name: &str, visible: bool, cx: &mut Context<Self>) {
        let Some(position) = self.dock_of_panel(name) else {
            return;
        };
        let dock = self.dock_mut(position);
        if visible {
            dock.activate_panel(name);
            dock.set_open(true);
        } else if dock.active_name() == Some(name) {
            dock.set_open(false);
        }
        self.persist_docks(cx);
        cx.notify();
    }

    /// "show me X" — never closes the dock (palette / menu intent).
    pub fn open_panel(&mut self, name: &str, cx: &mut Context<Self>) {
        let pos = self.dock_for_panel(name);
        {
            let dock = self.dock_mut(pos);
            dock.activate_panel(name);
            dock.set_open(true);
        }
        self.persist_docks(cx);
        cx.notify();
    }

    /// Reconcile the Tabs sidebar panel's dock membership with the
    /// `tabsLocation` setting. When it is `"sidebar"` the panel is added to the
    /// primary dock (activated + opened); otherwise it is removed from every
    /// dock. A no-op when membership already matches the setting, so it is
    /// cheap to call from the `SettingsStore` observer on every change.
    pub fn sync_tabs_in_sidebar(&mut self, cx: &mut Context<Self>) {
        let want = labonair_settings::ThemeSettings::try_get(cx)
            .map(|s| s.tabs_location() == "sidebar")
            .unwrap_or(false);
        let present = self.dock_of_panel("tabs").is_some();
        if want == present {
            return;
        }

        if want {
            let Some(handle) = self.tabs_panel.clone() else {
                return;
            };
            let pos = self.primary_dock();
            let dock = self.dock_mut(pos);
            dock.add_panel(handle);
            dock.activate_panel("tabs");
            dock.set_open(true);
        } else {
            for pos in labonair_panel::DockPosition::ALL {
                let dock = self.dock_mut(pos);
                if dock.remove_panel("tabs").is_some() && dock.is_empty() {
                    dock.set_open(false);
                }
            }
        }

        self.persist_docks(cx);
        cx.notify();
    }

    /// Trailing-debounced write of the full dock layout through the
    /// workspace-owned persistence file.
    pub fn persist_docks(&mut self, cx: &mut Context<Self>) {
        self.dock_save = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(300))
                .await;
            let Ok(snapshot) = this.update(cx, |this, _| {
                this.dock_save = None;
                this.layout_snapshot()
            }) else {
                return;
            };
            let Ok(config_dir) = cx.update(|cx| WorkspaceDirs::config(cx)) else {
                return;
            };
            cx.background_executor()
                .spawn(async move { crate::layout::save(&config_dir, &snapshot) })
                .detach();
        }));
    }

    /// Write a still pending dock layout now (app quit).
    fn flush_docks(&mut self, cx: &App) {
        if self.dock_save.take().is_some() {
            crate::layout::save(&WorkspaceDirs::config(cx), &self.layout_snapshot());
        }
    }

    fn layout_snapshot(&self) -> crate::layout::WorkspaceLayoutSnapshot {
        let data: Vec<crate::dock::DockData> = self.docks().iter().map(|d| d.to_data()).collect();
        crate::layout::WorkspaceLayoutSnapshot::new(self.primary_dock(), data)
    }

    /// One of the three edge docks.
    pub fn dock(&self, position: labonair_panel::DockPosition) -> &crate::dock::Dock {
        use labonair_panel::DockPosition::*;
        match position {
            Left => &self.left_dock,
            Right => &self.right_dock,
            Bottom => &self.bottom_dock,
        }
    }

    /// Mutable access to one of the three edge docks.
    pub fn dock_mut(&mut self, position: labonair_panel::DockPosition) -> &mut crate::dock::Dock {
        use labonair_panel::DockPosition::*;
        match position {
            Left => &mut self.left_dock,
            Right => &mut self.right_dock,
            Bottom => &mut self.bottom_dock,
        }
    }

    /// `[left, right, bottom]`, for read-only iteration (status-bar toggles,
    /// persistence).
    pub(crate) fn docks(&self) -> [&crate::dock::Dock; 3] {
        [&self.left_dock, &self.right_dock, &self.bottom_dock]
    }

    /// Which dock currently holds the panel named `name`, if any.
    pub(crate) fn dock_of_panel(&self, name: &str) -> Option<labonair_panel::DockPosition> {
        labonair_panel::DockPosition::ALL
            .into_iter()
            .find(|p| self.dock(*p).has_panel(name))
    }

    /// Populate the docks from the [`PanelRegistry`](labonair_panel::PanelRegistry)
    /// and an optional persisted layout (`layout_json` is a JSON array of
    /// [`dock::DockData`](crate::dock::DockData); empty / invalid = first run).
    ///
    /// Each registered panel is built once here and placed in the dock its
    /// persisted `panel_order` names, else its registry `default_position`.
    pub fn init_docks(&mut self, layout_json: &str, window: &mut Window, cx: &mut App) {
        use crate::dock::{position_from_slug, DockData};

        let parsed: Vec<DockData> = serde_json::from_str(layout_json).unwrap_or_default();

        let regs: Vec<(
            &'static str,
            labonair_panel::DockPosition,
            labonair_panel::PanelConstructor,
        )> = self
            .panel_registry
            .iter()
            .map(|r| (r.persistent_name, r.default_position, r.build.clone()))
            .collect();

        for (name, default_pos, build) in regs {
            let handle = build(window, cx);
            let persisted = parsed
                .iter()
                .find(|d| d.panel_order.iter().any(|n| n == name))
                .and_then(|d| position_from_slug(&d.position))
                .filter(|pos| handle.position_is_valid(*pos, cx));
            // The Tabs panel is only docked when `tabsLocation == "sidebar"`;
            // its presence is driven by `sync_tabs_in_sidebar`, called right
            // after `init_docks` and on every settings change. Keep the handle
            // so it can be re-added at runtime, and only auto-place it here if
            // a persisted layout already had it in a dock.
            if name == "tabs" {
                self.tabs_panel = Some(handle.clone());
                if let Some(pos) = persisted {
                    self.dock_mut(pos).add_panel(handle);
                }
                continue;
            }
            let target = persisted.unwrap_or(default_pos);
            self.dock_mut(target).add_panel(handle);
        }

        for pos in labonair_panel::DockPosition::ALL {
            if let Some(data) = parsed
                .iter()
                .find(|d| position_from_slug(&d.position) == Some(pos))
            {
                let dock = self.dock_mut(pos);
                dock.apply_order(&data.panel_order);
                dock.apply_scalars(data);
            }
        }

        // First run (no persisted layout at all): open the left dock so the
        // explorer is visible.
        if parsed.is_empty() {
            self.left_dock.set_open(true);
        }
    }

    /// Move the panel `name` to the dock at `to`, if the panel allows that
    /// position. Returns `true` when the move happened. A debug shortcut exercises it.
    pub fn move_panel(&mut self, name: &str, to: labonair_panel::DockPosition, cx: &App) -> bool {
        let Some(from) = self.dock_of_panel(name) else {
            return false;
        };
        if from == to {
            return true;
        }
        if !self.dock(from).panel_allows(name, to, cx) {
            return false;
        }
        let Some(handle) = self.dock_mut(from).remove_panel(name) else {
            return false;
        };
        let dest = self.dock_mut(to);
        dest.add_panel(handle);
        dest.activate_panel(name);
        dest.set_open(true);
        true
    }

    pub(crate) fn open_git_graph_tab(&mut self, cx: &mut Context<Self>) {
        let view = self.ensure_git_graph_view(cx);
        view.update(cx, |graph, cx| graph.clear_file_history(cx));
        let anchor = self.anchor_dir(None, cx);
        let existing = self.find_singleton_tab(crate::pane_kind::PaneKind::GitGraph, cx);
        let tab_id = self.tabs.update(cx, |s, cx| {
            let id = match existing {
                Some(id) => {
                    s.set_active(id, cx);
                    id
                }
                None => s.open(PaneKind::GitGraph, TabData::default(), cx),
            };
            s.set_custom_title(id, None, cx);
            id
        });
        self.anchor_git_graph(tab_id, anchor);
    }

    /// Pin the singleton Git Graph pane to the directory it was opened for.
    fn anchor_git_graph(&mut self, tab_id: u64, dir: Option<String>) {
        let pane = self
            .panes
            .find_singleton(crate::pane_kind::PaneKind::GitGraph)
            .unwrap_or(tab_id);
        self.set_pane_anchor(pane, dir);
    }

    /// Open the Git Graph tab scoped to the history of one local editor file.
    pub(crate) fn open_file_history_tab(&mut self, path: String, cx: &mut Context<Self>) {
        let graph = self.ensure_git_graph_view(cx);
        if let Err(error) = graph.update(cx, |graph, cx| graph.set_file_history(path.clone(), cx)) {
            labonair_notifications::notify_err::<()>("File History", Err(error), cx);
            return;
        }
        let title = Path::new(&path)
            .file_name()
            .and_then(|name| name.to_str())
            .map(|name| format!("History · {name}"))
            .unwrap_or_else(|| "File History".to_string());
        let anchor = self.anchor_dir(Some(&path), cx);
        let existing = self.find_singleton_tab(crate::pane_kind::PaneKind::GitGraph, cx);
        let tab_id = self.tabs.update(cx, |tabs, cx| {
            let id = match existing {
                Some(id) => {
                    tabs.set_active(id, cx);
                    id
                }
                None => tabs.open(PaneKind::GitGraph, TabData::default(), cx),
            };
            tabs.set_custom_title(id, Some(title), cx);
            id
        });
        self.anchor_git_graph(tab_id, anchor);
    }

    /// Focus the onboarding tab if it is open. Returns `false` (and does
    /// nothing) when it is not, so the caller can build the page and call
    /// [`Self::open_onboarding_tab`].
    pub fn focus_onboarding_tab(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(id) = self.find_singleton_tab(crate::pane_kind::PaneKind::Onboarding, cx) else {
            return false;
        };
        self.tabs.update(cx, |s, cx| s.set_active(id, cx));
        true
    }

    /// Open the single onboarding tab, hosting `view`.
    pub fn open_onboarding_tab(
        &mut self,
        view: gpui::AnyView,
        focus: FocusHandle,
        cx: &mut Context<Self>,
    ) {
        self.onboarding = Some((view, focus));
        self.tabs.update(cx, |s, cx| {
            s.open(PaneKind::Onboarding, TabData::default(), cx);
        });
    }

    /// Close the onboarding tab if it is open.
    pub fn close_onboarding_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.find_singleton_tab(crate::pane_kind::PaneKind::Onboarding, cx) {
            self.do_close(id, window, cx);
        }
        self.onboarding = None;
    }

    /// Ask the shell to open Settings on the Hosts page. Host management
    /// lives there; `self.hosts` is only the live host-data hub here.
    pub(crate) fn open_hosts_settings(&mut self, cx: &mut Context<Self>) {
        cx.emit(WorkspaceEvent::OpenHosts);
    }

    /// The host manager entity, which Settings embeds as its Hosts page.
    pub(crate) fn hosts_view(&self) -> Entity<HostManagerView> {
        self.hosts.clone()
    }

    /// Replace the session of terminal pane `pane_id`: SSH reconnects, a local
    /// pane gets a new shell in its own cwd (else the tab's).
    pub(crate) fn respawn_terminal_pane(
        &mut self,
        tab_id: u64,
        pane_id: PaneId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(entry) = self.panes.terminal(pane_id) else {
            return;
        };
        let (old_session, pane_cwd) = (entry.session_id, entry.view.read(cx).cwd());
        let old_scrollback = entry.scrollback_id.clone();
        if self.panes.ssh(pane_id).is_some() {
            self.reconnect_ssh_pane(pane_id, window, cx);
            return;
        }
        let cwd = pane_cwd.or_else(|| {
            self.tabs
                .read(cx)
                .get(tab_id)
                .and_then(|t| t.data.cwd.clone())
        });
        let Some((session_id, handle, scrollback_id)) =
            self.spawn_session(cwd.clone(), Some(&old_scrollback), cx)
        else {
            return;
        };
        self.registry.close(old_session);
        let view = self.new_terminal_view(handle, tab_id, pane_id, window, cx);
        self.panes.set_terminal(
            pane_id,
            PaneEntry {
                session_id,
                view,
                scrollback_id,
            },
        );
        self.tabs.update(cx, |s, cx| {
            if s.get(tab_id)
                .is_some_and(|t| t.data.session_id == Some(old_session))
            {
                s.set_session(tab_id, session_id, cwd, cx);
            }
        });
        self.focus_active(window, cx);
        self.save_session_soon(cx);
        cx.notify();
    }

    /// Closing a tab revokes any agent-access grant that followed it —
    /// backend (so the bridge stops exposing the session) and local mirror.
    fn revoke_tab_grant(&mut self, tab_id: u64, cx: &mut Context<Self>) {
        if self.agent_access.read(cx).is_granted(tab_id) {
            self.agent_access.update(cx, |s, cx| {
                s.set_grant(
                    tab_id,
                    GrantChange {
                        session_id: String::new(),
                        granted: false,
                        label: String::new(),
                        kind: SessionKind::Ssh,
                        host_id: None,
                    },
                    cx,
                );
            });
        }
    }

    /// Tear down a removed tab's whole pane tree: every pane retires its own
    /// session, view, document binding and connection.
    fn retire_tab(&mut self, tab: &Tab, cx: &mut Context<Self>) {
        self.retire_tab_inner(tab, None, cx);
    }

    /// `retire_tab` for a tab the user (or a peer) closed: hosted sessions
    /// nothing else references end with it (ADR 0008).
    pub(crate) fn retire_closed_tab(&mut self, tab: &Tab, cx: &mut Context<Self>) {
        let closing = self.closing_ref(tab, cx);
        self.retire_tab_inner(tab, closing, cx);
    }

    fn retire_tab_inner(
        &mut self,
        tab: &Tab,
        closing: Option<host_sessions::ClosingTab>,
        cx: &mut Context<Self>,
    ) {
        self.revoke_tab_grant(tab.id, cx);
        self.zoom.clear(tab.id);
        self.pane_sync.remove(&tab.id);
        self.pane_motion.remove(&tab.id);
        self.pane_icon_recency.remove(&tab.id);
        let panes = self
            .layouts
            .remove(&tab.id)
            .map(|layout| layout.leaves())
            .unwrap_or_else(|| vec![tab.id]);
        for pane in panes {
            self.retire_any_pane(pane, closing, cx);
        }
    }

    /// Disconnect the SSH connection of a removed pane.
    pub(crate) fn disconnect_ssh_link(&mut self, t: SshTab, cx: &mut Context<Self>) {
        self.ssh_connect.update(cx, |c, cx| c.forget(&t.ssh_id, cx));
        let mcp_access = self.mcp_access.clone();
        let ssh = self.ssh.clone();
        self.port_forwards
            .update(cx, |f, _| f.release_host(&t.ssh_id));
        let ssh_id = t.ssh_id.clone();
        let tab_key = t.tab_id.to_string();
        self.tokio.spawn(async move {
            // Closing a tab revokes any MCP bridge grant that followed it.
            let _ = mcp_access
                .set_session_grant(SessionGrantRequest {
                    tab_id: tab_key,
                    session_id: String::new(),
                    granted: false,
                    label: String::new(),
                    kind: SessionKind::Ssh,
                    host_id: None,
                })
                .await;
            let _ = ssh.disconnect(SshSessionId::new(ssh_id)).await;
        });
    }

    pub(crate) fn open_sftp_target(
        &mut self,
        host_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<SftpOpen, labonair_commands_core::CommandError> {
        let existing = self.panes.sftps().map(|(id, _)| id).find(|id| {
            self.tabs
                .read(cx)
                .get(*id)
                .and_then(|t| t.data.host_id.clone())
                == Some(host_id.clone())
        });
        if let Some(tab_id) = existing {
            self.tabs.update(cx, |s, cx| s.set_active(tab_id, cx));
            self.focus_active(window, cx);
            return Ok(SftpOpen::Ready(tab_id, self.focused_pane(tab_id)));
        }

        if !self.can_publish_now(cx) {
            return Err(labonair_commands_core::CommandError::unavailable(
                "The Workspace is not connected to the session server yet.",
            ));
        }
        self.publish_sftp_tab(host_id, cx)
            .map(SftpOpen::Pending)
            .ok_or_else(|| {
                labonair_commands_core::CommandError::failed("the SFTP tab could not be opened")
            })
    }

    fn on_sftp_event(&mut self, ev: &SftpEvent, cx: &mut Context<Self>) {
        match ev {
            SftpEvent::RequestLog { session_id } => {
                let log = self
                    .ssh_store(cx)
                    .read(cx)
                    .get(session_id)
                    .map(|c| c.log.clone())
                    .unwrap_or_default();
                if let Some(view) = self.sftp_view_of(session_id) {
                    view.update(cx, |view, cx| view.show_connection_log(log, cx));
                }
            }
            SftpEvent::ConnResult { session_id, error } => {
                if error.is_none() {
                    if let Some(host_id) = self
                        .ssh_store(cx)
                        .read(cx)
                        .get(session_id)
                        .map(|e| e.host_id.clone())
                    {
                        self.port_forwards
                            .update(cx, |f, cx| f.attach_host(session_id, &host_id, cx));
                    }
                }
                self.ssh_store(cx).update(cx, |s, cx| match error {
                    None => s.set_state(session_id, ConnectionState::Connected, cx),
                    Some(msg) => {
                        // Only surface the error screen if we never connected.
                        let connected = s
                            .get(session_id)
                            .map(|e| e.state == ConnectionState::Connected)
                            .unwrap_or(false);
                        if !connected {
                            s.set_error(session_id, msg.clone(), cx);
                        }
                    }
                });
            }
        }
    }

    pub(crate) fn sftp_view_for_public_id(
        &self,
        pane_id: &str,
    ) -> Result<gpui::Entity<labonair_sftp_ui::SftpView>, labonair_commands_core::CommandError>
    {
        let Some((_, record)) = self
            .panes
            .records()
            .find(|(_, record)| crate::command_exec::pane_public(record.public_id) == pane_id)
        else {
            return Err(labonair_commands_core::CommandError::no_target(
                "the SFTP pane no longer exists",
            ));
        };
        record
            .sftp
            .as_ref()
            .map(|sftp| sftp.view.clone())
            .ok_or_else(|| {
                labonair_commands_core::CommandError::unavailable(
                    "the target pane is not an SFTP browser",
                )
            })
    }

    pub(crate) fn open_sftp_remote_file(
        &mut self,
        pane_id: &str,
        path: String,
        cx: &mut Context<Self>,
    ) -> Task<CommandResult> {
        let view = match self.sftp_view_for_public_id(pane_id) {
            Ok(view) => view,
            Err(error) => return Task::ready(Err(error)),
        };
        let (session_id, host_id) = {
            let view = view.read(cx);
            if view.sftp_handle().is_none() {
                return Task::ready(Err(labonair_commands_core::CommandError::unavailable(
                    "the SFTP session is not connected",
                )));
            }
            (view.session_id().to_owned(), view.host_id().to_owned())
        };
        let task = self.stage_remote_edit_for_command(session_id, path, host_id, cx);
        cx.spawn(async move |_, _cx| {
            task.await
                .map(|()| serde_json::Value::Null)
                .map_err(CommandError::failed)
        })
    }

    /// Open `remote_path` of the live SSH session `ssh_id` (Explorer sidebar
    /// on an SSH tab) in the editor; saving uploads it back to the host.
    pub fn open_remote_file(
        &mut self,
        ssh_id: String,
        remote_path: String,
        cx: &mut Context<Self>,
    ) {
        let Some(host_id) = self.panes.ssh_by_id(&ssh_id).map(|t| t.host_id.clone()) else {
            return;
        };
        self.stage_remote_edit(ssh_id, remote_path, host_id, cx);
    }

    /// Open the temp copy of a remote file; an already open one is focused.
    fn stage_remote_edit(
        &mut self,
        session_id: String,
        remote_path: String,
        host_id: String,
        cx: &mut Context<Self>,
    ) {
        let (open, task) = self.remote_edits.update(cx, |edits, cx| {
            edits.stage(session_id, remote_path, host_id, true, cx)
        });
        if let Some(slot) = open {
            self.tabs.update(cx, |s, cx| s.set_active(slot, cx));
        } else {
            task.detach();
        }
    }

    fn stage_remote_edit_for_command(
        &mut self,
        session_id: String,
        remote_path: String,
        host_id: String,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        let (open, task) = self.remote_edits.update(cx, |edits, cx| {
            edits.stage(session_id, remote_path, host_id, false, cx)
        });
        if let Some(slot) = open {
            self.tabs.update(cx, |s, cx| s.set_active(slot, cx));
            Task::ready(Ok(()))
        } else {
            task
        }
    }

    /// Open an editor tab on a remote-edit temp copy and register it so a
    /// save uploads it back to the host.
    fn open_remote_edit(
        &mut self,
        session_id: String,
        remote_path: String,
        host_id: String,
        temp_path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Already open → just activate.
        if let Some(tab_id) = self.remote_edits.read(cx).slot_of_temp(&temp_path) {
            self.tabs.update(cx, |s, cx| s.set_active(tab_id, cx));
            self.focus_active(window, cx);
            return;
        }

        let base = std::path::Path::new(&remote_path)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("file")
            .to_string();
        let tab_id = self.tabs.update(cx, |s, cx| {
            let id = s.open(
                PaneKind::Editor,
                TabData {
                    path: Some(temp_path.clone()),
                    host_id: Some(host_id.clone()),
                    ..TabData::default()
                },
                cx,
            );
            s.set_custom_title(id, Some(format!("{base} (remote)")), cx);
            id
        });
        let view = self.new_editor_view(tab_id, cx);
        self.watch_editor(tab_id, &view, cx);
        view.update(cx, |e, cx| {
            e.open_path(std::path::PathBuf::from(&temp_path), cx)
        });
        self.editors.insert(tab_id, view);
        self.remote_edits.update(cx, |edits, _| {
            edits.register(tab_id, session_id, remote_path, host_id, temp_path)
        });
        self.focus_active(window, cx);
        cx.notify();
    }

    /// Refresh the SFTP pane affected by a completed transfer. Transfer
    /// lifecycle state belongs to the transfers module; Workspace only owns
    /// the tab-local view refresh because it owns SFTP tab entities.
    pub fn refresh_sftp_after_transfer(
        &mut self,
        session_id: &str,
        direction: TransferDirection,
        cx: &mut Context<Self>,
    ) {
        let remote = matches!(direction, TransferDirection::Upload);
        let view = self
            .panes
            .sftps()
            .map(|(_, s)| &s.view)
            .find(|view| view.read(cx).session_id() == session_id)
            .cloned();
        if let Some(view) = view {
            view.update(cx, |view, cx| view.reload_side(remote, cx));
        }
    }

    fn set_host_status(&mut self, host_id: &str, status: HostStatus, cx: &mut Context<Self>) {
        self.host_view.set_status(host_id, status, cx);
    }

    /// Push a completed [`TabOpResult`] back to a pending MCP `open_tab` /
    /// `close_tab` tool call waiting on its `oneshot` in `labonair-mcp-server`.
    fn respond_mcp_tab_op(&self, request_id: String, result: TabOpResult) {
        let mcp_tab_operations = self.mcp_tab_operations.clone();
        self.tokio.spawn(async move {
            let _ = mcp_tab_operations
                .respond_tab_operation(request_id, result)
                .await;
        });
    }

    /// Handle an MCP `open_tab` request: open a real SSH tab to `host_id`,
    /// auto-grant the bridge access to it (the agent explicitly asked for it),
    /// and answer the pending tool call.
    fn mcp_open_tab(
        &mut self,
        request_id: String,
        host_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let label = match self.host_view.host_name(&host_id, cx) {
            Some(name) => name,
            None => {
                self.respond_mcp_tab_op(
                    request_id,
                    TabOpResult {
                        ok: false,
                        error: Some(format!("host '{host_id}' not found")),
                        ..Default::default()
                    },
                );
                return;
            }
        };
        let tab = self
            .connect_host(host_id.clone(), window, cx)
            .and_then(|ssh_id| {
                self.panes
                    .ssh_by_id(&ssh_id)
                    .map(|t| (ssh_id.clone(), t.tab_id))
            });
        let Some((ssh_id, tab_id)) = tab else {
            self.respond_mcp_tab_op(
                request_id,
                TabOpResult {
                    ok: false,
                    error: Some("failed to open tab".to_string()),
                    ..Default::default()
                },
            );
            return;
        };
        let tab_id_str = tab_id.to_string();
        let mcp_access = self.mcp_access.clone();
        let mcp_tab_operations = self.mcp_tab_operations.clone();
        self.tokio.spawn(async move {
            let result = match mcp_access
                .set_session_grant(SessionGrantRequest {
                    tab_id: tab_id_str.clone(),
                    session_id: ssh_id.clone(),
                    granted: true,
                    label,
                    kind: SessionKind::Ssh,
                    host_id: Some(host_id),
                })
                .await
            {
                Ok(()) => TabOpResult {
                    ok: true,
                    session_id: Some(ssh_id),
                    tab_id: Some(tab_id_str),
                    error: None,
                },
                Err(error) => TabOpResult {
                    ok: false,
                    error: Some(error),
                    ..Default::default()
                },
            };
            let _ = mcp_tab_operations
                .respond_tab_operation(request_id, result)
                .await;
        });
    }

    /// Handle an MCP `close_tab` request: close the SSH tab whose transport
    /// session matches `session_id` (its grant is revoked by `retire_tab`).
    fn mcp_close_tab(
        &mut self,
        request_id: String,
        session_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab_id) = self.panes.ssh_by_id(&session_id).map(|t| t.tab_id) else {
            self.respond_mcp_tab_op(
                request_id,
                TabOpResult {
                    ok: false,
                    error: Some("no tab found for that session_id".to_string()),
                    ..Default::default()
                },
            );
            return;
        };
        self.do_close(tab_id, window, cx);
        let result = if self.tabs.read(cx).get(tab_id).is_some() {
            TabOpResult {
                ok: false,
                error: Some("tab could not be closed".to_string()),
                ..Default::default()
            }
        } else {
            TabOpResult {
                ok: true,
                ..Default::default()
            }
        };
        self.respond_mcp_tab_op(request_id, result);
    }

    /// Open an SSH terminal tab for `host_id` and start the connection. Returns
    /// the backend SSH session id (`ssh_id`) of the new tab, or `None` if the
    /// terminal session could not be created.
    fn connect_host(
        &mut self,
        host_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        self.connect_host_with(host_id, None, window, cx)
    }

    /// [`Self::connect_host`] with an optional one-off jump route (outermost
    /// hop first) replacing the stored chain; kept per tab for reconnects,
    /// never persisted.
    fn connect_host_with(
        &mut self,
        host_id: String,
        route_override: Option<Vec<String>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        let (ssh_id, session_id, feed, handle) = self.new_ssh_session(&host_id, cx)?;
        let host_label = self
            .host_view
            .host_name(&host_id, cx)
            .unwrap_or_else(|| host_id.clone());
        let route = match &route_override {
            Some(ids) => ids
                .iter()
                .map(|id| {
                    self.host_view
                        .host_name(id, cx)
                        .unwrap_or_else(|| id.clone())
                })
                .collect(),
            None => self.host_view.route_labels(&host_id, cx),
        };
        if let Some(ids) = route_override {
            self.ssh_connect
                .update(cx, |c, _| c.set_route_override(&ssh_id, ids));
        }
        let tab_title = ssh_route_title(&host_label, &route);
        let pane_id = self.alloc_pane();
        let tab_id = self.tabs.update(cx, |s, cx| {
            let id = s.open(
                PaneKind::Terminal,
                TabData {
                    session_id: Some(session_id),
                    host_id: Some(host_id.clone()),
                    ..TabData::default()
                },
                cx,
            );
            s.set_custom_title(id, Some(tab_title.clone()), cx);
            id
        });
        self.layouts.insert(tab_id, WorkspaceLayout::new(pane_id));
        self.attach_ssh_terminal(
            SshPaneSession {
                host_id,
                ssh_id: ssh_id.clone(),
                session_id,
                feed,
                handle,
            },
            pane_id,
            tab_id,
            window,
            cx,
        );
        Some(ssh_id)
    }

    /// Create the remote terminal session for `host_id`: a registry session
    /// hosted by the background host (ADR 0006, ADR 0007), whose SSH
    /// connection lives there too. Nothing is connected yet. When the host
    /// cannot be used no session exists and the problem is reported.
    pub(crate) fn new_ssh_session(
        &mut self,
        _host_id: &str,
        cx: &mut Context<Self>,
    ) -> Option<(String, SessionId, RemoteFeed, SessionHandle)> {
        if self.session_server_down(cx) {
            report_session_host_unavailable(
                "The SSH session could not be started.",
                "ssh",
                SERVER_STOPPED_REASON.to_string(),
                cx,
            );
            return None;
        }
        let ssh_id = uuid::Uuid::new_v4().to_string();
        let colors = self.theme_colors(cx);
        let options = emulator_session_options(terminal_emulator_config(cx));
        match self.new_hosted_ssh_session(&ssh_id, colors, options) {
            Ok((session_id, feed, handle)) => Some((ssh_id, session_id, feed, handle)),
            Err(err) => {
                report_session_host_unavailable(
                    "The SSH session could not be started.",
                    "ssh",
                    err,
                    cx,
                );
                None
            }
        }
    }

    /// A registry session for the SSH pane `ssh_id` whose connection will live
    /// in the background host, reached when the pane connects. The pane tag is the SSH session id: it is how a
    /// restart finds the session again.
    fn new_hosted_ssh_session(
        &self,
        ssh_id: &str,
        colors: TerminalColors,
        options: SessionOptions,
    ) -> Result<(SessionId, RemoteFeed, SessionHandle), String> {
        let host = SshHostedHost::deferred(self.daemon_services.clone(), ssh_id, ssh_id);
        self.registry_hosted_ssh(&host, colors, options)
    }

    fn registry_hosted_ssh(
        &self,
        host: &SshHostedHost,
        colors: TerminalColors,
        options: SessionOptions,
    ) -> Result<(SessionId, RemoteFeed, SessionHandle), String> {
        let session_id =
            self.registry
                .create_with_host(host, colors, TermDimensions::new(80, 24), options)?;
        let handle = self
            .registry
            .handle(session_id)
            .ok_or_else(|| "session vanished".to_string())?;
        let feed = host
            .feed()
            .ok_or_else(|| "hosted session has no feed".to_string())?;
        Ok((session_id, feed, handle))
    }

    /// Show `session_id` in terminal pane `pane_id` of `tab_id` and start the
    /// connection (loading screen, prompts and tunnels follow from there).
    pub(crate) fn attach_ssh_terminal(
        &mut self,
        ssh: SshPaneSession,
        pane_id: PaneId,
        tab_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.attach_ssh_terminal_with(ssh, pane_id, tab_id, None, window, cx);
    }

    /// [`Self::attach_ssh_terminal`]. `adopted` = the SSH session is already
    /// alive in the background host (restore): once the attach succeeds it
    /// shows as connected (or lost) instead of connecting again, and if it
    /// fails the pane connects anew.
    pub(crate) fn attach_ssh_terminal_with(
        &mut self,
        ssh: SshPaneSession,
        pane_id: PaneId,
        tab_id: u64,
        adopted: Option<(bool, AttachOutcome)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let SshPaneSession {
            host_id,
            ssh_id,
            session_id,
            feed,
            handle,
        } = ssh;
        let (host_label, route) = (
            self.host_view
                .host_name(&host_id, cx)
                .unwrap_or_else(|| host_id.clone()),
            self.host_view.route_labels(&host_id, cx),
        );
        let view = self.new_terminal_view(handle, tab_id, pane_id, window, cx);
        view.update(cx, |v, _| v.set_reconnectable(true));
        cx.subscribe_in(
            &view,
            window,
            move |this, _, _: &crate::views::terminal::ReconnectRequested, window, cx| {
                this.reconnect_ssh_pane(pane_id, window, cx)
            },
        )
        .detach();
        self.panes.set_terminal(
            pane_id,
            PaneEntry {
                session_id,
                view,
                // SSH panes are not persisted with scrollback.
                scrollback_id: uuid::Uuid::new_v4().to_string(),
            },
        );
        self.panes.record_mut(pane_id).ssh = Some(SshTab {
            ssh_id: ssh_id.clone(),
            host_id: host_id.clone(),
            tab_id,
            pane_id,
        });
        self.ssh_connect
            .update(cx, |c, _| c.set_target(&ssh_id, host_id.clone(), feed));
        self.ssh_store(cx).update(cx, |s, cx| {
            s.begin(
                ssh_id.clone(),
                host_id.clone(),
                host_label.clone(),
                ConnectionKind::Terminal,
                route.clone(),
                cx,
            );
        });
        match adopted {
            None => {
                self.set_host_status(&host_id, HostStatus::Connecting, cx);
                self.ssh_connect
                    .update(cx, |c, cx| c.connect(ssh_id, None, None, cx));
            }
            Some((connected, attached)) => cx
                .spawn_in(window, async move |this, cx| {
                    let Ok(attached) = attached.await else {
                        return;
                    };
                    this.update_in(cx, |this, window, cx| {
                        let current = this
                            .panes
                            .terminal(pane_id)
                            .is_some_and(|e| e.session_id == session_id);
                        if !current {
                            return;
                        }
                        if let Err(error) = attached {
                            tracing::warn!(%error, "could not attach the hosted SSH session");
                            this.reconnect_ssh_pane(pane_id, window, cx);
                            return;
                        }
                        // No connect: the same state change the host's
                        // `session_established` / `ssh_connection_lost` replay
                        // would cause (it may have arrived before this pane
                        // existed).
                        let event = if connected {
                            SshConnectionEvent::SessionEstablished {
                                session_id: ssh_id,
                                default_path: None,
                            }
                        } else {
                            SshConnectionEvent::ConnectionLost { session_id: ssh_id }
                        };
                        this.handle_ssh_event(event, cx);
                    })
                    .ok();
                })
                .detach(),
        }
        self.focus_active(window, cx);
        cx.notify();
    }

    /// Enter in a closed SSH pane: start a fresh connection to the same host
    /// in that pane (a closed remote session cannot be restarted in place).
    fn reconnect_ssh_pane(&mut self, pane_id: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        let Some((old_session, host_id, tab_id, old_ssh_id)) =
            self.panes.record(pane_id).and_then(|r| {
                let (t, entry) = (r.ssh.as_ref()?, r.terminal.as_ref()?);
                Some((
                    entry.session_id,
                    t.host_id.clone(),
                    t.tab_id,
                    t.ssh_id.clone(),
                ))
            })
        else {
            return;
        };
        let Some((ssh_id, session_id, feed, handle)) = self.new_ssh_session(&host_id, cx) else {
            return;
        };
        self.port_forwards
            .update(cx, |f, _| f.release_host(&old_ssh_id));
        self.ssh_connect
            .update(cx, |c, cx| c.forget(&old_ssh_id, cx));
        self.registry.close(old_session);
        self.tabs.update(cx, |s, cx| {
            if let Some(tab) = s
                .get(tab_id)
                .filter(|t| t.data.session_id == Some(old_session))
            {
                let cwd = tab.data.cwd.clone();
                s.set_session(tab_id, session_id, cwd, cx);
            }
        });
        self.attach_ssh_terminal(
            SshPaneSession {
                host_id,
                ssh_id,
                session_id,
                feed,
                handle,
            },
            pane_id,
            tab_id,
            window,
            cx,
        );
    }

    pub(crate) fn handle_mcp_event(&mut self, ev: McpEvent, cx: &mut Context<Self>) {
        match ev {
            McpEvent::OpenTabRequest {
                request_id,
                host_id,
                ..
            } => match host_id {
                Some(host_id) => self.pending_mcp.push(McpTabOp::Open {
                    request_id,
                    host_id,
                }),
                None => self.respond_mcp_tab_op(
                    request_id,
                    TabOpResult {
                        ok: false,
                        error: Some("open_tab requires a host_id".to_string()),
                        ..Default::default()
                    },
                ),
            },
            McpEvent::CloseTabRequest {
                request_id,
                session_id,
            } => match session_id {
                Some(session_id) => self.pending_mcp.push(McpTabOp::Close {
                    request_id,
                    session_id,
                }),
                None => self.respond_mcp_tab_op(
                    request_id,
                    TabOpResult {
                        ok: false,
                        error: Some("close_tab requires a session_id".to_string()),
                        ..Default::default()
                    },
                ),
            },
            McpEvent::ServerError { message } => {
                let center = labonair_notifications::notification_center(cx);
                center.update(cx, |c, cx| {
                    c.push(
                        labonair_notifications::Notification::problem(
                            &crate::problems::AI_AGENT_BRIDGE_FAILED_TO_START,
                            message,
                        ),
                        cx,
                    );
                });
            }
            McpEvent::GrantExpired { tab_id } => {
                // Auto-revoke sweep or a host's "Block AI Agent Access" flag
                // being switched on: Rust already dropped the grant, clear the
                // local mirror so the badge / context-menu checkbox catch up.
                if let Ok(id) = tab_id.parse::<u64>() {
                    self.agent_access.update(cx, |s, cx| s.clear_local(id, cx));
                }
            }
            McpEvent::Activity {
                label,
                action,
                detail,
            } => {
                tracing::debug!(%label, %action, "mcp agent activity");
                if self.agent_access.read(cx).notify_on_activity() {
                    let center = labonair_notifications::notification_center(cx);
                    center.update(cx, |c, cx| {
                        c.push(
                            labonair_notifications::Notification::info(
                                format!("Agent: {action} \u{2014} {label}"),
                                detail.clone(),
                            ),
                            cx,
                        );
                    });
                }
            }
        }
        cx.notify();
    }

    fn sftp_view_of(&self, session_id: &str) -> Option<Entity<labonair_sftp_ui::SftpView>> {
        self.panes
            .sftps()
            .find(|(_, s)| s.session_id == session_id)
            .map(|(_, s)| s.view.clone())
    }

    /// Mirror every blocking problem on screen into the problem registry.
    fn sync_problems(&self, cx: &App) {
        for (pane, entry) in self.panes.terminals() {
            problems::sync_pane(pane, entry.view.read(cx).link_problem());
        }
        let ssh = self.ssh_store(cx).read(cx);
        for tab in self.panes.ssh_links() {
            problems::sync_ssh_connect(tab.pane_id, ssh.get(&tab.ssh_id));
        }
        let state = self.server_workspace.read(cx).state();
        let reason = match state {
            crate::server_workspace::ConnectionState::Failed(r) => Some(r.clone()),
            _ => None,
        };
        problems::sync_server(state.is_down(), reason);
    }

    fn sync_meta(&mut self, cx: &mut Context<Self>) {
        self.sync_problems(cx);
        self.queue_lost_sessions(cx);
        let updates: Vec<(u64, Option<String>, Option<String>)> = self
            .layouts
            .iter()
            .filter_map(|(tab_id, layout)| {
                let v = self.panes.terminal(layout.active?)?.view.read(cx);
                let (cwd, title) = v.shell_meta();
                Some((*tab_id, cwd, title))
            })
            .collect();
        let preview_url = self
            .active_pane_view(cx)
            .and_then(|view| view.read(cx).preview_url());
        let preview_changed = self.preview_url_cache.as_ref() != Some(&preview_url);
        self.preview_url_cache = Some(preview_url);
        self.tabs.update(cx, |store, cx| {
            for (id, cwd, title) in updates {
                store.sync_workspace_meta(id, cwd, title, cx);
            }
        });
        self.sync_pane_meta(cx);
        if preview_changed {
            cx.notify();
        }
    }

    // ── Rendering ───────────────────────────────────────────────────────────

    fn render_content(&mut self, window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        self.resume_lost_sessions(window, cx);
        let active_space = self.spaces.read(cx).active_id();
        let active = self
            .tabs
            .read(cx)
            .active()
            .filter(|tab| tab.space_id == active_space)
            .cloned();
        let Some(active) = active else {
            if crate::server_workspace::shows_stopped_screen(
                self.server_workspace.read(cx).state(),
                !self.tabs.read(cx).is_empty(),
            ) {
                return div()
                    .size_full()
                    .relative()
                    .child(self.render_server_stopped(cx))
                    .into_any_element();
            }
            let surface = self.render_empty_surface(cx).into_any_element();
            return self.under_corner_strip(surface, cx);
        };
        self.ensure_layout(active.id, cx);
        self.render_pane_area(active.id, window, cx)
    }

    fn under_corner_strip(
        &mut self,
        content: gpui::AnyElement,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        match self.corner_strip(crate::window_corner::CornerOwner::Center, cx) {
            Some(strip) => div()
                .size_full()
                .flex()
                .flex_col()
                .child(strip)
                .child(div().flex_1().min_h_0().min_w_0().child(content))
                .into_any_element(),
            None => content,
        }
    }

    fn placeholder(&self, title: &str, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme.read(cx);
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(theme.background())
            .text_color(theme.muted_foreground())
            .text_size(labonair_ui_kit::ui_text(cx, 14.0))
            .child(SharedString::from(format!(
                "{title} — coming in a later phase"
            )))
    }

    /// The server is stopped or failed and nothing is starting it: no session
    /// can be created (ADR 0007 decision 6).
    pub(crate) fn session_server_down(&self, cx: &App) -> bool {
        self.server_workspace.read(cx).state().is_down()
    }

    /// The "Labonair Server Is Stopped" empty state, in place of the tabs.
    fn render_server_stopped(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let theme = self.theme.read(cx);
        let bg = theme.background();
        let c = Palette::from_theme(theme);
        let reason = match self.server_workspace.read(cx).state() {
            crate::server_workspace::ConnectionState::Failed(reason) => Some(reason.clone()),
            _ => None,
        };
        let mut notice = labonair_ui_kit::state_screen(
            labonair_ui_kit::Severity::Warning,
            c,
            problems::SERVER_STOPPED.title,
        )
        .background(bg)
        .child(SharedString::from(problems::SERVER_STOPPED.detail));
        if let Some(reason) = reason {
            notice = notice.child(SharedString::from(reason));
        }
        notice
            .action(
                labonair_ui_kit::button(
                    "server-diagnostics",
                    c,
                    ButtonVariant::Subtle,
                    ButtonSize::Sm,
                )
                .child("Open Diagnostics\u{2026}")
                .on_click(cx.listener(|_, _: &ClickEvent, _window, cx| {
                    cx.emit(WorkspaceEvent::OpenSessionsSettings);
                })),
            )
            .action(
                labonair_ui_kit::button("server-start", c, ButtonVariant::Action, ButtonSize::Sm)
                    .child("Start Again")
                    .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                        this.retry_session_server(cx);
                    })),
            )
            .into_any_element()
    }

    /// The empty-workspace surface, shown when no tabs are open. Double-click
    /// opens a local terminal; dropping files opens an editor tab for each.
    fn render_empty_surface(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme.read(cx);
        let bg = theme.background();
        // Floating layout: let the window canvas show through, no card.
        let floating = theme.metrics().pane_layout == labonair_theme::PaneLayout::Comfortable;

        div()
            .id("empty-workspace")
            .size_full()
            .when(!floating, |d| d.bg(bg))
            .on_click(cx.listener(|this, ev: &ClickEvent, window, cx| {
                if ev.click_count() >= 2 {
                    this.new_terminal_tab(window, cx);
                }
            }))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                for path in paths.paths() {
                    if let Some(p) = path.to_str() {
                        this.open_file(p.to_string(), false, window, cx);
                    }
                }
            }))
    }

    /// Why `target` asks before closing, and the name to show.
    pub(crate) fn close_reason(
        &self,
        target: crate::close_commands::CloseTarget,
        cx: &App,
    ) -> (crate::session_lifecycle::CloseReason, String) {
        use crate::close_commands::CloseTarget;
        use crate::session_lifecycle::CloseReason;
        let label = match target {
            CloseTarget::Tab(id) => self
                .tabs
                .read(cx)
                .get(id)
                .map(Tab::label)
                .unwrap_or_default(),
            CloseTarget::Pane(id) => self
                .panes
                .meta(id)
                .map(|m| m.display_title().to_string())
                .unwrap_or_default(),
        };
        if let Some(space) = self.closing_space {
            let name = self
                .spaces
                .read(cx)
                .get(space)
                .map(|s| s.name.clone())
                .unwrap_or_default();
            let n = self
                .tabs
                .read(cx)
                .tabs_in_space(space)
                .iter()
                .filter(|t| self.close_requires_confirmation(t.id, cx))
                .count();
            return (CloseReason::CloseSpace(name, n.max(1)), label);
        }
        let dirty = match target {
            CloseTarget::Tab(id) => self.tab_has_dirty_document(id, cx),
            CloseTarget::Pane(id) => !self.pane_close_ends_foreground_job(id, cx),
        };
        let reason = if dirty {
            CloseReason::DirtyEditor
        } else {
            CloseReason::RunningJob
        };
        (reason, label)
    }

    /// Start editing a tab's title inline (from the tab context menu).
    pub(crate) fn begin_tab_rename(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_tab_menu(cx);
        let current = self
            .tabs
            .read(cx)
            .get(id)
            .map(|t| t.label().to_string())
            .unwrap_or_default();
        self.space_rename = None;
        self.rename_tab = Some(id);
        self.edit_name(current, window, cx);
    }

    /// Start editing a space's name inline (Spaces popover / Tabs sidebar
    /// header).
    fn begin_space_rename(&mut self, id: SpaceId, window: &mut Window, cx: &mut Context<Self>) {
        let current = self
            .spaces
            .read(cx)
            .get(id)
            .map(|s| s.name.clone())
            .unwrap_or_default();
        self.rename_tab = None;
        self.space_rename = Some(id);
        self.edit_name(current, window, cx);
    }

    fn edit_name(&mut self, current: String, window: &mut Window, cx: &mut Context<Self>) {
        self.rename_input.update(cx, |input, cx| {
            input.set_value(current, window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    fn commit_tab_rename(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.rename_tab.take() {
            let value = self.rename_input.read(cx).value();
            let trimmed = value.trim();
            let title = (!trimmed.is_empty()).then(|| trimmed.to_string());
            self.set_tab_title(id, title, cx);
            cx.notify();
        }
    }

    fn commit_space_rename(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.space_rename.take() {
            let value = self.rename_input.read(cx).value();
            let trimmed = value.trim();
            if !trimmed.is_empty() {
                self.spaces.update(cx, |s, cx| s.rename(id, trimmed, cx));
            }
            cx.notify();
        }
    }

    /// Escape in the inline name field. Only the rename ends; a popover
    /// hosting the field stays.
    pub(crate) fn on_rename_key(
        &mut self,
        ev: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if ev.keystroke.key == "escape" {
            self.rename_tab = None;
            self.space_rename = None;
            cx.stop_propagation();
            cx.notify();
        }
    }

    /// `Recent Projects` entries matching the New Space dropdown's search
    /// field (case-insensitive substring on the display name; an empty field
    /// matches everything).
    pub(crate) fn filtered_recent_projects(&self, cx: &App) -> Vec<recent_projects::RecentProject> {
        let query = self.new_space_search.read(cx).value().trim().to_lowercase();
        self.recent_projects
            .entries()
            .iter()
            .filter(|e| query.is_empty() || e.name.to_lowercase().contains(&query))
            .cloned()
            .collect()
    }

    fn open_first_recent_match(&mut self, cx: &mut Context<Self>) {
        if !self.new_space_menu.is_open() {
            return;
        }
        if let Some(first) = self.filtered_recent_projects(cx).into_iter().next() {
            self.close_new_space_menu(cx);
            crate::spaces_ui::dispatch_recent_project(first.root, cx);
        }
    }

    pub(crate) fn on_new_space_search_key(
        &mut self,
        ev: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if ev.keystroke.key == "escape" && self.new_space_menu.is_open() {
            self.close_new_space_menu(cx);
        }
    }

    /// local terminal tab and the bridge is enabled.
    fn mcp_grant_target(&self, tab_id: u64, cx: &mut Context<Self>) -> Option<McpGrantTarget> {
        if !self.agent_access.read(cx).bridge_enabled() {
            return None;
        }
        let tab = self.tabs.read(cx).get(tab_id)?.clone();
        let label = tab.label();
        if let Some(ssh) = self.panes.ssh_links().find(|t| t.tab_id == tab_id) {
            return Some((
                ssh.ssh_id.clone(),
                label,
                SessionKind::Ssh,
                Some(ssh.host_id.clone()),
            ));
        }
        if tab.kind == PaneKind::Terminal {
            if let Some(sid) = tab.data.session_id {
                return Some((sid.to_string(), label, SessionKind::Local, None));
            }
        }
        None
    }
}

impl Focusable for Workspace {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

/// Value carried while dragging a dock's edge handle — the position tells the
/// the drop handler which dock to resize and along which axis. See
/// [`Workspace::render_dock`].
#[derive(Clone, Copy)]
struct DockResize(labonair_panel::DockPosition);

impl Workspace {
    /// Resize the dock at `pos`, clamped by the active panel's `min_size` and
    /// the dock's own bounds, then persist.
    fn set_dock_size(
        &mut self,
        pos: labonair_panel::DockPosition,
        size: f32,
        cx: &mut Context<Self>,
    ) {
        let floor = self.dock(pos).active_panel().and_then(|p| p.min_size(cx));
        let changed = {
            let dock = self.dock_mut(pos);
            let before = dock.size();
            dock.set_size(px(size), floor);
            (f32::from(dock.size()) - f32::from(before)).abs() > 0.5
        };
        if changed {
            self.persist_docks(cx);
            cx.notify();
        }
    }

    /// Reset the dock at `pos` to its default size.
    fn reset_dock_size(&mut self, pos: labonair_panel::DockPosition, cx: &mut Context<Self>) {
        let floor = self.dock(pos).active_panel().and_then(|p| p.min_size(cx));
        let default = crate::dock::default_size(pos);
        let changed = {
            let dock = self.dock_mut(pos);
            let before = dock.size();
            dock.set_size(default, floor);
            (f32::from(dock.size()) - f32::from(before)).abs() > 0.5
        };
        if changed {
            self.persist_docks(cx);
            cx.notify();
        }
    }

    /// Render one edge dock: the active panel's body filling the dock,
    /// a 1px structural border on the workspace-facing edge, and an *overlaid*
    /// resize hit target straddling that border (no generic title/move header —
    /// panel movement lives on the status-bar button's context menu). Left/right
    /// docks are width-resizable; the bottom dock is height-resizable.
    /// Double-clicking the handle restores the default size. A zoomed dock fills
    /// its axis and drops the handle.
    fn render_dock(
        &mut self,
        pos: labonair_panel::DockPosition,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        use crate::window_corner::CornerOwner;
        use labonair_panel::DockPosition;

        let (sidebar_bg, sidebar_fg, sidebar_border) = {
            let theme = self.theme.read(cx);
            (
                theme.sidebar_bg(),
                theme.sidebar_fg(),
                theme.sidebar_border(),
            )
        };

        // Comfortable layout: a dock is a floating card like a pane — rounded,
        // rimmed, shadowed, with a gap margin on its outer sides (the pane
        // area supplies the gap on the inner side). Compact keeps the flat
        // dock with its structural border.
        let (style, tiling) = self.pane_style(cx);
        let framed = style.is_framed();
        let margins = crate::frame_insets::dock_margins(
            framed,
            tiling.gap,
            match pos {
                labonair_panel::DockPosition::Left => crate::frame_insets::DockEdge::Left,
                labonair_panel::DockPosition::Right => crate::frame_insets::DockEdge::Right,
                labonair_panel::DockPosition::Bottom => crate::frame_insets::DockEdge::Bottom,
            },
            Self::tabs_in_sidebar(cx),
        );
        let card = Palette::from_theme(self.theme.read(cx));
        let is_bottom = pos == DockPosition::Bottom;
        let integrated = Self::tabs_in_sidebar(cx)
            && self.dock(pos).active_name() == Some("tabs")
            && labonair_settings::ThemeSettings::try_get(cx)
                .is_some_and(|s| s.sidebar_style() == "integrated");
        let (size, zoomed, body) = {
            let dock = self.dock(pos);
            let body: Option<gpui::AnyElement> = dock
                .active_panel()
                .map(|handle| handle.to_any().into_any_element());
            (f32::from(dock.size()), dock.is_zoomed(), body)
        };

        // 6px transparent hit target, absolutely positioned so it does not
        // consume layout width/height; it straddles the 1px structural border.
        let handle = (!zoomed).then(|| {
            div()
                .id(SharedString::from(format!(
                    "dock-handle-{}",
                    position_slug(pos)
                )))
                .absolute()
                .when(!is_bottom, |d| {
                    d.top(px(0.0))
                        .bottom(px(0.0))
                        .w(RESIZE_HANDLE_SIZE)
                        .cursor_col_resize()
                })
                .when(is_bottom, |d| {
                    d.left(px(0.0))
                        .right(px(0.0))
                        .h(RESIZE_HANDLE_SIZE)
                        .cursor_row_resize()
                })
                .when(pos == DockPosition::Left, |d| d.right(px(-3.0)))
                .when(pos == DockPosition::Right, |d| d.left(px(-3.0)))
                .when(is_bottom, |d| d.top(px(-3.0)))
                .on_drag(DockResize(pos), |_, _, _, cx| cx.new(|_| DragGhost))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, ev: &MouseDownEvent, _w, cx| {
                        if ev.click_count >= 2 {
                            this.reset_dock_size(pos, cx);
                        }
                        cx.stop_propagation();
                    }),
                )
        });

        let strip = match pos {
            DockPosition::Left => self.dock_top_strip(CornerOwner::LeftDock, cx),
            DockPosition::Right => self.dock_top_strip(CornerOwner::RightDock, cx),
            DockPosition::Bottom => None,
        };
        let body = match (&strip, body) {
            (Some(_), Some(body)) => Some(div().flex_1().min_h_0().child(body).into_any_element()),
            (_, body) => body,
        };

        div()
            .relative()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .min_h_0()
            .when(!zoomed && !is_bottom, |d| d.w(px(size)))
            .when(!zoomed && is_bottom, |d| d.h(px(size)))
            .when(zoomed, |d| d.flex_1())
            // Side docks get their height from the row's stretch: `h_full`
            // plus the top margin would push the card into the statusbar.
            .when(is_bottom, |d| d.w_full())
            .when(!integrated, |d| {
                d.bg(if framed { card.dock_card } else { sidebar_bg })
            })
            .text_color(sidebar_fg)
            .when(framed && !integrated, |d| {
                // GPUI clips to rectangles: the inset keeps square panel
                // content inside the rounded corners (as pane bodies do).
                d.rounded(px(card.radius.lg))
                    .border_1()
                    .border_color(card.pane_line)
                    .shadow(card.pane_shadow(false))
                    // Inset only along the rounded-corner axis; the content
                    // uses the full card width (hover / active fills).
                    .when(!is_bottom, |d| d.py(px(card.radius.lg * 0.3)))
                    .when(is_bottom, |d| d.px(px(card.radius.lg * 0.3)))
                    .ml(px(margins.left))
                    .mr(px(margins.right))
                    .mt(px(margins.top))
                    .mb(px(margins.bottom))
            })
            .when(!framed && !integrated && pos == DockPosition::Left, |d| {
                d.border_r_1().border_color(sidebar_border)
            })
            .when(!framed && pos == DockPosition::Right, |d| {
                d.border_l_1().border_color(sidebar_border)
            })
            .when(!framed && is_bottom, |d| {
                d.border_t_1().border_color(sidebar_border)
            })
            .children(strip)
            .children(body)
            .children(handle)
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _span =
            tracing::trace_span!(target: "labonair::perf", "render", view = "workspace").entered();
        self.apply_pending_shared_state(window, cx);
        self.drain_editor_git_actions(cx);
        // keep `labonair-settings`'s active project root in sync
        // with the explicit workspace identity (cheap no-op unless it
        // changed — see the method doc).
        // Drain host-manager connect requests here — `connect_host` needs a
        // `&mut Window` and `cx.subscribe` does not provide one.
        if !self.pending_connect.is_empty() {
            for host_id in std::mem::take(&mut self.pending_connect) {
                let _ = self.connect_host(host_id, window, cx);
            }
        }
        if !self.pending_mcp.is_empty() {
            for op in std::mem::take(&mut self.pending_mcp) {
                match op {
                    McpTabOp::Open {
                        request_id,
                        host_id,
                    } => self.mcp_open_tab(request_id, host_id, window, cx),
                    McpTabOp::Close {
                        request_id,
                        session_id,
                    } => self.mcp_close_tab(request_id, session_id, window, cx),
                }
            }
        }
        if !self.pending_sftp.is_empty() {
            for host_id in std::mem::take(&mut self.pending_sftp) {
                self.open_sftp_tab(host_id, window, cx);
            }
        }
        if !self.pending_open.is_empty() {
            for open in std::mem::take(&mut self.pending_open) {
                match open {
                    PendingOpen::RemoteEdit {
                        session_id,
                        remote_path,
                        host_id,
                        temp_path,
                        opened,
                    } => {
                        self.open_remote_edit(
                            session_id,
                            remote_path,
                            host_id,
                            temp_path,
                            window,
                            cx,
                        );
                        complete_remote_edit_open(&opened);
                    }
                }
            }
        }
        // A failed connection overlay on the active tab also takes focus so
        // Enter can retry it.
        let active_failed = self
            .tabs
            .read(cx)
            .active()
            .map(|a| a.id)
            .and_then(|id| {
                self.panes
                    .ssh_links()
                    .find(|t| t.tab_id == id)
                    .map(|t| t.ssh_id.clone())
                    .or_else(|| self.panes.sftp(id).map(|s| s.session_id.clone()))
            })
            .and_then(|sid| {
                self.ssh_store(cx)
                    .read(cx)
                    .get(&sid)
                    .map(|e| e.state == ConnectionState::Error)
            })
            .unwrap_or(false);
        let want_prompt = self.ssh_connect.read(cx).has_prompt() || active_failed;
        if want_prompt && !self.prompt_shown {
            window.focus(self.ssh_connect.read(cx).focus_handle());
        }
        self.prompt_shown = want_prompt;

        self.update_corner(window, cx);
        let content = self.render_content(window, cx);
        let confirm = self
            .close_prompt()
            .map(|target| self.render_confirm(target, cx).into_any_element());
        let quit_confirm = self
            .pending_quit
            .is_some()
            .then(|| self.render_quit_confirm(cx).into_any_element());
        let host_confirm = self.render_host_confirmation(cx);
        let trust_prompt = self.render_project_trust(window, cx);
        self.tick_menus(window, cx);
        let context_menu = self
            .context_menu
            .mounted()
            .map(|(&(id, pos), closing)| (id, pos, closing))
            .map(|(id, pos, closing)| {
                self.render_context_menu(id, pos, closing, cx)
                    .into_any_element()
            });
        let new_tab_menu = self
            .new_tab_menu
            .mounted()
            .map(|(&pos, closing)| (pos, closing))
            .map(|(pos, closing)| {
                self.render_new_tab_menu(pos, closing, cx)
                    .into_any_element()
            });
        let tab_hover = self.render_tab_hover(cx);
        let spaces_menu = self
            .spaces_menu
            .mounted()
            .map(|(&pos, closing)| (pos, closing))
            .map(|(pos, closing)| self.render_spaces_popover(pos, closing, cx));
        let space_actions_menu = self
            .space_actions_menu
            .mounted()
            .map(|(&(id, pos), closing)| (id, pos, closing))
            .map(|(id, pos, closing)| self.render_space_actions_menu(id, pos, closing, cx));
        let new_space_menu = self
            .new_space_menu
            .mounted()
            .map(|(&pos, closing)| (pos, closing))
            .map(|(pos, closing)| self.render_new_space_menu(pos, closing, cx));

        // The three edge docks and the drag-to-resize handler compose here, so the shell only
        // has to `.child(workspace.clone())`.
        use labonair_panel::DockPosition;
        let left_dock = self.render_dock_slot(DockPosition::Left, window, cx);
        let right_dock = self.render_dock_slot(DockPosition::Right, window, cx);
        let bottom_dock = self.render_dock_slot(DockPosition::Bottom, window, cx);
        let center = div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .child(div().flex_1().min_h_0().min_w_0().child(content))
            .children(bottom_dock);
        // The docks' outer margin is part of the area the drag is measured in.
        let dock_gap = {
            let (style, tiling) = self.pane_style(cx);
            if style.is_framed() {
                tiling.gap
            } else {
                0.0
            }
        };
        let docked = div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_row()
            .children(left_dock)
            .child(center)
            .children(right_dock)
            .on_drag_move(
                cx.listener(move |this, ev: &DragMoveEvent<DockResize>, _window, cx| {
                    let pos = ev.drag(cx).0;
                    let b = ev.bounds;
                    let p = ev.event.position;
                    let size = match pos {
                        DockPosition::Left => f32::from(p.x - b.origin.x) - dock_gap,
                        DockPosition::Right => {
                            f32::from(b.origin.x + b.size.width - p.x) - dock_gap
                        }
                        DockPosition::Bottom => {
                            f32::from(b.origin.y + b.size.height - p.y) - dock_gap
                        }
                    };
                    this.set_dock_size(pos, size, cx);
                }),
            );

        div()
            .track_focus(&self.focus_handle)
            .key_context("Workspace")
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .on_key_down(cx.listener(Self::on_key_down))
            .capture_key_down(cx.listener(Self::cancel_drag_on_escape))
            .child(docked)
            .children(confirm)
            .children(quit_confirm)
            .children(host_confirm)
            .children(context_menu)
            .children(new_tab_menu)
            .children(tab_hover)
            .children(spaces_menu)
            .children(space_actions_menu)
            .children(new_space_menu)
            .children(trust_prompt)
    }
}

impl Workspace {
    fn on_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        if self.pending_quit.is_some() && ks.key == "escape" {
            self.cancel_quit(window, cx);
            cx.stop_propagation();
        } else if self.pending_host_confirmation.is_some() && ks.key == "escape" {
            self.cancel_host_confirmation(window, cx);
            cx.stop_propagation();
        } else if self.close_prompt().is_some() && ks.key == "escape" {
            self.cancel_pending_close(window, cx);
            cx.stop_propagation();
        }
    }
}

/// POSIX single-quote a path for a `cd` command (breadcrumb navigation).
pub(crate) fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// The command context a pane of `kind` offers.
fn command_context(kind: PaneKind, is_ssh: bool) -> Option<labonair_commands_core::CommandContext> {
    use labonair_commands_core::CommandContext as Context;
    Some(match kind {
        PaneKind::Terminal if is_ssh => Context::SshTerminal,
        PaneKind::Terminal => Context::Terminal,
        PaneKind::Editor => Context::Editor,
        PaneKind::Diff => Context::Diff,
        PaneKind::Sftp => Context::Sftp,
        PaneKind::GitGraph | PaneKind::Onboarding => return None,
    })
}

/// Bridges [`Workspace`] to the `labonair-command-palette` view's
/// [`PaletteWorkspace`](labonair_command_palette_core::PaletteWorkspace) contract
/// Both accessors mirror what the palette view read
/// directly from `Workspace` before the split.
impl labonair_command_palette_core::PaletteWorkspace for Workspace {
    fn palette_active_context(&self, cx: &App) -> Option<labonair_commands_core::CommandContext> {
        self.active_context(cx)
    }

    fn palette_tab_rows(&self, cx: &App) -> Vec<labonair_command_palette_core::PaletteTabRow> {
        self.tabs
            .read(cx)
            .tabs()
            .iter()
            .map(|t| labonair_command_palette_core::PaletteTabRow {
                id: crate::command_exec::tab_public(t.shared_id),
                label: t.label(),
                kind_title: t.kind.default_title().to_string(),
                is_ssh: self.panes.ssh_links().any(|s| s.tab_id == t.id),
            })
            .collect()
    }
}

#[cfg(all(test, unix))]
mod command_test_support;
#[cfg(all(test, unix))]
mod terminal_command_tests;
#[cfg(all(test, unix))]
mod test_fixture;
#[cfg(all(test, unix))]
mod workspace_tests;

#[cfg(test)]
mod tests {
    #[test]
    fn local_terminal_path_exposes_the_running_labonair_binary() {
        let configured = vec![("PATH".into(), "/custom/bin".into())];
        let environment = super::local_terminal_environment(configured);
        let binary_dir = std::env::current_exe()
            .expect("test executable path")
            .parent()
            .expect("test executable directory")
            .to_string_lossy()
            .into_owned();
        assert_eq!(
            environment
                .iter()
                .find(|(key, _)| key == "LABONAIR_BIN_DIR")
                .map(|(_, value)| value.as_str()),
            Some(binary_dir.as_str())
        );
        let expected_path = format!("{binary_dir}:/custom/bin");
        assert_eq!(
            environment
                .iter()
                .find(|(key, _)| key == "PATH")
                .map(|(_, value)| value.as_str()),
            Some(expected_path.as_str())
        );
    }

    #[test]
    fn attached_panes_get_the_current_emulator_settings() {
        let config = labonair_terminal::EmulatorConfig {
            scrollback: 1_234,
            cursor_shape: labonair_terminal::CursorShape::Beam,
            cursor_blink: true,
            force_cursor_style: true,
            word_separators: " .".into(),
        };
        let options = super::emulator_session_options(config.clone());
        assert_eq!(options.emulator_config(), config);
    }

    #[test]
    fn reattaching_never_keeps_less_history_than_the_host_replays() {
        let depth = |configured, host| {
            let config = labonair_terminal::EmulatorConfig {
                scrollback: configured,
                ..Default::default()
            };
            super::adopted_session_options(config, host).scrollback
        };
        let default = labonair_terminal::DEFAULT_SCROLLBACK_LINES;
        assert_eq!(depth(1_000, 50_000), Some(50_000));
        assert_eq!(depth(80_000, 5_000), Some(80_000));
        assert_eq!(depth(1_000, 5_000), Some(default));
    }

    use super::{
        decode_local_file_uri, editor_tab_diagnostic_status, editor_tab_git_status,
        is_supported_external_document_link, relative_path_under_root, shell_quote,
        ssh_route_title, TabDiagnosticStatus, TabGitStatus,
    };
    use labonair_editor::language_services::{
        Diagnostic, DiagnosticSeverity, LanguageServerId, LspPosition, LspRange,
    };
    use labonair_editor::{GitGutterSnapshot, GitGutterState, GitHunk, GitHunkStatus, Revision};
    use std::path::Path;

    fn git_hunk(status: GitHunkStatus) -> GitHunk {
        GitHunk {
            id: "hunk".into(),
            status,
            header: "@@ -1 +1 @@".into(),
            old_start: 1,
            old_lines: 1,
            new_start: 1,
            new_lines: 1,
            changed_lines: Vec::new(),
            patch: String::new(),
            inline_decorations: Vec::new(),
        }
    }

    #[test]
    fn editor_tab_git_status_requires_a_current_snapshot_and_summarizes_hunks() {
        let revision = Revision::new(1);
        let mut snapshot = GitGutterSnapshot::empty("src/lib.rs", revision);
        snapshot.state = GitGutterState::Ready;
        snapshot.hunks = vec![git_hunk(GitHunkStatus::Added)];
        assert_eq!(
            editor_tab_git_status(&snapshot, revision, "src/lib.rs"),
            Some(TabGitStatus::Added)
        );

        snapshot.hunks.push(git_hunk(GitHunkStatus::Deleted));
        assert_eq!(
            editor_tab_git_status(&snapshot, revision, "src/lib.rs"),
            Some(TabGitStatus::Modified)
        );
        assert_eq!(
            editor_tab_git_status(&snapshot, Revision::new(2), "src/lib.rs"),
            None
        );
    }

    #[test]
    fn editor_tab_diagnostic_status_prefers_errors_then_warnings() {
        let diagnostic = |severity| Diagnostic {
            range: LspRange {
                start: LspPosition {
                    line: 0,
                    character: 0,
                },
                end: LspPosition {
                    line: 0,
                    character: 1,
                },
            },
            severity,
            message: "diagnostic".into(),
            source: LanguageServerId::new("test"),
            code: None,
        };

        assert_eq!(
            editor_tab_diagnostic_status(&[diagnostic(DiagnosticSeverity::Warning)]),
            Some(TabDiagnosticStatus::Warning)
        );
        assert_eq!(
            editor_tab_diagnostic_status(&[
                diagnostic(DiagnosticSeverity::Warning),
                diagnostic(DiagnosticSeverity::Error),
            ]),
            Some(TabDiagnosticStatus::Error)
        );
        assert_eq!(
            editor_tab_diagnostic_status(&[diagnostic(DiagnosticSeverity::Information)]),
            None
        );
    }

    #[test]
    fn tab_file_relative_path_requires_a_path_inside_the_project_root() {
        assert_eq!(
            relative_path_under_root(Path::new("/repo/src/main.rs"), Path::new("/repo")),
            Some("src/main.rs".to_string())
        );
        assert_eq!(
            relative_path_under_root(Path::new("/other/main.rs"), Path::new("/repo")),
            None
        );
        assert_eq!(
            relative_path_under_root(Path::new("/repo/../other/main.rs"), Path::new("/repo")),
            None
        );
    }

    #[test]
    fn language_server_file_uri_decodes_local_paths() {
        assert_eq!(
            decode_local_file_uri("file:///repo/src/my%20file.rs").unwrap(),
            Path::new("/repo/src/my file.rs")
        );
        assert_eq!(
            decode_local_file_uri("file://localhost/repo/src/file.rs").unwrap(),
            Path::new("/repo/src/file.rs")
        );
        assert!(decode_local_file_uri("https://example.test/file.rs").is_err());
        assert!(decode_local_file_uri("file://remote-host/repo/file.rs").is_err());
        assert!(decode_local_file_uri("file:///repo/bad%2.rs").is_err());
    }

    #[test]
    fn document_link_external_schemes_are_allowlisted() {
        assert!(is_supported_external_document_link(
            "https://example.test/path"
        ));
        assert!(is_supported_external_document_link(
            "HTTP://example.test/path"
        ));
        assert!(is_supported_external_document_link(
            "mailto:dev@example.test"
        ));
        assert!(!is_supported_external_document_link("javascript:alert(1)"));
        assert!(!is_supported_external_document_link(
            "https:///missing-host"
        ));
        assert!(!is_supported_external_document_link(
            "https://example.test/a b"
        ));
    }

    #[test]
    fn shell_quote_wraps_and_escapes() {
        assert_eq!(shell_quote("/a/b"), "'/a/b'");
        assert_eq!(shell_quote("/it's here"), "'/it'\\''s here'");
    }

    #[test]
    fn ssh_route_title_annotates_jump_route() {
        let r = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(ssh_route_title("prod-web", &[]), "prod-web");
        assert_eq!(
            ssh_route_title("prod-web", &r(&["a"])),
            "prod-web  \u{21e2} a"
        );
        assert_eq!(
            ssh_route_title("prod-web", &r(&["a", "b"])),
            "prod-web  \u{21e2} a \u{203a} b"
        );
        assert_eq!(
            ssh_route_title("prod-web", &r(&["a", "b", "c"])),
            "prod-web  \u{21e2} 3 hops"
        );
    }
}
