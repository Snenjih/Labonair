// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Dragging rows out of the file manager into other applications.
//!
//! Local rows are offered as existing files. Remote rows are offered as file
//! promises: the drop target picks the destination and the provider downloads
//! through the transfer queue, so progress shows up in the transfers UI.

use super::*;
use gpui::{
    FileDragError, FileDragItem, FileDragRequest, FilePromise, FilePromiseKind, LocalFileDragItem,
};
use labonair_transfers::{
    TransferDirection, TransferEvent, TransferEventError, TransferEventSource, TransferRequest,
    TransferStatus,
};

/// A dragged row reduced to what building a drag item needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct DragSource {
    pub path: String,
    pub is_dir: bool,
}

impl DragSource {
    pub(super) fn file_name(&self) -> &str {
        self.path
            .trim_end_matches(['/', '\\'])
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or_default()
    }

    fn promise_kind(&self) -> FilePromiseKind {
        if self.is_dir {
            FilePromiseKind::Directory
        } else {
            FilePromiseKind::File
        }
    }
}

/// The real rows among `paths`, in `paths` order. The synthetic `..` row and
/// paths no longer listed are dropped.
pub(super) fn drag_sources(paths: &[String], entries: &[Entry]) -> Vec<DragSource> {
    paths
        .iter()
        .filter_map(|path| {
            entries
                .iter()
                .find(|entry| &entry.path == path && !entry.is_parent_link)
                .map(|entry| DragSource {
                    path: entry.path.clone(),
                    is_dir: entry.is_dir,
                })
        })
        .collect()
}

/// Downloads `request` through the transfer queue and resolves when the job
/// reaches a terminal state.
pub(super) async fn download_and_wait(
    service: &dyn TransferService,
    events: &dyn TransferEventSource,
    request: TransferRequest,
) -> Result<(), String> {
    let mut receiver = events.subscribe();
    let job_id = service.enqueue(request).await?;
    loop {
        match receiver.recv().await {
            Ok(TransferEvent::Progress(job)) if job.id == job_id => match job.status {
                TransferStatus::Completed => return Ok(()),
                TransferStatus::Failed(error) => return Err(error),
                TransferStatus::Cancelled => return Err("the transfer was cancelled".into()),
                TransferStatus::Queued | TransferStatus::Running | TransferStatus::Paused => {}
            },
            Ok(_) => {}
            Err(TransferEventError::Lagged(_)) => {
                return Err("transfer progress events were lost".into())
            }
            Err(TransferEventError::Closed) => {
                return Err("the transfer event stream closed".into())
            }
        }
    }
}

impl SftpView {
    /// Hands the dragged rows of `side` to the OS drag session. Called while
    /// a mouse-drag event is handled, after the pointer left the view.
    pub(super) fn start_native_drag(
        &mut self,
        side: Side,
        paths: &[String],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.native_drag_declined = true;
        let entries = match side {
            Side::Local => &self.local.entries,
            Side::Remote => &self.remote.entries,
        };
        let sources = drag_sources(paths, entries);
        let request = match side {
            Side::Local => local_request(&sources),
            Side::Remote => self.remote_request(&sources, cx),
        };
        let result = request.and_then(|request| window.start_file_drag(request));
        match result {
            Ok(()) => {
                cx.stop_active_drag(window);
                self.dragging_side = None;
                cx.notify();
            }
            Err(FileDragError::Unsupported) => {}
            Err(error) => self.notify_error(
                "Could not drag out of the file manager",
                error.to_string(),
                "sftp-native-drag",
                cx,
            ),
        }
    }

    fn remote_request(
        &self,
        sources: &[DragSource],
        cx: &mut Context<Self>,
    ) -> Result<FileDragRequest, FileDragError> {
        let Some((session_id, service)) = self.transfer_context() else {
            return Err(FileDragError::Empty);
        };
        let items = sources
            .iter()
            .map(|source| {
                let (outcome, result) = tokio::sync::oneshot::channel::<Result<(), String>>();
                let request_base = TransferRequest {
                    session_id: session_id.clone(),
                    host_id: self.host_id.clone(),
                    src_path: source.path.clone(),
                    dest_path: String::new(),
                    direction: TransferDirection::Download,
                };
                let service = service.clone();
                let events = self.transfer_events.clone();
                let runtime = self.tokio.clone();
                let promise = FilePromise::new(
                    source.file_name(),
                    source.promise_kind(),
                    move |destination| {
                        let request = TransferRequest {
                            dest_path: destination.to_string_lossy().into_owned(),
                            ..request_base
                        };
                        let downloaded =
                            runtime.block_on(download_and_wait(&*service, &*events, request));
                        let _ = outcome.send(downloaded.clone());
                        downloaded
                    },
                )?;
                cx.spawn(async move |this, cx| {
                    if let Ok(Err(error)) = result.await {
                        this.update(cx, |this, cx| {
                            this.notify_operation_error(
                                "Download failed",
                                error,
                                "sftp-native-drag-download",
                                cx,
                            )
                        })
                        .ok();
                    }
                })
                .detach();
                Ok(FileDragItem::Promise(promise))
            })
            .collect::<Result<Vec<_>, FileDragError>>()?;
        FileDragRequest::new(items)
    }
}

