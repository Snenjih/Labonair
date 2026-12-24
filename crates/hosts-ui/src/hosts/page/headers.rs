// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! List and detail page headers and the save badge.

use super::*;

impl HostManagerView {
    pub(super) fn render_list_header(
        &mut self,
        p: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let hosts_mode = self.mode == PageMode::Hosts;
        if self.search_hint_mode != self.mode {
            self.search_hint_mode = self.mode;
            if let Some(input) = self.search_input.clone() {
                input.update(cx, |state, cx| {
                    state.set_placeholder(
                        if hosts_mode {
                            "Find a host or type user@hostname\u{2026}"
                        } else {
                            "Find a credential\u{2026}"
                        },
                        window,
                        cx,
                    )
                });
            }
        }
        let search_focused = self.search_input_focused;
        let clear_button = (!self.search.is_empty()).then(|| {
            search_clear_button(
                "host-search-clear",
                *p,
                cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.search.clear();
                    if let Some(input) = this.search_input.clone() {
                        input.update(cx, |state, cx| state.set_value(String::new(), window, cx));
                    }
                    cx.notify();
                }),
            )
            .into_any_element()
        });
        // `ensure_search_input` runs at the top of `render`; no input means no field.
        let search = self.search_input.as_ref().map(|input| {
            search_field(
                "host-search",
                *p,
                search_focused,
                search_input(input, *p),
                clear_button,
            )
            .flex_1()
            .min_w_0()
            .key_context("HostSearch")
            .on_key_down(cx.listener(Self::on_search_key))
        });

        let mode = self.segmented(
            "hosts-mode",
            if hosts_mode { "hosts" } else { "credentials" },
            [("hosts", "Hosts"), ("credentials", "Credentials")],
            p,
            |this, key, cx| {
                this.mode = if key == "credentials" {
                    PageMode::Credentials
                } else {
                    PageMode::Hosts
                };
                cx.notify();
            },
            cx,
        );

        let primary = icon_button_builder("hosts-new", *p, IconName::Plus)
            .variant(ButtonVariant::Filled)
            .size(ButtonSize::Sm)
            .label(if hosts_mode {
                "New Host"
            } else {
                "New Credential"
            })
            .render()
            .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                if hosts_mode {
                    this.new_host(cx);
                } else {
                    this.new_credential(None, cx);
                }
            }));

        let more = hosts_mode.then(|| {
            icon_button_builder("hosts-more", *p, IconName::Ellipsis)
                .variant(ButtonVariant::Subtle)
                .size(ButtonSize::IconSm)
                .shape(IconButtonShape::Square)
                .tooltip("Import / Export")
                .render()
                .on_click(cx.listener(|this, ev: &ClickEvent, _w, cx| {
                    this.more_menu = Some(ev.position());
                    cx.notify();
                }))
        });

        let filters = if hosts_mode {
            let group_chips = self.render_group_chips(p, cx);
            let new_group = match self.group_draft.as_ref() {
                Some(draft) => div()
                    .track_focus(&self.group_focus)
                    .key_context("GroupDraft")
                    .on_key_down(cx.listener(Self::on_group_key))
                    .px_2()
                    .py_0p5()
                    .rounded(px(p.radius.md))
                    .bg(p.field_bg)
                    .border_1()
                    .border_color(p.field_ring)
                    .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                    .text_color(p.fg)
                    .flex()
                    .items_center()
                    .child(SharedString::from(draft.clone()))
                    .when(
                        self.focused_region == Some(FocusRegion::Group)
                            && self.blink.read(cx).visible(),
                        |el| el.child(caret(p.fg, 12.0)),
                    )
                    .into_any_element(),
                None => icon_button_builder("new-group", *p, IconName::Plus)
                    .size(ButtonSize::Xs)
                    .label("Group")
                    .render()
                    .on_click(cx.listener(|this, _: &ClickEvent, w, cx| {
                        this.group_draft = Some(String::new());
                        w.focus(&this.group_focus);
                        cx.notify();
                    }))
                    .into_any_element(),
            };
            let sort_options: Vec<SelectOption> = vec![
                ("last".into(), "Last connected".into()),
                ("asc".into(), "Name A \u{2192} Z".into()),
                ("desc".into(), "Name Z \u{2192} A".into()),
            ];
            let sort_selected = match self.sort {
                HostSort::LastConnected => "last",
                HostSort::NameAsc => "asc",
                HostSort::NameDesc => "desc",
            };
            let sort = icon_button_builder("sort-cycle", *p, IconName::ChevronUpDown)
                .size(ButtonSize::Xs)
                .label(format!("Sort: {}", self.sort.label()))
                .render()
                .on_click(cx.listener(move |this, ev: &ClickEvent, _w, cx| {
                    this.dropdown_list.reset(sort_options.len());
                    this.dropdown = Some(Dropdown {
                        kind: DropdownKind::Sort,
                        at: below_trigger(ev.position()),
                        options: sort_options.clone(),
                        selected: sort_selected.to_string(),
                    });
                    cx.notify();
                }));
            h_stack()
                .items_center()
                .gap(p.space(8.0))
                .child(div().flex_1().min_w_0().child(group_chips))
                .child(new_group)
                .child(sort)
                .into_any_element()
        } else {
            let selected = match self.cred_filter {
                None => "all",
                Some(true) => "key",
                Some(false) => "password",
            };
            self.segmented(
                "cred-filter",
                selected,
                [
                    ("all", "All"),
                    ("key", "SSH Keys"),
                    ("password", "Passwords"),
                ],
                p,
                |this, key, cx| {
                    this.cred_filter = match key {
                        "key" => Some(true),
                        "password" => Some(false),
                        _ => None,
                    };
                    cx.notify();
                },
                cx,
            )
            .into_any_element()
        };

        v_stack()
            .flex_shrink_0()
            .gap(p.space(10.0))
            .px(p.space(PAGE_PAD))
            .pt(p.space(8.0))
            .pb(p.space(14.0))
            .child(
                h_stack()
                    .items_center()
                    .gap(p.space(8.0))
                    .children(search)
                    .child(mode)
                    .children(more)
                    .child(primary),
            )
            .child(filters)
            .into_any_element()
    }

    /// Back arrow, avatar, title, save badge and host actions.
    pub(super) fn render_detail_header(
        &mut self,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let back = icon_button_builder("hosts-back", *p, IconName::ArrowLeft)
            .variant(ButtonVariant::Subtle)
            .size(ButtonSize::IconSm)
            .shape(IconButtonShape::Square)
            .tooltip(if self.mode == PageMode::Hosts {
                "Back to hosts"
            } else {
                "Back to credentials"
            })
            .render()
            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| this.close_detail(cx)));

        let (icon, title, caption, host_id): (IconName, String, String, Option<String>) =
            if let Some(form) = self.form.as_ref() {
                let title = if form.name.trim().is_empty() {
                    if form.address.trim().is_empty() {
                        "New host".to_string()
                    } else {
                        form.address.trim().to_string()
                    }
                } else {
                    form.name.trim().to_string()
                };
                let caption = if form.editing_id.is_none() {
                    "Saved once it has an address".to_string()
                } else {
                    format!(
                        "{}@{}:{}",
                        form.username.trim(),
                        form.address.trim(),
                        form.port.trim()
                    )
                };
                (
                    host_icon(form.icon.as_deref()),
                    title,
                    caption,
                    form.editing_id.clone(),
                )
            } else if let Some(form) = self.cred_form.as_ref() {
                let title = if form.name.trim().is_empty() {
                    "New credential".to_string()
                } else {
                    form.name.trim().to_string()
                };
                let caption = if form.editing_id.is_none() {
                    "Saved once it has a name".to_string()
                } else if form.is_key {
                    "SSH key credential".to_string()
                } else {
                    "Password credential".to_string()
                };
                (
                    if form.is_key {
                        IconName::FileLock
                    } else {
                        IconName::Lock
                    },
                    title,
                    caption,
                    None,
                )
            } else {
                return div().into_any_element();
            };

        let is_host = self.form.is_some();
        let avatar_el = if is_host {
            let tile = avatar(p, icon, 36.0);
            div()
                .id("host-icon")
                .cursor_pointer()
                .child(tile)
                .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                    this.icon_picker_open = !this.icon_picker_open;
                    cx.notify();
                }))
                .into_any_element()
        } else {
            avatar(p, icon, 36.0).into_any_element()
        };

        let actions = host_id.map(|id| {
            let (id_ssh, id_sftp, id_menu) = (id.clone(), id.clone(), id);
            h_stack()
                .items_center()
                .gap(p.space(6.0))
                .child(
                    button("hd-test", *p, ButtonVariant::Outlined, ButtonSize::Xs)
                        .child("Test")
                        .on_click(
                            cx.listener(|this, _: &ClickEvent, _w, cx| this.test_connection(cx)),
                        ),
                )
                .child(
                    button("hd-sftp", *p, ButtonVariant::Outlined, ButtonSize::Xs)
                        .child("SFTP")
                        .on_click(cx.listener(move |_this, _: &ClickEvent, _w, cx| {
                            dispatch_host_open_command(id_sftp.clone(), true, cx);
                        })),
                )
                .child(
                    button("hd-connect", *p, ButtonVariant::Filled, ButtonSize::Xs)
                        .child("Connect")
                        .on_click(cx.listener(move |_this, _: &ClickEvent, _w, cx| {
                            dispatch_host_open_command(id_ssh.clone(), false, cx);
                        })),
                )
                .child(
                    icon_button_builder("hd-more", *p, IconName::Ellipsis)
                        .variant(ButtonVariant::Subtle)
                        .size(ButtonSize::IconSm)
                        .shape(IconButtonShape::Square)
                        .tooltip("More")
                        .render()
                        .on_click(cx.listener(move |this, ev: &ClickEvent, _w, cx| {
                            this.host_menu = Some((id_menu.clone(), ev.position()));
                            cx.notify();
                        })),
                )
        });

        h_stack()
            .flex_shrink_0()
            .items_center()
            .gap(p.space(12.0))
            .px(p.space(PAGE_PAD))
            .pt(p.space(8.0))
            .pb(p.space(14.0))
            .child(back)
            .child(avatar_el)
            .child(
                v_stack()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(p.control_space(15.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(p.fg)
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(SharedString::from(title)),
                    )
                    .child(
                        div()
                            .text_size(p.control_space(12.0))
                            .text_color(p.muted)
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(SharedString::from(caption)),
                    ),
            )
            .children(self.render_save_badge(p))
            .children(actions)
            .into_any_element()
    }

    /// The autosave status: quiet while pending, a gentle fade-in on "Saved".
    pub(super) fn render_save_badge(&self, p: &Palette) -> Option<AnyElement> {
        let (icon, color, label) = match self.save_state {
            SaveState::Idle => return None,
            SaveState::Pending => (IconName::Circle, p.muted, "Unsaved changes"),
            SaveState::Saving => (IconName::LoadCircle, p.muted, "Saving\u{2026}"),
            SaveState::Saved => (IconName::Check, p.success, "Saved"),
            SaveState::Error => (IconName::Warning, p.error, "Save failed"),
        };
        let badge = h_stack()
            .items_center()
            .gap(p.space(5.0))
            .text_size(p.control_space(12.0))
            .text_color(color)
            .child(icon.svg(color).size(px(12.0)))
            .child(label);
        Some(
            badge
                .motion_fade_in(
                    SharedString::from(format!("save-{:?}-{}", self.save_state, self.saved_gen)),
                    *p,
                )
                .into_any_element(),
        )
    }
}
