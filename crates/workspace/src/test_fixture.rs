// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! A real [`Workspace`] in a GPUI test window. The session server is the real
//! one, in process, on a throwaway data directory; every other capability is a
//! fake that does nothing, except [`FakeRemoteFiles`], which tests script.

#![allow(
    clippy::unwrap_used,
    reason = "test code: a panic is the failure signal"
)]

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Once};
use std::time::{Duration, Instant};

use gpui::{AppContext, Entity, TestAppContext, VisualTestContext, WindowAppearance};
use labonair_git::*;
use labonair_hosts_ui::HostManagerView;
use labonair_mcp_core as mcp;
use labonair_sftp as sftp;
use labonair_ssh::{self as ssh, LabonairError};
use labonair_terminal_host::server::{ExitReason, Server, ServerConfig, ServerHandle};
use labonair_transfers as transfers;

use crate::server_workspace::{ConnectionState, ServerWorkspace};
use crate::{Workspace, WorkspaceDirs, WorkspaceRuntime, WorkspaceServices, WorkspaceShared};

const WAIT: Duration = Duration::from_secs(30);

/// The session client is process-wide, so one fixture exists at a time.
static SERIAL: Mutex<()> = Mutex::new(());
static COUNTER: AtomicUsize = AtomicUsize::new(0);

fn unavailable<T: Send + 'static>() -> ssh::BoxFuture<'static, Result<T, String>> {
    Box::pin(async { Err("not available in tests".to_string()) })
}

fn failed<T: Send + 'static>() -> ssh::BoxFuture<'static, Result<T, LabonairError>> {
    Box::pin(async { Err(LabonairError::Internal("not available in tests".into())) })
}

pub(crate) struct Inert {
    forwards: tokio::sync::watch::Sender<u64>,
    /// What the forward engine reports; publish with [`Inert::set_forwards`].
    forward_list: Mutex<Vec<ssh::ForwardInfo>>,
    /// `(passphrase, password)` of every SSH connect.
    pub connects: Mutex<Vec<(Option<String>, Option<String>)>>,
    git_workspace: Mutex<Option<(String, WorkspaceGitState)>>,
    git_diff_calls: Mutex<Vec<(String, bool)>>,
    git_project_diff_calls: Mutex<Vec<(String, String, String)>>,
}

impl Inert {
    pub(crate) fn set_forwards(&self, list: Vec<ssh::ForwardInfo>) {
        *self.forward_list.lock().unwrap() = list;
        self.forwards.send_modify(|revision| *revision += 1);
    }

    pub(crate) fn set_git_workspace(&self, root: String, state: WorkspaceGitState) {
        *self.git_workspace.lock().unwrap() = Some((root, state));
    }

    pub(crate) fn git_diff_calls(&self) -> Vec<(String, bool)> {
        self.git_diff_calls.lock().unwrap().clone()
    }

    pub(crate) fn git_project_diff_calls(&self) -> Vec<(String, String, String)> {
        self.git_project_diff_calls.lock().unwrap().clone()
    }
}

struct Silent;

impl ssh::SshEventReceiver for Silent {
    fn recv<'a>(&'a mut self) -> ssh::BoxFuture<'a, Option<ssh::SshConnectionEvent>> {
        Box::pin(std::future::pending())
    }
}

impl mcp::McpEventReceiver for Silent {
    fn recv<'a>(&'a mut self) -> mcp::BoxFuture<'a, Option<mcp::McpEvent>> {
        Box::pin(std::future::pending())
    }
}

impl ssh::SshEventSource for Inert {
    fn subscribe(&self) -> Box<dyn ssh::SshEventReceiver> {
        Box::new(Silent)
    }
}

impl mcp::McpEventSource for Inert {
    fn subscribe(&self) -> Box<dyn mcp::McpEventReceiver> {
        Box::new(Silent)
    }
}

