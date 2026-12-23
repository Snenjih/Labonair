// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Permissions and properties dialogs.

use super::rows::*;
use crate::view::editing::printable;
use crate::view::entries::{format_epoch, Entry};
use crate::view::pane_view::PaneColors;
use crate::view::SftpView;
use gpui::prelude::FluentBuilder;
use gpui::{
    div, px, App, ClickEvent, Context, InteractiveElement, IntoElement, KeyDownEvent,
    ParentElement, SharedString, StatefulInteractiveElement, Styled,
};
use labonair_ssh::SshSessionId;
use labonair_ui_kit::{caret, dialog_surface, modal_overlay_with_exit, Palette};
use labonair_util::size::format_bytes;

/// A 9-char `rwxr-xr-x`-style permission string → 3-digit octal string.
pub(crate) fn perm_string_to_octal(perm: &str) -> String {
    let weights = [
        0o400, 0o200, 0o100, 0o040, 0o020, 0o010, 0o004, 0o002, 0o001,
    ];
    let chars: Vec<char> = perm.chars().take(9).collect();
    let mut n = 0u32;
    for (i, w) in weights.iter().enumerate() {
        if chars.get(i).is_some_and(|c| *c != '-') {
            n |= w;
        }
    }
    format!("{n:03o}")
}

/// A pending chmod/chown edit.
pub(crate) struct PermDialog {
    pub(super) path: String,
    pub(super) name: String,
    pub(super) octal: String,
    pub(super) owner: String,
    pub(super) group: String,
    pub(super) field: PermField,
    pub(super) error: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PermField {
    Octal,
    Owner,
    Group,
}

/// The properties dialog for a single entry.
pub(crate) struct PropsDialog {
    pub(super) entry: Entry,
    pub(super) calculated_size: Option<String>,
    pub(super) calculating: bool,
}

impl SftpView {
    fn dialog_motion(&self, cx: &App) -> labonair_ui_kit::MotionPrefs {
        Palette::from_theme(self.theme.read(cx)).motion
    }

    /// Dismiss the permissions dialog with an exit fade (idempotent).
    fn close_perm(&mut self, cx: &mut Context<Self>) {
        let motion = self.dialog_motion(cx);
        self.perm_fade
            .request_close(std::time::Instant::now(), &motion);
        cx.notify();
    }

    /// Dismiss the properties dialog with an exit fade (idempotent).
    fn close_props(&mut self, cx: &mut Context<Self>) {
        let motion = self.dialog_motion(cx);
        self.props_fade
            .request_close(std::time::Instant::now(), &motion);
        cx.notify();
    }

    /// Advance both exit fades once per render and drop the dialog data after
    /// the fade has finished.
    pub(crate) fn tick_dialogs(&mut self, cx: &App) {
        let motion = self.dialog_motion(cx);
        let now = std::time::Instant::now();
        self.perm_fade.tick(now, &motion);
        self.props_fade.tick(now, &motion);
        if !self.perm_fade.is_mounted() {
            self.perm = None;
        }
        if !self.props_fade.is_mounted() {
            self.props = None;
        }
    }

    pub(crate) fn open_perm_dialog(&mut self, entry: &Entry, cx: &mut Context<Self>) {
        self.menu = None;
        let octal = if entry.permissions.is_empty() {
            "755".to_string()
        } else {
            perm_string_to_octal(&entry.permissions)
        };
        self.perm = Some(PermDialog {
            path: entry.path.clone(),
            name: entry.name.clone(),
            octal,
            owner: String::new(),
            group: String::new(),
            field: PermField::Octal,
            error: None,
        });
        self.perm_fade.open();
        cx.notify();
    }

    fn apply_perm(&mut self, cx: &mut Context<Self>) {
        if self.perm_fade.is_closing() {
            // Enter spam during the exit fade must not apply twice.
            return;
        }
        let Some(d) = self.perm.as_ref() else { return };
        let path = d.path.clone();
        let (owner, group) = (d.owner.trim().to_string(), d.group.trim().to_string());
        let octal = u32::from_str_radix(d.octal.trim(), 8).ok();
        let Some(mode) = octal else {
            if let Some(d) = self.perm.as_mut() {
                d.error = Some("Invalid octal value".to_string());
            }
            cx.notify();
            return;
        };
        self.close_perm(cx);
        let Some(handle) = self.sftp_handle.clone() else {
            return;
        };
        let browser = self.sftp_browser.clone();
        let ssh_remote = self.ssh_remote.clone();
        let sid = self.session_id.clone();
        let do_chown = !owner.is_empty() || !group.is_empty();
        let jh = self.tokio.spawn(async move {
            let sid_clone = sid.clone();
            browser
                .chmod(handle, path.clone(), mode)
                .await
                .map_err(|e| e.to_string())?;
            if do_chown {
                ssh_remote
                    .chown(SshSessionId::new(sid_clone), path, owner, group)
                    .await
                    .map_err(|e| e.to_string())?;
            }
            Ok::<(), String>(())
        });
        cx.spawn(async move |this, cx| {
            let res = jh.await.unwrap_or_else(|e| Err(e.to_string()));
            let _ = this.update(cx, |this, cx| {
                if let Err(e) = res {
                    this.notify_operation_error(
                        "Permission update failed",
                        e,
                        format!("sftp:permissions:{}", this.session_id),
                        cx,
                    );
                }
                this.load_remote(cx);
            });
        })
        .detach();
    }