fn local_request(sources: &[DragSource]) -> Result<FileDragRequest, FileDragError> {
    let items = sources
        .iter()
        .map(|source| LocalFileDragItem::new(&source.path).map(FileDragItem::Local))
        .collect::<Result<Vec<_>, _>>()?;
    FileDragRequest::new(items)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(path: &str, is_dir: bool, is_parent_link: bool) -> Entry {
        Entry {
            name: path.rsplit('/').next().unwrap_or_default().to_string(),
            path: path.to_string(),
            size: 0,
            modified_at: 0,
            created_at: 0,
            is_dir,
            is_symlink: false,
            symlink_target: None,
            permissions: String::new(),
            is_parent_link,
        }
    }

    #[test]
    fn parent_row_and_unknown_paths_are_never_dragged() {
        let entries = vec![
            entry("/srv", true, true),
            entry("/srv/a.txt", false, false),
            entry("/srv/dir", true, false),
        ];
        let paths = vec![
            "/srv/dir".to_string(),
            "/srv".to_string(),
            "/srv/gone".to_string(),
            "/srv/a.txt".to_string(),
        ];
        assert_eq!(
            drag_sources(&paths, &entries),
            vec![
                DragSource {
                    path: "/srv/dir".into(),
                    is_dir: true
                },
                DragSource {
                    path: "/srv/a.txt".into(),
                    is_dir: false
                },
            ]
        );
    }

    #[test]
    fn promise_name_is_the_last_component() {
        for (path, name) in [("/a/b.txt", "b.txt"), ("/a/dir/", "dir"), ("C:\\x\\y", "y")] {
            let source = DragSource {
                path: path.into(),
                is_dir: false,
            };
            assert_eq!(source.file_name(), name, "{path}");
        }
    }

    #[test]
    fn directory_sources_promise_directories() {
        let dir = DragSource {
            path: "/a/d".into(),
            is_dir: true,
        };
        let file = DragSource {
            path: "/a/f".into(),
            is_dir: false,
        };
        assert_eq!(dir.promise_kind(), FilePromiseKind::Directory);
        assert_eq!(file.promise_kind(), FilePromiseKind::File);
    }

    #[test]
    fn local_request_keeps_every_selected_row() {
        let sources = vec![
            DragSource {
                path: "/tmp/a".into(),
                is_dir: false,
            },
            DragSource {
                path: "/tmp/b".into(),
                is_dir: true,
            },
        ];
        let items = local_request(&sources).expect("request").into_items();
        assert_eq!(items.len(), 2);
        assert!(items.iter().all(|i| matches!(i, FileDragItem::Local(_))));
    }

    #[test]
    fn empty_selection_is_rejected() {
        assert_eq!(local_request(&[]).err(), Some(FileDragError::Empty));
    }

    struct ScriptedTransfers {
        events: Vec<TransferEvent>,
    }

    struct ScriptedReceiver(std::collections::VecDeque<TransferEvent>);

    impl labonair_transfers::TransferEventReceiver for ScriptedReceiver {
        fn recv<'a>(
            &'a mut self,
        ) -> labonair_transfers::BoxFuture<'a, Result<TransferEvent, TransferEventError>> {
            let next = self.0.pop_front().ok_or(TransferEventError::Closed);
            Box::pin(async move { next })
        }
    }

    impl TransferEventSource for ScriptedTransfers {
        fn subscribe(&self) -> Box<dyn labonair_transfers::TransferEventReceiver> {
            Box::new(ScriptedReceiver(self.events.clone().into()))
        }
    }

    impl TransferService for ScriptedTransfers {
        fn enqueue<'a>(
            &'a self,
            _: TransferRequest,
        ) -> labonair_transfers::BoxFuture<'a, Result<String, String>> {
            Box::pin(async { Ok("job-1".to_string()) })
        }

        fn cancel<'a>(
            &'a self,
            _: String,
        ) -> labonair_transfers::BoxFuture<'a, Result<(), String>> {
            Box::pin(async { Ok(()) })
        }

        fn resolve<'a>(
            &'a self,
            _: String,
            _: labonair_transfers::TransferResolution,
        ) -> labonair_transfers::BoxFuture<'a, Result<(), String>> {
            Box::pin(async { Ok(()) })
        }
    }

    fn progress(id: &str, status: TransferStatus) -> TransferEvent {
        TransferEvent::Progress(labonair_transfers::TransferJob {
            id: id.into(),
            session_id: "s".into(),
            host_id: "h".into(),
            src_path: "/a".into(),
            dest_path: "/b".into(),
            direction: TransferDirection::Download,
            status,
            bytes_total: 0,
            bytes_transferred: 0,
            speed_bps: 0.0,
            skipped_count: 0,
        })
    }

    fn download_outcome(events: Vec<TransferEvent>) -> Result<(), String> {
        let transfers = ScriptedTransfers { events };
        let request = TransferRequest {
            session_id: "s".into(),
            host_id: "h".into(),
            src_path: "/a".into(),
            dest_path: "/b".into(),
            direction: TransferDirection::Download,
        };
        tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("runtime")
            .block_on(download_and_wait(&transfers, &transfers, request))
    }

    #[test]
    fn download_waits_for_its_own_job_to_complete() {
        let outcome = download_outcome(vec![
            progress("other", TransferStatus::Failed("not mine".into())),
            progress("job-1", TransferStatus::Running),
            progress("job-1", TransferStatus::Completed),
        ]);
        assert_eq!(outcome, Ok(()));
    }

    #[test]
    fn download_reports_failure_cancel_and_closed_stream() {
        assert_eq!(
            download_outcome(vec![progress(
                "job-1",
                TransferStatus::Failed("boom".into())
            )]),
            Err("boom".to_string())
        );
        assert!(
            download_outcome(vec![progress("job-1", TransferStatus::Cancelled)])
                .is_err_and(|e| e.contains("cancelled"))
        );
        assert!(download_outcome(Vec::new()).is_err_and(|e| e.contains("closed")));
    }
}
