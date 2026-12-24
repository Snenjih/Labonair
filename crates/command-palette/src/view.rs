// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! [`CommandPalette`]: the `Cmd+P` modal overlay.
//!
//! The view owns navigation, selection, keyboard handling and presentation
//! only. Row content comes from the pure `rows` module (cached per input
//! change), settings from `settings_read`, and everything a row *does* is
//! emitted as a [`PaletteEvent`] for the composition root to route to the
//! owning capability.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::prelude::FluentBuilder;
use gpui::{
    div, list, px, AnyElement, App, AppContext as _, ClickEvent, Context, DismissEvent, Entity,
    EventEmitter, FocusHandle, Focusable, FontWeight, HighlightStyle, InteractiveElement,
    IntoElement, KeyDownEvent, ListAlignment, ListState, MouseButton, MouseDownEvent,
    ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, StyledText,
    Subscription, Window,
};

use labonair_command_palette_core::CommandSubmenu;
use labonair_commands_core::{CommandContext, CommandId, PreviewRequest};
use labonair_ui_kit::{
    button, empty_state, list_header, list_separator, modal_overlay, search_input, text_field,
    ButtonSize, ButtonVariant, IconName, InputEvent, InputState, ListItem, MotionExt, Palette,
    UiTheme,
};

use crate::learning::{self, LearningProfile};
use crate::model::{PaletteData, PaletteEvent};
use crate::persistence::{self, PersistOperation, PersistOutput, PersistenceQueue};
use crate::recent;
use crate::rows::{
    build_page, page_placeholder, page_title, PageRows, PaletteRow, RowContext, RowKey,
};
use crate::settings_read::{self as prefs, Position};
use crate::smart_search::{PaletteMode, SearchIndex};
use labonair_command_palette_core::PaletteWorkspace;

/// Inputs the cached rows depend on. When none changed, a render, key press or
/// click reuses the previous build instead of re-ranking every command.
#[derive(Clone, PartialEq)]
struct RowsKey {
    page: Option<CommandSubmenu>,
    query: String,
    carry: Option<Vec<String>>,
    mode: PaletteMode,
    context: Option<CommandContext>,
    show_recent: bool,
    personalize: bool,
    history_size: usize,
    data_rev: u64,
    recent_rev: u64,
    learning_rev: u64,
}

#[derive(Clone)]
struct PendingLearningEvent {
    id: CommandId,
    query: String,
    context: Option<CommandContext>,
    timestamp: i64,
}

/// Vertical placement of the palette card: top padding and whether it is
/// centred in the window. "top" hugs the titlebar, "high" sits in the upper
/// fifth, "center" is vertically centred.
fn overlay_top(position: Position, viewport_height: gpui::Pixels, k: f32) -> (gpui::Pixels, bool) {
    match position {
        Position::Center => (px(0.0), true),
        Position::High => (viewport_height * 0.2, false),
        Position::Top => (px(40.0 * k), false),
    }
}

/// Fixed card height (11 rows plus header and footer): the card never grows or
/// shrinks with the number of results or the page.
const CARD_HEIGHT: f32 = 640.0;

/// The Cmd+P command palette overlay.
pub struct CommandPalette<W, Th> {
    theme: Entity<Th>,
    workspace: Entity<W>,
    open: bool,
    /// Navigation stack below the root: empty at rest, pushed on drill-in.
    pages: Vec<CommandSubmenu>,
    query: String,
    query_input: Option<Entity<InputState>>,
    /// Previous pick of a multi-step flow (see `SubmenuAction::Drill`).
    carry: Option<Vec<String>>,
    _query_input_subscription: Option<Subscription>,
    selected: usize,
    data: PaletteData,
    search_index: SearchIndex,
    data_rev: u64,
    recent: Vec<CommandId>,
    recent_rev: u64,
    recent_dirty: bool,
    /// Persisted names not yet resolved (the file loads off-thread and the
    /// command list arrives separately).
    pending_recent: Option<Vec<String>>,
    learning: LearningProfile,
    learning_loaded: bool,
    pending_learning: Vec<PendingLearningEvent>,
    history_load_generation: u64,
    learning_rev: u64,
    persistence: PersistenceQueue,
    rows_cache: RefCell<Option<(RowsKey, Rc<PageRows>)>>,
    /// Revert action of the page whose row preview is currently applied.
    preview_reset: Option<PreviewRequest>,
    last_preview: Option<PreviewRequest>,
    list_state: ListState,
    list_layout: ListLayout,
    scroll_to_selected: bool,
    focus: FocusHandle,
}

/// One virtualized list entry: section headers and separators are entries
/// next to the result rows (by index into `PageRows::rows`).
#[derive(Debug, Clone, PartialEq, Eq)]
enum ListEntry {
    Separator,
    Header(SharedString),
    Row(usize),
}

/// The flattened entries for one `PageRows`, rebuilt only when the rows or the
/// grouping preference change.
#[derive(Default)]
struct ListLayout {
    source: Option<(Rc<PageRows>, bool)>,
    entries: Vec<ListEntry>,
}

fn build_entries(sections: &[&SharedString], grouped: bool) -> Vec<ListEntry> {
    let mut entries = Vec::with_capacity(sections.len() + 8);
    let mut last_section: Option<&SharedString> = None;
    for (i, section) in sections.iter().enumerate() {
        if grouped && last_section != Some(*section) {
            if i > 0 {
                entries.push(ListEntry::Separator);
            }
            entries.push(ListEntry::Header((*section).clone()));
            last_section = Some(*section);
        }
        entries.push(ListEntry::Row(i));
    }
    entries
}

impl<W: 'static, Th: 'static> EventEmitter<PaletteEvent> for CommandPalette<W, Th> {}

/// Emitted so a hosting `ModalLayer` can drop the palette when it closes itself
/// (Esc / overlay click / a pick).
impl<W: 'static, Th: 'static> EventEmitter<DismissEvent> for CommandPalette<W, Th> {}

