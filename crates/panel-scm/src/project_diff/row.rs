// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Per-row painting: file headers, hunks, gutters, tints and hunk controls.

use super::*;

pub(super) fn diff_stat(added: u32, removed: u32, c: Palette) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(
            div()
                .text_color(c.success)
                .child(SharedString::from(format!("+{added}"))),
        )
        .child(
            div()
                .text_color(c.error)
                .child(SharedString::from(format!("\u{2212}{removed}"))),
        )
}

pub(super) fn render_row(ctx: &Rc<RowCtx>, ix: usize, cx: &mut App) -> gpui::AnyElement {
    let Some(row) = ctx.rows.get(ix) else {
        return div().into_any_element();
    };
    match row {
        FlatRow::File(file) => render_file_header(ctx, *file, ix, cx),
        FlatRow::HunkHeader(id) => render_separator(ctx, *id, ix),
        FlatRow::ConflictHeader { file, block } => render_conflict_header(ctx, *file, *block, ix),
        FlatRow::ConflictLine {
            file,
            block,
            ours,
            line,
        } => {
            let text = ctx
                .doc
                .files
                .get(*file)
                .and_then(|f| f.conflicts.get(*block))
                .and_then(|b| {
                    if *ours {
                        b.ours.get(*line)
                    } else {
                        b.theirs.get(*line)
                    }
                })
                .cloned()
                .unwrap_or_default();
            let tint = if *ours {
                ctx.palette.success
            } else {
                ctx.palette.warning
            };
            div()
                .flex()
                .h(px(ctx.line_h))
                .w_full()
                .bg(tint.opacity(0.12))
                .child(
                    div()
                        .w(px(NUM_W))
                        .flex_none()
                        .pr(px(8.0))
                        .flex()
                        .justify_end()
                        .text_size(labonair_ui_kit::ui_text(cx, 10.0))
                        .text_color(ctx.palette.muted)
                        .child(SharedString::from(if *ours { "ours" } else { "theirs" })),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .child(SharedString::from(text.replace('\t', "    "))),
                )
                .into_any_element()
        }
        FlatRow::Line { id, line } => {
            let Some(hunk) = ctx.doc.hunk(*id) else {
                return div().into_any_element();
            };
            let Some(l) = hunk.lines.get(*line) else {
                return div().into_any_element();
            };
            let hollow = is_hollow(ctx, hunk);
            let tint = line_tint(ctx, hunk, l);
            let edges = run_edges(ctx, ix);
            let view = ctx.view.clone();
            let id = *id;
            let (row, controls) = with_hunk_controls(
                div()
                    .id(("pd-line", ix))
                    .relative()
                    .flex()
                    .h(px(ctx.line_h))
                    .w_full(),
                ctx,
                id,
                ix,
            );
            row.child(gutter(
                ctx,
                ix,
                id,
                &[l.old_no, l.new_no],
                l.kind,
                hollow,
                0,
            ))
            .child(code_cell(ctx, l, tint, edges))
            .children(controls)
            .children(selection_overlay(ctx, ix))
            .on_click(move |event: &ClickEvent, _w, cx| {
                let extend = event.modifiers().shift;
                view.update(cx, |this, cx| this.click_row(ix, id, extend, cx));
            })
            .into_any_element()
        }
        FlatRow::Split { id, left, right } => {
            let Some(hunk) = ctx.doc.hunk(*id) else {
                return div().into_any_element();
            };
            let view = ctx.view.clone();
            let id = *id;
            let (row, controls) = with_hunk_controls(
                div()
                    .id(("pd-split", ix))
                    .relative()
                    .flex()
                    .h(px(ctx.line_h))
                    .w_full(),
                ctx,
                id,
                ix,
            );
            let edges = run_edges(ctx, ix);
            row.child(split_cell(
                ctx,
                ix,
                id,
                hunk,
                left.and_then(|i| hunk.lines.get(i)),
                true,
                edges,
            ))
            .child(div().w(px(1.0)).h_full().bg(ctx.surface.gutter_border))
            .child(split_cell(
                ctx,
                ix,
                id,
                hunk,
                right.and_then(|i| hunk.lines.get(i)),
                false,
                edges,
            ))
            .children(controls)
            .children(selection_overlay(ctx, ix))
            .on_click(move |event: &ClickEvent, _w, cx| {
                let extend = event.modifiers().shift;
                view.update(cx, |this, cx| this.click_row(ix, id, extend, cx));
            })
            .into_any_element()
        }
        FlatRow::Raw { file, line } => {
            let text = ctx
                .doc
                .files
                .get(*file)
                .and_then(|f| f.raw.get(*line))
                .cloned()
                .unwrap_or_default();
            let color = match text.chars().next() {
                Some('+') => ctx.palette.success,
                Some('-') => ctx.palette.error,
                _ => ctx.palette.fg,
            };
            div()
                .h(px(ctx.line_h))
                .px(px(8.0))
                .whitespace_nowrap()
                .text_color(color)
                .child(SharedString::from(text))
                .into_any_element()
        }
    }
}

