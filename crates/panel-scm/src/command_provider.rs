// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Git commands whose work and confirmations are owned by the Source Control panel.

use std::{path::Path, rc::Rc, sync::Arc, time::Duration};

use gpui::{App, Entity, Task};
use labonair_commands::{
    decision_channel, Actor, CommandDescriptor, CommandError, CommandId, CommandRegistryError,
    CommandResult, Commands, Decision, DecisionSender, Handler,
};
use labonair_git::GitService;
use labonair_ui_kit::ConfirmPrompt;
use serde_json::{json, Value};

use crate::commit_mode::RepoOperation;
use crate::operations::notify_git_success;
use crate::GitPanelView;

pub use labonair_git::command_provider::{
    CHECKOUT, CLEAN, COMMIT, CREATE_BRANCH, DELETE_BRANCH, DISCARD, DISCARD_ALL, FETCH, PULL, PUSH,
    STAGE, STAGE_ALL, SWITCH_BRANCH_COMMAND as SWITCH_BRANCH, UNSTAGE, UNSTAGE_ALL,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitCommandTarget {
    pub root: String,
    pub session_id: Option<String>,
    pub host_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GitCommand {
    Stage(Vec<String>),
    Unstage(Vec<String>),
    StageAll,
    UnstageAll,
    Discard(Vec<String>),
    DiscardAll,
    Clean,
    Commit {
        message: String,
        amend: bool,
    },
    Pull {
        remote: Option<String>,
    },
    Push {
        remote: Option<String>,
        force_push: bool,
    },
    Fetch {
        remote: Option<String>,
    },
    Checkout {
        reference: String,
    },
    SwitchBranch {
        name: String,
    },
    CreateBranch {
        name: String,
        from: Option<String>,
        checkout: bool,
    },
    DeleteBranch {
        name: String,
        force_delete: bool,
    },
}

pub trait GitCommandHost {
    fn resolve_target(
        &self,
        repo: Option<&str>,
        host: Option<&str>,
        cx: &App,
    ) -> Result<GitCommandTarget, CommandError>;

    fn execute(
        &self,
        target: GitCommandTarget,
        command: GitCommand,
        cx: &mut App,
    ) -> Task<CommandResult>;

    fn request_confirmation(
        &self,
        prompt: ConfirmPrompt,
        reply: DecisionSender,
        cx: &mut App,
    ) -> Result<(), CommandError>;
}

pub struct PanelGitCommandHost {
    panel: Entity<GitPanelView>,
}

impl PanelGitCommandHost {
    pub fn new(panel: Entity<GitPanelView>) -> Self {
        Self { panel }
    }
}

impl GitCommandHost for PanelGitCommandHost {
    fn resolve_target(
        &self,
        repo: Option<&str>,
        host: Option<&str>,
        cx: &App,
    ) -> Result<GitCommandTarget, CommandError> {
        self.panel.read(cx).command_target(repo, host)
    }

    fn execute(
        &self,
        target: GitCommandTarget,
        command: GitCommand,
        cx: &mut App,
    ) -> Task<CommandResult> {
        self.panel
            .update(cx, |panel, cx| panel.run_command(target, command, cx))
    }

    fn request_confirmation(
        &self,
        prompt: ConfirmPrompt,
        reply: DecisionSender,
        cx: &mut App,
    ) -> Result<(), CommandError> {
        labonair_commands::dispatch_user(
            cx,
            labonair_git::command_provider::FOCUS_SOURCE_CONTROL,
            Value::Null,
        );
        self.panel.update(cx, |panel, cx| {
            panel.request_confirmation(prompt, reply, cx)
        })
    }
}

pub fn register_commands(
    commands: &mut Commands,
    host: Rc<dyn GitCommandHost>,
) -> Result<(), CommandRegistryError> {
    for (descriptor, command) in command_descriptors() {
        commands.register(descriptor, command_handler(host.clone(), command))?;
    }
    Ok(())
}

pub fn command_descriptors() -> Vec<(CommandDescriptor, GitCommand)> {
    use labonair_git::command_provider as git;

    vec![
        (git::stage_descriptor(), GitCommand::Stage(Vec::new())),
        (git::unstage_descriptor(), GitCommand::Unstage(Vec::new())),
        (git::stage_all_descriptor(), GitCommand::StageAll),
        (git::unstage_all_descriptor(), GitCommand::UnstageAll),
        (git::discard_descriptor(), GitCommand::Discard(Vec::new())),
        (git::discard_all_descriptor(), GitCommand::DiscardAll),
        (git::clean_descriptor(), GitCommand::Clean),
        (
            git::commit_descriptor(),
            GitCommand::Commit {
                message: String::new(),
                amend: false,
            },
        ),
        (git::pull_descriptor(), GitCommand::Pull { remote: None }),
        (
            git::push_descriptor(),
            GitCommand::Push {
                remote: None,
                force_push: false,
            },
        ),
        (git::fetch_descriptor(), GitCommand::Fetch { remote: None }),
        (
            git::checkout_descriptor(),
            GitCommand::Checkout {
                reference: String::new(),
            },
        ),
        (
            git::switch_branch_descriptor(),
            GitCommand::SwitchBranch {
                name: String::new(),
            },
        ),
        (
            git::create_branch_descriptor(),
            GitCommand::CreateBranch {
                name: String::new(),
                from: None,
                checkout: true,
            },
        ),
        (
            git::delete_branch_descriptor(),
            GitCommand::DeleteBranch {
                name: String::new(),
                force_delete: false,
            },
        ),
    ]
}

fn command_handler(host: Rc<dyn GitCommandHost>, template: GitCommand) -> Handler {
    Rc::new(move |call, cx| {
        let command = match parse_command(&template, &call.args) {
            Ok(command) => command,
            Err(error) => return Task::ready(Err(error)),
        };
        let target = match host.resolve_target(
            optional_string(&call.args, "repo"),
            optional_string(&call.args, "host"),
            cx,
        ) {
            Ok(target) => target,
            Err(error) => return Task::ready(Err(error)),
        };
        let Some(prompt) = command.confirmation_prompt() else {
            return host.execute(target, command, cx);
        };
        if call.actor == Actor::Automation && !call.force {
            return Task::ready(Err(CommandError::confirmation_required(
                "this Git action requires confirmation; repeat with `force: true`",
            )));
        }
        if call.actor == Actor::Automation {
            return host.execute(target, command, cx);
        }

        let (reply, receiver) = decision_channel();
        if let Err(error) = host.request_confirmation(prompt, reply, cx) {
            return Task::ready(Err(error));
        }
        execute_after_confirmation(host.clone(), target, command, receiver, cx)
    })
}

fn execute_after_confirmation(
    host: Rc<dyn GitCommandHost>,
    target: GitCommandTarget,
    command: GitCommand,
    receiver: labonair_commands::DecisionReceiver,
    cx: &mut App,
) -> Task<CommandResult> {
    cx.spawn(async move |cx| {
        if receiver.await != Decision::Confirmed {
            return Err(CommandError::cancelled());
        }
        let command_task = cx
            .update(|cx| host.execute(target.clone(), command.clone(), cx))
            .map_err(|_| CommandError::unavailable("the application is shutting down"))?;
        let result = command_task.await;
        let GitCommand::DeleteBranch {
            name,
            force_delete: false,
        } = command
        else {
            return result;
        };
        let Err(error) = result else {
            return result;
        };
        if !is_unmerged_branch_error(&error.message) {
            return Err(error);
        }
        let (reply, receiver) = decision_channel();
        let prompt = ConfirmPrompt::destructive(
            format!("Force-delete branch '{name}'?"),
            "The branch has unmerged commits. Force deletion discards its unmerged commits.",
            "Force Delete",
        );
        cx.update(|cx| host.request_confirmation(prompt, reply, cx))
            .map_err(|_| CommandError::unavailable("the application is shutting down"))??;
        if receiver.await != Decision::Confirmed {
            return Err(CommandError::cancelled());
        }
        let command_task = cx
            .update(|cx| {
                host.execute(
                    target,
                    GitCommand::DeleteBranch {
                        name,
                        force_delete: true,
                    },
                    cx,
                )
            })
            .map_err(|_| CommandError::unavailable("the application is shutting down"))?;
        command_task.await
    })
}

fn parse_command(template: &GitCommand, args: &Value) -> Result<GitCommand, CommandError> {
    use GitCommand as Command;
    match template {
        Command::Stage(_) => Ok(Command::Stage(required_paths(args)?)),
        Command::Unstage(_) => Ok(Command::Unstage(required_paths(args)?)),
        Command::StageAll => Ok(Command::StageAll),
        Command::UnstageAll => Ok(Command::UnstageAll),
        Command::Discard(_) => Ok(Command::Discard(required_paths(args)?)),
        Command::DiscardAll => Ok(Command::DiscardAll),
        Command::Clean => Ok(Command::Clean),
        Command::Commit { .. } => {
            let message = required_string(args, "message")?.trim().to_string();
            if message.is_empty() {
                return Err(CommandError::bad_args("`message` must not be empty"));
            }
            Ok(Command::Commit {
                message,
                amend: optional_bool(args, "amend").unwrap_or(false),
            })
        }
        Command::Pull { .. } => Ok(Command::Pull {
            remote: optional_string(args, "remote").map(str::to_string),
        }),
        Command::Push { .. } => Ok(Command::Push {
            remote: optional_string(args, "remote").map(str::to_string),
            force_push: optional_bool(args, "forcePush").unwrap_or(false),
        }),
        Command::Fetch { .. } => Ok(Command::Fetch {
            remote: optional_string(args, "remote").map(str::to_string),
        }),
        Command::Checkout { .. } => Ok(Command::Checkout {
            reference: non_empty_string(args, "ref")?,
        }),
        Command::SwitchBranch { .. } => Ok(Command::SwitchBranch {
            name: non_empty_string(args, "name")?,
        }),
        Command::CreateBranch { .. } => Ok(Command::CreateBranch {
            name: non_empty_string(args, "name")?,
            from: optional_string(args, "from").map(str::to_string),
            checkout: optional_bool(args, "checkout").unwrap_or(true),
        }),
        Command::DeleteBranch { .. } => Ok(Command::DeleteBranch {
            name: non_empty_string(args, "name")?,
            force_delete: optional_bool(args, "forceDelete").unwrap_or(false),
        }),
    }
}

fn required_paths(args: &Value) -> Result<Vec<String>, CommandError> {
    let paths = args
        .get("paths")
        .and_then(Value::as_array)
        .ok_or_else(|| CommandError::bad_args("`paths` must be an array of strings"))?;
    if paths.is_empty() {
        return Err(CommandError::bad_args("`paths` must not be empty"));
    }
    paths
        .iter()
        .map(|path| {
            path.as_str()
                .filter(|path| !path.is_empty())
                .map(str::to_string)
                .ok_or_else(|| {
                    CommandError::bad_args("each `paths` entry must be a non-empty string")
                })
        })
        .collect()
}

fn required_string<'a>(args: &'a Value, name: &str) -> Result<&'a str, CommandError> {
    args.get(name)
        .and_then(Value::as_str)
        .ok_or_else(|| CommandError::bad_args(format!("`{name}` is required")))
}

