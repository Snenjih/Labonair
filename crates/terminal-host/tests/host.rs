// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! In-process tests of the detached session host: the real server on a temp
//! socket, driven by a tiny client that keeps its own emulator (the way the
//! app will).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "integration test: a panic is the failure signal"
)]

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{sync_channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

use labonair_terminal_core::{
    scrollback, TermDimensions, TerminalColors, TerminalEmulator, TerminalEvent,
};
use labonair_terminal_host::client::{ClientError, HostClient, SessionSink};
use labonair_terminal_host::link::Link;
use labonair_terminal_host::protocol::*;
use labonair_terminal_host::server::*;
use tokio::io::AsyncWriteExt;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::UnixStream;
use tokio::task::JoinHandle;
use tokio::time::{sleep, timeout};

static COUNTER: AtomicUsize = AtomicUsize::new(0);
const WAIT: Duration = Duration::from_secs(20);

// ── Harness ──────────────────────────────────────────────────────────────────

struct Harness {
    dir: PathBuf,
    socket: PathBuf,
    handle: ServerHandle,
    task: JoinHandle<ExitReason>,
    _cleanup: DirGuard,
}

struct DirGuard(PathBuf);

impl Drop for DirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Harness {
    async fn start() -> Self {
        Self::start_with(|_| {}).await
    }

    /// A host on an explicit data dir (a later daemon lifetime of the same dir).
    async fn start_in(dir: PathBuf) -> Self {
        // A shell forked by a concurrent test holds the previous host's lock
        let deadline = Instant::now() + WAIT;
        let server = loop {
            match Server::bind(ServerConfig::new(&dir)) {
                Err(ServerError::AlreadyRunning) if Instant::now() < deadline => {
                    sleep(Duration::from_millis(10)).await;
                }
                bound => break bound.expect("bind"),
            }
        };
        let socket = server.paths().socket.clone();
        let handle = server.handle();
        let task = tokio::spawn(server.run());
        Self {
            _cleanup: DirGuard(dir.clone()),
            dir,
            socket,
            handle,
            task,
        }
    }

    async fn start_with(tweak: impl FnOnce(&mut ServerConfig)) -> Self {
        let dir = PathBuf::from(format!(
            "/tmp/lh-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::SeqCst)
        ));
        let mut cfg = ServerConfig::new(&dir);
        tweak(&mut cfg);
        let server = Server::bind(cfg).expect("bind");
        let socket = server.paths().socket.clone();
        let handle = server.handle();
        let task = tokio::spawn(server.run());
        Self {
            _cleanup: DirGuard(dir.clone()),
            dir,
            socket,
            handle,
            task,
        }
    }

    async fn client(&self) -> Client {
        Client::connect(&self.socket).await
    }

    async fn shutdown(self) -> ExitReason {
        self.handle.stop(ExitReason::Shutdown);
        timeout(WAIT, self.task)
            .await
            .expect("run finishes")
            .unwrap()
    }
}

/// The client's local emulator, as the app keeps one.
struct Screen {
    emulator: TerminalEmulator,
    events: Receiver<TerminalEvent>,
}

impl Screen {
    fn new(cols: u16, rows: u16) -> Self {
        let (tx, events) = sync_channel(4096);
        let emulator = TerminalEmulator::new(
            TerminalColors::xterm_default(),
            TermDimensions::new(usize::from(cols), usize::from(rows)),
            tx,
        );
        Self { emulator, events }
    }

    fn feed(&mut self, bytes: &[u8]) {
        let _ = self.emulator.feed(bytes);
        let _ = self.emulator.take_pty_output();
        while self.events.try_recv().is_ok() {}
    }

    fn text(&self) -> String {
        self.emulator.render().to_text()
    }
}

struct Client {
    read: OwnedReadHalf,
    write: OwnedWriteHalf,
    screen: Screen,
    msgs: Vec<Message>,
    resyncs: usize,
    attachment_ids: HashMap<SessionId, TerminalAttachmentId>,
    sequences: HashMap<SessionId, u64>,
}

impl Client {
    async fn connect(socket: &PathBuf) -> Self {
        let mut client = Self::connect_raw(socket).await;
        client
            .send(Message::Hello(Hello::current("test", None)))
            .await;
        let ack = client.wait_msg(|m| matches!(m, Message::HelloAck(_))).await;
        assert!(matches!(ack, Message::HelloAck(a) if a.compatible));
        client
    }

    async fn connect_raw(socket: &PathBuf) -> Self {
        let stream = UnixStream::connect(socket).await.expect("connect");
        let (read, write) = stream.into_split();
        Self {
            read,
            write,
            screen: Screen::new(80, 24),
            msgs: Vec::new(),
            resyncs: 0,
            attachment_ids: HashMap::new(),
            sequences: HashMap::new(),
        }
    }

    async fn send(&mut self, message: Message) {
        let bytes = control_frame(&message).unwrap();
        self.write.write_all(&bytes).await.unwrap();
    }

    async fn input(&mut self, session: SessionId, text: &str) {
        let sequence = self.sequences.entry(session).or_default();
        *sequence += 1;
        let attachment = self.attachment_ids[&session];
        let bytes = sequenced_input_frame(session, attachment, *sequence, text.as_bytes());
        self.write.write_all(&bytes).await.unwrap();
    }

    /// Read and apply one frame.
    async fn step(&mut self) {
        let frame = timeout(WAIT, read_frame(&mut self.read))
            .await
            .expect("timed out waiting for a frame")
            .expect("protocol error")
            .expect("host closed the connection");
        match frame {
            Frame::Data {
                kind: DataKind::Output | DataKind::Snapshot,
                data,
                ..
            } => self.screen.feed(&data),
            Frame::Data {
                kind: DataKind::Resync,
                data,
                ..
            } => {
                let (cols, rows) = self.screen_size();
                self.screen = Screen::new(cols, rows);
                self.screen.feed(&data);
                self.resyncs += 1;
            }
            Frame::Data { .. } => {}
            Frame::Control(message) => {
                if let Message::Attached { cols, rows, .. } = message {
                    self.screen = Screen::new(cols, rows);
                }
                self.msgs.push(message);
            }
        }
    }

    fn screen_size(&self) -> (u16, u16) {
        let dims = self.screen.emulator.dimensions();
        (dims.columns as u16, dims.screen_lines as u16)
    }

    async fn wait_msg(&mut self, pred: impl Fn(&Message) -> bool) -> Message {
        loop {
            if let Some(i) = self.msgs.iter().position(&pred) {
                return self.msgs.remove(i);
            }
            self.step().await;
        }
    }

    async fn wait_text(&mut self, needle: &str) {
        let result = timeout(WAIT, async {
            while !self.screen.text().contains(needle) {
                self.step().await;
            }
        })
        .await;
        assert!(
            result.is_ok(),
            "never saw {needle:?}; screen:\n{}",
            self.screen.text()
        );
    }

    async fn create(&mut self, options: CreateOptions) -> SessionId {
        self.send(Message::CreateSession {
            req_id: 1,
            id: None,
            options,
            colors: None,
        })
        .await;
        match self
            .wait_msg(|m| matches!(m, Message::Created { .. } | Message::Error { .. }))
            .await
        {
            Message::Created { session, .. } => session,
            other => panic!("create failed: {other:?}"),
        }
    }

    async fn attach(&mut self, session: SessionId, cols: u16, rows: u16) -> Message {
        let attachment_id = *self.attachment_ids.entry(session).or_default();
        self.send(Message::Attach {
            session,
            cols,
            rows,
            attachment_id,
        })
        .await;
        self.wait_msg(|m| matches!(m, Message::Attached { .. }))
            .await
    }

    async fn sequenced_input(
        &mut self,
        session: SessionId,
        attachment_id: TerminalAttachmentId,
        sequence: u64,
        text: &str,
    ) {
        let bytes = sequenced_input_frame(session, attachment_id, sequence, text.as_bytes());
        self.write.write_all(&bytes).await.unwrap();
        let ack = self
            .wait_msg(|message| {
                matches!(
                    message,
                    Message::InputAck {
                        session: got_session,
                        attachment_id: got_attachment,
                        sequence: got_sequence,
                    } if *got_session == session
                        && *got_attachment == attachment_id
                        && *got_sequence >= sequence
                )
            })
            .await;
        assert!(matches!(ack, Message::InputAck { .. }));
    }

    async fn list(&mut self) -> Vec<SessionInfo> {
        self.send(Message::ListSessions { req_id: None }).await;
        match self
            .wait_msg(|m| matches!(m, Message::Sessions { .. }))
            .await
        {
            Message::Sessions { sessions, .. } => sessions,
            _ => unreachable!(),
        }
    }

    async fn resume_reports(
        &mut self,
        session: SessionId,
    ) -> Vec<labonair_terminal_core::resume_protocol::ResumeReport> {
        self.send(Message::ListProgramResumeReports {
            req_id: 91,
            session,
        })
        .await;
        match self
            .wait_msg(|message| matches!(message, Message::ProgramResumeReports { req_id: 91, .. }))
            .await
        {
            Message::ProgramResumeReports { reports, .. } => reports,
            _ => Vec::new(),
        }
    }
}

fn sh() -> CreateOptions {
    CreateOptions {
        shell: Some("/bin/sh".into()),
        env: vec![
            ("PATH".into(), "/usr/bin:/bin:/usr/sbin:/sbin".into()),
            ("PS1".into(), "$ ".into()),
            ("FOO".into(), "bar".into()),
        ],
        cols: 80,
        rows: 24,
        ..Default::default()
    }
}

// ── Tests ────────────────────────────────────────────────────────────────────

#[tokio::test]
async fn create_attach_echo_and_environment_is_exact() {
    // Mark the daemon's own environment; it must not reach the shell.
    std::env::set_var("LABONAIR_HOST_TEST_LEAK", "leaked");
    let host = Harness::start().await;
    let mut client = host.client().await;
    let id = client.create(sh()).await;
    client.attach(id, 80, 24).await;
    client
        .input(id, "echo hello-$((1+2)) [$LABONAIR_HOST_TEST_LEAK][$FOO]\n")
        .await;
    client.wait_text("hello-3 [][bar]").await;

    let sessions = client.list().await;
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].status, SessionStatus::Running);
    assert!(sessions[0].attached);
    host.shutdown().await;
}