/// Translucent fill over a selected code row.
pub(super) fn selection_overlay(ctx: &RowCtx, ix: usize) -> Option<gpui::Div> {
    let (lo, hi) = ctx.selection?;
    (lo..=hi).contains(&ix).then(|| {
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .bg(ctx.palette.primary.opacity(0.16))
    })
}

/// How a changed row paints: filled, or an outline with a faint fill.
#[derive(Clone, Copy)]
pub(super) struct Tint {
    bg: Hsla,
    /// `Some` for a hollow row: the 1px outline color.
    outline: Option<Hsla>,
}

/// Whether a hunk renders hollow under `editorDiffHunkStyle`. Read-only
/// sources (commit, stash, branch) are always filled.
pub(super) fn is_hollow(ctx: &RowCtx, hunk: &HunkView) -> bool {
    match hunk.stage {
        HunkStage::ReadOnly => false,
        HunkStage::Staged => ctx.staged_hollow,
        HunkStage::Unstaged => !ctx.staged_hollow,
    }
}

/// Row tint of a changed line, or `None` for context.
pub(super) fn line_tint(ctx: &RowCtx, hunk: &HunkView, line: &DiffLine) -> Option<Tint> {
    let side = match line.kind {
        LineKind::Added => ctx.diff.added,
        LineKind::Deleted => ctx.diff.deleted,
        LineKind::Context => return None,
    };
    Some(if is_hollow(ctx, hunk) {
        Tint {
            bg: side.hollow_background,
            outline: Some(side.hollow_border),
        }
    } else {
        Tint {
            bg: side.background,
            outline: None,
        }
    })
}

/// Whether row `ix` is a changed code row.
pub(super) fn is_changed_row(ctx: &RowCtx, ix: usize) -> bool {
    let kind = |id: &HunkId, line: usize| {
        ctx.doc
            .hunk(*id)
            .and_then(|h| h.lines.get(line))
            .is_some_and(|l| l.kind != LineKind::Context)
    };
    match ctx.rows.get(ix) {
        Some(FlatRow::Line { id, line }) => kind(id, *line),
        Some(FlatRow::Split { id, left, right }) => {
            left.is_some_and(|l| kind(id, l)) || right.is_some_and(|r| kind(id, r))
        }
        _ => false,
    }
}

/// `(first, last)` row of a contiguous changed run, so a hollow hunk gets one
/// outline around the whole run instead of one per row.
pub(super) fn run_edges(ctx: &RowCtx, ix: usize) -> (bool, bool) {
    (
        ix == 0 || !is_changed_row(ctx, ix - 1),
        !is_changed_row(ctx, ix + 1),
    )
}

