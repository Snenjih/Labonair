// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The `SettingsView` entity: its state struct, construction, lifecycle,
//! keyboard handling, the page-driven navigation (disclosure sections, scroll-spy,
//! sub-pages, custom top-level chrome), and the small render helpers + `Palette`.
//! The large per-pane render code lives in the sibling `panes/*` modules
//! (each a separate `impl SettingsView` block).

pub(crate) use gpui::prelude::FluentBuilder;
pub(crate) use gpui::{
    canvas, div, list, px, App, AppContext, Bounds, ClickEvent, ClipboardItem, Context, Entity,
    FocusHandle, Focusable, InteractiveElement, IntoElement, KeyDownEvent, ListAlignment,
    ListOffset, ListState, ParentElement, Pixels, Point, Render, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Task, Window,
};
pub(crate) use serde_json::Value;
pub(crate) use tokio::runtime::Handle as TokioHandle;

pub(crate) use labonair_notifications::{notification_center, Notification};
use labonair_settings::content::appearance::PaneHighlightColor;
pub(crate) use labonair_settings::{
    enqueue_user_settings_write, Settings as _, SettingsStore, ThemeSettings, UserSettingsWrite,
};
pub(crate) use labonair_settings_content::appearance::PaneLayout;
pub(crate) use labonair_theme::ThemeStore;
pub(crate) use labonair_ui_kit::{
    button, checkbox, h_stack, icon_button_builder, keybinding_hint, number_field,
    search_clear_button, search_field, search_input, segmented_control, select_popover,
    select_trigger, select_trigger_disabled, text_field, text_field_surface, text_input, v_stack,
    ButtonSize, ButtonVariant, IconButtonShape, IconName, InputEvent, InputState, NavPill, NavStep,
    Palette, SegmentSize, SegmentVariant, SelectOption, SelectPopoverAnchor, TextFieldState,
    SELECT_SEARCH_THRESHOLD,
};
pub(crate) use labonair_ui_kit::{
    category_icon, preview_tile, preview_tile_group, settings_group, settings_row, slider_control,
    CategoryIcon, ListItem, SliderEvent, SliderScale, SliderState,
};

pub(crate) use labonair_ui_kit::{ColorChoice, ColorPicker, ColorPickerEvent};

pub(crate) use crate::apply::*;
pub(crate) use crate::pages::*;
pub(crate) use crate::schema::*;
pub(crate) use crate::search::{SearchIndex, SearchRow, SearchTarget};
pub(crate) use crate::services::{SettingsFileTarget, SettingsServices, SettingsSurfaceId};
pub(crate) use crate::window::*;

use std::collections::{HashMap, HashSet};

mod area_nav;
mod diagnostics;
mod field_values;
mod header;
mod inputs;
mod keys;
mod navigation;
mod slider;

const SELECT_MENU_PAGE_SIZE: usize = 10;

fn select_menu_next_index(current: usize, len: usize, key: &str) -> Option<usize> {
    let last = len.checked_sub(1)?;
    Some(match key {
        "up" => {
            if current == 0 {
                last
            } else {
                current - 1
            }
        }
        "down" => {
            if current >= last {
                0
            } else {
                current + 1
            }
        }
        "home" => 0,
        "end" => last,
        "pageup" => current.saturating_sub(SELECT_MENU_PAGE_SIZE),
        "pagedown" => current.saturating_add(SELECT_MENU_PAGE_SIZE).min(last),
        _ => return None,
    })
}

/// Which Settings layer supplies a field's effective value. A thin display-
/// only mirror of `labonair_settings::SettingsLayer` — kept separate so this
/// crate never has to match on `SettingsLayer::Project(WorktreeId)` or other
/// payloads just to show where an override came from.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SettingSource {
    Default,
    User,
    Project,
    Script(Option<usize>),
}

impl SettingSource {
    pub(crate) fn modified_in(self) -> Option<String> {
        match self {
            Self::Default => None,
            Self::User => Some("user settings".into()),
            Self::Project => Some("project settings".into()),
            Self::Script(Some(line)) => Some(format!("init.lua:{line}")),
            Self::Script(None) => Some("init.lua".into()),
        }
    }

