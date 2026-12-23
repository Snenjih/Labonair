// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Transfers started by dropping rows or OS files onto a pane, and the brief
//! landing highlight on the destination rows.

use super::entries::Entry;
use super::file_drag::drag_sources;
use super::paths::join_path;
use super::*;

const LANDING_FLASH: std::time::Duration = std::time::Duration::from_millis(900);

/// What an OS drop onto a local pane does with each dropped path.
#[derive(Debug, Default, PartialEq, Eq)]
struct LocalCopyPlan {
    copy: Vec<String>,
    into_itself: Vec<String>,
}

/// Splits `sources` for a copy into `dest_dir`: items already living there are
/// skipped (dropping a file on its own folder changes nothing) and folders that
/// would be copied into themselves are refused.
fn plan_local_copy(sources: &[String], dest_dir: &str) -> LocalCopyPlan {
    let dest = std::path::Path::new(dest_dir);
    let mut plan = LocalCopyPlan::default();
    for source in sources {
        let path = std::path::Path::new(source);
        if path.parent() == Some(dest) {
            continue;
        }
        if dest.starts_with(path) {
            plan.into_itself.push(source.clone());
        } else {
            plan.copy.push(source.clone());
        }
    }
    plan
}

/// The rows of `entries` a pane-to-pane drop transfers: real rows that are
/// still listed, in drag order.
fn rows_to_transfer(paths: &[String], entries: &[Entry]) -> Vec<String> {
    drag_sources(paths, entries)
        .into_iter()
        .map(|source| source.path)
        .collect()
}

impl SftpView {
    /// Rows dragged from `from` and dropped on `target`'s pane or one of its
    /// folders. Dropping on the pane the rows came from does nothing.
    pub(super) fn drop_rows(
        &mut self,
        target: Side,
        from: Side,
        paths: Vec<String>,
        dest_dir: String,
        cx: &mut Context<Self>,
    ) {
        if from == target {
            return;
        }
        let entries = match from {
            Side::Local => &self.local.entries,
            Side::Remote => &self.remote.entries,
        };
        let rows = rows_to_transfer(&paths, entries);
        if rows.is_empty() {
            self.notify_operation_error(
                "Nothing to transfer",
                "The dragged items are no longer listed.".to_string(),
                "sftp-drop-vanished",
                cx,
            );
            return;
        }
        self.enqueue(from, rows, dest_dir, cx);
    }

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
        if self.transfer_context().is_none() {
            self.notify_operation_error(
                "Transfer unavailable",
                "The SFTP session is not connected.".to_string(),
                "sftp-transfer-unavailable",
                cx,
            );
            return;
        }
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
        let paths: Vec<String> = sources
            .iter()
            .map(|p| p.to_string_lossy().to_string())
            .collect();
        if paths.is_empty() {
            return;
        }
        match side {
            Side::Remote => self.enqueue(Side::Local, paths, dest_dir, cx),
            Side::Local => {
                let plan = plan_local_copy(&paths, &dest_dir);
                if !plan.into_itself.is_empty() {
                    self.notify_operation_error(
                        "Cannot copy a folder into itself",
                        plan.into_itself.join("\n"),
                        format!("sftp:local-drop-self:{dest_dir}"),
                        cx,
                    );
                }
                let paths = plan.copy;
                if paths.is_empty() {
                    return;
                }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn s(items: &[&str]) -> Vec<String> {
        items.iter().map(|i| (*i).to_owned()).collect()
    }

    fn entry(path: &str, is_parent_link: bool) -> Entry {
        Entry {
            name: path.rsplit('/').next().unwrap_or_default().to_string(),
            path: path.to_string(),
            size: 0,
            modified_at: 0,
            created_at: 0,
            is_dir: false,
            is_symlink: false,
            symlink_target: None,
            permissions: String::new(),
            is_parent_link,
        }
    }

    #[test]
    fn folder_dropped_into_itself_or_a_descendant_is_refused() {
        let plan = plan_local_copy(&s(&["/a/b", "/x/y"]), "/a/b/c");
        assert_eq!(plan.into_itself, s(&["/a/b"]));
        assert_eq!(plan.copy, s(&["/x/y"]));
        assert_eq!(
            plan_local_copy(&s(&["/a/b"]), "/a/b").into_itself,
            s(&["/a/b"])
        );
    }

    #[test]
    fn sibling_prefix_is_not_a_descendant() {
        let plan = plan_local_copy(&s(&["/a/b"]), "/a/bc");
        assert_eq!(plan.copy, s(&["/a/b"]));
        assert!(plan.into_itself.is_empty());
    }

    #[test]
    fn items_already_in_the_destination_are_skipped() {
        assert_eq!(
            plan_local_copy(&s(&["/a/f.txt"]), "/a"),
            LocalCopyPlan::default()
        );
    }

    #[test]
    fn vanished_and_parent_rows_are_not_transferred() {
        let entries = vec![entry("/srv", true), entry("/srv/a", false)];
        assert_eq!(
            rows_to_transfer(&s(&["/srv", "/srv/a", "/srv/gone"]), &entries),
            s(&["/srv/a"])
        );
    }
}