#[tokio::test]
async fn osc7577_report_is_private_persisted_listable_and_clearable() {
    let host = Harness::start().await;
    let mut client = host.client().await;
    let session = client.create(sh()).await;
    client.attach(session, 80, 24).await;
    client
        .input(
            session,
            "body=pid=$$:time=$(date +%s):argv=bnZpbQ==; mac=$(printf '%s:%s' \"$body\" \"$OSC7577_TOKEN\" | sha256sum | cut -d' ' -f1); printf '\\033]7577;%s:mac=%s\\007' \"$body\" \"$mac\"\n",
        )
        .await;
    let update = client
        .wait_msg(|message| matches!(message, Message::ProgramResumeUpdate { .. }))
        .await;
    assert!(matches!(
        update,
        Message::ProgramResumeUpdate {
            result: labonair_terminal_host::protocol::ProgramResumeResult::Accepted { .. },
            ..
        }
    ));
    let reports = client.resume_reports(session).await;
    assert_eq!(reports.len(), 1);
    assert_eq!(
        reports[0].argv.as_deref(),
        Some(["nvim".to_owned()].as_slice())
    );
    assert!(!format!("{reports:?}").contains("OSC7577_TOKEN"));

    client
        .send(Message::ClearProgramResumeReport {
            req_id: 92,
            session,
            owner_pid: reports[0].pid,
        })
        .await;
    client
        .wait_msg(|message| matches!(message, Message::ProgramResumeCleared { req_id: 92 }))
        .await;
    assert!(client.resume_reports(session).await.is_empty());
}

/// A pane restored after its session died: the persisted history reaches the
/// daemon in `CreateOptions.replay_scrollback` and shows above the new prompt.
#[tokio::test]
async fn replayed_scrollback_of_a_restored_pane_is_visible_after_attach() {
    let host = Harness::start().await;
    let mut client = host.client().await;
    let id = client
        .create(CreateOptions {
            replay_scrollback: Some("OLD_HISTORY_LINE\r\n".into()),
            ..sh()
        })
        .await;
    client.attach(id, 80, 24).await;
    client.wait_text("OLD_HISTORY_LINE").await;
    host.shutdown().await;
}

#[tokio::test]
async fn output_while_detached_shows_up_in_the_next_snapshot() {
    let host = Harness::start().await;
    let mut client = host.client().await;
    let id = client.create(sh()).await;
    client.attach(id, 80, 24).await;
    client
        .input(
            id,
            "echo BACKGROUND-STARTED; (sleep 1; echo LATE-OUTPUT) &\n",
        )
        .await;
    client.wait_text("BACKGROUND-STARTED").await;
    client.send(Message::Detach { session: id }).await;
    sleep(Duration::from_millis(1800)).await;
    assert!(!client.list().await[0].attached);

    client.attach(id, 80, 24).await;
    // The snapshot frame follows `Attached`; pump until the screen has it.
    client.wait_text("LATE-OUTPUT").await;
    host.shutdown().await;
}

#[tokio::test]
async fn alt_screen_program_survives_reattach() {
    let host = Harness::start().await;
    let mut client = host.client().await;
    let id = client.create(sh()).await;
    client.attach(id, 80, 24).await;
    client
        .input(
            id,
            "printf '\\033[?1049h\\033[2J\\033[HALT-SCREEN-%s' TEXT; sleep 30\n",
        )
        .await;
    client.wait_text("ALT-SCREEN-TEXT").await;
    assert!(client.screen.emulator.is_alt_screen());

    client.send(Message::Detach { session: id }).await;
    client.attach(id, 80, 24).await;
    client.wait_text("ALT-SCREEN-TEXT").await;
    assert!(client.screen.emulator.is_alt_screen());

    // A different size on reattach is applied before the snapshot.
    client.attach(id, 100, 30).await;
    client.wait_text("ALT-SCREEN-TEXT").await;
    assert_eq!(client.screen_size(), (100, 30));
    host.shutdown().await;
}

#[tokio::test]
async fn multiple_clients_share_output_and_resize_has_one_controller() {
    let host = Harness::start().await;
    let mut a = host.client().await;
    let id = a.create(sh()).await;
    let Message::Attached {
        attachment_id: a_attachment,
        resize_controller: Some(a_controller),
        ..
    } = a.attach(id, 80, 24).await
    else {
        panic!("first attachment response");
    };
    assert_eq!(a_attachment, a_controller);
    let mut b = host.client().await;
    let Message::Attached {
        attachment_id: b_attachment,
        attached_count: 2,
        resize_controller: Some(controller),
        ..
    } = b.attach(id, 80, 24).await
    else {
        panic!("second attachment response");
    };
    assert_eq!(
        controller, a_attachment,
        "first attachment keeps resize control"
    );

    a.input(id, "echo from-a\n").await;
    b.input(id, "echo from-b\n").await;
    a.wait_text("from-a").await;
    b.wait_text("from-a").await;
    a.wait_text("from-b").await;
    b.wait_text("from-b").await;

    b.send(Message::Resize {
        session: id,
        cols: 100,
        rows: 30,
    })
    .await;
    assert!(matches!(
        b.wait_msg(
            |message| matches!(message, Message::Error { session: Some(got), .. } if *got == id)
        )
        .await,
        Message::Error { .. }
    ));
    b.send(Message::RequestResizeControl { session: id }).await;
    assert!(matches!(
        b.wait_msg(|message| matches!(message, Message::AttachmentState { session, resize_controller: Some(controller), .. } if *session == id && *controller == b_attachment)).await,
        Message::AttachmentState { .. }
    ));
    b.send(Message::Resize {
        session: id,
        cols: 100,
        rows: 30,
    })
    .await;
    let sessions = b.list().await;
    assert_eq!(sessions[0].attached_count, 2);
    assert_eq!(sessions[0].resize_controller, Some(b_attachment));
    assert_eq!((sessions[0].cols, sessions[0].rows), (100, 30));

    a.send(Message::Detach { session: id }).await;
    b.input(id, "echo after-a-left\n").await;
    b.wait_text("after-a-left").await;
    assert_eq!(b.list().await[0].attached_count, 1);
    host.shutdown().await;
}

/// Child-process target for `separate_process_clients_share_one_host_session`.
/// Running the integration binary normally has no `LH_PROCESS_*` variables,
/// so this helper exits immediately as an ordinary test.
#[tokio::test]
async fn subprocess_attachment_client_helper() {
    let (Some(socket), Some(session), Some(ready), Some(observed)) = (
        std::env::var_os("LH_PROCESS_SOCKET"),
        std::env::var("LH_PROCESS_SESSION")
            .ok()
            .and_then(|value| value.parse::<SessionId>().ok()),
        std::env::var_os("LH_PROCESS_READY"),
        std::env::var_os("LH_PROCESS_OBSERVED"),
    ) else {
        return;
    };
    let mut client = Client::connect(&PathBuf::from(socket)).await;
    client.attach(session, 80, 24).await;
    std::fs::write(ready, b"attached").expect("write ready marker");
    client.wait_text("PROCESS-BOUNDARY-OUTPUT").await;
    std::fs::write(observed, b"received").expect("write output marker");
}

struct ChildProcesses(Vec<Child>);