impl<W, Th> CommandPalette<W, Th>
where
    W: PaletteWorkspace + 'static,
    Th: UiTheme + 'static,
{
    pub fn new(theme: Entity<Th>, workspace: Entity<W>, cx: &mut Context<Self>) -> Self {
        // Both history files are read off the UI thread; the palette is usable
        // immediately while the local profile loads.
        cx.spawn(async move |this, cx| {
            let generation = 0;
            let (names, profile) = cx
                .background_executor()
                .spawn(async { persistence::load() })
                .await;
            this.update(cx, |this, cx| {
                this.apply_history_load(names, profile, generation, cx);
            })
            .ok();
        })
        .detach();
        Self {
            theme,
            workspace,
            open: false,
            pages: Vec::new(),
            query: String::new(),
            query_input: None,
            carry: None,
            _query_input_subscription: None,
            selected: 0,
            data: PaletteData::default(),
            search_index: SearchIndex::default(),
            data_rev: 0,
            recent: Vec::new(),
            recent_rev: 0,
            recent_dirty: false,
            pending_recent: None,
            learning: LearningProfile::default(),
            learning_loaded: false,
            pending_learning: Vec::new(),
            history_load_generation: 0,
            learning_rev: 0,
            persistence: PersistenceQueue::default(),
            rows_cache: RefCell::new(None),
            preview_reset: None,
            last_preview: None,
            list_state: ListState::new(0, ListAlignment::Top, px(240.0)),
            list_layout: ListLayout::default(),
            scroll_to_selected: false,
            focus: cx.focus_handle(),
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Refresh the live-state snapshot (on open and when background state
    /// changes).
    pub fn set_data(&mut self, data: PaletteData, cx: &mut Context<Self>) {
        self.search_index = SearchIndex::from_data(&data);
        self.data = data;
        self.data_rev += 1;
        self.resolve_recent();
        if self.learning_loaded && !self.data.commands.is_empty() {
            let ids: Vec<_> = self
                .data
                .commands
                .iter()
                .map(|command| command.id)
                .collect();
            if self.learning.retain_ids(&ids) {
                self.learning_rev += 1;
                self.enqueue_persistence(PersistOperation::SaveLearning(self.learning.clone()), cx);
            }
        }
    }

    fn apply_history_load(
        &mut self,
        names: Vec<String>,
        profile: LearningProfile,
        generation: u64,
        cx: &mut Context<Self>,
    ) {
        if generation != self.history_load_generation || self.learning_loaded {
            return;
        }
        let selected_key = self
            .open
            .then(|| {
                self.rows(cx)
                    .rows
                    .get(self.selected)
                    .map(|row| row.key.clone())
            })
            .flatten();
        self.pending_recent = Some(names);
        self.resolve_recent();
        self.learning = profile;
        let ids: Vec<_> = self
            .data
            .commands
            .iter()
            .map(|command| command.id)
            .collect();
        let pruned = !ids.is_empty() && self.learning.retain_ids(&ids);
        self.learning_loaded = true;
        let pending = std::mem::take(&mut self.pending_learning);
        for event in &pending {
            self.learning
                .record(event.id, &event.query, event.context, event.timestamp);
        }
        self.learning_rev += 1;
        if !pending.is_empty() || pruned {
            self.enqueue_persistence(PersistOperation::SaveLearning(self.learning.clone()), cx);
        }
        if self.open {
            let rows = self.rows(cx);
            if let Some(key) = selected_key {
                if let Some(index) = rows.rows.iter().position(|row| row.key == key) {
                    self.selected = index;
                } else {
                    self.selected = 0;
                }
            } else {
                self.selected = 0;
            }
            self.scroll_to_selected = true;
            self.sync_preview(cx);
        }
        cx.notify();
    }

    /// The submenu currently shown (`None` = root command list).
    fn page(&self) -> Option<CommandSubmenu> {
        self.pages.last().copied()
    }

    /// Turn persisted action names into ids once the command list is known.
    fn resolve_recent(&mut self) {
        if self.data.commands.is_empty() {
            return;
        }
        let Some(names) = self.pending_recent.take() else {
            return;
        };
        let lookup: std::collections::HashMap<&str, CommandId> = self
            .data
            .commands
            .iter()
            .map(|c| (c.id.action_name(), c.id))
            .collect();
        let mut resolved = recent::resolve(&names, &lookup);
        // Anything run before the file finished loading stays in front.
        resolved.retain(|id| !self.recent.contains(id));
        self.recent.extend(resolved);
        self.recent_rev += 1;
    }

    // ── open / close / navigation ───────────────────────────────────────────

    pub fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open {
            self.close(cx);
        } else {
            self.open(window, cx);
        }
    }

    pub fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open = true;
        self.pages.clear();
        self.carry = None;
        self.query.clear();
        self.selected = 0;
        self.reset_query_input(window, cx);
        cx.notify();
    }

    /// Open the palette navigated straight to `page` (e.g. `Cmd+Shift+N` →
    /// the Hosts page).
    pub fn open_to_submenu(
        &mut self,
        page: CommandSubmenu,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open(window, cx);
        self.pages.push(page);
        self.reset_query_input(window, cx);
        self.sync_preview(cx);
        cx.notify();
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        let was_open = self.open;
        self.open = false;
        self.query.clear();
        self.query_input = None;
        self._query_input_subscription = None;
        self.pages.clear();
        self.selected = 0;
        self.end_preview(cx);
        self.flush_recent(cx);
        if was_open {
            cx.emit(DismissEvent);
        }
        cx.notify();
    }

    fn reset_query_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let placeholder = page_placeholder(&self.data, self.page());
        let input = cx.new(|cx| text_field(window, cx).placeholder(placeholder));
        let subscription = cx.subscribe(&input, |this, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.query = input.read(cx).value().to_string();
                this.selected = 0;
                this.scroll_to_selected = true;
                if this.open {
                    this.sync_preview(cx);
                }
                cx.notify();
            }
        });
        input.update(cx, |input, cx| input.focus(window, cx));
        self.query_input = Some(input);
        self._query_input_subscription = Some(subscription);
    }

    fn set_query(&mut self, query: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.query = query.to_string();
        self.selected = 0;
        if let Some(input) = self.query_input.clone() {
            let value = query.to_string();
            input.update(cx, move |input, cx| input.set_value(value, window, cx));
        }
        cx.notify();
    }

    /// Reset per-page state after the page stack changed.
    fn enter_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.query.clear();
        self.selected = 0;
        self.scroll_to_selected = true;
        self.reset_query_input(window, cx);
        self.sync_preview(cx);
        cx.notify();
    }

    fn navigate(&mut self, page: CommandSubmenu, window: &mut Window, cx: &mut Context<Self>) {
        self.pages.push(page);
        self.enter_page(window, cx);
    }

    fn go_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pages.pop().is_some() {
            self.carry = None;
            self.enter_page(window, cx);
        }
    }

    /// Breadcrumb jump: `index` 0 is the root, `n` the n-th submenu.
    fn go_back_to(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index < self.pages.len() {
            self.pages.truncate(index);
            self.carry = None;
            self.enter_page(window, cx);
        }
    }

    // ── live preview ────────────────────────────────────────────────────────

    /// Apply the highlighted row's preview, or revert an applied one. Only
    /// emits on change, so moving within a page does not spam the owner.
    fn sync_preview(&mut self, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        let rows = self.rows(cx);
        let wanted = rows
            .rows
            .get(self.selected)
            .and_then(|row| row.preview.clone());
        match wanted {
            Some(preview) => {
                if self.last_preview.as_ref() != Some(&preview) {
                    self.last_preview = Some(preview.clone());
                    self.preview_reset = self.page().and_then(|page| {
                        self.data
                            .submenus
                            .get(page)
                            .and_then(|s| s.descriptor.preview_reset.clone())
                    });
                    cx.emit(PaletteEvent::Preview(preview));
                }
            }
            None => self.end_preview(cx),
        }
    }

    fn end_preview(&mut self, cx: &mut Context<Self>) {
        self.last_preview = None;
        if let Some(reset) = self.preview_reset.take() {
            cx.emit(PaletteEvent::PreviewReset(reset));
        }
    }

    // ── rows ────────────────────────────────────────────────────────────────

    fn active_context(&self, cx: &App) -> Option<CommandContext> {
        self.workspace.read(cx).palette_active_context(cx)
    }

    /// The rows of the current page, rebuilt only when an input changed.
    fn rows(&self, cx: &App) -> Rc<PageRows> {
        let show_recent = prefs::show_recent(cx);
        let personalize = prefs::personalize_search(cx);
        let history_size = prefs::history_size(cx);
        let key = RowsKey {
            page: self.page(),
            query: self.query.clone(),
            carry: self.carry.clone(),
            mode: prefs::search_mode(cx),
            context: self.active_context(cx),
            show_recent,
            personalize,
            history_size,
            data_rev: self.data_rev,
            recent_rev: self.recent_rev,
            learning_rev: self.learning_rev,
        };
        if let Some((cached_key, rows)) = &*self.rows_cache.borrow() {
            if *cached_key == key {
                return rows.clone();
            }
        }
        let display = prefs::keybind_display(cx);
        let recent_slice = &self.recent[..self.recent.len().min(history_size)];
        let toggle = |id| prefs::toggle_state(id, cx);
        let rows = Rc::new(build_page(
            key.page,
            &RowContext {
                data: &self.data,
                query: &self.query,
                carry: self.carry.as_deref(),
                mode: key.mode,
                search_index: Some(&self.search_index),
                learning: &self.learning,
                personalize: key.personalize,
                learning_now: learning::now_unix_ms(),
                suggestion_limit: key.history_size,
                context: key.context,
                display: &display,
                recent: show_recent.then_some(recent_slice),
                toggle_state: &toggle,
            },
        ));
        *self.rows_cache.borrow_mut() = Some((key, rows.clone()));
        rows
    }

    fn push_recent(&mut self, id: CommandId, cx: &App) {
        recent::mru_push(&mut self.recent, id, prefs::history_size(cx));
        self.recent_rev += 1;
        self.recent_dirty = true;
    }

    /// Persist recents once per session (on close), off the UI thread.
    fn flush_recent(&mut self, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.recent_dirty) {
            return;
        }
        let names: Vec<&'static str> = self.recent.iter().map(|id| id.action_name()).collect();
        self.enqueue_persistence(PersistOperation::SaveRecents(names), cx);
    }

    fn record_usage(
        &mut self,
        id: CommandId,
        query: String,
        context: Option<CommandContext>,
        cx: &mut Context<Self>,
    ) {
        if !prefs::personalize_search(cx) || id == crate::command_provider::CLEAR_HISTORY_COMMAND_ID
        {
            return;
        }
        let timestamp = learning::now_unix_ms();
        let event = PendingLearningEvent {
            id,
            query,
            context,
            timestamp,
        };
        self.learning.record(id, &event.query, context, timestamp);
        if self.learning_loaded {
            self.enqueue_persistence(PersistOperation::SaveLearning(self.learning.clone()), cx);
        } else {
            self.pending_learning.push(event);
        }
        self.learning_rev += 1;
        self.rows_cache.borrow_mut().take();
    }

    pub fn clear_history(&mut self, cx: &mut Context<Self>) {
        self.history_load_generation += 1;
        self.pending_recent = None;
        self.recent.clear();
        self.recent_dirty = false;
        self.recent_rev += 1;
        self.learning = LearningProfile::default();
        self.learning_loaded = true;
        self.pending_learning.clear();
        self.learning_rev += 1;
        self.rows_cache.borrow_mut().take();
        self.enqueue_persistence(PersistOperation::ClearHistory, cx);
        cx.notify();
    }

    fn enqueue_persistence(&mut self, operation: PersistOperation, cx: &mut Context<Self>) {
        if !self.persistence.enqueue(operation) {
            return;
        }
        let queue = self.persistence.clone();
        cx.spawn(async move |this, cx| {
            while let Some(operation) = queue.take_next() {
                let output = cx
                    .background_executor()
                    .spawn(async move { persistence::execute(operation) })
                    .await;
                if let PersistOutput::Cleared(result) = output {
                    this.update(cx, |_, cx| cx.emit(PaletteEvent::HistoryCleared(result)))
                        .ok();
                }
            }
        })
        .detach();
    }

    // ── running ─────────────────────────────────────────────────────────────

    fn run_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rows = self.rows(cx);
        if let Some(row) = rows.rows.get(self.selected) {
            self.dispatch(row.key.clone(), window, cx);
        }
    }

    /// `Shift+Enter` — run the selected row's secondary action, if it has one.
    fn run_secondary(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rows = self.rows(cx);
        if let Some(secondary) = rows
            .rows
            .get(self.selected)
            .and_then(|r| r.secondary.as_ref())
        {
            self.dispatch(secondary.key.clone(), window, cx);
        }
    }

    fn dispatch(&mut self, key: RowKey, window: &mut Window, cx: &mut Context<Self>) {
        match key {
            RowKey::Run { id, args, target } => {
                if self.page().is_none() {
                    if id != crate::command_provider::CLEAR_HISTORY_COMMAND_ID {
                        self.push_recent(id, cx);
                    }
                    self.record_usage(id, self.query.clone(), self.active_context(cx), cx);
                }
                self.close(cx);
                cx.emit(PaletteEvent::Run { id, args, target });
            }
            RowKey::Drill { submenu, carry } => {
                self.navigate(submenu, window, cx);
                // `navigate` clears per-page state, so set the carry after it.
                self.carry = Some(carry);
                cx.notify();
            }
        }
    }

    fn move_selection(&mut self, delta: isize, len: usize, cx: &mut Context<Self>) {
        let next = self.selected as isize + delta;
        self.selected = if prefs::wrap_around(cx) {
            next.rem_euclid(len as isize) as usize
        } else {
            next.clamp(0, len as isize - 1) as usize
        };
        self.scroll_to_selected = true;
        cx.notify();
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        let ks = &ev.keystroke;
        let len = self.rows(cx).rows.len();
        // Only keys the palette consumes stop propagation; everything else must
        // reach the focused text field's input handler or typing is swallowed.
        let mut handled = true;
        match ks.key.as_str() {
            "escape" => {
                if !self.query.is_empty() {
                    self.set_query("", window, cx);
                } else if !self.pages.is_empty() {
                    self.go_back(window, cx);
                } else {
                    self.close(cx);
                }
            }
            "enter" => {
                if ks.modifiers.shift {
                    self.run_secondary(window, cx);
                } else {
                    self.run_selected(window, cx);
                }
            }
            "down" if len > 0 => self.move_selection(1, len, cx),
            "up" if len > 0 => self.move_selection(-1, len, cx),
            "backspace" if self.query.is_empty() && !self.pages.is_empty() => {
                self.go_back(window, cx);
            }
            _ => handled = false,
        }
        self.sync_preview(cx);
        if handled {
            cx.stop_propagation();
        }
    }
}