    pub(crate) fn is_script(self) -> bool {
        matches!(self, Self::Script(_))
    }
}

/// The file a Settings UI edit targets. This is deliberately a scope selector,
/// not a second category system: the Settings owner still owns the seven value
/// areas and project writes are checked against its whitelist.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SettingsScope {
    #[default]
    User,
    Project,
}

impl SettingsScope {
    pub(crate) fn token(self) -> &'static str {
        match self {
            SettingsScope::User => "user",
            SettingsScope::Project => "project",
        }
    }

    pub(crate) fn from_token(token: &str) -> Option<Self> {
        match token {
            "user" => Some(Self::User),
            "project" => Some(Self::Project),
            _ => None,
        }
    }

    fn file_target(self) -> SettingsFileTarget {
        match self {
            SettingsScope::User => SettingsFileTarget::User,
            SettingsScope::Project => SettingsFileTarget::Project,
        }
    }
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub(crate) struct NavigationTarget {
    area: usize,
    section: Option<&'static str>,
}

impl NavigationTarget {
    fn area(area: usize) -> Self {
        Self {
            area,
            section: None,
        }
    }

    fn section(area: usize, section: &'static str) -> Self {
        Self {
            area,
            section: Some(section),
        }
    }
}

pub struct SettingsView {
    pub(crate) theme: Entity<ThemeStore>,
    pub(crate) services: SettingsServices,
    pub(crate) tokio: TokioHandle,
    /// Index into `self.pages` — the active visible Settings category.
    pub(crate) active_area: usize,
    /// Index into `self.pages[active_area].sub_pages`, when a `SubPageLink`
    /// has been followed (rule 1).
    pub(crate) active_subpage: Option<usize>,
    /// Explicit persistence target shown in the header.
    pub(crate) scope: SettingsScope,
    pub(crate) search: String,
    /// The real UI-kit search input. `search` remains the view-level query so
    /// keyboard navigation and the fuzzy index keep their existing contract.
    pub(crate) search_input: Option<Entity<InputState>>,
    pub(crate) search_input_focused: bool,
    pub(crate) _search_input_subscription: Option<Subscription>,
    /// Native editors for every text setting. Entities stay stable while the
    /// virtualized content list mounts/unmounts rows, so tab focus, selection,
    /// clipboard, IME, and undo/redo do not depend on a row being rebuilt.
    pub(crate) text_inputs: HashMap<&'static str, Entity<InputState>>,
    pub(crate) text_input_key: Option<&'static str>,
    pub(crate) _text_input_subscriptions: Vec<Subscription>,
    /// Native editor for the one active numeric value, matching the text
    /// field lifecycle while keeping ordinary rows lightweight.
    pub(crate) number_input: Option<Entity<InputState>>,
    pub(crate) number_input_key: Option<&'static str>,
    pub(crate) _number_input_subscription: Option<Subscription>,
    /// An open `Select` dropdown (json_path + anchor position + options),
    /// drawn as a deferred floating layer so it escapes the scroll clip.
    pub(crate) dropdown: Option<SelectMenu>,
    /// Virtualized options for the active select/font picker.
    pub(crate) select_list: ListState,
    /// Each select trigger's window-space bounds from the last paint, keyed by
    /// `json_path`. The open dropdown anchors to `bounds.bottom_left()` so it
    /// drops from the trigger, not from wherever inside it the click landed.
    pub(crate) select_bounds: HashMap<&'static str, Bounds<Pixels>>,
    /// Scanned system font family names for the `FontFamily` picker, loaded
    /// once asynchronously when the window opens.
    pub(crate) system_fonts: Vec<SharedString>,
    pub(crate) font_loading: bool,
    pub(crate) font_loaded: bool,
    pub(crate) font_error: Option<String>,
    /// Background-host status block (see `crate::background_host`).
    pub(crate) host: crate::background_host::HostBlock,
    pub(crate) focus: FocusHandle,
    /// Every generated field (`crate::schema::all_fields()`), computed once.
    pub(crate) all_fields: Vec<AnyField>,
    /// Visible field and capability pages composed from the owner registry.
    pub(crate) pages: Vec<SettingsPage>,
    /// Top-level sidebar rows whose sub-section list is expanded
    /// (`docs/settings.md`). Toggled only by the row's
    /// disclosure chevron; selecting a category does not expand it.
    pub(crate) expanded_areas: HashSet<usize>,
    /// Stable focus handles for visible category and section rows. These
    /// allow tree-style arrow navigation to move native focus between rows.
    pub(crate) navigation_focus_handles: HashMap<NavigationTarget, FocusHandle>,
    /// A section label the sidebar asked to scroll the content area to,
    /// consumed by `render_generated_body` once the section rows are built.
    pub(crate) scroll_to_section: Option<&'static str>,
    /// Scroll position of the active generated page's content, tracked so
    /// the jump bar can scroll-to-section and highlight the section that is
    /// currently topmost (rule 1's scroll-spy).
    /// State for the virtualized variable-height content list.
    pub(crate) content_list: ListState,
    pub(crate) content_list_key: Option<String>,
    /// Block titles of the current content list, to splice (not reset) when a
    /// visibility change adds or removes a section.
    pub(crate) content_list_titles: Vec<Option<&'static str>>,
    /// Rows that do not apply right now (`crate::visibility`).
    pub(crate) hidden: HashSet<&'static str>,
    /// Live terminal sample above the Terminal page, built on first use.
    pub(crate) editor_preview: Option<Entity<crate::editor_preview::EditorPreview>>,
    pub(crate) terminal_preview: Option<Entity<crate::terminal_preview::TerminalPreview>>,
    /// Every SettingsContent field, indexed once (`open()`) — never rebuilt
    /// per keystroke.
    pub(crate) search_index: SearchIndex,
    /// The current query's scored, category-grouped hits — recomputed
    /// whenever `search` changes, cached so `on_key`'s Up/Down/Enter can act
    /// on the same list the sidebar is showing.
    pub(crate) search_results: Vec<SearchRow>,
    /// Index into `search_results` for keyboard navigation.
    pub(crate) search_selected: usize,
    /// The setting path whose Labonair deep-link was most recently copied.
    pub(crate) last_copied_link_path: Option<&'static str>,
    /// A field's `json_path` currently pulsing (jumped-to via search),
    /// cleared by a short timer.
    pub(crate) highlight: Option<&'static str>,
    /// Bumped on every `set_highlight` call so a stale timer from an earlier
    /// jump can't clear a highlight set by a later one.
    pub(crate) highlight_token: u64,
    /// A field's `json_path` to scroll to once its (now-current) page has
    /// rendered its rows — set by a search jump, consumed by
    /// `render_generated_body`.
    pub(crate) pending_scroll: Option<&'static str>,
    /// Fingerprint of the settings diagnostics most recently published to the
    /// app-wide notification registry. This prevents watcher-triggered
    /// repaints from creating duplicate notifications while still allowing a
    /// changed problem to be reported again.
    pub(crate) published_diagnostics: Option<String>,
    // grouped cards, sliders, inline owner surfaces, page history.
    /// One `SliderState` per slider field, created lazily by the renderer.
    pub(crate) slider_states: HashMap<&'static str, Entity<SliderState>>,
    pub(crate) _slider_subscriptions: Vec<Subscription>,
    /// One `ColorPicker` per colour field, created lazily by the renderer.
    pub(crate) color_pickers: HashMap<&'static str, Entity<ColorPicker>>,
    pub(crate) _color_subscriptions: Vec<Subscription>,
    /// Coalesced file write for slider changes already applied to the live store.
    pub(crate) pending_slider_write: Option<UserSettingsWrite>,
    pub(crate) slider_commit: Task<()>,
    /// Embedded views of inline owner surfaces, built once per window. The
    /// owner keeps all state; these are only the Settings-side handles.
    pub(crate) inline_views: HashMap<SettingsSurfaceId, gpui::AnyView>,
    pub(crate) command_confirmation: Option<crate::confirmation::PendingCommandConfirmation>,
    /// Visited `(page, sub-page)` locations for the header's back/forward.
    pub(crate) visited: Vec<(usize, Option<usize>)>,
    pub(crate) visited_pos: usize,
}