impl mcp::McpSessionAccessService for Inert {
    fn set_session_grant(
        &self,
        _: mcp::SessionGrantRequest,
    ) -> mcp::BoxFuture<'_, Result<(), String>> {
        Box::pin(async { Ok(()) })
    }
}

impl mcp::McpTabOperationService for Inert {
    fn respond_tab_operation(
        &self,
        _: String,
        _: mcp::TabOpResult,
    ) -> mcp::BoxFuture<'_, Result<(), String>> {
        Box::pin(async { Ok(()) })
    }
}

impl GitService for Inert {
    fn is_repo(&self, _: String, _: Option<String>) -> GitFuture<bool> {
        let available = self.git_workspace.lock().unwrap().is_some();
        Box::pin(async move { Ok(available) })
    }
    fn repo_root(&self, _: String, _: Option<String>) -> GitFuture<String> {
        let root = self
            .git_workspace
            .lock()
            .unwrap()
            .as_ref()
            .map(|(root, _)| root.clone());
        Box::pin(async move { root.ok_or_else(|| "not available in tests".to_string()) })
    }
    fn workspace_state(&self, _: String, _: Option<String>) -> GitFuture<WorkspaceGitState> {
        let state = self
            .git_workspace
            .lock()
            .unwrap()
            .as_ref()
            .map(|(_, state)| state.clone());
        Box::pin(async move { state.ok_or_else(|| "not available in tests".to_string()) })
    }
    fn commit_header(
        &self,
        path: String,
        hash: String,
        _: Option<String>,
    ) -> GitFuture<CommitHeader> {
        let configured = self.git_workspace.lock().unwrap().is_some();
        self.git_project_diff_calls.lock().unwrap().push((
            "commit_header".to_string(),
            path,
            hash.clone(),
        ));
        Box::pin(async move {
            if configured {
                Ok(CommitHeader {
                    hash,
                    author_name: "Ada Lovelace".to_string(),
                    author_email: "ada@example.com".to_string(),
                    timestamp: 0,
                    message: "commit subject\n\nbody".to_string(),
                })
            } else {
                Err("not available in tests".to_string())
            }
        })
    }
    fn log(
        &self,
        _: String,
        _: Option<u32>,
        _: bool,
        _: Option<String>,
        _: Option<usize>,
    ) -> GitFuture<Vec<CommitInfo>> {
        Box::pin(async { Err("not available in tests".to_string()) })
    }
    fn diff(
        &self,
        _: String,
        file: String,
        staged: bool,
        _: Option<bool>,
        _: Option<bool>,
        _: Option<String>,
    ) -> GitFuture<String> {
        let configured = self.git_workspace.lock().unwrap().is_some();
        if configured {
            self.git_diff_calls
                .lock()
                .unwrap()
                .push((file.clone(), staged));
            Box::pin(async move {
                Ok(format!(
                    "diff --git a/{file} b/{file}\nindex 111..222 100644\n--- a/{file}\n+++ b/{file}\n@@ -1 +1 @@\n-old\n+new\n"
                ))
            })
        } else {
            Box::pin(async { Err("not available in tests".to_string()) })
        }
    }
    fn blame_line(
        &self,
        _: String,
        _: String,
        _: u32,
        _: Option<String>,
    ) -> GitFuture<GitBlameLine> {
        Box::pin(async { Err("not available in tests".to_string()) })
    }
    fn commit_diff(&self, path: String, hash: String, _: Option<String>) -> GitFuture<String> {
        self.git_project_diff_calls
            .lock()
            .unwrap()
            .push(("commit_diff".to_string(), path, hash));
        Box::pin(async { Ok(String::new()) })
    }
    fn stash_diff(&self, path: String, hash: String, _: Option<String>) -> GitFuture<String> {
        self.git_project_diff_calls
            .lock()
            .unwrap()
            .push(("stash_diff".to_string(), path, hash));
        Box::pin(async { Ok(String::new()) })
    }
    fn branch_diff(
        &self,
        path: String,
        base: String,
        head: String,
        _: Option<String>,
    ) -> GitFuture<String> {
        self.git_project_diff_calls.lock().unwrap().push((
            "branch_diff".to_string(),
            path,
            format!("{base}..{head}"),
        ));
        Box::pin(async { Ok(String::new()) })
    }
    fn stage_file(&self, _: String, _: String, _: Option<String>) -> GitFuture<()> {
        Box::pin(async { Err("not available in tests".to_string()) })
    }
    fn unstage_file(&self, _: String, _: String, _: Option<String>) -> GitFuture<()> {
        Box::pin(async { Err("not available in tests".to_string()) })
    }
    fn stage_hunk(&self, _: String, _: String, _: String, _: Option<String>) -> GitFuture<()> {
        Box::pin(async { Err("not available in tests".to_string()) })
    }
    fn unstage_hunk(&self, _: String, _: String, _: String, _: Option<String>) -> GitFuture<()> {
        Box::pin(async { Err("not available in tests".to_string()) })
    }
    fn discard_hunk(
        &self,
        _: String,
        _: String,
        _: String,
        _: bool,
        _: Option<String>,
    ) -> GitFuture<()> {
        Box::pin(async { Err("not available in tests".to_string()) })
    }
    fn discard_file(&self, _: String, _: String, _: Option<String>) -> GitFuture<()> {
        Box::pin(async { Err("not available in tests".to_string()) })
    }
    fn stage_all(&self, _: String, _: Option<String>) -> GitFuture<()> {
        Box::pin(async { Err("not available in tests".to_string()) })
    }
    fn unstage_all(&self, _: String, _: Option<String>) -> GitFuture<()> {
        Box::pin(async { Err("not available in tests".to_string()) })
    }
    fn discard_all(&self, _: String, _: Option<String>) -> GitFuture<()> {
        Box::pin(async { Err("not available in tests".to_string()) })
    }
    fn clean_untracked(&self, _: String, _: Option<String>) -> GitFuture<()> {
        Box::pin(async { Err("not available in tests".to_string()) })
    }
    fn commit(&self, _: String, _: String, _: bool, _: Option<String>) -> GitFuture<CommitResult> {
        Box::pin(async { Err("not available in tests".to_string()) })
    }
    fn push(
        &self,
        _: String,
        _: Option<String>,
        _: Option<String>,
        _: bool,
        _: Option<String>,
    ) -> GitFuture<String> {
        Box::pin(async { Err("not available in tests".to_string()) })
    }
    fn pull(&self, _: String, _: Option<String>, _: Option<String>) -> GitFuture<String> {
        Box::pin(async { Err("not available in tests".to_string()) })
    }
    fn fetch(&self, _: String, _: Option<String>, _: Option<String>) -> GitFuture<String> {
        Box::pin(async { Err("not available in tests".to_string()) })
    }
    fn abort(&self, _: String, _: Option<String>) -> GitFuture<()> {
        Box::pin(async { Err("not available in tests".to_string()) })
    }
    fn continue_operation(&self, _: String, _: Option<String>) -> GitFuture<()> {
        Box::pin(async { Err("not available in tests".to_string()) })
    }
    fn checkout_branch(&self, _: String, _: String, _: Option<String>) -> GitFuture<()> {
        Box::pin(async { Err("not available in tests".to_string()) })
    }
    fn create_branch(
        &self,
        _: String,
        _: String,
        _: Option<String>,
        _: bool,
        _: Option<String>,
    ) -> GitFuture<()> {
        Box::pin(async { Err("not available in tests".to_string()) })
    }
    fn delete_branch(&self, _: String, _: String, _: bool, _: Option<String>) -> GitFuture<()> {
        Box::pin(async { Err("not available in tests".to_string()) })
    }
    fn rename_branch(&self, _: String, _: String, _: String, _: Option<String>) -> GitFuture<()> {
        Box::pin(async { Err("not available in tests".to_string()) })
    }
    fn create_tag(
        &self,
        _: String,
        _: String,
        _: Option<String>,
        _: Option<String>,
        _: Option<String>,
    ) -> GitFuture<()> {
        Box::pin(async { Err("not available in tests".to_string()) })
    }
    fn delete_tag(&self, _: String, _: String, _: Option<String>) -> GitFuture<()> {
        Box::pin(async { Err("not available in tests".to_string()) })
    }
    fn push_tag(
        &self,
        _: String,
        _: String,
        _: Option<String>,
        _: Option<String>,
    ) -> GitFuture<String> {
        Box::pin(async { Err("not available in tests".to_string()) })
    }
    fn stash_push(
        &self,
        _: String,
        _: Option<String>,
        _: Option<bool>,
        _: Option<String>,
    ) -> GitFuture<()> {
        Box::pin(async { Err("not available in tests".to_string()) })
    }
    fn stash_pop(&self, _: String, _: String, _: Option<String>) -> GitFuture<()> {
        Box::pin(async { Err("not available in tests".to_string()) })
    }
    fn stash_apply(&self, _: String, _: String, _: Option<String>) -> GitFuture<()> {
        Box::pin(async { Err("not available in tests".to_string()) })
    }
    fn stash_drop(&self, _: String, _: String, _: Option<String>) -> GitFuture<()> {
        Box::pin(async { Err("not available in tests".to_string()) })
    }
    fn add_to_gitignore(&self, _: String, _: String, _: Option<String>) -> GitFuture<()> {
        Box::pin(async { Err("not available in tests".to_string()) })
    }
    fn add_to_exclude(&self, _: String, _: String, _: Option<String>) -> GitFuture<()> {
        Box::pin(async { Err("not available in tests".to_string()) })
    }
}