pub(super) fn paint_tint<E: Styled>(mut d: E, tint: Tint, edges: (bool, bool)) -> E {
    d = d.bg(tint.bg);
    if let Some(color) = tint.outline {
        d = d.border_l_1().border_r_1().border_color(color);
        if edges.0 {
            d = d.border_t_1();
        }
        if edges.1 {
            d = d.border_b_1();
        }
    }
    d
}

pub(super) fn num_cell(n: Option<u32>, color: Hsla) -> gpui::Div {
    div()
        .w(px(NUM_W))
        .flex_none()
        .pr(px(8.0))
        .flex()
        .justify_end()
        .text_color(color)
        .child(SharedString::from(
            n.map(|n| n.to_string()).unwrap_or_default(),
        ))
}

/// The hunk a code row belongs to (`None` for separators and file headers).
pub(super) fn hunk_of(row: Option<&FlatRow>) -> Option<HunkId> {
    match row? {
        FlatRow::Line { id, .. } | FlatRow::Split { id, .. } => Some(*id),
        _ => None,
    }
}

/// Whether row `ix` opens the excerpt of hunk `id`.
pub(super) fn is_excerpt_start(ctx: &RowCtx, ix: usize, id: HunkId) -> bool {
    ix == 0 || hunk_of(ctx.rows.get(ix - 1)) != Some(id)
}

/// One expand arrow in the gutter: reveals more unchanged lines above (`up`)
/// or below the hunk's excerpt.
pub(super) fn expand_arrow(
    ctx: &Rc<RowCtx>,
    ix: usize,
    id: HunkId,
    up: bool,
    hidden: usize,
    slot: usize,
    size: f32,
) -> gpui::AnyElement {
    let view = ctx.view.clone();
    let hover = ctx.surface.header_hover;
    let tip = SharedString::from(format!(
        "Expand {} lines {} ({hidden} hidden)",
        ctx.expand_lines,
        if up { "above" } else { "below" }
    ));
    div()
        .id(("pd-expand", ix * 4 + slot * 2 + usize::from(up)))
        .flex()
        .items_center()
        .justify_center()
        .size(px(size + 2.0))
        .rounded(px(3.0))
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .child(
            if up {
                IconName::ExpandUp
            } else {
                IconName::ExpandDown
            }
            .svg(ctx.surface.line_number_changed)
            .size(px(size)),
        )
        .on_click(move |_: &ClickEvent, _w, cx| {
            view.update(cx, |this, cx| this.expand(id, up, cx));
        })
        .into_any_element()
}

/// Gutter of one code row: the change marker at the outer edge, the expand
/// arrows on the first / last row of an excerpt, then the line numbers. It
/// sits on its own surface, so the row tint only paints the code.
pub(super) fn gutter(
    ctx: &Rc<RowCtx>,
    ix: usize,
    id: HunkId,
    numbers: &[Option<u32>],
    kind: LineKind,
    hollow: bool,
    slot: usize,
) -> gpui::Div {
    let s = ctx.surface;
    let (marker, number_color) = match kind {
        LineKind::Added => (Some(ctx.diff.added.marker), s.line_number_changed),
        LineKind::Deleted => (Some(ctx.diff.deleted.marker), s.line_number_changed),
        LineKind::Context => (None, s.line_number),
    };
    let hunk = ctx.doc.hunk(id);
    let last = hunk_of(ctx.rows.get(ix + 1)) != Some(id);
    let up = hunk
        .map(|h| h.more_above)
        .filter(|n| *n > 0 && is_excerpt_start(ctx, ix, id));
    let down = hunk.map(|h| h.more_below).filter(|n| *n > 0 && last);
    let size = if up.is_some() && down.is_some() {
        9.0
    } else {
        12.0
    };
    let bg = if ctx.cursor == Some(id) {
        s.gutter.blend(ctx.palette.primary.opacity(0.10))
    } else {
        s.gutter
    };
    div()
        .relative()
        .flex()
        .flex_none()
        .h_full()
        .bg(bg)
        .border_r_1()
        .border_color(s.gutter_border)
        .when_some(marker, |d, color| {
            d.child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left_0()
                    .w(px(MARKER_W))
                    .bg(color.opacity(if hollow { 0.55 } else { 1.0 })),
            )
        })
        .child(
            div()
                .w(px(ARROW_W))
                .flex_none()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .children(up.map(|n| expand_arrow(ctx, ix, id, true, n, slot, size)))
                .children(down.map(|n| expand_arrow(ctx, ix, id, false, n, slot, size))),
        )
        .children(numbers.iter().map(|n| num_cell(*n, number_color)))
}

