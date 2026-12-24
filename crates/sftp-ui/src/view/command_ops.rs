// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

use std::future::Future;

use super::connection::Conn;
use super::entries::{sort_entries, Entry};
use super::paths::{join_path, parent_path, sanitize_entry_name};
use super::*;

impl SftpView {
    pub(crate) fn transfer_context(&self) -> Option<(String, TransferHandle)> {
        (matches!(self.conn, Conn::Ready) && self.sftp_handle.is_some())
            .then(|| (self.session_id.clone(), self.transfers.clone()))
    }

    pub(crate) fn ensure_side_available(
        &self,
        side: Side,
    ) -> Result<(), labonair_commands_core::CommandError> {
        if side == Side::Remote && self.transfer_context().is_none() {
            return Err(labonair_commands_core::CommandError::unavailable(
                "the SFTP session is not connected",
            ));
        }
        Ok(())
    }

    pub(crate) fn request_delete_confirmation(
        &mut self,
        side: Side,
        paths: Vec<String>,
        reply: DecisionSender,
        cx: &mut Context<Self>,
    ) {
        self.menu = None;
        self.set_active_pane(side, cx);
        self.confirm_delete = Some(PendingDelete { paths, reply });
        cx.notify();
    }

    pub(crate) fn answer_delete_confirmation(
        &mut self,
        decision: Decision,
        cx: &mut Context<Self>,
    ) {
        if let Some(pending) = self.confirm_delete.take() {
            pending.reply.send(decision);
            cx.notify();
        }
    }

    pub(crate) fn command_delete_now(
        &mut self,
        side: Side,
        paths: Vec<String>,
        cx: &mut Context<Self>,
    ) -> gpui::Task<Result<(), labonair_commands_core::CommandError>> {
        if let Err(error) = self.ensure_side_available(side) {
            return gpui::Task::ready(Err(error));
        }
        self.menu = None;
        match side {
            Side::Remote => {
                let Some(handle) = self.sftp_handle.clone() else {
                    return gpui::Task::ready(Err(
                        labonair_commands_core::CommandError::unavailable(
                            "the SFTP session is not connected",
                        ),
                    ));
                };
                let browser = self.sftp_browser.clone();
                self.finish_command_operation(
                    async move {
                        browser
                            .delete(handle, paths)
                            .await
                            .map_err(|error| error.to_string())
                    },
                    side,
                    cx,
                )
            }
            Side::Local => {
                let executor = cx.background_executor().clone();
                self.finish_command_operation(
                    async move {
                        executor
                            .spawn(async move {
                                for path in paths {
                                    mutate::delete_sync(&path)?;
                                }
                                Ok::<(), String>(())
                            })
                            .await
                    },
                    side,
                    cx,
                )
            }
        }
    }

    pub(crate) fn command_rename(
        &mut self,
        path: String,
        raw_name: String,
        cx: &mut Context<Self>,
    ) -> gpui::Task<Result<(), labonair_commands_core::CommandError>> {
        let Some(name) = sanitize_entry_name(&raw_name) else {
            return gpui::Task::ready(Err(labonair_commands_core::CommandError::bad_args(
                "`name` must not be empty, '.', '..', or contain path separators",
            )));
        };
        let side = self.active_pane;
        if let Err(error) = self.ensure_side_available(side) {
            return gpui::Task::ready(Err(error));
        }
        if !is_absolute_for_side(&path, side) {
            return gpui::Task::ready(Err(labonair_commands_core::CommandError::bad_args(
                "`path` must be absolute for the active SFTP side",
            )));
        }
        let destination = join_path(&parent_path(&path), &name);
        if side == Side::Remote {
            let Some(handle) = self.sftp_handle.clone() else {
                return gpui::Task::ready(Err(labonair_commands_core::CommandError::unavailable(
                    "the SFTP session is not connected",
                )));
            };
            let browser = self.sftp_browser.clone();
            self.finish_command_operation(
                async move {
                    browser
                        .rename(handle, path, destination)
                        .await
                        .map_err(|error| error.to_string())
                },
                side,
                cx,
            )
        } else {
            let executor = cx.background_executor().clone();
            self.finish_command_operation(
                async move {
                    executor
                        .spawn(async move { mutate::rename_sync(&path, &destination) })
                        .await
                },
                side,
                cx,
            )
        }
    }

    pub(crate) fn command_mkdir(
        &mut self,
        path: String,
        cx: &mut Context<Self>,
    ) -> gpui::Task<Result<(), labonair_commands_core::CommandError>> {
        let side = self.active_pane;
        if let Err(error) = self.ensure_side_available(side) {
            return gpui::Task::ready(Err(error));
        }
        if !is_absolute_for_side(&path, side) {
            return gpui::Task::ready(Err(labonair_commands_core::CommandError::bad_args(
                "`path` must be absolute for the active SFTP side",
            )));
        }
        if side == Side::Remote {
            let Some(handle) = self.sftp_handle.clone() else {
                return gpui::Task::ready(Err(labonair_commands_core::CommandError::unavailable(
                    "the SFTP session is not connected",
                )));
            };
            let browser = self.sftp_browser.clone();
            self.finish_command_operation(
                async move {
                    browser
                        .mkdir(handle, path, false)
                        .await
                        .map_err(|error| error.to_string())
                },
                side,
                cx,
            )
        } else {
            let executor = cx.background_executor().clone();
            self.finish_command_operation(
                async move {
                    executor
                        .spawn(async move { mutate::create_dir_sync(&path) })
                        .await
                },
                side,
                cx,
            )
        }
    }

