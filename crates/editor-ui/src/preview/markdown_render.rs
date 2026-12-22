// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Native Markdown block and inline rendering for the preview pane.

use super::*;

/// Reading width of the Markdown preview column.
pub(super) const MARKDOWN_COLUMN_MAX_WIDTH: f32 = 820.0;

pub(super) struct MarkdownRenderContext<'a> {
    pub(super) foreground: gpui::Hsla,
    pub(super) muted: gpui::Hsla,
    pub(super) border: gpui::Hsla,
    pub(super) accent: gpui::Hsla,
    pub(super) primary: gpui::Hsla,
    pub(super) success: gpui::Hsla,
    pub(super) warning: gpui::Hsla,
    pub(super) info: gpui::Hsla,
    pub(super) base: &'a str,
    pub(super) images: &'a HashMap<String, PreviewImage>,
    pub(super) syntax_runs: &'a HashMap<usize, Vec<Vec<StyledRun>>>,
}

#[derive(Debug, Clone, PartialEq)]
enum InlineStyle {
    Bold,
    Italic,
    Code,
    Link { href: String },
}

enum InlineSegment<'a> {
    Text {
        text: String,
        styles: Vec<(std::ops::Range<usize>, InlineStyle)>,
    },
    Image(&'a PreviewImage),
}

/// Flatten inline spans into continuous text flows, so wrapping happens across
/// span boundaries. Loaded images split the flow; unloaded ones show their alt.
fn flatten_inlines<'a>(
    spans: &[Inline],
    images: &'a HashMap<String, PreviewImage>,
) -> Vec<InlineSegment<'a>> {
    let mut segments = Vec::new();
    let mut text = String::new();
    let mut styles = Vec::new();
    for span in spans {
        let (content, style) = match span {
            Inline::Text(t) => (t, None),
            Inline::Code(t) => (t, Some(InlineStyle::Code)),
            Inline::Bold(t) => (t, Some(InlineStyle::Bold)),
            Inline::Italic(t) => (t, Some(InlineStyle::Italic)),
            Inline::Link { text, href } => (text, Some(InlineStyle::Link { href: href.clone() })),
            Inline::Image { alt, src } => {
                if let Some(image) = images.get(src) {
                    if !text.is_empty() {
                        segments.push(InlineSegment::Text {
                            text: std::mem::take(&mut text),
                            styles: std::mem::take(&mut styles),
                        });
                    }
                    segments.push(InlineSegment::Image(image));
                    continue;
                }
                (alt, Some(InlineStyle::Italic))
            }
        };
        let start = text.len();
        text.push_str(content);
        if let Some(style) = style {
            styles.push((start..text.len(), style));
        }
    }
    if !text.is_empty() {
        segments.push(InlineSegment::Text { text, styles });
    }
    segments
}

fn render_inlines(
    spans: &[Inline],
    color: gpui::Hsla,
    render: &MarkdownRenderContext<'_>,
    cx: &mut Context<PreviewView>,
) -> gpui::AnyElement {
    use gpui::{FontStyle, FontWeight, HighlightStyle, InteractiveText, StyledText};
    let segments = flatten_inlines(spans, render.images);
    div()
        .flex()
        .flex_col()
        .text_color(color)
        .children(
            segments
                .into_iter()
                .enumerate()
                .map(|(index, segment)| match segment {
                    InlineSegment::Image(image) => {
                        let scale = (640.0 / image.width.max(1) as f32)
                            .min(480.0 / image.height.max(1) as f32)
                            .min(1.0);
                        gpui::img(image.image.clone())
                            .w(px(image.width as f32 * scale))
                            .h(px(image.height as f32 * scale))
                            .max_w_full()
                            .flex_none()
                            .into_any_element()
                    }
                    InlineSegment::Text { text, styles } => {
                        let mut links = Vec::new();
                        let mut hrefs = Vec::new();
                        let highlights = styles.into_iter().map(|(range, style)| {
                            let highlight = match style {
                                InlineStyle::Bold => HighlightStyle {
                                    font_weight: Some(FontWeight::SEMIBOLD),
                                    ..HighlightStyle::default()
                                },
                                InlineStyle::Italic => HighlightStyle {
                                    font_style: Some(FontStyle::Italic),
                                    ..HighlightStyle::default()
                                },
                                InlineStyle::Code => HighlightStyle {
                                    background_color: Some(render.accent),
                                    ..HighlightStyle::default()
                                },
                                InlineStyle::Link { href } => {
                                    links.push(range.clone());
                                    hrefs.push(href);
                                    HighlightStyle {
                                        color: Some(render.accent),
                                        underline: Some(gpui::UnderlineStyle {
                                            thickness: px(1.0),
                                            color: Some(render.accent),
                                            wavy: false,
                                        }),
                                        ..HighlightStyle::default()
                                    }
                                }
                            };
                            (range, highlight)
                        });
                        let styled = StyledText::new(SharedString::from(text))
                            .with_highlights(highlights.collect::<Vec<_>>());
                        if links.is_empty() {
                            return styled.into_any_element();
                        }
                        let view = cx.entity();
                        let base = render.base.to_string();
                        InteractiveText::new(
                            SharedString::from(format!("preview-md-text-{index}")),
                            styled,
                        )
                        .on_click(links, move |link, _window, cx| {
                            let href = hrefs[link].clone();
                            view.update(cx, |this, cx| this.open_markdown_link(&base, &href, cx));
                        })
                        .into_any_element()
                    }
                }),
        )
        .into_any_element()
}

