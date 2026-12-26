// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

use super::*;
use labonair_ssh_transport::test_support::{DirRemote, Fault, Scratch};

struct Harness {
    events: EventBus,
    conflicts: ConflictMap,
    cancel: CancellationToken,
    settings: TransferSettings,
}

impl Harness {
    fn new(policy: &str) -> Self {
        let settings = TransferSettings::default();
        *labonair_util::sync::lock(&settings.default_conflict_resolution) = policy.into();
        *labonair_util::sync::lock(&settings.on_folder_file_error) = "abort".into();
        Self {
            events: EventBus::new(),
            conflicts: Default::default(),
            cancel: CancellationToken::new(),
            settings,
        }
    }

    async fn run(
        &self,
        remote: &DirRemote,
        direction: TransferDirection,
        src: String,
        dest: String,
    ) -> Result<(), String> {
        self.run_job(remote, direction, src, dest).await.0
    }

    async fn run_job(
        &self,
        remote: &DirRemote,
        direction: TransferDirection,
        src: String,
        dest: String,
    ) -> (Result<(), String>, TransferJob) {
        let mut job = TransferJob {
            id: "job".into(),
            session_id: "session".into(),
            host_id: "host-1".into(),
            src_path: src,
            dest_path: dest,
            direction,
            status: TransferStatus::Running,
            bytes_total: 0,
            bytes_transferred: 0,
            speed_bps: 0.0,
            skipped_count: 0,
        };
        let ctx = Ctx {
            events: &self.events,
            conflicts: &self.conflicts,
            cancel: &self.cancel,
            settings: &self.settings,
        };
        let result = run_job(&mut job, remote, None, ctx).await;
        (result, job)
    }
}

const DIRECTIONS: [TransferDirection; 2] = [TransferDirection::Download, TransferDirection::Upload];

/// Larger than one chunk, so a fault fires mid-file.
fn big() -> String {
    "n".repeat(200_000)
}

fn faulty(direction: TransferDirection, fault: Fault) -> DirRemote {
    let mut remote = DirRemote::default();
    match direction {
        TransferDirection::Download => remote.read_fault = Some(fault),
        TransferDirection::Upload => remote.write_fault = Some(fault),
    }
    remote
}

async fn interrupted_overwrite_keeps_old(cancel: bool) {
    for direction in DIRECTIONS {
        let dir = Scratch::new();
        let harness = Harness::new("overwrite");
        let fault = if cancel {
            Fault::Cancel(harness.cancel.clone())
        } else {
            Fault::Disconnect
        };
        let result = harness
            .run(
                &faulty(direction, fault),
                direction,
                dir.file("src", &big()),
                dir.file("dest", "old"),
            )
            .await;
        assert!(result.is_err(), "{direction:?}");
        assert_eq!(dir.read("dest"), "old", "{direction:?}");
        assert_eq!(dir.names(), ["dest", "src"], "{direction:?}");
    }
}

#[tokio::test]
async fn cancel_mid_transfer_keeps_the_old_file_and_no_part() {
    interrupted_overwrite_keeps_old(true).await;
}

#[tokio::test]
async fn disconnect_mid_transfer_keeps_the_old_file_and_no_part() {
    interrupted_overwrite_keeps_old(false).await;
}

#[tokio::test]
async fn disconnect_inside_a_folder_keeps_the_old_file_and_no_part() {
    for direction in DIRECTIONS {
        let root = Scratch::new();
        for side in ["src", "dest"] {
            std::fs::create_dir(root.path(side)).unwrap();
        }
        root.file("src/f", &big());
        root.file("dest/f", "old");
        let result = Harness::new("overwrite")
            .run(
                &faulty(direction, Fault::Disconnect),
                direction,
                root.path("src"),
                root.path("dest"),
            )
            .await;
        assert!(result.is_err(), "{direction:?}");
        assert_eq!(root.read("dest/f"), "old", "{direction:?}");
        assert_eq!(std::fs::read_dir(root.path("dest")).unwrap().count(), 1);
    }
}

