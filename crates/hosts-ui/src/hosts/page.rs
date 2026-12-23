// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! The Hosts page of Settings.
//!
//! One view, two levels (ADR 0003): a list page (search, Hosts | Credentials
//! switch, filters) and a detail sub-page per host or credential. Everything is
//! built from the same `settings_group` / `settings_row` cards as the other
//! Settings pages, and every edit autosaves with a status badge in the header.

use gpui::{AnyElement, Div, Stateful};

mod confirm_dialog;
mod cred_detail;
mod headers;
mod host_detail;
mod lists;
mod overlays;
use labonair_ssh::MAX_JUMP_HOPS;

use super::connectivity::Ping;
use super::credential_form::CredField;
use super::host_form::{host_icon, AuthMethod, FormTab, HostField, HostForm, HOST_ICONS};
use super::host_list::{DraggedHost, HostDragGhost, HostSort};
use super::*;
use labonair_ui_kit::{
    button, button_disabled, h_stack, icon_button_builder, segmented_control, select_popover,
    select_trigger, settings_group, settings_row, switch, text_area_surface, v_stack, ButtonSize,
    ButtonVariant, IconButtonShape, MotionExt, SegmentSize, SegmentVariant, SelectPopoverAnchor,
    SettingsRow,
};

const PAGE_PAD: f32 = 24.0;
const FIELD_WIDTH: f32 = 280.0;

/// How a lazily created text input behaves.
#[derive(Clone, Copy, PartialEq, Eq)]
enum InputKind {
    Single,
    Masked,
    Multi,
}

/// Which input a settings-row text control binds to and how it looks.
struct FieldSpec {
    key: FieldKey,
    kind: InputKind,
    placeholder: &'static str,
}

/// A select trigger: its label, the dropdown it opens and that dropdown's
/// options and current selection.
struct SelectSpec {
    id: &'static str,
    label: String,
    kind: DropdownKind,
    options: Vec<SelectOption>,
    selected: String,
}

/// Title, description and state of a settings row with a switch.
struct SwitchSpec {
    id: &'static str,
    title: &'static str,
    description: &'static str,
    on: bool,
}

/// A port is valid when it is a number in `1..=65535`.
fn valid_port(text: &str) -> bool {
    text.trim().parse::<u16>().is_ok_and(|port| port > 0)
}

/// Empty or a non-negative number (keep-alive fields are optional).
fn valid_optional_number(text: &str) -> bool {
    text.trim().is_empty() || text.trim().parse::<u32>().is_ok()
}

/// Whether routing `editing` through `candidate` would close a jump-host loop
/// (`candidate` already routes, directly or not, through `editing`).
fn jump_creates_cycle(hosts: &[Host], editing: &str, candidate: &str) -> bool {
    let mut seen = HashSet::new();
    let mut current = Some(candidate);
    while let Some(id) = current {
        if id == editing || !seen.insert(id) {
            return true;
        }
        current = hosts
            .iter()
            .find(|host| host.id == id)
            .and_then(|host| host.jump_host_id.as_deref());
    }
    false
}

/// Number of hops a host routed through `candidate` would have
/// (`candidate` plus its own jump ancestors). Stops at a cycle.
fn jump_depth(hosts: &[Host], candidate: &str) -> usize {
    let mut seen = HashSet::new();
    let mut current = Some(candidate);
    while let Some(id) = current.filter(|id| seen.insert(*id)) {
        current = hosts
            .iter()
            .find(|host| host.id == id)
            .and_then(|host| host.jump_host_id.as_deref());
    }
    seen.len()
}

/// Names of the hosts that use `id` as their jump host.
fn dependents_of_jump(hosts: &[Host], id: &str) -> Vec<String> {
    hosts
        .iter()
        .filter(|host| host.jump_host_id.as_deref() == Some(id))
        .map(|host| host.name.clone())
        .collect()
}

fn credential_label(credential: &Credential) -> String {
    format!(
        "{} ({})",
        credential.name,
        if credential.cred_type == "key" {
            "SSH Key"
        } else {
            "Password"
        }
    )
}

fn credential_icon(credential: &Credential) -> IconName {
    if credential.cred_type == "key" {
        IconName::FileLock
    } else {
        IconName::Lock
    }
}

fn credential_subtitle(credential: &Credential) -> String {
    if credential.cred_type == "key" {
        match credential.key_type.as_deref() {
            Some(kind) => format!("SSH key \u{00b7} {kind}"),
            None => "SSH key".to_string(),
        }
    } else if credential.has_secret {
        "Password \u{00b7} secret set".to_string()
    } else {
        "Password".to_string()
    }
}

/// Where a select list opens for a click inside its trigger: just under the
/// control instead of covering it (the click lands near the trigger's middle).
fn below_trigger(click: Point<Pixels>) -> Point<Pixels> {
    Point {
        x: click.x,
        y: click.y + px(18.0),
    }
}

