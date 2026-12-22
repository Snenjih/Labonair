// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Per-view-group Source/Preview state of the editor.

use super::*;

/// Content form and preview entity of one view group.
#[derive(Default)]
pub(super) struct GroupPreview {
    /// The group's own choice; `None` follows the file's opening mode.
    pub(super) mode: Option<ViewMode>,
    pub(super) view: Option<Entity<PreviewView>>,
    /// What the preview entity shows: path, buffer revision, disk epoch.
    pub(super) synced: Option<(PathBuf, Revision, u64)>,
}

impl EditorView {
    /// The content form of the focused view group.
    pub fn view_mode(&self) -> ViewMode {
        self.group_view_mode(self.active_group())
    }

    /// The content form of `group`: its own choice, else the file's opening mode.
    pub fn group_view_mode(&self, group: labonair_editor::EditorGroupId) -> ViewMode {
        self.group_previews
            .get(&group)
            .and_then(|state| state.mode)
            .or_else(|| self.doc.path.as_deref().map(preview_mode::open_mode))
            .unwrap_or_default()
    }

    /// Whether `group` currently shows the Preview content form.
    pub fn group_preview_active(&self, group: labonair_editor::EditorGroupId) -> bool {
        self.group_view_mode(group) == ViewMode::Preview && self.preview_kind().is_some()
    }

    /// Whether the focused view group shows the Preview content form.
    pub(super) fn preview_active(&self) -> bool {
        self.group_preview_active(self.active_group())
    }

    /// Switch the focused view group between Source and Preview. Types without
    /// a preview, and binary types without a text form, keep their only mode.
    pub fn set_view_mode(&mut self, mode: ViewMode, cx: &mut Context<Self>) {
        self.set_group_view_mode(self.active_group(), mode, cx);
    }

    /// Switch `group` between Source and Preview.
    pub fn set_group_view_mode(
        &mut self,
        group: labonair_editor::EditorGroupId,
        mode: ViewMode,
        cx: &mut Context<Self>,
    ) {
        let Some(kind) = self.preview_kind() else {
            notify_info(cx, "Preview", "This file type has no preview.");
            return;
        };
        let mode = if kind.has_source_form() {
            mode
        } else {
            ViewMode::Preview
        };
        if self.group_view_mode(group) != mode {
            let state = self.group_previews.entry(group).or_default();
            state.mode = Some(mode);
            state.synced = None;
            cx.notify();
        }
    }

    /// Image-viewer command (zoom in/out/fit/100%) for the active preview.
    pub fn perform_preview_image_action(
        &mut self,
        action: crate::preview::PreviewImageAction,
        viewport_width: f32,
        viewport_height: f32,
        cx: &mut Context<Self>,
    ) {
        if !self.preview_active() {
            return;
        }
        let preview = self
            .group_previews
            .get(&self.active_group())
            .and_then(|state| state.view.clone());
        if let Some(preview) = preview {
            preview.update(cx, |p, cx| {
                p.perform_image_action(action, viewport_width, viewport_height, cx)
            });
        }
    }

    /// Bring `group`'s preview entity in line with the file / buffer revision.
    /// Called from render while the group is in Preview mode; cheap when in sync.
    pub(super) fn sync_preview(
        &mut self,
        group: labonair_editor::EditorGroupId,
        cx: &mut Context<Self>,
    ) -> Option<Entity<PreviewView>> {
        let path = self.doc.path.clone()?;
        let kind = preview_mode::classify(&path)?;
        let revision = self.editor_revision();
        let epoch = self.preview_epoch;
        let loading = kind.follows_buffer() && matches!(self.doc.file_state(), FileState::Loading);
        let theme = self.theme.clone();
        let snapshot = self.doc.snapshot();
        let language = self.doc.language;
        let state = self.group_previews.entry(group).or_default();
        let view = match &state.view {
            Some(view) => view.clone(),
            None => {
                let view = cx.new(|cx| PreviewView::new(theme, cx).embedded());
                state.view = Some(view.clone());
                view
            }
        };
        if loading {
            return Some(view);
        }
        let up_to_date = state.synced.as_ref().is_some_and(|(p, r, e)| {
            *p == path && *e == epoch && (!kind.follows_buffer() || *r == revision)
        });
        if up_to_date {
            return Some(view);
        }
        let same_path = state.synced.as_ref().is_some_and(|(p, _, _)| *p == path);
        view.update(cx, |preview, cx| match kind {
            PreviewKind::Markdown => {
                preview.set_editor_source(Some(path.clone()), language, snapshot, cx)
            }
            PreviewKind::Svg => preview.set_editor_svg_source(Some(path.clone()), snapshot, cx),
            PreviewKind::Tabular => {
                preview.set_editor_tabular_source(Some(path.clone()), snapshot, cx)
            }
            PreviewKind::Image | PreviewKind::Pdf | PreviewKind::External => {
                if same_path {
                    preview.reload(cx);
                } else {
                    preview.set_url(path.to_string_lossy().into_owned(), cx);
                }
            }
        });
        state.synced = Some((path, revision, epoch));
        Some(view)
    }

    /// A non-focused group in Preview mode paints its own preview entity.
    pub(super) fn mirror_preview_element(
        &mut self,
        group: labonair_editor::EditorGroupId,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let bg = self.theme.read(cx).background();
        let preview = self.sync_preview(group, cx);
        div()
            .id(("editor-mirror-preview", group.value()))
            .size_full()
            .flex()
            .flex_col()
            .bg(bg)
            .children(preview)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, _window, cx| {
                    if this.focus_editor_group(group) {
                        cx.emit(EditorEvent::GroupFocused(group));
                        cx.emit(EditorEvent::Changed);
                        cx.notify();
                    }
                }),
            )
            .into_any_element()
    }
}
