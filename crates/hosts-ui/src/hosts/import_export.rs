// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Host import and export dialogs and their conflict handling.

use crate::hosts::HostManagerView;
use gpui::prelude::FluentBuilder;
use gpui::{
    div, px, ClickEvent, ClipboardItem, Context, InteractiveElement, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled,
};
use labonair_ssh::{ImportConflict, SshConfigEntry};
use labonair_ui_kit::{checkbox, ListItem, Palette};
use std::collections::HashSet;

pub(crate) fn cycle_conflict(c: ImportConflict) -> ImportConflict {
    match c {
        ImportConflict::Skip => ImportConflict::Overwrite,
        ImportConflict::Overwrite => ImportConflict::Rename,
        ImportConflict::Rename => ImportConflict::Skip,
    }
}

pub(crate) fn conflict_label(c: ImportConflict) -> &'static str {
    match c {
        ImportConflict::Skip => "skip",
        ImportConflict::Overwrite => "overwrite",
        ImportConflict::Rename => "rename",
    }
}

/// Backing state of the "Import from ~/.ssh/config" dialog.
pub(super) struct ImportState {
    pub(super) loading: bool,
    pub(super) entries: Vec<SshConfigEntry>,
    /// Selected entries, keyed by alias.
    pub(super) selected: HashSet<String>,
    pub(super) conflict: ImportConflict,
    pub(super) error: Option<String>,
}

/// Backing state of the "Export to ~/.ssh/config" dialog.
pub(super) struct ExportState {
    /// Selected host ids.
    pub(super) selected: HashSet<String>,
    pub(super) error: Option<String>,
}