fn non_empty_string(args: &Value, name: &str) -> Result<String, CommandError> {
    let value = required_string(args, name)?;
    if value.trim().is_empty() {
        return Err(CommandError::bad_args(format!(
            "`{name}` must not be empty"
        )));
    }
    Ok(value.to_string())
}

fn optional_string<'a>(args: &'a Value, name: &str) -> Option<&'a str> {
    args.get(name).and_then(Value::as_str)
}

fn optional_bool(args: &Value, name: &str) -> Option<bool> {
    args.get(name).and_then(Value::as_bool)
}

impl GitCommand {
    fn confirmation_prompt(&self) -> Option<ConfirmPrompt> {
        match self {
            Self::Discard(paths) => Some(ConfirmPrompt::destructive(
                "Discard changes?",
                format!(
                    "Discard changes in {}? This cannot be undone.",
                    paths.join(", ")
                ),
                "Discard",
            )),
            Self::DiscardAll => Some(ConfirmPrompt::destructive(
                "Discard all changes?",
                "This discards all tracked changes in the repository and cannot be undone.",
                "Discard All",
            )),
            Self::Clean => Some(ConfirmPrompt::destructive(
                "Clean untracked files?",
                "This deletes every untracked file in the repository and cannot be undone.",
                "Clean",
            )),
            Self::Push {
                force_push: true, ..
            } => Some(ConfirmPrompt::destructive(
                "Force-push with lease?",
                "This may overwrite the remote branch if it has no new commits.",
                "Force Push",
            )),
            Self::DeleteBranch {
                name,
                force_delete: true,
            } => Some(ConfirmPrompt::destructive(
                format!("Force-delete branch '{name}'?"),
                "This may discard unmerged commits.",
                "Force Delete",
            )),
            Self::DeleteBranch {
                name,
                force_delete: false,
            } => Some(ConfirmPrompt::destructive(
                format!("Delete branch '{name}'?"),
                "The branch will be removed from this repository.",
                "Delete Branch",
            )),
            _ => None,
        }
    }

