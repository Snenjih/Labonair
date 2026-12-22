// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! SFTP commands run against the SFTP view resolved by the owning workspace.

use gpui::{App, Entity, Task};
use labonair_commands::{decision_channel, Call, Commands, Decision, Handler};
use labonair_commands_core::{
    Access, Actor, ArgKind, ArgSpec, CommandContext, CommandDescriptor, CommandError, CommandIcon,
    CommandId, CommandRegistryError, CommandResult, ResultSchema, Scope,
};
use labonair_transfers::{TransferDirection, TransferRequest};
use serde::Deserialize;
use serde_json::{json, Value};
use std::rc::Rc;

use crate::view::Side;
use crate::SftpView;

pub const UPLOAD: CommandId = CommandId::new("sftp::Upload");
pub const DOWNLOAD: CommandId = CommandId::new("sftp::Download");
pub const DELETE: CommandId = CommandId::new("sftp::Delete");
pub const RENAME: CommandId = CommandId::new("sftp::Rename");
pub const MKDIR: CommandId = CommandId::new("sftp::Mkdir");
pub const REFRESH: CommandId = CommandId::new("sftp::Refresh");
pub const OPEN_REMOTE_FILE: CommandId = CommandId::new("sftp::OpenRemoteFile");

/// Workspace supplies the SFTP view behind a resolved pane and owns the
/// remote editor lifecycle, which spans SFTP and editor panes.
pub trait SftpCommandHost {
    fn view_for_pane(&self, pane_id: &str, cx: &mut App) -> Result<Entity<SftpView>, CommandError>;

    fn open_remote_file(&self, pane_id: &str, path: String, cx: &mut App) -> Task<CommandResult>;
}

#[derive(Clone, Copy)]
enum SftpCommand {
    Upload,
    Download,
    Delete,
    Rename,
    Mkdir,
    Refresh,
    OpenRemoteFile,
}

