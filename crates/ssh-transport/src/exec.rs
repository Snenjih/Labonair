// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

use std::collections::HashMap;
use std::sync::Arc;

/// Folds the messages of one exec channel into an [`labonair_ssh::SshExecOutput`].
#[derive(Debug)]
struct ExecCollector(labonair_ssh::SshExecOutput);

impl ExecCollector {
    fn new() -> Self {
        Self(labonair_ssh::SshExecOutput {
            exit_code: -1,
            ..Default::default()
        })
    }

    fn push(&mut self, msg: russh::ChannelMsg) {
        match msg {
            russh::ChannelMsg::Data { data } => self.0.stdout.extend_from_slice(&data),
            russh::ChannelMsg::ExtendedData { data, ext: 1 } => {
                self.0.stderr.extend_from_slice(&data)
            }
            russh::ChannelMsg::ExitStatus { exit_status } => self.0.exit_code = exit_status as i32,
            _ => {}
        }
    }
}

/// Runs `command` on a fresh exec channel of `session` and collects its
/// output, optionally writing `stdin` first (EOF follows, so e.g. `git apply`
/// sees the end of its patch).
///
/// One `wait()` loop interleaves stdout and stderr: draining one stream to the
/// end first can stall once the other fills its flow-control window.
/// `ExitStatus` arrives after `Eof`, so only `wait() == None` ends the loop.
/// A missing exit status yields `exit_code == -1`.
pub async fn exec_collect(
    session: &super::RushSession,
    command: String,
    stdin: Option<&[u8]>,
) -> Result<labonair_ssh::SshExecOutput, String> {
    exec_on(&session.handle, command, stdin).await
}

/// Closes its channel when dropped before the exec finished: russh does not
/// close a plain `Channel` on drop, so a cancelled exec would leave the remote
/// command running on the long-lived session.
struct CloseOnDrop {
    channel: Option<russh::Channel<russh::client::Msg>>,
    finished: bool,
}

impl Drop for CloseOnDrop {
    fn drop(&mut self) {
        let Some(channel) = self.channel.take().filter(|_| !self.finished) else {
            return;
        };
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                let _ = channel.close().await;
            });
        }
    }
}

async fn exec_on<H: russh::client::Handler>(
    handle: &russh::client::Handle<H>,
    command: String,
    stdin: Option<&[u8]>,
) -> Result<labonair_ssh::SshExecOutput, String> {
    let channel = handle
        .channel_open_session()
        .await
        .map_err(|e| e.to_string())?;
    let mut guard = CloseOnDrop {
        channel: Some(channel),
        finished: false,
    };
    let channel = guard.channel.as_mut().ok_or("exec channel missing")?;
    channel
        .exec(true, command)
        .await
        .map_err(|e| e.to_string())?;
    if let Some(bytes) = stdin {
        // Before the read loop: a reader like `git apply` blocks until EOF.
        channel
            .data_bytes(bytes.to_vec())
            .await
            .map_err(|e| e.to_string())?;
        channel.eof().await.map_err(|e| e.to_string())?;
    }
    let mut collector = ExecCollector::new();
    while let Some(msg) = channel.wait().await {
        collector.push(msg);
    }
    guard.finished = true;
    Ok(collector.0)
}

/// Removes `id` from `map` only while it still holds `session`: a reconnect
/// may already have installed a fresh session under the same id.
fn remove_if_current<T>(map: &mut HashMap<String, Arc<T>>, id: &str, session: &Arc<T>) -> bool {
    match map.get(id) {
        Some(current) if Arc::ptr_eq(current, session) => {
            map.remove(id);
            true
        }
        _ => false,
    }
}

/// Passes `error` through; when it is a transport-level failure of `session`,
/// first removes the dead session and reports `ssh_connection_lost`, so every
/// surface reacts the same way to a dropped connection.
pub fn report_transport_failure(
    state: &super::SshState,
    events: &labonair_events::EventBus,
    session_id: &str,
    session: &Arc<super::RushSession>,
    error: String,
) -> String {
    if crate::net_error::is_network_error(&error) {
        let removed = state
            .0
            .lock()
            .is_ok_and(|mut map| remove_if_current(&mut map, session_id, session));
        if removed {
            let _ = events.emit(
                "ssh_connection_lost",
                serde_json::json!({ "session_id": session_id, "reason": error }),
            );
        }
    }
    error
}

/// Raw output of one remote command, for the [`labonair_ssh::SshExecService`]
/// contract; see [`exec_collect`] and [`report_transport_failure`].
pub async fn ssh_exec_raw(
    state: &super::SshState,
    events: &labonair_events::EventBus,
    session_id: &str,
    command: String,
    stdin: Option<Vec<u8>>,
) -> Result<labonair_ssh::SshExecOutput, String> {
    let session = crate::get_session_arc!(state, session_id);
    exec_collect(&session, command, stdin.as_deref())
        .await
        .map_err(|error| report_transport_failure(state, events, session_id, &session, error))
}

#[cfg(test)]
mod tests {
    use super::*;
    use russh::ChannelMsg;

    fn data<T: From<Vec<u8>>>(bytes: &[u8]) -> T {
        bytes.to_vec().into()
    }

