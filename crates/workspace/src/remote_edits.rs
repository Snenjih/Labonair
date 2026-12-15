// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! [`RemoteEdits`]: the workspace's controller for remote files staged into a
//! local temp copy. It owns which editor document is which remote file, what
//! of it the server has accepted, and the conflict notification. The temp copy
//! is uploaded back on save and removed with its document.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use gpui::{App, Context, EventEmitter, Subscription, Task};
use labonair_ssh::{SshRemoteFileService, SshRemoteSave, SshSessionId};
use tokio::runtime::Handle as TokioHandle;
use tokio::sync::oneshot;

const OVERWRITE_ACTION: &str = "workspace.remote-edit-overwrite";

struct RemoteEdit {
    session_id: String,
    host_id: String,
    remote_path: String,
    temp_path: String,
    /// Last-seen dirty flag: a `true -> false` transition means the editor
    /// just saved, so the temp copy is pushed back to the host.
    dirty: bool,
    /// The open `changed on server` notification of this copy.
    conflict_notification: Option<u64>,
    /// Uploads started, and the newest one the server accepted.
    saves: u64,
    uploaded: u64,
    /// The last finished upload was refused or failed.
    failed: bool,
}

pub(crate) enum RemoteEditEvent {
    /// A temp copy is ready to be opened in an editor.
    Staged {
        session_id: String,
        remote_path: String,
        host_id: String,
        temp_path: String,
        opened: RemoteEditOpenAck,
    },
    /// The server accepted an upload of the document in `slot`.
    Accepted { slot: u64 },
}

pub(crate) type RemoteEditOpenAck = Arc<Mutex<Option<oneshot::Sender<Result<(), String>>>>>;

pub(crate) fn complete_remote_edit_open(ack: &RemoteEditOpenAck) {
    let sender = match ack.lock() {
        Ok(mut guard) => guard.take(),
        Err(poisoned) => poisoned.into_inner().take(),
    };
    if let Some(sender) = sender {
        let _ = sender.send(Ok(()));
    }
}

pub(crate) struct RemoteEdits {
    service: Arc<dyn SshRemoteFileService>,
    tokio: TokioHandle,
    /// By editor document slot.
    edits: HashMap<u64, RemoteEdit>,
    _overwrite: Subscription,
}

impl EventEmitter<RemoteEditEvent> for RemoteEdits {}

impl RemoteEdits {
    pub(crate) fn new(
        service: Arc<dyn SshRemoteFileService>,
        tokio: TokioHandle,
        cx: &mut Context<Self>,
    ) -> Self {
        let overwrite = cx.subscribe(
            &labonair_notifications::notification_center(cx),
            |this, _, event: &labonair_notifications::NotificationActionEvent, cx| {
                if event.action_id != OVERWRITE_ACTION {
                    return;
                }
                let slot = this
                    .edits
                    .iter()
                    .find(|(_, e)| e.conflict_notification == Some(event.notification_id))
                    .map(|(slot, _)| *slot);
                if let Some(slot) = slot {
                    this.upload(slot, true, cx);
                }
            },
        );
        Self {
            service,
            tokio,
            edits: HashMap::new(),
            _overwrite: overwrite,
        }
    }

    pub(crate) fn contains(&self, slot: u64) -> bool {
        self.edits.contains_key(&slot)
    }

    #[cfg(test)]
    pub(crate) fn is_empty(&self) -> bool {
        self.edits.is_empty()
    }

    /// The host the copy in `slot` is saved back to.
    pub(crate) fn host_of(&self, slot: u64) -> Option<&str> {
        self.edits.get(&slot).map(|e| e.host_id.as_str())
    }

    /// Whether the server has not accepted the latest save of `slot`.
    pub(crate) fn awaits_server(&self, slot: u64) -> bool {
        self.edits.get(&slot).is_some_and(|e| e.uploaded < e.saves)
    }

    /// `(slot, remote path)` of every open copy.
    pub(crate) fn paths(&self) -> impl Iterator<Item = (u64, &str)> {
        self.edits
            .iter()
            .map(|(slot, e)| (*slot, e.remote_path.as_str()))
    }

    pub(crate) fn slot_of_temp(&self, temp_path: &str) -> Option<u64> {
        self.edits
            .iter()
            .find(|(_, e)| e.temp_path == temp_path)
            .map(|(slot, _)| *slot)
    }