#[tokio::test]
async fn overwrite_replaces_the_target_without_leftovers() {
    for direction in DIRECTIONS {
        let dir = Scratch::new();
        Harness::new("overwrite")
            .run(
                &DirRemote::default(),
                direction,
                dir.file("src", "new"),
                dir.file("dest", "old"),
            )
            .await
            .unwrap();
        assert_eq!(dir.read("dest"), "new", "{direction:?}");
        assert_eq!(dir.names(), ["dest", "src"], "{direction:?}");
    }
}

#[tokio::test]
async fn failed_remote_create_with_skip_policy_reports_an_error() {
    let dir = Scratch::new();
    let remote = DirRemote {
        refuse_create: true,
        ..DirRemote::default()
    };
    let error = Harness::new("skip")
        .run(
            &remote,
            TransferDirection::Upload,
            dir.file("src", "new"),
            dir.path("dest"),
        )
        .await
        .unwrap_err();
    assert!(error.contains("permission denied"), "{error}");
}

#[tokio::test]
async fn failed_remote_mkdir_reports_the_real_error() {
    let dir = Scratch::new();
    std::fs::create_dir(dir.path("src")).unwrap();
    let remote = DirRemote {
        refuse_mkdir: true,
        ..DirRemote::default()
    };
    let error = Harness::new("skip")
        .run(
            &remote,
            TransferDirection::Upload,
            dir.path("src"),
            dir.path("dest"),
        )
        .await
        .unwrap_err();
    assert!(error.contains("permission denied"), "{error}");
}

#[tokio::test]
async fn unknown_resolution_setting_asks_instead_of_overwriting() {
    for direction in DIRECTIONS {
        let dir = Scratch::new();
        let harness = Harness::new("Overwrite!");
        let mut events = harness.events.subscribe();
        let answer = async {
            while events.recv().await.unwrap().name != "file_conflict" {}
            let sender = harness.conflicts.lock().await.remove("job").unwrap();
            sender.send(TransferResolution::Abort).unwrap();
        };
        let remote = DirRemote::default();
        let run = harness.run(
            &remote,
            direction,
            dir.file("src", "new"),
            dir.file("dest", "old"),
        );
        let (result, ()) = tokio::join!(run, answer);
        assert!(result.is_err());
        assert_eq!(dir.read("dest"), "old");
    }
}

#[test]
fn unknown_policy_strings_mean_ask() {
    assert_eq!(ConflictPolicy::from_setting("replace"), ConflictPolicy::Ask);
    assert_eq!(FileErrorPolicy::from_setting("x"), FileErrorPolicy::Ask);
}

#[tokio::test]
async fn hostile_name_in_a_remote_directory_aborts() {
    let dir = Scratch::new();
    std::fs::create_dir(dir.path("src")).unwrap();
    dir.file("src/ok", "x");
    let remote = DirRemote {
        extra_name: Some("../escape".into()),
        ..DirRemote::default()
    };
    let error = Harness::new("overwrite")
        .run(
            &remote,
            TransferDirection::Download,
            dir.path("src"),
            dir.path("dest"),
        )
        .await
        .unwrap_err();
    assert!(error.contains("unsafe file name"), "{error}");
    assert_eq!(dir.names(), ["src"]);
}

#[tokio::test]
async fn folder_upload_progress_never_exceeds_the_scanned_total() {
    let root = Scratch::new();
    std::fs::create_dir(root.path("src")).unwrap();
    std::fs::create_dir(root.path("dest")).unwrap();
    let target = root.file("outside", &big());
    std::os::unix::fs::symlink(&target, root.path("src/link")).unwrap();
    root.file("src/plain", &big());
    let (result, job) = Harness::new("overwrite")
        .run_job(
            &DirRemote::default(),
            TransferDirection::Upload,
            root.path("src"),
            root.path("dest"),
        )
        .await;
    result.unwrap();
    assert!(
        job.bytes_transferred <= job.bytes_total,
        "{} > {}",
        job.bytes_transferred,
        job.bytes_total
    );
}