/// Code part of a row: tinted (or hollow-outlined) when the line changed.
pub(super) fn code_cell(
    ctx: &RowCtx,
    line: &DiffLine,
    tint: Option<Tint>,
    edges: (bool, bool),
) -> gpui::Div {
    div()
        .flex()
        .flex_1()
        .min_w_0()
        .h_full()
        .overflow_hidden()
        .when_some(tint, |d, tint| paint_tint(d, tint, edges))
        .child(code_text(ctx, line))
}

/// For the first row of a hunk's excerpt: makes it the hover group of the
/// hunk controls and builds them. Other rows come back untouched.
pub(super) fn with_hunk_controls(
    row: gpui::Stateful<gpui::Div>,
    ctx: &Rc<RowCtx>,
    id: HunkId,
    ix: usize,
) -> (gpui::Stateful<gpui::Div>, Option<gpui::Div>) {
    let can_act = ctx.can_stage
        && ctx.show_stage_restore
        && ctx
            .doc
            .hunk(id)
            .is_some_and(|h| h.stage != HunkStage::ReadOnly);
    if !(can_act && is_excerpt_start(ctx, ix, id)) {
        return (row, None);
    }
    let group = SharedString::from(format!("pd-hunk-{ix}"));
    let controls = hunk_controls(ctx, id, ix, group.clone());
    (row.group(group), Some(controls))
}

/// Stage / Unstage / Restore of a hunk, floating at the right edge of its
/// first row: shown for the cursor hunk and while that row is hovered.
pub(super) fn hunk_controls(
    ctx: &Rc<RowCtx>,
    id: HunkId,
    ix: usize,
    group: SharedString,
) -> gpui::Div {
    let staged = ctx
        .doc
        .hunk(id)
        .is_some_and(|h| h.stage == HunkStage::Staged);
    let is_cursor = ctx.cursor == Some(id);
    let armed = ctx.confirm_restore == Some(id);
    let (view_a, view_b) = (ctx.view.clone(), ctx.view.clone());
    div()
        .absolute()
        .top_0()
        .right(px(12.0))
        .h(px(ctx.line_h))
        .flex()
        .items_center()
        .gap(px(4.0))
        .px(px(2.0))
        .rounded(px(4.0))
        .bg(ctx.surface.header)
        .opacity(if ctx.busy { 0.66 } else { 1.0 })
        .when(!is_cursor, |d| d.invisible())
        .group_hover(group, |d| d.visible())
        .child(
            button(
                ("pd-hunk-stage", ix),
                ctx.palette,
                ButtonVariant::Outlined,
                ButtonSize::Xxs,
            )
            .child(SharedString::from(if staged { "Unstage" } else { "Stage" }))
            .tooltip(move |window, cx| {
                Tooltip::new(if staged { "Unstage Hunk" } else { "Stage Hunk" }).build(window, cx)
            })
            .on_click(move |_: &ClickEvent, _w, cx| {
                view_a.update(cx, |this, cx| this.apply_hunk(id, cx));
            }),
        )
        .when(ctx.can_restore, |d| {
            d.child(
                button(
                    ("pd-hunk-restore", ix),
                    ctx.palette,
                    if armed {
                        ButtonVariant::TintedError
                    } else {
                        ButtonVariant::Outlined
                    },
                    ButtonSize::Xxs,
                )
                .child(SharedString::from(if armed {
                    "Confirm Restore"
                } else {
                    "Restore"
                }))
                .tooltip(|window, cx| Tooltip::new("Restore Hunk").build(window, cx))
                .on_click(move |_: &ClickEvent, _w, cx| {
                    view_b.update(cx, |this, cx| this.restore_hunk(id, cx));
                }),
            )
        })
}