pub(crate) struct SelectMenu {
    pub(crate) key: &'static str,
    /// `(serialized token to store, human label to show)`.
    pub(crate) options: Vec<(SharedString, SharedString)>,
    pub(crate) at: Point<Pixels>,
    /// The `"(default)"` font entry — selecting it clears the pref to `""`.
    pub(crate) default_sentinel: Option<SharedString>,
    /// Keyboard highlight inside the open options list.
    pub(crate) highlighted: usize,
}

impl SettingsView {
    pub fn new(
        theme: Entity<ThemeStore>,
        services: SettingsServices,
        tokio: TokioHandle,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&theme, |_, _, cx| cx.notify()).detach();
        // The layered `SettingsStore` notifies on every write —
        // including ones this window did not make itself (e.g. a project
        // `.labonair/settings.json` edit) — so override sources / values stay
        // live without a bespoke observer list.
        if cx.has_global::<SettingsStore>() {
            cx.observe_global::<SettingsStore>(|this, cx| {
                this.publish_settings_diagnostics(cx);
                cx.notify();
            })
            .detach();
        }
        // Deep-link: jump to the requested area/section slug when another
        // part of the app asks for one while this window is open.
        cx.observe_global::<SettingsTarget>(|this, cx| {
            match cx
                .try_global::<SettingsTarget>()
                .cloned()
                .unwrap_or_default()
            {
                SettingsTarget::Home => {}
                SettingsTarget::Page(slug) => {
                    this.navigate_to_slug(slug);
                    this.search.clear();
                    cx.notify();
                }
                SettingsTarget::Field(path) => {
                    this.navigate_to_json_path(&path, cx);
                }
            }
        })
        .detach();
        let all_fields = all_fields();
        let surfaces = services.surfaces();
        let pages = pages(&surfaces);
        let search_index = SearchIndex::build(&all_fields, &pages, &surfaces);
        // Sessions & Host tops the rail, but the window still opens on General.
        let home = pages.iter().position(|p| p.key == "general").unwrap_or(0);
        Self {
            theme,
            services,
            tokio,
            active_area: home,
            active_subpage: None,
            scope: SettingsScope::User,
            search: String::new(),
            search_input: None,
            search_input_focused: false,
            _search_input_subscription: None,
            text_inputs: HashMap::new(),
            text_input_key: None,
            _text_input_subscriptions: Vec::new(),
            number_input: None,
            number_input_key: None,
            _number_input_subscription: None,
            dropdown: None,
            select_list: ListState::new(0, ListAlignment::Top, px(320.0)),
            select_bounds: HashMap::new(),
            system_fonts: Vec::new(),
            font_loading: false,
            font_loaded: false,
            font_error: None,
            host: Default::default(),
            focus: cx.focus_handle(),
            all_fields,
            pages,
            // The active category is visible immediately; other categories are
            // collapsed until disclosed, matching the dense tree navigation.
            expanded_areas: HashSet::new(),
            navigation_focus_handles: HashMap::new(),
            scroll_to_section: None,
            content_list: ListState::new(0, ListAlignment::Top, px(120.0)),
            content_list_key: None,
            content_list_titles: Vec::new(),
            hidden: HashSet::new(),
            editor_preview: None,
            terminal_preview: None,
            search_index,
            search_results: Vec::new(),
            search_selected: 0,
            last_copied_link_path: None,
            highlight: None,
            highlight_token: 0,
            pending_scroll: None,
            published_diagnostics: None,
            slider_states: HashMap::new(),
            _slider_subscriptions: Vec::new(),
            color_pickers: HashMap::new(),
            _color_subscriptions: Vec::new(),
            pending_slider_write: None,
            slider_commit: Task::ready(()),
            inline_views: HashMap::new(),
            command_confirmation: None,
            visited: vec![(home, None)],
            visited_pos: 0,
        }
    }

    /// Close request from Esc / the header close button. This destroys the OS window (GPUI 0.2.2 has no per-window hide); the shared
    /// `SettingsStore` keeps all persistent state so the next open is
    /// instant and lossless.
    pub(crate) fn request_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_pending_slider(cx);
        cx.set_global(SettingsWindowRef { handle: None });
        cx.set_global(SettingsCommandViewRef::default());
        self.cancel_text_input(cx);
        self.cancel_number_input(cx);
        window.remove_window();
    }

    pub(crate) fn notify(&self, cx: &mut Context<Self>, n: Notification) {
        notification_center(cx).update(cx, |c, cx| {
            c.push(n, cx);
        });
    }

    pub(crate) fn notify_error(&self, cx: &mut Context<Self>, title: &'static str, body: String) {
        self.notify(
            cx,
            Notification::problem_titled(&crate::problems::OPERATION_FAILED, title, body)
                .toast_for(std::time::Duration::from_secs(8)),
        );
    }

    // ── key handling ──────────────────────────────────────────────────────
}

