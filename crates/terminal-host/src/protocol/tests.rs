// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

#[test]
fn scrollback_is_clamped_to_the_documented_range() {
    assert_eq!(clamp_scrollback(0), 1);
    assert_eq!(clamp_scrollback(5_000), 5_000);
    assert_eq!(clamp_scrollback(u32::MAX), MAX_SCROLLBACK_LINES as usize);
}

#[test]
fn connect_params_without_auth_sock_still_decode() {
    let params: SshConnectParams = serde_json::from_str(r#"{"session_id":"t"}"#).unwrap();
    assert_eq!(params.auth_sock, None);
}

use super::*;

fn sample_messages() -> Vec<Message> {
    let source_space = "00000000-0000-0000-0000-000000000001"
        .parse()
        .expect("valid source Space id");
    let destination_space = "00000000-0000-0000-0000-000000000002"
        .parse()
        .expect("valid destination Space id");
    let tab_id = "00000000-0000-0000-0000-000000000003"
        .parse()
        .expect("valid tab id");
    vec![
        Message::Hello(Hello::current("test", Some(5000))),
        Message::CreateSession {
            req_id: 7,
            id: None,
            options: CreateOptions {
                shell: Some("/bin/sh".into()),
                env: vec![("A".into(), "b".into())],
                cols: 80,
                rows: 24,
                ..Default::default()
            },
            colors: Some((&labonair_terminal_core::TerminalColors::xterm_default()).into()),
        },
        Message::Attach {
            session: 3,
            cols: 100,
            rows: 30,
            attachment_id: TerminalAttachmentId([7; 16]),
        },
        Message::Attached {
            session: 3,
            cols: 100,
            rows: 30,
            attachment_id: TerminalAttachmentId([7; 16]),
            attached_count: 2,
            resize_controller: Some(TerminalAttachmentId([7; 16])),
            acknowledged_input_sequence: 4,
        },
        Message::AttachmentState {
            session: 3,
            attached_count: 2,
            resize_controller: Some(TerminalAttachmentId([7; 16])),
        },
        Message::InputAck {
            session: 3,
            attachment_id: TerminalAttachmentId([7; 16]),
            sequence: 4,
        },
        Message::InputRejected {
            session: 3,
            attachment_id: TerminalAttachmentId([7; 16]),
            sequence: 5,
            reason: "sequence gap".into(),
        },
        Message::Sessions {
            req_id: None,
            sessions: vec![SessionInfo {
                id: 1,
                pane_tag: Some("p".into()),
                label: None,
                cwd: Some("/tmp".into()),
                title: None,
                status: SessionStatus::Exited,
                exit_code: Some(3),
                attached: false,
                attached_count: 0,
                resize_controller: None,
                cols: 80,
                rows: 24,
                foreground: None,
                persist_key: "k".into(),
                restored: true,
            }],
        },
        Message::Event {
            session: 1,
            event: SessionEvent::CommandFinished { exit_code: Some(0) },
        },
        Message::Detached {
            session: 1,
            reason: DetachReason::Shutdown,
        },
        Message::Shutdown,
        Message::ListSessions { req_id: Some(3) },
        Message::Error {
            req_id: None,
            session: Some(1),
            kind: ErrorKind::Rejected,
            message: "no resize control".into(),
        },
        Message::Rpc {
            req_id: 9,
            call: RpcCall::SshConnect(connect_params()),
        },
        Message::Rpc {
            req_id: 10,
            call: RpcCall::TransferResolve {
                job_id: "j".into(),
                resolution: WireResolution::Rename { name: "b".into() },
                prompt_request_id: None,
            },
        },
        Message::Rpc {
            req_id: 11,
            call: RpcCall::SftpMkdir {
                session: "s".into(),
                path: "/a/b".into(),
                recursive: true,
            },
        },
        Message::RpcOk {
            req_id: 9,
            value: RpcValue::SshConnected { session: 4 },
        },
        Message::RpcOk {
            req_id: 12,
            value: RpcValue::Entries(vec![labonair_sftp::RemoteEntry {
                name: "f".into(),
                path: "/f".into(),
                size: 1,
                modified_at: 2,
                is_dir: false,
                is_symlink: false,
                symlink_target: None,
                permissions: "rw-r--r--".into(),
            }]),
        },
        Message::RpcOk {
            req_id: 13,
            value: RpcValue::Transfers(vec![WireTransferSnapshot {
                job: labonair_transfers::TransferJob {
                    id: "j".into(),
                    session_id: "s".into(),
                    host_id: "host-1".into(),
                    src_path: "/a".into(),
                    dest_path: "/b".into(),
                    direction: labonair_transfers::TransferDirection::Upload,
                    status: labonair_transfers::TransferStatus::Failed("x".into()),
                    bytes_total: 10,
                    bytes_transferred: 5,
                    speed_bps: 1.5,
                    skipped_count: 0,
                },
                steps: vec![(1, "step".into())],
                conflict: Some(("/a".into(), "/b".into())),
                file_error: None,
            }]),
        },
        Message::RpcErr {
            req_id: 9,
            error: WireError::from_labonair(&labonair_errors::LabonairError::AuthFailed(
                "no".into(),
            )),
        },
        Message::BusEvent {
            name: "file_conflict".into(),
            payload: serde_json::json!({ "job_id": "j" }),
        },
        Message::WorkspaceMoveTab {
            req_id: 14,
            source_space,
            expected_source_revision: 3,
            destination_space,
            tab_id,
            position: 2,
        },
        Message::WorkspaceMovedTab {
            req_id: 15,
            source: labonair_workspace_storage::CommittedChange {
                space_id: source_space,
                revision: 4,
                change: labonair_workspace_storage::WorkspaceChange::RemoveTab { tab_id },
            },
            destination: labonair_workspace_storage::CommittedChange {
                space_id: destination_space,
                revision: 5,
                change: labonair_workspace_storage::WorkspaceChange::AddTab {
                    tab: labonair_workspace_storage::StoredTab {
                        id: tab_id,
                        payload: serde_json::json!({ "title": "moved" }),
                        scrollback_keys: vec!["scrollback-key".into()],
                    },
                    position: 2,
                },
            },
        },
        Message::ConnectionLost {
            session: 4,
            reason: "Connection timed out".into(),
        },
    ]
}

fn connect_params() -> SshConnectParams {
    SshConnectParams {
        session_id: "tab-1".into(),
        host_id: "host-1".into(),
        password: Some("hunter2-password".into()),
        passphrase: Some("hunter2-passphrase".into()),
        host: SshHostSnapshot {
            hosts: vec![HostRecord {
                id: "host-1".into(),
                host_address: "example.org".into(),
                port: 22,
                username: "me".into(),
                auth_method: "password".into(),
                ..Default::default()
            }],
            credentials: vec![CredentialRecord {
                id: "cred-1".into(),
                ..Default::default()
            }],
            secrets: vec![SecretEntry {
                service: labonair_secrets::HOST_SERVICE.into(),
                account: "host-1".into(),
                value: "hunter2-secret".into(),
            }],
        },
        ..Default::default()
    }
}

fn all_frames() -> Vec<Frame> {
    let mut frames: Vec<Frame> = sample_messages().into_iter().map(Frame::Control).collect();
    for kind in [
        DataKind::Output,
        DataKind::Snapshot,
        DataKind::Resync,
        DataKind::SequencedInput,
    ] {
        frames.push(Frame::Data {
            kind,
            session: u64::MAX - 1,
            data: (0..=255u8).collect(),
        });
    }
    frames.push(Frame::Data {
        kind: DataKind::Output,
        session: 0,
        data: Vec::new(),
    });
    frames
}

#[test]
fn round_trip_every_frame() {
    for frame in all_frames() {
        let mut buf = Vec::new();
        frame.encode(&mut buf).unwrap();
        let (decoded, used) = Frame::decode(&buf).unwrap().unwrap();
        assert_eq!(used, buf.len());
        assert_eq!(decoded, frame);
    }
}

#[test]
fn data_frame_layout_is_raw() {
    let buf = data_frame(DataKind::Output, 0x0102, b"hi");
    assert_eq!(buf[0], 0x01);
    assert_eq!(&buf[1..9], &0x0102u64.to_le_bytes());
    assert_eq!(&buf[9..13], &2u32.to_le_bytes());
    assert_eq!(&buf[13..], b"hi");
}

#[test]
fn sequenced_input_round_trips_opaque_identity_and_bytes() {
    let attachment = TerminalAttachmentId([0xa5; 16]);
    let frame = sequenced_input_frame(19, attachment, 42, &[0, 0xff, b'\n']);
    let decoded = read_frame_blocking(&mut &frame[..]).expect("valid frame");
    assert_eq!(
        decoded,
        Some(Frame::Data {
            kind: DataKind::SequencedInput,
            session: 19,
            data: [
                attachment.0.as_slice(),
                &42_u64.to_le_bytes(),
                &[0, 0xff, b'\n']
            ]
            .concat(),
        })
    );
    let Some(Frame::Data { data, .. }) = decoded else {
        panic!("sequenced data frame");
    };
    assert_eq!(
        decode_sequenced_input(&data),
        Some((attachment, 42, &[0, 0xff, b'\n'][..]))
    );
    assert!(decode_sequenced_input(&data[..23]).is_none());
}

#[test]
fn partial_reads_at_every_split_point() {
    let mut stream = Vec::new();
    for frame in all_frames() {
        frame.encode(&mut stream).unwrap();
    }
    // Feed one byte at a time, as the worst-case partial read.
    let mut pending = Vec::new();
    let mut decoded = Vec::new();
    for byte in stream {
        pending.push(byte);
        while let Some((frame, used)) = Frame::decode(&pending).unwrap() {
            pending.drain(..used);
            decoded.push(frame);
        }
    }
    assert!(pending.is_empty());
    assert_eq!(decoded, all_frames());
}

#[test]
fn oversize_is_rejected_from_the_header() {
    let mut buf = vec![DataKind::Output as u8];
    buf.extend_from_slice(&1u64.to_le_bytes());
    buf.extend_from_slice(&(MAX_FRAME_LEN as u32 + 1).to_le_bytes());
    assert!(matches!(
        Frame::decode(&buf),
        Err(ProtocolError::Oversize(_))
    ));
    let mut control = vec![CONTROL_TAG];
    control.extend_from_slice(&u32::MAX.to_le_bytes());
    assert!(matches!(
        Frame::decode(&control),
        Err(ProtocolError::Oversize(_))
    ));
}

#[test]
fn unknown_type_and_garbage_json_are_errors_not_panics() {
    assert!(matches!(
        Frame::decode(&[0x7f, 0, 0, 0, 0]),
        Err(ProtocolError::UnknownFrameType(0x7f))
    ));
    let mut buf = vec![CONTROL_TAG];
    buf.extend_from_slice(&3u32.to_le_bytes());
    buf.extend_from_slice(b"{{{");
    assert!(matches!(Frame::decode(&buf), Err(ProtocolError::Json(_))));
}

#[test]
fn unknown_control_variant_decodes_as_unknown() {
    let json = br#"{"type":"ssh_connect","host":"x"}"#;
    let mut buf = vec![CONTROL_TAG];
    buf.extend_from_slice(&(json.len() as u32).to_le_bytes());
    buf.extend_from_slice(json);
    let (frame, _) = Frame::decode(&buf).unwrap().unwrap();
    assert_eq!(frame, Frame::Control(Message::Unknown));
}

#[test]
fn arbitrary_bytes_never_panic() {
    // Deterministic xorshift "fuzz": decode must return, never panic.
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    for _ in 0..2000 {
        let mut buf = Vec::new();
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let len = (state % 64) as usize;
        let mut s = state;
        for _ in 0..len {
            s = s.wrapping_mul(6364136223846793005).wrapping_add(1);
            buf.push((s >> 56) as u8);
        }
        let _ = Frame::decode(&buf);
    }
}

#[test]
fn secrets_never_show_up_in_debug_output() {
    let message = Message::Rpc {
        req_id: 1,
        call: RpcCall::SshConnect(connect_params()),
    };
    let text = format!("{message:?}");
    assert!(!text.contains("hunter2"), "secret leaked: {text}");
    assert!(text.contains("<redacted>"));
    assert!(text.contains("host-1"), "non-secrets stay readable");
    let pretty = format!("{:#?}", connect_params());
    assert!(!pretty.contains("hunter2"));

    let host = connect_params().host;
    let secret = |text: String| {
        assert!(!text.contains("hunter2"), "secret leaked: {text}");
    };
    for call in [
        RpcCall::SshForwardOpen {
            request: labonair_ssh::ForwardOpenRequest {
                spec: labonair_ssh::ForwardSpec {
                    id: labonair_ssh::ForwardId("f".into()),
                    host_id: "host-1".into(),
                    kind: labonair_ssh::ForwardKind::Local,
                    name: None,
                    listen_host: "127.0.0.1".into(),
                    listen_port: 0,
                    target_host: "db".into(),
                    target_port: 5432,
                },
                lifetime: labonair_ssh::ForwardLifetime::Pinned,
            },
            host: host.clone(),
        },
        RpcCall::SshForwardAttachHost {
            host_id: "host-1".into(),
            host,
        },
        RpcCall::SshForwardAnswerPrompt {
            id: labonair_ssh::ForwardId("f".into()),
            prompt_request_id: labonair_ssh::PromptRequestId::new("r"),
            answer: labonair_ssh::PromptAnswer::Secret(Some("hunter2".into())),
        },
    ] {
        secret(format!("{call:?}"));
        secret(format!("{:#?}", Message::Rpc { req_id: 1, call }));
    }
}

#[test]
fn unknown_calls_decode_as_unknown() {
    let json = br#"{"type":"rpc","req_id":5,"call":{"call":"from_the_future","x":1}}"#;
    let mut buf = vec![CONTROL_TAG];
    buf.extend_from_slice(&(json.len() as u32).to_le_bytes());
    buf.extend_from_slice(json);
    let (frame, _) = Frame::decode(&buf).unwrap().unwrap();
    assert_eq!(
        frame,
        Frame::Control(Message::Rpc {
            req_id: 5,
            call: RpcCall::Unknown
        })
    );
}

#[test]
fn typed_errors_survive_the_wire() {
    use labonair_errors::LabonairError as E;
    for error in [
        E::AuthFailed("a".into()),
        E::NetworkError("b".into()),
        E::HostKeyMismatch("c".into()),
        E::IoError("d".into()),
        E::NotConnected("e".into()),
        E::NotFound("f".into()),
        E::PermissionDenied("g".into()),
        E::InvalidInput("h".into()),
        E::Timeout("i".into()),
        E::Conflict("j".into()),
        E::Internal("k".into()),
    ] {
        let wire = WireError::from_labonair(&error);
        assert!(wire.code.is_some());
        assert_eq!(wire.into_labonair(), error);
    }
    assert_eq!(
        WireError::plain("x").into_labonair(),
        E::Internal("x".into())
    );
}

#[test]
fn resolutions_round_trip() {
    use labonair_transfers::TransferResolution as R;
    for resolution in [
        R::Overwrite,
        R::Skip,
        R::SkipAll,
        R::Rename("n".into()),
        R::Abort,
    ] {
        assert_eq!(
            R::from(WireResolution::from(resolution.clone())),
            resolution
        );
    }
}

#[test]
fn wire_colors_round_trip() {
    let colors = labonair_terminal_core::TerminalColors::xterm_default();
    let wire = WireColors::from(&colors);
    assert_eq!(labonair_terminal_core::TerminalColors::from(&wire), colors);
}

#[test]
fn the_handshake_stays_readable_across_revisions() {
    let bare: HelloAck = serde_json::from_str("{}").unwrap();
    assert_eq!(bare.revision, 0);
    let newer: Hello = serde_json::from_str(r#"{"revision":99,"later_field":1}"#).unwrap();
    assert_eq!(newer.revision, 99);
}