/// Round the outer corners of a row that touches the card edge, so its hover
/// fill follows the card's rounding (the card clips to a rectangle only).
fn round_edges(row: Stateful<Div>, first: bool, last: bool, p: &Palette) -> Stateful<Div> {
    let radius = px((p.radius.lg - 1.0).max(0.0));
    row.when(first, |row| row.rounded_tl(radius).rounded_tr(radius))
        .when(last, |row| row.rounded_bl(radius).rounded_br(radius))
}

/// A rounded icon tile (host / credential avatar).
fn avatar(p: &Palette, icon: IconName, size: f32) -> Div {
    div()
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .size(p.control_space(size))
        .rounded(px(p.radius.md))
        .bg(p.muted_bg)
        .border_1()
        .border_color(p.line_subtle)
        .child(icon.svg(p.fg).size(px(size * 0.45)))
}

impl Render for HostManagerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.wire_blink_focus(window, cx);
        self.ensure_search_input(window, cx);
        let p = self.palette(cx);
        let in_detail = self.form.is_some() || self.cred_form.is_some();

        let header = if in_detail {
            self.render_detail_header(&p, cx)
        } else {
            self.render_list_header(&p, window, cx)
        };
        let body = if self.form.is_some() {
            self.render_host_detail(&p, window, cx)
        } else if self.cred_form.is_some() {
            self.render_cred_detail(&p, window, cx)
        } else if self.mode == PageMode::Hosts {
            self.render_host_list(&p, cx)
        } else {
            self.render_cred_list(&p, cx)
        };
        let detail_key = self
            .form
            .as_ref()
            .and_then(|f| f.editing_id.clone())
            .or_else(|| self.cred_form.as_ref().and_then(|f| f.editing_id.clone()))
            .unwrap_or_else(|| "new".to_string());

        div()
            .track_focus(&self.focus_handle)
            .key_context("HostsPage")
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _w, cx| {
                let ks = &ev.keystroke;
                if ks.key == "escape" {
                    if this.dropdown.is_some()
                        || this.icon_picker_open
                        || this.confirm.is_some()
                        || this.more_menu.is_some()
                    {
                        this.dropdown = None;
                        this.icon_picker_open = false;
                        this.confirm = None;
                        this.more_menu = None;
                    } else if this.form.is_some() || this.cred_form.is_some() {
                        this.close_detail(cx);
                    } else {
                        // Settings handles Escape (clear search, close window).
                        return;
                    }
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .relative()
            .size_full()
            .min_w_0()
            .overflow_hidden()
            .bg(p.bg)
            // The content is absolutely positioned so its unwrapped text does
            // not widen the Settings window (GPUI reports text min-content as
            // its single-line width); the root's size comes from its parent.
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .flex_col()
                    .child(header)
                    .child(
                        div()
                            .id("hosts-scroll")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .px(p.space(PAGE_PAD))
                            .pb(p.space(PAGE_PAD))
                            .child(div().w_full().child(body).motion_fade_in(
                                SharedString::from(format!("hosts-page-{detail_key}")),
                                p,
                            )),
                    ),
            )
            .children(self.render_dropdown(&p, cx))
            .children(self.render_icon_picker(&p, cx))
            .children(self.render_more_menu(&p, cx))
            .children(self.render_confirm(window, &p, cx))
            .children(
                self.import
                    .is_some()
                    .then(|| self.render_import(&p, cx).into_any_element()),
            )
            .children(
                self.export
                    .is_some()
                    .then(|| self.render_export(&p, cx).into_any_element()),
            )
            .children(self.render_host_menu(&p, cx))
            .children(self.render_group_menu(&p, cx))
            .children(self.render_group_rename(&p, cx))
    }
}

