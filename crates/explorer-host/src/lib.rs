// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Explorer host contract and shared file-interaction value types.
//!
//! The sidebar file explorer lives in `labonair-panel-explorer`. It needs to
//! open files, open terminals, and open previews, and it needs to know which
//! file the host currently has focused (for auto-reveal). Those are the only
//! things it needs from the surrounding application.
//!
//! Before this crate existed, `labonair-panel-explorer` held an
//! `Entity<Workspace>` and called Workspace methods directly, which coupled a
//! panel to the whole workspace feature. [`ExplorerHost`] replaces that entity
//! with a narrow set of injected callbacks. The composition root builds the
//! host from the active Workspace; Explorer never sees Workspace state.
//!
//! [`DraggedPaths`] / [`quote_paths`] / [`shell_quote`] and
//! [`is_previewable`] / [`PREVIEW_EXTENSIONS`] are plain value types shared by
//! the Explorer panel and the terminal / preview views. They moved here so
//! neither side has to depend on the other.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::{future::Future, pin::Pin};

use gpui::{App, Window};

type OpenFileFn = Rc<dyn Fn(String, bool, &mut Window, &mut App)>;
type OpenTerminalFn = Rc<dyn Fn(String, &mut Window, &mut App)>;
type OpenPreviewFn = Rc<dyn Fn(String, &mut Window, &mut App)>;
type OpenRemoteFileFn = Rc<dyn Fn(String, String, &mut Window, &mut App)>;
type RemoteTerminalFn = Rc<dyn Fn(String, String, &mut Window, &mut App) -> Result<(), String>>;
type RemoteTerminalOpenFn = Rc<dyn Fn(&str, &App) -> bool>;
type ActiveFilePathFn = Rc<dyn Fn(&App) -> Option<String>>;
type FollowStateFn = Rc<dyn Fn(&App) -> bool>;
type ToggleFollowFn = Rc<dyn Fn(&mut App)>;
type RemoteSessionFn = Rc<dyn Fn(String, &App) -> Option<String>>;

/// A future returned by the Explorer's remote-directory contract.
pub type RemoteExplorerFuture<T> =
    Pin<Box<dyn Future<Output = Result<T, String>> + Send + 'static>>;

/// Transport-neutral metadata needed to render a remote Explorer directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteExplorerEntry {
    pub name: String,
    pub path: String,
    pub size: u64,
    pub modified_at: i64,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub symlink_target: Option<String>,
    pub permissions: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteExplorerTarget {
    pub host_id: String,
    pub session_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExplorerRootTarget {
    pub path: String,
    pub remote: Option<RemoteExplorerTarget>,
}

impl ExplorerRootTarget {
    pub fn local(path: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            remote: None,
        }
    }
}

/// Remote filesystem operations required by the Explorer panel.
///
/// Concrete SSH/SFTP services are composed by `labonair-shell` and injected
/// through this contract. The Explorer does not know the transport, session
/// handle type, authentication model, or backend error type.
pub trait RemoteExplorerService: Send + Sync {
    fn read_dir(
        &self,
        session_id: String,
        path: String,
    ) -> RemoteExplorerFuture<Vec<RemoteExplorerEntry>>;

    /// Create an empty file or a directory at `path`.
    fn create(&self, session_id: String, path: String, is_dir: bool) -> RemoteExplorerFuture<()>;

    fn rename(&self, session_id: String, from: String, to: String) -> RemoteExplorerFuture<()>;

    /// Delete a file or a directory (recursively).
    fn delete(&self, session_id: String, path: String) -> RemoteExplorerFuture<()>;
}

fn unavailable<T: Send + 'static>() -> RemoteExplorerFuture<T> {
    Box::pin(async { Err("The remote Explorer service is unavailable.".to_string()) })
}

struct DisconnectedRemoteExplorer;

impl RemoteExplorerService for DisconnectedRemoteExplorer {
    fn read_dir(
        &self,
        _session_id: String,
        _path: String,
    ) -> RemoteExplorerFuture<Vec<RemoteExplorerEntry>> {
        unavailable()
    }

    fn create(&self, _: String, _: String, _: bool) -> RemoteExplorerFuture<()> {
        unavailable()
    }

    fn rename(&self, _: String, _: String, _: String) -> RemoteExplorerFuture<()> {
        unavailable()
    }

    fn delete(&self, _: String, _: String) -> RemoteExplorerFuture<()> {
        unavailable()
    }
}