impl Drop for ChildProcesses {
    fn drop(&mut self) {
        for child in &mut self.0 {
            if child.try_wait().ok().flatten().is_none() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }
}

#[tokio::test]
async fn separate_process_clients_share_one_host_session() {
    let host = Harness::start().await;
    let mut owner = host.client().await;
    let session = owner.create(sh()).await;
    owner.attach(session, 80, 24).await;

    let helper = std::env::current_exe().expect("integration test executable");
    let mut children = ChildProcesses(Vec::new());
    let mut ready_paths = Vec::new();
    let mut observed_paths = Vec::new();
    for index in 0..2 {
        let ready = host.dir.join(format!("client-{index}.ready"));
        let observed = host.dir.join(format!("client-{index}.observed"));
        let child = Command::new(&helper)
            .arg("--exact")
            .arg("subprocess_attachment_client_helper")
            .arg("--nocapture")
            .env("LH_PROCESS_SOCKET", &host.socket)
            .env("LH_PROCESS_SESSION", session.to_string())
            .env("LH_PROCESS_READY", &ready)
            .env("LH_PROCESS_OBSERVED", &observed)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn attachment process");
        children.0.push(child);
        ready_paths.push(ready);
        observed_paths.push(observed);
    }

    let deadline = Instant::now() + WAIT;
    while ready_paths.iter().any(|path| !path.exists()) {
        assert!(Instant::now() < deadline, "child clients did not attach");
        assert!(
            children
                .0
                .iter_mut()
                .all(|child| child.try_wait().expect("check child status").is_none()),
            "an attachment child exited before signaling readiness"
        );
        sleep(Duration::from_millis(20)).await;
    }
    let sessions = owner.list().await;
    assert_eq!(sessions[0].attached_count, 3);

    owner.input(session, "echo PROCESS-BOUNDARY-OUTPUT\n").await;
    owner.wait_text("PROCESS-BOUNDARY-OUTPUT").await;
    while observed_paths.iter().any(|path| !path.exists()) {
        assert!(
            Instant::now() < deadline,
            "child clients did not receive output"
        );
        sleep(Duration::from_millis(20)).await;
    }
    for child in &mut children.0 {
        let status = timeout(WAIT, async {
            loop {
                if let Some(status) = child.try_wait().expect("check child status") {
                    break status;
                }
                sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("child client exits");
        assert!(
            status.success(),
            "child attachment process failed: {status}"
        );
    }
    host.shutdown().await;
}

#[tokio::test]
async fn sequenced_input_retries_are_acknowledged_without_duplicate_writes() {
    let host = Harness::start().await;
    let mut client = host.client().await;
    let id = client.create(sh()).await;
    let Message::Attached { attachment_id, .. } = client.attach(id, 80, 24).await else {
        panic!("attachment response");
    };
    client.input(id, "stty -echo\n").await;
    sleep(Duration::from_millis(50)).await;
    client
        .sequenced_input(id, attachment_id, 2, "printf 'ONCE-MARKER\\n'\n")
        .await;
    client.wait_text("ONCE-MARKER").await;
    client
        .sequenced_input(id, attachment_id, 2, "printf 'ONCE-MARKER\\n'\n")
        .await;
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(client.screen.text().matches("ONCE-MARKER").count(), 1);
    host.shutdown().await;
}

#[tokio::test]
async fn slow_client_overflows_into_a_resync_that_matches_the_truth() {
    let host = Harness::start_with(|cfg| cfg.queue_limit = 1).await;
    let mut client = host.client().await;
    let id = client.create(sh()).await;
    client.attach(id, 80, 24).await;
    client.input(id, "stty -echo\n").await;
    sleep(Duration::from_millis(50)).await;
    client.input(id, "seq 1 400000; echo DONE-MARKER\n").await;
    // Do not read: output cannot accumulate in this deliberately tiny queue,
    // while the PTY reader continues independently.
    sleep(Duration::from_millis(2500)).await;

    let result = timeout(WAIT, async {
        loop {
            let text = client.screen.text();
            if text.contains("DONE-MARKER") && text.trim_end().ends_with('$') {
                break;
            }
            client.step().await;
        }
    })
    .await;
    assert!(result.is_ok(), "screen:\n{}", client.screen.text());
    assert!(client.resyncs >= 1, "expected at least one resync");
    let after_resync = client.screen.text();

    // The resynced client state equals a fresh attach.
    client.send(Message::Detach { session: id }).await;
    client.attach(id, 80, 24).await;
    sleep(Duration::from_millis(300)).await;
    while let Ok(()) = timeout(Duration::from_millis(200), client.step()).await {}
    let trim =
        |text: String| -> Vec<String> { text.lines().map(|l| l.trim_end().to_string()).collect() };
    assert_eq!(trim(after_resync), trim(client.screen.text()));
    host.shutdown().await;
}

#[tokio::test]
async fn exited_session_stays_until_acked() {
    let host = Harness::start().await;
    let mut client = host.client().await;
    let id = client
        .create(CreateOptions {
            startup_command: Some("echo bye; exit 3".into()),
            ..sh()
        })
        .await;
    // Nobody is attached, so there is no push: poll the list.
    let sessions = timeout(WAIT, async {
        loop {
            let sessions = client.list().await;
            if sessions[0].status == SessionStatus::Exited {
                return sessions;
            }
            sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("session exits");
    assert_eq!(sessions[0].status, SessionStatus::Exited);
    assert_eq!(sessions[0].exit_code, Some(3));

    // Attaching still shows the final screen and the exit.
    client.attach(id, 80, 24).await;
    client.wait_text("bye").await;
    client
        .wait_msg(|m| matches!(m, Message::SessionExited { .. }))
        .await;

    client.send(Message::Ack { session: id }).await;
    assert!(client.list().await.is_empty());
    host.shutdown().await;
}

#[tokio::test]
async fn unacked_exited_session_expires() {
    let host = Harness::start_with(|cfg| cfg.exited_ttl = Duration::from_millis(300)).await;
    let mut client = host.client().await;
    client
        .create(CreateOptions {
            startup_command: Some("exit 0".into()),
            ..sh()
        })
        .await;
    sleep(Duration::from_millis(1500)).await;
    assert!(client.list().await.is_empty());
    host.shutdown().await;
}

#[tokio::test]
async fn kill_removes_the_session_and_its_process() {
    let host = Harness::start().await;
    let mut client = host.client().await;
    let id = client.create(sh()).await;
    client.send(Message::Kill { session: id }).await;
    assert!(client.list().await.is_empty());
    client.send(Message::Kill { session: id }).await;
    client
        .wait_msg(|m| matches!(m, Message::Error { .. }))
        .await;
    host.shutdown().await;
}

#[tokio::test]
async fn idle_daemon_exits_but_not_while_busy() {
    let jobs = Arc::new(AtomicBool::new(true));
    let hook = Arc::clone(&jobs);
    let mut host = Harness::start_with(|cfg| {
        cfg.idle_timeout = Duration::from_millis(400);
        cfg.jobs_active = Arc::new(move || hook.load(Ordering::SeqCst));
    })
    .await;

    // An active job keeps it alive.
    sleep(Duration::from_millis(900)).await;
    assert!(!host.task.is_finished());

    // So does a connected client, even with the job gone.
    let client = host.client().await;
    jobs.store(false, Ordering::SeqCst);
    sleep(Duration::from_millis(900)).await;
    assert!(!host.task.is_finished());

    // And a session.
    drop(client);
    let mut client = host.client().await;
    let id = client.create(sh()).await;
    drop(client);
    sleep(Duration::from_millis(900)).await;
    assert!(!host.task.is_finished());

    // Once the last session is gone it leaves after the timeout.
    let mut client = host.client().await;
    client.send(Message::Kill { session: id }).await;
    client.list().await;
    drop(client);
    let reason = timeout(Duration::from_secs(5), &mut host.task)
        .await
        .expect("daemon should exit by itself")
        .unwrap();
    assert_eq!(reason, ExitReason::Idle);
    assert!(!host.socket.exists(), "socket removed on exit");
}

#[tokio::test]
async fn single_instance_lock_and_stale_socket_cleanup() {
    let host = Harness::start().await;
    assert!(matches!(
        Server::bind(ServerConfig::new(&host.dir)),
        Err(ServerError::AlreadyRunning)
    ));

    use std::os::unix::fs::PermissionsExt;
    let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&host.socket), 0o600);
    assert_eq!(mode(host.socket.parent().unwrap()), 0o700);

    let dir = host.dir.clone();
    let socket = host.socket.clone();
    host.shutdown().await;
    // A crashed daemon leaves its socket file behind; a new one cleans it up.
    std::fs::create_dir_all(socket.parent().unwrap()).unwrap();
    std::fs::write(&socket, b"stale").unwrap();
    let again = Server::bind(ServerConfig::new(&dir)).expect("stale socket is replaced");
    let handle = again.handle();
    let task = tokio::spawn(again.run());
    handle.stop(ExitReason::Shutdown);
    task.await.unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn long_data_dirs_fall_back_to_a_short_socket_path() {
    let long = PathBuf::from(format!("/tmp/{}", "x".repeat(120)));
    let paths = HostPaths::new(&long);
    let uid = unsafe { libc_getuid() };
    assert!(paths.socket.starts_with(format!("/tmp/labonair-{uid}")));
    assert!(paths.socket.as_os_str().len() < 100);
    assert!(paths.lock.starts_with(&long), "lock stays in the data dir");
    let short = HostPaths::new(std::path::Path::new("/tmp/lh"));
    assert_eq!(short.socket, PathBuf::from("/tmp/lh/host/host.sock"));
}

extern "C" {
    #[link_name = "getuid"]
    fn libc_getuid() -> u32;
}

#[tokio::test]
async fn sigterm_path_persists_scrollback_for_replay() {
    let host = Harness::start().await;
    let mut client = host.client().await;
    let key = "00000000-0000-0000-0000-0000000000aa";
    let id = client
        .create(CreateOptions {
            persist_key: Some(key.into()),
            ..sh()
        })
        .await;
    client.attach(id, 80, 24).await;
    client.input(id, "echo persist-me\n").await;
    client.wait_text("persist-me").await;

    let dir = host.dir.clone();
    host.handle.stop(ExitReason::Signal);
    let reason = timeout(WAIT, async { host.task.await.unwrap() })
        .await
        .unwrap();
    assert_eq!(reason, ExitReason::Signal);
    let saved = scrollback::load(&dir, key, None).expect("scrollback persisted");
    assert!(saved.contains("persist-me"), "{saved}");
    // The client was told why it lost the session.
    let detached = client
        .wait_msg(|m| matches!(m, Message::Detached { .. }))
        .await;
    assert!(matches!(
        detached,
        Message::Detached {
            reason: DetachReason::Shutdown,
            ..
        }
    ));
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn shutdown_message_kills_everything() {
    let host = Harness::start().await;
    let mut client = host.client().await;
    client.create(sh()).await;
    client.send(Message::Shutdown).await;
    let reason = timeout(WAIT, async { host.task.await.unwrap() })
        .await
        .unwrap();
    assert_eq!(reason, ExitReason::Shutdown);
}

#[tokio::test]
async fn errors_are_typed_gone_for_unknown_sessions_and_list_echoes_req_id() {
    let host = Harness::start().await;
    let mut client = host.client().await;
    client
        .send(Message::Attach {
            session: 987_654,
            cols: 80,
            rows: 24,
            attachment_id: TerminalAttachmentId::new(),
        })
        .await;
    let error = client
        .wait_msg(|m| matches!(m, Message::Error { .. }))
        .await;
    assert!(
        matches!(
            error,
            Message::Error {
                kind: ErrorKind::Gone,
                session: Some(987_654),
                ..
            }
        ),
        "{error:?}"
    );
    client
        .send(Message::ListSessions { req_id: Some(41) })
        .await;
    let listed = client
        .wait_msg(|m| matches!(m, Message::Sessions { .. }))
        .await;
    assert!(matches!(
        listed,
        Message::Sessions {
            req_id: Some(41),
            ..
        }
    ));
    assert!(client.list().await.is_empty());
    host.shutdown().await;
}

/// B-05: a timed-out `list_sessions` must not shift later answers.
#[test]
fn timed_out_list_does_not_shift_the_next_answer() {
    use labonair_terminal_host::client::{HostClient, REQUEST_TIMEOUT};
    use std::io::{Read, Write};

    fn raw_frame(value: &serde_json::Value) -> Vec<u8> {
        let json = serde_json::to_vec(value).unwrap();
        let mut out = vec![0x80];
        out.extend_from_slice(&(json.len() as u32).to_le_bytes());
        out.extend_from_slice(&json);
        out
    }
    fn read_control(stream: &mut std::os::unix::net::UnixStream) -> serde_json::Value {
        let mut header = [0u8; 5];
        stream.read_exact(&mut header).unwrap();
        let mut body = vec![0u8; u32::from_le_bytes(header[1..].try_into().unwrap()) as usize];
        stream.read_exact(&mut body).unwrap();
        serde_json::from_slice(&body).unwrap()
    }

    let dir = PathBuf::from(format!(
        "/tmp/lh-fake-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::SeqCst)
    ));
    let _cleanup = DirGuard(dir.clone());
    let paths = HostPaths::new(&dir);
    std::fs::create_dir_all(&paths.dir).unwrap();
    let listener = std::os::unix::net::UnixListener::bind(&paths.socket).unwrap();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        assert_eq!(read_control(&mut stream)["type"], "hello");
        let ack = serde_json::json!({"type": "hello_ack", "revision": API_REVISION,
            "build_id": "fake", "pid": 1, "compatible": true,
            "session_count": 0, "started_at": 1});
        stream.write_all(&raw_frame(&ack)).unwrap();
        // First list: swallowed (the client times out). Second: answered.
        let mut lists = 0;
        loop {
            let message = read_control(&mut stream);
            if message["type"] != "list_sessions" {
                continue;
            }
            lists += 1;
            if lists == 2 {
                let mut reply = serde_json::json!({"type": "sessions", "sessions": []});
                if let Some(id) = message.get("req_id") {
                    reply["req_id"] = id.clone();
                }
                stream.write_all(&raw_frame(&reply)).unwrap();
                return;
            }
        }
    });

    let client = HostClient::new(dir.clone(), Hello::current("test", None));
    client.reconnect().unwrap();
    assert!(client.list_sessions().is_err(), "first list times out");
    let started = Instant::now();
    assert!(
        client.list_sessions().is_ok(),
        "the second list got the first one's slot"
    );
    assert!(started.elapsed() < REQUEST_TIMEOUT);
    server.join().unwrap();
}

#[tokio::test]
async fn incompatible_peer_only_gets_the_recovery_requests() {
    let host = Harness::start().await;
    let mut good = host.client().await;
    good.create(sh()).await;

    let mut old = Client::connect_raw(&host.socket).await;
    old.send(Message::Hello(Hello {
        revision: 1,
        build_id: "future".into(),
        scrollback_lines: None,
        tied_to_app: false,
    }))
    .await;
    let ack = old.wait_msg(|m| matches!(m, Message::HelloAck(_))).await;
    assert!(matches!(ack, Message::HelloAck(a) if !a.compatible && a.session_count == 1));
    old.send(Message::CreateSession {
        req_id: 9,
        id: None,
        options: sh(),
        colors: None,
    })
    .await;
    old.wait_msg(|m| matches!(m, Message::Error { .. })).await;
    assert_eq!(old.list().await.len(), 1);
    host.shutdown().await;
}

/// ADR 0006: the handshake names the older side.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn handshake_names_which_side_is_older() {
    let host = Harness::start().await;
    let dir = host.dir.clone();
    let direction = |proto: u32| {
        let hello = Hello {
            revision: proto,
            ..Hello::current("skew", None)
        };
        let client = HostClient::new(dir.clone(), hello);
        client.reconnect().unwrap();
        let Link::Incompatible { direction, .. } = client.current_link() else {
            panic!("proto {proto} must be incompatible");
        };
        let Err(ClientError::Incompatible {
            direction: failed, ..
        }) = client.create_session(sh(), None)
        else {
            panic!("create must be refused");
        };
        assert_eq!(failed, direction);
        let text = client.create_session(sh(), None).unwrap_err().to_string();
        client.disconnect();
        (direction, text)
    };
    let (older_app, text) = direction(API_REVISION - 1);
    assert_eq!(older_app, SkewDirection::AppOlder);
    assert!(text.contains("Update Labonair."), "{text}");
    assert!(!text.contains("Restart"), "{text}");
    let (older_host, text) = direction(API_REVISION + 1);
    assert_eq!(older_host, SkewDirection::HostOlder);
    assert!(
        text.contains("The background host is older than this app"),
        "{text}"
    );
    assert!(text.contains("Restart"), "{text}");
    host.shutdown().await;
}

#[tokio::test]
async fn garbage_and_missing_hello_do_not_take_the_host_down() {
    let host = Harness::start().await;
    let mut garbage = UnixStream::connect(&host.socket).await.unwrap();
    garbage
        .write_all(&[0x7f, 1, 2, 3, 4, 5, 6, 7, 8])
        .await
        .unwrap();
    let mut no_hello = Client::connect_raw(&host.socket).await;
    no_hello.send(Message::ListSessions { req_id: None }).await;
    // Both connections are dropped; a proper client still works.
    let mut client = host.client().await;
    assert!(client.list().await.is_empty());
    host.shutdown().await;
}

/// Not part of the normal run: raw PTY -> client throughput through the host.
/// `cargo test -p labonair-terminal-host --release -- --ignored --nocapture`
#[tokio::test]
#[ignore]
async fn throughput_sanity() {
    let host = Harness::start().await;
    let mut client = host.client().await;
    let id = client.create(sh()).await;
    client.attach(id, 120, 40).await;
    let started = std::time::Instant::now();
    client
        .input(id, "seq 1 3000000; echo THROUGHPUT-DONE\n")
        .await;
    client.wait_text("THROUGHPUT-DONE").await;
    let elapsed = started.elapsed();
    eprintln!("3M lines (~22 MB) via host in {elapsed:?}");
    host.shutdown().await;
}

/// B-02: when the controller leaves, the oldest remaining attachment takes
/// over (not the smallest random attachment id). Repeated so a lucky id
/// ordering cannot pass by accident.
#[tokio::test]
async fn controller_detach_hands_over_to_the_oldest_remaining_attachment() {
    let host = Harness::start().await;
    for round in 0..24 {
        let mut a = host.client().await;
        let id = a.create(sh()).await;
        a.attach(id, 80, 24).await;
        let mut b = host.client().await;
        let Message::Attached {
            attachment_id: b_att,
            ..
        } = b.attach(id, 80, 24).await
        else {
            panic!("b attach");
        };
        let mut c = host.client().await;
        c.attach(id, 80, 24).await;

        a.send(Message::Detach { session: id }).await;
        let want = |m: &Message| matches!(m, Message::AttachmentState { resize_controller: Some(r), attached_count: 2, .. } if *r == b_att);
        b.wait_msg(want).await;
        c.wait_msg(want).await;
        assert!(round < 24);

        // Explicit hand-over: c asks for control, b is told c has it.
        let c_att = c.attachment_ids[&id];
        c.send(Message::RequestResizeControl { session: id }).await;
        b.wait_msg(|m| {
            matches!(m, Message::AttachmentState { resize_controller: Some(r), .. } if *r == c_att)
        })
        .await;
        c.send(Message::Kill { session: id }).await;
    }
    host.shutdown().await;
}

/// B-13: retained per-attachment input sequences are bounded (detached
/// entries are kept for reconnect dedupe, ADR 0006 §4, but not forever).
#[tokio::test]
async fn retained_input_sequences_stay_bounded_across_attach_cycles() {
    let host = Harness::start().await;
    let mut a = host.client().await;
    let id = a.create(sh()).await;
    for _ in 0..100 {
        let mut c = host.client().await;
        let Message::Attached {
            attachment_id: att, ..
        } = c.attach(id, 80, 24).await
        else {
            panic!("attach");
        };
        c.sequenced_input(id, att, 1, "true\n").await;
        c.send(Message::Detach { session: id }).await;
        c.send(Message::ListSessions { req_id: None }).await;
        c.wait_msg(|m| matches!(m, Message::Sessions { .. })).await;
    }
    let count = host.handle.input_sequence_count(id).unwrap();
    assert!(count <= 32, "{count} sequences retained");
    host.shutdown().await;
}

/// B-11: the real exit status is reported, also for many children exiting at
/// once.
#[tokio::test]
async fn nonzero_exit_status_is_reported_for_a_burst_of_exits() {
    let host = Harness::start().await;
    let mut client = host.client().await;
    let mut ids = Vec::new();
    for _ in 0..24 {
        ids.push(
            client
                .create(CreateOptions {
                    startup_command: Some("exit 7".into()),
                    ..sh()
                })
                .await,
        );
    }
    timeout(WAIT, async {
        loop {
            let sessions = client.list().await;
            if sessions.iter().all(|s| s.status == SessionStatus::Exited) {
                for s in &sessions {
                    assert_eq!(s.exit_code, Some(7), "session {:?}", s.id);
                }
                return;
            }
            sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("all sessions exit");
    host.shutdown().await;
}

async fn print_400(client: &mut Client, id: SessionId) {
    client.attach(id, 80, 24).await;
    client.input(id, "seq 1 400\n").await;
    client.wait_text("\n400").await;
}

#[tokio::test]
async fn sessions_keep_their_own_scrollback_length() {
    let host = Harness::start().await;
    let mut client = host.client().await;
    let (ka, kb) = (
        "00000000-0000-0000-0000-0000000000a1",
        "00000000-0000-0000-0000-0000000000b1",
    );
    let a = client
        .create(CreateOptions {
            scrollback: Some(20),
            persist_key: Some(ka.into()),
            ..sh()
        })
        .await;
    let b = client
        .create(CreateOptions {
            scrollback: Some(300),
            persist_key: Some(kb.into()),
            ..sh()
        })
        .await;
    print_400(&mut client, a).await;
    print_400(&mut client, b).await;
    let dir = host.dir.clone();
    host.handle.stop(ExitReason::Signal);
    timeout(WAIT, host.task).await.unwrap().unwrap();
    let lines = |k| scrollback::load(&dir, k, None).unwrap().lines().count();
    let (la, lb) = (lines(ka), lines(kb));
    assert!(la < 80, "session a kept {la} lines");
    assert!(lb >= 300, "session b kept {lb} lines");
}

#[tokio::test]
async fn a_later_hello_does_not_change_the_default_or_existing_sessions() {
    let host = Harness::start().await;
    let hello = |lines| Message::Hello(Hello::current("test", Some(lines)));
    let mut first = Client::connect_raw(&host.socket).await;
    first.send(hello(30)).await;
    first.wait_msg(|m| matches!(m, Message::HelloAck(_))).await;
    let (kx, ky) = (
        "00000000-0000-0000-0000-0000000000c1",
        "00000000-0000-0000-0000-0000000000d1",
    );
    let x = first
        .create(CreateOptions {
            persist_key: Some(kx.into()),
            ..sh()
        })
        .await;
    let mut second = Client::connect_raw(&host.socket).await;
    second.send(hello(500)).await;
    second.wait_msg(|m| matches!(m, Message::HelloAck(_))).await;
    let y = second
        .create(CreateOptions {
            persist_key: Some(ky.into()),
            ..sh()
        })
        .await;
    print_400(&mut first, x).await;
    print_400(&mut second, y).await;
    let dir = host.dir.clone();
    host.handle.stop(ExitReason::Signal);
    timeout(WAIT, host.task).await.unwrap().unwrap();
    let lines = |k| scrollback::load(&dir, k, None).unwrap().lines().count();
    let (lx, ly) = (lines(kx), lines(ky));
    assert!(lx < 100, "existing session changed: {lx} lines");
    assert!(ly < 100, "later hello changed the default: {ly} lines");
}

#[tokio::test]
async fn untagged_sessions_of_two_daemon_lifetimes_persist_under_different_keys() {
    let dir = PathBuf::from(format!("/tmp/lh-{}-keys", std::process::id()));
    let mut files = Vec::new();
    let mut guards = Vec::new(); // the dir must outlive the first lifetime
    for text in ["FIRST-LIFETIME", "SECOND-LIFETIME"] {
        let host = Harness::start_in(dir.clone()).await;
        let mut client = host.client().await;
        let id = client.create(sh()).await;
        client.attach(id, 80, 24).await;
        client.input(id, &format!("echo {text}\n")).await;
        client.wait_text(text).await;
        host.handle.stop(ExitReason::Signal);
        timeout(WAIT, host.task).await.unwrap().unwrap();
        guards.push(host._cleanup);
        files = std::fs::read_dir(dir.join("scrollback"))
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
    }
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(
        files.len(),
        2,
        "second lifetime overwrote the first: {files:?}"
    );
}

/// F-05: shutdown with several sessions whose shells ignore SIGHUP must retire
/// them concurrently (~2 s grace once), not one after another (~2 s each), and
/// dropping the runtime (as `labonair-host` main does) waits for that to finish.
#[test]
fn shutdown_retires_stubborn_sessions_in_parallel() {
    use std::os::unix::fs::PermissionsExt;
    const SESSIONS: usize = 4;
    let script = PathBuf::from(format!(
        "/tmp/lh-stubborn-{}-{}.sh",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::write(
        &script,
        "#!/bin/sh\ntrap '' HUP TERM\nwhile :; do sleep 1; done\n",
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let host = Harness::start().await;
        let mut client = host.client().await;
        for _ in 0..SESSIONS {
            let mut options = sh();
            options.shell = Some(script.to_string_lossy().into_owned());
            client.create(options).await;
        }
        sleep(Duration::from_millis(500)).await; // let every shell install its trap
        host.shutdown().await;
    });
    let started = Instant::now();
    drop(runtime);
    let elapsed = started.elapsed();
    std::fs::remove_file(&script).ok();
    eprintln!("runtime drop took {elapsed:?} for {SESSIONS} stubborn sessions");
    assert!(
        // Well above the parallel time on a loaded CI runner, still below serial.
        elapsed < Duration::from_secs(7),
        "serial retire would take ~{}s, took {elapsed:?}",
        SESSIONS * 2
    );
}

#[tokio::test]
async fn program_notifications_reach_only_the_resize_lease_holder() {
    let host = Harness::start().await;
    let mut first = host.client().await;
    let id = first.create(sh()).await;
    first.attach(id, 80, 24).await;
    let mut second = host.client().await;
    second.attach(id, 80, 24).await;
    // The marker is split so the echoed command line cannot match it.
    first
        .input(id, "printf '\\033]9;hosted\\007'; echo DO''NE\n")
        .await;
    let message = first
        .wait_msg(|m| matches!(m, Message::TerminalNotification { .. }))
        .await;
    assert!(matches!(message, Message::TerminalNotification { body, .. } if body == "hosted"));
    second.wait_text("DONE").await;
    // A later attach gets a snapshot; nothing is raised again. The session
    // list round trip flushes everything queued before it.
    let mut third = host.client().await;
    third.attach(id, 80, 24).await;
    third.wait_text("DONE").await;
    for client in [&mut second, &mut third] {
        client.send(Message::ListSessions { req_id: Some(9) }).await;
        while !client
            .msgs
            .iter()
            .any(|m| matches!(m, Message::Sessions { .. }))
        {
            client.step().await;
        }
        assert!(!client
            .msgs
            .iter()
            .any(|m| matches!(m, Message::TerminalNotification { .. })));
    }
}

/// session ids restart with every daemon lifetime. A client that
/// reconnects to a restarted daemon must not attach its old panes to whatever
/// session now carries the same id.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reconnecting_to_a_restarted_host_never_adopts_a_reused_session_id() {
    #[derive(Default)]
    struct Recorder {
        attached: AtomicUsize,
        gone: AtomicUsize,
    }
    impl SessionSink for Recorder {
        fn attached(&self, _: u16, _: u16) {
            self.attached.fetch_add(1, Ordering::SeqCst);
        }
        fn snapshot(&self, _: &[u8], _: bool) {}
        fn output(&self, _: &[u8]) {}
        fn exited(&self, _: Option<i32>) {}
        fn detached(&self, _: DetachReason) {}
        fn error(&self, kind: ErrorKind, _: &str) {
            if kind == ErrorKind::Gone {
                self.gone.fetch_add(1, Ordering::SeqCst);
            }
        }
        fn disconnected(&self) {}
    }
    async fn until(what: &str, done: impl Fn() -> bool) {
        let deadline = Instant::now() + WAIT;
        while !done() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            sleep(Duration::from_millis(10)).await;
        }
    }

    let first = Harness::start().await;
    let dir = first.dir.clone();
    let client = HostClient::new(dir.clone(), Hello::current("test", None));
    client.reconnect().unwrap();
    let id = client.create_session(sh(), None).unwrap();
    let pane = Arc::new(Recorder::default());
    client.register(id, pane.clone());
    client.attach(id, 80, 24).unwrap();
    until("attach", || pane.attached.load(Ordering::SeqCst) == 1).await;
    first.handle.stop(ExitReason::Shutdown);
    let _ = timeout(WAIT, first.task).await.expect("first host ends");
    until("disconnect", || !client.is_connected()).await;

    let second = Harness::start_in(dir.clone()).await;
    let other = HostClient::new(dir, Hello::current("test", None));
    other.reconnect().unwrap();
    assert_eq!(other.create_session(sh(), None).unwrap(), id, "id reused");

    client.reconnect().unwrap();
    client.list_sessions().unwrap(); // round trip: any attach was answered
    assert_eq!(
        pane.gone.load(Ordering::SeqCst),
        1,
        "old session reported gone"
    );
    assert_eq!(
        pane.attached.load(Ordering::SeqCst),
        1,
        "stranger not attached"
    );
    second.shutdown().await;
}

/// ADR 0006: an idle client learns at once that the host went away; a
/// requested `disconnect()` publishes `Absent` too, without any restart.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_link_follows_the_connection_and_a_dying_host() {
    let host = Harness::start().await;
    let client = HostClient::new(host.dir.clone(), Hello::current("test", None));
    let mut link = client.link();
    assert_eq!(*link.borrow(), Link::Absent);

    client.reconnect().unwrap();
    assert!(matches!(*link.borrow_and_update(), Link::Connected { .. }));
    client.disconnect();
    assert_eq!(*link.borrow_and_update(), Link::Absent);

    client.reconnect().unwrap();
    host.handle.stop(ExitReason::Shutdown);
    timeout(WAIT, link.wait_for(|link| *link == Link::Absent))
        .await
        .expect("no loss report")
        .unwrap();
    assert!(!client.is_connected());
    let _ = timeout(WAIT, host.task).await;
}

fn tagged(key: &str, cwd: &str) -> CreateOptions {
    CreateOptions {
        pane_tag: Some(key.into()),
        persist_key: Some(key.into()),
        cwd: Some(cwd.into()),
        label: Some(format!("label-{key}")),
        ..sh()
    }
}

fn snapshot_path(dir: &std::path::Path) -> PathBuf {
    dir.join("host/sessions.json")
}

/// Keys and cwds the snapshot file lists, sorted by key.
fn snapshot_entries(dir: &std::path::Path) -> Option<Vec<(String, Option<String>)>> {
    let value: serde_json::Value =
        serde_json::from_slice(&std::fs::read(snapshot_path(dir)).ok()?).ok()?;
    let mut entries: Vec<_> = value["sessions"]
        .as_array()?
        .iter()
        .map(|entry| {
            (
                entry["key"].as_str().unwrap().to_string(),
                entry["cwd"].as_str().map(str::to_string),
            )
        })
        .collect();
    entries.sort();
    Some(entries)
}

/// Wait for the debounced writer until the snapshot satisfies `done`.
async fn wait_snapshot(
    dir: &std::path::Path,
    what: &str,
    done: impl Fn(&[(String, Option<String>)]) -> bool,
) {
    let deadline = Instant::now() + WAIT;
    loop {
        if snapshot_entries(dir).is_some_and(|entries| done(&entries)) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "snapshot never became {what}: {:?}",
            snapshot_entries(dir)
        );
        sleep(Duration::from_millis(50)).await;
    }
}

/// What SIGKILL does to the host: the run future is dropped without any
/// shutdown path, so the snapshot stays as the debounced writer left it. The
/// returned guard keeps the data dir alive.
async fn crash(host: Harness) -> DirGuard {
    host.task.abort();
    let _ = host.task.await;
    host._cleanup
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sessions_come_back_after_a_crash_with_key_cwd_and_size() {
    let first = Harness::start().await;
    let mut client = first.client().await;
    let a = client
        .create(CreateOptions {
            cols: 100,
            rows: 30,
            ..tagged("key-a", "/tmp")
        })
        .await;
    let b = client.create(tagged("key-b", "/")).await;
    // A cwd change reported by the shell (OSC 7) reaches the snapshot.
    client.attach(b, 80, 24).await;
    client
        .input(
            b,
            "printf '\\033]7;file://localhost/usr\\007'; echo moved\n",
        )
        .await;
    client.wait_text("moved").await;
    client.create(sh()).await;
    wait_snapshot(&first.dir, "both tagged sessions", |entries| {
        entries
            == [
                ("key-a".to_string(), Some("/tmp".to_string())),
                ("key-b".to_string(), Some("/usr".to_string())),
            ]
    })
    .await;
    let _ = a;
    let dir = first.dir.clone();
    let _guard = crash(first).await;

    let second = Harness::start_in(dir).await;
    let mut client = second.client().await;
    let restored = client.list().await;
    assert_eq!(restored.len(), 2, "{restored:?}");
    let by_key = |key: &str| {
        restored
            .iter()
            .find(|s| s.pane_tag.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("no restored session {key}"))
    };
    let (a, b) = (by_key("key-a"), by_key("key-b"));
    assert!(a.restored && b.restored);
    assert_eq!((a.cwd.as_deref(), a.cols, a.rows), (Some("/tmp"), 100, 30));
    assert_eq!(b.cwd.as_deref(), Some("/usr"));
    assert_eq!(a.label.as_deref(), Some("label-key-a"));
    assert_eq!(a.persist_key, "key-a");
    assert_eq!(a.status, SessionStatus::Running);
    // A real shell runs there: it starts in the saved directory.
    let id = b.id;
    client.attach(id, 80, 24).await;
    client.input(id, "pwd\n").await;
    client.wait_text("/usr").await;
    let fresh = client.create(sh()).await;
    assert!(
        !client
            .list()
            .await
            .iter()
            .find(|s| s.id == fresh)
            .unwrap()
            .restored
    );
    second.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_killed_session_is_not_restored_and_shutdown_forgets_everything() {
    let first = Harness::start().await;
    let mut client = first.client().await;
    let keep = client.create(tagged("keep", "/tmp")).await;
    let drop_me = client.create(tagged("drop", "/tmp")).await;
    let _ = keep;
    wait_snapshot(&first.dir, "two sessions", |entries| entries.len() == 2).await;
    client.send(Message::Kill { session: drop_me }).await;
    wait_snapshot(&first.dir, "only keep", |entries| {
        entries.len() == 1 && entries[0].0 == "keep"
    })
    .await;
    let dir = first.dir.clone();
    let _guard = crash(first).await;

    let second = Harness::start_in(dir.clone()).await;
    let mut client = second.client().await;
    let restored = client.list().await;
    assert_eq!(restored.len(), 1);
    assert_eq!(restored[0].pane_tag.as_deref(), Some("keep"));

    client.send(Message::Shutdown).await;
    let reason = timeout(WAIT, second.task).await.unwrap().unwrap();
    assert_eq!(reason, ExitReason::Shutdown);
    assert!(
        !snapshot_path(&dir).exists(),
        "shutdown removes the snapshot"
    );
    let third = Harness::start_in(dir).await;
    assert!(third.client().await.list().await.is_empty());
    third.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sigterm_keeps_the_snapshot_and_replays_the_scrollback() {
    let first = Harness::start().await;
    let mut client = first.client().await;
    let key = "00000000-0000-0000-0000-0000000000bb";
    let id = client.create(tagged(key, "/tmp")).await;
    client.attach(id, 80, 24).await;
    client.input(id, "echo persist-me\n").await;
    client.wait_text("persist-me").await;
    let dir = first.dir.clone();
    first.handle.stop(ExitReason::Signal);
    let reason = timeout(WAIT, first.task).await.unwrap().unwrap();
    assert_eq!(reason, ExitReason::Signal);
    assert_eq!(
        snapshot_entries(&dir).unwrap(),
        [(key.to_string(), Some("/tmp".to_string()))]
    );

    let second = Harness::start_in(dir).await;
    let mut client = second.client().await;
    let restored = client.list().await;
    assert_eq!(restored.len(), 1);
    client.attach(restored[0].id, 80, 24).await;
    client.wait_text("persist-me").await;
    second.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_newer_schema_is_never_overwritten_or_restored() {
    let dir = PathBuf::from(format!(
        "/tmp/lh-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(dir.join("host")).unwrap();
    let newer = br#"{"schema":2,"restore":true,"sessions":[{"key":"future"}]}"#;
    std::fs::write(snapshot_path(&dir), newer).unwrap();

    let host = Harness::start_in(dir.clone()).await;
    let mut client = host.client().await;
    assert!(
        client.list().await.is_empty(),
        "nothing restored from schema 2"
    );
    client.create(tagged("now", "/tmp")).await;
    sleep(Duration::from_millis(2500)).await;
    assert_eq!(std::fs::read(snapshot_path(&dir)).unwrap(), newer);
    host.handle.stop(ExitReason::Shutdown);
    timeout(WAIT, host.task).await.unwrap().unwrap();
    assert_eq!(
        std::fs::read(snapshot_path(&dir)).unwrap_or_default(),
        newer,
        "shutdown leaves it too"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nothing_is_restored_when_session_restore_is_off() {
    let first = Harness::start().await;
    let mut client = first.client().await;
    client.create(tagged("off", "/tmp")).await;
    client
        .send(Message::WorkspaceClaim {
            req_id: 7,
            instance_id: labonair_workspace_storage::WorkspaceInstanceId::new(),
            restore: false,
        })
        .await;
    client
        .wait_msg(|m| matches!(m, Message::WorkspaceClaimed { .. }))
        .await;
    let dir = first.dir.clone();
    let deadline = Instant::now() + WAIT;
    while !std::fs::read_to_string(snapshot_path(&dir))
        .is_ok_and(|text| text.contains("\"restore\": false") && text.contains("\"off\""))
    {
        assert!(Instant::now() < deadline, "restore flag never written");
        sleep(Duration::from_millis(50)).await;
    }
    let _guard = crash(first).await;
    let second = Harness::start_in(dir).await;
    assert!(second.client().await.list().await.is_empty());
    second.shutdown().await;
}

/// The app side (ADR 0008): after a host restart a pane whose restore key the
/// new host restored attaches to that session, any other pane is told its
/// session is gone.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pane_reattaches_to_its_restored_session_by_key() {
    #[derive(Default)]
    struct Pane {
        key: &'static str,
        attached: AtomicUsize,
        gone: AtomicUsize,
        rebound: std::sync::Mutex<Option<SessionId>>,
    }
    impl SessionSink for Pane {
        fn attached(&self, _: u16, _: u16) {
            self.attached.fetch_add(1, Ordering::SeqCst);
        }
        fn snapshot(&self, _: &[u8], _: bool) {}
        fn output(&self, _: &[u8]) {}
        fn exited(&self, _: Option<i32>) {}
        fn detached(&self, _: DetachReason) {}
        fn error(&self, kind: ErrorKind, _: &str) {
            if kind == ErrorKind::Gone {
                self.gone.fetch_add(1, Ordering::SeqCst);
            }
        }
        fn disconnected(&self) {}
        fn restore_key(&self) -> Option<String> {
            Some(self.key.into())
        }
        fn rebound(&self, session: SessionId) {
            *self.rebound.lock().unwrap() = Some(session);
        }
    }
    async fn until(what: &str, done: impl Fn() -> bool) {
        let deadline = Instant::now() + WAIT;
        while !done() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            sleep(Duration::from_millis(10)).await;
        }
    }

    let first = Harness::start().await;
    let client = HostClient::new(first.dir.clone(), Hello::current("test", None));
    client.reconnect().unwrap();
    let kept = Arc::new(Pane {
        key: "kept",
        ..Default::default()
    });
    let lost = Arc::new(Pane {
        key: "lost",
        ..Default::default()
    });
    for (pane, key) in [(&kept, "kept"), (&lost, "lost")] {
        let id = client.create_session(tagged(key, "/tmp"), None).unwrap();
        client.register(id, pane.clone());
        client.attach(id, 80, 24).unwrap();
    }
    until("both attached", || {
        kept.attached.load(Ordering::SeqCst) == 1 && lost.attached.load(Ordering::SeqCst) == 1
    })
    .await;
    wait_snapshot(&first.dir, "both panes", |entries| entries.len() == 2).await;
    let lost_id = client
        .list_sessions()
        .unwrap()
        .iter()
        .find(|s| s.pane_tag.as_deref() == Some("lost"))
        .unwrap()
        .id;
    client.kill(lost_id);
    wait_snapshot(&first.dir, "only kept", |entries| entries.len() == 1).await;
    let dir = first.dir.clone();
    let _guard = crash(first).await;
    // The aborted run leaves its connection half open; a real kill closes it.
    client.disconnect();

    let second = Harness::start_in(dir).await;
    client.reconnect().unwrap();
    until("kept pane reattached", || {
        kept.attached.load(Ordering::SeqCst) == 2
    })
    .await;
    assert_eq!(
        lost.gone.load(Ordering::SeqCst),
        1,
        "unrestored pane is gone"
    );
    assert_eq!(kept.gone.load(Ordering::SeqCst), 0);
    let session = kept.rebound.lock().unwrap().expect("rebound to a new id");
    let listed = client.list_sessions().unwrap();
    let restored = listed.iter().find(|s| s.id == session).unwrap();
    assert!(restored.restored && restored.pane_tag.as_deref() == Some("kept"));
    second.shutdown().await;
}

mod workspace {
    use super::*;
    use labonair_workspace_storage::{
        SpaceId, StoredTab, TabId, WorkspaceChange, WorkspaceInstanceId,
    };

    async fn claim(
        client: &mut Client,
        req_id: u64,
    ) -> (labonair_workspace_storage::StoredSpace, u64) {
        client
            .send(Message::WorkspaceClaim {
                req_id,
                instance_id: WorkspaceInstanceId::new(),
                restore: true,
            })
            .await;
        match client
            .wait_msg(|m| matches!(m, Message::WorkspaceClaimed { .. }))
            .await
        {
            Message::WorkspaceClaimed {
                space, generation, ..
            } => (space, generation),
            other => panic!("unexpected {other:?}"),
        }
    }

    fn add_tab() -> WorkspaceChange {
        WorkspaceChange::AddTab {
            tab: StoredTab {
                id: TabId::new(),
                payload: serde_json::json!({"k": "v"}),
                scrollback_keys: Vec::new(),
            },
            position: 0,
        }
    }

    async fn apply(client: &mut Client, req_id: u64, space: SpaceId, rev: u64) {
        client
            .send(Message::WorkspaceApply {
                req_id,
                space_id: space,
                expected_revision: rev,
                change: add_tab(),
            })
            .await;
    }

    async fn spaces(
        client: &mut Client,
        req_id: u64,
    ) -> Vec<labonair_workspace_storage::SpaceSummary> {
        client.send(Message::WorkspaceListSpaces { req_id }).await;
        match client
            .wait_msg(|m| matches!(m, Message::WorkspaceSpaces { .. }))
            .await
        {
            Message::WorkspaceSpaces { spaces, .. } => spaces,
            other => panic!("unexpected {other:?}"),
        }
    }

    #[tokio::test]
    async fn space_reorder_is_persisted_and_broadcast_to_lease_holders() {
        let host = Harness::start().await;
        let mut a = host.client().await;
        let mut b = host.client().await;
        claim(&mut a, 1).await;
        claim(&mut b, 2).await;

        let before = spaces(&mut a, 3).await;
        assert_eq!(before.len(), 2);
        let first = before[0].id;
        let second = before[1].id;
        a.send(Message::WorkspaceReorderSpace {
            req_id: 4,
            space_id: first,
            position: 1,
        })
        .await;
        let reordered = match a
            .wait_msg(|message| matches!(message, Message::WorkspaceSpaces { req_id: 4, .. }))
            .await
        {
            Message::WorkspaceSpaces { spaces, .. } => spaces,
            other => panic!("unexpected {other:?}"),
        };
        assert_eq!(
            reordered.iter().map(|space| space.id).collect::<Vec<_>>(),
            [second, first]
        );
        let pushed = catalog_push(&mut b, |spaces| {
            spaces.iter().map(|space| space.id).collect::<Vec<_>>() == [second, first]
        })
        .await;
        assert_eq!(pushed, reordered);
        host.shutdown().await;
    }

    async fn expect_error(client: &mut Client, kind: ErrorKind) {
        let message = client
            .wait_msg(|m| matches!(m, Message::Error { .. }))
            .await;
        assert!(matches!(message, Message::Error { kind: got, .. } if got == kind));
    }

    #[tokio::test]
    async fn claim_on_empty_store_creates_default_space() {
        let host = Harness::start().await;
        let mut a = host.client().await;
        let (space, _) = claim(&mut a, 1).await;
        assert_eq!(space.name, "Default");
        assert_eq!(space.participant_count, 1);
        host.shutdown().await;
    }

    #[tokio::test]
    async fn applied_change_is_pushed_to_every_lease_holder() {
        let host = Harness::start().await;
        let mut a = host.client().await;
        let mut b = host.client().await;
        let (space, _) = claim(&mut a, 1).await;
        claim(&mut b, 1).await;
        b.send(Message::WorkspaceJoin {
            req_id: 2,
            space_id: space.id,
        })
        .await;
        b.wait_msg(|m| matches!(m, Message::WorkspaceClaimed { .. }))
            .await;

        apply(&mut a, 3, space.id, space.revision).await;
        a.wait_msg(|m| matches!(m, Message::WorkspaceApplied { .. }))
            .await;
        for client in [&mut a, &mut b] {
            let pushed = client
                .wait_msg(|m| matches!(m, Message::WorkspaceChanged { .. }))
                .await;
            let Message::WorkspaceChanged { space_id, batch } = pushed else {
                unreachable!()
            };
            assert_eq!(space_id, space.id);
            assert_eq!(batch.changes.len(), 1);
            assert!(matches!(
                batch.changes[0].change,
                WorkspaceChange::AddTab { .. }
            ));
        }
        host.shutdown().await;
    }

    #[tokio::test]
    async fn scrollback_refs_list_keys_and_ignore_the_excepted_tab() {
        let host = Harness::start().await;
        let mut a = host.client().await;
        let (space, _) = claim(&mut a, 1).await;
        let tab_id = TabId::new();
        let tab = StoredTab {
            id: tab_id,
            payload: serde_json::json!({}),
            scrollback_keys: vec!["pane-a".into()],
        };
        a.send(Message::WorkspaceApply {
            req_id: 2,
            space_id: space.id,
            expected_revision: space.revision,
            change: WorkspaceChange::AddTab { tab, position: 0 },
        })
        .await;
        a.wait_msg(|m| matches!(m, Message::WorkspaceApplied { .. }))
            .await;
        for (req_id, except, expected) in [
            (3, None, vec!["pane-a".to_string()]),
            (4, Some((space.id, tab_id)), Vec::new()),
            (
                5,
                Some((space.id, TabId::new())),
                vec!["pane-a".to_string()],
            ),
        ] {
            a.send(Message::WorkspaceScrollbackRefs { req_id, except })
                .await;
            let reply = a
                .wait_msg(|m| matches!(m, Message::WorkspaceScrollbackKeys { .. }))
                .await;
            assert!(matches!(
                reply,
                Message::WorkspaceScrollbackKeys { keys, .. } if keys == expected
            ));
        }
        host.shutdown().await;
    }

    #[tokio::test]
    async fn stale_revision_is_a_typed_conflict() {
        let host = Harness::start().await;
        let mut a = host.client().await;
        let (space, _) = claim(&mut a, 1).await;
        apply(&mut a, 2, space.id, space.revision + 5).await;
        expect_error(&mut a, ErrorKind::WorkspaceConflict).await;
        host.shutdown().await;
    }

    /// Wait for a `WorkspaceSpacesChanged` push whose list satisfies `pred`.
    async fn catalog_push(
        client: &mut Client,
        pred: impl Fn(&[labonair_workspace_storage::SpaceSummary]) -> bool,
    ) -> Vec<labonair_workspace_storage::SpaceSummary> {
        timeout(WAIT, async {
            loop {
                let Message::WorkspaceSpacesChanged { spaces } = client
                    .wait_msg(|m| matches!(m, Message::WorkspaceSpacesChanged { .. }))
                    .await
                else {
                    unreachable!()
                };
                if pred(&spaces) {
                    return spaces;
                }
            }
        })
        .await
        .expect("no matching catalog push")
    }

    #[tokio::test]
    async fn read_space_needs_no_lease_and_changes_nothing() {
        let host = Harness::start().await;
        let mut a = host.client().await;
        let mut b = host.client().await;
        let (space, _) = claim(&mut a, 1).await;
        apply(&mut a, 2, space.id, space.revision).await;
        a.wait_msg(|m| matches!(m, Message::WorkspaceApplied { .. }))
            .await;
        for req_id in [3, 4] {
            b.send(Message::WorkspaceReadSpace {
                req_id,
                space_id: space.id,
            })
            .await;
            let Message::WorkspaceClaimed {
                space: read,
                generation,
                ..
            } = b
                .wait_msg(|m| matches!(m, Message::WorkspaceClaimed { .. }))
                .await
            else {
                unreachable!()
            };
            assert_eq!((read.revision, read.tabs.len(), generation), (1, 1, 0));
            assert_eq!(read.participant_count, 1);
            assert_eq!(read.last_used_sequence, space.last_used_sequence);
        }
        let listed = spaces(&mut b, 5).await;
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].participant_count, 1);
        b.send(Message::WorkspaceReadSpace {
            req_id: 6,
            space_id: SpaceId::new(),
        })
        .await;
        expect_error(&mut b, ErrorKind::WorkspaceSpaceNotFound).await;
        host.shutdown().await;
    }

    #[tokio::test]
    async fn delete_space_removes_any_space_even_when_others_hold_it() {
        let host = Harness::start().await;
        let mut a = host.client().await;
        let mut b = host.client().await;
        let (first, _) = claim(&mut a, 1).await;
        claim(&mut b, 1).await;
        a.send(Message::WorkspaceCreateSpace { req_id: 2 }).await;
        let Message::WorkspaceClaimed { space: second, .. } = a
            .wait_msg(|m| matches!(m, Message::WorkspaceClaimed { .. }))
            .await
        else {
            unreachable!()
        };
        a.send(Message::WorkspaceJoin {
            req_id: 3,
            space_id: first.id,
        })
        .await;
        a.wait_msg(|m| matches!(m, Message::WorkspaceClaimed { .. }))
            .await;
        b.send(Message::WorkspaceDeleteSpace {
            req_id: 4,
            space_id: first.id,
        })
        .await;
        b.wait_msg(|m| matches!(m, Message::WorkspaceLeft { .. }))
            .await;
        a.send(Message::WorkspaceDeleteSpace {
            req_id: 5,
            space_id: second.id,
        })
        .await;
        expect_error(&mut a, ErrorKind::WorkspaceLeaseLost).await;
        let mut c = host.client().await;
        c.send(Message::WorkspaceDeleteSpace {
            req_id: 1,
            space_id: second.id,
        })
        .await;
        expect_error(&mut c, ErrorKind::WorkspaceLeaseLost).await;
        b.send(Message::WorkspaceDeleteSpace {
            req_id: 6,
            space_id: second.id,
        })
        .await;
        let left = b
            .wait_msg(|m| matches!(m, Message::WorkspaceLeft { .. }))
            .await;
        assert!(matches!(
            left,
            Message::WorkspaceLeft {
                outcome: labonair_workspace_storage::LeaveOutcome::Deleted,
                ..
            }
        ));
        let remaining = spaces(&mut b, 7).await;
        assert!(remaining.iter().all(|s| s.id != second.id));
        assert!(remaining.iter().all(|s| s.id != first.id));
        host.shutdown().await;
    }

    #[tokio::test]
    async fn catalog_changes_are_pushed_to_lease_holders() {
        let host = Harness::start().await;
        let mut a = host.client().await;
        let mut b = host.client().await;
        claim(&mut a, 1).await;
        claim(&mut b, 1).await;
        catalog_push(&mut a, |s| {
            s.iter().map(|s| s.participant_count).sum::<u32>() == 2
        })
        .await;
        b.send(Message::WorkspaceCreateSpace { req_id: 2 }).await;
        let Message::WorkspaceClaimed { space: second, .. } = b
            .wait_msg(|m| matches!(m, Message::WorkspaceClaimed { .. }))
            .await
        else {
            unreachable!()
        };
        catalog_push(&mut a, |s| s.iter().any(|s| s.id == second.id)).await;
        apply(&mut b, 3, second.id, second.revision).await;
        let pushed = catalog_push(&mut a, |s| s.iter().any(|s| s.tab_count == 1)).await;
        assert_eq!(
            pushed.iter().find(|s| s.id == second.id).unwrap().revision,
            1
        );
        b.send(Message::WorkspaceApply {
            req_id: 4,
            space_id: second.id,
            expected_revision: 1,
            change: WorkspaceChange::RenameSpace {
                name: "Renamed".into(),
            },
        })
        .await;
        catalog_push(&mut a, |s| s.iter().any(|s| s.name == "Renamed")).await;
        b.send(Message::WorkspaceLeave { req_id: 5 }).await;
        b.wait_msg(|m| matches!(m, Message::WorkspaceLeft { .. }))
            .await;
        let pushed = catalog_push(&mut a, |s| s.iter().all(|s| s.id != second.id)).await;
        let abandoned = pushed.iter().find(|s| s.participant_count == 0).unwrap().id;
        a.send(Message::WorkspaceDeleteSpace {
            req_id: 2,
            space_id: abandoned,
        })
        .await;
        a.wait_msg(|m| matches!(m, Message::WorkspaceLeft { .. }))
            .await;
        catalog_push(&mut a, |s| s.iter().all(|s| s.id != abandoned)).await;
        let mut c = host.client().await;
        claim(&mut c, 1).await;
        catalog_push(&mut a, |s| {
            s.iter().map(|s| s.participant_count).sum::<u32>() == 2
        })
        .await;
        drop(c);
        catalog_push(&mut a, |s| {
            s.iter().map(|s| s.participant_count).sum::<u32>() == 1
        })
        .await;
        host.shutdown().await;
    }

    #[tokio::test]
    async fn disconnect_releases_the_lease() {
        let host = Harness::start().await;
        let mut a = host.client().await;
        let mut b = host.client().await;
        let (space, _) = claim(&mut a, 1).await;
        claim(&mut b, 1).await;
        let held = spaces(&mut b, 2).await;
        assert_eq!(
            held.iter()
                .find(|s| s.id == space.id)
                .unwrap()
                .participant_count,
            1
        );
        drop(a);
        let deadline = Instant::now() + WAIT;
        loop {
            let now = spaces(&mut b, 3).await;
            if now
                .iter()
                .find(|s| s.id == space.id)
                .unwrap()
                .participant_count
                == 0
            {
                break;
            }
            assert!(Instant::now() < deadline, "lease never released");
            sleep(Duration::from_millis(20)).await;
        }
        let mut c = host.client().await;
        let (reclaimed, _) = claim(&mut c, 1).await;
        assert_eq!(reclaimed.id, space.id);
        host.shutdown().await;
    }

    #[tokio::test]
    async fn apply_without_lease_is_rejected() {
        let host = Harness::start().await;
        let mut a = host.client().await;
        let mut b = host.client().await;
        let (space, _) = claim(&mut a, 1).await;
        apply(&mut b, 1, space.id, space.revision).await;
        expect_error(&mut b, ErrorKind::WorkspaceLeaseLost).await;
        claim(&mut b, 2).await;
        apply(&mut b, 3, space.id, space.revision).await;
        expect_error(&mut b, ErrorKind::WorkspaceLeaseLost).await;
        host.shutdown().await;
    }

    fn tab_with_one_leaf() -> StoredTab {
        let group = labonair_layout::snapshot::PaneGroupSnapshot {
            title: None,
            pinned: false,
            tree: labonair_layout::snapshot::SerializedTree {
                root: Some(labonair_layout::snapshot::SerializedNode::Pane {
                    id: 1,
                    pane: labonair_layout::snapshot::SerializedPane {
                        kind: "editor".into(),
                        state: serde_json::json!({"p": 1}),
                        label: None,
                    },
                }),
                active: None,
            },
        };
        StoredTab {
            id: TabId::new(),
            payload: serde_json::to_value(group).unwrap(),
            scrollback_keys: Vec::new(),
        }
    }

    fn split_intent() -> labonair_layout::tree_intent::TreeIntent {
        labonair_layout::tree_intent::TreeIntent::SplitPane {
            pane: 1,
            direction: labonair_layout::pane_group::SplitDirection::Right,
            new_leaf: labonair_layout::snapshot::SerializedPane {
                kind: "editor".into(),
                state: serde_json::json!({"p": 2}),
                label: None,
            },
            balance: false,
        }
    }

    async fn add_tab_and_wait(client: &mut Client, space: &SpaceId, rev: u64, tab: StoredTab) {
        client
            .send(Message::WorkspaceApply {
                req_id: 10,
                space_id: *space,
                expected_revision: rev,
                change: WorkspaceChange::AddTab { tab, position: 0 },
            })
            .await;
        client
            .wait_msg(|m| matches!(m, Message::WorkspaceApplied { .. }))
            .await;
    }

    #[tokio::test]
    async fn tree_intent_is_applied_and_pushed() {
        let host = Harness::start().await;
        let mut a = host.client().await;
        let mut b = host.client().await;
        let (space, _) = claim(&mut a, 1).await;
        claim(&mut b, 1).await;
        b.send(Message::WorkspaceJoin {
            req_id: 2,
            space_id: space.id,
        })
        .await;
        b.wait_msg(|m| matches!(m, Message::WorkspaceClaimed { .. }))
            .await;
        let tab = tab_with_one_leaf();
        let tab_id = tab.id;
        add_tab_and_wait(&mut a, &space.id, space.revision, tab).await;
        b.wait_msg(|m| matches!(m, Message::WorkspaceChanged { .. }))
            .await;

        a.send(Message::WorkspaceTreeIntent {
            req_id: 11,
            space_id: space.id,
            tab_id,
            expected_revision: space.revision + 1,
            intent: split_intent(),
        })
        .await;
        a.wait_msg(|m| matches!(m, Message::WorkspaceApplied { .. }))
            .await;
        let pushed = b
            .wait_msg(|m| {
                matches!(m, Message::WorkspaceChanged { batch, .. }
                    if matches!(batch.changes.last().map(|c| &c.change), Some(WorkspaceChange::UpdateTab { .. })))
            })
            .await;
        let Message::WorkspaceChanged { batch, .. } = pushed else {
            unreachable!()
        };
        let Some(WorkspaceChange::UpdateTab { tab }) = batch.changes.last().map(|c| &c.change)
        else {
            unreachable!()
        };
        let group: labonair_layout::snapshot::PaneGroupSnapshot =
            serde_json::from_value(tab.payload.clone()).unwrap();
        assert_eq!(group.tree.leaf_count(), 2);
        host.shutdown().await;
    }

    #[tokio::test]
    async fn tree_intent_keeps_the_scrollback_keys_of_the_tab_current() {
        let host = Harness::start().await;
        let mut a = host.client().await;
        let (space, _) = claim(&mut a, 1).await;
        let tab = tab_with_one_leaf();
        let tab_id = tab.id;
        add_tab_and_wait(&mut a, &space.id, space.revision, tab).await;
        a.send(Message::WorkspaceTreeIntent {
            req_id: 11,
            space_id: space.id,
            tab_id,
            expected_revision: space.revision + 1,
            intent: labonair_layout::tree_intent::TreeIntent::SplitPane {
                pane: 1,
                direction: labonair_layout::pane_group::SplitDirection::Right,
                new_leaf: labonair_layout::snapshot::SerializedPane {
                    kind: "terminal".into(),
                    state: serde_json::json!({"kind": "local", "scrollbackId": "key-1"}),
                    label: None,
                },
                balance: false,
            },
        })
        .await;
        a.wait_msg(|m| matches!(m, Message::WorkspaceApplied { .. }))
            .await;
        let pushed = a
            .wait_msg(|m| {
                matches!(m, Message::WorkspaceChanged { batch, .. }
                    if matches!(batch.changes.last().map(|c| &c.change), Some(WorkspaceChange::UpdateTab { .. })))
            })
            .await;
        let Message::WorkspaceChanged { batch, .. } = pushed else {
            unreachable!()
        };
        let Some(WorkspaceChange::UpdateTab { tab }) = batch.changes.last().map(|c| &c.change)
        else {
            panic!("expected an UpdateTab")
        };
        assert_eq!(tab.scrollback_keys, vec!["key-1".to_string()]);
        host.shutdown().await;
    }

    #[tokio::test]
    async fn tree_intent_stale_revision_conflicts() {
        let host = Harness::start().await;
        let mut a = host.client().await;
        let (space, _) = claim(&mut a, 1).await;
        let tab = tab_with_one_leaf();
        let tab_id = tab.id;
        add_tab_and_wait(&mut a, &space.id, space.revision, tab).await;
        a.send(Message::WorkspaceTreeIntent {
            req_id: 11,
            space_id: space.id,
            tab_id,
            expected_revision: space.revision,
            intent: split_intent(),
        })
        .await;
        expect_error(&mut a, ErrorKind::WorkspaceConflict).await;
        host.shutdown().await;
    }

    #[tokio::test]
    async fn tree_intent_without_lease_is_rejected() {
        let host = Harness::start().await;
        let mut a = host.client().await;
        let mut b = host.client().await;
        let (space, _) = claim(&mut a, 1).await;
        let tab = tab_with_one_leaf();
        let tab_id = tab.id;
        add_tab_and_wait(&mut a, &space.id, space.revision, tab).await;
        b.send(Message::WorkspaceTreeIntent {
            req_id: 1,
            space_id: space.id,
            tab_id,
            expected_revision: space.revision + 1,
            intent: split_intent(),
        })
        .await;
        expect_error(&mut b, ErrorKind::WorkspaceLeaseLost).await;
        host.shutdown().await;
    }

    #[tokio::test]
    async fn invalid_tree_intent_is_rejected_and_last_close_removes_the_tab() {
        let host = Harness::start().await;
        let mut a = host.client().await;
        let (space, _) = claim(&mut a, 1).await;
        let tab = tab_with_one_leaf();
        let tab_id = tab.id;
        add_tab_and_wait(&mut a, &space.id, space.revision, tab).await;
        let rev = space.revision + 1;
        a.send(Message::WorkspaceTreeIntent {
            req_id: 11,
            space_id: space.id,
            tab_id,
            expected_revision: rev,
            intent: labonair_layout::tree_intent::TreeIntent::ClosePane {
                pane: 99,
                balance: false,
            },
        })
        .await;
        expect_error(&mut a, ErrorKind::Rejected).await;
        a.send(Message::WorkspaceTreeIntent {
            req_id: 12,
            space_id: space.id,
            tab_id,
            expected_revision: rev,
            intent: labonair_layout::tree_intent::TreeIntent::ClosePane {
                pane: 1,
                balance: false,
            },
        })
        .await;
        let applied = a
            .wait_msg(|m| matches!(m, Message::WorkspaceApplied { .. }))
            .await;
        assert!(matches!(
            applied,
            Message::WorkspaceApplied { committed, .. }
                if matches!(committed.change, WorkspaceChange::RemoveTab { .. })
        ));
        host.shutdown().await;
    }
}

async fn connect_with_lifetime(socket: &PathBuf, tied: bool) -> Client {
    let mut client = Client::connect_raw(socket).await;
    client
        .send(Message::Hello(
            Hello::current("test", None).tied_to_app(tied),
        ))
        .await;
    client.wait_msg(|m| matches!(m, Message::HelloAck(_))).await;
    client
}

/// ADR 0008: a tied-to-app server that stops because its last client quit keeps
/// the sessions for the next start while session restore is on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_tied_exit_keeps_the_sessions_for_the_next_start() {
    let mut host = Harness::start().await;
    let mut client = connect_with_lifetime(&host.socket, true).await;
    client.create(tagged("tied", "/tmp")).await;
    let dir = host.dir.clone();
    drop(client);
    let reason = timeout(WAIT, &mut host.task)
        .await
        .expect("host exits with its last tied client")
        .unwrap();
    assert_eq!(reason, ExitReason::AppClosed);
    let second = Harness::start_in(dir).await;
    let restored = second.client().await.list().await;
    assert_eq!(restored.len(), 1);
    assert_eq!(restored[0].pane_tag.as_deref(), Some("tied"));
    assert!(restored[0].restored);
    second.shutdown().await;
}

#[tokio::test]
async fn host_exits_when_its_last_tied_client_closes() {
    let mut host = Harness::start().await;
    let first = connect_with_lifetime(&host.socket, true).await;
    let second = connect_with_lifetime(&host.socket, true).await;
    drop(first);
    sleep(Duration::from_millis(300)).await;
    assert!(
        !host.task.is_finished(),
        "another client is still connected"
    );
    drop(second);
    let reason = timeout(Duration::from_secs(5), &mut host.task)
        .await
        .expect("host exits with its last tied client")
        .unwrap();
    assert_eq!(reason, ExitReason::AppClosed);
    assert!(!host.socket.exists(), "socket removed on exit");
}

#[tokio::test]
async fn a_detached_client_keeps_the_host_running() {
    let host = Harness::start().await;
    let tied = connect_with_lifetime(&host.socket, true).await;
    let detached = connect_with_lifetime(&host.socket, false).await;
    drop(tied);
    sleep(Duration::from_millis(300)).await;
    drop(detached);
    sleep(Duration::from_millis(300)).await;
    assert!(!host.task.is_finished(), "the last client was detached");
    drop(Client::connect_raw(&host.socket).await);
    sleep(Duration::from_millis(300)).await;
    assert!(!host.task.is_finished());
    host.shutdown().await;
}

#[tokio::test]
async fn host_report_describes_a_running_host_and_is_none_without_one() {
    let host = Harness::start().await;
    let dir = host.dir.clone();
    let report =
        tokio::task::spawn_blocking(move || labonair_terminal_host::spawn::host_report(&dir))
            .await
            .unwrap()
            .expect("a running host reports");
    assert_eq!(report.pid, std::process::id());
    assert_eq!(report.sessions, 0);
    assert_eq!(report.revision, API_REVISION);
    assert_eq!(report.skew, None);
    let gone = host.dir.join("nothing-here");
    host.shutdown().await;
    assert!(labonair_terminal_host::spawn::host_report(&gone).is_none());
}