impl Focusable for SettingsView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.scope == SettingsScope::Project
            && cx
                .try_global::<SettingsStore>()
                .and_then(|store| store.project_root())
                .is_none()
        {
            self.scope = SettingsScope::User;
            self.dropdown = None;
        }
        self.ensure_search_input(window, cx);
        self.sync_search_input(window, cx);
        self.ensure_text_inputs(window, cx);
        self.sync_text_inputs(window, cx);
        let mut c = Palette::from_theme(self.theme.read(cx));
        let floating_sidebar = ThemeSettings::try_get(cx)
            .is_none_or(|settings| settings.pane_layout() == PaneLayout::Comfortable);
        // Responsive content: spacing and control sizes grow with the window.
        let scale = content_scale(f32::from(window.viewport_size().width));
        c.density *= scale;
        c.ui_font_scale *= scale;
        let searching = !self.search.trim().is_empty();
        // recompute every render so Up/Down/Enter and mouse clicks
        // always act on what's currently on screen (cheap — ~200 entries).
        self.refresh_search_results(cx);

        let search_editor = self
            .search_input
            .as_ref()
            .map(|input| search_input(input, c).into_any_element())
            .unwrap_or_else(|| div().into_any_element());
        let clear_button = if searching {
            Some(
                search_clear_button(
                    "settings-clear-search",
                    c,
                    cx.listener(|this, _: &ClickEvent, _window, cx| {
                        this.search.clear();
                        this.search_results.clear();
                        this.search_selected = 0;
                        cx.notify();
                    }),
                )
                .into_any_element(),
            )
        } else {
            None
        };
        let search_box = search_field(
            "settings-search",
            c,
            self.search_input_focused,
            search_editor,
            clear_button,
        )
        // The sidebar's 2-unit flex gap contributes to this separation, so a
        // 10-unit explicit margin keeps the total at 12 units.
        .mb(c.space(10.0));

        // Categories with no owner-backed values remain in the parity
        // crosswalk until their capability provides a real Settings surface.
        let sidebar_pages: Vec<_> = self
            .pages
            .iter()
            .map(|page| (page.key, page.title))
            .collect();
        let mut sidebar_items: Vec<gpui::AnyElement> = Vec::new();
        for (i, (key, title)) in sidebar_pages.into_iter().enumerate() {
            // Groups set apart by gaps: Sessions & Host, look and
            // basics, the other value categories (from Editor), the owner pages.
            if key == "general" || key == "editor" || i == labonair_settings::FIRST_OWNER_PAGE_INDEX
            {
                sidebar_items.push(div().h(c.space(14.0)).into_any_element());
            }
            sidebar_items.push(self.render_area_navigation(i, key, title, &c, cx));
        }
        let sidebar_body = div()
            .id("settings-sidebar-list")
            .flex()
            .flex_col()
            .gap(c.space(2.0))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .children(sidebar_items)
            .into_any_element();

        let sidebar = div()
            .id("settings-sidebar")
            // Responsive rail: ~22% of the window, clamped to a sane range.
            .w(px(
                (f32::from(window.viewport_size().width) * 0.22).clamp(226.0, 320.0)
            ))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(c.space(2.0))
            .px(c.space(10.0))
            .pt(c.space(40.0))
            .pb(c.space(10.0))
            .overflow_hidden()
            // `docs/settings.md`: the nav rail sits on its own
            // `--sidebar` surface, distinct from the `--card` content area.
            .bg(c.sidebar)
            .border_color(c.sidebar_border)
            .when(floating_sidebar, |sidebar| {
                sidebar.m(c.space(8.0)).border_1().rounded(px(c.radius.lg))
            })
            .when(!floating_sidebar, |sidebar| sidebar.border_r_1())
            .child(search_box)
            .child(sidebar_body)
            .child(
                div()
                    .mt_auto()
                    .pt(c.space(8.0))
                    .border_t_1()
                    .border_color(c.sidebar_border)
                    .child(keybinding_hint("Navigate", ["↑", "↓", "Enter"], c)),
            );

        let body = self.render_body(window, &c, cx);

        let header = self.render_header(&c, cx);

        // The navigation rail spans the full Settings surface. Scope and JSON
        // actions live in the content pane above its virtualized field list.
        // Keeping these as sibling columns matches the native Settings layout
        // and leaves the sidebar visually continuous beside both header/body.
        let content_pane = div()
            .flex_1()
            .min_w(px(400.0))
            .min_h_0()
            .flex()
            .flex_col()
            .bg(c.bg)
            .child(header)
            .child(body);
        let content = div()
            .flex_1()
            .min_h_0()
            .flex()
            .child(sidebar)
            .child(content_pane);

        let card = labonair_ui_kit::themed_root(self.theme.read(cx))
            .id("settings-card")
            .track_focus(&self.focus)
            .key_context("Settings")
            .flex()
            .text_color(c.fg)
            .on_key_down(cx.listener(Self::on_key))
            .child(content)
            .children(self.render_overlay(&c, cx))
            .children(self.render_command_confirmation(window, &c, cx));

        card.size_full().into_any_element()
    }
}