/// A syntax color that would be hard to read on the diff background (some
/// app-theme roles are neutral fills) falls back to the foreground.
pub(super) fn readable(color: Hsla, c: Palette) -> Hsla {
    const MIN_CONTRAST: f64 = 3.0;
    if labonair_theme::contrast::contrast_ratio(color, c.bg) < MIN_CONTRAST {
        c.fg
    } else {
        color
    }
}

/// Line text with syntax colors and the matched word range emphasized.
pub(super) fn code_text(ctx: &RowCtx, line: &DiffLine) -> gpui::Div {
    let text = line.text.replace('\t', "    ");
    let word_color = match line.kind {
        LineKind::Added => Some(ctx.diff.added.word),
        LineKind::Deleted => Some(ctx.diff.deleted.word),
        LineKind::Context => None,
    };
    // Tabs were widened to four spaces: shift every byte offset to match.
    let shift = |pos: usize| {
        let pos = pos.min(line.text.len());
        pos + 3 * line.text.as_bytes()[..pos]
            .iter()
            .filter(|b| **b == b'\t')
            .count()
    };
    let syntax: Vec<_> = line
        .spans
        .iter()
        .map(|(range, kind)| {
            (
                shift(range.start)..shift(range.end),
                HighlightStyle {
                    color: Some(readable(ctx.syntax.color(*kind), ctx.palette)),
                    ..Default::default()
                },
            )
        })
        .collect();
    let word: Vec<_> = line
        .word
        .iter()
        .filter(|_| ctx.word_diff)
        .map(|range| {
            (
                shift(range.start)..shift(range.end),
                HighlightStyle {
                    background_color: word_color,
                    ..Default::default()
                },
            )
        })
        .collect();
    div()
        .flex_1()
        .min_w_0()
        .pl(px(10.0))
        .overflow_hidden()
        .whitespace_nowrap()
        .child(
            StyledText::new(SharedString::from(text))
                .with_highlights(combine_highlights(syntax, word)),
        )
}

pub(super) fn split_cell(
    ctx: &Rc<RowCtx>,
    ix: usize,
    id: HunkId,
    hunk: &HunkView,
    line: Option<&DiffLine>,
    left: bool,
    edges: (bool, bool),
) -> gpui::Div {
    let cell = div().flex().flex_1().min_w_0().h_full().overflow_hidden();
    let slot = usize::from(!left);
    let Some(line) = line else {
        // Missing side: hatched, so the gap reads as deliberate and both
        // sides stay aligned.
        return cell
            .child(gutter(ctx, ix, id, &[None], LineKind::Context, false, slot))
            .child(div().flex_1().h_full().bg(pattern_slash(
                ctx.surface.filler,
                1.0,
                ctx.line_h / 2.0,
            )));
    };
    let number = if left { line.old_no } else { line.new_no };
    cell.child(gutter(
        ctx,
        ix,
        id,
        &[number],
        line.kind,
        is_hollow(ctx, hunk),
        slot,
    ))
    .child(code_cell(ctx, line, line_tint(ctx, hunk, line), edges))
}