impl<W, Th> Focusable for CommandPalette<W, Th>
where
    W: PaletteWorkspace + 'static,
    Th: UiTheme + 'static,
{
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.query_input
            .as_ref()
            .map(|input| input.read(cx).focus_handle(cx))
            .unwrap_or_else(|| self.focus.clone())
    }
}

impl<W, Th> Render for CommandPalette<W, Th>
where
    W: PaletteWorkspace + 'static,
    Th: UiTheme + 'static,
{
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.open {
            return div().into_any_element();
        }

        let k = prefs::scale(cx);
        let close_on_overlay = prefs::close_on_overlay_click(cx);
        let c = Palette::from_theme(self.theme.read(cx));
        // Popover layer (not Card): it stays ~0.94–0.97 opaque under Glassy,
        // so rows remain readable on any desktop; the user opacity scales it.
        let mut card = c.popover;
        card.a *= prefs::opacity(cx);
        // GPUI paints a shadow quad under the whole box, which would darken a
        // glass card through its fill — glass keeps only the rim.
        let is_glass = c.popover.a < 0.999;

        let page_rows = self.rows(cx);
        let rows = &page_rows.rows;
        let selected = self.selected.min(rows.len().saturating_sub(1));

        let list = self.render_list(&page_rows, selected, k, c, cx);
        let header = self.render_header(k, c, cx);
        let footer = self.render_footer(rows.get(selected), k, c);

        let palette_focus = self.focus_handle(cx);
        let viewport = window.viewport_size();
        let (top, centered) = overlay_top(prefs::position(cx), viewport.height, k);

        modal_overlay("palette-overlay")
            .when(!centered, |d| d.items_start().pt(top))
            .track_focus(&palette_focus)
            .key_context("CommandPalette")
            .on_key_down(cx.listener(Self::on_key))
            // Not `on_click`: the overlay tracks the (focused) input, and GPUI
            // turns Enter/Space key-up on a focused clickable into a click, so
            // picking a submenu row with Enter would close the palette again.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, _w, cx| {
                    if close_on_overlay {
                        this.close(cx);
                    }
                }),
            )
            .child(
                div()
                    .id("palette-card")
                    .occlude()
                    .w(px(780.0 * k).min(viewport.width - px(32.0)))
                    .h(px(CARD_HEIGHT * k).min(viewport.height - px(64.0)))
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .rounded(px(c.radius.lg * k))
                    .bg(card)
                    .border_1()
                    .border_color(c.border)
                    .when(!is_glass, |d| d.shadow(c.modal_shadow()))
                    .child(header)
                    .child(div().flex_1().min_h_0().child(list))
                    .child(footer)
                    .motion_fade_in("palette-fade", c),
            )
            .into_any_element()
    }
}

