// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The go-to-line and Emmet inline inputs.

use super::*;

pub(super) fn emmet_abbreviation_range(language: Language, text: &str, cursor: usize) -> TextRange {
    let cursor = cursor.min(text.len());
    let mut start = cursor;
    let mut brace_depth = 0_usize;
    for (index, character) in text[..cursor].char_indices().rev() {
        if language == Language::Css
            && (character.is_whitespace() || matches!(character, '{' | '}' | ';' | ','))
        {
            break;
        }
        if language != Language::Css && character == '>' {
            let ends_markup_tag = text[..index]
                .rfind('<')
                .is_some_and(|open| !text[open + 1..index].contains('>'));
            if ends_markup_tag {
                break;
            }
        }
        match character {
            '}' => brace_depth = brace_depth.saturating_add(1),
            '{' if brace_depth > 0 => brace_depth -= 1,
            _ => {}
        }
        if brace_depth == 0 && (character.is_whitespace() || matches!(character, '<' | ';' | ',')) {
            break;
        }
        start = index;
    }
    TextRange::new(start, cursor)
}

pub(super) fn parse_line_column(value: &str) -> Option<Position> {
    let (line, column) = value
        .trim()
        .split_once(':')
        .map_or((value, None), |(line, column)| (line, Some(column)));
    let line = line.trim().parse::<usize>().ok()?;
    let column = match column {
        Some(column) => column.trim().parse::<usize>().ok()?,
        None => 1,
    };
    if line == 0 || column == 0 {
        return None;
    }
    Some(Position::new(line - 1, column - 1))
}

impl EditorView {
    pub(super) fn submit_go_to_line_column(&mut self, value: &str, cx: &mut Context<Self>) {
        self.go_to_line_requested = false;
        self.go_to_line_input = None;
        if let Some(position) = parse_line_column(value) {
            labonair_commands::dispatch_user(
                cx,
                labonair_editor::command_ids::GO_TO_LINE,
                serde_json::json!({
                    "line": position.line + 1,
                    "column": position.column + 1,
                }),
            );
        } else {
            notify_info(
                cx,
                "Go to Line/Column",
                "Enter a positive line number, optionally followed by :column.",
            );
            cx.notify();
        }
    }

    pub(super) fn cancel_go_to_line_column(&mut self, cx: &mut Context<Self>) {
        self.go_to_line_requested = false;
        self.go_to_line_input = None;
        cx.notify();
    }

    pub(super) fn update_emmet_preview(&mut self, abbreviation: &str, cx: &mut Context<Self>) {
        if abbreviation.trim().is_empty() {
            self.emmet_preview = None;
            self.emmet_error = None;
        } else {
            match expand_emmet_abbreviation(self.doc.language, abbreviation) {
                Ok(expansion) => {
                    self.emmet_preview = Some(expansion);
                    self.emmet_error = None;
                }
                Err(error) => {
                    self.emmet_preview = None;
                    self.emmet_error = Some(error.to_string());
                }
            }
        }
        cx.notify();
    }

    pub(super) fn submit_emmet(
        &mut self,
        abbreviation: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let expansion = match expand_emmet_abbreviation(self.doc.language, abbreviation) {
            Ok(expansion) => expansion,
            Err(error) => {
                self.emmet_preview = None;
                self.emmet_error = Some(error.to_string());
                cx.notify();
                return;
            }
        };
        if !self.doc.can_edit() {
            notify_info(cx, "Emmet", "This document is read-only.");
            self.cancel_emmet(window, cx);
            return;
        }
        let Some(range) = self.emmet_range.take() else {
            self.cancel_emmet(window, cx);
            return;
        };
        let snapshot = self.doc.snapshot();
        let range = range.resolve(&snapshot);
        self.doc.set_selection_set(SelectionSet::from_selections(
            vec![Selection {
                anchor: Anchor::new(range.start, AnchorAffinity::Before),
                head: Anchor::new(range.end, AnchorAffinity::After),
            }],
            0,
        ));
        self.emmet_requested = false;
        self.emmet_input = None;
        self.emmet_preview = None;
        self.emmet_error = None;
        let _ = self.execute_command(EditorCommand::Edit(EditIntent::Insert(expansion)), cx);
        window.focus(&self.focus_handle);
        cx.notify();
    }

