// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Navigation, git mutations and restore/stage routing of the project diff.

use super::*;

impl ProjectDiffView {
    pub(super) fn go_to_hunk(&mut self, forward: bool, cx: &mut Context<Self>) {
        if let Some(id) = self.doc.step_hunk(self.cursor, forward) {
            self.cursor = Some(id);
            self.confirm_restore = None;
            self.reveal_hunk(id);
            self.emit_cursor_file(cx);
            cx.notify();
        }
    }

    /// Run one git mutation, then reload so stage tags and counts refresh.
    pub(super) fn run_git(
        &mut self,
        failure: &'static str,
        cx: &mut Context<Self>,
        op: impl FnOnce(Arc<dyn GitService>, String, Option<String>) -> labonair_git::GitFuture<()>
            + Send
            + 'static,
    ) {
        if self.busy {
            return;
        }
        let Some(root) = self.repo_root.clone() else {
            return;
        };
        self.busy = true;
        cx.notify();
        let fut = op(self.git.clone(), root, self.session_id.clone());
        let jh = self.tokio.spawn(fut);
        cx.spawn(async move |this, cx| {
            let res = jh.await.unwrap_or_else(|e| Err(e.to_string()));
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                notify_err(failure, res, cx);
                this.reload(cx);
            });
        })
        .detach();
    }

    pub(super) fn apply_hunk(&mut self, id: HunkId, cx: &mut Context<Self>) {
        let Some(op) = self.doc.hunk_operation(id) else {
            return;
        };
        match op {
            HunkOperation::WholeFile { path, stage } => {
                let unstage = stage == HunkStage::Staged;
                self.run_git(stage_failure(unstage), cx, move |git, root, session| {
                    if unstage {
                        git.unstage_file(root, path, session)
                    } else {
                        git.stage_file(root, path, session)
                    }
                });
            }
            HunkOperation::Patch { path, patch, stage } => {
                let unstage = stage == HunkStage::Staged;
                self.run_git(stage_failure(unstage), cx, move |git, root, session| {
                    if unstage {
                        git.unstage_hunk(root, path, patch, session)
                    } else {
                        git.stage_hunk(root, path, patch, session)
                    }
                });
            }
        }
    }

    /// Stage / unstage the cursor hunk and move on to the next one
    /// (`StageAndNext` / `UnstageAndNext`).
    pub(super) fn apply_cursor_and_next(&mut self, want: HunkStage, cx: &mut Context<Self>) {
        let Some(id) = self.cursor else {
            return;
        };
        if self.doc.hunk(id).map(|h| h.stage) != Some(want) {
            return;
        }
        let next = self.doc.step_hunk(Some(id), true);
        self.apply_hunk(id, cx);
        if let Some(next) = next {
            self.cursor = Some(next);
            self.reveal_hunk(next);
        }
    }

    /// Restore (discard) one hunk immediately; the last restored hunk can be
    /// brought back with [`Self::undo_restore`]. A whole-file restore (new /
    /// deleted file) cannot be undone, so the first click only arms it.
    pub(super) fn restore_hunk(&mut self, id: HunkId, cx: &mut Context<Self>) {
        match self.doc.hunk_operation(id) {
            Some(HunkOperation::Patch { path, patch, stage }) => {
                self.confirm_restore = None;
                let staged = stage == HunkStage::Staged;
                self.last_restore = Some(LastRestore {
                    path: path.clone(),
                    patch: patch.clone(),
                    staged,
                });
                self.run_git("Restore hunk failed", cx, move |git, root, session| {
                    git.discard_hunk(root, path, patch, staged, session)
                });
            }
            Some(HunkOperation::WholeFile { path, .. }) => {
                if self.confirm_restore != Some(id) {
                    self.cursor = Some(id);
                    self.confirm_restore = Some(id);
                    cx.notify();
                    return;
                }
                self.confirm_restore = None;
                self.run_git("Restore failed", cx, move |git, root, session| {
                    git.discard_file(root, path, session)
                });
            }
            None => {}
        }
    }

    /// Bring back the hunk the last restore discarded.
    pub(super) fn undo_restore(&mut self, cx: &mut Context<Self>) {
        let Some(LastRestore {
            path,
            patch,
            staged,
        }) = self.last_restore.take()
        else {
            return;
        };
        self.run_git("Undo restore failed", cx, move |git, root, session| {
            git.restore_hunk_undo(root, path.clone(), patch, staged, session)
        });
    }

    /// Rewrite a conflicted (local) file with one conflict block resolved,
    /// then reload. Staging the file stays the user's decision.
    pub(super) fn resolve_conflict(
        &mut self,
        file: usize,
        block: usize,
        resolution: Resolution,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = self.doc.files.get(file).map(|f| f.path.clone()) else {
            return;
        };
        self.run_git(
            "Resolve conflict failed",
            cx,
            move |_git, root, _session| {
                Box::pin(async move {
                    let full = std::path::Path::new(&root).join(&path);
                    let text = tokio::fs::read_to_string(&full)
                        .await
                        .map_err(|e| e.to_string())?;
                    let resolved = labonair_editor::conflict::resolve(&text, block, resolution)
                        .ok_or_else(|| {
                            "The conflict changed on disk; reload and retry.".to_string()
                        })?;
                    tokio::fs::write(&full, resolved)
                        .await
                        .map_err(|e| e.to_string())
                })
            },
        );
    }

    pub(super) fn stage_file(&mut self, path: String, stage: bool, cx: &mut Context<Self>) {
        self.run_git(stage_failure(!stage), cx, move |git, root, session| {
            if stage {
                git.stage_file(root, path, session)
            } else {
                git.unstage_file(root, path, session)
            }
        });
    }

    pub(super) fn stage_all(&mut self, stage: bool, cx: &mut Context<Self>) {
        self.run_git(
            if stage {
                "Stage all failed"
            } else {
                "Unstage all failed"
            },
            cx,
            move |git, root, session| {
                if stage {
                    git.stage_all(root, session)
                } else {
                    git.unstage_all(root, session)
                }
            },
        );
    }
}