    /// The slot already showing `remote_path` of `session_id`, else download a
    /// temp copy off-thread and announce it with [`RemoteEditEvent::Staged`].
    pub(crate) fn stage(
        &mut self,
        session_id: String,
        remote_path: String,
        host_id: String,
        report_errors: bool,
        cx: &mut Context<Self>,
    ) -> (Option<u64>, Task<Result<(), String>>) {
        let open = self
            .edits
            .iter()
            .find(|(_, e)| e.session_id == session_id && e.remote_path == remote_path)
            .map(|(slot, _)| *slot);
        if let Some(slot) = open {
            return (Some(slot), Task::ready(Ok(())));
        }
        let service = self.service.clone();
        let (sid, rpath) = (session_id.clone(), remote_path.clone());
        let job = self.tokio.spawn(async move {
            service
                .prepare_remote_edit(SshSessionId::new(sid), rpath, None)
                .await
        });
        let (opened_sender, opened_receiver) = oneshot::channel();
        let open_ack = Arc::new(Mutex::new(Some(opened_sender)));
        let worker_ack = open_ack.clone();
        cx.spawn(async move |this, cx| {
            let temp_path = match job.await.unwrap_or_else(|e| Err(e.to_string())) {
                Ok(temp_path) => temp_path,
                Err(error) => {
                    tracing::warn!(%error, "prepare_remote_edit failed");
                    if report_errors {
                        let message = error.clone();
                        let _ = this.update(cx, |_, cx| {
                            report_error("Could not open remote file", message, cx)
                        });
                    }
                    send_open_result(&worker_ack, Err(error));
                    return;
                }
            };
            let result = this
                .update(cx, |_, cx| {
                    cx.emit(RemoteEditEvent::Staged {
                        session_id,
                        remote_path,
                        host_id,
                        temp_path,
                        opened: worker_ack.clone(),
                    });
                })
                .map_err(|error| error.to_string());
            if let Err(error) = result {
                send_open_result(&worker_ack, Err(error));
            }
        })
        .detach();
        let task = cx.spawn(async move |_, _cx| {
            opened_receiver.await.unwrap_or_else(|_| {
                Err("the workspace closed before opening the remote file".into())
            })
        });
        (None, task)
    }

    pub(crate) fn register(
        &mut self,
        slot: u64,
        session_id: String,
        remote_path: String,
        host_id: String,
        temp_path: String,
    ) {
        self.edits.insert(
            slot,
            RemoteEdit {
                session_id,
                host_id,
                remote_path,
                temp_path,
                dirty: false,
                conflict_notification: None,
                saves: 0,
                uploaded: 0,
                failed: false,
            },
        );
    }

    /// Follow the editor's dirty flag and upload when it was just saved, or when
    /// it was written again after an upload that did not go through.
    pub(crate) fn editor_changed(
        &mut self,
        slot: u64,
        dirty: bool,
        wrote: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(edit) = self.edits.get_mut(&slot) else {
            return;
        };
        let saved = edit.dirty && !dirty || wrote && edit.failed;
        edit.dirty = dirty;
        if saved {
            self.upload(slot, false, cx);
        }
    }

    /// The document is gone: remove its temp copy.
    pub(crate) fn release(&mut self, slot: u64) {
        if let Some(edit) = self.edits.remove(&slot) {
            let service = self.service.clone();
            self.tokio.spawn(async move {
                let _ = service.cleanup_remote_edit_temp(edit.temp_path).await;
            });
        }
    }

    fn upload(&mut self, slot: u64, overwrite_changed: bool, cx: &mut Context<Self>) {
        let Some(edit) = self.edits.get_mut(&slot) else {
            return;
        };
        if let Some(id) = edit.conflict_notification.take() {
            labonair_notifications::notification_center(cx)
                .update(cx, |center, cx| center.dismiss(id, cx));
        }
        let service = self.service.clone();
        let (sid, rpath, tpath) = (
            edit.session_id.clone(),
            edit.remote_path.clone(),
            edit.temp_path.clone(),
        );
        edit.saves += 1;
        edit.failed = false;
        let save = edit.saves;
        let remote_path = rpath.clone();
        let job = self.tokio.spawn(async move {
            service
                .save_remote_edit(SshSessionId::new(sid), rpath, tpath, overwrite_changed)
                .await
        });
        cx.spawn(async move |this, cx| {
            let result = job.await.unwrap_or_else(|e| Err(e.to_string()));
            let _ = this.update(cx, |this, cx| match result {
                Ok(SshRemoteSave::Saved) => {
                    if let Some(edit) = this.edits.get_mut(&slot) {
                        edit.uploaded = edit.uploaded.max(save);
                    }
                    cx.emit(RemoteEditEvent::Accepted { slot });
                }
                Ok(SshRemoteSave::ChangedOnServer) => {
                    let notice = labonair_notifications::Notification::problem_titled(
                        &crate::problems::OPERATION_FAILED,
                        "File changed on the server",
                        format!(
                            "{remote_path} was not uploaded. Overwriting discards the server \
                             changes; closing the tab discards yours."
                        ),
                    )
                    .source("ssh")
                    .action(OVERWRITE_ACTION, "Overwrite server copy");
                    let id = labonair_notifications::notification_center(cx)
                        .update(cx, |center, cx| center.push(notice, cx));
                    if let Some(edit) = this.edits.get_mut(&slot) {
                        edit.conflict_notification = id;
                        edit.failed = true;
                    }
                }
                Err(e) => {
                    if let Some(edit) = this.edits.get_mut(&slot) {
                        edit.failed = true;
                    }
                    tracing::warn!(%e, "save_remote_edit failed");
                    report_error("Could not save remote file", e, cx);
                }
            });
        })
        .detach();
    }
}

