// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Git gutter, blame and hunk actions as projected into the editor.

use super::*;

/// Revision-bound Git projection. Repository state and actions remain in
/// the Git capability.
pub(super) struct GitState {
    /// Revision-bound Git projection. Repository state and actions remain in
    /// the Git/Project-Diff capability; this view only renders it.
    pub(super) gutter: GitGutterSnapshot,
    pub(super) provider: Option<Arc<dyn GitDecorationProvider>>,
    pub(super) action_sink: Option<Arc<dyn HunkActionSink>>,
    pub(super) session_id: Option<String>,
    pub(super) refresh_generation: u64,
    pub(super) blame: Option<GitBlameSnapshot>,
    pub(super) blame_request: Option<(String, usize, Revision)>,
    pub(super) blame_generation: u64,
    pub(super) blame_task: Option<Task<()>>,
    pub(super) blame_enabled_override: Option<bool>,
    pub(super) context_menu: Option<(Point<Pixels>, String, Revision)>,
    pub(super) discard_confirmation: Option<GitDiscardPreview>,
}

pub(super) fn git_blame_status_label(blame: &GitBlameSnapshot) -> String {
    let compact_summary = blame
        .summary
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let was_truncated = compact_summary.chars().count() > 56;
    let summary = compact_summary.chars().take(56).collect::<String>();
    if was_truncated {
        format!("{} · {summary}…", blame.author)
    } else {
        format!("{} · {summary}", blame.author)
    }
}

/// Apply the editor's Git display policy to the existing inline-diff
/// projection. This policy only controls word-level decorations; line-level
/// gutter markers and Git hunk actions use their existing independent paths.
pub(super) fn git_inline_decorations_for_view(
    prefs: &EditorSettings,
    git: &GitGutterSnapshot,
    buffer: &labonair_editor::BufferSnapshot,
    display: &labonair_editor::DisplaySnapshot,
) -> Vec<labonair_editor::git::DisplayGitInlineDecoration> {
    if !prefs.git_gutter() || !prefs.git_word_diff() {
        return Vec::new();
    }
    git.display_inline_decorations(buffer, display)
}

impl EditorView {
    /// Inject the workspace-owned Git contracts. The editor keeps only the
    /// provider and action sink; repository state and mutations remain outside
    /// this view.
    pub fn set_git_bridge(
        &mut self,
        provider: Arc<dyn GitDecorationProvider>,
        action_sink: Arc<dyn HunkActionSink>,
    ) {
        self.git.provider = Some(provider);
        self.git.action_sink = Some(action_sink);
        self.invalidate_git_requests();
        self.git.gutter = GitGutterSnapshot::unavailable(
            self.current_git_path().unwrap_or_default(),
            self.editor_revision(),
        );
    }

    /// The revision used when requesting a Git gutter refresh.
    pub fn editor_revision(&self) -> Revision {
        self.doc.snapshot().revision()
    }

    pub(super) fn current_git_path(&self) -> Option<String> {
        self.doc
            .path
            .as_ref()
            .map(|path| path.to_string_lossy().into_owned())
    }

    pub(super) fn invalidate_git_requests(&mut self) {
        self.git.refresh_generation = self.git.refresh_generation.wrapping_add(1);
        self.git.blame_generation = self.git.blame_generation.wrapping_add(1);
        self.git.blame_task = None;
        self.git.blame_request = None;
        self.git.blame = None;
        self.git.context_menu = None;
        self.git.discard_confirmation = None;
    }

    pub(super) fn git_request_is_current(
        &self,
        path: &str,
        revision: Revision,
        session_id: &Option<String>,
        generation: u64,
    ) -> bool {
        self.git.refresh_generation == generation
            && self.editor_revision() == revision
            && self.current_git_path().as_deref() == Some(path)
            && self.git.session_id.as_ref() == session_id.as_ref()
    }

    pub(super) fn git_snapshot_is_current(&self, snapshot: &GitGutterSnapshot) -> bool {
        snapshot.is_current(self.editor_revision())
            && self.current_git_path().as_deref() == Some(snapshot.path.as_str())
    }

