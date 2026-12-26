// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Frame, toolbar, commit header and empty state of the project diff.

use super::*;

impl Focusable for ProjectDiffView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ProjectDiffView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _span = tracing::trace_span!(
            target: "labonair::perf",
            "render",
            view = "project_diff",
            files = self.doc.files.len()
        )
        .entered();
        let theme = self.theme.read(cx);
        let font = theme.buffer_font();
        let palette = Palette::from_theme(theme);
        let syntax = EditorPalette::resolve(theme.editor_theme(), theme);
        let diff = theme.diff_hunk_colors();
        let surface = theme.diff_surface();
        let font_px = theme.buffer_font_size();
        let icon_theme = theme.icon_theme().clone();
        let view = cx.entity();
        let settings = EditorSettings::try_get(cx);
        let word_diff = settings.is_none_or(|s| s.git_word_diff());
        let staged_hollow = settings.is_none_or(|s| s.diff_staged_hollow());
        let show_stage_restore = settings.is_none_or(|s| s.diff_show_stage_restore_buttons());
        let line_h = theme.line_height_px(FontRole::Editor, font_px);

        let mut sticky: Option<gpui::AnyElement> = None;
        let body: gpui::AnyElement = if self.rows.is_empty() {
            self.render_empty(palette, cx).into_any_element()
        } else {
            let ctx = Rc::new(RowCtx {
                palette,
                syntax,
                diff,
                surface,
                line_h,
                font_px,
                expand_lines: self.expand_lines,
                doc: self.doc.clone(),
                rows: self.rows.clone(),
                folded: self.folded.clone(),
                cursor: self.cursor,
                confirm_restore: self.confirm_restore,
                busy: self.busy,
                selection: self.selection.map(|(a, b)| (a.min(b), a.max(b))),
                word_diff,
                can_stage: self.supports_staging(),
                staged_hollow,
                show_stage_restore,
                can_restore: !matches!(self.source, DiffSource::Staged),
                icon_theme,
                view: view.clone(),
            });
            // Re-render when scrolling moves a different file under the top edge.
            let scroll_view = view.clone();
            self.list.set_scroll_handler(move |event, _window, cx| {
                scroll_view.update(cx, |this, cx| {
                    let owner = sticky_file(&this.rows, event.visible_range.start);
                    if owner != this.sticky {
                        this.sticky = owner;
                        cx.notify();
                    }
                });
            });
            sticky = sticky_file(&self.rows, self.list.logical_scroll_top().item_ix).map(|file| {
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .bg(surface.code.alpha(1.0))
                    .shadow(palette.row_shadow())
                    .font(font.clone())
                    .text_size(px(font_px))
                    .child(render_file_header(&ctx, file, self.rows.len() + file, cx))
                    .into_any_element()
            });
            let ctx = ctx.clone();
            // The font goes on the wrapper: a `List` only applies its own text
            // style to its container, never to the rows it renders.
            div()
                .size_full()
                .font(font.clone())
                .text_size(px(font_px))
                .child(
                    list(self.list.clone(), move |ix, _window, cx| {
                        render_row(&ctx, ix, cx)
                    })
                    .with_sizing_behavior(ListSizingBehavior::Auto)
                    .size_full(),
                )
                .into_any_element()
        };

        // Width probe: the split suspends below `min_split_columns` columns.
        let probe_view = view.clone();
        let last_width = self.last_width;
        let probe = canvas(
            move |bounds, window, cx| {
                let width: f32 = bounds.size.width.into();
                if last_width == Some(width) {
                    return;
                }
                let font_size = px(font_px);
                let text_system = window.text_system().clone();
                let font_id = text_system.resolve_font(&font);
                let em: f32 = text_system
                    .em_advance(font_id, font_size)
                    .unwrap_or(font_size)
                    .into();
                let view = probe_view.clone();
                window.defer(cx, move |_window, cx| {
                    view.update(cx, |this, cx| this.width_changed(width, em, cx));
                });
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();

        div()
            .key_context("Diff")
            .track_focus(&self.focus)
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, window, _cx| window.focus(&this.focus)),
            )
            .flex()
            .flex_col()
            .size_full()
            .bg(surface.code)
            .text_color(palette.fg)
            .children(self.render_base_menu(palette, cx))
            .children(self.render_commit_header(palette))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(body)
                    .children(sticky)
                    .child(probe),
            )
    }
}

