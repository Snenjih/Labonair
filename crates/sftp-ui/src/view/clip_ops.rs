// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Executes copy / cut / paste / duplicate / select-all against the panes.

use super::clipboard::{plan_duplicate, plan_paste, ClipMode, FileClip, PasteStep};
use super::paths::parent_path;
use super::*;
use labonair_ssh::SshSessionId;

impl SftpView {
    /// Selected paths of `side`, in listing order.
    pub(crate) fn selection_paths(&mut self, side: Side) -> Vec<String> {
        let pane = self.pane(side);
        pane.visible()
            .into_iter()
            .filter(|e| pane.selected.contains(&e.path))
            .map(|e| e.path.clone())
            .collect()
    }

    fn listed_names(&mut self, side: Side) -> Vec<String> {
        self.pane(side)
            .entries
            .iter()
            .map(|e| e.name.clone())
            .collect()
    }

    pub(crate) fn select_all(&mut self, side: Side, cx: &mut Context<Self>) {
        let pane = self.pane(side);
        let all: Vec<String> = pane.visible().iter().map(|e| e.path.clone()).collect();
        pane.up_focused = false;
        pane.anchor = all.first().cloned();
        pane.selected = all.into_iter().collect();
        cx.notify();
    }

    pub(crate) fn clip_selection(&mut self, side: Side, mode: ClipMode, cx: &mut Context<Self>) {
        self.menu = None;
        let paths = self.selection_paths(side);
        if paths.is_empty() {
            return;
        }
        if mode == ClipMode::Copy {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(paths.join("\n")));
        }
        self.clip = Some(FileClip { side, mode, paths });
        cx.notify();
    }

    pub(crate) fn paste(&mut self, side: Side, cx: &mut Context<Self>) {
        self.menu = None;
        let Some(clip) = self.clip.clone() else {
            return;
        };
        let dir = self.pane(side).path.clone();
        let existing = self.listed_names(side);
        match plan_paste(&clip, side, &dir, &existing) {
            Ok(steps) => {
                if clip.mode == ClipMode::Cut {
                    self.clip = None;
                }
                self.run_paste_steps(side, steps, cx);
            }
            Err(message) => self.notify_operation_error(
                "Paste failed",
                message,
                format!("sftp:paste:{side:?}"),
                cx,
            ),
        }
        cx.notify();
    }

    pub(crate) fn duplicate_selection(&mut self, side: Side, cx: &mut Context<Self>) {
        self.menu = None;
        let paths = self.selection_paths(side);
        if paths.is_empty() {
            return;
        }
        let dir = parent_path(&paths[0]);
        let existing = self.listed_names(side);
        let steps = plan_duplicate(&paths, &dir, &existing);
        self.run_paste_steps(side, steps, cx);
    }

    fn run_paste_steps(&mut self, side: Side, steps: Vec<PasteStep>, cx: &mut Context<Self>) {
        let mut transfers = Vec::new();
        let mut same_side = Vec::new();
        for step in steps {
            match step {
                PasteStep::Transfer { from } => transfers.push(from),
                other => same_side.push(other),
            }
        }
        if !transfers.is_empty() {
            let from = match side {
                Side::Local => Side::Remote,
                Side::Remote => Side::Local,
            };
            let dest = self.pane(side).path.clone();
            self.enqueue(from, transfers, dest, cx);
        }
        if same_side.is_empty() {
            return;
        }
        match side {
            Side::Local => {
                cx.spawn(async move |this, cx| {
                    let result = cx
                        .background_executor()
                        .spawn(async move {
                            for step in same_side {
                                match step {
                                    PasteStep::Copy { from, to } => {
                                        mutate::copy_to_sync(&from, &to)?
                                    }
                                    PasteStep::Move { from, to } => {
                                        mutate::rename_sync(&from, &to)?
                                    }
                                    PasteStep::Transfer { .. } => {}
                                }
                            }
                            Ok::<(), String>(())
                        })
                        .await;
                    let _ = this.update(cx, |this, cx| {
                        if let Err(e) = result {
                            this.notify_operation_error(
                                "Local file operation failed",
                                e,
                                format!("sftp:local-operation:{}", this.local.path),
                                cx,
                            );
                        }
                        this.load_local(cx);
                    });
                })
                .detach();
            }
            Side::Remote => {
                let Some(handle) = self.sftp_handle.clone() else {
                    self.notify_operation_error(
                        "Remote file operation failed",
                        "The SFTP session is not connected.".to_string(),
                        "sftp:remote-operation:disconnected",
                        cx,
                    );
                    return;
                };
                let browser = self.sftp_browser.clone();
                let ssh_remote = self.ssh_remote.clone();
                let sid = self.session_id.clone();
                let jh = self.tokio.spawn(async move {
                    for step in same_side {
                        match step {
                            PasteStep::Copy { from, to } => ssh_remote
                                .copy(SshSessionId::new(sid.clone()), from, to)
                                .await
                                .map_err(|e| e.to_string())?,
                            PasteStep::Move { from, to } => browser
                                .rename(handle.clone(), from, to)
                                .await
                                .map_err(|e| e.to_string())?,
                            PasteStep::Transfer { .. } => {}
                        }
                    }
                    Ok::<(), String>(())
                });
                self.after_remote_op(jh, side, cx);
            }
        }
    }
}
