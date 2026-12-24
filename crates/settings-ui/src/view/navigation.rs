// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Page, section, scope and search-hit navigation of the settings view.

use super::*;

impl SettingsView {
    /// Resolve a deep-link slug (`"terminal"`, `"terminal/advanced"`) to an
    /// area + optional sub-page and navigate there (rule 7).
    pub(crate) fn navigate_to_slug(&mut self, slug: &str) {
        let Some((area_idx, sub_idx)) = crate::pages::resolve_slug(&self.pages, slug) else {
            return;
        };
        self.navigate(area_idx, sub_idx);
        self.expanded_areas.insert(area_idx);
    }

    /// Move to `(area, sub_page)`, recording it in the back/forward list.
    /// Re-entering the current location is a no-op; a new location discards
    /// any forward entries, like a browser.
    pub(crate) fn navigate(&mut self, area: usize, sub_page: Option<usize>) {
        self.active_area = area;
        self.active_subpage = sub_page;
        if self.visited.get(self.visited_pos) == Some(&(area, sub_page)) {
            return;
        }
        self.visited.truncate(self.visited_pos + 1);
        self.visited.push((area, sub_page));
        self.visited_pos = self.visited.len() - 1;
    }

    pub(crate) fn can_go_back(&self) -> bool {
        self.visited_pos > 0
    }

    pub(crate) fn can_go_forward(&self) -> bool {
        self.visited_pos + 1 < self.visited.len()
    }

    /// Step through visited pages (`delta` of -1 = back, +1 = forward).
    pub(crate) fn step_visited(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(next) = self.visited_pos.checked_add_signed(delta) else {
            return;
        };
        let Some(&(area, sub_page)) = self.visited.get(next) else {
            return;
        };
        self.visited_pos = next;
        self.active_area = area;
        self.active_subpage = sub_page;
        self.search.clear();
        cx.notify();
    }

    /// The active page's own body (main page, or the followed sub-page).
    pub(crate) fn active_body(&self) -> &PageBody {
        match self.active_subpage {
            Some(i) => &self.pages[self.active_area].sub_pages[i].body,
            None => &self.pages[self.active_area].body,
        }
    }

    pub(crate) fn go_to_area(&mut self, i: usize, cx: &mut Context<Self>) {
        self.navigate(i, None);
        // Root activation selects the page; only its disclosure control opens
        // the section anchors, as in the Settings navigation contract.
        self.search.clear();
        cx.notify();
    }

    /// Toggle a sidebar row's sub-section list without navigating
    /// (`docs/settings.md`).
    pub(crate) fn toggle_area_expanded(&mut self, i: usize, cx: &mut Context<Self>) {
        if !self.expanded_areas.remove(&i) {
            self.expanded_areas.insert(i);
        }
        cx.notify();
    }

    pub(super) fn navigation_focus_handle(
        &mut self,
        target: NavigationTarget,
        cx: &mut Context<Self>,
    ) -> FocusHandle {
        self.navigation_focus_handles
            .entry(target)
            .or_insert_with(|| cx.focus_handle())
            .clone()
    }

    pub(super) fn visible_navigation_targets(&self) -> Vec<NavigationTarget> {
        let mut targets = Vec::new();
        for page in 0..self.pages.len() {
            targets.push(NavigationTarget::area(page));
            if self.expanded_areas.contains(&page) {
                targets.extend(
                    self.section_labels_for_area(page)
                        .into_iter()
                        .map(|section| NavigationTarget::section(page, section)),
                );
            }
        }
        targets
    }

    /// Handle the keyboard contract of a focused settings tree row. GPUI
    /// 0.2.2 does not expose ARIA tree roles, so the native fallback keeps the
    /// important behavior explicit: arrows move focus, Enter/Space activate,
    /// and Left/Right controls disclosure.
    pub(crate) fn handle_navigation_key(
        &mut self,
        target: NavigationTarget,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match (target.section, key) {
            (Some(label), "enter" | "space") => self.go_to_section(target.area, label, cx),
            (None, "enter" | "space") => self.go_to_area(target.area, cx),
            (None, "right") if !self.expanded_areas.contains(&target.area) => {
                self.expanded_areas.insert(target.area);
                cx.notify();
            }
            (None, "right") => {
                if let Some(section) = self.section_labels_for_area(target.area).first().copied() {
                    let focus = self.navigation_focus_handle(
                        NavigationTarget::section(target.area, section),
                        cx,
                    );
                    window.focus(&focus);
                }
            }
            (None, "left") if self.expanded_areas.contains(&target.area) => {
                self.expanded_areas.remove(&target.area);
                cx.notify();
            }
            (Some(_), "left") => {
                self.expanded_areas.remove(&target.area);
                let focus = self.navigation_focus_handle(NavigationTarget::area(target.area), cx);
                window.focus(&focus);
                cx.notify();
            }
            (_, "down" | "up") => {
                let targets = self.visible_navigation_targets();
                if let Some(index) = targets.iter().position(|candidate| *candidate == target) {
                    let next = if key == "down" {
                        (index + 1).min(targets.len().saturating_sub(1))
                    } else {
                        index.saturating_sub(1)
                    };
                    if let Some(target) = targets.get(next).copied() {
                        let focus = self.navigation_focus_handle(target, cx);
                        window.focus(&focus);
                    }
                }
            }
            _ => return false,
        }
        true
    }

    /// Navigate to `area` (if needed) and scroll its content to `label`'s
    /// section (`docs/settings.md` — sub-level sidebar entries are
    /// scroll anchors, not pages).
    pub(crate) fn go_to_section(
        &mut self,
        area: usize,
        label: &'static str,
        cx: &mut Context<Self>,
    ) {
        self.navigate(area, None);
        self.expanded_areas.insert(area);
        self.search.clear();
        self.scroll_to_section = Some(label);
        cx.notify();
    }