impl ProjectDiffView {
    /// Author, date, SHA copy button and the message.
    pub(super) fn render_commit_header(&self, palette: Palette) -> Option<gpui::Div> {
        let header = self.commit_header.as_ref()?;
        let (subject, body) = header
            .message
            .split_once('\n')
            .map_or((header.message.as_str(), ""), |(s, b)| (s, b.trim()));
        let when = chrono::DateTime::from_timestamp(header.timestamp, 0)
            .map(|t| {
                t.with_timezone(&chrono::Local)
                    .format("%b %-d, %Y %H:%M")
                    .to_string()
            })
            .unwrap_or_default();
        let short: String = header.hash.chars().take(8).collect();
        let hash = header.hash.clone();
        Some(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .gap(px(4.0))
                .px(px(12.0))
                .py(px(8.0))
                .border_b_1()
                .border_color(palette.border)
                .bg(palette.card)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .text_size(palette.text(13.0))
                                .child(SharedString::from(subject.to_string())),
                        )
                        .child(div().flex_1())
                        .child(
                            button(
                                "pd-copy-sha",
                                palette,
                                ButtonVariant::Outlined,
                                ButtonSize::Xs,
                            )
                            .child(SharedString::from(short))
                            .tooltip(|window, cx| Tooltip::new("Copy Commit SHA").build(window, cx))
                            .on_click(move |_: &ClickEvent, _w, cx| {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                    hash.clone(),
                                ));
                            }),
                        ),
                )
                .child(
                    div()
                        .text_size(palette.text(11.0))
                        .text_color(palette.muted)
                        .child(SharedString::from(format!(
                            "{} <{}> \u{b7} {when}",
                            header.author_name, header.author_email
                        ))),
                )
                .when(!body.is_empty(), |d| {
                    d.child(
                        div()
                            .text_size(palette.text(12.0))
                            .max_h(px(120.0))
                            .overflow_hidden()
                            .child(SharedString::from(body.to_string())),
                    )
                }),
        )
    }

    /// The "Base" branch picker popover of a Since diff.
    pub(super) fn render_base_menu(
        &self,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let anchor = self.base_menu?;
        let view = cx.entity();
        let items: Vec<MenuItem> =
            self.branch_names
                .iter()
                .enumerate()
                .map(|(i, name)| {
                    let (view, name) = (view.clone(), name.clone());
                    MenuItem::new(format!("pd-base-{i}"), SharedString::from(name.clone()))
                        .on_click(move |_: &ClickEvent, _w: &mut Window, cx: &mut App| {
                            view.update(cx, |this, cx| this.set_base(name.clone(), cx));
                        })
                })
                .collect();
        let close = view.clone();
        Some(context_menu(
            anchor,
            palette,
            move |_w, cx| {
                close.update(cx, |this, cx| {
                    this.base_menu = None;
                    cx.notify();
                })
            },
            items,
        ))
    }

    pub(super) fn render_empty(
        &self,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(8.0))
            .text_size(labonair_ui_kit::ui_text(cx, 13.0))
            .text_color(palette.muted)
            .when(self.loading, |d| {
                d.child(
                    IconName::LoadCircle
                        .svg(palette.accent)
                        .size(px(20.0))
                        .with_animation(
                            "pd-loading-spinner",
                            Animation::new(Duration::from_secs(2)).repeat(),
                            |svg, delta| {
                                svg.with_transformation(Transformation::rotate(percentage(delta)))
                            },
                        ),
                )
                .child(SharedString::from("Loading changes\u{2026}"))
            })
            .when(!self.loading, |d| {
                d.child(SharedString::from(self.empty_label())).child(
                    button(
                        "pd-empty-close",
                        palette,
                        ButtonVariant::Outlined,
                        ButtonSize::Xs,
                    )
                    .child(SharedString::from("Close"))
                    .on_click(cx.listener(
                        |this, _: &ClickEvent, window, cx| {
                            if let Some(f) = this.on_close.clone() {
                                f(window, cx);
                            }
                        },
                    )),
                )
            })
    }

    /// The header title: what is being compared, named by kind, hash or
    /// branches and subject, with the full text in a tooltip.
    fn render_title(&self, c: Palette) -> gpui::AnyElement {
        let parts = self.title_parts();
        let full = SharedString::from(parts.plain());
        let badge = |text: &'static str| {
            div()
                .flex_none()
                .px(px(6.0))
                .rounded_sm()
                .bg(c.muted_bg)
                .text_size(c.text(10.5))
                .text_color(c.muted)
                .child(SharedString::from(text))
        };
        let chip = |text: String| {
            div()
                .min_w_0()
                .flex_shrink()
                .truncate()
                .px(px(6.0))
                .rounded_sm()
                .bg(c.accent.opacity(0.14))
                .text_color(c.accent)
                .child(SharedString::from(text))
        };
        let row = div()
            .id("pd-title")
            .flex()
            .items_center()
            .gap(px(6.0))
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap();
        let row = match parts {
            TitleParts::Revision {
                kind,
                short,
                subject,
            } => row
                .child(badge(kind))
                .child(div().flex_none().child(chip(short)))
                .when(!subject.is_empty(), |row| {
                    row.child(
                        div()
                            .min_w_0()
                            .flex_shrink()
                            .truncate()
                            .text_color(c.fg)
                            .child(SharedString::from(subject)),
                    )
                }),
            TitleParts::Branches { base, head } => row
                .child(badge("Branch"))
                .child(chip(base))
                .child(IconName::ArrowRight.svg(c.muted).size(px(12.0)).flex_none())
                .child(chip(head)),
            TitleParts::Plain(text) => row
                .text_color(c.muted)
                .child(div().min_w_0().truncate().child(SharedString::from(text))),
        };
        row.tooltip(move |window, cx| labonair_ui_kit::Tooltip::new(full.clone()).build(window, cx))
            .into_any_element()
    }

    /// The diff's entries in its pane header.
    pub fn pane_header(&mut self, cx: &mut Context<Self>) -> HeaderContribution {
        let c = Palette::from_theme(self.theme.read(cx));
        let (added, removed) = self.doc.totals();
        let has_hunks = !self.doc.hunk_ids().is_empty();
        let can_stage = self.supports_staging();
        let cursor_stage = self
            .cursor
            .and_then(|id| self.doc.hunk(id))
            .map(|h| h.stage);
        let has_unstaged = self.doc.has_stage(HunkStage::Unstaged);
        let has_staged = self.doc.has_stage(HunkStage::Staged);
        // "Unstage All" replaces "Stage All" once everything is staged.
        let show_unstage_all = match self.source {
            DiffSource::Staged => true,
            DiffSource::Unstaged => false,
            _ => has_staged && !has_unstaged,
        };
        let style = self.style;
        let suspended = style == DiffStyle::Split && self.too_narrow_for_split;
        let view = cx.entity();
        let run = |f: fn(&mut Self, &mut Context<Self>)| {
            let view = view.clone();
            move |_: gpui::Point<gpui::Pixels>, _: &mut Window, cx: &mut App| {
                view.update(cx, f);
            }
        };

        let mut header = HeaderContribution {
            detail: Some(self.render_title(c)),
            items: Vec::new(),
        };
        if let DiffSource::Since { base } = &self.source {
            let view = view.clone();
            header.action(
                HeaderAction::label(
                    "base",
                    format!("Base: {base}"),
                    "Change base branch",
                    move |at, _, cx| {
                        view.update(cx, |this, cx| {
                            this.base_menu = Some(at);
                            cx.notify();
                        });
                    },
                )
                .opens_menu(),
            );
        }
        if self.last_restore.is_some() {
            header.action(
                HeaderAction::label(
                    "undo-restore",
                    "Undo Restore",
                    "Bring back the hunk you just restored",
                    run(|this, cx| this.undo_restore(cx)),
                )
                .disabled(self.busy),
            );
        }
        if self.is_solo() {
            header.action(HeaderAction::label(
                "full-file",
                if self.show_full_file {
                    "Show Changes Only"
                } else {
                    "Show Full File"
                },
                "Toggle between the whole file and only the changes",
                run(|this, cx| this.toggle_full_file(cx)),
            ));
        }
        if !can_stage {
            header.status("read-only");
        }
        if !self.doc.is_empty() {
            header.status(diff_stat(added, removed, c));
        }
        header.action(
            HeaderAction::icon(
                "prev-hunk",
                IconName::ArrowUp,
                "Go to Previous Hunk",
                run(|this, cx| this.go_to_hunk(false, cx)),
            )
            .disabled(!has_hunks),
        );
        header.action(
            HeaderAction::icon(
                "next-hunk",
                IconName::ArrowDown,
                "Go to Next Hunk",
                run(|this, cx| this.go_to_hunk(true, cx)),
            )
            .disabled(!has_hunks),
        );
        if can_stage {
            if !matches!(self.source, DiffSource::Staged) {
                header.action(
                    HeaderAction::label(
                        "stage",
                        "Stage",
                        "Stage and Go to Next Hunk",
                        run(|this, cx| this.apply_cursor_and_next(HunkStage::Unstaged, cx)),
                    )
                    .disabled(cursor_stage != Some(HunkStage::Unstaged) || self.busy),
                );
            }
            if !matches!(self.source, DiffSource::Unstaged) {
                header.action(
                    HeaderAction::label(
                        "unstage",
                        "Unstage",
                        "Unstage and Go to Next Hunk",
                        run(|this, cx| this.apply_cursor_and_next(HunkStage::Staged, cx)),
                    )
                    .disabled(cursor_stage != Some(HunkStage::Staged) || self.busy),
                );
            }
            header.action(if show_unstage_all {
                HeaderAction::label(
                    "unstage-all",
                    "Unstage All",
                    "Unstage All Changes",
                    run(|this, cx| this.stage_all(false, cx)),
                )
                .disabled(!has_staged || self.busy)
            } else {
                HeaderAction::label(
                    "stage-all",
                    "Stage All",
                    "Stage All Changes",
                    run(|this, cx| this.stage_all(true, cx)),
                )
                .disabled(!has_unstaged || self.busy)
            });
            let view = view.clone();
            header.action(HeaderAction::label(
                "commit",
                "Commit",
                "Commit",
                move |_, window, cx| {
                    if let Some(commit) = view.read(cx).on_commit.clone() {
                        commit(window, cx);
                    }
                },
            ));
        }
        header.action(
            HeaderAction::icon(
                "unified",
                IconName::DiffUnified,
                "Unified",
                run(|this, cx| this.set_style(DiffStyle::Unified, cx)),
            )
            .selected(style == DiffStyle::Unified),
        );
        header.action(
            HeaderAction::icon(
                "split-style",
                if suspended {
                    IconName::DiffSplitAuto
                } else {
                    IconName::DiffSplit
                },
                if suspended {
                    format!("Split when wider than {} columns", self.min_split_columns)
                } else {
                    "Split".to_string()
                },
                run(|this, cx| this.set_style(DiffStyle::Split, cx)),
            )
            .selected(style == DiffStyle::Split),
        );
        header
    }
}