    pub(crate) fn open_props(&mut self, entry: &Entry, cx: &mut Context<Self>) {
        self.menu = None;
        self.props = Some(PropsDialog {
            entry: entry.clone(),
            calculated_size: None,
            calculating: false,
        });
        self.props_fade.open();
        cx.notify();
    }

    fn calc_size(&mut self, cx: &mut Context<Self>) {
        let Some(d) = self.props.as_mut() else { return };
        d.calculating = true;
        let path = d.entry.path.clone();
        let Some(handle) = self.sftp_handle.clone() else {
            return;
        };
        let ssh_remote = self.ssh_remote.clone();
        let sid = self.session_id.clone();
        let jh = self.tokio.spawn(async move {
            let _ = handle;
            ssh_remote
                .calculate_size(SshSessionId::new(sid), path)
                .await
                .map_err(|e| e.to_string())
        });
        cx.spawn(async move |this, cx| {
            let res = jh.await.unwrap_or_else(|e| Err(e.to_string()));
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(s) => {
                        if let Some(d) = this.props.as_mut() {
                            d.calculating = false;
                            d.calculated_size = Some(s);
                        }
                    }
                    Err(e) => {
                        let path = this
                            .props
                            .as_ref()
                            .map(|dialog| dialog.entry.path.clone())
                            .unwrap_or_default();
                        this.notify_operation_error(
                            "Remote size calculation failed",
                            e,
                            format!("sftp:size:{path}"),
                            cx,
                        );
                        if let Some(d) = this.props.as_mut() {
                            d.calculating = false;
                            d.calculated_size = None;
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn on_perm_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        match ks.key.as_str() {
            "escape" => self.close_perm(cx),
            "enter" => self.apply_perm(cx),
            "tab" => {
                if let Some(d) = self.perm.as_mut() {
                    d.field = match d.field {
                        PermField::Octal => PermField::Owner,
                        PermField::Owner => PermField::Group,
                        PermField::Group => PermField::Octal,
                    };
                }
                cx.notify();
            }
            "backspace" => {
                if let Some(d) = self.perm.as_mut() {
                    match d.field {
                        PermField::Octal => d.octal.pop(),
                        PermField::Owner => d.owner.pop(),
                        PermField::Group => d.group.pop(),
                    };
                }
                self.blink.update(cx, |b, cx| b.pause(cx));
                cx.notify();
            }
            key => {
                if ks.modifiers.platform || ks.modifiers.control || ks.modifiers.alt {
                    return;
                }
                if let Some(ch) = printable(ks, key) {
                    if let Some(d) = self.perm.as_mut() {
                        match d.field {
                            PermField::Octal => {
                                if ch.chars().all(|c| c.is_ascii_digit()) && d.octal.len() < 4 {
                                    d.octal.push_str(&ch);
                                }
                            }
                            PermField::Owner => d.owner.push_str(&ch),
                            PermField::Group => d.group.push_str(&ch),
                        }
                    }
                    self.blink.update(cx, |b, cx| b.pause(cx));
                    cx.notify();
                }
            }
        }
        cx.stop_propagation();
    }

    pub(crate) fn render_perm_dialog(
        &self,
        c: PaneColors,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let Some(d) = self.perm.as_ref() else {
            return div().into_any_element();
        };
        let dialog_focused = self.dialog_focused && self.blink.read(cx).visible();
        let row = |label: &str, value: String, active: bool| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .w(px(56.0))
                        .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                        .text_color(c.palette.muted)
                        .child(SharedString::from(label.to_string())),
                )
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .items_center()
                        .px_1()
                        .text_size(labonair_ui_kit::ui_text(cx, 14.0))
                        .font(labonair_ui_kit::code_font(cx))
                        .rounded_sm()
                        .border_1()
                        .border_color(if active {
                            c.palette.accent
                        } else {
                            c.palette.border
                        })
                        .bg(c.palette.card)
                        .child(SharedString::from(value))
                        .when(active && dialog_focused, |d| {
                            d.child(caret(c.palette.fg, 14.0))
                        }),
                )
        };
        modal_overlay_with_exit(
            "sftp-perm-overlay",
            c.palette,
            self.perm_fade.is_closing(),
            dialog_surface("sftp-perm-dialog", c.palette)
                .w(px(360.0))
                .track_focus(&self.dialog_focus)
                .on_key_down(
                    cx.listener(|this, ev: &KeyDownEvent, _w, cx| this.on_perm_key(ev, cx)),
                )
                .child(div().text_size(labonair_ui_kit::ui_text(cx, 14.0)).child(
                    SharedString::from(format!("Permissions \u{2014} {}", d.name)),
                ))
                .child(row("Octal", d.octal.clone(), d.field == PermField::Octal))
                .child(row("Owner", d.owner.clone(), d.field == PermField::Owner))
                .child(row("Group", d.group.clone(), d.field == PermField::Group))
                .child(
                    div()
                        .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                        .text_color(c.palette.muted)
                        .child("Tab switches field \u{00b7} Enter applies \u{00b7} Esc cancels"),
                )
                .when_some(d.error.clone(), |el, e| {
                    el.child(
                        div()
                            .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                            .text_color(c.palette.error)
                            .child(SharedString::from(e)),
                    )
                })
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap_2()
                        .child(dialog_btn("perm-cancel", "Cancel", c, false).on_click(
                            cx.listener(|this, _: &ClickEvent, _w, cx| this.close_perm(cx)),
                        ))
                        .child(dialog_btn("perm-apply", "Apply", c, true).on_click(
                            cx.listener(|this, _: &ClickEvent, _w, cx| this.apply_perm(cx)),
                        )),
                ),
        )
        .into_any_element()
    }