impl HostManagerView {
    /// The group-name draft and rename fields are hand-rolled; their caret
    /// blink is driven by focus listeners that need a `Window`, so they are
    /// wired on the first render.
    fn wire_blink_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.blink_focus_wired {
            return;
        }
        self.blink_focus_wired = true;
        for (handle, region) in [
            (self.group_focus.clone(), FocusRegion::Group),
            (self.group_rename_focus.clone(), FocusRegion::GroupRename),
        ] {
            self._blink_focus_subs
                .push(cx.on_focus(&handle, window, move |this, _w, cx| {
                    this.focused_region = Some(region);
                    this.blink.update(cx, |b, cx| b.start(cx));
                }));
            self._blink_focus_subs
                .push(cx.on_blur(&handle, window, move |this, _w, cx| {
                    if this.focused_region == Some(region) {
                        this.focused_region = None;
                    }
                    this.blink.update(cx, |b, cx| b.stop(cx));
                }));
        }
    }

    fn field_value(&self, key: FieldKey) -> String {
        match key {
            FieldKey::Host(field) => self
                .form
                .as_ref()
                .map(|form| form.field(field).to_string())
                .unwrap_or_default(),
            FieldKey::Cred(field) => self
                .cred_form
                .as_ref()
                .map(|form| form.field(field).to_string())
                .unwrap_or_default(),
        }
    }

    /// Store `value` in the form; `true` when it changed.
    fn set_field_value(&mut self, key: FieldKey, value: String) -> bool {
        let slot = match key {
            FieldKey::Host(field) => self.form.as_mut().map(|form| form.field_mut(field)),
            FieldKey::Cred(field) => self.cred_form.as_mut().map(|form| form.field_mut(field)),
        };
        match slot {
            Some(slot) if *slot != value => {
                *slot = value;
                true
            }
            _ => false,
        }
    }

    /// The text input for `key`, created on first use from the form's value.
    fn input_for(
        &mut self,
        key: FieldKey,
        kind: InputKind,
        placeholder: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        if let Some((input, _)) = self.inputs.get(&key) {
            return input.clone();
        }
        let value = self.field_value(key);
        let input = cx.new(|cx| {
            let mut state = text_field(window, cx)
                .masked(kind == InputKind::Masked)
                .placeholder(placeholder);
            if kind == InputKind::Multi {
                state = state.multi_line(true).rows(5);
            }
            if !value.is_empty() {
                state.set_value(value, window, cx);
            }
            state
        });
        let subscription =
            cx.subscribe(
                &input,
                move |this, input, event: &InputEvent, cx| match event {
                    InputEvent::Change => {
                        let value = input.read(cx).value().to_string();
                        if this.set_field_value(key, value) {
                            this.schedule_autosave(cx);
                        }
                    }
                    InputEvent::Focus => {
                        this.focused_input = Some(key);
                        cx.notify();
                    }
                    InputEvent::Blur => {
                        if this.focused_input == Some(key) {
                            this.focused_input = None;
                        }
                        cx.notify();
                    }
                    InputEvent::PressEnter { .. } => {
                        if kind != InputKind::Multi {
                            this.flush_open_form(cx);
                        }
                    }
                },
            );
        self.inputs.insert(key, (input.clone(), subscription));
        input
    }

    /// A framed single-line (or masked) field for a settings row.
    fn text_control(
        &mut self,
        spec: FieldSpec,
        invalid: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
        p: &Palette,
    ) -> Stateful<Div> {
        let FieldSpec {
            key,
            kind,
            placeholder,
        } = spec;
        let input = self.input_for(key, kind, placeholder, window, cx);
        let state = if invalid {
            TextFieldState::Invalid
        } else if self.focused_input == Some(key) {
            TextFieldState::Focused
        } else {
            TextFieldState::Normal
        };
        let focus_input = input.clone();
        text_field_surface(
            SharedString::from(format!("hf-{key:?}")),
            *p,
            state,
            text_input(&input, *p),
        )
        .w(p.control_space(FIELD_WIDTH))
        .cursor_text()
        .on_click(move |_: &ClickEvent, window, cx| {
            focus_input.update(cx, |state, cx| state.focus(window, cx));
        })
    }

    /// A select trigger that opens the shared dropdown on click.
    fn select_control(
        &self,
        spec: SelectSpec,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let SelectSpec {
            id,
            label,
            kind,
            options,
            selected,
        } = spec;
        let open = self.dropdown.as_ref().is_some_and(|d| d.kind == kind);
        select_trigger(id, *p, label, open)
            .w(p.control_space(FIELD_WIDTH))
            .on_click(cx.listener(move |this, ev: &ClickEvent, _w, cx| {
                this.dropdown_list.reset(options.len());
                this.dropdown = Some(Dropdown {
                    kind,
                    at: below_trigger(ev.position()),
                    options: options.clone(),
                    selected: selected.clone(),
                });
                cx.notify();
            }))
    }

    fn render_dropdown(&mut self, p: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.dropdown.as_ref()?;
        let (kind, at) = (menu.kind, menu.at);
        let options = menu.options.clone();
        let selected = menu.selected.clone();
        let view = cx.entity();
        let dismiss_view = view.clone();
        Some(select_popover(
            SelectPopoverAnchor::new("hosts-dropdown", at, self.dropdown_list.clone()),
            *p,
            &options,
            &selected,
            move |_w, cx| {
                dismiss_view.update(cx, |this, cx| {
                    this.dropdown = None;
                    cx.notify();
                })
            },
            move |token, _w, cx| {
                let token = token.to_string();
                view.update(cx, |this, cx| this.apply_dropdown(kind, token, cx));
            },
        ))
    }

    fn apply_dropdown(&mut self, kind: DropdownKind, token: String, cx: &mut Context<Self>) {
        self.dropdown = None;
        let id = (!token.is_empty()).then_some(token.clone());
        match kind {
            DropdownKind::Sort => {
                self.sort = match token.as_str() {
                    "asc" => HostSort::NameAsc,
                    "desc" => HostSort::NameDesc,
                    _ => HostSort::LastConnected,
                };
                cx.notify();
                return;
            }
            DropdownKind::Group => {
                if let Some(form) = self.form.as_mut() {
                    form.group = id;
                }
            }
            DropdownKind::Credential => {
                if let Some(form) = self.form.as_mut() {
                    form.credential = id;
                }
            }
            DropdownKind::JumpHost => {
                if let Some(form) = self.form.as_mut() {
                    form.jump_host = id;
                }
            }
            DropdownKind::Snippet => {
                if let Some(form) = self.form.as_mut() {
                    form.snippet_id = id;
                }
            }
        }
        self.schedule_autosave(cx);
    }

    /// A settings row with a switch.
    fn switch_row(
        &self,
        spec: SwitchSpec,
        p: &Palette,
        cx: &mut Context<Self>,
        toggle: impl Fn(&mut Self, bool) + Clone + 'static,
    ) -> SettingsRow {
        let SwitchSpec {
            id,
            title,
            description,
            on,
        } = spec;
        let view = cx.entity();
        settings_row(id, *p, title)
            .description(description)
            .control(
                switch(SharedString::from(format!("sw-{id}")), *p, on).on_click(
                    move |next: &bool, _w, cx| {
                        let (next, toggle) = (*next, toggle.clone());
                        view.update(cx, |this, cx| {
                            toggle(this, next);
                            this.schedule_autosave(cx);
                        });
                    },
                ),
            )
    }

    fn segmented<const N: usize>(
        &self,
        id: &'static str,
        selected: &'static str,
        segments: [(&'static str, &'static str); N],
        p: &Palette,
        on_select: impl Fn(&mut Self, &str, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let view = cx.entity();
        let mut control = segmented_control(id, *p, selected)
            .variant(SegmentVariant::Solid)
            .size(SegmentSize::Sm);
        for (key, label) in segments {
            control = control.segment(key, label);
        }
        control.on_select(move |key, _w, cx| {
            view.update(cx, |this, cx| on_select(this, key.as_ref(), cx));
        })
    }

    /// Reachability dot colour of a host row.
    fn status_dot(&self, host_id: &str, p: &Palette) -> gpui::Hsla {
        match self.ping.get(host_id).copied().unwrap_or_default() {
            Ping::Online => p.success,
            Ping::Offline => p.muted,
            Ping::Checking => p.line_strong,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host(id: &str, jump: Option<&str>) -> Host {
        Host {
            jump_host_id: jump.map(str::to_string),
            ..super::super::tests::host_stub(id, id)
        }
    }

    #[test]
    fn ports_must_be_numbers_in_range() {
        assert!(valid_port("22"));
        assert!(valid_port(" 65535 "));
        assert!(!valid_port("0"));
        assert!(!valid_port("65536"));
        assert!(!valid_port("ssh"));
        assert!(valid_optional_number(""));
        assert!(valid_optional_number("30"));
        assert!(!valid_optional_number("-1"));
    }

    #[test]
    fn jump_depth_and_dependents() {
        let hosts = vec![host("a", None), host("b", Some("a")), host("c", Some("b"))];
        assert_eq!(jump_depth(&hosts, "a"), 1);
        assert_eq!(jump_depth(&hosts, "c"), 3);
        assert_eq!(dependents_of_jump(&hosts, "a"), vec!["b".to_string()]);
        assert!(dependents_of_jump(&hosts, "c").is_empty());
        let chain: Vec<Host> = (0..9)
            .map(|i| {
                host(
                    &format!("h{i}"),
                    (i > 0).then(|| format!("h{}", i - 1)).as_deref(),
                )
            })
            .collect();
        assert!(jump_depth(&chain, "h8") > MAX_JUMP_HOPS);
        assert!(jump_depth(&chain, "h7") <= MAX_JUMP_HOPS);
    }

    #[test]
    fn jump_host_choices_never_close_a_loop() {
        // a -> b -> c: routing c through a (or b) would loop; routing it through
        // an unrelated host is fine; a host can never route through itself.
        let hosts = vec![
            host("a", Some("b")),
            host("b", Some("c")),
            host("c", None),
            host("d", None),
        ];
        assert!(jump_creates_cycle(&hosts, "c", "a"));
        assert!(jump_creates_cycle(&hosts, "c", "b"));
        assert!(jump_creates_cycle(&hosts, "c", "c"));
        assert!(!jump_creates_cycle(&hosts, "c", "d"));
        assert!(!jump_creates_cycle(&hosts, "d", "a"));
    }
}