impl<W, Th> CommandPalette<W, Th>
where
    W: PaletteWorkspace + 'static,
    Th: UiTheme + 'static,
{
    /// The virtualized result list: only the visible entries are built.
    fn render_list(
        &mut self,
        page_rows: &Rc<PageRows>,
        selected: usize,
        k: f32,
        c: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let body = if page_rows.rows.is_empty() {
            empty_state(page_rows.empty.clone(), c)
                .py(c.space(24.0 * k))
                .text_size(c.text(12.0 * k))
                .into_any_element()
        } else {
            let grouped = prefs::group_sections(cx);
            let stale = match &self.list_layout.source {
                Some((source, was_grouped)) => {
                    !Rc::ptr_eq(source, page_rows) || *was_grouped != grouped
                }
                None => true,
            };
            if stale {
                let sections: Vec<&SharedString> =
                    page_rows.rows.iter().map(|row| &row.section).collect();
                self.list_layout.entries = build_entries(&sections, grouped);
                self.list_layout.source = Some((page_rows.clone(), grouped));
                self.list_state.reset(self.list_layout.entries.len());
            }
            if std::mem::take(&mut self.scroll_to_selected) {
                if let Some(index) = self
                    .list_layout
                    .entries
                    .iter()
                    .position(|entry| *entry == ListEntry::Row(selected))
                {
                    self.list_state.scroll_to_reveal_item(index);
                }
            }
            let view = cx.entity();
            let page_rows = page_rows.clone();
            list(self.list_state.clone(), move |index, _window, app| {
                view.update(app, |this, cx| {
                    this.render_entry(index, &page_rows.rows, selected, k, c, cx)
                })
            })
            .size_full()
            .into_any_element()
        };
        div()
            .size_full()
            .p(c.space(8.0 * k))
            .child(body)
            .into_any_element()
    }

    fn render_entry(
        &self,
        index: usize,
        rows: &[PaletteRow],
        selected: usize,
        k: f32,
        c: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let content = match self.list_layout.entries.get(index) {
            None => return div().into_any_element(),
            Some(ListEntry::Separator) => list_separator(c.border.opacity(0.5)).into_any_element(),
            Some(ListEntry::Header(section)) => {
                list_header(section.to_uppercase(), c.muted.opacity(0.85))
                    .px(c.space(12.0 * k))
                    .text_size(c.text(10.0 * k))
                    .font_weight(FontWeight::MEDIUM)
                    .into_any_element()
            }
            Some(ListEntry::Row(i)) => self
                .render_row(*i, &rows[*i], *i == selected, k, c, cx)
                .into_any_element(),
        };
        div().w_full().child(content).into_any_element()
    }

    fn render_row(
        &self,
        i: usize,
        row: &PaletteRow,
        is_selected: bool,
        k: f32,
        c: Palette,
        cx: &mut Context<Self>,
    ) -> ListItem {
        // The root list is plain text like Zed's; sub-pages keep their icon
        // because it tells the rows apart (terminal vs. SFTP tab, host, …).
        // A fixed slot keeps every title on the same x.
        let icon_slot = (!self.pages.is_empty()).then(|| {
            div()
                .w(px(16.0 * k))
                .h(px(16.0 * k))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .children(row.icon.map(|icon| icon.svg(c.muted).size(px(18.0 * k))))
        });

        let title: gpui::AnyElement = if row.title_ranges.is_empty() {
            row.title.clone().into_any_element()
        } else {
            StyledText::new(row.title.clone())
                .with_highlights(
                    row.title_ranges
                        .iter()
                        .cloned()
                        .map(|range| {
                            (
                                range,
                                HighlightStyle {
                                    background_color: Some(c.primary.opacity(0.18)),
                                    ..Default::default()
                                },
                            )
                        })
                        .collect::<Vec<_>>(),
                )
                .into_any_element()
        };
        let mut text = div()
            .flex()
            .items_center()
            .gap(c.space(8.0 * k))
            .flex_1()
            .min_w_0()
            .child(div().text_size(c.text(16.0 * k)).truncate().child(title));
        if let Some(subtitle) = &row.subtitle {
            text = text.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(c.text(12.0 * k))
                    .text_color(c.muted)
                    .truncate()
                    .child(subtitle.clone()),
            );
        }

        let mut right = div()
            .flex()
            .items_center()
            .gap(c.space(8.0 * k))
            .flex_none();
        if let Some(badge) = row.badge {
            // State badge: always a pill so ON / OFF / ACTIVE line up.
            let on = badge.is_on();
            right = right.child(
                div()
                    .px(c.space(6.0 * k))
                    .h(c.space(18.0 * k))
                    .flex()
                    .items_center()
                    .rounded(px(c.radius.sm * k))
                    .bg(if on {
                        c.success.opacity(0.15)
                    } else {
                        c.muted_bg
                    })
                    .text_size(c.text(10.0 * k))
                    .text_color(if on { c.success } else { c.muted })
                    .child(badge.label()),
            );
        }
        if !row.keys.is_empty() {
            right = right.child(key_glyphs(&row.keys, k, c));
        }
        // Fixed trailing slot (history glyph for recent commands, chevron for
        // sub-pages, empty otherwise) so keys align across all rows.
        let trailing_icon = if row.recent {
            Some(IconName::HistoryRerun)
        } else if row.has_sub {
            Some(IconName::ChevronRight)
        } else {
            None
        };
        right = right.child(
            div()
                .w(px(16.0 * k))
                .flex_none()
                .flex()
                .justify_center()
                .children(trailing_icon.map(|icon| icon.svg(c.muted).size(px(18.0 * k)))),
        );

        let on_click = cx.listener(move |this, _: &ClickEvent, window, cx| {
            this.selected = i;
            this.run_selected(window, cx);
        });
        // The selection is a soft primary tint without a weight change (a
        // weight change makes the title jitter).
        let mut row_palette = c;
        row_palette.selected_fill = c.primary.opacity(0.12);
        ListItem::new(("palette-row", i), row_palette)
            .selected(is_selected)
            .when_some(icon_slot, |item, slot| item.leading(slot))
            .child(text)
            .trailing(right)
            .extra(move |row| {
                // `flex_none`: in the fixed-height scrolling list flex would
                // otherwise squeeze rows down to the `ListItem` minimum.
                row.flex_none()
                    .debug_selector(|| format!("palette-row-{i}"))
                    .h(px(46.0 * k))
                    .gap(px(14.0 * k))
                    .px(px(14.0 * k))
                    .rounded(px(c.radius.md * k))
                    .font_weight(FontWeight::NORMAL)
                    .on_click(on_click)
            })
    }

    /// The query input, preceded by a breadcrumb on sub-pages.
    fn render_header(&self, k: f32, c: Palette, cx: &mut Context<Self>) -> gpui::Div {
        let mut header = div()
            .h(px(54.0 * k))
            .flex()
            .items_center()
            .gap(c.space(10.0 * k))
            .px(c.space(18.0 * k))
            .border_b_1()
            .border_color(c.border);
        if !self.pages.is_empty() {
            let mut crumbs = div()
                .flex()
                .items_center()
                .gap(c.space(4.0 * k))
                .flex_none();
            // Crumb 0 is the root; crumb n is the n-th submenu.
            let trail: Vec<Option<CommandSubmenu>> = std::iter::once(None)
                .chain(self.pages.iter().copied().map(Some))
                .collect();
            let last = trail.len() - 1;
            for (index, page) in trail.into_iter().enumerate() {
                if index > 0 {
                    crumbs = crumbs.child(
                        div()
                            .text_size(c.text(10.0 * k))
                            .text_color(c.muted)
                            .child("\u{203a}"),
                    );
                }
                let is_current = index == last;
                crumbs = crumbs.child(
                    button(
                        ("crumb", index),
                        c,
                        if is_current {
                            ButtonVariant::Filled
                        } else {
                            ButtonVariant::Transparent
                        },
                        ButtonSize::Xs,
                    )
                    .when(!is_current, |d| {
                        d.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.go_back_to(index, window, cx)
                        }))
                    })
                    .child(page_title(&self.data, page)),
                );
            }
            header = header.child(crumbs);
        }
        let input = self
            .query_input
            .as_ref()
            .map(|input| {
                search_input(input, c)
                    .text_size(c.text(16.0 * k))
                    .into_any_element()
            })
            .unwrap_or_else(|| div().into_any_element());
        header.child(
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .items_center()
                .child(input),
        )
    }

    /// Right-aligned action hints: the row's `Shift+Enter` alternate (when it
    /// has one), then the primary `Run`.
    fn render_footer(&self, selected: Option<&PaletteRow>, k: f32, c: Palette) -> gpui::Div {
        let hint = |label: SharedString, keys: &str| {
            div()
                .flex()
                .items_center()
                .gap(c.space(8.0 * k))
                .child(div().text_color(c.fg).child(label))
                .child(div().text_color(c.muted).child(keys.to_string()))
        };
        div()
            .h(px(50.0 * k))
            .flex()
            .items_center()
            .justify_end()
            .gap(c.space(16.0 * k))
            .px(c.space(18.0 * k))
            .border_t_1()
            .border_color(c.border)
            .text_size(c.text(16.0 * k))
            .when_some(
                selected.and_then(|r| r.secondary.as_ref()),
                |d, secondary| d.child(hint(secondary.label.clone(), "\u{21e7}\u{21b5}")),
            )
            .child(hint("Run".into(), "\u{21b5}"))
    }
}

