// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Page bodies: generated sections, search results, owner surfaces and sub-page links.

use super::*;

impl SettingsView {
    pub(crate) fn render_body(
        &mut self,
        window: &mut Window,
        c: &Palette,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        // search results occupy the main surface and use the same
        // canonical field renderer as ordinary category pages. The sidebar
        // remains stable, so search never replaces the user's orientation.
        if !self.search.trim().is_empty() {
            return self.render_search_body(c, cx);
        }
        self.render_generated_body(window, c, cx)
    }

    pub(super) fn render_search_body(
        &mut self,
        c: &Palette,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let query = self.search.trim().to_owned();
        let mut blocks: Vec<SectionBlock> = Vec::new();
        let mut last_page = None;
        for row in self.search_results.clone() {
            if last_page != Some(row.page_index) {
                last_page = Some(row.page_index);
                blocks.push(SectionBlock {
                    title: Some(row.page_title),
                    items: Vec::new(),
                });
            }
            let Some(block) = blocks.last_mut() else {
                continue;
            };
            match row.target {
                SearchTarget::Field(index) => {
                    if let Some(field) = self.all_fields.get(index).copied() {
                        block.items.push(SectionItem::Field(field));
                    }
                }
                SearchTarget::OwnerSurface(surface) => {
                    block.items.push(SectionItem::OwnerSurface(surface));
                }
            }
        }

        let header = v_stack()
            .gap(c.space(4.0))
            .pb(c.space(16.0))
            .child(
                div()
                    .text_size(c.control_space(15.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(c.fg)
                    .child("Search settings"),
            )
            .child(
                div()
                    .text_size(c.control_space(12.0))
                    .text_color(c.muted)
                    .child(SharedString::from(format!(
                        "Results for \u{201C}{query}\u{201D}"
                    ))),
            );

        if blocks.is_empty() {
            self.prepare_content_list("search-empty".to_string(), &[]);
            return div()
                .id("settings-search-scroll")
                .flex_1()
                .min_h_0()
                .w_full()
                .flex()
                .flex_col()
                .p(c.space(24.0))
                .child(header)
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(c.control_space(13.0))
                        .text_color(c.muted)
                        .child("No setting found for this search."),
                )
                .into_any_element();
        }

        self.prepare_content_list(format!("search:{query}"), &blocks);
        let list = self.block_list(blocks, false, c, cx);
        div()
            .id("settings-search-scroll")
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .p(c.space(24.0))
            .child(header)
            .child(list)
            .into_any_element()
    }

    /// Render the active page as grouped cards: one `settings_group` card per
    /// section (title above it), with a trailing "Other" card for any field no
    /// curated group placed. Each section is one virtualized list item.
    pub(super) fn render_generated_body(
        &mut self,
        window: &mut Window,
        c: &Palette,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let PageBody::Generated(items) = self.active_body();
        let surface_id = items.iter().find_map(|item| match item {
            SettingsPageItem::OwnerSurface(id) => Some(*id),
            _ => None,
        });
        if let Some(view) = surface_id.and_then(|id| self.full_page_surface(id, window, cx)) {
            return view;
        }
        // A sub-page whose entry row no longer applies falls back to its page.
        if let Some(index) = self.active_subpage {
            let link = format!(">{}", self.pages[self.active_area].sub_pages[index].slug);
            if self.hidden.contains(link.as_str()) {
                self.active_subpage = None;
            }
        }
        let PageBody::Generated(items) = self.active_body();
        // The trailing "Other" fallback belongs on the category's main page only —
        // a sub-page shows just its own curated groups.
        let leftover: Vec<AnyField> = if self.active_subpage.is_none() {
            leftover_fields(self.active_area, &self.pages, &self.all_fields)
                .into_iter()
                .copied()
                .collect()
        } else {
            Vec::new()
        };
        let mut blocks = section_blocks(items, &self.all_fields, &leftover, &self.hidden);
        // Sub-page links resolve against the active page's sub-pages.
        let links: Vec<(&'static str, &'static str, &'static str)> = self.pages[self.active_area]
            .sub_pages
            .iter()
            .map(|p| (p.slug, p.title, p.description))
            .collect();
        for block in &mut blocks {
            for item in &mut block.items {
                if let SectionItem::SubPageLink(slug, title, description) = item {
                    if let Some((_, t, d)) = links.iter().find(|(s, _, _)| s == slug) {
                        *title = t;
                        *description = d;
                    }
                }
            }
        }
        // General opens with the About card (identity, update check, links,
        // licence notice).
        if self.pages[self.active_area].key == "general" && self.active_subpage.is_none() {
            blocks.insert(
                0,
                SectionBlock {
                    title: None,
                    items: vec![SectionItem::About],
                },
            );
        }
        // The Terminal page opens its Font card with a live sample of the
        // terminal, so typography edits show up right where they are made.
        if self.pages[self.active_area].key == "editor" && self.active_subpage.is_none() {
            if let Some(font) = blocks.iter_mut().find(|b| b.title == Some("Font")) {
                font.items.insert(0, SectionItem::EditorPreview);
            }
        }
        if self
            .active_subpage
            .is_some_and(|i| self.pages[self.active_area].sub_pages[i].slug == "customize-tabs")
        {
            if let Some(icons) = blocks.iter_mut().find(|b| b.title == Some("Tab icons")) {
                icons.items.insert(0, SectionItem::TabPreview);
            }
        }
        if self.active_subpage.is_some_and(|i| {
            self.pages[self.active_area].sub_pages[i].slug == "notifications-activity"
        }) {
            if let Some(activity) = blocks
                .iter_mut()
                .find(|block| block.title == Some("Agent activity"))
            {
                activity.items.insert(0, SectionItem::TabPreview);
            }
        }
        if self.pages[self.active_area].key == "terminal" && self.active_subpage.is_none() {
            if let Some(font) = blocks.iter_mut().find(|b| b.title == Some("Font")) {
                font.items.insert(0, SectionItem::TerminalPreview);
            }
        }
        // The host card leads the section; its settings row follows it and
        // session rows stay below the lifetime control.
        if self.pages[self.active_area].key == "sessions-host" {
            let live = self.background_host_items(cx);
            if let Some(group) = blocks
                .iter_mut()
                .find(|b| b.title == Some(crate::background_host::SECTION))
            {
                crate::background_host::insert_host_items(&mut group.items, live);
            }
        }

        // A sidebar anchor click or a search jump asks to land on a section or
        // a specific field; both resolve to a block index.
        let pending_scroll = self.pending_scroll;
        let scroll_to_block = pending_scroll.and_then(|path| {
            blocks.iter().position(|block| {
                block
                    .items
                    .iter()
                    .any(|item| matches!(item, SectionItem::Field(f) if f.json_path == path))
            })
        });
        let section_block = self
            .scroll_to_section
            .take()
            .and_then(|target| blocks.iter().position(|block| block.title == Some(target)));

        self.prepare_content_list(
            format!(
                "area:{}:{}",
                self.active_area,
                self.active_subpage.unwrap_or(usize::MAX)
            ),
            &blocks,
        );
        if let Some(index) = scroll_to_block {
            self.content_list.scroll_to_reveal_item(index);
            self.pending_scroll = None;
        }
        if let Some(index) = section_block {
            self.content_list.scroll_to_reveal_item(index);
        }

        let list = self.block_list(blocks, true, c, cx);
        div()
            .id("settings-scroll")
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .px(c.space(24.0))
            .pt(c.space(8.0))
            .child(list)
            .into_any_element()
    }

    /// The virtualized list of section cards. `embed` lets inline owner
    /// surfaces render their view (normal pages); search results show a link.
    pub(super) fn block_list(
        &mut self,
        blocks: Vec<SectionBlock>,
        embed: bool,
        c: &Palette,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let list_state = self.content_list.clone();
        let view = cx.entity();
        let palette = *c;
        list(list_state, move |index, window, app| {
            let Some(block) = blocks.get(index) else {
                return div().into_any_element();
            };
            view.update(app, |this, cx| {
                this.render_block(index, block, embed, window, &palette, cx)
            })
        })
        .flex_1()
        .min_h_0()
        .into_any_element()
    }

    /// Reset the list for a new page. When the same page gains or loses a
    /// section, splice only the changed range so the scroll position holds.
    /// Rows changing inside a section need nothing: visible items are measured
    /// every frame.
    pub(super) fn prepare_content_list(&mut self, key: String, blocks: &[SectionBlock]) {
        let titles: Vec<_> = blocks.iter().map(|block| block.title).collect();
        let old = &self.content_list_titles;
        if self.content_list_key.as_deref() != Some(key.as_str())
            || self.content_list.item_count() != old.len()
        {
            self.content_list.reset(titles.len());
            self.content_list_key = Some(key);
        } else if old.len() != titles.len() {
            let head = old.iter().zip(&titles).take_while(|(a, b)| a == b).count();
            let tail = old[head..]
                .iter()
                .rev()
                .zip(titles[head..].iter().rev())
                .take_while(|(a, b)| a == b)
                .count();
            self.content_list
                .splice(head..old.len() - tail, titles.len() - tail - head);
        }
        self.content_list_titles = titles;
    }

    /// Whether the active page is a `full_page` inline surface: it owns the
    /// keyboard (its own inputs and shortcuts), so typing must not reach the
    /// Settings search.
    pub(crate) fn full_page_active(&self) -> bool {
        let PageBody::Generated(items) = self.active_body();
        items.iter().any(|item| match item {
            SettingsPageItem::OwnerSurface(id) => {
                self.services.surface(*id).is_some_and(|surface| {
                    surface.full_page && surface.mode == SettingsSurfaceMode::Inline
                })
            }
            _ => false,
        })
    }

    /// The embedded view of a page that is one `full_page` inline surface, laid
    /// out in the whole content area (the surface scrolls itself).
    pub(super) fn full_page_surface(
        &mut self,
        id: SettingsSurfaceId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let surface = self.services.surface(id)?;
        if !(surface.full_page && surface.mode == SettingsSurfaceMode::Inline) {
            return None;
        }
        if !self.inline_views.contains_key(&id) {
            let view = self.services.inline_surface(id, window, cx)?;
            self.inline_views.insert(id, view);
        }
        let view = self.inline_views.get(&id)?.clone();
        Some(
            div()
                .id(SharedString::from(format!(
                    "settings-inline-{}",
                    id.as_str()
                )))
                .flex_1()
                .min_h_0()
                .w_full()
                .flex()
                .flex_col()
                .child(view)
                .into_any_element(),
        )
    }

    /// One section: a 15px semibold title above a `settings_group` card of rows.
    pub(super) fn render_block(
        &mut self,
        index: usize,
        block: &SectionBlock,
        embed: bool,
        window: &mut Window,
        c: &Palette,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let mut group = settings_group(
            SharedString::from(format!("settings-group-{}-{index}", self.active_area)),
            *c,
        );
        let last_index = block.items.len().saturating_sub(1);
        for (item_index, item) in block.items.iter().enumerate() {
            let row = match item {
                SectionItem::Field(field) => {
                    let source = self.field_source(field, cx);
                    let value = self.field_value(field, cx);
                    self.render_field(field, source, value, window, c, cx)
                }
                SectionItem::OwnerSurface(id) => {
                    self.render_owner_surface_row(*id, embed, window, c, cx)
                }
                SectionItem::SubPageLink(slug, title, description) => self.render_subpage_link(
                    slug,
                    title,
                    description,
                    (item_index == 0, item_index == last_index),
                    c,
                    cx,
                ),
                SectionItem::TileRow(fields) => self.render_tile_row(fields, c, cx),
                SectionItem::BackgroundHost(item) => self.render_host_item(item, c, cx),
                SectionItem::About => self.render_about(c, cx),
                SectionItem::EditorPreview
                | SectionItem::TerminalPreview
                | SectionItem::TabPreview => self.render_preview_item(item, c, cx),
            };
            group = group.row(row);
        }
        v_stack()
            .w_full()
            .gap(c.space(8.0))
            .pb(c.space(24.0))
            .children(block.title.map(|title| {
                div()
                    .px(c.control_space(4.0))
                    .text_size(c.control_space(15.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(c.fg)
                    .child(SharedString::from(title))
            }))
            .child(group)
            .into_any_element()
    }

    /// An owner surface row. Inline surfaces embed the owner's view (the host
    /// card supplies the surface; the view contributes rows); link surfaces and
    /// search results show a title, description and one button.
    pub(super) fn render_owner_surface_row(
        &mut self,
        id: SettingsSurfaceId,
        embed: bool,
        window: &mut Window,
        c: &Palette,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let Some(surface) = self.services.surface(id) else {
            tracing::error!(
                "Settings page references an unregistered surface `{}`",
                id.as_str()
            );
            return div().into_any_element();
        };
        let inline = surface.mode == SettingsSurfaceMode::Inline;
        if embed && inline {
            if !self.inline_views.contains_key(&id) {
                if let Some(view) = self.services.inline_surface(id, window, cx) {
                    self.inline_views.insert(id, view);
                }
            }
            if let Some(view) = self.inline_views.get(&id) {
                return div()
                    .id(SharedString::from(format!(
                        "settings-inline-{}",
                        id.as_str()
                    )))
                    .w_full()
                    .min_w_0()
                    .child(view.clone())
                    .into_any_element();
            }
        }
        let button_id = SharedString::from(format!("settings-surface-{}", id.as_str()));
        let label = if inline { "Show" } else { surface.action_label };
        let activate = move |this: &mut Self, cx: &mut Context<Self>| {
            if inline {
                this.show_surface(id, cx);
            } else if let Err(error) = this.services.open_surface(id, cx) {
                tracing::error!("could not open Settings surface: {error}");
                this.notify_error(cx, "Settings", error);
            }
        };
        let button = button(button_id, *c, ButtonVariant::OutlinedGhost, ButtonSize::Xs)
            .child(label)
            .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| activate(this, cx)))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _window, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    activate(this, cx);
                    cx.stop_propagation();
                }
            }));
        settings_row(
            SharedString::from(format!("settings-row-{}", id.as_str())),
            *c,
            surface.title,
        )
        .description(surface.description)
        .control(button)
        .into_any_element()
    }

    /// A full-width button row that opens a sub-page (the reusable entry point
    /// for power-user / advanced areas, Hosts-page style).
    pub(super) fn render_subpage_link(
        &mut self,
        slug: &'static str,
        title: &'static str,
        description: &'static str,
        (first, last): (bool, bool),
        c: &Palette,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let c = *c;
        // GPUI clips to rectangles, not the group card's rounded outline, so the
        // first/last row carries the card's inner radius for its hover/focus fill.
        let inner = px((c.radius.lg - 1.0).max(0.0));
        let open = move |this: &mut Self, cx: &mut Context<Self>| {
            if let Some(i) = this.pages[this.active_area]
                .sub_pages
                .iter()
                .position(|p| p.slug == slug)
            {
                let area = this.active_area;
                this.navigate(area, Some(i));
                cx.notify();
            }
        };
        div()
            .id(SharedString::from(format!("settings-subpage-{slug}")))
            .w_full()
            .flex()
            .items_center()
            .gap(c.space(12.0))
            .px(c.control_space(16.0))
            .py(c.control_space(12.0))
            .when(first, |d| d.rounded_tl(inner).rounded_tr(inner))
            .when(last, |d| d.rounded_bl(inner).rounded_br(inner))
            .cursor_pointer()
            .hover(move |s| s.bg(c.hover_strong))
            .tab_index(0)
            .focus(move |s| s.bg(c.hover_strong))
            .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| open(this, cx)))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _w, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    open(this, cx);
                    cx.stop_propagation();
                }
            }))
            .child(
                v_stack()
                    .flex_1()
                    .min_w_0()
                    .items_start()
                    .gap(c.space(2.0))
                    .child(
                        div()
                            .text_size(c.control_space(13.0))
                            .text_color(c.fg)
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(c.control_space(12.0))
                            .text_color(c.muted)
                            .child(description),
                    ),
            )
            .child(
                IconName::ChevronRight
                    .svg(c.muted)
                    .size(c.control_space(16.0)),
            )
            .into_any_element()
    }

    /// Navigate to the page section that hosts `id` (inline surfaces opened
    /// from a search hit).
    pub(crate) fn show_surface(&mut self, id: SettingsSurfaceId, cx: &mut Context<Self>) {
        if let Some((page, section)) = surface_location(&self.pages, id) {
            self.go_to_section(page, section, cx);
        }
    }
}