impl GitGraphService for Inert {
    fn is_repo(&self, _: String, _: Option<String>) -> GitFuture<bool> {
        Box::pin(async { Err("not available in tests".to_string()) })
    }
    fn repo_root(&self, _: String, _: Option<String>) -> GitFuture<String> {
        Box::pin(async { Err("not available in tests".to_string()) })
    }
    fn current_branch(&self, _: String, _: Option<String>) -> GitFuture<String> {
        Box::pin(async { Err("not available in tests".to_string()) })
    }
    fn log(
        &self,
        _: String,
        _: Option<u32>,
        _: bool,
        _: Option<String>,
        _: Option<usize>,
    ) -> GitFuture<Vec<CommitInfo>> {
        Box::pin(async { Err("not available in tests".to_string()) })
    }
    fn file_log(
        &self,
        _: String,
        _: String,
        _: Option<u32>,
        _: Option<String>,
        _: Option<usize>,
    ) -> GitFuture<Vec<CommitInfo>> {
        Box::pin(async { Err("not available in tests".to_string()) })
    }
    fn commit_numstat(&self, _: String, _: String, _: Option<String>) -> GitFuture<String> {
        Box::pin(async { Err("not available in tests".to_string()) })
    }
    fn commit_diff(&self, _: String, _: String, _: Option<String>) -> GitFuture<String> {
        Box::pin(async { Err("not available in tests".to_string()) })
    }
    fn checkout(&self, _: String, _: String, _: Option<String>) -> GitFuture<()> {
        Box::pin(async { Err("not available in tests".to_string()) })
    }
    fn cherry_pick(&self, _: String, _: String, _: Option<String>) -> GitFuture<()> {
        Box::pin(async { Err("not available in tests".to_string()) })
    }
    fn create_branch(
        &self,
        _: String,
        _: String,
        _: Option<String>,
        _: bool,
        _: Option<String>,
    ) -> GitFuture<()> {
        Box::pin(async { Err("not available in tests".to_string()) })
    }
}