/// Narrow composition contract between the Explorer panel and its host.
///
/// The host (normally the active Workspace) owns tab and pane creation and
/// decides how each intent is fulfilled. Explorer only expresses intent.
#[derive(Clone)]
pub struct ExplorerHost {
    open_file: OpenFileFn,
    open_terminal_in: OpenTerminalFn,
    open_preview: OpenPreviewFn,
    active_file_path: ActiveFilePathFn,
    remote: Arc<dyn RemoteExplorerService>,
    open_remote_file: Option<OpenRemoteFileFn>,
    remote_terminal: Option<(RemoteTerminalFn, RemoteTerminalOpenFn)>,
    remote_session: Option<RemoteSessionFn>,
    follow: Option<(FollowStateFn, ToggleFollowFn)>,
}

impl ExplorerHost {
    /// Build a host from its four intent callbacks. The composition root wires
    /// these to the active Workspace entity.
    pub fn new(
        open_file: impl Fn(String, bool, &mut Window, &mut App) + 'static,
        open_terminal_in: impl Fn(String, &mut Window, &mut App) + 'static,
        open_preview: impl Fn(String, &mut Window, &mut App) + 'static,
        active_file_path: impl Fn(&App) -> Option<String> + 'static,
    ) -> Self {
        Self::with_remote_service(
            open_file,
            open_terminal_in,
            open_preview,
            active_file_path,
            Arc::new(DisconnectedRemoteExplorer),
        )
    }

    /// Build a host with the concrete remote-directory adapter supplied by
    /// the composition root.
    pub fn with_remote_service(
        open_file: impl Fn(String, bool, &mut Window, &mut App) + 'static,
        open_terminal_in: impl Fn(String, &mut Window, &mut App) + 'static,
        open_preview: impl Fn(String, &mut Window, &mut App) + 'static,
        active_file_path: impl Fn(&App) -> Option<String> + 'static,
        remote: Arc<dyn RemoteExplorerService>,
    ) -> Self {
        Self {
            open_file: Rc::new(open_file),
            open_terminal_in: Rc::new(open_terminal_in),
            open_preview: Rc::new(open_preview),
            active_file_path: Rc::new(active_file_path),
            remote,
            open_remote_file: None,
            remote_terminal: None,
            remote_session: None,
            follow: None,
        }
    }