    pub(super) fn schedule_git_blame(&mut self, cx: &mut Context<Self>) {
        if !self.git_blame_enabled() {
            self.git.blame = None;
            self.git.blame_request = None;
            return;
        }
        let Some(provider) = self.git.provider.clone() else {
            self.git.blame = None;
            self.git.blame_request = None;
            return;
        };
        let Some(path) = self.current_git_path() else {
            self.git.blame = None;
            self.git.blame_request = None;
            return;
        };
        let line = self.doc.cursor.line;
        let revision = self.editor_revision();
        let key = (path.clone(), line, revision);
        if self.git.blame_request.as_ref() == Some(&key) {
            return;
        }

        self.git.blame_generation = self.git.blame_generation.wrapping_add(1);
        let generation = self.git.blame_generation;
        self.git.blame_request = Some(key);
        self.git.blame = None;
        let session_id = self.git.session_id.clone();
        let request = GitBlameRequest {
            path: path.clone(),
            line,
            revision,
            session_id: session_id.clone(),
        };
        let blame = provider.blame(request);
        self.git.blame_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(450))
                .await;
            let result = blame.await;
            let _ = this.update(cx, |this, cx| {
                if this.git.blame_generation != generation
                    || this.editor_revision() != revision
                    || this.doc.cursor.line != line
                    || this.current_git_path().as_deref() != Some(path.as_str())
                    || this.git.session_id != session_id
                {
                    return;
                }
                this.git.blame_task = None;
                this.git.blame = result.ok().filter(|snapshot| {
                    snapshot.path == path && snapshot.line == line && snapshot.revision == revision
                });
                cx.notify();
            });
        }));
    }

    /// Request the current Git projection without doing Git work on the GPUI
    /// foreground thread. Every request carries the document path, revision,
    /// session and view generation so late results are discarded completely.
    pub(super) fn refresh_git(&mut self, cx: &mut Context<Self>) {
        self.invalidate_git_requests();
        self.schedule_git_blame(cx);
        let generation = self.git.refresh_generation;
        let revision = self.editor_revision();
        let session_id = self.git.session_id.clone();
        let path = self.current_git_path();

        let Some(path) = path else {
            self.git.gutter = GitGutterSnapshot::unavailable("", revision);
            cx.notify();
            return;
        };
        let Some(provider) = self.git.provider.clone() else {
            self.git.gutter = GitGutterSnapshot::unavailable(path, revision);
            cx.notify();
            return;
        };

        self.git.gutter = GitGutterSnapshot::loading(path.clone(), revision);
        cx.notify();
        let request = GitDecorationRequest {
            path: path.clone(),
            revision,
            session_id: session_id.clone(),
        };
        let refresh = provider.refresh(request);
        cx.spawn(async move |this, cx| {
            let result = refresh.await;
            let _ = this.update(cx, |this, cx| {
                if !this.git_request_is_current(&path, revision, &session_id, generation) {
                    return;
                }
                match result {
                    Ok(snapshot) if snapshot.path == path && snapshot.revision == revision => {
                        this.git.gutter = snapshot;
                        cx.notify();
                    }
                    Ok(_) => {}
                    Err(error) => {
                        this.git.gutter =
                            GitGutterSnapshot::error(path.clone(), revision, error.to_string());
                        notify(cx, "Git gutter refresh failed", &error.to_string());
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    pub fn git_gutter_snapshot(&self) -> &GitGutterSnapshot {
        &self.git.gutter
    }

    pub fn git_next_change(&self, forward: bool) -> Option<Position> {
        if !self.git_snapshot_is_current(&self.git.gutter) {
            return None;
        }
        self.git
            .gutter
            .next_change_line(self.doc.cursor.line, forward, self.editor_revision())
            .map(|line| Position::new(line, 0))
    }

    pub fn git_hunk_action(
        &self,
        hunk_id: &str,
        kind: GitHunkActionKind,
    ) -> Result<GitHunkAction, GitGutterError> {
        if !self.git_snapshot_is_current(&self.git.gutter) {
            return Err(GitGutterError::Provider(
                "Git snapshot belongs to another editor document".to_string(),
            ));
        }
        self.git
            .gutter
            .action(hunk_id, self.editor_revision(), kind)
    }

    /// Execute the Editor-owned Git navigation commands. Repository state and
    /// Project Diff remain behind the injected Workspace bridge.
    pub(crate) fn execute_git_command(
        &mut self,
        command: GitEditorCommand,
        cx: &mut Context<Self>,
    ) {
        match command {
            GitEditorCommand::NextChange => self.navigate_git_change(true, cx),
            GitEditorCommand::PreviousChange => self.navigate_git_change(false, cx),
            GitEditorCommand::OpenProjectDiff => {
                let Some(hunk_id) = self.git.gutter.hunks.first().map(|hunk| hunk.id.clone())
                else {
                    notify_info(
                        cx,
                        "Project Diff",
                        "No Git change is available for this file.",
                    );
                    return;
                };
                self.submit_git_hunk_action(hunk_id, GitHunkActionKind::OpenProjectDiff, cx);
            }
        }
    }

    pub(super) fn navigate_git_change(&mut self, forward: bool, cx: &mut Context<Self>) {
        let Some(position) = self.git_next_change(forward) else {
            notify_info(
                cx,
                "Git changes",
                "No Git change is available for this file.",
            );
            return;
        };
        self.doc.set_caret(position, false);
        self.ensure_cursor_visible(cx);
        cx.emit(EditorEvent::Changed);
        cx.notify();
    }

    pub(super) fn submit_git_action(&mut self, action: GitHunkAction, cx: &mut Context<Self>) {
        let Some(sink) = self.git.action_sink.clone() else {
            notify(cx, "Git action failed", "No Git action sink is available.");
            return;
        };
        let Some(path) = self.current_git_path() else {
            notify(cx, "Git action failed", "This document has no file path.");
            return;
        };
        let revision = self.editor_revision();
        let session_id = self.git.session_id.clone();
        let generation = self.git.refresh_generation;
        let discard = matches!(&action, GitHunkAction::Discard { .. });
        let refresh_after = matches!(
            &action,
            GitHunkAction::Stage { .. }
                | GitHunkAction::Unstage { .. }
                | GitHunkAction::Discard { .. }
        );
        let result = sink.submit(action);
        // Workspace drains review intents from the bridge during its render
        // pass. Wake that composition root through the existing editor event
        // channel after the typed sink accepted the intent.
        cx.emit(EditorEvent::Changed);
        cx.spawn(async move |this, cx| {
            let result = result.await;
            let _ = this.update(cx, |this, cx| {
                if !this.git_request_is_current(&path, revision, &session_id, generation) {
                    return;
                }
                match result {
                    Ok(()) if discard => {
                        this.refresh_git(cx);
                        this.check_external(cx);
                    }
                    Ok(()) if refresh_after => this.refresh_git(cx),
                    Ok(()) => cx.notify(),
                    Err(error) => notify(cx, "Git action failed", &error.to_string()),
                }
            });
        })
        .detach();
    }

    pub(super) fn submit_git_hunk_action(
        &mut self,
        hunk_id: String,
        kind: GitHunkActionKind,
        cx: &mut Context<Self>,
    ) {
        match self.git_hunk_action(&hunk_id, kind) {
            Ok(action) => self.submit_git_action(action, cx),
            Err(error) => notify(cx, "Git action failed", &error.to_string()),
        }
    }

    pub(super) fn render_git_context_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (position, hunk_id, revision) = self.git.context_menu.clone()?;
        if revision != self.editor_revision()
            || !self.git_snapshot_is_current(&self.git.gutter)
            || self.git.gutter.hunk(&hunk_id, revision).is_err()
        {
            return None;
        }
        let hunk = self.git.gutter.hunk(&hunk_id, revision).ok()?;

        let view = cx.entity();
        let dismiss_view = view.clone();
        let dismiss = move |_window: &mut Window, cx: &mut App| {
            dismiss_view.update(cx, |this, cx| {
                this.git.context_menu = None;
                cx.notify();
            });
        };
        let staged = self.git.gutter.staged;
        let (action_kind, action_label) = if staged {
            (GitHunkActionKind::Unstage, "Unstage Hunk")
        } else {
            (GitHunkActionKind::Stage, "Stage Hunk")
        };
        let action_view = view.clone();
        let action_hunk = hunk_id.clone();
        let mut items = vec![
            MenuItem::label(format!(
                "{}  ·  {}",
                hunk.status_label(),
                hunk.line_range_label()
            )),
            MenuItem::label(hunk.summary()),
            MenuItem::label(format!(
                "Patch: {}",
                hunk.patch_preview(3).replace('\n', "  ·  ")
            )),
            MenuItem::separator(),
            MenuItem::new("editor-git-stage-hunk", action_label).on_click(move |_, _, cx| {
                let hunk_id = action_hunk.clone();
                action_view.update(cx, |this, cx| {
                    this.git.context_menu = None;
                    this.submit_git_hunk_action(hunk_id, action_kind, cx);
                });
            }),
            MenuItem::new("editor-git-project-diff", "Open Project Diff").on_click({
                let view = view.clone();
                let hunk_id = hunk_id.clone();
                move |_, _, cx| {
                    view.update(cx, |this, cx| {
                        this.git.context_menu = None;
                        this.submit_git_hunk_action(
                            hunk_id.clone(),
                            GitHunkActionKind::OpenProjectDiff,
                            cx,
                        );
                    });
                }
            }),
        ];

        if let Ok(GitHunkAction::Discard { preview }) =
            self.git_hunk_action(&hunk_id, GitHunkActionKind::Discard)
        {
            items.push(MenuItem::separator());
            items.push(
                MenuItem::new("editor-git-discard-hunk", "Discard Hunk…")
                    .destructive()
                    .on_click({
                        let view = view.clone();
                        move |_, _, cx| {
                            let preview = preview.clone();
                            view.update(cx, |this, cx| {
                                this.git.context_menu = None;
                                this.git.discard_confirmation = Some(preview);
                                cx.notify();
                            });
                        }
                    }),
            );
        }

        Some(context_menu(
            position,
            Palette::from_theme(self.theme.read(cx)),
            dismiss,
            items,
        ))
    }

    pub(super) fn render_git_discard_confirmation(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let preview = self.git.discard_confirmation.clone()?;
        if !self.git_snapshot_is_current(&self.git.gutter)
            || preview.target.revision != self.editor_revision()
            || self.current_git_path().as_deref() != Some(preview.target.path.as_str())
        {
            return None;
        }

        let theme = self.theme.read(cx);
        let (card, fg, border, muted) = (
            theme.card(),
            theme.foreground(),
            theme.border(),
            theme.muted_foreground(),
        );
        let palette = Palette::from_theme(theme);
        let view = cx.entity();
        let discard_preview = preview.clone();
        let patch_preview = preview
            .patch
            .lines()
            .filter(|line| {
                line.starts_with("@@")
                    || (line.starts_with('+') && !line.starts_with("+++"))
                    || (line.starts_with('-') && !line.starts_with("---"))
            })
            .take(10)
            .collect::<Vec<_>>()
            .join("\n");
        let impact = if preview.staged {
            "This discards the hunk from both the index and working tree. This cannot be undone."
        } else if preview.untracked {
            "This removes the untracked file from disk. This cannot be undone."
        } else {
            "This discards the hunk from the working tree. This cannot be undone."
        };
        Some(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(modal_scrim())
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .max_w(px(480.0))
                        .p_4()
                        .rounded_lg()
                        .bg(card)
                        .border_1()
                        .border_color(border)
                        .text_color(fg)
                        .child("Discard Hunk")
                        .child(SharedString::from(format!(
                            "{} ({})",
                            preview.summary, preview.target.hunk_id
                        )))
                        .child(
                            div()
                                .max_w(px(440.0))
                                .p_2()
                                .rounded_md()
                                .bg(palette.input)
                                .text_size(labonair_ui_kit::ui_text(cx, 11.0))
                                .font(labonair_ui_kit::code_font(cx))
                                .child(SharedString::from(patch_preview)),
                        )
                        .child(
                            div()
                                .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                                .text_color(muted)
                                .child(impact),
                        )
                        .child(
                            div()
                                .flex()
                                .gap_2()
                                .justify_end()
                                .child(
                                    button(
                                        "editor-git-discard-cancel",
                                        palette,
                                        ButtonVariant::Subtle,
                                        ButtonSize::Sm,
                                    )
                                    .child("Cancel")
                                    .on_click(cx.listener(
                                        |this, _: &ClickEvent, _w, cx| {
                                            this.git.discard_confirmation = None;
                                            cx.notify();
                                        },
                                    )),
                                )
                                .child(
                                    button(
                                        "editor-git-discard-confirm",
                                        palette,
                                        ButtonVariant::TintedError,
                                        ButtonSize::Sm,
                                    )
                                    .child("Discard Hunk")
                                    .on_click(
                                        move |_, _, cx| {
                                            let preview = discard_preview.clone();
                                            view.update(cx, |this, cx| {
                                                this.git.discard_confirmation = None;
                                                this.submit_git_action(
                                                    GitHunkAction::Discard { preview },
                                                    cx,
                                                );
                                            });
                                        },
                                    ),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::test_support::*;
    use gpui::TestAppContext;

    #[gpui::test]
    fn git_blame_status_setting_initializes_and_updates_the_editor_control(
        cx: &mut TestAppContext,
    ) {
        let view = setup(cx);
        cx.update(|cx| {
            install_editor_prefs(cx, |settings| settings.editor_git_blame_status = Some(true));
            view.update(cx, |this, cx| {
                this.apply_prefs(cx);
                assert!(this.editor_control_enabled(EditorControl::GitBlame));
            });

            install_editor_prefs(cx, |settings| {
                settings.editor_git_blame_status = Some(false)
            });
            view.update(cx, |this, cx| {
                this.apply_prefs(cx);
                assert!(!this.editor_control_enabled(EditorControl::GitBlame));
            });
        });
    }

    #[test]
    fn git_word_diff_setting_only_controls_inline_decorations() {
        let buffer = labonair_editor::EditorBuffer::from_text("let value = 2;\n");
        let buffer_snapshot = buffer.snapshot();
        let display = DisplayMap::build(
            &buffer_snapshot,
            Viewport {
                height_rows: 8,
                ..Default::default()
            },
            DisplayConfig::default(),
            &[],
        );
        let mut git = GitGutterSnapshot::empty("src/lib.rs", buffer_snapshot.revision());
        git.inline_decorations
            .push(labonair_editor::git::GitInlineDecoration {
                line: 0,
                start_column: 12,
                end_column: 13,
                kind: labonair_editor::git::GitInlineChangeKind::Replaced,
                source_text: "2".into(),
                hunk_id: "hunk-1".into(),
            });
        git.decorations.push(labonair_editor::GitLineDecoration {
            line: 0,
            status: labonair_editor::GitHunkStatus::Modified,
            hunk_id: "hunk-1".into(),
        });

        let enabled = editor_prefs(|editor| editor.editor_git_word_diff = Some(true));
        assert_eq!(
            git_inline_decorations_for_view(&enabled, &git, &buffer_snapshot, &display).len(),
            1
        );

        let disabled = editor_prefs(|editor| editor.editor_git_word_diff = Some(false));
        assert!(
            git_inline_decorations_for_view(&disabled, &git, &buffer_snapshot, &display).is_empty()
        );
        assert_eq!(
            git.decorations_for_revision(buffer_snapshot.revision())
                .len(),
            1,
            "the line-level Git projection remains available independently"
        );
    }

    #[test]
    fn git_blame_status_uses_author_and_a_compact_summary() {
        let blame = GitBlameSnapshot {
            path: "/repo/src/lib.rs".into(),
            line: 3,
            revision: Revision::new(7),
            commit: "0123456789abcdef".into(),
            author: "Ada Lovelace".into(),
            summary: "Improve parser error handling".into(),
            author_time: 1_740_000_000,
        };
        assert_eq!(
            git_blame_status_label(&blame),
            "Ada Lovelace · Improve parser error handling"
        );

        let long = GitBlameSnapshot {
            summary: "A very long commit subject that should not take over the editor status row"
                .into(),
            ..blame
        };
        assert!(git_blame_status_label(&long).ends_with('…'));
    }
}