impl ssh::SshConnectionService for Inert {
    fn connect<'a>(
        &'a self,
        request: ssh::SshConnectRequest,
        _: ssh::SharedSshEventSink,
    ) -> ssh::BoxFuture<'a, Result<(), LabonairError>> {
        self.connects
            .lock()
            .unwrap()
            .push((request.passphrase, request.password));
        Box::pin(async { Ok(()) })
    }
    fn disconnect<'a>(&'a self, _: ssh::SshSessionId) -> ssh::BoxFuture<'a, Result<(), String>> {
        unavailable()
    }
    fn trust_host<'a>(
        &'a self,
        _: ssh::SshSessionId,
        _: Option<ssh::PromptRequestId>,
        _: bool,
    ) -> ssh::BoxFuture<'a, Result<(), String>> {
        unavailable()
    }
    fn answer_prompt<'a>(
        &'a self,
        _: ssh::SshSessionId,
        _: ssh::PromptRequestId,
        _: ssh::PromptAnswer,
    ) -> ssh::BoxFuture<'a, Result<(), String>> {
        unavailable()
    }
}

impl ssh::SshRemoteCommandService for Inert {
    fn chown<'a>(
        &'a self,
        _: ssh::SshSessionId,
        _: String,
        _: String,
        _: String,
    ) -> ssh::BoxFuture<'a, Result<(), String>> {
        unavailable()
    }
    fn calculate_size<'a>(
        &'a self,
        _: ssh::SshSessionId,
        _: String,
    ) -> ssh::BoxFuture<'a, Result<String, String>> {
        unavailable()
    }
}

