// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Frame rendering of the explorer view.

use super::*;

impl Focusable for ExplorerView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ExplorerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _span =
            tracing::trace_span!(target: "labonair::perf", "render", view = "explorer_panel")
                .entered();
        let c = Palette::from_theme(self.theme.read(cx));
        let probe = labonair_ui_kit::render_probe::enter("explorer_panel", cx);
        self.confirm_delete.tick(&c.motion);

        let Some(root) = self.model.root.clone() else {
            return div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .px_3()
                .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                .text_color(c.muted)
                .child("No working directory")
                .into_any_element();
        };

        let root_name = root
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| root.to_string_lossy().to_string());

        let (root_icon, color_icons) = {
            let theme = self.theme.read(cx);
            let icon_theme = theme.icon_theme();
            (
                icon_for_path(icon_theme, &root_name, true, false),
                icon_theme.color_icons,
            )
        };
        let show_inline_actions = self.measured_width.is_none_or(|w| w >= px(232.0));

        let mut toolbar = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_1()
            .px_2()
            .py_1()
            .border_b_1()
            .border_color(c.border)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                    .text_color(c.fg)
                    .child(if color_icons {
                        svg_artwork(root_icon)
                            .size(px(15.0))
                            .flex_none()
                            .into_any_element()
                    } else {
                        svg_path(root_icon, c.muted)
                            .size(px(15.0))
                            .into_any_element()
                    })
                    .child(
                        div()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(SharedString::from(root_name)),
                    ),
            )
            .child(
                icon_button_builder("search", c, IconName::MagnifyingGlass)
                    .size(ButtonSize::IconXs)
                    .tooltip("Search")
                    .render()
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.toggle_search(window, cx)
                    })),
            );
        if let Some(follows) = self.host.follows(cx) {
            toolbar =
                toolbar.child(
                    icon_button_builder("explorer-follow", c, IconName::Link)
                        .size(ButtonSize::IconXs)
                        .selected(follows)
                        .tooltip(if follows {
                            "Following this pane's folder — click to stay here"
                        } else {
                            "Staying put — click to follow this pane's folder"
                        })
                        .render()
                        .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                            this.host.toggle_follow(cx)
                        })),
                );
        }

        if show_inline_actions {
            let nf_root = root.clone();
            let nd_root = root.clone();
            let rf_root = root.clone();
            let show_hidden = self.model.show_hidden;
            toolbar = toolbar
                .child(
                    icon_button_builder("explorer-new-file", c, IconName::File)
                        .size(ButtonSize::IconXs)
                        .tooltip("New File")
                        .render()
                        .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                            this.dispatch_command(
                                command_provider::NEW_FILE,
                                serde_json::json!({"dir": path_argument(&nf_root)}),
                                cx,
                            )
                        })),
                )
                .child(
                    icon_button_builder("explorer-new-folder", c, IconName::Folder)
                        .size(ButtonSize::IconXs)
                        .tooltip("New Folder")
                        .render()
                        .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                            this.dispatch_command(
                                command_provider::NEW_FOLDER,
                                serde_json::json!({"dir": path_argument(&nd_root)}),
                                cx,
                            )
                        })),
                )
                .child(
                    icon_button_builder("explorer-refresh", c, IconName::RotateCw)
                        .size(ButtonSize::IconXs)
                        .tooltip("Refresh")
                        .render()
                        .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                            this.dispatch_command(
                                command_provider::REFRESH,
                                serde_json::json!({"root": path_argument(&rf_root)}),
                                cx,
                            )
                        })),
                )
                .child(
                    icon_button_builder(
                        "explorer-toggle-hidden",
                        c,
                        if show_hidden {
                            IconName::EyeOff
                        } else {
                            IconName::Eye
                        },
                    )
                    .size(ButtonSize::IconXs)
                    .tooltip("Toggle Hidden Files")
                    .render()
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, _window, cx| this.toggle_show_hidden(cx),
                    )),
                );
        } else {
            toolbar = toolbar.child(
                icon_button_builder("explorer-overflow", c, IconName::Ellipsis)
                    .size(ButtonSize::IconXs)
                    .tooltip("More")
                    .render()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, ev: &MouseDownEvent, _window, cx| {
                            this.overflow_menu = Some(ev.position);
                            cx.notify();
                        }),
                    ),
            );
        }

        let search = self.render_search(c, window, cx);

        let moves_files = self.moves_files();
        let root_drop = root.clone();
        let root_ext = root.clone();
        let root_over = root.clone();
        let settings = Self::settings(cx);
        let query = self.search_query(cx);
        let searching = !query.is_empty();
        let mut rows = if searching {
            self.search_rows(&query)
        } else {
            self.model.rows()
        };
        if settings.fold_single_child_dirs() && !searching {
            rows = fold_chains(rows);
        }
        let cut_paths: Vec<PathBuf> = self
            .clipboard
            .as_ref()
            .filter(|c| c.op == ClipOp::Cut)
            .map(|c| c.paths.clone())
            .unwrap_or_default();
        let mut data = flatten_rows(
            rows,
            &self.model.expanded,
            &self.selection,
            &cut_paths,
            self.drop_target.as_deref(),
            self.moves_files(),
        );
        // Merge Git / diagnostic decorations + the active-file
        // marker at the presentation boundary (never changes row geometry).
        decorate_rows(
            &mut data,
            self.active_file.as_deref(),
            &self.git_status,
            &self.diagnostics,
        );
        let empty_search = data.is_empty() && searching;
        let view = cx.entity();
        let theme = self.theme.clone();
        let edit_field = self.edit_field.clone();

        // Service a queued active-file reveal now that `data` is
        // final — expand happened in `reveal_active_file`, this just scrolls.
        if let Some(target) = self.pending_reveal.take() {
            if let Some(ix) = reveal_target_index(&data, &target) {
                self.scroll.scroll_to_item(ix, ScrollStrategy::Center);
            }
        }

        // Ancestor rows for the current scroll position, pinned
        // above the virtual list. Independent computation over `data`.
        let indent_guides = settings.indent_guides();
        let sticky: Vec<gpui::AnyElement> = if settings.sticky_ancestors() && !empty_search {
            let row_h: f32 = c.density_tokens().tree_row_height().into();
            let first_visible = if row_h > 0.0 {
                (f32::from(-self.scroll.0.borrow().base_handle.offset().y) / row_h).floor() as usize
            } else {
                0
            };
            sticky_ancestor_indices(&data, first_visible.min(data.len().saturating_sub(1)))
                .into_iter()
                .map(|ix| {
                    explorer_row_element(
                        &data[ix],
                        c,
                        indent_guides,
                        &view,
                        &theme,
                        &edit_field,
                        cx,
                    )
                })
                .collect()
        } else {
            Vec::new()
        };

        let list_body: gpui::AnyElement = if empty_search && !self.search_walking {
            div()
                .px_3()
                .py_2()
                .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                .text_color(c.muted)
                .child("No matches")
                .into_any_element()
        } else {
            // Virtualised: only the visible `[start..end]`
            // window is turned into elements. The closure gets only
            // `&mut Window, &mut App` — handlers go through `view.update(..)`.
            uniform_list("explorer-rows", data.len(), move |range, _win, cx| {
                let _span = tracing::trace_span!(
                    target: "labonair::perf",
                    "explorer_viewport_build",
                    built = range.len(),
                    total = data.len()
                )
                .entered();
                range
                    .map(|i| {
                        explorer_row_element(
                            &data[i],
                            c,
                            indent_guides,
                            &view,
                            &theme,
                            &edit_field,
                            cx,
                        )
                    })
                    .collect::<Vec<_>>()
            })
            .track_scroll(self.scroll.clone())
            .flex_1()
            .into_any_element()
        };

        // Transient in-panel progress hint while the bounded FS
        // walk runs (walk is off-thread — see `spawn_search_walk`).
        let walk_hint = self.search_walking.then(|| {
            div()
                .px_3()
                .py_1()
                .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                .text_color(c.muted)
                .child("Searching project\u{2026}")
        });

        // Sticky ancestor strip with a subtle bottom boundary.
        let sticky_strip = (!sticky.is_empty()).then(|| {
            div()
                .flex()
                .flex_col()
                .bg(c.bg)
                .border_b_1()
                .border_color(c.border)
                .children(sticky)
        });

        let list = div()
            .id("explorer-list")
            .flex_1()
            .flex()
            .flex_col()
            .min_h_0()
            .children(sticky_strip)
            .children(walk_hint)
            .when(moves_files, |list| {
                list.on_drag_move(cx.listener(
                    move |this, _: &gpui::DragMoveEvent<DraggedPaths>, _w, cx| {
                        // Empty space / non-folder rows → drop into the root.
                        if this.drop_target.as_deref() != Some(root_over.as_path()) {
                            this.drop_target = Some(root_over.clone());
                            cx.notify();
                        }
                    },
                ))
                .on_drop(cx.listener(move |this, d: &DraggedPaths, _w, cx| {
                    this.drop_move(d.paths.clone(), root_drop.clone(), cx);
                }))
                .on_drop(cx.listener(move |this, d: &ExternalPaths, _w, cx| {
                    this.drop_external(d.paths().to_vec(), root_ext.clone(), cx);
                }))
            })
            .child(list_body);

        let mut container = div()
            .id("explorer")
            .track_focus(&self.focus)
            .relative()
            .flex_1()
            .flex()
            .flex_col()
            .text_color(c.fg)
            .on_key_down(cx.listener(Self::on_key))
            .child({
                let probe = cx.weak_entity();
                canvas(
                    move |bounds, _window, cx| {
                        let _ = probe.update(cx, |this, cx| {
                            if this.measured_width != Some(bounds.size.width) {
                                this.measured_width = Some(bounds.size.width);
                                cx.notify();
                            }
                        });
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full()
            })
            .child(toolbar)
            .children(search)
            .children(self.render_clip_banner(c, cx))
            .child(list);

        if let Some((target, pos)) = self.context_menu.clone() {
            container = container.child(self.render_context_menu(target, pos, c, cx));
        }
        if let Some(pos) = self.overflow_menu {
            container = container.child(self.render_overflow_menu(pos, root.clone(), cx));
        }
        if let Some((target, closing)) = self
            .confirm_delete
            .mounted()
            .map(|(path, closing)| (path.clone(), closing))
        {
            container = container.child(self.render_delete_confirm(target, closing, c, cx));
        }

        container.children(probe).into_any_element()
    }
}
