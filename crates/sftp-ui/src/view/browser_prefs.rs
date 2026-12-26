// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Browser settings: column layout, split ratio and their persistence.

use super::rows::*;
use crate::view::SftpView;
use gpui::{App, Context};
use labonair_settings::{
    enqueue_user_settings_write, Settings as _, SettingsContent, SettingsStore,
    SftpBrowserSettings, SftpColumn, SftpPaneLayout, SftpQuickAction,
};

/// Ordinal of a column in [`SftpColumn::ALL`] — the index into
/// [`SftpView::col_widths`].
pub(crate) fn column_ord(col: SftpColumn) -> usize {
    SftpColumn::ALL.iter().position(|c| *c == col).unwrap_or(0)
}

/// The local-pane fraction of the split given a pointer x-position and the
/// container's total width, clamped so neither pane can be dragged fully
/// shut. `width <= 0.0` (not yet laid out) is a no-op fallback to 50/50.
pub(crate) fn split_ratio_from_drag(x: f32, width: f32) -> f32 {
    if width <= 0.0 {
        return 0.5;
    }
    (x / width).clamp(0.2, 0.8)
}

/// Default pixel width of a metadata column.
fn default_column_width(col: SftpColumn) -> f32 {
    match col {
        SftpColumn::Size => 84.0,
        SftpColumn::Modified => 120.0,
        SftpColumn::Created => 120.0,
        SftpColumn::Permissions => 96.0,
        SftpColumn::Type => 64.0,
    }
}

/// Snapshot of the `fileManager` settings the SFTP browser reads.
pub(super) struct BrowserPrefs {
    pub(super) columns: Vec<SftpColumn>,
    pub(super) quick_actions: Vec<SftpQuickAction>,
    pub(super) zebra: bool,
    pub(super) show_up_folder: bool,
    pub(super) relative_times: bool,
    pub(super) show_hidden: bool,
    /// Draggable-split local-pane fraction, persisted from the last drag.
    pub(super) split_ratio: f32,
    pub(super) pane_layout: SftpPaneLayout,
    /// Per-column pixel width, indexed by [`column_ord`] — persisted values
    /// where set, [`default_column_width`] otherwise.
    pub(super) col_widths: [f32; 5],
}

pub(crate) fn sftp_browser_settings(cx: &App) -> BrowserPrefs {
    let s = SftpBrowserSettings::try_get(cx)
        .cloned()
        .unwrap_or_else(|| SftpBrowserSettings::from_settings(&SettingsContent::default()));
    BrowserPrefs {
        columns: s.columns(),
        quick_actions: s.quick_actions(),
        zebra: s.zebra_striping(),
        show_up_folder: s.show_up_folder(),
        relative_times: s.relative_times(),
        show_hidden: s.show_hidden_files(),
        split_ratio: s.split_ratio(),
        pane_layout: s.pane_layout(),
        col_widths: std::array::from_fn(|i| {
            let col = SftpColumn::ALL[i];
            s.column_width(col)
                .unwrap_or_else(|| default_column_width(col))
        }),
    }
}

impl SftpView {
    /// Re-read the `fileManager` settings that drive the browser chrome
    /// (columns, zebra, `..` row, relative times, default hidden-files).
    pub(crate) fn apply_settings(&mut self, cx: &mut Context<Self>) {
        let s = sftp_browser_settings(cx);
        self.columns = s.columns;
        self.quick_actions = s.quick_actions;
        self.zebra = s.zebra;
        self.show_up_folder = s.show_up_folder;
        self.relative_times = s.relative_times;
        cx.notify();
    }

    pub(crate) fn queue_settings_update(
        &mut self,
        cx: &mut Context<Self>,
        update: impl FnOnce(&mut SettingsContent),
    ) {
        if !cx.has_global::<SettingsStore>() {
            return;
        }
        let Ok(Some(request)) = cx
            .global_mut::<SettingsStore>()
            .update_user_settings_deferred(update)
        else {
            return;
        };
        let _ = enqueue_user_settings_write(request);
    }

    /// Move `moved` so it sits where `target` is in the visible-column order,
    /// then persist the new order to `fileManager` settings.
    pub(crate) fn reorder_column(
        &mut self,
        moved: SftpColumn,
        target: SftpColumn,
        cx: &mut Context<Self>,
    ) {
        if moved == target {
            return;
        }
        let mut cols = self.columns.clone();
        let Some(from) = cols.iter().position(|c| *c == moved) else {
            return;
        };
        cols.remove(from);
        let to = cols.iter().position(|c| *c == target).unwrap_or(cols.len());
        cols.insert(to, moved);
        self.columns = cols.clone();
        self.queue_settings_update(cx, move |c| {
            c.file_manager.sftp_columns = Some(cols.clone());
        });
        cx.notify();
    }

    pub(crate) fn resize_column(&mut self, col: SftpColumn, delta_px: f32, cx: &mut Context<Self>) {
        let ord = column_ord(col);
        self.col_widths[ord] = (self.col_widths[ord] + delta_px).clamp(48.0, 320.0);
        self.resizing = Some(ResizeKind::Column(col));
        cx.notify();
    }

    /// Set the local-pane fraction of the pane split. `ratio` is expected
    /// pre-clamped (see [`split_ratio_from_drag`]) but is clamped again
    /// defensively.
    pub(crate) fn resize_split(&mut self, ratio: f32, cx: &mut Context<Self>) {
        self.split_ratio = ratio.clamp(0.2, 0.8);
        self.resizing = Some(ResizeKind::Split);
        cx.notify();
    }

    /// Persist whichever resize gesture just ended (column width or split
    /// ratio) to `fileManager` settings — called once from the shared
    /// left-mouse-up handler, not per `on_drag_move` frame: each
    /// The settings update is committed in memory and queued for the dedicated
    /// settings writer, once per gesture rather than once per pixel.
    pub(crate) fn persist_resize(&mut self, cx: &mut Context<Self>) {
        let Some(kind) = self.resizing.take() else {
            return;
        };
        match kind {
            ResizeKind::Column(col) => {
                let width = self.col_widths[column_ord(col)];
                let token = col.token().to_string();
                self.queue_settings_update(cx, move |c| {
                    let widths = c
                        .file_manager
                        .sftp_column_widths
                        .get_or_insert_with(Default::default);
                    widths.insert(token.clone(), width);
                });
            }
            ResizeKind::Split => {
                let ratio = self.split_ratio;
                self.queue_settings_update(cx, move |c| {
                    c.file_manager.sftp_split_ratio = Some(ratio);
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_ratio_from_drag_divides_and_clamps() {
        assert_eq!(split_ratio_from_drag(400.0, 800.0), 0.5);
        assert_eq!(
            split_ratio_from_drag(10.0, 800.0),
            0.2,
            "clamps below the allowed range"
        );
        assert_eq!(
            split_ratio_from_drag(790.0, 800.0),
            0.8,
            "clamps above the allowed range"
        );
        assert_eq!(
            split_ratio_from_drag(400.0, 0.0),
            0.5,
            "not-yet-laid-out width falls back to 50/50"
        );
    }
}