/// Answers each remote-edit upload with the next scripted outcome.
#[derive(Default)]
pub(crate) struct FakeRemoteFiles {
    pub saves: Mutex<VecDeque<Result<ssh::SshRemoteSave, String>>>,
}

impl ssh::SshRemoteFileService for FakeRemoteFiles {
    fn prepare_remote_edit<'a>(
        &'a self,
        _: ssh::SshSessionId,
        _: String,
        _: Option<u64>,
    ) -> ssh::BoxFuture<'a, Result<String, String>> {
        unavailable()
    }
    fn save_remote_edit<'a>(
        &'a self,
        _: ssh::SshSessionId,
        _: String,
        _: String,
        _: bool,
    ) -> ssh::BoxFuture<'a, Result<ssh::SshRemoteSave, String>> {
        let next = self.saves.lock().unwrap().pop_front();
        Box::pin(async move { next.unwrap_or_else(|| Err("unscripted save".into())) })
    }
    fn cleanup_remote_edit_temp<'a>(&'a self, _: String) -> ssh::BoxFuture<'a, Result<(), String>> {
        Box::pin(async { Ok(()) })
    }
}

impl ssh::SshForwardService for Inert {
    fn open<'a>(
        &'a self,
        _: ssh::ForwardOpenRequest,
    ) -> ssh::BoxFuture<'a, Result<ssh::ForwardId, String>> {
        unavailable()
    }
    fn close<'a>(&'a self, _: ssh::ForwardId) -> ssh::BoxFuture<'a, Result<(), String>> {
        unavailable()
    }
    fn restart<'a>(&'a self, _: ssh::ForwardId) -> ssh::BoxFuture<'a, Result<(), String>> {
        unavailable()
    }
    fn answer_prompt<'a>(
        &'a self,
        _: ssh::ForwardId,
        _: ssh::PromptRequestId,
        _: ssh::PromptAnswer,
    ) -> ssh::BoxFuture<'a, Result<(), String>> {
        unavailable()
    }
    fn attach_host<'a>(&'a self, _: String) -> ssh::BoxFuture<'a, Result<(), String>> {
        unavailable()
    }
    fn detach_host<'a>(&'a self, _: String) -> ssh::BoxFuture<'a, Result<(), String>> {
        unavailable()
    }
    fn list(&self) -> Vec<ssh::ForwardInfo> {
        self.forward_list.lock().unwrap().clone()
    }
    fn revision(&self) -> tokio::sync::watch::Receiver<u64> {
        self.forwards.subscribe()
    }
}

