// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Header with history, title, scope selector and JSON action.

use super::*;

impl SettingsView {
    /// Header: back/forward through visited pages, the page title, then the
    /// scope selector and the one JSON action at the right edge. The left edge
    /// is padded clear of the OS traffic lights; there is no in-window close
    /// button (`docs/settings.md`).
    pub(crate) fn render_header(&self, c: &Palette, cx: &mut Context<Self>) -> gpui::AnyElement {
        let page = &self.pages[self.active_area];
        let title = match self.active_subpage {
            Some(i) => format!("{} \u{203A} {}", page.title, page.sub_pages[i].title),
            None => page.title.to_string(),
        };
        let view = cx.entity();
        let step = move |label: &'static str, enabled: bool, direction: isize| {
            let view = view.clone();
            if enabled {
                NavStep::new(label, move |_, cx| {
                    view.update(cx, |this, cx| this.step_visited(direction, cx));
                })
            } else {
                NavStep::disabled(label)
            }
        };
        let history = NavPill::new(
            "settings-history",
            *c,
            step("Back", self.can_go_back(), -1),
            step("Forward", self.can_go_forward(), 1),
        );
        let up: Option<gpui::AnyElement> = self.active_subpage.map(|_| {
            icon_button_builder("settings-back", *c, IconName::ArrowUp)
                .variant(ButtonVariant::Subtle)
                .size(ButtonSize::IconXs)
                .shape(IconButtonShape::Square)
                .tooltip("Back to settings category")
                .render()
                .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                    this.go_back_to_main_page(cx);
                }))
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, _w, cx| {
                    if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                        this.go_back_to_main_page(cx);
                        cx.stop_propagation();
                    }
                }))
                .into_any_element()
        });
        let has_project = cx
            .try_global::<SettingsStore>()
            .is_some_and(|store| store.project_root().is_some());
        let scope_segments = if has_project {
            segmented_control("settings-scope", *c, self.scope.token())
                .segment("user", "User")
                .segment("project", "Project")
        } else {
            segmented_control("settings-scope", *c, self.scope.token()).segment("user", "User")
        };
        let view = cx.entity();
        let scope_control = scope_segments
            .variant(SegmentVariant::Outline)
            .size(SegmentSize::Sm)
            .on_select(move |key, _window, app| {
                if let Some(scope) = SettingsScope::from_token(key.as_ref()) {
                    view.update(app, |this, cx| this.set_scope(scope, cx));
                }
            });
        let scope = self.scope;
        let json_label = match scope {
            SettingsScope::User => "Edit in config.json",
            SettingsScope::Project => "Edit in project settings.json",
        };
        let left = h_stack()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(c.space(8.0))
            .child(history)
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .pl(c.space(4.0))
                    .text_size(c.control_space(15.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(c.fg)
                    .child(SharedString::from(title)),
            )
            .children(up);

        div()
            .h(c.space(52.0))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_between()
            .gap(c.space(12.0))
            .pl(c.space(24.0))
            .pr(c.space(24.0))
            .child(left)
            .child(
                h_stack()
                    .items_center()
                    .gap(c.space(8.0))
                    .child(scope_control)
                    .child(
                        // `button()` (`Outline`/`Xs`) — the one header action.
                        button(
                            "settings-open-json",
                            *c,
                            ButtonVariant::Outlined,
                            ButtonSize::Sm,
                        )
                        .tab_index(0)
                        .focus(|style| style.border_1().border_color(c.ring))
                        .child(json_label)
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.services
                                .open_settings_file(this.scope.file_target(), window, cx);
                        }))
                        .on_key_down(cx.listener(
                            move |this, event: &KeyDownEvent, window, cx| {
                                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                                    this.services.open_settings_file(
                                        this.scope.file_target(),
                                        window,
                                        cx,
                                    );
                                    cx.stop_propagation();
                                }
                            },
                        )),
                    ),
            )
            .into_any_element()
    }
}