    fn operation(&self) -> RepoOperation {
        match self {
            Self::Pull { .. } => RepoOperation::Pulling,
            Self::Push { .. } => RepoOperation::Pushing,
            Self::Fetch { .. } => RepoOperation::Fetching,
            _ => RepoOperation::Mutating,
        }
    }
}

pub fn dispatch_panel_command(cx: &mut App, id: CommandId, args: Value) {
    labonair_commands::dispatch_user(cx, id, args);
}

pub fn dispatch_stage_all(cx: &mut App, host_id: Option<&str>) {
    dispatch_panel_command(cx, STAGE_ALL, user_args(host_id, Value::Null));
}

pub(crate) fn user_args(host_id: Option<&str>, args: Value) -> Value {
    let Some(host_id) = host_id else {
        return args;
    };
    let mut args = args.as_object().cloned().unwrap_or_default();
    args.insert("host".to_string(), Value::String(host_id.to_string()));
    Value::Object(args)
}

fn missing_reference(error: &str) -> bool {
    let error = error.to_ascii_lowercase();
    error.contains("did not match any file(s) known to git")
        || error.contains("pathspec") && error.contains("did not match")
        || error.contains("invalid reference")
        || error.contains("not a valid object name")
        || error.contains("branch not found")
}

fn is_unmerged_branch_error(error: &str) -> bool {
    error.contains("not fully merged") || error.contains("is not an ancestor")
}