/// A row's key tokens as plain muted glyphs (`⌥⌘ ,`), not chips.
fn key_glyphs(keys: &[String], k: f32, c: Palette) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap(c.space(4.0 * k))
        .text_size(c.text(16.0 * k))
        .text_color(c.muted)
        .children(keys.iter().cloned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use labonair_command_palette_core::{
        SubmenuAction, SubmenuDescriptor, SubmenuItem, SubmenuRegistry, SubmenuSecondary,
        SubmenuSnapshot,
    };
    use labonair_commands_core::CommandDescriptor;

    use crate::model::Command;
    use labonair_command_palette_core::PaletteTabRow;

    #[test]
    fn overlay_position_top_high_center() {
        let h = px(1000.0);
        assert_eq!(overlay_top(Position::Top, h, 1.0), (px(40.0), false));
        assert_eq!(overlay_top(Position::High, h, 1.0), (px(200.0), false));
        assert_eq!(overlay_top(Position::Center, h, 1.0), (px(0.0), true));
        // "top" scales with the palette scale.
        assert_eq!(overlay_top(Position::Top, h, 1.5), (px(60.0), false));
    }

    struct TestWorkspace;
    impl PaletteWorkspace for TestWorkspace {
        fn palette_active_context(&self, _: &App) -> Option<CommandContext> {
            None
        }
        fn palette_tab_rows(&self, _: &App) -> Vec<PaletteTabRow> {
            Vec::new()
        }
    }

    fn test_data() -> PaletteData {
        let mut submenus = SubmenuRegistry::default();
        submenus
            .register(SubmenuSnapshot {
                descriptor: SubmenuDescriptor::new("t", "Theme", CommandSubmenu::ColorMode)
                    .with_preview_reset(PreviewRequest {
                        owner: "theme",
                        kind: "reset",
                        args: Vec::new(),
                    }),
                items: vec![
                    SubmenuItem::new(
                        "dark",
                        "Dark",
                        SubmenuAction::Run {
                            id: CommandId::new("view::ChangeColorMode"),
                            args: serde_json::json!({"mode": "dark"}),
                            target: labonair_commands_core::CommandTarget::default(),
                        },
                    )
                    .with_preview(PreviewRequest {
                        owner: "theme",
                        kind: "app",
                        args: vec!["dark".to_string()],
                    })
                    .with_secondary(SubmenuSecondary {
                        label: "New SFTP tab".to_string(),
                        action: SubmenuAction::Run {
                            id: CommandId::new("tab::NewSftp"),
                            args: serde_json::json!({"host": "host-1"}),
                            target: labonair_commands_core::CommandTarget::default(),
                        },
                    }),
                    SubmenuItem::new(
                        "light",
                        "Light",
                        SubmenuAction::Run {
                            id: CommandId::new("view::ChangeColorMode"),
                            args: serde_json::json!({"mode": "light"}),
                            target: labonair_commands_core::CommandTarget::default(),
                        },
                    )
                    .with_preview(PreviewRequest {
                        owner: "theme",
                        kind: "app",
                        args: vec!["light".to_string()],
                    }),
                ],
            })
            .unwrap();
        PaletteData {
            commands: Vec::new(),
            submenus,
            dynamic_rows: None,
        }
    }

    type TestPalette = CommandPalette<TestWorkspace, labonair_theme::ThemeStore>;

    fn setup(
        cx: &mut gpui::TestAppContext,
    ) -> (
        Entity<TestPalette>,
        Rc<RefCell<Vec<String>>>,
        &mut gpui::VisualTestContext,
    ) {
        cx.update(gpui_component::init);
        let theme = cx.new(|_| labonair_theme::ThemeStore::new(gpui::WindowAppearance::Dark));
        let workspace = cx.new(|_| TestWorkspace);
        let palette_cell = Rc::new(RefCell::new(None));
        let (_root, cx) = cx.add_window_view({
            let palette_cell = palette_cell.clone();
            move |window, cx| {
                let palette = cx.new(|cx| CommandPalette::new(theme, workspace, cx));
                *palette_cell.borrow_mut() = Some(palette.clone());
                gpui_component::Root::new(palette, window, cx)
            }
        });
        let palette: Entity<TestPalette> = palette_cell.borrow().clone().unwrap();
        let events = Rc::new(RefCell::new(Vec::new()));
        cx.update(|_, cx| {
            let events = events.clone();
            cx.subscribe(&palette, move |_, e: &PaletteEvent, _| {
                events.borrow_mut().push(format!("{e:?}"))
            })
            .detach();
        });
        palette.update_in(cx, |p, w, cx| {
            p.set_data(test_data(), cx);
            p.open(w, cx);
        });
        cx.run_until_parked();
        (palette, events, cx)
    }

    /// Navigating may emit live previews, but never a command.
    fn only_previews(events: &Rc<RefCell<Vec<String>>>) -> bool {
        events.borrow().iter().all(|e| e.contains("Preview"))
    }

    #[gpui::test]
    fn picking_a_submenu_row_only_navigates(cx: &mut gpui::TestAppContext) {
        let (palette, events, cx) = setup(cx);
        palette.update(cx, |p, _| {
            p.learning = LearningProfile::default();
            p.learning_loaded = true;
            p.pending_learning.clear();
        });
        events.borrow_mut().clear();
        cx.simulate_click(gpui::point(px(900.0), px(140.0)), gpui::Modifiers::none());
        cx.run_until_parked();
        let (open, pages) = palette.read_with(cx, |p, _| (p.open, p.pages.clone()));
        assert!(open && pages == [CommandSubmenu::ColorMode]);
        assert!(only_previews(&events), "{:?}", events.borrow());
        assert!(palette
            .read_with(cx, |p, _| p.learning.to_json().unwrap())
            .contains("\"commands\":[]"));

        // Enter on the root row navigates too (and its key-up must not close).
        palette.update_in(cx, |p, w, cx| p.open(w, cx));
        cx.run_until_parked();
        events.borrow_mut().clear();
        cx.simulate_keystrokes("enter");
        cx.simulate_event(gpui::KeyUpEvent {
            keystroke: gpui::Keystroke::parse("enter").unwrap(),
        });
        cx.run_until_parked();
        let (open, pages) = palette.read_with(cx, |p, _| (p.open, p.pages.clone()));
        assert!(open && pages == [CommandSubmenu::ColorMode]);
        assert!(only_previews(&events), "{:?}", events.borrow());
        assert!(palette
            .read_with(cx, |p, _| p.learning.to_json().unwrap())
            .contains("\"commands\":[]"));
    }

    #[gpui::test]
    fn focus_change_emits_preview_and_leaving_the_page_emits_reset(cx: &mut gpui::TestAppContext) {
        let (palette, events, cx) = setup(cx);
        events.borrow_mut().clear();
        palette.update_in(cx, |p, w, cx| p.navigate(CommandSubmenu::ColorMode, w, cx));
        cx.run_until_parked();
        // Entering the page highlights the first row: one preview, no reset.
        assert_eq!(events.borrow().len(), 1, "{:?}", events.borrow());
        assert!(events.borrow()[0].contains("\"dark\""));
        palette.update(cx, |p, cx| {
            p.move_selection(1, 2, cx);
            p.sync_preview(cx);
        });
        assert_eq!(events.borrow().len(), 2, "{:?}", events.borrow());
        assert!(events.borrow()[1].contains("light"));
        // Re-syncing an unchanged highlight does not re-emit.
        palette.update(cx, |p, cx| p.sync_preview(cx));
        assert_eq!(events.borrow().len(), 2);
        // Going back reverts exactly once via the page's reset action.
        palette.update_in(cx, |p, w, cx| p.go_back(w, cx));
        cx.run_until_parked();
        assert_eq!(events.borrow().len(), 3, "{:?}", events.borrow());
        assert!(events.borrow()[2].contains("PreviewReset"));
        palette.update(cx, |p, cx| p.close(cx));
        assert_eq!(events.borrow().len(), 3, "no second revert on close");
    }

    #[gpui::test]
    fn activating_a_row_emits_run_with_its_arguments(cx: &mut gpui::TestAppContext) {
        let (palette, events, cx) = setup(cx);
        palette.update_in(cx, |p, w, cx| p.navigate(CommandSubmenu::ColorMode, w, cx));
        events.borrow_mut().clear();
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        let emitted = events.borrow();
        let run = emitted
            .iter()
            .find(|event| event.contains("PaletteEvent::Run") || event.contains("Run {"))
            .expect("row activation emits Run");
        assert!(run.contains("view::ChangeColorMode"), "{run}");
        assert!(run.contains("dark"), "{run}");
    }

    #[gpui::test]
    fn activating_a_targeted_row_preserves_its_command_target(cx: &mut gpui::TestAppContext) {
        let (palette, events, cx) = setup(cx);
        let mut submenus = SubmenuRegistry::default();
        submenus
            .register(SubmenuSnapshot {
                descriptor: SubmenuDescriptor::new(
                    "editor.go-to-line",
                    "Go to Line",
                    CommandSubmenu::Outline,
                ),
                items: vec![SubmenuItem::new(
                    "source:3",
                    "Source line",
                    SubmenuAction::Run {
                        id: CommandId::new("editor::GoToLine"),
                        args: serde_json::json!({"line": 3}),
                        target: labonair_commands_core::CommandTarget {
                            tab: Some("tab:source".to_string()),
                            ..labonair_commands_core::CommandTarget::default()
                        },
                    },
                )],
            })
            .unwrap();
        palette.update(cx, |p, cx| {
            p.set_data(
                PaletteData {
                    commands: Vec::new(),
                    submenus,
                    dynamic_rows: None,
                },
                cx,
            );
        });
        palette.update_in(cx, |p, w, cx| p.navigate(CommandSubmenu::Outline, w, cx));
        events.borrow_mut().clear();
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        let emitted = events.borrow();
        let run = emitted
            .iter()
            .find(|event| event.contains("PaletteEvent::Run") || event.contains("Run {"))
            .expect("targeted row emits Run");
        assert!(run.contains("editor::GoToLine"), "{run}");
        assert!(run.contains("tab:source"), "{run}");
    }

    #[gpui::test]
    fn confirming_a_row_emits_run_and_no_further_preview(cx: &mut gpui::TestAppContext) {
        let (palette, events, cx) = setup(cx);
        palette.update_in(cx, |p, w, cx| p.navigate(CommandSubmenu::ColorMode, w, cx));
        events.borrow_mut().clear();
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        palette.update(cx, |p, cx| p.sync_preview(cx));
        let emitted = events.borrow();
        let run_index = emitted
            .iter()
            .position(|event| event.contains("Run {"))
            .expect("confirmation emits Run");
        assert!(emitted[run_index].contains("view::ChangeColorMode"));
        assert!(emitted[run_index + 1..]
            .iter()
            .all(|event| !event.contains("Preview")));
    }

    #[gpui::test]
    fn secondary_action_runs_the_other_command(cx: &mut gpui::TestAppContext) {
        let (palette, events, cx) = setup(cx);
        palette.update_in(cx, |p, w, cx| p.navigate(CommandSubmenu::ColorMode, w, cx));
        events.borrow_mut().clear();
        cx.simulate_keystrokes("shift-enter");
        cx.run_until_parked();
        let emitted = events.borrow();
        let run = emitted
            .iter()
            .find(|event| event.contains("Run {"))
            .expect("secondary action emits Run");
        assert!(run.contains("tab::NewSftp"), "{run}");
        assert!(run.contains("host-1"), "{run}");
    }

    #[gpui::test]
    fn recents_store_action_names_of_root_commands_only(cx: &mut gpui::TestAppContext) {
        let (palette, _, cx) = setup(cx);
        let root_id = CommandId::new("view::ChangeColorMode");
        palette.update_in(cx, |p, w, cx| {
            p.dispatch(
                RowKey::Run {
                    id: root_id,
                    args: serde_json::json!({"mode": "dark"}),
                    target: labonair_commands_core::CommandTarget::default(),
                },
                w,
                cx,
            );
        });
        assert_eq!(
            palette.read_with(cx, |p, _| p
                .recent
                .iter()
                .map(|id| id.action_name())
                .collect::<Vec<_>>()),
            ["view::ChangeColorMode"]
        );

        palette.update_in(cx, |p, w, cx| {
            p.open(w, cx);
            p.navigate(CommandSubmenu::ColorMode, w, cx);
            p.dispatch(
                RowKey::Run {
                    id: CommandId::new("view::ChangeColorMode"),
                    args: serde_json::json!({"mode": "light"}),
                    target: labonair_commands_core::CommandTarget::default(),
                },
                w,
                cx,
            );
        });
        assert_eq!(
            palette.read_with(cx, |p, _| p
                .recent
                .iter()
                .map(|id| id.action_name())
                .collect::<Vec<_>>()),
            ["view::ChangeColorMode"]
        );
    }

    /// Rows keep their full height when the list overflows; flex must not
    /// squeeze them down to the `ListItem` minimum.
    #[gpui::test]
    fn rows_keep_their_height_in_an_overflowing_list(cx: &mut gpui::TestAppContext) {
        let (palette, _events, cx) = setup(cx);
        let ids = [
            CommandId::new("tab::NewTerminal"),
            CommandId::new("pane::SplitRight"),
            CommandId::new("editor::GoToSymbol"),
            CommandId::new("tab::Switch"),
            CommandId::new("search::Toggle"),
            CommandId::new("pane::MoveLeft"),
            CommandId::new("pane::MoveRight"),
            CommandId::new("pane::MoveUp"),
            CommandId::new("pane::MoveDown"),
            CommandId::new("pane::ToggleZoom"),
            CommandId::new("pane::Focus"),
            CommandId::new("tab::Select1"),
            CommandId::new("tab::Select2"),
            CommandId::new("tab::Select3"),
            CommandId::new("tab::Select4"),
            CommandId::new("tab::Select5"),
            CommandId::new("tab::Select6"),
            CommandId::new("tab::Select7"),
        ];
        let commands = ids
            .iter()
            .map(|id| Command::from_descriptor(CommandDescriptor::new(*id, "Row", "Test")))
            .collect();
        palette.update_in(cx, |p, w, cx| {
            p.set_data(
                PaletteData {
                    commands,
                    ..PaletteData::default()
                },
                cx,
            );
            p.open(w, cx);
        });
        cx.run_until_parked();
        let first = cx.debug_bounds("palette-row-0").expect("row 0 rendered");
        let second = cx.debug_bounds("palette-row-1").expect("row 1 rendered");
        assert!(first.size.height >= px(46.0), "row height {:?}", first.size);
        assert!(second.origin.y - first.origin.y >= px(46.0));
    }

    #[test]
    fn entries_add_headers_and_separators_between_sections() {
        let (a, b): (SharedString, SharedString) = ("A".into(), "B".into());
        let rows = [&a, &a, &b];
        assert_eq!(
            build_entries(&rows, true),
            vec![
                ListEntry::Header("A".into()),
                ListEntry::Row(0),
                ListEntry::Row(1),
                ListEntry::Separator,
                ListEntry::Header("B".into()),
                ListEntry::Row(2),
            ]
        );
        assert_eq!(
            build_entries(&rows, false),
            vec![ListEntry::Row(0), ListEntry::Row(1), ListEntry::Row(2)]
        );
    }

    #[gpui::test]
    fn rows_are_cached_until_an_input_changes(cx: &mut gpui::TestAppContext) {
        let (palette, _events, cx) = setup(cx);
        let (first, second) = palette.read_with(cx, |p, cx| (p.rows(cx), p.rows(cx)));
        assert!(Rc::ptr_eq(&first, &second));
        palette.update(cx, |p, cx| p.set_data(test_data(), cx));
        let third = palette.read_with(cx, |p, cx| p.rows(cx));
        assert!(!Rc::ptr_eq(&first, &third));
    }
}
