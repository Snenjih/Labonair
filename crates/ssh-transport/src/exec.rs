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
    let mut channel = session
        .handle
        .channel_open_session()
        .await
        .map_err(|e| e.to_string())?;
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
}