fn send_open_result(ack: &RemoteEditOpenAck, result: Result<(), String>) {
    let sender = match ack.lock() {
        Ok(mut guard) => guard.take(),
        Err(poisoned) => poisoned.into_inner().take(),
    };
    if let Some(sender) = sender {
        let _ = sender.send(result);
    }
}

fn report_error(title: &'static str, err: String, cx: &mut App) {
    labonair_notifications::notification_center(cx).update(cx, |center, cx| {
        center.push(
            labonair_notifications::Notification::problem_titled(
                &crate::problems::OPERATION_FAILED,
                title,
                "The file could not be transferred over SSH.",
            )
            .source("ssh")
            .details(err),
            cx,
        );
    });
}

#[cfg(test)]
mod tests {
    use std::{
        sync::{Arc, Mutex},
        time::{Duration, Instant},
    };

    use gpui::{AppContext as _, TestAppContext};
    use labonair_ssh::{BoxFuture, SshRemoteFileService};

    use super::*;

    struct RemoteFiles;

    impl SshRemoteFileService for RemoteFiles {
        fn prepare_remote_edit<'a>(
            &'a self,
            _: SshSessionId,
            _: String,
            _: Option<u64>,
        ) -> BoxFuture<'a, Result<String, String>> {
            Box::pin(async { Ok("/tmp/remote-edit".into()) })
        }

        fn save_remote_edit<'a>(
            &'a self,
            _: SshSessionId,
            _: String,
            _: String,
            _: bool,
        ) -> BoxFuture<'a, Result<SshRemoteSave, String>> {
            Box::pin(async { Err("unused".into()) })
        }

        fn cleanup_remote_edit_temp<'a>(&'a self, _: String) -> BoxFuture<'a, Result<(), String>> {
            Box::pin(async { Ok(()) })
        }
    }

    #[gpui::test]
    fn stage_waits_until_workspace_opens_the_editor(cx: &mut TestAppContext) {
        let runtime = tokio::runtime::Runtime::new().expect("test Tokio runtime");
        let observed = Arc::new(Mutex::new(None));
        let observed_event = observed.clone();
        let edits = cx.update(|cx| {
            labonair_notifications::init(cx);
            let edits =
                cx.new(|cx| RemoteEdits::new(Arc::new(RemoteFiles), runtime.handle().clone(), cx));
            cx.subscribe(&edits, move |_, event, _cx| {
                if let RemoteEditEvent::Staged { opened, .. } = event {
                    *observed_event.lock().expect("event ack") = Some(opened.clone());
                }
            })
            .detach();
            edits
        });
        let task = cx.update(|cx| {
            edits.update(cx, |edits, cx| {
                edits
                    .stage(
                        "session".into(),
                        "/remote/file".into(),
                        "host".into(),
                        false,
                        cx,
                    )
                    .1
            })
        });
        let result = Arc::new(Mutex::new(None));
        let task_result = result.clone();
        cx.update(|cx| {
            cx.spawn(async move |_| {
                *task_result.lock().expect("command result") = Some(task.await);
            })
            .detach();
        });

        let started = Instant::now();
        let ack = loop {
            cx.run_until_parked();
            if let Some(ack) = observed.lock().expect("event ack").take() {
                break ack;
            }
            assert!(
                started.elapsed() < Duration::from_secs(10),
                "stage did not emit"
            );
            std::thread::sleep(Duration::from_millis(10));
        };
        assert!(result.lock().expect("command result").is_none());

        complete_remote_edit_open(&ack);
        let started = Instant::now();
        loop {
            cx.run_until_parked();
            if let Some(result) = result.lock().expect("command result").take() {
                assert_eq!(result, Ok(()));
                break;
            }
            assert!(
                started.elapsed() < Duration::from_secs(10),
                "command did not finish"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}