/// Header of one conflict block: labels plus Ours / Theirs / Both buttons.
pub(super) fn render_conflict_header(
    ctx: &Rc<RowCtx>,
    file: usize,
    block: usize,
    ix: usize,
) -> gpui::AnyElement {
    let Some(conflict) = ctx.doc.files.get(file).and_then(|f| f.conflicts.get(block)) else {
        return div().into_any_element();
    };
    let c = ctx.palette;
    let choice = |id: &'static str, label: &'static str, resolution: Resolution| {
        let view = ctx.view.clone();
        button(
            (id, ix),
            ctx.palette,
            ButtonVariant::Outlined,
            ButtonSize::Xs,
        )
        .child(SharedString::from(label))
        .on_click(move |_: &ClickEvent, _w, cx| {
            view.update(cx, |this, cx| {
                this.resolve_conflict(file, block, resolution, cx)
            });
        })
    };
    div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .h(px(HUNK_H))
        .w_full()
        .px(px(8.0))
        .text_size(ctx.palette.text(11.0))
        .text_color(c.warning)
        .bg(c.warning.opacity(0.10))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .child(SharedString::from(format!(
                    "Conflict {} \u{b7} {} \u{2194} {}",
                    block + 1,
                    conflict.ours_label,
                    conflict.theirs_label
                ))),
        )
        .child(choice("pd-use-ours", "Use Ours", Resolution::Ours))
        .child(choice("pd-use-theirs", "Use Theirs", Resolution::Theirs))
        .child(choice("pd-use-both", "Use Both", Resolution::Both))
        .into_any_element()
}

/// Separator between two excerpts of a file: a thin recessed band, carrying
/// the enclosing symbol when git named one.
pub(super) fn render_separator(ctx: &Rc<RowCtx>, id: HunkId, ix: usize) -> gpui::AnyElement {
    let Some(hunk) = ctx.doc.hunk(id) else {
        return div().into_any_element();
    };
    let s = ctx.surface;
    let label = hunk_context(&hunk.header);
    let view = ctx.view.clone();
    div()
        .id(("pd-hunk", ix))
        .flex()
        .items_center()
        .w_full()
        .h(px(if label.is_empty() { GAP_H } else { SEP_H }))
        .pl(px(ARROW_W + 2.0 * NUM_W + 10.0))
        .text_size(px((ctx.font_px - 2.0).max(10.0)))
        .text_color(s.line_number_changed)
        .bg(s.separator)
        .border_t_1()
        .border_b_1()
        .border_color(s.separator_border)
        .whitespace_nowrap()
        .overflow_hidden()
        .child(SharedString::from(label.to_string()))
        .on_click(move |_: &ClickEvent, _w, cx| {
            view.update(cx, |this, cx| this.set_cursor(id, cx));
        })
        .into_any_element()
}

