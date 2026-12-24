// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Group mirror elements and the per-revision symbol and folding caches.

use super::*;

impl EditorView {
    /// Paint a non-focused view group as a read-only mirror of the shared
    /// document, for a Workspace pane whose group is not the interactive one.
    /// It shows the group's own scroll position (wheel scrolls it) and the
    /// same revision as the live text area, without syntax colours. Pressing
    /// it focuses the group; the Workspace then swaps which pane hosts the
    /// interactive text area.
    pub fn mirror_element(
        &mut self,
        group: labonair_editor::EditorGroupId,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme.read(cx);
        let palette = Palette::from_theme(theme);
        let bg = theme.background();
        let font = theme.buffer_font();
        let font_px = self.effective_font_size(cx) as f32;
        let line_h = theme.line_height_px(FontRole::Editor, font_px);
        if self.group_preview_active(group) {
            return self.mirror_preview_element(group, cx);
        }
        let snapshot = self.doc.snapshot();
        let line_count = snapshot.line_count();
        let first_line = self
            .editor_group_views
            .get(&group)
            .map_or(0, |view| view.scroll_top)
            .min(line_count.saturating_sub(1));
        let gutter_digits = line_count.to_string().len().max(3);
        let display = self.display_snapshot(&snapshot);
        let rows = display
            .rows
            .iter()
            .filter(|row| row.logical_line() >= first_line)
            .take(200)
            .map(|row| {
                div()
                    .h(px(line_h))
                    .flex()
                    .items_center()
                    .text_size(px(font_px))
                    .font(font.clone())
                    .text_color(palette.fg)
                    .child(
                        div()
                            .w(px(gutter_digits as f32 * font_px * 0.62 + 12.0))
                            .flex_shrink_0()
                            .text_color(palette.muted)
                            .child(SharedString::from(format!("{}", row.logical_line() + 1))),
                    )
                    .child(SharedString::from(row.text(&snapshot)))
            });
        let body = div()
            .id(("editor-mirror", group.value()))
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .bg(bg)
            .children(rows)
            .on_scroll_wheel(
                cx.listener(move |this, ev: &gpui::ScrollWheelEvent, _window, cx| {
                    let delta = ev.delta.pixel_delta(px(line_h));
                    let lines = (f32::from(delta.y) / line_h).round() as isize;
                    if lines == 0 {
                        return;
                    }
                    let max = this.doc.snapshot().line_count().saturating_sub(1);
                    if let Some(view) = this.editor_group_views.get_mut(&group) {
                        view.scroll_top = view.scroll_top.saturating_add_signed(-lines).min(max);
                        cx.notify();
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, _window, cx| {
                    if this.focus_editor_group(group) {
                        cx.emit(EditorEvent::GroupFocused(group));
                        cx.emit(EditorEvent::Changed);
                        cx.notify();
                    }
                    cx.stop_propagation();
                }),
            );
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(body)
            .into_any_element()
    }

    pub(super) fn symbols_for_snapshot(
        &mut self,
        snapshot: &labonair_editor::BufferSnapshot,
    ) -> Arc<[labonair_editor::DocumentSymbol]> {
        Arc::clone(&self.symbol_cache_for(snapshot).symbols)
    }

    pub(super) fn symbol_cache_for(
        &mut self,
        snapshot: &labonair_editor::BufferSnapshot,
    ) -> &SymbolCache {
        let language = self.doc.language;
        let cached = self
            .symbol_cache
            .take()
            .filter(|cache| cache.revision == snapshot.revision() && cache.language == language);
        let cache = cached.unwrap_or_else(|| {
            let syntax = document_syntax(language, snapshot);
            SymbolCache {
                revision: snapshot.revision(),
                language,
                symbols: Arc::from(syntax.symbols),
                folding_ranges: Arc::from(syntax.folding_ranges),
            }
        });
        self.symbol_cache.insert(cache)
    }

    pub(super) fn syntax_folding_ranges_for_snapshot(
        &mut self,
        snapshot: &labonair_editor::BufferSnapshot,
    ) -> Arc<[FoldRange]> {
        Arc::clone(&self.symbol_cache_for(snapshot).folding_ranges)
    }

    pub(super) fn sticky_context_label(
        &self,
        symbols: &[labonair_editor::DocumentSymbol],
    ) -> Option<String> {
        if !self.prefs.sticky_context() {
            return None;
        }
        symbols
            .iter()
            .filter(|symbol| symbol.line <= self.doc.cursor.line)
            .max_by_key(|symbol| symbol.line)
            .map(|symbol| format!("{}  ·  line {}", symbol.name, symbol.line + 1))
    }
}
