// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Transfers started by dropping rows or OS files onto a pane, and the brief
//! landing highlight on the destination rows.

use super::*;

const LANDING_FLASH: std::time::Duration = std::time::Duration::from_millis(900);

impl SftpView {
    /// Queue upload/download of `src_paths` (which live on the `from` side)
    /// into `dest_dir` on the opposite pane. Folders transfer recursively
    /// (handled by the backend worker).
    pub(super) fn enqueue(
        &mut self,
        from: Side,
        src_paths: Vec<String>,
        dest_dir: String,
        cx: &mut Context<Self>,
    ) {
        self.menu = None;
        let command = match from {
            Side::Local => command_provider::UPLOAD,
            Side::Remote => command_provider::DOWNLOAD,
        };
        let target_side = match from {
            Side::Local => Side::Remote,
            Side::Remote => Side::Local,
        };
        let mut landed = Vec::new();
        for src in src_paths {
            let name = src
                .rsplit(['/', '\\'])
                .next()
                .filter(|s| !s.is_empty())
                .unwrap_or("file")
                .to_string();
            let dest_path = join_path(&dest_dir, &name);
            landed.push(dest_path.clone());
            self.dispatch_sftp_command(command, json!({ "src": src, "dest": dest_path }), cx);
        }
        self.flash_paths(target_side, landed, cx);
        cx.notify();
    }

    /// Files dropped from the OS onto `side`: a local pane copies them into
    /// `dest_dir`, the remote pane uploads them there.
    pub(super) fn drop_external(
        &mut self,
        side: Side,
        sources: Vec<std::path::PathBuf>,
        dest_dir: String,
        cx: &mut Context<Self>,
    ) {
        self.set_active_pane(side, cx);
        if sources.is_empty() {
            return;
        }
        let paths: Vec<String> = sources
            .iter()
            .map(|p| p.to_string_lossy().to_string())
            .collect();
        match side {
            Side::Remote => self.enqueue(Side::Local, paths, dest_dir, cx),
            Side::Local => {
                let dir = dest_dir.clone();
                cx.spawn(async move |this, cx| {
                    let result = cx
                        .background_executor()
                        .spawn(async move { mutate::copy_into_sync(&paths, &dir) })
                        .await;
                    this.update(cx, |this, cx| match result {
                        Ok(landed) => {
                            this.flash_paths(Side::Local, landed, cx);
                            this.reload(Side::Local, cx);
                        }
                        Err(e) => this.notify_operation_error(
                            "Copy failed",
                            e,
                            format!("sftp:local-drop:{dest_dir}"),
                            cx,
                        ),
                    })
                    .ok();
                })
                .detach();
            }
        }
    }

    /// Highlights `paths` in `side` for a moment.
    fn flash_paths(&mut self, side: Side, paths: Vec<String>, cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        self.pane(side).flashing.extend(paths.iter().cloned());
        cx.spawn(async move |this, cx| {
            Timer::after(LANDING_FLASH).await;
            this.update(cx, |this, cx| {
                let pane = this.pane(side);
                for path in &paths {
                    pane.flashing.remove(path);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}