pub(crate) fn map_reference_error(error: String) -> CommandError {
    if missing_reference(&error) {
        CommandError::no_target(error)
    } else {
        CommandError::failed(error)
    }
}

#[derive(Clone)]
struct GitCommandOutput {
    value: Value,
    success_notice: Option<(String, String, Option<String>)>,
}

async fn run_panel_command(
    git: Arc<dyn GitService>,
    target: GitCommandTarget,
    command: GitCommand,
) -> Result<GitCommandOutput, CommandError> {
    let root = target.root;
    let session = target.session_id;
    let mut output = GitCommandOutput {
        value: Value::Null,
        success_notice: None,
    };
    match command {
        GitCommand::Stage(paths) => {
            for path in paths {
                git.stage_file(root.clone(), path, session.clone())
                    .await
                    .map_err(CommandError::failed)?;
            }
        }
        GitCommand::Unstage(paths) => {
            for path in paths {
                git.unstage_file(root.clone(), path, session.clone())
                    .await
                    .map_err(CommandError::failed)?;
            }
        }
        GitCommand::StageAll => git
            .stage_all(root, session)
            .await
            .map_err(CommandError::failed)?,
        GitCommand::UnstageAll => git
            .unstage_all(root, session)
            .await
            .map_err(CommandError::failed)?,
        GitCommand::Discard(paths) => {
            for path in paths {
                git.discard_file(root.clone(), path, session.clone())
                    .await
                    .map_err(CommandError::failed)?;
            }
        }
        GitCommand::DiscardAll => git
            .discard_all(root, session)
            .await
            .map_err(CommandError::failed)?,
        GitCommand::Clean => git
            .clean_untracked(root, session)
            .await
            .map_err(CommandError::failed)?,
        GitCommand::Commit { message, amend } => {
            let state = git
                .workspace_state(root.clone(), session.clone())
                .await
                .map_err(CommandError::failed)?;
            if state.status.has_conflicts {
                return Err(CommandError::unavailable(
                    "resolve repository conflicts before committing",
                ));
            }
            let stage_changes =
                !amend && state.status.staged.is_empty() && !state.status.unstaged.is_empty();
            if !amend && state.status.staged.is_empty() && !stage_changes {
                return Err(CommandError::bad_args("there are no changes to commit"));
            }
            if stage_changes {
                git.stage_all(root.clone(), session.clone())
                    .await
                    .map_err(CommandError::failed)?;
            }
            let result = git
                .commit(root, message, amend, session)
                .await
                .map_err(CommandError::failed)?;
            output.value = json!({"hash": result.hash});
            output.success_notice = Some((
                "Commit created".to_string(),
                "The commit was created.".to_string(),
                None,
            ));
        }
        GitCommand::Pull { remote } => {
            git.pull(root, remote, session)
                .await
                .map_err(CommandError::failed)?;
            output.success_notice = Some((
                "Pull complete".to_string(),
                "Repository updated from remote.".to_string(),
                None,
            ));
        }
        GitCommand::Push { remote, force_push } => {
            let state = git
                .workspace_state(root.clone(), session.clone())
                .await
                .map_err(CommandError::failed)?;
            let branch = state.current_branch;
            let has_upstream = state.branches.iter().any(|candidate| {
                candidate.name == branch && !candidate.is_remote && candidate.upstream.is_some()
            });
            let (remote, branch_for_push): (Option<String>, Option<String>) = if force_push {
                (
                    Some(remote.unwrap_or_else(|| "origin".to_string())),
                    Some(branch.clone()),
                )
            } else if let Some(remote) = remote {
                (Some(remote), None)
            } else if has_upstream {
                (None, None)
            } else {
                (Some("origin".to_string()), Some(branch.clone()))
            };
            let publish_notice = !force_push && !has_upstream && branch_for_push.is_some();
            let remote_url = if publish_notice {
                git.remote_url(root.clone(), remote.clone(), session.clone())
                    .await
                    .ok()
            } else {
                None
            };
            git.push(root, remote, branch_for_push.clone(), force_push, session)
                .await
                .map_err(CommandError::failed)?;
            output.success_notice = if force_push {
                Some((
                    "Force push complete".to_string(),
                    "Branch updated on the remote.".to_string(),
                    None,
                ))
            } else if let Some(branch) = branch_for_push {
                let body = format!("Branch ‘{branch}’ published to origin.");
                let open_url = remote_url
                    .and_then(|url| crate::git_text::github_pull_request_url(&url, &branch));
                Some(("Branch published".to_string(), body, open_url))
            } else {
                Some((
                    "Push complete".to_string(),
                    "Changes pushed to remote.".to_string(),
                    None,
                ))
            };
        }
        GitCommand::Fetch { remote } => {
            git.fetch(root, remote, session)
                .await
                .map_err(CommandError::failed)?;
            output.success_notice = Some((
                "Fetch complete".to_string(),
                "Remote refs updated.".to_string(),
                None,
            ));
        }
        GitCommand::Checkout { reference } | GitCommand::SwitchBranch { name: reference } => {
            git.checkout_branch(root, reference, session)
                .await
                .map_err(map_reference_error)?;
        }
        GitCommand::CreateBranch {
            name,
            from,
            checkout,
        } => git
            .create_branch(root, name, from, checkout, session)
            .await
            .map_err(map_reference_error)?,
        GitCommand::DeleteBranch { name, force_delete } => git
            .delete_branch(root, name, force_delete, session)
            .await
            .map_err(map_reference_error)?,
    }
    Ok(output)
}

