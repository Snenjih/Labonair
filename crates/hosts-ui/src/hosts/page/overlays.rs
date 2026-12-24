// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Icon picker and more-menu overlays.

use super::*;

impl HostManagerView {
    /// The host-avatar picker, anchored under the detail header.
    pub(super) fn render_icon_picker(
        &mut self,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.icon_picker_open || self.form.is_none() {
            return None;
        }
        let current = self.form.as_ref().and_then(|f| f.icon.clone());
        let tiles = HOST_ICONS.iter().map(|(key, icon)| {
            let key = key.to_string();
            let active = current.as_deref() == Some(key.as_str());
            icon_button_builder(SharedString::from(format!("host-icon-{key}")), *p, *icon)
                .size(ButtonSize::IconLg)
                .selected(active)
                .render()
                .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                    if let Some(form) = this.form.as_mut() {
                        form.icon = Some(key.clone());
                    }
                    this.icon_picker_open = false;
                    this.schedule_autosave(cx);
                }))
        });
        Some(
            div()
                .id("host-icon-picker")
                .absolute()
                .top(p.space(64.0))
                .left(p.space(PAGE_PAD + 44.0))
                .occlude()
                .flex()
                .flex_col()
                .gap(p.space(6.0))
                .p(p.space(8.0))
                .w(p.control_space(204.0))
                .rounded(px(p.radius.lg))
                .bg(p.popover)
                .border_1()
                .border_color(p.border)
                .shadow(p.popover_shadow())
                .on_mouse_down_out(cx.listener(|this, _, _w, cx| {
                    this.icon_picker_open = false;
                    cx.notify();
                }))
                .child(h_stack().flex_wrap().gap(p.space(2.0)).children(tiles))
                .child(
                    button("host-icon-reset", *p, ButtonVariant::Subtle, ButtonSize::Xs)
                        .child("Reset to default")
                        .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                            if let Some(form) = this.form.as_mut() {
                                form.icon = None;
                            }
                            this.icon_picker_open = false;
                            this.schedule_autosave(cx);
                        })),
                )
                .into_any_element(),
        )
    }

    /// The Import / Export overflow menu of the list header.
    pub(super) fn render_more_menu(
        &mut self,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let at = self.more_menu?;
        let view = cx.entity();
        let close = {
            let view = view.clone();
            move |_w: &mut Window, cx: &mut App| {
                view.update(cx, |this, cx| {
                    this.more_menu = None;
                    cx.notify();
                })
            }
        };
        let items = vec![
            MenuItem::new("more-import", "Import from ~/.ssh/config\u{2026}")
                .icon(IconName::Download)
                .on_click({
                    let view = view.clone();
                    move |_, _w, cx| {
                        view.update(cx, |this, cx| {
                            this.more_menu = None;
                            this.open_import(cx);
                        })
                    }
                }),
            MenuItem::new("more-export", "Export to ~/.ssh/config\u{2026}")
                .icon(IconName::Share)
                .on_click({
                    let view = view.clone();
                    move |_, _w, cx| {
                        view.update(cx, |this, cx| {
                            this.more_menu = None;
                            this.open_export(cx);
                        })
                    }
                }),
        ];
        Some(context_menu(at, *p, close, items))
    }
}