    #[test]
    fn collector_separates_streams_and_keeps_exit_after_eof() {
        let mut c = ExecCollector::new();
        c.push(ChannelMsg::Data {
            data: data(b"out1"),
        });
        c.push(ChannelMsg::ExtendedData {
            data: data(b"err"),
            ext: 1,
        });
        c.push(ChannelMsg::ExtendedData {
            data: data(b"ignored"),
            ext: 2,
        });
        c.push(ChannelMsg::Eof);
        c.push(ChannelMsg::Data {
            data: data(b"out2"),
        });
        c.push(ChannelMsg::ExitStatus { exit_status: 3 });
        c.push(ChannelMsg::Close);
        assert_eq!(c.0.stdout, b"out1out2");
        assert_eq!(c.0.stderr, b"err");
        assert_eq!(c.0.exit_code, 3);
    }

    #[test]
    fn collector_reports_minus_one_without_exit_status() {
        let mut c = ExecCollector::new();
        c.push(ChannelMsg::Eof);
        assert_eq!(c.0.exit_code, -1);
    }

    #[test]
    fn dead_session_is_removed_only_while_still_current() {
        let stale = Arc::new(1u8);
        let fresh = Arc::new(2u8);
        let mut map = HashMap::from([("s".to_string(), fresh.clone())]);
        assert!(!remove_if_current(&mut map, "s", &stale));
        assert!(map.contains_key("s"));
        assert!(remove_if_current(&mut map, "s", &fresh));
        assert!(map.is_empty());
        assert!(!remove_if_current(&mut map, "s", &fresh));
    }

    const KEY: &str = "-----BEGIN OPENSSH PRIVATE KEY-----
b3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQAAAAAAAAABAAAAMwAAAAtzc2gtZW
QyNTUxOQAAACDbhcyamaOujP62H7gMPhlYvLGCfCK1XBik1q6gE2GniwAAAIiQPpnakD6Z
2gAAAAtzc2gtZWQyNTUxOQAAACDbhcyamaOujP62H7gMPhlYvLGCfCK1XBik1q6gE2Gniw
AAAED7po+PGsCIyGPQWCHROWB9g1kCU2QuapYNlZnUyvOqMduFzJqZo66M/rYfuAw+GVi8
sYJ8IrVcGKTWrqATYaeLAAAAAAECAwQF
-----END OPENSSH PRIVATE KEY-----
";

    /// Server whose exec requests never finish; reports channel teardown.
    struct HangingServer {
        closed: tokio::sync::mpsc::UnboundedSender<&'static str>,
    }

    impl russh::server::Handler for HangingServer {
        type Error = russh::Error;

        async fn auth_none(&mut self, _user: &str) -> Result<russh::server::Auth, Self::Error> {
            Ok(russh::server::Auth::Accept)
        }

        async fn channel_open_session(
            &mut self,
            _channel: russh::Channel<russh::server::Msg>,
            reply: russh::server::ChannelOpenHandle,
            _session: &mut russh::server::Session,
        ) -> Result<(), Self::Error> {
            reply.accept().await;
            Ok(())
        }

        async fn channel_eof(
            &mut self,
            _channel: russh::ChannelId,
            _session: &mut russh::server::Session,
        ) -> Result<(), Self::Error> {
            let _ = self.closed.send("eof");
            Ok(())
        }

        async fn channel_close(
            &mut self,
            _channel: russh::ChannelId,
            _session: &mut russh::server::Session,
        ) -> Result<(), Self::Error> {
            let _ = self.closed.send("close");
            Ok(())
        }
    }

    struct Client;

    impl russh::client::Handler for Client {
        type Error = russh::Error;

        async fn check_server_key(
            &mut self,
            _key: &russh::keys::PublicKeyOrCertificate,
        ) -> Result<bool, Self::Error> {
            Ok(true)
        }
    }

    #[tokio::test]
    async fn dropped_exec_closes_its_channel_and_keeps_the_session() {
        let (client_io, server_io) = tokio::io::duplex(64 * 1024);
        let (closed_tx, mut closed_rx) = tokio::sync::mpsc::unbounded_channel();
        let config = Arc::new(russh::server::Config {
            keys: vec![russh::keys::PrivateKey::from_openssh(KEY).expect("test key")],
            ..Default::default()
        });
        let (server, client) = tokio::join!(
            russh::server::run_stream(config, server_io, HangingServer { closed: closed_tx }),
            russh::client::connect_stream(
                Arc::new(russh::client::Config::default()),
                client_io,
                Client,
            ),
        );
        tokio::spawn(server.expect("server handshake"));
        let mut handle = client.expect("client handshake");
        assert!(handle.authenticate_none("u").await.expect("auth").success());

        let cancelled = tokio::time::timeout(
            std::time::Duration::from_millis(300),
            exec_on(&handle, "sleep 1000".into(), None),
        )
        .await;
        assert!(cancelled.is_err(), "exec must still be pending");

        let teardown = tokio::time::timeout(std::time::Duration::from_secs(2), closed_rx.recv())
            .await
            .expect("server saw no channel teardown after the exec future was dropped");
        assert!(teardown.is_some());
        assert!(
            !handle.is_closed(),
            "dropping one exec must keep the session"
        );
    }
}