impl GitPanelView {
    fn command_target(
        &self,
        repo: Option<&str>,
        host: Option<&str>,
    ) -> Result<GitCommandTarget, CommandError> {
        if repo.is_some_and(|path| !Path::new(path).is_absolute()) {
            return Err(CommandError::bad_args("`repo` must be an absolute path"));
        }
        let root = match repo {
            Some(path) => path.to_string(),
            None => self
                .repo_root
                .clone()
                .ok_or_else(|| CommandError::unavailable("no git repository for this target"))?,
        };
        match (&self.session_id, &self.host_id, host) {
            (Some(session_id), Some(host_id), Some(provided)) if host_id == provided => {
                Ok(GitCommandTarget {
                    root,
                    session_id: Some(session_id.clone()),
                    host_id: Some(host_id.clone()),
                })
            }
            (Some(_), Some(_), None) => Err(CommandError::bad_args(
                "`host` is required for a remote Git repository",
            )),
            (Some(_), Some(_), Some(_)) => Err(CommandError::unavailable(
                "the selected repository does not belong to `host`",
            )),
            (None, _, Some(_)) => Err(CommandError::unavailable(
                "no active remote Git session is available for `host`",
            )),
            (None, _, None) => Ok(GitCommandTarget {
                root,
                session_id: None,
                host_id: None,
            }),
            (Some(_), None, _) => Err(CommandError::unavailable(
                "the active remote Git session has no host identity",
            )),
        }
    }