impl HostManagerView {
    /// Open the import dialog and kick off a `~/.ssh/config` parse.
    pub(crate) fn open_import(&mut self, cx: &mut Context<Self>) {
        self.import = Some(ImportState {
            loading: true,
            entries: Vec::new(),
            selected: HashSet::new(),
            conflict: ImportConflict::Skip,
            error: None,
        });
        let config = self.ssh_config.clone();
        let jh = self.tokio.spawn(async move { config.parse().await });
        cx.spawn(async move |this, cx| {
            let res = jh.await;
            let _ = this.update(cx, |this, cx| {
                let failure = match &res {
                    Ok(Ok(_)) => None,
                    Ok(Err(error)) => Some(error.to_string()),
                    Err(error) => Some(error.to_string()),
                };
                if let Some(details) = failure {
                    this.notify_error(
                        "SSH config read failed",
                        details,
                        "hosts:ssh-config:read",
                        cx,
                    );
                }
                if let Some(state) = this.import.as_mut() {
                    state.loading = false;
                    match res {
                        Ok(Ok(entries)) => {
                            state.selected = entries.iter().map(|e| e.alias.clone()).collect();
                            state.entries = entries;
                        }
                        Ok(Err(_)) => {
                            state.error = Some("unavailable".to_string());
                        }
                        Err(_) => {
                            state.error = Some("unavailable".to_string());
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Import the currently selected entries with the chosen conflict policy.
    fn run_import(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.import.as_ref() else {
            return;
        };
        let conflict = state.conflict;
        let entries: Vec<SshConfigEntry> = state
            .entries
            .iter()
            .filter(|e| state.selected.contains(&e.alias))
            .cloned()
            .collect();
        if entries.is_empty() {
            return;
        }
        let count = entries.len();
        let config = self.ssh_config.clone();
        let jh = self
            .tokio
            .spawn(async move { config.import(entries, conflict).await });
        cx.spawn(async move |this, cx| {
            let res = jh.await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Ok(ids)) => {
                        this.import = None;
                        this.notify(
                            "SSH config imported",
                            format!("{} of {count} host(s) imported.", ids.len()),
                            cx,
                        );
                        this.reload(cx);
                    }
                    Ok(Err(e)) => {
                        if let Some(s) = this.import.as_mut() {
                            s.error = Some(e);
                        }
                    }
                    Err(e) => {
                        if let Some(s) = this.import.as_mut() {
                            s.error = Some(e.to_string());
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Open the export dialog with every host pre-selected.
    pub(crate) fn open_export(&mut self, cx: &mut Context<Self>) {
        self.export = Some(ExportState {
            selected: self.hosts.iter().map(|h| h.id.clone()).collect(),
            error: None,
        });
        cx.notify();
    }

    pub(crate) fn export_selected_ids(&self) -> Vec<String> {
        self.export
            .as_ref()
            .map(|s| {
                self.hosts
                    .iter()
                    .filter(|h| s.selected.contains(&h.id))
                    .map(|h| h.id.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Generate the SSH-config block for the selected hosts and either copy it
    /// to the clipboard or append it to `~/.ssh/config`.
    fn run_export(&mut self, append: bool, cx: &mut Context<Self>) {
        let ids = self.export_selected_ids();
        if ids.is_empty() {
            return;
        }
        let config = self.ssh_config.clone();
        let tokio = self.tokio.clone();
        let export_config = config.clone();
        let jh = self
            .tokio
            .spawn(async move { export_config.export(ids).await });
        cx.spawn(async move |this, cx| {
            let res = jh.await;
            let block = match res {
                Ok(Ok(block)) => block,
                Ok(Err(e)) => {
                    let details = e.to_string();
                    let _ = this.update(cx, |this, cx| {
                        this.notify_error(
                            "SSH config export failed",
                            details,
                            "hosts:ssh-config:export",
                            cx,
                        );
                        if let Some(s) = this.export.as_mut() {
                            s.error = Some("unavailable".to_string());
                        }
                        cx.notify();
                    });
                    return;
                }
                Err(e) => {
                    let _ = this.update(cx, |this, cx| {
                        this.notify_error(
                            "SSH config export failed",
                            e.to_string(),
                            "hosts:ssh-config:export",
                            cx,
                        );
                        if let Some(s) = this.export.as_mut() {
                            s.error = Some("unavailable".to_string());
                        }
                        cx.notify();
                    });
                    return;
                }
            };
            if !append {
                let _ = this.update(cx, |this, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(block.clone()));
                    this.export = None;
                    this.notify(
                        "SSH config copied",
                        "The generated Host blocks were copied to the clipboard.".to_string(),
                        cx,
                    );
                    cx.notify();
                });
                return;
            }
            let write = tokio
                .spawn(async move { config.write_export(block, true).await })
                .await;
            let _ = this.update(cx, |this, cx| {
                match write {
                    Ok(Ok(path)) => {
                        this.export = None;
                        this.notify(
                            "SSH config exported",
                            format!("Host blocks appended to {path}"),
                            cx,
                        );
                    }
                    Ok(Err(e)) => {
                        this.notify_error(
                            "SSH config export failed",
                            e.to_string(),
                            "hosts:ssh-config:write",
                            cx,
                        );
                        if let Some(s) = this.export.as_mut() {
                            s.error = Some("unavailable".to_string());
                        }
                    }
                    Err(e) => {
                        this.notify_error(
                            "SSH config export failed",
                            e.to_string(),
                            "hosts:ssh-config:write",
                            cx,
                        );
                        if let Some(s) = this.export.as_mut() {
                            s.error = Some("unavailable".to_string());
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn modal_shell(&self, width: f32, p: &Palette) -> gpui::Div {
        div()
            .flex()
            .flex_col()
            .gap_2()
            .w(px(width))
            .max_h(px(620.0))
            .overflow_hidden()
            .p_4()
            .rounded_lg()
            .bg(p.card)
            .border_1()
            .border_color(p.border)
    }

    pub(crate) fn render_import(&self, p: &Palette, cx: &mut Context<Self>) -> gpui::AnyElement {
        let Some(state) = self.import.as_ref() else {
            return div().into_any_element();
        };
        let existing_names: HashSet<&str> = self.hosts.iter().map(|h| h.name.as_str()).collect();
        let selected_count = state.selected.len();
        let total = state.entries.len();
        let conflict = state.conflict;

        let list: Vec<gpui::AnyElement> = state
            .entries
            .iter()
            .map(|e| {
                let alias = e.alias.clone();
                let checked = state.selected.contains(&alias);
                let exists = existing_names.contains(e.alias.as_str());
                let (p_accent, p_border) = (p.accent, p.border);
                let meta = format!(
                    "{}:{}{}{}{}",
                    e.host_address,
                    e.port,
                    e.username
                        .as_deref()
                        .map(|u| format!("  \u{00b7}  {u}"))
                        .unwrap_or_default(),
                    if e.auth_method == "key" {
                        "  \u{00b7}  key"
                    } else {
                        "  \u{00b7}  password"
                    },
                    e.proxy_jump
                        .as_deref()
                        .map(|j| format!("  \u{00b7}  via {j}"))
                        .unwrap_or_default(),
                );
                ListItem::new(SharedString::from(format!("imp-{alias}")), *p)
                    // shared `Checkbox` primitive.
                    .child(checkbox("", *p, checked).box_only())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_size(labonair_ui_kit::ui_text(cx, 14.0))
                                    .text_color(p.fg)
                                    .child(SharedString::from(if exists {
                                        format!("{alias}  (already exists)")
                                    } else {
                                        alias.clone()
                                    })),
                            )
                            .child(
                                div()
                                    .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                                    .text_color(p.muted)
                                    .child(SharedString::from(meta)),
                            ),
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                        if let Some(s) = this.import.as_mut() {
                            if !s.selected.remove(&alias) {
                                s.selected.insert(alias.clone());
                            }
                        }
                        cx.notify();
                    }))
                    .extra(move |row| {
                        row.rounded_md().border_1().border_color(if checked {
                            p_accent
                        } else {
                            p_border
                        })
                    })
                    .into_any_element()
            })
            .collect();

        let body = if state.loading {
            div()
                .text_size(labonair_ui_kit::ui_text(cx, 14.0))
                .text_color(p.muted)
                .child("Reading ~/.ssh/config\u{2026}")
                .into_any_element()
        } else if state.error.is_some() {
            div()
                .text_size(labonair_ui_kit::ui_text(cx, 14.0))
                .text_color(p.muted)
                .child("No import entries available.")
                .into_any_element()
        } else if list.is_empty() {
            div()
                .text_size(labonair_ui_kit::ui_text(cx, 14.0))
                .text_color(p.muted)
                .child("No hosts found in ~/.ssh/config.")
                .into_any_element()
        } else {
            div()
                .id("imp-list")
                .flex()
                .flex_col()
                .gap_1()
                .overflow_y_scroll()
                .max_h(px(360.0))
                .children(list)
                .into_any_element()
        };

        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(crate::theme::modal_scrim())
            .child(
                self.modal_shell(500.0, p)
                    .child(
                        div()
                            .text_size(labonair_ui_kit::ui_text(cx, 14.0))
                            .text_color(p.fg)
                            .child("Import from ~/.ssh/config"),
                    )
                    .when(
                        !state.loading && state.error.is_none() && !state.entries.is_empty(),
                        |el| {
                            el.child(
                                div()
                                    .flex()
                                    .gap_2()
                                    .child(
                                        self.btn("imp-all", "Select all", p, false, cx).on_click(
                                            cx.listener(|this, _: &ClickEvent, _w, cx| {
                                                if let Some(s) = this.import.as_mut() {
                                                    s.selected = s
                                                        .entries
                                                        .iter()
                                                        .map(|e| e.alias.clone())
                                                        .collect();
                                                }
                                                cx.notify();
                                            }),
                                        ),
                                    )
                                    .child(
                                        self.btn("imp-none", "Deselect all", p, false, cx)
                                            .on_click(cx.listener(
                                                |this, _: &ClickEvent, _w, cx| {
                                                    if let Some(s) = this.import.as_mut() {
                                                        s.selected.clear();
                                                    }
                                                    cx.notify();
                                                },
                                            )),
                                    )
                                    .child(
                                        self.btn(
                                            "imp-conflict",
                                            format!("On conflict: {}", conflict_label(conflict)),
                                            p,
                                            false,
                                            cx,
                                        )
                                        .on_click(
                                            cx.listener(|this, _: &ClickEvent, _w, cx| {
                                                if let Some(s) = this.import.as_mut() {
                                                    s.conflict = cycle_conflict(s.conflict);
                                                }
                                                cx.notify();
                                            }),
                                        ),
                                    ),
                            )
                        },
                    )
                    .child(body)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .justify_end()
                            .pt_2()
                            .when(!state.loading && total > 0, |el| {
                                el.child(
                                    div()
                                        .flex_1()
                                        .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                                        .text_color(p.muted)
                                        .child(SharedString::from(format!(
                                            "{selected_count} of {total} selected"
                                        ))),
                                )
                            })
                            .child(self.btn("imp-cancel", "Cancel", p, false, cx).on_click(
                                cx.listener(|this, _: &ClickEvent, _w, cx| {
                                    this.import = None;
                                    cx.notify();
                                }),
                            ))
                            .child(
                                self.btn("imp-run", "Import Selected", p, true, cx)
                                    .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                        this.run_import(cx)
                                    })),
                            ),
                    ),
            )
            .into_any_element()
    }

    pub(crate) fn render_export(&self, p: &Palette, cx: &mut Context<Self>) -> gpui::AnyElement {
        let Some(state) = self.export.as_ref() else {
            return div().into_any_element();
        };
        let selected_count = state.selected.len();

        let rows: Vec<gpui::AnyElement> = self
            .hosts
            .iter()
            .map(|h| {
                let id = h.id.clone();
                let checked = state.selected.contains(&id);
                let (p_accent, p_border) = (p.accent, p.border);
                ListItem::new(SharedString::from(format!("exp-{id}")), *p)
                    // shared `Checkbox` primitive.
                    .child(checkbox("", *p, checked).box_only())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(labonair_ui_kit::ui_text(cx, 14.0))
                            .text_color(p.fg)
                            .child(SharedString::from(format!(
                                "{}  \u{00b7}  {}@{}:{}",
                                h.name, h.username, h.host_address, h.port
                            ))),
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                        if let Some(s) = this.export.as_mut() {
                            if !s.selected.remove(&id) {
                                s.selected.insert(id.clone());
                            }
                        }
                        cx.notify();
                    }))
                    .extra(move |row| {
                        row.rounded_md().border_1().border_color(if checked {
                            p_accent
                        } else {
                            p_border
                        })
                    })
                    .into_any_element()
            })
            .collect();

        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(crate::theme::modal_scrim())
            .child(
                self.modal_shell(500.0, p)
                    .child(
                        div()
                            .text_size(labonair_ui_kit::ui_text(cx, 14.0))
                            .text_color(p.fg)
                            .child("Export to ~/.ssh/config"),
                    )
                    .child(
                        div()
                            .id("exp-list")
                            .flex()
                            .flex_col()
                            .gap_1()
                            .overflow_y_scroll()
                            .max_h(px(360.0))
                            .children(rows),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .justify_end()
                            .pt_2()
                            .child(
                                div()
                                    .flex_1()
                                    .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                                    .text_color(p.muted)
                                    .child(SharedString::from(format!(
                                        "{selected_count} selected"
                                    ))),
                            )
                            .child(self.btn("exp-cancel", "Cancel", p, false, cx).on_click(
                                cx.listener(|this, _: &ClickEvent, _w, cx| {
                                    this.export = None;
                                    cx.notify();
                                }),
                            ))
                            .child(
                                self.btn("exp-copy", "Copy to clipboard", p, false, cx)
                                    .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                        this.run_export(false, cx)
                                    })),
                            )
                            .child(
                                self.btn("exp-append", "Append to ~/.ssh/config", p, true, cx)
                                    .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                        this.run_export(true, cx)
                                    })),
                            ),
                    ),
            )
            .into_any_element()
    }

    /// Copy a single host's SSH-config block to the clipboard.
    pub(crate) fn export_host(&mut self, id: String, cx: &mut Context<Self>) {
        let config = self.ssh_config.clone();
        let jh = self
            .tokio
            .spawn(async move { config.export(vec![id]).await });
        cx.spawn(async move |this, cx| {
            let result = jh.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(Ok(block)) => {
                    cx.write_to_clipboard(ClipboardItem::new_string(block));
                }
                Ok(Err(error)) => this.notify_error(
                    "Export host failed",
                    error.to_string(),
                    "hosts:export-host",
                    cx,
                ),
                Err(error) => this.notify_error(
                    "Export host failed",
                    error.to_string(),
                    "hosts:export-host",
                    cx,
                ),
            });
        })
        .detach();
    }
}