impl ssh::SshConnectionTester for Inert {
    fn test<'a>(
        &'a self,
        _: String,
        _: Option<String>,
        _: Option<String>,
        _: Option<u64>,
    ) -> ssh::BoxFuture<'a, Result<ssh::SshTestResult, LabonairError>> {
        failed()
    }
}

impl ssh::SshConfigService for Inert {
    fn parse<'a>(&'a self) -> ssh::BoxFuture<'a, Result<Vec<ssh::SshConfigEntry>, String>> {
        unavailable()
    }
    fn import<'a>(
        &'a self,
        _: Vec<ssh::SshConfigEntry>,
        _: ssh::ImportConflict,
    ) -> ssh::BoxFuture<'a, Result<Vec<String>, String>> {
        unavailable()
    }
    fn export<'a>(&'a self, _: Vec<String>) -> ssh::BoxFuture<'a, Result<String, String>> {
        unavailable()
    }
    fn write_export<'a>(
        &'a self,
        _: String,
        _: bool,
    ) -> ssh::BoxFuture<'a, Result<String, String>> {
        unavailable()
    }
}

impl sftp::SftpSessionService for Inert {
    fn open<'a>(
        &'a self,
        _: ssh::SshSessionId,
    ) -> sftp::BoxFuture<'a, Result<sftp::SftpSessionHandle, LabonairError>> {
        failed()
    }
    fn close<'a>(&'a self, _: sftp::SftpSessionHandle) -> sftp::BoxFuture<'a, Result<(), String>> {
        unavailable()
    }
}

impl sftp::SftpBrowserService for Inert {
    fn read_dir<'a>(
        &'a self,
        _: sftp::SftpSessionHandle,
        _: String,
    ) -> sftp::BoxFuture<'a, Result<Vec<sftp::RemoteEntry>, LabonairError>> {
        failed()
    }
    fn rename<'a>(
        &'a self,
        _: sftp::SftpSessionHandle,
        _: String,
        _: String,
    ) -> sftp::BoxFuture<'a, Result<(), LabonairError>> {
        failed()
    }
    fn delete<'a>(
        &'a self,
        _: sftp::SftpSessionHandle,
        _: Vec<String>,
    ) -> sftp::BoxFuture<'a, Result<(), LabonairError>> {
        failed()
    }
    fn mkdir<'a>(
        &'a self,
        _: sftp::SftpSessionHandle,
        _: String,
        _: bool,
    ) -> sftp::BoxFuture<'a, Result<(), LabonairError>> {
        failed()
    }
    fn create_file<'a>(
        &'a self,
        _: sftp::SftpSessionHandle,
        _: String,
    ) -> sftp::BoxFuture<'a, Result<(), LabonairError>> {
        failed()
    }
    fn chmod<'a>(
        &'a self,
        _: sftp::SftpSessionHandle,
        _: String,
        _: u32,
    ) -> sftp::BoxFuture<'a, Result<(), LabonairError>> {
        failed()
    }
}

impl transfers::TransferService for Inert {
    fn enqueue<'a>(
        &'a self,
        _: transfers::TransferRequest,
    ) -> transfers::BoxFuture<'a, Result<String, String>> {
        unavailable()
    }
    fn cancel<'a>(&'a self, _: String) -> transfers::BoxFuture<'a, Result<(), String>> {
        unavailable()
    }
    fn resolve<'a>(
        &'a self,
        _: String,
        _: transfers::TransferResolution,
    ) -> transfers::BoxFuture<'a, Result<(), String>> {
        unavailable()
    }
}