    fn request_confirmation(
        &mut self,
        prompt: ConfirmPrompt,
        reply: DecisionSender,
        cx: &mut gpui::Context<Self>,
    ) -> Result<(), CommandError> {
        if self.pending_confirmation.is_some() {
            return Err(CommandError::unavailable(
                "another Git confirmation is already open",
            ));
        }
        self.pending_confirmation = Some(super::PendingGitConfirmation { prompt, reply });
        cx.notify();
        Ok(())
    }

    fn run_command(
        &mut self,
        target: GitCommandTarget,
        command: GitCommand,
        cx: &mut gpui::Context<Self>,
    ) -> Task<CommandResult> {
        if self.op_in_progress {
            return Task::ready(Err(CommandError::unavailable(
                "a Git operation is already in progress",
            )));
        }
        self.op_in_progress = true;
        self.repo_op = command.operation();
        cx.notify();
        let show_after = if self.repo_op == RepoOperation::Mutating {
            Duration::from_millis(400)
        } else {
            Duration::ZERO
        };
        let activity = super::try_activity_center(cx).map(|center| {
            let message = command
                .operation()
                .activity_message()
                .unwrap_or("Updating repository…");
            let draft = super::ActivityDraft::new(super::ActivityKind::Git, "git", message)
                .show_after(show_after);
            (
                center.clone(),
                center.update(cx, |center, cx| center.begin(draft, cx)),
            )
        });
        let git = self.git.clone();
        let tokio = self.tokio.clone();
        let command_for_done = command.clone();
        let task = tokio.spawn(run_panel_command(git, target, command));
        let panel = cx.entity();
        cx.spawn(async move |_this, cx| {
            let result = task
                .await
                .unwrap_or_else(|error| Err(CommandError::failed(error.to_string())));
            if let Some((center, id)) = activity {
                center.update(cx, |center, cx| center.finish(id, cx)).ok();
            }
            let _ = panel.update(cx, |panel, cx| {
                panel.op_in_progress = false;
                panel.repo_op = RepoOperation::Idle;
                panel.history.clear();
                panel.refresh_soon(cx);
                if result.is_ok() {
                    if let Some((title, body, open_url)) = success_notice(&result) {
                        notify_git_success(title, body, open_url, cx);
                    }
                    match command_for_done {
                        GitCommand::SwitchBranch { .. } | GitCommand::Checkout { .. } => {
                            panel.branch_picker_open = false;
                            panel.checkout_error = None;
                        }
                        GitCommand::CreateBranch { .. } => {
                            panel.new_branch_open = false;
                            panel.new_branch_name.clear();
                            panel.new_branch_from.clear();
                            panel.active_field = None;
                            panel.new_branch_error = None;
                        }
                        _ => {}
                    }
                }
                cx.notify();
            });
            result.map(|output| output.value)
        })
    }
}