#[derive(Deserialize)]
struct TransferArgs {
    src: String,
    dest: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum DeleteSide {
    Local,
    Remote,
}

impl From<DeleteSide> for Side {
    fn from(side: DeleteSide) -> Self {
        match side {
            DeleteSide::Local => Self::Local,
            DeleteSide::Remote => Self::Remote,
        }
    }
}

#[derive(Deserialize)]
struct DeleteArgs {
    side: DeleteSide,
    paths: Vec<String>,
}

#[derive(Deserialize)]
struct RenameArgs {
    path: String,
    name: String,
}

#[derive(Deserialize)]
struct MkdirArgs {
    path: String,
}

#[derive(Deserialize)]
struct OpenRemoteFileArgs {
    path: String,
}

fn descriptor(
    id: CommandId,
    title: &str,
    access: Access,
    command: SftpCommand,
) -> CommandDescriptor {
    let mut descriptor = CommandDescriptor::new(id, title, "SFTP")
        .without_palette_row()
        .with_contexts(&[CommandContext::Sftp])
        .with_access(access)
        .with_scope(Scope::Pane);
    match command {
        SftpCommand::Upload | SftpCommand::Download => {
            descriptor = descriptor
                .with_icon(CommandIcon::Download)
                .with_arg(ArgSpec::required("src", ArgKind::String, "Source path"))
                .with_arg(ArgSpec::required(
                    "dest",
                    ArgKind::String,
                    "Destination path",
                ))
                .with_result(ResultSchema::object([("transfer", ResultSchema::string())]));
        }
        SftpCommand::Delete => {
            descriptor = descriptor
                .with_icon(CommandIcon::Trash)
                .with_arg(
                    ArgSpec::required("side", ArgKind::String, "local or remote")
                        .with_enum(&["local", "remote"]),
                )
                .with_arg(ArgSpec::required(
                    "paths",
                    ArgKind::Array,
                    "Paths to delete",
                ))
                .confirms();
        }
        SftpCommand::Rename => {
            descriptor = descriptor
                .with_arg(ArgSpec::required("path", ArgKind::String, "Path to rename"))
                .with_arg(ArgSpec::required("name", ArgKind::String, "New name"));
        }
        SftpCommand::Mkdir => {
            descriptor = descriptor.with_arg(ArgSpec::required(
                "path",
                ArgKind::String,
                "Directory path to create",
            ));
        }
        SftpCommand::OpenRemoteFile => {
            descriptor = descriptor
                .with_icon(CommandIcon::File)
                .with_arg(ArgSpec::required(
                    "path",
                    ArgKind::String,
                    "Remote file path",
                ));
        }
        SftpCommand::Refresh => {
            descriptor = descriptor.with_icon(CommandIcon::Refresh);
        }
    }
    descriptor
}

fn command_specs() -> [(CommandId, &'static str, Access, SftpCommand); 7] {
    [
        (UPLOAD, "Upload", Access::Execute, SftpCommand::Upload),
        (DOWNLOAD, "Download", Access::Execute, SftpCommand::Download),
        (DELETE, "Delete", Access::Destructive, SftpCommand::Delete),
        (RENAME, "Rename", Access::Change, SftpCommand::Rename),
        (MKDIR, "New Directory", Access::Change, SftpCommand::Mkdir),
        (REFRESH, "Refresh", Access::Read, SftpCommand::Refresh),
        (
            OPEN_REMOTE_FILE,
            "Open Remote File",
            Access::Change,
            SftpCommand::OpenRemoteFile,
        ),
    ]
}

pub fn command_descriptors() -> Vec<CommandDescriptor> {
    command_specs()
        .into_iter()
        .map(|(id, title, access, command)| descriptor(id, title, access, command))
        .collect()
}

pub fn register_commands(
    commands: &mut Commands,
    host: Rc<dyn SftpCommandHost>,
) -> Result<(), CommandRegistryError> {
    for (id, title, access, command) in command_specs() {
        commands.register(
            descriptor(id, title, access, command),
            handler(host.clone(), command),
        )?;
    }
    Ok(())
}

fn handler(host: Rc<dyn SftpCommandHost>, command: SftpCommand) -> Handler {
    Rc::new(move |call, cx| run(host.as_ref(), command, call, cx))
}

fn run(
    host: &dyn SftpCommandHost,
    command: SftpCommand,
    call: Call,
    cx: &mut App,
) -> Task<CommandResult> {
    let Some(pane_id) = call.target.pane.as_deref() else {
        return Task::ready(Err(CommandError::no_target("an SFTP pane is required")));
    };
    if matches!(command, SftpCommand::OpenRemoteFile) {
        let args = match serde_json::from_value::<OpenRemoteFileArgs>(call.args) {
            Ok(args) => args,
            Err(error) => return Task::ready(Err(CommandError::bad_args(error.to_string()))),
        };
        if args.path.trim().is_empty() || !args.path.starts_with('/') {
            return Task::ready(Err(CommandError::bad_args(
                "`path` must be an absolute remote path",
            )));
        }
        return host.open_remote_file(pane_id, args.path, cx);
    }
    let view = match host.view_for_pane(pane_id, cx) {
        Ok(view) => view,
        Err(error) => return Task::ready(Err(error)),
    };
    match command {
        SftpCommand::Upload | SftpCommand::Download => {
            let args = match serde_json::from_value::<TransferArgs>(call.args) {
                Ok(args) => args,
                Err(error) => return Task::ready(Err(CommandError::bad_args(error.to_string()))),
            };
            let (src_side, dest_side) = if matches!(command, SftpCommand::Upload) {
                (Side::Local, Side::Remote)
            } else {
                (Side::Remote, Side::Local)
            };
            if !absolute_path(&args.src, src_side) || !absolute_path(&args.dest, dest_side) {
                return Task::ready(Err(CommandError::bad_args(
                    "`src` and `dest` must be absolute paths for their transfer sides",
                )));
            }
            let (session_id, service) = match view.read(cx).transfer_context() {
                Some(context) => context,
                None => {
                    return Task::ready(Err(CommandError::unavailable(
                        "the SFTP session is not connected",
                    )))
                }
            };
            let request = TransferRequest {
                session_id,
                host_id: view.read(cx).host_id().to_owned(),
                src_path: args.src,
                dest_path: args.dest,
                direction: if matches!(command, SftpCommand::Upload) {
                    TransferDirection::Upload
                } else {
                    TransferDirection::Download
                },
            };
            cx.spawn(async move |_| {
                service
                    .enqueue(request)
                    .await
                    .map(|transfer| json!({ "transfer": transfer }))
                    .map_err(CommandError::failed)
            })
        }
        SftpCommand::Delete => {
            let args = match serde_json::from_value::<DeleteArgs>(call.args) {
                Ok(args) => args,
                Err(error) => return Task::ready(Err(CommandError::bad_args(error.to_string()))),
            };
            if args.paths.is_empty() {
                return Task::ready(Err(CommandError::bad_args("`paths` must not be empty")));
            }
            let side = Side::from(args.side);
            let paths = match validate_paths(&args.paths, side) {
                Ok(paths) => paths,
                Err(error) => return Task::ready(Err(error)),
            };
            if let Err(error) = view.read(cx).ensure_side_available(side) {
                return Task::ready(Err(error));
            }
            if call.actor == Actor::Automation {
                if !call.force {
                    return Task::ready(Err(CommandError::confirmation_required(
                        "deleting SFTP paths requires confirmation; pass `force: true` to proceed",
                    )));
                }
                return start_delete(view, side, paths, cx);
            }
            let (reply, receiver) = decision_channel();
            view.update(cx, |view, cx| {
                view.request_delete_confirmation(side, paths.clone(), reply, cx)
            });
            cx.spawn(async move |cx| {
                if receiver.await != Decision::Confirmed {
                    return Err(CommandError::cancelled());
                }
                let task = cx
                    .update(|cx| start_delete(view, side, paths, cx))
                    .map_err(|_| CommandError::unavailable("the application is shutting down"))?;
                task.await
            })
        }
        SftpCommand::Rename => {
            let args = match serde_json::from_value::<RenameArgs>(call.args) {
                Ok(args) => args,
                Err(error) => return Task::ready(Err(CommandError::bad_args(error.to_string()))),
            };
            let task = view.update(cx, |view, cx| view.command_rename(args.path, args.name, cx));
            cx.spawn(async move |_| task.await.map(|()| Value::Null))
        }
        SftpCommand::Mkdir => {
            let args = match serde_json::from_value::<MkdirArgs>(call.args) {
                Ok(args) => args,
                Err(error) => return Task::ready(Err(CommandError::bad_args(error.to_string()))),
            };
            let task = view.update(cx, |view, cx| view.command_mkdir(args.path, cx));
            cx.spawn(async move |_| task.await.map(|()| Value::Null))
        }
        SftpCommand::Refresh => {
            let task = view.update(cx, |view, cx| view.command_refresh(cx));
            cx.spawn(async move |_| task.await.map(|()| Value::Null))
        }
        SftpCommand::OpenRemoteFile => Task::ready(Ok(Value::Null)),
    }
}

fn validate_paths(paths: &[String], side: Side) -> Result<Vec<String>, CommandError> {
    if paths
        .iter()
        .any(|path| path.trim().is_empty() || !absolute_path(path, side))
    {
        return Err(CommandError::bad_args(
            "`paths` must contain absolute paths for the selected side",
        ));
    }
    Ok(paths.to_vec())
}

fn absolute_path(path: &str, side: Side) -> bool {
    match side {
        Side::Local => std::path::Path::new(path).is_absolute(),
        Side::Remote => path.starts_with('/'),
    }
}

fn start_delete(
    view: Entity<SftpView>,
    side: Side,
    paths: Vec<String>,
    cx: &mut App,
) -> Task<CommandResult> {
    let task = view.update(cx, |view, cx| view.command_delete_now(side, paths, cx));
    cx.spawn(async move |_| task.await.map(|()| Value::Null))
}

#[cfg(test)]
mod tests {
    use std::{
        path::PathBuf,
        sync::{Arc, Mutex},
        time::{Duration, Instant},
    };

    use gpui::{AppContext as _, TestAppContext};
    use labonair_commands::test_support::{FakeHostAccess, FakeResolver};
    use labonair_commands::{dispatch, CommandServices, Commands, TargetResolver};
    use labonair_commands_core::{
        Actor, CommandError, CommandErrorCode, CommandResult, CommandTarget, Decision, HostAccess,
        ResolvedTarget,
    };
    use labonair_sftp::{
        BoxFuture as SftpFuture, RemoteEntry, SftpBrowserService, SftpSessionHandle,
        SftpSessionService,
    };
    use labonair_ssh::{
        BoxFuture as SshFuture, LabonairError, PromptAnswer, PromptRequestId, SharedSshEventSink,
        SshConnectRequest, SshConnectionService, SshRemoteCommandService, SshSessionId,
    };
    use labonair_transfers::{
        BoxFuture as TransferFuture, TransferRequest, TransferResolution, TransferService,
    };
    use serde_json::{json, Value};

    use super::*;
    use crate::{SftpCommandDispatch, SftpServices};

    const SFTP_PANE: &str = "pane:sftp";

    struct TestAdapters;

    impl SshConnectionService for TestAdapters {
        fn connect<'a>(
            &'a self,
            _request: SshConnectRequest,
            _events: SharedSshEventSink,
        ) -> SshFuture<'a, Result<(), LabonairError>> {
            Box::pin(async { Ok(()) })
        }

        fn disconnect<'a>(
            &'a self,
            _session_id: SshSessionId,
        ) -> SshFuture<'a, Result<(), String>> {
            Box::pin(async { Ok(()) })
        }

        fn trust_host<'a>(
            &'a self,
            _session_id: SshSessionId,
            _prompt_request_id: Option<PromptRequestId>,
            _accepted: bool,
        ) -> SshFuture<'a, Result<(), String>> {
            Box::pin(async { Ok(()) })
        }

        fn answer_prompt<'a>(
            &'a self,
            _session_id: SshSessionId,
            _request_id: PromptRequestId,
            _answer: PromptAnswer,
        ) -> SshFuture<'a, Result<(), String>> {
            Box::pin(async { Ok(()) })
        }
    }

    impl SshRemoteCommandService for TestAdapters {
        fn chown<'a>(
            &'a self,
            _session_id: SshSessionId,
            _path: String,
            _owner: String,
            _group: String,
        ) -> SshFuture<'a, Result<(), String>> {
            Box::pin(async { Ok(()) })
        }

        fn calculate_size<'a>(
            &'a self,
            _session_id: SshSessionId,
            _path: String,
        ) -> SshFuture<'a, Result<String, String>> {
            Box::pin(async { Ok(String::new()) })
        }
    }

    impl SftpSessionService for TestAdapters {
        fn open<'a>(
            &'a self,
            _ssh_session: SshSessionId,
        ) -> SftpFuture<'a, Result<SftpSessionHandle, LabonairError>> {
            Box::pin(std::future::pending())
        }

        fn close<'a>(&'a self, _session: SftpSessionHandle) -> SftpFuture<'a, Result<(), String>> {
            Box::pin(async { Ok(()) })
        }
    }

    impl SftpBrowserService for TestAdapters {
        fn read_dir<'a>(
            &'a self,
            _session: SftpSessionHandle,
            _path: String,
        ) -> SftpFuture<'a, Result<Vec<RemoteEntry>, LabonairError>> {
            Box::pin(std::future::pending())
        }

        fn rename<'a>(
            &'a self,
            _session: SftpSessionHandle,
            _old_path: String,
            _new_path: String,
        ) -> SftpFuture<'a, Result<(), LabonairError>> {
            Box::pin(std::future::pending())
        }

        fn delete<'a>(
            &'a self,
            _session: SftpSessionHandle,
            _paths: Vec<String>,
        ) -> SftpFuture<'a, Result<(), LabonairError>> {
            Box::pin(std::future::pending())
        }

        fn mkdir<'a>(
            &'a self,
            _session: SftpSessionHandle,
            _path: String,
            _recursive: bool,
        ) -> SftpFuture<'a, Result<(), LabonairError>> {
            Box::pin(std::future::pending())
        }

        fn create_file<'a>(
            &'a self,
            _session: SftpSessionHandle,
            _path: String,
        ) -> SftpFuture<'a, Result<(), LabonairError>> {
            Box::pin(std::future::pending())
        }

        fn chmod<'a>(
            &'a self,
            _session: SftpSessionHandle,
            _path: String,
            _mode: u32,
        ) -> SftpFuture<'a, Result<(), LabonairError>> {
            Box::pin(std::future::pending())
        }
    }

    impl TransferService for TestAdapters {
        fn enqueue<'a>(
            &'a self,
            _request: TransferRequest,
        ) -> TransferFuture<'a, Result<String, String>> {
            Box::pin(async { Err("unexpected transfer enqueue".into()) })
        }

        fn cancel<'a>(&'a self, _job_id: String) -> TransferFuture<'a, Result<(), String>> {
            Box::pin(async { Err("unexpected transfer cancel".into()) })
        }

        fn resolve<'a>(
            &'a self,
            _job_id: String,
            _resolution: TransferResolution,
        ) -> TransferFuture<'a, Result<(), String>> {
            Box::pin(async { Err("unexpected transfer resolution".into()) })
        }
    }

    impl labonair_transfers::TransferEventSource for TestAdapters {
        fn subscribe(&self) -> Box<dyn labonair_transfers::TransferEventReceiver> {
            Box::new(ClosedEvents)
        }
    }

    struct ClosedEvents;

    impl labonair_transfers::TransferEventReceiver for ClosedEvents {
        fn recv<'a>(
            &'a mut self,
        ) -> TransferFuture<
            'a,
            Result<labonair_transfers::TransferEvent, labonair_transfers::TransferEventError>,
        > {
            Box::pin(async { Err(labonair_transfers::TransferEventError::Closed) })
        }
    }

    struct TestHost {
        view: Entity<SftpView>,
    }

    impl SftpCommandHost for TestHost {
        fn view_for_pane(
            &self,
            pane_id: &str,
            _cx: &mut App,
        ) -> Result<Entity<SftpView>, CommandError> {
            if pane_id == SFTP_PANE {
                Ok(self.view.clone())
            } else {
                Err(CommandError::unavailable(
                    "the target pane is not an SFTP view",
                ))
            }
        }

        fn open_remote_file(
            &self,
            _pane_id: &str,
            _path: String,
            _cx: &mut App,
        ) -> Task<CommandResult> {
            Task::ready(Err(CommandError::unavailable(
                "the SFTP session is not connected",
            )))
        }
    }

    struct Root(PathBuf);

    impl Root {
        fn new() -> Self {
            static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            let path = std::env::temp_dir().join(format!(
                "labonair-sftp-command-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&path).expect("create SFTP command fixture");
            Self(path)
        }
    }

    impl Drop for Root {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn setup(
        cx: &mut TestAppContext,
        pane_id: &str,
        hosts: Vec<String>,
        access: HostAccess,
    ) -> (Entity<SftpView>, tokio::runtime::Runtime) {
        let runtime = tokio::runtime::Runtime::new().expect("test Tokio runtime");
        let view = cx.update(|cx| {
            labonair_notifications::init(cx);
            let theme = cx.new(|_| labonair_theme::ThemeStore::new(gpui::WindowAppearance::Dark));
            let adapters = Arc::new(TestAdapters);
            let view = cx.new(|cx| {
                SftpView::new(
                    SftpServices {
                        ssh: adapters.clone(),
                        ssh_remote: adapters.clone(),
                        sftp_session: adapters.clone(),
                        sftp_browser: adapters.clone(),
                        transfer_service: adapters.clone(),
                        transfer_events: adapters,
                        commands: SftpCommandDispatch {
                            open_local_file: CommandId::new("editor::OpenFile"),
                            edit_host: CommandId::new("host::Edit"),
                            new_terminal: CommandId::new("tab::NewTerminal"),
                            new_ssh: CommandId::new("tab::NewSsh"),
                            dispatch_app: Rc::new(|_, _, _| {}),
                            dispatch_pane: Rc::new(|_, _, _| {}),
                        },
                    },
                    runtime.handle().clone(),
                    theme,
                    "test-session".into(),
                    "test-host".into(),
                    "Test Host",
                    cx,
                )
            });
            let mut commands = Commands::default();
            register_commands(&mut commands, Rc::new(TestHost { view: view.clone() }))
                .expect("SFTP command registration");
            cx.set_global(commands);
            let resolver = FakeResolver::new(Ok(ResolvedTarget {
                pane: Some(pane_id.to_string()),
                hosts,
                ..Default::default()
            }));
            cx.set_global(CommandServices {
                resolver: Some(resolver as Rc<dyn TargetResolver>),
                host_access: Some(FakeHostAccess::new(Ok(access))),
                ..Default::default()
            });
            view
        });
        (view, runtime)
    }

    fn start(
        cx: &mut TestAppContext,
        id: CommandId,
        args: Value,
        actor: Actor,
    ) -> Arc<Mutex<Option<CommandResult>>> {
        let result = Arc::new(Mutex::new(None));
        let output = result.clone();
        cx.update(|cx| {
            let task = dispatch(cx, id, args, actor, CommandTarget::default());
            cx.spawn(async move |_| {
                *output.lock().expect("command result") = Some(task.await);
            })
            .detach();
        });
        cx.run_until_parked();
        result
    }

    fn finish(
        cx: &mut TestAppContext,
        result: &Arc<Mutex<Option<CommandResult>>>,
    ) -> CommandResult {
        let started = Instant::now();
        loop {
            cx.run_until_parked();
            if let Some(result) = result.lock().expect("command result").take() {
                return result;
            }
            assert!(
                started.elapsed() < Duration::from_secs(10),
                "command did not finish"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn run(cx: &mut TestAppContext, id: CommandId, args: Value, actor: Actor) -> CommandResult {
        let result = start(cx, id, args, actor);
        finish(cx, &result)
    }

    #[test]
    fn transfer_paths_must_be_absolute_for_their_sides() {
        assert!(absolute_path("/local/file", Side::Local));
        assert!(absolute_path("/remote/file", Side::Remote));
        assert!(!absolute_path("relative/file", Side::Local));
        assert!(!absolute_path("relative/file", Side::Remote));
    }

    #[test]
    fn delete_paths_keep_significant_whitespace() {
        let path = "/tmp/item ".to_string();
        assert_eq!(
            validate_paths(std::slice::from_ref(&path), Side::Local).expect("absolute path"),
            vec![path]
        );
    }

    #[gpui::test]
    fn sftp_delete_on_a_pane_of_a_blocked_host_is_denied_for_automation(cx: &mut TestAppContext) {
        let (_view, _runtime) = setup(
            cx,
            SFTP_PANE,
            vec!["blocked-host".into()],
            HostAccess::restricted(["blocked-host".into()], ["blocked-host".into()]),
        );
        let error = run(
            cx,
            DELETE,
            json!({"side": "local", "paths": ["/tmp/blocked-item"]}),
            Actor::Automation,
        )
        .expect_err("blocked host must deny automation before delete");
        assert_eq!(error.code, CommandErrorCode::Denied);
    }

    #[gpui::test]
    fn sftp_delete_without_force_requires_confirmation_for_automation(cx: &mut TestAppContext) {
        let (_view, _runtime) = setup(cx, SFTP_PANE, vec![], HostAccess::unrestricted());
        let error = run(
            cx,
            DELETE,
            json!({"side": "local", "paths": ["/tmp/automation-item"]}),
            Actor::Automation,
        )
        .expect_err("automation must confirm delete");
        assert_eq!(error.code, CommandErrorCode::ConfirmationRequired);
    }

    #[gpui::test]
    fn sftp_delete_waits_for_the_users_decision(cx: &mut TestAppContext) {
        let root = Root::new();
        let path = root.0.join("item.txt");
        std::fs::write(&path, "data").expect("create file to delete");
        let (view, _runtime) = setup(cx, SFTP_PANE, vec![], HostAccess::unrestricted());
        let result = start(
            cx,
            DELETE,
            json!({"side": "local", "paths": [path.to_string_lossy()]}),
            Actor::User,
        );
        assert!(path.exists(), "delete waits for the user's decision");
        assert!(result.lock().expect("command result").is_none());
        cx.update(|cx| {
            view.update(cx, |view, cx| {
                view.answer_delete_confirmation(Decision::Confirmed, cx)
            });
        });
        assert!(finish(cx, &result).is_ok());
        assert!(!path.exists(), "confirmed delete reaches the filesystem");
    }

    #[gpui::test]
    fn sftp_upload_on_a_disconnected_session_is_unavailable(cx: &mut TestAppContext) {
        let (_view, _runtime) = setup(cx, SFTP_PANE, vec![], HostAccess::unrestricted());
        let error = run(
            cx,
            UPLOAD,
            json!({"src": "/tmp/source", "dest": "/remote/destination"}),
            Actor::User,
        )
        .expect_err("upload needs a connected SFTP session");
        assert_eq!(error.code, CommandErrorCode::Unavailable);
    }

    #[gpui::test]
    fn sftp_command_on_a_terminal_pane_is_unavailable(cx: &mut TestAppContext) {
        let (_view, _runtime) = setup(cx, "pane:terminal", vec![], HostAccess::unrestricted());
        let error = run(cx, REFRESH, Value::Null, Actor::User)
            .expect_err("SFTP command cannot target a terminal pane");
        assert_eq!(error.code, CommandErrorCode::Unavailable);
    }
}
