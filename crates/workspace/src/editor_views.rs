// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! `Workspace` behavior for Editor tabs: opening files and document links,
//! building and watching `EditorView`s, editor Git review actions and the tab
//! markers derived from editor state.

use crate::git_diff_commands::working_tree_diff_request;
use crate::pane_kind::PaneKind;
use crate::project_search::root_safe_path;
use crate::tabs::{TabData, TabDiagnosticStatus, TabGitStatus};
use crate::{EditorCommandDispatchResult, Workspace};
use gpui::AppContext as _;
use gpui::{App, Context, Entity, Window};
use labonair_commands_core::{CommandError, CommandId, CommandTarget};
use labonair_editor::{
    FileFinderCandidate, GitGutterSnapshot, GitGutterState, GitHunkStatus, Revision,
};
use labonair_editor_ui::{EditorEvent, EditorView};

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

impl Workspace {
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

    pub(crate) fn new_editor_view(
        &mut self,
        tab_id: u64,
        cx: &mut Context<Self>,
    ) -> Entity<EditorView> {
        let theme = self.theme.clone();
        let bridge = self.editor_services.git_bridge.clone();
        let language_services = self.editor_services.language_services.clone();
        let space_id = self
            .tabs
            .read(cx)
            .get(tab_id)
            .map(|tab| tab.space_id)
            .unwrap_or_else(|| self.spaces.read(cx).active_id());
        let diagnostics = self
            .editor_services
            .diagnostics
            .entry(space_id)
            .or_default()
            .clone();
        let workspace = cx.entity();
        let language_servers = self.editor_services.language_servers.clone();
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
    pub(crate) fn drain_editor_git_actions(&mut self, cx: &mut Context<Self>) {
        for queued in self.editor_services.git_bridge.take_review_actions() {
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
                    if this.editor_services.git_bridge.context() != context {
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

    pub(crate) fn watch_editor(
        &self,
        tab_id: u64,
        view: &Entity<EditorView>,
        cx: &mut Context<Self>,
    ) {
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

    pub(crate) fn refresh_unsaved_markers(&mut self, slot: u64, cx: &mut Context<Self>) {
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
}

#[cfg(test)]
mod tests {
    use super::*;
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
}