    pub(super) fn cancel_emmet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.emmet_requested = false;
        self.emmet_input = None;
        self.emmet_range = None;
        self.emmet_preview = None;
        self.emmet_error = None;
        window.focus(&self.focus_handle);
        cx.notify();
    }

    pub(super) fn ensure_emmet_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.emmet_requested || self.emmet_input.is_some() {
            return;
        }
        self.emmet_requested = false;
        if !self.doc.can_edit() {
            notify_info(cx, "Emmet", "This document is read-only.");
            cx.notify();
            return;
        }
        if !matches!(
            self.doc.language,
            Language::Html
                | Language::Xml
                | Language::JavaScript
                | Language::TypeScript
                | Language::Php
                | Language::Css
        ) {
            notify_info(
                cx,
                "Emmet",
                "Open an HTML, CSS, XML, or JavaScript file first.",
            );
            cx.notify();
            return;
        }

        let snapshot = self.doc.snapshot();
        let selections = self.doc.selection_set();
        let selected_range = selections
            .selections()
            .get(selections.primary_index())
            .map(|selection| selection.range().resolve(&snapshot))
            .unwrap_or_else(|| TextRange::new(0, 0));
        let text = snapshot.text();
        let range = if selected_range.is_empty() {
            emmet_abbreviation_range(self.doc.language, &text, selected_range.start)
        } else {
            selected_range
        };
        let seed = snapshot.text_range(range);
        self.emmet_range = Some(AnchorRange::new(
            Anchor::new(range.start, AnchorAffinity::Before),
            Anchor::new(range.end, AnchorAffinity::After),
        ));
        let input = cx.new(|cx| {
            text_field(window, cx)
                .placeholder("Emmet abbreviation")
                .default_value(seed.clone())
        });
        let view = cx.entity();
        window
            .subscribe(&input, cx, move |input, event: &InputEvent, window, cx| {
                let value = input.read(cx).value().to_string();
                view.update(cx, |this, cx| match event {
                    InputEvent::Change => this.update_emmet_preview(&value, cx),
                    InputEvent::PressEnter { secondary: false } => {
                        this.submit_emmet(&value, window, cx);
                    }
                    _ => {}
                });
            })
            .detach();
        self.emmet_input = Some(input.clone());
        self.update_emmet_preview(&seed, cx);
        window.focus(&input.read(cx).focus_handle(cx));
        cx.notify();
    }

    pub(super) fn ensure_go_to_line_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.go_to_line_requested || self.go_to_line_input.is_some() {
            return;
        }
        let input = cx.new(|cx| {
            text_field(window, cx)
                .placeholder("Line or line:column")
                .default_value("")
        });
        let view = cx.entity();
        window
            .subscribe(&input, cx, move |input, event: &InputEvent, _window, cx| {
                if let InputEvent::PressEnter { secondary: false } = event {
                    let value = input.read(cx).value().to_string();
                    view.update(cx, |this, cx| this.submit_go_to_line_column(&value, cx));
                }
            })
            .detach();
        window.focus(&input.read(cx).focus_handle(cx));
        self.go_to_line_input = Some(input);
    }

    pub(super) fn render_go_to_line_dialog(
        &self,
        input: &Entity<InputState>,
        palette: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let input_for_submit = input.clone();
        let field_state = if input.read(cx).focus_handle(cx).is_focused(window) {
            TextFieldState::Focused
        } else {
            TextFieldState::Normal
        };
        div()
            .absolute()
            .top(px(12.0))
            .right(px(92.0))
            .w(px(320.0))
            .p_2()
            .rounded_md()
            .border_1()
            .border_color(palette.border)
            .bg(palette.popover)
            .shadow(palette.popover_shadow())
            .child(
                div()
                    .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                    .text_color(palette.muted)
                    .child("Go to line or line:column"),
            )
            .child(text_field_surface(
                "editor-go-to-line-input",
                palette,
                field_state,
                text_input(input, palette),
            ))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_1()
                    .mt_1()
                    .child(
                        button(
                            "editor-go-to-line-cancel",
                            palette,
                            ButtonVariant::Subtle,
                            ButtonSize::Xs,
                        )
                        .child("Cancel")
                        .on_click(cx.listener(
                            |this, _: &ClickEvent, _window, cx| {
                                this.cancel_go_to_line_column(cx);
                            },
                        )),
                    )
                    .child(
                        button(
                            "editor-go-to-line-submit",
                            palette,
                            ButtonVariant::Filled,
                            ButtonSize::Xs,
                        )
                        .child("Go")
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, _window, cx| {
                                let value = input_for_submit.read(cx).value().to_string();
                                this.submit_go_to_line_column(&value, cx);
                            },
                        )),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn render_emmet_dialog(
        &self,
        input: &Entity<InputState>,
        palette: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let input_for_submit = input.clone();
        let field_state = if input.read(cx).focus_handle(cx).is_focused(window) {
            TextFieldState::Focused
        } else {
            TextFieldState::Normal
        };
        let preview = self.emmet_preview.clone();
        let preview_row = match (preview.as_ref(), self.emmet_error.as_ref()) {
            (Some(expansion), _) => div()
                .id("editor-emmet-preview-text")
                .max_h(px(180.0))
                .overflow_y_scroll()
                .font(labonair_ui_kit::code_font(cx))
                .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                .text_color(palette.fg)
                .child(SharedString::from(expansion.clone()))
                .into_any_element(),
            (None, Some(error)) => div()
                .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                .text_color(palette.error)
                .child(SharedString::from(error.clone()))
                .into_any_element(),
            (None, None) => div()
                .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                .text_color(palette.muted)
                .child("Type an HTML or CSS abbreviation to preview its expansion.")
                .into_any_element(),
        };
        let submit_button = if preview.is_some() {
            button(
                "editor-emmet-submit",
                palette,
                ButtonVariant::Filled,
                ButtonSize::Xs,
            )
            .child("Expand")
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                let value = input_for_submit.read(cx).value().to_string();
                this.submit_emmet(&value, window, cx);
            }))
        } else {
            button_disabled(
                "editor-emmet-submit",
                palette,
                ButtonVariant::Filled,
                ButtonSize::Xs,
            )
            .child("Expand")
        };
        div()
            .absolute()
            .top(px(12.0))
            .right(px(92.0))
            .w(px(440.0))
            .p_2()
            .rounded_md()
            .border_1()
            .border_color(palette.border)
            .bg(palette.popover)
            .shadow(palette.popover_shadow())
            .child(
                div()
                    .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                    .text_color(palette.muted)
                    .child("Emmet abbreviation"),
            )
            .child(text_field_surface(
                "editor-emmet-input",
                palette,
                field_state,
                text_input(input, palette),
            ))
            .child(
                div()
                    .id("editor-emmet-preview-container")
                    .mt_2()
                    .max_h(px(180.0))
                    .overflow_y_scroll()
                    .rounded_sm()
                    .bg(palette.card)
                    .p_2()
                    .child(preview_row),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .mt_1()
                    .child(
                        div()
                            .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                            .text_color(palette.muted)
                            .child("Enter to expand · Esc to cancel"),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .child(
                                button(
                                    "editor-emmet-cancel",
                                    palette,
                                    ButtonVariant::Subtle,
                                    ButtonSize::Xs,
                                )
                                .child("Cancel")
                                .on_click(cx.listener(
                                    |this, _: &ClickEvent, window, cx| {
                                        this.cancel_emmet(window, cx);
                                    },
                                )),
                            )
                            .child(submit_button),
                    ),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::test_support::*;
    use gpui::TestAppContext;

    #[test]
    fn line_column_parser_uses_one_based_user_coordinates() {
        assert_eq!(parse_line_column("12"), Some(Position::new(11, 0)));
        assert_eq!(parse_line_column(" 12 : 5 "), Some(Position::new(11, 4)));
        assert_eq!(parse_line_column("0"), None);
        assert_eq!(parse_line_column("1:0"), None);
        assert_eq!(parse_line_column("one"), None);
        assert_eq!(parse_line_column("1:2:3"), None);
    }

    #[test]
    fn emmet_range_stops_at_markup_and_css_boundaries() {
        let markup = "<main>ul>li.item{item}</main>";
        let markup_cursor = markup.find("</main>").expect("closing tag");
        let markup_range = emmet_abbreviation_range(Language::Html, markup, markup_cursor);
        assert_eq!(
            markup.get(markup_range.start..markup_range.end),
            Some("ul>li.item{item}")
        );

        let css = ".card{margin: 0; m10}";
        let css_cursor = css.find('}').expect("closing rule");
        let css_range = emmet_abbreviation_range(Language::Css, css, css_cursor);
        assert_eq!(css.get(css_range.start..css_range.end), Some("m10"));
    }

    #[gpui::test]
    fn go_to_line_without_arguments_opens_the_editor_input(cx: &mut TestAppContext) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |this, cx| {
                assert!(!this.go_to_line_requested);
                assert!(
                    this.dispatch_registered_command(labonair_editor::command_ids::GO_TO_LINE, cx)
                );
                assert!(this.go_to_line_requested);
            });
        });
    }

    #[gpui::test]
    fn emmet_command_requests_the_inline_input(cx: &mut TestAppContext) {
        let view = setup(cx);
        cx.update(|cx| {
            view.update(cx, |this, cx| {
                this.doc = Document::from_file("index.html".into(), "ul>li", 1);
                assert!(!this.emmet_requested);
                assert!(this.dispatch_registered_command(
                    labonair_editor::command_ids::EXPAND_EMMET_ABBREVIATION,
                    cx
                ));
                assert!(this.emmet_requested);
            });
        });
    }
}
