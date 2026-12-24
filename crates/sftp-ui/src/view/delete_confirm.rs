// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The SFTP delete command's confirmation surface.

use super::pane_view::PaneColors;
use super::*;

impl SftpView {
    pub(super) fn render_delete_confirm(
        &self,
        pending: &PendingDelete,
        c: PaneColors,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let names = pending
            .paths
            .iter()
            .map(|path| {
                path.trim_end_matches('/')
                    .rsplit('/')
                    .next()
                    .unwrap_or(path)
            })
            .collect::<Vec<_>>();
        let (title, body) = match names.as_slice() {
            [name] => (
                format!("Delete \u{201c}{name}\u{201d}?"),
                "This cannot be undone.".to_string(),
            ),
            _ => (
                format!("Delete {} items?", names.len()),
                format!("This cannot be undone: {}", names.join(", ")),
            ),
        };
        let prompt = labonair_ui_kit::ConfirmPrompt::destructive(title, body, "Delete");
        let this = cx.entity();
        let cancel = this.clone();
        labonair_ui_kit::confirm_dialog(
            "sftp-delete-confirm",
            c.palette,
            false,
            &prompt,
            move |_, _, cx| {
                cancel.update(cx, |view, cx| {
                    view.answer_delete_confirmation(Decision::Cancelled, cx)
                })
            },
            move |_, _, cx| {
                this.update(cx, |view, cx| {
                    view.answer_delete_confirmation(Decision::Confirmed, cx)
                })
            },
            cx,
        )
        .into_any_element()
    }
}