pub(super) fn render_block(
    block_index: usize,
    block: &MdBlock,
    render: &MarkdownRenderContext<'_>,
    cx: &mut Context<PreviewView>,
) -> gpui::AnyElement {
    use gpui::FontWeight;
    let fg = render.foreground;
    let muted = render.muted;
    let border = render.border;
    match block {
        MdBlock::Heading { level, spans } => div()
            .when(*level <= 2, |d| d.pb_1().border_b_1().border_color(border))
            .font_weight(FontWeight::SEMIBOLD)
            .text_size(labonair_ui_kit::ui_text(
                cx,
                match level {
                    1 => 26.0,
                    2 => 21.0,
                    3 => 17.0,
                    _ => 15.0,
                },
            ))
            .text_color(fg)
            .child(render_inlines(spans, fg, render, cx))
            .into_any_element(),
        MdBlock::Paragraph(spans) => div()
            .whitespace_normal()
            .child(render_inlines(spans, fg, render, cx))
            .into_any_element(),
        MdBlock::Quote(spans) => div()
            .border_l_2()
            .border_color(border)
            .pl_3()
            .text_color(muted)
            .child(render_inlines(spans, muted, render, cx))
            .into_any_element(),
        // shared `Divider` primitive.
        MdBlock::Rule => divider(Axis::Horizontal, border).into_any_element(),
        MdBlock::Bullets(items) => div()
            .flex()
            .flex_col()
            .gap_1()
            .children(items.iter().map(|it| {
                div()
                    .flex()
                    .gap_2()
                    .child(div().text_color(muted).child("\u{2022}"))
                    .child(
                        div()
                            .flex_1()
                            .whitespace_normal()
                            .child(render_inlines(it, fg, render, cx)),
                    )
            }))
            .into_any_element(),
        MdBlock::Ordered(items) => div()
            .flex()
            .flex_col()
            .gap_1()
            .children(items.iter().map(|(n, it)| {
                div()
                    .flex()
                    .gap_2()
                    .child(
                        div()
                            .text_color(muted)
                            .child(SharedString::from(format!("{n}."))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .whitespace_normal()
                            .child(render_inlines(it, fg, render, cx)),
                    )
            }))
            .into_any_element(),
        MdBlock::Table { headers, rows } => div()
            .flex()
            .flex_col()
            .rounded_sm()
            .border_1()
            .border_color(border)
            .overflow_hidden()
            .child(table_row(headers, render, true, cx))
            .children(rows.iter().map(|row| table_row(row, render, false, cx)))
            .into_any_element(),
        MdBlock::Code { lang, text, .. } => {
            let code = if let Some(lines) = render.syntax_runs.get(&block_index) {
                div()
                    .flex()
                    .flex_col()
                    .children(lines.iter().map(|line| {
                        div()
                            .flex()
                            .h(px(16.0))
                            .whitespace_nowrap()
                            .children(line.iter().map(|run| {
                                let color = run
                                    .kind
                                    .map(|kind| markdown_syntax_color(kind, render))
                                    .unwrap_or(fg);
                                div()
                                    .text_color(color)
                                    .child(SharedString::from(run.text.clone()))
                            }))
                    }))
                    .into_any_element()
            } else {
                div()
                    .whitespace_normal()
                    .child(SharedString::from(text.clone()))
                    .into_any_element()
            };
            div()
                .flex()
                .flex_col()
                .gap_1()
                .p_3()
                .rounded_sm()
                .border_1()
                .border_color(border)
                .child(
                    div()
                        .text_size(labonair_ui_kit::ui_text(cx, 10.0))
                        .text_color(muted)
                        .child(lang.as_deref().unwrap_or("text").to_string()),
                )
                .child(
                    div()
                        .font(labonair_ui_kit::code_font(cx))
                        .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                        .child(code),
                )
                .into_any_element()
        }
    }
}

fn markdown_syntax_color(kind: HighlightKind, render: &MarkdownRenderContext<'_>) -> gpui::Hsla {
    match kind {
        HighlightKind::Keyword | HighlightKind::Tag => render.primary,
        HighlightKind::Function
        | HighlightKind::Type
        | HighlightKind::Constructor
        | HighlightKind::Namespace => render.info,
        HighlightKind::String | HighlightKind::Escape => render.success,
        HighlightKind::Number | HighlightKind::Boolean | HighlightKind::Constant => render.warning,
        HighlightKind::Comment => render.muted,
        _ => render.foreground,
    }
}

fn table_row(
    cells: &[Vec<Inline>],
    render: &MarkdownRenderContext<'_>,
    header: bool,
    cx: &mut Context<PreviewView>,
) -> gpui::AnyElement {
    use gpui::FontWeight;
    let fg = render.foreground;
    let accent = render.accent;
    div()
        .flex()
        .when(header, |d| d.bg(accent))
        .children(cells.iter().map(|c| {
            div()
                .flex_1()
                .px_2()
                .py_1()
                .when(header, |d| d.font_weight(FontWeight::SEMIBOLD))
                .child(render_inlines(c, fg, render, cx))
        }))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_spans_flatten_into_one_wrapping_text_flow() {
        let spans = vec![
            Inline::Text("Goal is ".into()),
            Inline::Bold("not".into()),
            Inline::Text(" a number, see ".into()),
            Inline::Link {
                text: "docs".into(),
                href: "a.md".into(),
            },
        ];
        let images = HashMap::new();
        let segments = flatten_inlines(&spans, &images);
        assert_eq!(segments.len(), 1);
        let InlineSegment::Text { text, styles } = &segments[0] else {
            panic!("expected one text flow");
        };
        assert_eq!(text, "Goal is not a number, see docs");
        assert_eq!(styles[0], (8..11, InlineStyle::Bold));
        assert_eq!(
            styles[1],
            (
                26..30,
                InlineStyle::Link {
                    href: "a.md".into()
                }
            )
        );
    }
}