    /// Wire how a file of a remote (SSH) Explorer root is opened:
    /// `(ssh session id, remote path)`.
    pub fn with_open_remote_file(
        mut self,
        open: impl Fn(String, String, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.open_remote_file = Some(Rc::new(open));
        self
    }

    /// Open `path` of the SSH session `ssh_id` in an editor tab. Returns
    /// `false` when the host has no remote-open wiring.
    pub fn open_remote_file(
        &self,
        ssh_id: String,
        path: String,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        match &self.open_remote_file {
            Some(open) => {
                open(ssh_id, path, window, cx);
                true
            }
            None => false,
        }
    }

    /// Wire "open a terminal here" for a remote root: `open(host id, remote
    /// dir)` and `is_open(host id)`, whether a connected terminal of that host
    /// exists (the action then reveals it instead of opening a new one).
    pub fn with_remote_terminal(
        mut self,
        open: impl Fn(String, String, &mut Window, &mut App) -> Result<(), String> + 'static,
        is_open: impl Fn(&str, &App) -> bool + 'static,
    ) -> Self {
        self.remote_terminal = Some((Rc::new(open), Rc::new(is_open)));
        self
    }

    pub fn with_remote_session(
        mut self,
        resolve: impl Fn(String, &App) -> Option<String> + 'static,
    ) -> Self {
        self.remote_session = Some(Rc::new(resolve));
        self
    }

    pub fn remote_session_for_host(&self, host_id: &str, cx: &App) -> Option<String> {
        self.remote_session
            .as_ref()
            .and_then(|resolve| resolve(host_id.to_string(), cx))
    }

    /// Whether a connected terminal of `host_id` already exists.
    pub fn has_remote_terminal(&self, host_id: &str, cx: &App) -> bool {
        self.remote_terminal
            .as_ref()
            .is_some_and(|(_, is_open)| is_open(host_id, cx))
    }

    /// Put a shell of `host_id` into `dir`. `None` when the host has no
    /// remote-terminal wiring.
    pub fn open_remote_terminal(
        &self,
        host_id: String,
        dir: String,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Result<(), String>> {
        let (open, _) = self.remote_terminal.as_ref()?;
        Some(open(host_id, dir, window, cx))
    }

    /// Wire the per-pane "follow the pane's cwd" switch shown in the toolbar.
    pub fn with_follow(
        mut self,
        state: impl Fn(&App) -> bool + 'static,
        toggle: impl Fn(&mut App) + 'static,
    ) -> Self {
        self.follow = Some((Rc::new(state), Rc::new(toggle)));
        self
    }

    /// Whether the Explorer follows the focused pane; `None` when the host
    /// has no such switch.
    pub fn follows(&self, cx: &App) -> Option<bool> {
        self.follow.as_ref().map(|(state, _)| state(cx))
    }

    pub fn toggle_follow(&self, cx: &mut App) {
        if let Some((_, toggle)) = &self.follow {
            toggle(cx);
        }
    }

    /// A host that does nothing. Useful for headless views and tests that
    /// never exercise the open intents.
    pub fn disconnected() -> Self {
        Self::new(|_, _, _, _| {}, |_, _, _| {}, |_, _, _| {}, |_| None)
    }

    /// Open `path` in an editor tab. `peek` requests a transient preview tab
    /// rather than a permanent one.
    pub fn open_file(&self, path: String, peek: bool, window: &mut Window, cx: &mut App) {
        (self.open_file)(path, peek, window, cx);
    }

    /// Open a terminal tab rooted at `cwd`.
    pub fn open_terminal_in(&self, cwd: String, window: &mut Window, cx: &mut App) {
        (self.open_terminal_in)(cwd, window, cx);
    }

    /// Open `target` (a local path or URL) in a preview tab.
    pub fn open_preview(&self, target: String, window: &mut Window, cx: &mut App) {
        (self.open_preview)(target, window, cx);
    }

    /// The file path of the host's active editor, if any. Drives Explorer
    /// auto-reveal.
    pub fn active_file_path(&self, cx: &App) -> Option<String> {
        (self.active_file_path)(cx)
    }

    /// Return the injected remote-directory service for an SSH-backed root.
    pub fn remote_service(&self) -> Arc<dyn RemoteExplorerService> {
        self.remote.clone()
    }
}

/// Payload of an in-tree drag. Pure-data drag, mirroring the
/// reference `explorerDrag` module singleton — carries the selected paths from
/// an explorer row to a drop target (a folder in the same tree, or a terminal
/// pane which inserts the quoted path).
#[derive(Clone)]
pub struct DraggedPaths {
    pub paths: Vec<PathBuf>,
}

/// Shell-quote a single path for insertion into a terminal (single-quote wrap
/// unless it is entirely "safe" characters).
pub fn shell_quote(path: &Path) -> String {
    let s = path.to_string_lossy();
    let safe = !s.is_empty()
        && s.chars()
            .all(|c| c.is_alphanumeric() || "-_./=:@%+,".contains(c));
    if safe {
        s.into_owned()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

/// Space-joined shell-quoted paths (drag-into-terminal payload).
pub fn quote_paths(paths: &[PathBuf]) -> String {
    paths
        .iter()
        .map(|p| shell_quote(p))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Extensions the explorer offers "Open in Preview" for, including the
/// markdown, image, and delimited-table kinds the native pane can render.
pub const PREVIEW_EXTENSIONS: &[&str] = &[
    "html", "htm", "png", "jpg", "jpeg", "gif", "webp", "svg", "pdf", "bmp", "ico", "md",
    "markdown", "txt", "text", "csv", "tsv", "ssv", "psv",
];

/// Whether `path` is something the preview tab knows how to open.
pub fn is_previewable(path: &str) -> bool {
    let bare = match path.split_once("://") {
        Some((_, rest)) => rest,
        None => path,
    };
    Path::new(bare)
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .is_some_and(|e| PREVIEW_EXTENSIONS.contains(&e.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_quote_wraps_unsafe_only() {
        assert_eq!(
            shell_quote(Path::new("/home/me/file.txt")),
            "/home/me/file.txt"
        );
        assert_eq!(
            shell_quote(Path::new("/home/me/my file.txt")),
            "'/home/me/my file.txt'"
        );
        assert_eq!(shell_quote(Path::new("/a/it's")), "'/a/it'\\''s'");
    }

    #[test]
    fn quote_paths_joins_and_wraps() {
        assert_eq!(
            quote_paths(&[PathBuf::from("/a/b"), PathBuf::from("/c d")]),
            "/a/b '/c d'"
        );
    }

    #[test]
    fn is_previewable_matches_known_extensions() {
        assert!(is_previewable("/x/report.md"));
        assert!(is_previewable("/x/pic.PNG"));
        assert!(is_previewable("/x/data.csv"));
        assert!(is_previewable("https://example.com/a.html"));
        assert!(!is_previewable("/x/main.rs"));
        assert!(!is_previewable("/x/Makefile"));
    }

    #[gpui::test]
    fn host_forwards_active_file_path(cx: &mut gpui::TestAppContext) {
        let host = ExplorerHost::new(
            |_, _, _, _| {},
            |_, _, _| {},
            |_, _, _| {},
            |_| Some("/tmp/active.rs".to_string()),
        );
        cx.update(|cx| {
            assert_eq!(host.active_file_path(cx).as_deref(), Some("/tmp/active.rs"));
        });

        let disconnected = ExplorerHost::disconnected();
        cx.update(|cx| assert_eq!(disconnected.active_file_path(cx), None));
    }
}