    /// Section labels shown under a top-level sidebar row: the sections of the
    /// area's main page that have at least one applicable row, plus a trailing
    /// "Other" when leftover fields exist.
    pub(crate) fn section_labels_for_area(&self, area_idx: usize) -> Vec<&'static str> {
        let Some(page) = self.pages.get(area_idx) else {
            return Vec::new();
        };
        let PageBody::Generated(items) = &page.body;
        let leftover: Vec<AnyField> =
            crate::pages::leftover_fields(area_idx, &self.pages, &self.all_fields)
                .into_iter()
                .copied()
                .collect();
        crate::panes::generic::section_titles(items, &self.all_fields, &leftover, &self.hidden)
    }

    pub(crate) fn go_back_to_main_page(&mut self, cx: &mut Context<Self>) {
        self.active_subpage = None;
        cx.notify();
    }

    pub(crate) fn set_scope(&mut self, scope: SettingsScope, cx: &mut Context<Self>) {
        if scope == SettingsScope::Project
            && cx
                .try_global::<SettingsStore>()
                .and_then(|store| store.project_root())
                .is_none()
        {
            self.notify_error(
                cx,
                "Project settings unavailable",
                "Open a project before editing its settings.".to_string(),
            );
            return;
        }
        if scope == self.scope {
            return;
        }
        // Commit active editors before changing the write target. A keystroke
        // entered in User scope must never be saved into Project scope merely
        // because the user changed the selector before the blur event arrived.
        self.commit_active_text_input(cx);
        if let (Some(key), Some(input)) = (self.number_input_key, self.number_input.clone()) {
            self.commit_number_input(key, input.read(cx).value().to_string(), cx);
        }
        self.scope = scope;
        self.dropdown = None;
        cx.notify();
    }

    /// Recompute `search_results` from the current query — cheap (index is
    /// ~200 entries), called every render so keyboard/mouse selection always
    /// acts on what's on screen. A no-op (empty results) when the query is
    /// empty, which is also how the sidebar knows to fall back to the normal
    /// category list.
    pub(crate) fn refresh_search_results(&mut self, cx: &App) {
        self.refresh_hidden(cx);
        let rows = crate::search::search(&self.search_index, &self.search, 50);
        let value = |path: &str| self.path_value(path, cx);
        self.search_results =
            crate::search::reveal_hidden(rows, &self.all_fields, &self.pages, &value);
        if self.search_selected >= self.search_results.len() {
            self.search_selected = self.search_results.len().saturating_sub(1);
        }
    }

    /// Enter/click on a search result: navigate to its category (+ sub-page),
    /// clear the query, and schedule a scroll-to + highlight pulse once the
    /// target page has rendered (`render_generated_body` consumes
    /// `pending_scroll`).
    pub(crate) fn activate_search_hit(&mut self, target: SearchTarget, cx: &mut Context<Self>) {
        match target {
            SearchTarget::Field(idx) => {
                let Some(requested) = self.all_fields.get(idx).copied() else {
                    return;
                };
                // A row that does not apply lands on the control that shows it.
                let path = crate::visibility::reveal(requested.json_path, &|path| {
                    self.path_value(path, cx)
                });
                let Some(field) = self.field_by_path(path).copied() else {
                    return;
                };
                let Some(location) =
                    crate::pages::section_label_for_field(&self.pages, field.json_path)
                        .or_else(|| crate::pages::field_location(&self.pages, &field))
                else {
                    return;
                };
                let sub_page = location.sub_page_slug.and_then(|slug| {
                    self.pages[location.page_index]
                        .sub_pages
                        .iter()
                        .position(|page| page.slug == slug)
                });
                self.navigate(location.page_index, sub_page);
                self.expanded_areas.insert(location.page_index);
                self.scroll_to_section = location.section;
                self.pending_scroll = Some(field.json_path);
                self.set_highlight(field.json_path, cx);
            }
            SearchTarget::OwnerSurface(surface) => {
                let inline = self.services.surface(surface).is_some_and(|surface| {
                    surface.mode == labonair_settings::SettingsSurfaceMode::Inline
                });
                if inline {
                    self.show_surface(surface, cx);
                } else if let Err(error) = self.services.open_surface(surface, cx) {
                    tracing::error!("could not open Settings surface: {error}");
                }
            }
        }
        self.search.clear();
        self.search_results.clear();
        self.search_selected = 0;
        cx.notify();
    }

    pub(crate) fn navigate_to_json_path(&mut self, path: &str, cx: &mut Context<Self>) {
        let Some(index) = self
            .all_fields
            .iter()
            .position(|field| field.json_path == path)
        else {
            return;
        };
        self.activate_search_hit(SearchTarget::Field(index), cx);
    }

    pub(crate) fn copy_setting_link(&mut self, path: &'static str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(format!(
            "labonair://settings/{path}"
        )));
        self.last_copied_link_path = Some(path);
        cx.notify();
    }

    /// Pulse `json_path`'s row for ~1s (task step 4). `highlight_token`
    /// guards against a stale timer from an earlier jump clearing a
    /// highlight set by a later one.
    pub(crate) fn set_highlight(&mut self, json_path: &'static str, cx: &mut Context<Self>) {
        self.highlight_token = self.highlight_token.wrapping_add(1);
        let token = self.highlight_token;
        self.highlight = Some(json_path);
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(1000))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.highlight_token == token {
                    this.highlight = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }
}