/// The real session server on `<data>/host`, on its own runtime thread.
struct TestServer {
    handle: ServerHandle,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl TestServer {
    fn start(data: PathBuf) -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        let thread = std::thread::spawn(move || {
            let runtime = tokio::runtime::Runtime::new().unwrap();
            runtime.block_on(async move {
                let server = Server::bind(ServerConfig::new(data)).unwrap();
                tx.send(server.handle()).unwrap();
                server.run().await;
            });
        });
        Self {
            handle: rx.recv().unwrap(),
            thread: Some(thread),
        }
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.handle.stop(ExitReason::Shutdown);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

pub(crate) struct Fixture {
    pub workspace: Entity<Workspace>,
    pub remote_files: Arc<FakeRemoteFiles>,
    pub services: Arc<Inert>,
    /// Root of everything the fixture writes.
    pub root: PathBuf,
    pub dirs: WorkspaceDirs,
    server: Option<TestServer>,
    _tokio: tokio::runtime::Runtime,
    _serial: MutexGuard<'static, ()>,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.server.take();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl Fixture {
    /// A Workspace connected to its session server, holding an empty Space.
    pub(crate) fn new(cx: &mut TestAppContext) -> (Self, &mut VisualTestContext) {
        Self::new_with_host_view(cx, labonair_hosts_host::HostView::disconnected())
    }

    pub(crate) fn new_with_host_view(
        cx: &mut TestAppContext,
        host_view: labonair_hosts_host::HostView,
    ) -> (Self, &mut VisualTestContext) {
        let serial = SERIAL.lock().unwrap_or_else(|p| p.into_inner());
        static SHELL: Once = Once::new();
        SHELL.call_once(|| std::env::set_var("SHELL", "/bin/sh"));
        cx.executor().allow_parking();

        // Short: a Unix socket path is limited to about 100 bytes.
        let root = PathBuf::from(format!(
            "/tmp/lwf-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&root);
        let dirs = WorkspaceDirs {
            data: root.join("data"),
            config: root.join("config"),
        };
        std::fs::create_dir_all(&dirs.data).unwrap();
        let server = TestServer::start(dirs.data.clone());
        let tokio = tokio::runtime::Runtime::new().unwrap();
        let handle = tokio.handle().clone();
        let inert = Arc::new(Inert {
            forwards: tokio::sync::watch::channel(0).0,
            forward_list: Mutex::default(),
            connects: Mutex::default(),
            git_workspace: Mutex::default(),
            git_diff_calls: Mutex::default(),
            git_project_diff_calls: Mutex::default(),
        });
        let remote_files = Arc::new(FakeRemoteFiles::default());

        let (theme, hosts, agent_access, background) = cx.update(|cx| {
            labonair_notifications::init(cx);
            let theme = cx.new(|_| crate::theme::ThemeStore::new(WindowAppearance::Dark));
            let hosts = cx.new(|cx| {
                HostManagerView::for_tests(
                    dirs.data.clone(),
                    inert.clone(),
                    inert.clone(),
                    handle.clone(),
                    theme.clone(),
                    cx,
                )
            });
            let agent_access = cx
                .new(|_| crate::agent_access::AgentAccessStore::new(inert.clone(), handle.clone()));
            let pulse = cx.new(|_| labonair_background_host::BackgroundPulse);
            let background = labonair_background_host::BackgroundHost::new(pulse, |_, _| None);
            (theme, hosts, agent_access, background)
        });

        let runtime = WorkspaceRuntime {
            registry: Arc::new(labonair_terminal::TerminalRegistry::new()),
            automation_events: Default::default(),
            background,
            tokio: handle,
            dirs: dirs.clone(),
        };
        let services = WorkspaceServices {
            daemon_services: labonair_terminal_host::proxy::DaemonServices::new(
                labonair_terminal_host::proxy::shared_access(dirs.data.clone(), Arc::new(|| 1_000)),
                labonair_terminal_host::proxy::ProxyContext {
                    bus: Default::default(),
                    hosts: Arc::new(|_, _| Err("not available in tests".to_string())),
                    transfer_config: Arc::new(|| unreachable!("no connect reaches the proxies")),
                    connected: Arc::new(|_| {}),
                },
            ),
            ssh: inert.clone(),
            ssh_remote: inert.clone(),
            ssh_remote_file: remote_files.clone(),
            ssh_forwards: inert.clone(),
            sftp_session: inert.clone(),
            sftp_browser: inert.clone(),
            git: inert.clone(),
            git_graph_service: inert.clone(),
            ssh_event_source: inert.clone(),
            mcp_event_source: inert.clone(),
            mcp_access: inert.clone(),
            mcp_tab_operations: inert.clone(),
            transfer_service: inert.clone(),
        };
        let shared = WorkspaceShared {
            theme,
            agent_access,
            host_view,
            hosts,
        };
        let restore = crate::session_v3::SpacesSnapshotV3::new(Vec::new(), 0);
        // Text inputs need the component library and its window root.
        cx.update(gpui_component::init);
        let mut inner = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let workspace =
                cx.new(|cx| Workspace::new(runtime, services, shared, Some(restore), window, cx));
            inner = Some(workspace.clone());
            gpui_component::Root::new(gpui::AnyView::from(workspace), window, cx)
        });
        let workspace = inner.unwrap();
        // Tests must not start whatever language servers this machine has.
        workspace.update(cx, |ws, _| {
            ws.language_servers = labonair_editor::LanguageServers::new(
                ws.tokio.clone(),
                Vec::new(),
                None,
                dirs.data.join("trusted_projects.json"),
            );
        });
        workspace.update(cx, |ws, cx| ws.connect_session_server(cx));
        let fixture = Self {
            workspace,
            remote_files,
            services: inert,
            root,
            dirs,
            server: Some(server),
            _tokio: tokio,
            _serial: serial,
        };
        fixture.wait(cx, "the startup Space", |ws, cx| {
            ws.shared_ready && ws.server_workspace.read(cx).state() == &ConnectionState::Connected
        });
        (fixture, cx)
    }

    /// Run the executors until `ready` holds; the server answers on its own
    /// threads, so this has to wait in real time.
    pub(crate) fn wait(
        &self,
        cx: &mut VisualTestContext,
        what: &str,
        mut ready: impl FnMut(&Workspace, &gpui::App) -> bool,
    ) {
        let start = Instant::now();
        loop {
            cx.run_until_parked();
            if self.workspace.read_with(cx, |ws, cx| ready(ws, cx)) {
                return;
            }
            assert!(start.elapsed() < WAIT, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Ids of the sessions the server currently holds.
    pub(crate) fn sessions(&self) -> Vec<u64> {
        self.session_states()
            .into_iter()
            .map(|(id, _)| id)
            .collect()
    }

    /// Every hosted session as `(id, status)`.
    pub(crate) fn session_states(&self) -> Vec<(u64, String)> {
        let client = labonair_terminal_host::client::HostClient::new(
            self.dirs.data.clone(),
            labonair_terminal_host::protocol::Hello::current("test", None),
        );
        client.reconnect().unwrap();
        let ids = client
            .list_sessions()
            .unwrap()
            .iter()
            .map(|s| (s.id, format!("{:?}", s.status)))
            .collect();
        client.disconnect();
        ids
    }

    /// From now on every question about stored Spaces fails.
    pub(crate) fn break_space_lookup(&self, cx: &mut VisualTestContext) {
        let data = self.dirs.data.clone();
        self.workspace.update(cx, |ws, cx| {
            ws.server_workspace = cx.new(|_| ServerWorkspace::new(data));
        });
    }

    /// Stop the server and leave a socket that accepts and never answers.
    pub(crate) fn stall_server(&mut self) -> std::os::unix::net::UnixListener {
        self.server.take();
        let paths = labonair_terminal_host::server::HostPaths::new(&self.dirs.data);
        let _ = std::fs::remove_file(&paths.socket);
        std::os::unix::net::UnixListener::bind(&paths.socket).unwrap()
    }

    pub(crate) fn stop_server(&mut self) {
        self.server.take();
    }
}
