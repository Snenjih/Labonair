// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Workspace-owned Git and Diff commands.

use std::rc::Rc;
use std::sync::Arc;

use gpui::{App, AppContext as _, Context, Entity, Task};
use labonair_commands::{Commands, Handler};
use labonair_commands_core::{
    Access, Actor, ArgKind, ArgSemantics, ArgSpec, CommandContext, CommandDescriptor, CommandError,
    CommandIcon, CommandId, CommandRegistryError, ResultSchema, Scope,
};
use labonair_git::GitService;

use crate::command_ids;
use crate::pane_kind::PaneKind;
use crate::{TabData, Workspace, WorkspaceEvent};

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
pub(crate) async fn working_tree_diff_request(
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

fn descriptor(id: CommandId, title: &str, section: &str) -> CommandDescriptor {
    CommandDescriptor::new(id, title, section)
        .with_access(Access::Change)
        .with_scope(Scope::App)
        .with_result(ResultSchema::none())
}

fn editor_descriptor(id: CommandId, title: &str, section: &str) -> CommandDescriptor {
    descriptor(id, title, section).with_contexts(&[CommandContext::Editor])
}

fn host_arg() -> ArgSpec {
    ArgSpec {
        semantics: ArgSemantics::HostId,
        ..ArgSpec::optional("host", ArgKind::String, "SSH host for a remote repository")
    }
}

fn repo_arg() -> ArgSpec {
    ArgSpec::optional(
        "repo",
        ArgKind::String,
        "Absolute repository path; defaults to the active project root",
    )
}

fn git_descriptor(id: CommandId, title: &str, section: &str) -> CommandDescriptor {
    descriptor(id, title, section)
        .with_arg(repo_arg())
        .with_arg(host_arg())
}

fn diff_descriptor(
    id: CommandId,
    title: &str,
    binding: Option<&str>,
    host_bound: bool,
) -> CommandDescriptor {
    let descriptor = descriptor(id, title, "Diff").with_contexts(&[CommandContext::Diff]);
    let mut descriptor = if host_bound {
        descriptor.with_arg(host_arg())
    } else {
        descriptor
    };
    if let Some(binding) = binding {
        descriptor = descriptor.with_default_binding(binding, Some(CommandContext::Diff));
    }
    descriptor
}

/// The workspace commands that open and operate on Project Diff.
pub(crate) fn command_descriptors() -> Vec<CommandDescriptor> {
    vec![
        git_descriptor(
            command_ids::GIT_VIEW_UNCOMMITTED_CHANGES,
            "Git: View Uncommitted Changes",
            "Source Control",
        )
        .with_arg(ArgSpec::optional(
            "path",
            ArgKind::String,
            "Repository-relative path to select",
        ))
        .with_search_terms(&["git status", "working tree"])
        .with_icon(CommandIcon::GitBranch),
        git_descriptor(
            command_ids::GIT_VIEW_UNSTAGED_CHANGES,
            "Git: View Unstaged Changes",
            "Source Control",
        )
        .with_arg(ArgSpec::optional(
            "path",
            ArgKind::String,
            "Repository-relative path to select",
        ))
        .with_search_terms(&["unstaged changes", "working tree"])
        .with_icon(CommandIcon::GitBranch),
        git_descriptor(
            command_ids::GIT_VIEW_STAGED_CHANGES,
            "Git: View Staged Changes",
            "Source Control",
        )
        .with_arg(ArgSpec::optional(
            "path",
            ArgKind::String,
            "Repository-relative path to select",
        ))
        .with_search_terms(&["staged changes", "git index"])
        .with_icon(CommandIcon::GitBranch),
        editor_descriptor(
            command_ids::EDITOR_SELECT_FOR_COMPARE,
            "Editor: Select File for Compare",
            "Editor",
        ),
        editor_descriptor(
            command_ids::EDITOR_COMPARE_WITH_SELECTED,
            "Editor: Compare File with Selected",
            "Editor",
        ),
        editor_descriptor(
            command_ids::EDITOR_DIFF_CLIPBOARD_WITH_SELECTION,
            "Editor: Compare Clipboard with Selection",
            "Editor",
        ),
        git_descriptor(command_ids::GIT_DIFF, "Git: Diff", "Source Control")
            .with_icon(CommandIcon::GitBranch),
        git_descriptor(
            command_ids::GIT_TOGGLE_DIFF_BASE,
            "Git: Toggle Diff Base",
            "Source Control",
        )
        .with_search_terms(&["diff base", "compare target"])
        .with_icon(CommandIcon::GitBranch),
        git_descriptor(
            command_ids::GIT_DIFF_BRANCH,
            "Git: Changes Since Default Branch",
            "Source Control",
        )
        .with_search_terms(&["branch diff", "default branch", "changes from main"])
        .with_icon(CommandIcon::GitBranch),
        git_descriptor(
            command_ids::GIT_OPEN_FILE_DIFF,
            "Git: Open File Diff",
            "Source Control",
        )
        .with_contexts(&[CommandContext::Editor])
        .with_icon(CommandIcon::GitBranch),
        diff_descriptor(
            command_ids::EDITOR_GO_TO_HUNK,
            "Diff: Go to Next Hunk",
            Some("cmd-f8"),
            false,
        ),
        diff_descriptor(
            command_ids::EDITOR_GO_TO_PREVIOUS_HUNK,
            "Diff: Go to Previous Hunk",
            Some("cmd-shift-f8"),
            false,
        ),
        diff_descriptor(
            command_ids::GIT_TOGGLE_STAGED,
            "Diff: Toggle Hunk Staged",
            Some("cmd-alt-y"),
            true,
        ),
        diff_descriptor(
            command_ids::GIT_STAGE_AND_NEXT,
            "Diff: Stage Hunk and Go to Next",
            Some("cmd-y"),
            true,
        ),
        diff_descriptor(
            command_ids::GIT_UNSTAGE_AND_NEXT,
            "Diff: Unstage Hunk and Go to Next",
            None,
            true,
        ),
        diff_descriptor(
            command_ids::GIT_RESTORE_AND_NEXT,
            "Diff: Restore Hunk and Go to Next",
            Some("cmd-alt-z"),
            true,
        ),
        diff_descriptor(
            command_ids::GIT_COPY_SELECTION,
            "Diff: Copy Selected Lines",
            Some("cmd-c"),
            false,
        ),
        diff_descriptor(
            command_ids::GIT_UNDO_RESTORE,
            "Diff: Undo Restore Hunk",
            Some("cmd-z"),
            true,
        ),
        diff_descriptor(
            command_ids::EDITOR_TOGGLE_SPLIT_DIFF,
            "Diff: Toggle Split View",
            None,
            false,
        ),
        labonair_git::command_provider::open_commit_diff_descriptor(),
        labonair_git::command_provider::open_stash_diff_descriptor(),
        labonair_git::command_provider::open_branch_diff_descriptor(),
    ]
}

#[derive(Clone, Debug)]
pub(super) struct GitCommandTarget {
    root: String,
    session_id: Option<String>,
    host_id: Option<String>,
}

async fn ensure_git_repository(
    git: &dyn GitService,
    root: &str,
    session_id: Option<&str>,
) -> Result<(), CommandError> {
    if git
        .is_repo(root.to_string(), session_id.map(str::to_string))
        .await
        .map_err(CommandError::failed)?
    {
        Ok(())
    } else {
        Err(CommandError::unavailable(
            "the selected path is not a Git repository",
        ))
    }
}

fn map_git_reference_error(error: String) -> CommandError {
    let lower = error.to_ascii_lowercase();
    if [
        "bad revision",
        "unknown revision",
        "bad object",
        "not a valid object name",
        "invalid object name",
        "unknown revision or path",
        "needed a single revision",
        "ambiguous argument",
    ]
    .iter()
    .any(|fragment| lower.contains(fragment))
    {
        CommandError::no_target(error)
    } else {
        CommandError::failed(error)
    }
}

impl Workspace {
    /// Open the Project Diff item, or focus and re-point it if it already exists.
    /// Repeated requests never open a duplicate tab; a request carrying a new
    /// `selected` just moves the selection inside the existing item.
    pub(crate) fn open_project_diff(
        &mut self,
        req: labonair_panel::ProjectDiffRequest,
        host_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.project_diff.host_id = host_id.clone();
        self.project_diff.target = (!req.repo_root.is_empty()).then(|| GitCommandTarget {
            root: req.repo_root.clone(),
            session_id: req.session_id.clone(),
            host_id,
        });
        let view = match &self.project_diff.view {
            Some(v) => v.clone(),
            None => {
                let theme = self.theme.clone();
                let git = self.git.clone();
                let tokio = self.tokio.clone();
                let v = cx.new(|cx| {
                    labonair_panel_scm::project_diff::ProjectDiffView::new(theme, git, tokio, cx)
                });
                let workspace = cx.weak_entity();
                v.update(cx, |view, _| {
                    let open = workspace.clone();
                    view.set_on_open_file(move |path, window, cx| {
                        open.update(cx, |ws, cx| ws.open_file(path, false, window, cx))
                            .ok();
                    });
                    let close = workspace.clone();
                    view.set_on_close(move |window, cx| {
                        close.update(cx, |ws, cx| ws.close_active(window, cx)).ok();
                    });
                    view.set_on_commit(move |_window, cx| {
                        workspace
                            .update(cx, |ws, cx| ws.docks.open_panel("source-control", cx))
                            .ok();
                    });
                });
                cx.observe(&v, |_, _, cx| cx.notify()).detach();
                cx.subscribe(&v, |_, _, event, cx| match event {
                    labonair_panel_scm::project_diff::ProjectDiffEvent::CursorFile(path) => {
                        cx.emit(WorkspaceEvent::DiffCursorFile(path.clone()));
                    }
                })
                .detach();
                self.project_diff.view = Some(v.clone());
                v
            }
        };
        let repo_root = req.repo_root.clone();
        view.update(cx, |v, cx| v.apply_request(req, cx));

        let existing = self.find_singleton_tab(crate::pane_kind::PaneKind::Diff, cx);
        let tab_id = self.tabs.update(cx, |s, cx| match existing {
            Some(id) => {
                s.set_active(id, cx);
                id
            }
            None => s.open(PaneKind::Diff, TabData::default(), cx),
        });
        // The diff stays on the repository it shows, whatever the focus did.
        let pane = self
            .panes
            .find_singleton(crate::pane_kind::PaneKind::Diff)
            .unwrap_or(tab_id);
        self.set_pane_anchor(pane, Some(repo_root));
    }

    fn complete_project_diff_request(
        &mut self,
        request: tokio::task::JoinHandle<Result<labonair_panel::ProjectDiffRequest, CommandError>>,
        host_id: Option<String>,
        cx: &mut Context<Self>,
    ) -> Task<labonair_commands_core::CommandResult> {
        let (reply, receiver) = tokio::sync::oneshot::channel();
        cx.spawn(async move |this, cx| {
            let result = match request.await {
                Ok(Ok(request)) => this
                    .update(cx, |this, cx| {
                        this.open_project_diff(request, host_id, cx);
                        Ok(serde_json::Value::Null)
                    })
                    .unwrap_or_else(|_| Err(CommandError::unavailable("the workspace is gone"))),
                Ok(Err(error)) => Err(error),
                Err(error) => Err(CommandError::failed(error.to_string())),
            };
            let _ = reply.send(result);
        })
        .detach();
        cx.spawn(async move |_, _| {
            receiver.await.unwrap_or_else(|_| {
                Err(CommandError::unavailable(
                    "the workspace closed before the diff opened",
                ))
            })
        })
    }

    /// Open the DiffView for `source` over the repository of the active
    /// workspace (`git: View Uncommitted / Unstaged / Staged Changes`).
    pub(crate) fn open_diff_source(
        &mut self,
        source: labonair_panel::DiffSource,
        selected: Option<String>,
        repo: Option<String>,
        host: Option<String>,
        actor: Actor,
        cx: &mut Context<Self>,
    ) -> Task<labonair_commands_core::CommandResult> {
        let target = match self.resolve_git_command_target_for_diff(repo, host, actor, cx) {
            Ok(target) => target,
            Err(error) => return Task::ready(Err(error)),
        };
        self.open_diff_source_target(source, target, selected, cx)
    }

    fn open_diff_source_target(
        &mut self,
        source: labonair_panel::DiffSource,
        target: GitCommandTarget,
        selected: Option<String>,
        cx: &mut Context<Self>,
    ) -> Task<labonair_commands_core::CommandResult> {
        let git = self.git.clone();
        let session = target.session_id.clone();
        let host_id = target.host_id.clone();
        let task = self.tokio.spawn(async move {
            working_tree_diff_request(git, target.root, session, source, selected).await
        });
        self.complete_project_diff_request(task, host_id, cx)
    }

    fn resolve_git_command_target(
        &self,
        repo: Option<String>,
        host: Option<String>,
        actor: Actor,
        cx: &App,
    ) -> Result<GitCommandTarget, CommandError> {
        if repo
            .as_deref()
            .is_some_and(|path| !std::path::Path::new(path).is_absolute())
        {
            return Err(CommandError::bad_args("`repo` must be an absolute path"));
        }
        if host.as_deref().is_some_and(|host| host.trim().is_empty()) {
            return Err(CommandError::bad_args("`host` must not be empty"));
        }

        let active_remote = self.active_remote_target(cx);
        let host_id = match (host, repo.is_none(), active_remote.as_ref()) {
            (Some(host), _, _) => Some(host),
            (None, true, Some((host, _))) if actor == Actor::User => Some(host.clone()),
            (None, true, Some(_)) => {
                return Err(CommandError::bad_args(
                    "`host` is required for a remote Git repository",
                ));
            }
            (None, _, _) => None,
        };
        let session_id =
            match host_id.as_deref() {
                Some(host) => Some(self.ssh_session_for_host(host).ok_or_else(|| {
                    CommandError::unavailable("the SSH host has no active session")
                })?),
                None => None,
            };
        let default_root = match host_id.as_deref() {
            Some(host)
                if active_remote
                    .as_ref()
                    .is_some_and(|(active, _)| active == host) =>
            {
                self.active_cwd(cx)
            }
            Some(_) => None,
            None => self.git_root(cx),
        };
        let root = repo
            .or(default_root)
            .ok_or_else(|| CommandError::unavailable("no Git repository is available"))?;
        Ok(GitCommandTarget {
            root,
            session_id,
            host_id,
        })
    }

    fn resolve_git_command_target_for_diff(
        &self,
        repo: Option<String>,
        host: Option<String>,
        actor: Actor,
        cx: &App,
    ) -> Result<GitCommandTarget, CommandError> {
        if repo.is_none() && host.is_none() {
            if let Some(target) = self.project_diff.target.clone() {
                if target.session_id.is_some()
                    && target.host_id.is_none()
                    && actor == Actor::Automation
                {
                    return Err(CommandError::bad_args(
                        "`host` is required for a remote Git repository",
                    ));
                }
                return Ok(target);
            }
        }
        self.resolve_git_command_target(repo, host, actor, cx)
    }

    fn validate_project_diff_host(
        &self,
        host: Option<&str>,
        actor: Actor,
    ) -> labonair_commands_core::CommandResult {
        match (self.project_diff.host_id.as_deref(), host) {
            (Some(expected), Some(actual)) if expected == actual => Ok(serde_json::Value::Null),
            (Some(_), Some(_)) => Err(CommandError::unavailable(
                "the open Project Diff belongs to another SSH host",
            )),
            (Some(_), None) if actor == Actor::User => Ok(serde_json::Value::Null),
            (Some(_), None) => Err(CommandError::bad_args(
                "`host` is required for a remote Git repository",
            )),
            (None, Some(_)) => Err(CommandError::unavailable(
                "the open Project Diff is not a remote Git repository",
            )),
            (None, None) => Ok(serde_json::Value::Null),
        }
    }

    /// `git: Diff`: the working tree against HEAD or, with `editorDiffBase =
    /// "defaultBranch"`, against the default branch.
    pub(crate) fn open_default_diff(
        &mut self,
        repo: Option<String>,
        host: Option<String>,
        actor: Actor,
        cx: &mut Context<Self>,
    ) -> Task<labonair_commands_core::CommandResult> {
        let target = match self.resolve_git_command_target_for_diff(repo, host, actor, cx) {
            Ok(target) => target,
            Err(error) => return Task::ready(Err(error)),
        };
        use labonair_settings::Settings as _;
        let default_branch = labonair_settings::EditorSettings::try_get(cx)
            .is_some_and(|settings| settings.diff_base_is_default_branch());
        if default_branch {
            self.open_diff_since_default_target(target, cx)
        } else {
            self.open_diff_source_target(labonair_panel::DiffSource::WorkingTree, target, None, cx)
        }
    }

    /// `git: Toggle Diff Base`: flip the open diff between HEAD and the
    /// default branch.
    pub(crate) fn toggle_diff_base(
        &mut self,
        repo: Option<String>,
        host: Option<String>,
        actor: Actor,
        cx: &mut Context<Self>,
    ) -> Task<labonair_commands_core::CommandResult> {
        let target = match self.resolve_git_command_target_for_diff(repo, host, actor, cx) {
            Ok(target) => target,
            Err(error) => return Task::ready(Err(error)),
        };
        let since = self
            .project_diff
            .view
            .as_ref()
            .is_some_and(|view| view.read(cx).is_since());
        if since {
            self.open_diff_source_target(labonair_panel::DiffSource::WorkingTree, target, None, cx)
        } else {
            self.open_diff_since_default_target(target, cx)
        }
    }

    /// Open "Changes since <default branch>" (`main`, else `master`, else the
    /// first other local branch); the base can be switched in the view.
    pub(crate) fn open_diff_since_default(
        &mut self,
        repo: Option<String>,
        host: Option<String>,
        actor: Actor,
        cx: &mut Context<Self>,
    ) -> Task<labonair_commands_core::CommandResult> {
        let target = match self.resolve_git_command_target_for_diff(repo, host, actor, cx) {
            Ok(target) => target,
            Err(error) => return Task::ready(Err(error)),
        };
        self.open_diff_since_default_target(target, cx)
    }

    fn open_diff_since_default_target(
        &mut self,
        target: GitCommandTarget,
        cx: &mut Context<Self>,
    ) -> Task<labonair_commands_core::CommandResult> {
        let git = self.git.clone();
        let session = target.session_id.clone();
        let host_id = target.host_id.clone();
        let task = self.tokio.spawn(async move {
            if !git
                .is_repo(target.root.clone(), session.clone())
                .await
                .map_err(CommandError::failed)?
            {
                return Err(CommandError::unavailable(
                    "the active workspace is not a Git repository",
                ));
            }
            let repo_root = git
                .repo_root(target.root, session.clone())
                .await
                .map_err(CommandError::failed)?;
            let state = git
                .workspace_state(repo_root.clone(), session.clone())
                .await
                .map_err(CommandError::failed)?;
            let base = default_base_branch(&state.branches)
                .ok_or_else(|| CommandError::unavailable("no other branch to compare with"))?;
            Ok::<_, CommandError>(labonair_panel::ProjectDiffRequest {
                repo_root,
                session_id: session,
                source: labonair_panel::DiffSource::Since { base },
                files: Vec::new(),
                selected: None,
                mode: labonair_panel::ProjectDiffMode::Unified,
            })
        });
        self.complete_project_diff_request(task, host_id, cx)
    }

    fn active_editor_path(&self, cx: &App) -> Option<String> {
        self.tabs
            .read(cx)
            .active()
            .filter(|tab| tab.kind == PaneKind::Editor)
            .and_then(|tab| tab.data.path.clone())
    }

    /// `Select for Compare`: remember the active editor's file as the left
    /// side of a file-vs-file diff.
    pub(crate) fn select_for_diff_compare(
        &mut self,
        cx: &mut Context<Self>,
    ) -> labonair_commands_core::CommandResult {
        self.project_diff.compare_mark = self.active_editor_path(cx);
        if self.project_diff.compare_mark.is_none() {
            return Err(CommandError::no_target("no file in the active editor"));
        }
        Ok(serde_json::Value::Null)
    }

    /// `Compare with Selected`: diff the marked file (old side) against the
    /// active editor's file (new side) in the DiffView. Local files only.
    pub(crate) fn compare_with_selected_file(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Task<labonair_commands_core::CommandResult> {
        let (Some(old_path), Some(new_path)) = (
            self.project_diff.compare_mark.clone(),
            self.active_editor_path(cx),
        ) else {
            return Task::ready(Err(CommandError::no_target(
                "select a file for compare first, then run this in another file",
            )));
        };
        let old_name = std::path::Path::new(&old_path).file_name().map_or_else(
            || old_path.clone(),
            |name| name.to_string_lossy().into_owned(),
        );
        let new_name = std::path::Path::new(&new_path).file_name().map_or_else(
            || new_path.clone(),
            |name| name.to_string_lossy().into_owned(),
        );
        let task = self.tokio.spawn(async move {
            let old = tokio::fs::read_to_string(&old_path)
                .await
                .map_err(|error| CommandError::failed(format!("{old_path}: {error}")))?;
            let new = tokio::fs::read_to_string(&new_path)
                .await
                .map_err(|error| CommandError::failed(format!("{new_path}: {error}")))?;
            Ok(labonair_panel::ProjectDiffRequest {
                repo_root: String::new(),
                session_id: None,
                source: labonair_panel::DiffSource::Text {
                    title: format!("{old_name} \u{2194} {new_name}"),
                    old,
                    new,
                },
                files: Vec::new(),
                selected: None,
                mode: labonair_panel::ProjectDiffMode::Unified,
            })
        });
        self.complete_project_diff_request(task, None, cx)
    }

    /// Compare the clipboard text (old side) with the editor selection (new
    /// side) in the DiffView.
    pub(crate) fn diff_clipboard_with_selection(
        &mut self,
        cx: &mut Context<Self>,
    ) -> labonair_commands_core::CommandResult {
        let Some(selection) = self
            .active_selection(cx)
            .filter(|(kind, _)| *kind == "editor")
            .map(|(_, text)| text)
        else {
            return Err(CommandError::no_target("no editor selection is active"));
        };
        let clipboard = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .unwrap_or_default();
        self.open_project_diff(
            labonair_panel::ProjectDiffRequest {
                repo_root: String::new(),
                session_id: None,
                source: labonair_panel::DiffSource::Text {
                    title: "Clipboard \u{2194} Selection".to_string(),
                    old: clipboard,
                    new: selection,
                },
                files: Vec::new(),
                selected: None,
                mode: labonair_panel::ProjectDiffMode::Unified,
            },
            None,
            cx,
        );
        Ok(serde_json::Value::Null)
    }

    /// Open the single-file diff of the active editor's file.
    pub(crate) fn open_active_file_diff(
        &mut self,
        repo: Option<String>,
        host: Option<String>,
        actor: Actor,
        cx: &mut Context<Self>,
    ) -> Task<labonair_commands_core::CommandResult> {
        let Some(path) = self
            .tabs
            .read(cx)
            .active()
            .filter(|tab| tab.kind == PaneKind::Editor)
            .and_then(|tab| tab.data.path.clone())
        else {
            return Task::ready(Err(CommandError::no_target("no file in the active editor")));
        };
        let target = match self.resolve_git_command_target(repo, host, actor, cx) {
            Ok(target) => target,
            Err(error) => return Task::ready(Err(error)),
        };
        let git = self.git.clone();
        let session = target.session_id.clone();
        let host_id = target.host_id.clone();
        let task = self.tokio.spawn(async move {
            let mut request = working_tree_diff_request(
                git,
                target.root,
                session,
                labonair_panel::DiffSource::WorkingTree,
                Some(path),
            )
            .await?;
            let selected = request.selected.clone().unwrap_or_default();
            request.files.retain(|file| file.path == selected);
            request.source = labonair_panel::DiffSource::File { path: selected };
            Ok::<_, CommandError>(request)
        });
        self.complete_project_diff_request(task, host_id, cx)
    }

    /// Forward a keyboard / palette operation to the DiffView.
    pub(crate) fn perform_project_diff_action(
        &mut self,
        action: labonair_panel_scm::project_diff::DiffAction,
        host: Option<&str>,
        actor: Actor,
        cx: &mut Context<Self>,
    ) -> labonair_commands_core::CommandResult {
        self.validate_project_diff_host(host, actor)?;
        let view = self
            .project_diff
            .view
            .clone()
            .ok_or_else(|| CommandError::no_target("no Project Diff is open"))?;
        view.update(cx, |view, cx| view.perform(action, cx));
        Ok(serde_json::Value::Null)
    }

    pub(crate) fn open_commit_diff(
        &mut self,
        hash: String,
        repo: Option<String>,
        host: Option<String>,
        actor: Actor,
        cx: &mut Context<Self>,
    ) -> Task<labonair_commands_core::CommandResult> {
        if hash.trim().is_empty() {
            return Task::ready(Err(CommandError::bad_args("`hash` must not be empty")));
        }
        let target = match self.resolve_git_command_target(repo, host, actor, cx) {
            Ok(target) => target,
            Err(error) => return Task::ready(Err(error)),
        };
        let git = self.git.clone();
        let session = target.session_id.clone();
        let host_id = target.host_id.clone();
        let task = self.tokio.spawn(async move {
            ensure_git_repository(git.as_ref(), &target.root, session.as_deref()).await?;
            let repo_root = git
                .repo_root(target.root, session.clone())
                .await
                .map_err(CommandError::failed)?;
            let header = git
                .commit_header(repo_root.clone(), hash.clone(), session.clone())
                .await
                .map_err(map_git_reference_error)?;
            let subject = header
                .message
                .lines()
                .next()
                .unwrap_or_default()
                .to_string();
            Ok(labonair_panel::ProjectDiffRequest {
                repo_root,
                session_id: session,
                source: labonair_panel::DiffSource::Commit { hash, subject },
                files: Vec::new(),
                selected: None,
                mode: labonair_panel::ProjectDiffMode::Unified,
            })
        });
        self.complete_project_diff_request(task, host_id, cx)
    }

    pub(crate) fn open_stash_diff(
        &mut self,
        hash: String,
        repo: Option<String>,
        host: Option<String>,
        actor: Actor,
        cx: &mut Context<Self>,
    ) -> Task<labonair_commands_core::CommandResult> {
        if hash.trim().is_empty() {
            return Task::ready(Err(CommandError::bad_args("`hash` must not be empty")));
        }
        let target = match self.resolve_git_command_target(repo, host, actor, cx) {
            Ok(target) => target,
            Err(error) => return Task::ready(Err(error)),
        };
        let git = self.git.clone();
        let session = target.session_id.clone();
        let host_id = target.host_id.clone();
        let task = self.tokio.spawn(async move {
            ensure_git_repository(git.as_ref(), &target.root, session.as_deref()).await?;
            let repo_root = git
                .repo_root(target.root, session.clone())
                .await
                .map_err(CommandError::failed)?;
            let state = git
                .workspace_state(repo_root.clone(), session.clone())
                .await
                .map_err(CommandError::failed)?;
            let stash = state
                .stash
                .iter()
                .find(|stash| stash.hash == hash)
                .ok_or_else(|| CommandError::no_target(format!("unknown stash `{hash}`")))?;
            let message = stash.message.trim();
            let message = if message.is_empty() { "WIP" } else { message };
            Ok(labonair_panel::ProjectDiffRequest {
                repo_root,
                session_id: session,
                source: labonair_panel::DiffSource::Stash {
                    hash,
                    subject: format!("Stash · {message}"),
                },
                files: Vec::new(),
                selected: None,
                mode: labonair_panel::ProjectDiffMode::Unified,
            })
        });
        self.complete_project_diff_request(task, host_id, cx)
    }

    pub(crate) fn open_branch_diff(
        &mut self,
        base: String,
        head: String,
        repo: Option<String>,
        host: Option<String>,
        actor: Actor,
        cx: &mut Context<Self>,
    ) -> Task<labonair_commands_core::CommandResult> {
        if base.trim().is_empty() || head.trim().is_empty() {
            return Task::ready(Err(CommandError::bad_args(
                "`base` and `head` must not be empty",
            )));
        }
        let target = match self.resolve_git_command_target(repo, host, actor, cx) {
            Ok(target) => target,
            Err(error) => return Task::ready(Err(error)),
        };
        let git = self.git.clone();
        let session = target.session_id.clone();
        let host_id = target.host_id.clone();
        let task = self.tokio.spawn(async move {
            ensure_git_repository(git.as_ref(), &target.root, session.as_deref()).await?;
            let repo_root = git
                .repo_root(target.root, session.clone())
                .await
                .map_err(CommandError::failed)?;
            git.branch_diff(
                repo_root.clone(),
                base.clone(),
                head.clone(),
                session.clone(),
            )
            .await
            .map_err(map_git_reference_error)?;
            Ok(labonair_panel::ProjectDiffRequest {
                repo_root,
                session_id: session,
                source: labonair_panel::DiffSource::Branch {
                    subject: format!("{base} → {head}"),
                    base,
                    head,
                },
                files: Vec::new(),
                selected: None,
                mode: labonair_panel::ProjectDiffMode::Unified,
            })
        });
        self.complete_project_diff_request(task, host_id, cx)
    }
}

/// Register commands that open or operate on Workspace's Project Diff item.
pub(crate) fn register_commands(
    commands: &mut Commands,
    workspace: &Entity<Workspace>,
) -> Result<(), CommandRegistryError> {
    for descriptor in command_descriptors() {
        let id = descriptor.id;
        let workspace = workspace.downgrade();
        let handler: Handler = Rc::new(move |call, cx| {
            let result = workspace.update(cx, |workspace, cx| match id {
                command_ids::GIT_VIEW_UNCOMMITTED_CHANGES => workspace.open_diff_source(
                    labonair_panel::DiffSource::WorkingTree,
                    optional_string(&call.args, "path"),
                    optional_string(&call.args, "repo"),
                    optional_string(&call.args, "host"),
                    call.actor,
                    cx,
                ),
                command_ids::GIT_VIEW_UNSTAGED_CHANGES => workspace.open_diff_source(
                    labonair_panel::DiffSource::Unstaged,
                    optional_string(&call.args, "path"),
                    optional_string(&call.args, "repo"),
                    optional_string(&call.args, "host"),
                    call.actor,
                    cx,
                ),
                command_ids::GIT_VIEW_STAGED_CHANGES => workspace.open_diff_source(
                    labonair_panel::DiffSource::Staged,
                    optional_string(&call.args, "path"),
                    optional_string(&call.args, "repo"),
                    optional_string(&call.args, "host"),
                    call.actor,
                    cx,
                ),
                command_ids::EDITOR_SELECT_FOR_COMPARE => {
                    Task::ready(workspace.select_for_diff_compare(cx))
                }
                command_ids::EDITOR_COMPARE_WITH_SELECTED => {
                    workspace.compare_with_selected_file(cx)
                }
                command_ids::EDITOR_DIFF_CLIPBOARD_WITH_SELECTION => {
                    Task::ready(workspace.diff_clipboard_with_selection(cx))
                }
                command_ids::GIT_DIFF => workspace.open_default_diff(
                    optional_string(&call.args, "repo"),
                    optional_string(&call.args, "host"),
                    call.actor,
                    cx,
                ),
                command_ids::GIT_TOGGLE_DIFF_BASE => workspace.toggle_diff_base(
                    optional_string(&call.args, "repo"),
                    optional_string(&call.args, "host"),
                    call.actor,
                    cx,
                ),
                command_ids::GIT_DIFF_BRANCH => workspace.open_diff_since_default(
                    optional_string(&call.args, "repo"),
                    optional_string(&call.args, "host"),
                    call.actor,
                    cx,
                ),
                command_ids::GIT_OPEN_FILE_DIFF => workspace.open_active_file_diff(
                    optional_string(&call.args, "repo"),
                    optional_string(&call.args, "host"),
                    call.actor,
                    cx,
                ),
                labonair_git::command_provider::OPEN_COMMIT_DIFF => workspace.open_commit_diff(
                    required_string(&call.args, "hash"),
                    optional_string(&call.args, "repo"),
                    optional_string(&call.args, "host"),
                    call.actor,
                    cx,
                ),
                labonair_git::command_provider::OPEN_STASH_DIFF => workspace.open_stash_diff(
                    required_string(&call.args, "hash"),
                    optional_string(&call.args, "repo"),
                    optional_string(&call.args, "host"),
                    call.actor,
                    cx,
                ),
                labonair_git::command_provider::OPEN_BRANCH_DIFF => workspace.open_branch_diff(
                    required_string(&call.args, "base"),
                    required_string(&call.args, "head"),
                    optional_string(&call.args, "repo"),
                    optional_string(&call.args, "host"),
                    call.actor,
                    cx,
                ),
                command_ids::EDITOR_GO_TO_HUNK => {
                    Task::ready(workspace.perform_project_diff_action(
                        labonair_panel_scm::project_diff::DiffAction::GoToHunk,
                        None,
                        call.actor,
                        cx,
                    ))
                }
                command_ids::EDITOR_GO_TO_PREVIOUS_HUNK => {
                    Task::ready(workspace.perform_project_diff_action(
                        labonair_panel_scm::project_diff::DiffAction::GoToPreviousHunk,
                        None,
                        call.actor,
                        cx,
                    ))
                }
                command_ids::GIT_TOGGLE_STAGED => {
                    Task::ready(workspace.perform_project_diff_action(
                        labonair_panel_scm::project_diff::DiffAction::ToggleStaged,
                        optional_string(&call.args, "host").as_deref(),
                        call.actor,
                        cx,
                    ))
                }
                command_ids::GIT_STAGE_AND_NEXT => {
                    Task::ready(workspace.perform_project_diff_action(
                        labonair_panel_scm::project_diff::DiffAction::StageAndNext,
                        optional_string(&call.args, "host").as_deref(),
                        call.actor,
                        cx,
                    ))
                }
                command_ids::GIT_UNSTAGE_AND_NEXT => {
                    Task::ready(workspace.perform_project_diff_action(
                        labonair_panel_scm::project_diff::DiffAction::UnstageAndNext,
                        optional_string(&call.args, "host").as_deref(),
                        call.actor,
                        cx,
                    ))
                }
                command_ids::GIT_RESTORE_AND_NEXT => {
                    Task::ready(workspace.perform_project_diff_action(
                        labonair_panel_scm::project_diff::DiffAction::RestoreAndNext,
                        optional_string(&call.args, "host").as_deref(),
                        call.actor,
                        cx,
                    ))
                }
                command_ids::GIT_COPY_SELECTION => {
                    Task::ready(workspace.perform_project_diff_action(
                        labonair_panel_scm::project_diff::DiffAction::CopySelection,
                        None,
                        call.actor,
                        cx,
                    ))
                }
                command_ids::GIT_UNDO_RESTORE => {
                    Task::ready(workspace.perform_project_diff_action(
                        labonair_panel_scm::project_diff::DiffAction::UndoRestore,
                        optional_string(&call.args, "host").as_deref(),
                        call.actor,
                        cx,
                    ))
                }
                command_ids::EDITOR_TOGGLE_SPLIT_DIFF => {
                    Task::ready(workspace.perform_project_diff_action(
                        labonair_panel_scm::project_diff::DiffAction::ToggleSplit,
                        None,
                        call.actor,
                        cx,
                    ))
                }
                _ => Task::ready(Err(CommandError::unavailable(
                    "unknown workspace Git command",
                ))),
            });
            result.unwrap_or_else(|_| {
                Task::ready(Err(CommandError::unavailable("the workspace is gone")))
            })
        });
        commands.register(descriptor, handler)?;
    }
    Ok(())
}

fn optional_string(args: &serde_json::Value, name: &str) -> Option<String> {
    args.get(name)
        .and_then(serde_json::Value::as_str)
        .map(str::to_string)
}

fn required_string(args: &serde_json::Value, name: &str) -> String {
    optional_string(args, name).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;
    use labonair_commands_core::{Actor, CommandErrorCode, CommandId, CommandTarget};
    use labonair_git::{Branch, FileStatus, GitStatus, WorkspaceGitState};
    use serde_json::Value;

    use crate::command_ids;
    use crate::command_test_support::{install, run};
    use crate::context::WorkspaceTransition;
    use crate::pane_kind::PaneKind;
    use crate::test_fixture::Fixture;

    fn status(path: &str, index_status: char, worktree_status: char) -> FileStatus {
        FileStatus {
            path: path.to_string(),
            original_path: None,
            index_status,
            worktree_status,
            submodule: None,
            conflicted: false,
        }
    }

    fn git_state() -> WorkspaceGitState {
        WorkspaceGitState {
            status: GitStatus {
                staged: vec![status("staged.txt", 'M', ' ')],
                unstaged: vec![status("unstaged.txt", ' ', 'M')],
                untracked: Vec::new(),
                has_conflicts: false,
                merge_in_progress: false,
                rebase_in_progress: false,
                cherry_pick_in_progress: false,
                ahead: 0,
                behind: 0,
            },
            branches: vec![Branch {
                name: "main".to_string(),
                is_current: true,
                is_remote: false,
                upstream: None,
                ahead: 0,
                behind: 0,
                author: None,
                committed_relative: None,
                subject: None,
            }],
            current_branch: "main".to_string(),
            stash: Vec::new(),
            tags: Vec::new(),
            diff_stats: Vec::new(),
            submodules: Vec::new(),
        }
    }

    fn configure_git(fixture: &Fixture, cx: &mut gpui::VisualTestContext) {
        configure_git_with_state(fixture, cx, git_state());
    }

    fn configure_git_with_state(
        fixture: &Fixture,
        cx: &mut gpui::VisualTestContext,
        state: WorkspaceGitState,
    ) {
        let root = fixture.root.to_string_lossy().into_owned();
        cx.update(|_, app| {
            app.set_global(labonair_settings::SettingsStore::new(
                fixture.dirs.config.join("settings.json"),
            ));
        });
        fixture.services.set_git_workspace(root.clone(), state);
        fixture.workspace.update(cx, |workspace, cx| {
            workspace.apply_transition(
                WorkspaceTransition::OpenProject {
                    root: fixture.root.clone(),
                },
                cx,
            );
        });
    }

    fn dispatch_user(
        cx: &mut gpui::VisualTestContext,
        id: CommandId,
    ) -> labonair_commands_core::CommandResult {
        dispatch(cx, id, Value::Null)
    }

    fn dispatch(
        cx: &mut gpui::VisualTestContext,
        id: CommandId,
        args: Value,
    ) -> labonair_commands_core::CommandResult {
        run(cx, id, args, Actor::User, CommandTarget::default())
    }

    #[gpui::test]
    fn git_diff_opens_a_diff_tab(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        configure_git(&fixture, cx);

        assert_eq!(dispatch_user(cx, command_ids::GIT_DIFF), Ok(Value::Null));
        fixture.wait(cx, "the Project Diff tab", |workspace, cx| {
            workspace.project_diff.view.is_some()
                && !workspace
                    .tabs
                    .read(cx)
                    .tabs_by_kind(PaneKind::Diff)
                    .is_empty()
        });
    }

    #[gpui::test]
    fn git_diff_without_a_repository_is_unavailable(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);

        let error = dispatch_user(cx, command_ids::GIT_DIFF).expect_err("no repository is open");
        assert_eq!(error.code, CommandErrorCode::Unavailable);
    }

    #[gpui::test]
    fn git_view_staged_changes_opens_the_staged_view(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        configure_git(&fixture, cx);

        assert_eq!(
            dispatch_user(cx, command_ids::GIT_VIEW_STAGED_CHANGES),
            Ok(Value::Null)
        );
        fixture.wait(cx, "the staged diff", |_, _| {
            fixture
                .services
                .git_diff_calls()
                .iter()
                .any(|(path, staged)| path == "staged.txt" && *staged)
        });
        assert!(!fixture
            .services
            .git_diff_calls()
            .iter()
            .any(|(path, _)| path == "unstaged.txt"));
    }

    #[gpui::test]
    fn git_open_commit_diff_dispatches_workspace_command(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        configure_git(&fixture, cx);
        let root = fixture.root.to_string_lossy().into_owned();

        assert_eq!(
            dispatch(
                cx,
                labonair_git::command_provider::OPEN_COMMIT_DIFF,
                serde_json::json!({"hash": "commit-1", "repo": root}),
            ),
            Ok(Value::Null)
        );
        fixture.wait(cx, "the Project Diff tab", |workspace, cx| {
            workspace.project_diff.view.is_some()
                && !workspace
                    .tabs
                    .read(cx)
                    .tabs_by_kind(PaneKind::Diff)
                    .is_empty()
        });
        assert!(fixture
            .services
            .git_project_diff_calls()
            .iter()
            .any(|(kind, path, hash)| kind == "commit_header"
                && path == &root
                && hash == "commit-1"));
    }

    #[gpui::test]
    fn git_open_stash_diff_dispatches_workspace_command(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        let mut state = git_state();
        state.stash.push(labonair_git::StashEntry {
            index: 0,
            message: "saved work".to_string(),
            branch: "main".to_string(),
            hash: "stash-1".to_string(),
        });
        configure_git_with_state(&fixture, cx, state);
        let root = fixture.root.to_string_lossy().into_owned();

        assert_eq!(
            dispatch(
                cx,
                labonair_git::command_provider::OPEN_STASH_DIFF,
                serde_json::json!({"hash": "stash-1", "repo": root}),
            ),
            Ok(Value::Null)
        );
        fixture.wait(cx, "the Project Diff tab", |workspace, cx| {
            workspace.project_diff.view.is_some()
                && !workspace
                    .tabs
                    .read(cx)
                    .tabs_by_kind(PaneKind::Diff)
                    .is_empty()
        });
    }

    #[gpui::test]
    fn git_open_branch_diff_dispatches_workspace_command(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        configure_git(&fixture, cx);
        let root = fixture.root.to_string_lossy().into_owned();

        assert_eq!(
            dispatch(
                cx,
                labonair_git::command_provider::OPEN_BRANCH_DIFF,
                serde_json::json!({"base": "main", "head": "feature", "repo": root.clone()}),
            ),
            Ok(Value::Null)
        );
        fixture.wait(cx, "the Project Diff tab", |workspace, cx| {
            workspace.project_diff.view.is_some()
                && !workspace
                    .tabs
                    .read(cx)
                    .tabs_by_kind(PaneKind::Diff)
                    .is_empty()
        });
        assert!(fixture
            .services
            .git_project_diff_calls()
            .iter()
            .any(|(kind, path, refs)| kind == "branch_diff"
                && path == &root
                && refs == "main..feature"));
    }

    #[gpui::test]
    fn git_open_graph_opens_the_graph_panel(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);

        assert_eq!(
            dispatch_user(cx, CommandId::new("git::OpenGraph")),
            Ok(Value::Null)
        );
        fixture.wait(cx, "the Git Graph tab", |workspace, cx| {
            !workspace
                .tabs
                .read(cx)
                .tabs_by_kind(PaneKind::GitGraph)
                .is_empty()
        });
    }

    #[gpui::test]
    fn git_toggle_diff_base_flips_the_base(cx: &mut TestAppContext) {
        let (fixture, cx) = Fixture::new(cx);
        install(&fixture, cx, &[], &[]);
        configure_git(&fixture, cx);
        let repo_root = fixture.root.to_string_lossy().into_owned();
        fixture.workspace.update(cx, |workspace, cx| {
            workspace.open_project_diff(
                labonair_panel::ProjectDiffRequest {
                    repo_root,
                    session_id: None,
                    source: labonair_panel::DiffSource::Since {
                        base: "main".to_string(),
                    },
                    files: Vec::new(),
                    selected: None,
                    mode: labonair_panel::ProjectDiffMode::Unified,
                },
                None,
                cx,
            );
        });

        assert_eq!(
            dispatch_user(cx, command_ids::GIT_TOGGLE_DIFF_BASE),
            Ok(Value::Null)
        );
        fixture.wait(cx, "the working-tree diff", |workspace, cx| {
            workspace
                .project_diff
                .view
                .as_ref()
                .is_some_and(|view| !view.read(cx).is_since())
        });
    }
}