/// Content scale for a Settings window of `width` px: 1.0 up to 1000 px,
/// growing linearly to 1.25 at 1400 px and beyond.
fn content_scale(width: f32) -> f32 {
    (1.0 + (width - 1000.0) / 400.0 * 0.25).clamp(1.0, 1.25)
}

#[cfg(test)]
mod content_scale_tests {
    use super::content_scale;

    #[test]
    fn scale_is_clamped_between_one_and_one_and_a_quarter() {
        assert_eq!(content_scale(640.0), 1.0);
        assert_eq!(content_scale(1200.0), 1.125);
        assert_eq!(content_scale(3000.0), 1.25);
    }
}

#[cfg(test)]
mod select_menu_navigation_tests {
    use super::select_menu_next_index;

    #[test]
    fn selection_navigation_wraps_and_jumps_by_boundaries_and_pages() {
        assert_eq!(select_menu_next_index(0, 3, "up"), Some(2));
        assert_eq!(select_menu_next_index(2, 3, "down"), Some(0));
        assert_eq!(select_menu_next_index(2, 12, "home"), Some(0));
        assert_eq!(select_menu_next_index(2, 12, "end"), Some(11));
        assert_eq!(select_menu_next_index(8, 12, "pageup"), Some(0));
        assert_eq!(select_menu_next_index(3, 12, "pagedown"), Some(11));
        assert_eq!(select_menu_next_index(0, 0, "down"), None);
        assert_eq!(select_menu_next_index(0, 3, "left"), None);
    }
}

#[cfg(test)]
mod setting_source_tests {
    use super::SettingSource;

    #[test]
    fn only_overrides_have_a_modified_source_label() {
        assert_eq!(SettingSource::Default.modified_in(), None);
        assert_eq!(
            SettingSource::User.modified_in().as_deref(),
            Some("user settings")
        );
        assert_eq!(
            SettingSource::Project.modified_in().as_deref(),
            Some("project settings")
        );
        assert_eq!(
            SettingSource::Script(Some(12)).modified_in().as_deref(),
            Some("init.lua:12")
        );
    }
}
