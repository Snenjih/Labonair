// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Tag creation, deletion, pushing and the tag section.

use crate::branches::picker_empty;
use crate::operations::notify_git_err;
use crate::{Field, GitPanelView};
use gpui::{
    div, px, ClickEvent, Context, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled,
};
use labonair_notifications::{notification_center, Notification};
use labonair_ui_kit::{
    disclosure, h_stack, icon_button_builder, ButtonSize, IconName, ListItem, Palette,
};

impl GitPanelView {
    pub(crate) fn create_tag(&mut self, cx: &mut Context<Self>) {
        let name = self.new_tag_name.trim().to_string();
        if name.is_empty() {
            return;
        }
        let message = {
            let m = self.new_tag_message.trim();
            (!m.is_empty()).then(|| m.to_string())
        };
        let from = {
            let f = self.new_tag_from.trim();
            (!f.is_empty()).then(|| f.to_string())
        };
        let Some((root, sid, git)) = self.ctx() else {
            return;
        };
        self.tag_error = None;
        self.dispatch(
            async move { git.create_tag(root, name, message, from, sid).await },
            move |this, res, cx| match res {
                Ok(()) => {
                    this.new_tag_open = false;
                    this.new_tag_name.clear();
                    this.new_tag_message.clear();
                    this.new_tag_from.clear();
                    this.active_field = None;
                    this.refresh_soon(cx);
                }
                Err(e) => {
                    this.tag_error = None;
                    notification_center(cx).update(cx, |center, cx| {
                        center.push(
                            Notification::problem(
                                &crate::problems::CREATE_TAG_FAILED,
                                "Could not create the tag.",
                            )
                            .source("source-control")
                            .details(e.clone())
                            .dedupe_key(format!("source-control:create-tag:{e}")),
                            cx,
                        );
                    });
                }
            },
            cx,
        );
    }

    fn delete_tag(&mut self, name: String, cx: &mut Context<Self>) {
        let Some((root, sid, git)) = self.ctx() else {
            return;
        };
        self.dispatch(
            async move { git.delete_tag(root, name, sid).await },
            move |this, res, cx| {
                this.delete_confirm_tag = None;
                if let Err(e) = &res {
                    this.tag_error = Some(e.clone());
                }
                notify_git_err("Delete tag failed", res, cx);
                this.refresh_soon(cx);
            },
            cx,
        );
    }

    fn push_tag(&mut self, name: String, cx: &mut Context<Self>) {
        let Some((root, sid, git)) = self.ctx() else {
            return;
        };
        self.dispatch(
            async move { git.push_tag(root, name, None, sid).await.map(|_| ()) },
            move |this, res, cx| {
                if let Err(e) = &res {
                    this.tag_error = Some(e.clone());
                }
                notify_git_err("Push tag failed", res, cx);
                this.refresh_soon(cx);
            },
            cx,
        );
    }

    pub(crate) fn render_tag_section(
        &self,
        c: Palette,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let Some(state) = &self.state else {
            return div().into_any_element();
        };
        let tags = state.tags.clone();
        let mut wrap = div()
            .flex()
            .flex_col()
            .border_t_1()
            .border_color(c.sidebar_border);

        wrap = wrap.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .h(px(22.0))
                .px(px(8.0))
                .child(
                    disclosure(
                        "git-tags-hdr",
                        SharedString::from(format!("TAGS ({})", tags.len())),
                        self.tags_collapsed,
                        c.muted,
                        c.sidebar_fg,
                    )
                    .text_size(c.text(10.0))
                    .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                        this.tags_collapsed = !this.tags_collapsed;
                        cx.notify();
                    })),
                )
                .child(
                    icon_button_builder("git-tags-new", c, IconName::Plus)
                        .size(ButtonSize::IconXs)
                        .tooltip("New tag")
                        .render()
                        .on_click(cx.listener(|this, _: &ClickEvent, w, cx| {
                            this.new_tag_open = true;
                            this.tags_collapsed = false;
                            this.focus_text_field(Field::TagName, w, cx);
                            cx.notify();
                        })),
                ),
        );

        if self.tags_collapsed {
            return wrap.into_any_element();
        }

        if self.new_tag_open {
            wrap = wrap.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .m(px(6.0))
                    .p(px(6.0))
                    .rounded_sm()
                    .border_1()
                    .border_color(c.sidebar_border)
                    .bg(c.sidebar)
                    .child(self.text_field(
                        "git-tag-name",
                        Field::TagName,
                        "Tag name (required)",
                        c,
                        cx,
                    ))
                    .child(self.text_field(
                        "git-tag-msg",
                        Field::TagMessage,
                        "Message (optional, annotated)",
                        c,
                        cx,
                    ))
                    .child(self.text_field(
                        "git-tag-from",
                        Field::TagFrom,
                        "From (optional, default HEAD)",
                        c,
                        cx,
                    ))
                    .child(
                        div()
                            .flex()
                            .gap(px(4.0))
                            .child(self.tool_btn(
                                "git-tag-create",
                                "Create",
                                c,
                                cx,
                                |this, _w, cx| this.create_tag(cx),
                            ))
                            .child(self.tool_btn(
                                "git-tag-cancel",
                                "Cancel",
                                c,
                                cx,
                                |this, _w, cx| {
                                    this.new_tag_open = false;
                                    this.tag_error = None;
                                    this.active_field = None;
                                    cx.notify();
                                },
                            )),
                    ),
            );
        }

        if tags.is_empty() && !self.new_tag_open {
            wrap = wrap.child(picker_empty("No tags", c));
        }

        if let Some(name) = self.delete_confirm_tag.clone() {
            wrap = wrap.child(self.confirm_bar(
                format!("Delete tag '{name}'?"),
                c,
                vec![
                    ("tdel-yes", "Delete", c.error),
                    ("tdel-no", "Cancel", c.muted),
                ],
                cx,
                move |this, id, cx| {
                    if id == "tdel-yes" {
                        this.delete_tag(name.clone(), cx);
                    } else {
                        this.delete_confirm_tag = None;
                        cx.notify();
                    }
                },
            ));
        }

        for tag in &tags {
            let push_tag = tag.clone();
            let del_tag = tag.clone();
            let trailing = h_stack()
                .gap(px(2.0))
                .child(
                    icon_button_builder(
                        SharedString::from(format!("git-tag-push-{tag}")),
                        c,
                        IconName::ArrowUp,
                    )
                    .size(ButtonSize::IconXs)
                    .tooltip("Push tag")
                    .render()
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, _w, cx| {
                            this.push_tag(push_tag.clone(), cx);
                        },
                    )),
                )
                .child(
                    icon_button_builder(
                        SharedString::from(format!("git-tag-del-{tag}")),
                        c,
                        IconName::Close,
                    )
                    .size(ButtonSize::IconXs)
                    .icon_color(c.error)
                    .render()
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, _w, cx| {
                            this.delete_confirm_tag = Some(del_tag.clone());
                            cx.notify();
                        },
                    )),
                );
            wrap = wrap.child(
                ListItem::new(SharedString::from(format!("git-tag-{tag}")), c)
                    .child(
                        div()
                            .flex_1()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(SharedString::from(tag.clone())),
                    )
                    .trailing(trailing)
                    .extra(move |row| row.h(px(20.0)).text_size(c.text(11.0))),
            );
        }

        wrap.into_any_element()
    }
}