    pub(crate) fn render_props_dialog(
        &self,
        c: PaneColors,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let Some(d) = self.props.as_ref() else {
            return div().into_any_element();
        };
        let e = &d.entry;
        let kind = if e.is_dir {
            "Directory".to_string()
        } else if e.is_symlink {
            format!(
                "Symlink \u{2192} {}",
                e.symlink_target.as_deref().unwrap_or("?")
            )
        } else {
            "File".to_string()
        };
        let size = if e.is_dir {
            d.calculated_size
                .clone()
                .unwrap_or_else(|| "\u{2014}".to_string())
        } else {
            format_bytes(e.size)
        };
        let info = |label: &str, value: String| {
            div()
                .flex()
                .flex_row()
                .gap_2()
                .child(
                    div()
                        .w(px(72.0))
                        .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                        .text_color(c.palette.muted)
                        .child(SharedString::from(label.to_string())),
                )
                .child(
                    div()
                        .flex_1()
                        .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                        .child(SharedString::from(if value.is_empty() {
                            "\u{2014}".to_string()
                        } else {
                            value
                        })),
                )
        };
        modal_overlay_with_exit(
            "sftp-props-overlay",
            c.palette,
            self.props_fade.is_closing(),
            dialog_surface("sftp-props-dialog", c.palette)
                .w(px(360.0))
                .child(div().text_size(labonair_ui_kit::ui_text(cx, 14.0)).child(
                    SharedString::from(format!("Properties \u{2014} {}", e.name)),
                ))
                .child(info("Name", e.name.clone()))
                .child(info("Path", e.path.clone()))
                .child(info("Type", kind))
                .child(info("Size", size))
                .child(info("Permissions", e.permissions.clone()))
                .child(info("Modified", format_epoch(e.modified_at)))
                .when(e.is_dir, |el| {
                    el.child(
                        dialog_btn(
                            "props-calc",
                            if d.calculating {
                                "Calculating\u{2026}"
                            } else {
                                "Calculate size"
                            },
                            c,
                            false,
                        )
                        .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| this.calc_size(cx))),
                    )
                })
                .child(
                    dialog_btn("props-close", "Close", c, true)
                        .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| this.close_props(cx))),
                ),
        )
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn perm_string_to_octal_matches_reference() {
        assert_eq!(perm_string_to_octal("rwxr-xr-x"), "755");
        assert_eq!(perm_string_to_octal("rw-r--r--"), "644");
        assert_eq!(perm_string_to_octal("---------"), "000");
        assert_eq!(perm_string_to_octal(""), "000");
        assert_eq!(perm_string_to_octal("rwxrwxrwx"), "777");
    }
}