    fn finish_command_operation(
        &self,
        operation: impl Future<Output = Result<(), String>> + Send + 'static,
        side: Side,
        cx: &mut Context<Self>,
    ) -> gpui::Task<Result<(), labonair_commands_core::CommandError>> {
        cx.spawn(async move |this, cx| {
            let result = operation.await.map_err(command_operation_error);
            let _ = this.update(cx, |this, cx| this.reload(side, cx));
            result
        })
    }

    pub(crate) fn command_refresh(
        &mut self,
        cx: &mut Context<Self>,
    ) -> gpui::Task<Result<(), labonair_commands_core::CommandError>> {
        match self.active_pane {
            Side::Local => self.command_refresh_local(cx),
            Side::Remote => self.command_refresh_remote(cx),
        }
    }

    fn command_refresh_local(
        &mut self,
        cx: &mut Context<Self>,
    ) -> gpui::Task<Result<(), labonair_commands_core::CommandError>> {
        let generation = self.local.generation + 1;
        self.local.generation = generation;
        self.local.loading = true;
        let path = self.local.path.clone();
        let listing_path = path.clone();
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let result = executor
                .spawn(async move { tree::list_dir_entries_sync(&listing_path, true) })
                .await
                .map(|list| {
                    let mut entries: Vec<Entry> = list
                        .into_iter()
                        .map(|entry| Entry {
                            name: entry.name.clone(),
                            path: join_path(&path, &entry.name),
                            size: entry.size,
                            modified_at: (entry.mtime / 1000) as i64,
                            created_at: (entry.created / 1000) as i64,
                            is_dir: matches!(entry.kind, tree::EntryKind::Dir),
                            is_symlink: matches!(entry.kind, tree::EntryKind::Symlink),
                            symlink_target: None,
                            permissions: String::new(),
                            is_parent_link: false,
                        })
                        .collect();
                    sort_entries(&mut entries);
                    entries
                })
                .map_err(command_operation_error);
            let applied = this
                .update(cx, |this, cx| {
                    if this.local.generation != generation {
                        return Err(labonair_commands_core::CommandError::cancelled());
                    }
                    this.local.loading = false;
                    match &result {
                        Ok(entries) => this.local.entries = entries.clone(),
                        Err(_) => this.local.entries.clear(),
                    }
                    cx.notify();
                    Ok(())
                })
                .map_err(|_| {
                    labonair_commands_core::CommandError::unavailable(
                        "the SFTP view is no longer available",
                    )
                })?;
            applied?;
            result.map(|_| ())
        })
    }

    fn command_refresh_remote(
        &mut self,
        cx: &mut Context<Self>,
    ) -> gpui::Task<Result<(), labonair_commands_core::CommandError>> {
        if let Err(error) = self.ensure_side_available(Side::Remote) {
            return gpui::Task::ready(Err(error));
        }
        let Some(handle) = self.sftp_handle.clone() else {
            return gpui::Task::ready(Err(labonair_commands_core::CommandError::unavailable(
                "the SFTP session is not connected",
            )));
        };
        self.remote.generation += 1;
        let generation = self.remote.generation;
        self.remote.loading = true;
        let path = self.remote.path.clone();
        let browser = self.sftp_browser.clone();
        let activity = try_activity_center(cx).map(|center| {
            let draft = ActivityDraft::new(
                ActivityKind::FileJob,
                "sftp",
                format!("Loading {path}\u{2026}"),
            )
            .show_after(std::time::Duration::from_millis(300));
            let id = center.update(cx, |center, cx| center.begin(draft, cx));
            (center, id)
        });
        cx.spawn(async move |this, cx| {
            let result = browser
                .read_dir(handle, path)
                .await
                .map(|list| {
                    let mut entries: Vec<Entry> =
                        list.into_iter().map(Entry::from_remote).collect();
                    sort_entries(&mut entries);
                    entries
                })
                .map_err(|error| command_operation_error(error.to_string()));
            if let Some((center, id)) = activity {
                center.update(cx, |center, cx| center.finish(id, cx)).ok();
            }
            let applied = this
                .update(cx, |this, cx| {
                    if this.remote.generation != generation {
                        return Err(labonair_commands_core::CommandError::cancelled());
                    }
                    this.remote.loading = false;
                    match &result {
                        Ok(entries) => this.remote.entries = entries.clone(),
                        Err(_) => this.remote.entries.clear(),
                    }
                    cx.notify();
                    Ok(())
                })
                .map_err(|_| {
                    labonair_commands_core::CommandError::unavailable(
                        "the SFTP view is no longer available",
                    )
                })?;
            applied?;
            result.map(|_| ())
        })
    }
}

fn is_absolute_for_side(path: &str, side: Side) -> bool {
    match side {
        Side::Local => std::path::Path::new(path).is_absolute(),
        Side::Remote => path.starts_with('/'),
    }
}

fn command_operation_error(message: String) -> labonair_commands_core::CommandError {
    let lower = message.to_ascii_lowercase();
    if lower.contains("not found") || lower.contains("no such file") {
        labonair_commands_core::CommandError::no_target(message)
    } else if lower.contains("permission denied") || lower.contains("access denied") {
        labonair_commands_core::CommandError::denied(message)
    } else {
        labonair_commands_core::CommandError::failed(message)
    }
}
