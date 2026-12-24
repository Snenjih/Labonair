// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Area navigation sidebar.

use super::*;

impl SettingsView {
    /// Render one category row (icon tile, label, optional disclosure) plus
    /// its section scroll anchors. Selection is the shared sunken fill with a
    /// semibold label; the whole row is keyboard focusable.
    pub(super) fn render_area_navigation(
        &mut self,
        i: usize,
        page_key: &'static str,
        page_title: &'static str,
        c: &Palette,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let is_active = i == self.active_area;
        // While searching, only categories with hits are open and only their
        // matching sections are listed; `expanded_areas` is left untouched so
        // clearing the query restores the previous tree.
        let searching = !self.search.trim().is_empty();
        let expanded = if searching {
            self.search_results.iter().any(|row| row.page_index == i)
        } else {
            self.expanded_areas.contains(&i)
        };
        let mut sections = self.section_labels_for_area(i);
        if searching {
            sections.retain(|label| {
                self.search_results
                    .iter()
                    .any(|row| row.page_index == i && row.section.unwrap_or("Other") == *label)
            });
        }
        let has_sections = !sections.is_empty();
        let view = cx.entity();
        let target = NavigationTarget::area(i);
        let focus_handle = self.navigation_focus_handle(target, cx);
        let ring = c.ring;
        let palette = *c;
        let mut row = ListItem::new(
            SharedString::from(format!("settings-area-{}", page_key)),
            *c,
        )
        .selected(is_active)
        .child(category_icon(*c, CategoryIcon::for_page(page_key)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .child(page_title),
        )
        .on_click({
            let view = view.clone();
            let focus_handle = focus_handle.clone();
            move |_event, window, app| {
                window.focus(&focus_handle);
                view.update(app, |this, cx| this.go_to_area(i, cx));
            }
        })
        .extra({
            let view = view.clone();
            let focus_handle = focus_handle.clone();
            move |element| {
                element
                    .h(palette.control_space(32.0))
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .tab_index(0)
                    .focus(move |style| style.border_color(ring))
                    .track_focus(&focus_handle)
                    .on_key_down(move |event: &KeyDownEvent, window, app| {
                        view.update(app, |this, cx| {
                            if this.handle_navigation_key(
                                target,
                                event.keystroke.key.as_str(),
                                window,
                                cx,
                            ) {
                                cx.stop_propagation();
                            }
                        });
                    })
            }
        });
        if has_sections {
            let chevron = if expanded {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            };
            row = row.trailing(
                icon_button_builder(
                    SharedString::from(format!("settings-disclose-{page_key}")),
                    palette,
                    chevron,
                )
                .size(ButtonSize::IconXxs)
                .render()
                .on_click({
                    let view = view.clone();
                    move |_event, _window, app| {
                        view.update(app, |this, cx| this.toggle_area_expanded(i, cx));
                        app.stop_propagation();
                    }
                }),
            );
        }

        let sub = if expanded && has_sections {
            let mut section_rows = Vec::new();
            for label in sections {
                let target = NavigationTarget::section(i, label);
                let focus_handle = self.navigation_focus_handle(target, cx);
                let view = cx.entity();
                let click_view = view.clone();
                section_rows.push(
                    ListItem::new(
                        SharedString::from(format!("settings-section-{i}-{label}")),
                        *c,
                    )
                    .child(div().text_size(palette.control_space(12.0)).child(label))
                    .on_click({
                        let focus_handle = focus_handle.clone();
                        move |_event, window, app| {
                            window.focus(&focus_handle);
                            click_view.update(app, |this, cx| this.go_to_section(i, label, cx));
                        }
                    })
                    .extra({
                        let view = view.clone();
                        move |element| {
                            element
                                .pl(palette.control_space(19.0))
                                .min_h(palette.control_space(24.0))
                                .text_color(palette.muted)
                                .border_1()
                                .border_color(gpui::transparent_black())
                                .tab_index(0)
                                .focus(move |style| style.border_color(ring))
                                .track_focus(&focus_handle)
                                .on_key_down(move |event: &KeyDownEvent, window, app| {
                                    view.update(app, |this, cx| {
                                        if this.handle_navigation_key(
                                            target,
                                            event.keystroke.key.as_str(),
                                            window,
                                            cx,
                                        ) {
                                            cx.stop_propagation();
                                        }
                                    });
                                })
                        }
                    }),
                );
            }
            Some(
                v_stack()
                    .gap(c.space(1.0))
                    .mb(c.space(4.0))
                    .ml(palette.control_space(18.0))
                    .border_l_1()
                    .border_color(c.border)
                    .children(section_rows),
            )
        } else {
            None
        };

        v_stack().child(row).children(sub).into_any_element()
    }
}