fn success_notice(
    result: &Result<GitCommandOutput, CommandError>,
) -> Option<(String, String, Option<String>)> {
    result.as_ref().ok()?.success_notice.clone()
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use gpui::TestAppContext;
    use labonair_commands::test_support::FakeHostAccess;
    use labonair_commands::{
        dispatch, Actor, CommandErrorCode, CommandId, CommandServices, Commands, HostAccess,
    };
    use serde_json::Value;

    use super::*;

    struct FakeHost {
        target: Option<GitCommandTarget>,
        executed: RefCell<Vec<GitCommand>>,
        prompt: RefCell<Option<DecisionSender>>,
        result: RefCell<CommandResult>,
        prompt_count: Cell<usize>,
    }

    impl FakeHost {
        fn new(target: Option<GitCommandTarget>) -> Rc<Self> {
            Rc::new(Self {
                target,
                executed: RefCell::default(),
                prompt: RefCell::default(),
                result: RefCell::new(Ok(Value::Null)),
                prompt_count: Cell::new(0),
            })
        }

        fn answer(&self, decision: Decision) {
            if let Some(reply) = self.prompt.borrow_mut().take() {
                reply.send(decision);
            }
        }
    }

    impl GitCommandHost for FakeHost {
        fn resolve_target(
            &self,
            repo: Option<&str>,
            host: Option<&str>,
            _cx: &App,
        ) -> Result<GitCommandTarget, CommandError> {
            let Some(mut target) = self.target.clone() else {
                return Err(CommandError::unavailable(
                    "no git repository for this target",
                ));
            };
            if let Some(repo) = repo {
                target.root = repo.to_string();
            }
            if let Some(host) = host {
                target.host_id = Some(host.to_string());
            }
            Ok(target)
        }

        fn execute(
            &self,
            _target: GitCommandTarget,
            command: GitCommand,
            _cx: &mut App,
        ) -> Task<CommandResult> {
            self.executed.borrow_mut().push(command);
            Task::ready(self.result.borrow().clone())
        }

        fn request_confirmation(
            &self,
            _prompt: ConfirmPrompt,
            reply: DecisionSender,
            _cx: &mut App,
        ) -> Result<(), CommandError> {
            self.prompt_count.set(self.prompt_count.get() + 1);
            *self.prompt.borrow_mut() = Some(reply);
            Ok(())
        }
    }

    fn install(cx: &mut TestAppContext, host: Rc<dyn GitCommandHost>) {
        cx.update(|cx| {
            let mut commands = Commands::default();
            register_commands(&mut commands, host).expect("Git command registration");
            cx.set_global(commands);
            cx.set_global(CommandServices {
                host_access: Some(FakeHostAccess::new(Ok(HostAccess::unrestricted()))),
                ..Default::default()
            });
        });
    }

    fn result(
        cx: &mut TestAppContext,
        id: CommandId,
        args: Value,
        actor: Actor,
    ) -> Rc<RefCell<Option<CommandResult>>> {
        let result = Rc::new(RefCell::new(None));
        let output = result.clone();
        cx.update(|cx| {
            let task = dispatch(cx, id, args, actor, Default::default());
            cx.spawn(async move |_| *output.borrow_mut() = Some(task.await))
                .detach();
        });
        cx.run_until_parked();
        result
    }

    fn outcome(result: &Rc<RefCell<Option<CommandResult>>>) -> CommandResult {
        result.borrow_mut().take().expect("command task completed")
    }

    fn target() -> GitCommandTarget {
        GitCommandTarget {
            root: "/repo".to_string(),
            session_id: None,
            host_id: None,
        }
    }

    #[gpui::test]
    fn git_discard_waits_for_the_users_decision_confirmed(cx: &mut TestAppContext) {
        let host = FakeHost::new(Some(target()));
        install(cx, host.clone());
        let result = result(cx, DISCARD, json!({"paths": ["src/lib.rs"]}), Actor::User);
        assert!(result.borrow().is_none());
        assert_eq!(host.executed.borrow().len(), 0);
        host.answer(Decision::Confirmed);
        cx.run_until_parked();
        assert_eq!(outcome(&result), Ok(Value::Null));
        assert_eq!(
            host.executed.borrow().as_slice(),
            &[GitCommand::Discard(vec!["src/lib.rs".to_string()])]
        );
    }

    #[gpui::test]
    fn git_discard_waits_for_the_users_decision_cancelled(cx: &mut TestAppContext) {
        let host = FakeHost::new(Some(target()));
        install(cx, host.clone());
        let result = result(cx, DISCARD, json!({"paths": ["src/lib.rs"]}), Actor::User);
        host.answer(Decision::Cancelled);
        cx.run_until_parked();
        assert_eq!(
            outcome(&result).expect_err("cancelled").code,
            CommandErrorCode::Cancelled
        );
        assert!(host.executed.borrow().is_empty());
    }

    #[gpui::test]
    fn git_discard_without_force_requires_confirmation_for_automation(cx: &mut TestAppContext) {
        let host = FakeHost::new(Some(target()));
        install(cx, host.clone());
        let result = result(
            cx,
            DISCARD,
            json!({"paths": ["src/lib.rs"]}),
            Actor::Automation,
        );
        assert_eq!(
            outcome(&result).expect_err("confirmation required").code,
            CommandErrorCode::ConfirmationRequired
        );
        assert!(host.executed.borrow().is_empty());
        assert_eq!(host.prompt_count.get(), 0);
    }

    #[gpui::test]
    fn git_push_with_force_requires_confirmation_for_automation(cx: &mut TestAppContext) {
        let host = FakeHost::new(Some(target()));
        install(cx, host.clone());
        let result = result(cx, PUSH, json!({"forcePush": true}), Actor::Automation);
        assert_eq!(
            outcome(&result).expect_err("confirmation required").code,
            CommandErrorCode::ConfirmationRequired
        );
        assert!(host.executed.borrow().is_empty());
    }

    #[gpui::test]
    fn git_push_without_force_does_not_ask(cx: &mut TestAppContext) {
        let host = FakeHost::new(Some(target()));
        install(cx, host.clone());
        let result = result(cx, PUSH, Value::Null, Actor::User);
        assert_eq!(outcome(&result), Ok(Value::Null));
        assert_eq!(host.prompt_count.get(), 0);
        assert_eq!(
            host.executed.borrow().as_slice(),
            &[GitCommand::Push {
                remote: None,
                force_push: false
            }]
        );
    }

    #[gpui::test]
    fn git_stage_without_a_repository_is_unavailable(cx: &mut TestAppContext) {
        let host = FakeHost::new(None);
        install(cx, host);
        let result = result(
            cx,
            STAGE,
            json!({"paths": ["src/lib.rs"]}),
            Actor::Automation,
        );
        assert_eq!(
            outcome(&result).expect_err("no repository").code,
            CommandErrorCode::Unavailable
        );
    }

    #[gpui::test]
    fn git_checkout_of_an_unknown_ref_is_no_target(cx: &mut TestAppContext) {
        let host = FakeHost::new(Some(target()));
        *host.result.borrow_mut() = Err(CommandError::no_target("unknown ref"));
        install(cx, host.clone());
        let result = result(
            cx,
            CHECKOUT,
            json!({"ref": "does-not-exist"}),
            Actor::Automation,
        );
        assert_eq!(
            outcome(&result).expect_err("unknown ref").code,
            CommandErrorCode::NoTarget
        );
    }

    #[gpui::test]
    fn stage_all_button_dispatches_git_stage_all(cx: &mut TestAppContext) {
        let host = FakeHost::new(Some(target()));
        install(cx, host.clone());
        cx.update(|cx| dispatch_stage_all(cx, None));
        cx.run_until_parked();
        assert_eq!(host.executed.borrow().as_slice(), &[GitCommand::StageAll]);
    }
}