pub(super) fn render_file_header(
    ctx: &Rc<RowCtx>,
    file_ix: usize,
    ix: usize,
    _cx: &mut App,
) -> gpui::AnyElement {
    let Some(file) = ctx.doc.files.get(file_ix) else {
        return div().into_any_element();
    };
    let c = ctx.palette;
    let folded = ctx.folded.contains(&file.path);
    let (dir, name) = match file.path.rsplit_once('/') {
        Some((dir, name)) => (Some(format!("{dir}/")), name.to_string()),
        None => (None, file.path.clone()),
    };
    let name_color = match file.kind {
        FileKind::Added | FileKind::Untracked => c.success,
        FileKind::Deleted => c.error,
        FileKind::Modified => c.fg,
        FileKind::Conflicted => c.warning,
    };
    let all_staged =
        !file.hunks.is_empty() && file.hunks.iter().all(|h| h.stage == HunkStage::Staged);
    let icon = file_icon_path(&ctx.icon_theme, &name);
    let path = file.path.clone();
    let (fold_view, check_view, open_view) = (ctx.view.clone(), ctx.view.clone(), ctx.view.clone());
    let (fold_path, check_path, open_path) = (path.clone(), path.clone(), path.clone());
    let (open_button_view, open_button_path) = (ctx.view.clone(), path.clone());
    let header_group = SharedString::from(format!("pd-file-group-{ix}"));
    let chevron = if folded {
        IconName::ChevronRight
    } else {
        IconName::ChevronDown
    };

    div()
        .w_full()
        .pt(px(if file_ix == 0 { 0.0 } else { 10.0 }))
        .pb(px(4.0))
        .child(
            div()
                .id(("pd-file", ix))
                .group(header_group.clone())
                .flex()
                .items_center()
                .gap(px(6.0))
                .h(px(FILE_H))
                .px(px(6.0))
                .rounded(px(6.0))
                .border_1()
                .border_color(ctx.surface.header_border)
                .bg(ctx.surface.header)
                .hover({
                    let hover = ctx.surface.header_hover;
                    move |s| s.bg(hover)
                })
                .child(
                    icon_button_builder(("pd-fold", ix), ctx.palette, chevron)
                        .variant(ButtonVariant::Transparent)
                        .size(ButtonSize::Xs)
                        .tooltip(if folded {
                            "Unfold Excerpt"
                        } else {
                            "Fold Excerpt (\u{2325} click toggles all)"
                        })
                        .render()
                        .on_click(move |event: &ClickEvent, _w, cx| {
                            let all = event.modifiers().alt;
                            fold_view.update(cx, |this, cx| this.toggle_fold(&fold_path, all, cx));
                        }),
                )
                .when(ctx.can_stage && !file.hunks.is_empty(), |d| {
                    d.child(
                        checkbox(("pd-stage-file", ix), ctx.palette, all_staged)
                            .disabled(ctx.busy)
                            .on_click(move |checked: &bool, _w, cx| {
                                let stage = *checked;
                                check_view.update(cx, |this, cx| {
                                    this.stage_file(check_path.clone(), stage, cx)
                                });
                            }),
                    )
                })
                .when(file.kind == FileKind::Conflicted, |d| {
                    d.child(div().size(px(6.0)).rounded_full().bg(c.warning))
                })
                .child(svg_path(icon, c.muted))
                .child(
                    div()
                        .id(("pd-file-name", ix))
                        .cursor_pointer()
                        .whitespace_nowrap()
                        .text_color(name_color)
                        .when(file.kind == FileKind::Deleted, |d| d.line_through())
                        .child(SharedString::from(name))
                        .on_click(move |_: &ClickEvent, window, cx| {
                            let path = open_path.clone();
                            let handler = open_view.update(cx, |this, _| {
                                this.absolute_path(&path).zip(this.on_open_file.clone())
                            });
                            if let Some((abs, f)) = handler {
                                f(abs, window, cx);
                            }
                        }),
                )
                .when_some(dir, |d, dir| {
                    d.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_color(c.muted)
                            .child(SharedString::from(dir)),
                    )
                })
                .when(!ctx.can_stage, |d| {
                    d.child(IconName::Lock.svg(c.muted).size(px(12.0)))
                })
                .when(file.added > 0 || file.removed > 0, |d| {
                    d.child(
                        div()
                            .flex_none()
                            .child(diff_stat(file.added, file.removed, c)),
                    )
                })
                .child(
                    // Shown while the header is hovered.
                    div()
                        .flex_none()
                        .invisible()
                        .group_hover(header_group, |d| d.visible())
                        .child(
                            button(
                                ("pd-open-file", ix),
                                ctx.palette,
                                ButtonVariant::Outlined,
                                ButtonSize::Xs,
                            )
                            .child(SharedString::from("Open File"))
                            .tooltip(|window, cx| Tooltip::new("Open File").build(window, cx))
                            .on_click(
                                move |_: &ClickEvent, window, cx| {
                                    let handler = open_button_view.update(cx, |this, _| {
                                        this.absolute_path(&open_button_path)
                                            .zip(this.on_open_file.clone())
                                    });
                                    if let Some((abs, f)) = handler {
                                        f(abs, window, cx);
                                    }
                                },
                            ),
                        ),
                ),
        )
        .into_any_element()
}
