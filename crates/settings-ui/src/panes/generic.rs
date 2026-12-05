// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Generic field renderer (T19-004): dropdown layer, `render_field`
//! (dispatches on `FieldControl` — the renderer registry), the generated-page
//! renderer (static section headers + trailing "Other" fallback; section
//! navigation lives in the sidebar per `docs/settings.md`), the
//! top-level `render_body` dispatch.
//!
//! Part of `SettingsView` — see `crate::view`.

use std::collections::HashSet;

use crate::view::*;
use labonair_settings::SettingsSurfaceMode;
use labonair_settings_content::file_manager::{default_sftp_columns, SftpColumn};
use labonair_ui_kit::icon_button_builder;

/// Parse a stored `sftpColumns` JSON value into an ordered, de-duplicated
/// column list, falling back to the shipped default when absent/unparseable.
fn sftp_visible_columns(value: Option<&Value>) -> Vec<SftpColumn> {
    let Some(arr) = value.and_then(|v| v.as_array()) else {
        return default_sftp_columns();
    };
    let mut out = Vec::new();
    for tok in arr.iter().filter_map(|t| t.as_str()) {
        if let Some(col) = SftpColumn::from_token(tok) {
            if !out.contains(&col) {
                out.push(col);
            }
        }
    }
    out
}

/// The family names stored in a `FieldControl::FontFamilyList` value: string
/// entries in order, with blanks and repeats removed (other entries are
/// ignored).
fn font_list_values(value: Option<&Value>) -> Vec<String> {
    let names: Vec<String> = value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    labonair_settings_content::terminal::normalize_font_fallbacks(&names)
}

/// Agent alert channels that only have a macOS adapter (ADR 0032).
fn unsupported_on_this_platform(json_path: &str) -> bool {
    !cfg!(target_os = "macos")
        && (json_path == "terminal.agentAlertVolume"
            || (json_path.starts_with("terminal.agentStatusAlerts.")
                && (json_path.ends_with(".dockBadge") || json_path.ends_with(".sound"))))
}

fn field_disabled_in_scope(scope: SettingsScope, json_path: &str) -> bool {
    unsupported_on_this_platform(json_path)
        || scope == SettingsScope::Project
            && !labonair_settings::project::is_project_setting_allowed(json_path)
}

/// The typography role a `FontFamily` field configures.
fn font_role_of(json_path: &str) -> Option<labonair_theme::FontRole> {
    use labonair_theme::FontRole;
    match json_path {
        "appearance.appFontFamily" => Some(FontRole::Ui),
        "editor.editorFontFamily" => Some(FontRole::Editor),
        "terminal.terminalFontFamily" => Some(FontRole::Terminal),
        "terminal.terminalFontFallbacks" => Some(FontRole::Terminal),
        _ => None,
    }
}

impl SettingsView {
    /// Load system fonts off the UI thread for the shared `FontFamily` field
    /// renderer. Font selection is a Settings value; the picker itself is
    /// owned by the generic settings UI rather than a theme-management pane.
    pub(crate) fn load_system_fonts(&mut self, cx: &mut Context<Self>) {
        if self.font_loading || self.font_loaded || self.font_error.is_some() {
            return;
        }
        self.font_loading = true;
        self.font_error = None;
        cx.notify();
        let service = self.services.fonts.clone();
        let task = self.tokio.spawn(async move { service.list().await });
        cx.spawn(async move |this, cx| match task.await {
            Ok(Ok(mut names)) => {
                names.sort_by_key(|name| name.to_lowercase());
                let _ = this.update(cx, |this, cx| {
                    this.font_loading = false;
                    this.system_fonts = names.into_iter().map(SharedString::from).collect();
                    this.font_loaded = true;
                    cx.notify();
                });
            }
            Ok(Err(error)) => {
                let _ = this.update(cx, |this, cx| {
                    this.font_loading = false;
                    this.font_error = Some(error.clone());
                    this.notify_error(cx, "System fonts", error);
                    cx.notify();
                });
            }
            Err(error) => {
                let _ = this.update(cx, |this, cx| {
                    this.font_loading = false;
                    this.font_error = Some(error.to_string());
                    this.notify_error(cx, "System fonts", error.to_string());
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// The floating options list for an open `Select`/`FontFamily` dropdown
    /// (T16-010). Rendered as a `deferred` + `anchored` layer so it is not
    /// clipped by the scroll area, with a transparent full-window backdrop
    /// that dismisses it. `menu.key` is a field's `json_path`.
    pub(crate) fn render_dropdown(
        &mut self,
        c: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let menu = self.dropdown.as_ref()?;
        let json_path = menu.key;
        let anchor = menu.at;
        let options: Vec<SelectOption> = menu.options.clone();
        let highlighted = menu
            .options
            .get(menu.highlighted)
            .map(|(token, _)| token.clone());
        let sentinel = menu.default_sentinel.clone();
        let stored = self
            .field_by_path(json_path)
            .and_then(|f| self.field_value(f, cx))
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default();
        let cur: SharedString = if stored.is_empty() {
            sentinel.clone().unwrap_or_default()
        } else {
            SharedString::from(stored)
        };
        let highlighted = highlighted.unwrap_or(cur);
        let view = cx.entity();
        Some(select_popover(
            SelectPopoverAnchor::new("settings-dropdown", anchor, self.select_list.clone()),
            *c,
            &options,
            highlighted.as_ref(),
            {
                let v = view.clone();
                move |_w, cx| {
                    v.update(cx, |this, cx| {
                        this.dropdown = None;
                        cx.notify();
                    })
                }
            },
            move |token, _w, cx| {
                let is_sentinel = sentinel.as_ref() == Some(token);
                let token = token.clone();
                view.update(cx, |this, cx| {
                    this.dropdown = None;
                    let v = if is_sentinel {
                        String::new()
                    } else {
                        token.to_string()
                    };
                    this.choose_dropdown_value(json_path, v, cx);
                });
            },
        ))
    }

    /// Render one generated field row: label/description + modified source +
    /// reset (rule 5) + a control chosen by `FieldControl` (rule 3's
    /// renderer registry — `bool → Switch`, numeric → stepper, `enum`/closed
    /// `String` → dropdown, `String` → text input, anything else → the raw
    /// JSON fallback).
    ///
    /// `source` + `value` are passed in already computed: the batch renderers
    /// (`render_generated_body` and the search list) resolve the field inside
    /// the virtualized row callback, so only visible rows query the store.
    /// An invisible overlay that records a select trigger's window-space
    /// bounds (keyed by `json_path`) on every paint, so the dropdown can drop
    /// from the trigger's bottom-left instead of the click position (P2.1).
    pub(crate) fn select_bounds_probe(
        &self,
        json_path: &'static str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let weak = cx.weak_entity();
        canvas(
            move |bounds, _w, cx| {
                let _ = weak.update(cx, |this, cx| {
                    if this.select_bounds.get(json_path) != Some(&bounds) {
                        this.select_bounds.insert(json_path, bounds);
                        cx.notify();
                    }
                });
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full()
    }

    /// Anchor for the dropdown opened from the `json_path` trigger: its
    /// recorded bottom-left, or `click` before the first paint records bounds.
    pub(crate) fn select_anchor(
        &self,
        json_path: &'static str,
        click: Point<Pixels>,
    ) -> Point<Pixels> {
        self.select_bounds
            .get(json_path)
            .map(|b| b.bottom_left())
            .unwrap_or(click)
    }

    fn open_select_dropdown(
        &mut self,
        json_path: &'static str,
        options: Vec<SelectOption>,
        default_sentinel: Option<SharedString>,
        highlighted: usize,
        fallback: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let option_count = options.len();
        self.dropdown = Some(SelectMenu {
            key: json_path,
            options,
            at: self.select_anchor(json_path, fallback),
            default_sentinel,
            highlighted,
        });
        self.select_list.reset(option_count);
        self.select_list.scroll_to(ListOffset {
            item_ix: highlighted,
            offset_in_item: px(0.0),
        });
        cx.notify();
    }

    fn activate_select_trigger(
        &mut self,
        json_path: &'static str,
        event: &ClickEvent,
        options: Vec<SelectOption>,
        default_sentinel: Option<SharedString>,
        highlighted: usize,
        cx: &mut Context<Self>,
    ) {
        if self
            .dropdown
            .as_ref()
            .is_some_and(|menu| menu.key == json_path)
        {
            if matches!(event, ClickEvent::Keyboard(_)) {
                let selected = self.dropdown.take().and_then(|menu| {
                    menu.options
                        .get(menu.highlighted)
                        .cloned()
                        .map(|(token, _)| (token, menu.default_sentinel))
                });
                if let Some((token, sentinel)) = selected {
                    let value = if sentinel.as_ref() == Some(&token) {
                        String::new()
                    } else {
                        token.to_string()
                    };
                    self.choose_dropdown_value(json_path, value, cx);
                }
            } else {
                self.dropdown = None;
            }
            cx.notify();
            return;
        }

        self.open_select_dropdown(
            json_path,
            options,
            default_sentinel,
            highlighted,
            event.position(),
            cx,
        );
    }

    fn render_field(
        &mut self,
        field: &AnyField,
        source: SettingSource,
        value: Option<Value>,
        window: &mut Window,
        c: &Palette,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let json_path = field.json_path;
        let script_source = source.is_script();
        let field_disabled = script_source || field_disabled_in_scope(self.scope, json_path);
        // Tile groups are wide, so their row puts the control under the title.
        let mut control_below = false;
        // Slider read-outs carry their own unit.
        let mut unit_in_control = false;
        let control = match field.control {
            FieldControl::Switch => {
                let on = value.as_ref().and_then(|v| v.as_bool()).unwrap_or(false);
                let view = cx.entity();
                let switch =
                    labonair_ui_kit::switch(SharedString::from(format!("sw-{json_path}")), *c, on)
                        .disabled(field_disabled)
                        .on_click(move |_: &bool, _window, app| {
                            view.update(app, |this, cx| {
                                if let Some(f) = this.field_by_path(json_path).copied() {
                                    this.toggle_bool(&f, cx);
                                }
                            });
                        });
                let surface = div()
                    .id(SharedString::from(format!("settings-switch-{json_path}")))
                    .rounded(px(c.radius.sm))
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .child(switch);
                if field_disabled {
                    surface.tab_index(-1).cursor_default().into_any_element()
                } else {
                    surface
                        .tab_index(0)
                        .focus(|style| style.border_1().border_color(c.ring))
                        .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _w, cx| {
                            if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                                if let Some(f) = this.field_by_path(json_path).copied() {
                                    this.toggle_bool(&f, cx);
                                }
                                cx.stop_propagation();
                            }
                        }))
                        .into_any_element()
                }
            }
            // T20-001: both numeric controls are the shared `NumberField`
            // primitive now — it owns the stepper chrome, the filled track and
            // the min/max/step clamping.
            FieldControl::Int { min, max, step } => {
                let cur = value.as_ref().and_then(|v| v.as_i64()).unwrap_or(min);
                let editor = (self.number_input_key == Some(json_path))
                    .then(|| self.number_input.clone())
                    .flatten();
                number_field(
                    SharedString::from(format!("int-{json_path}")),
                    *c,
                    cur as f64,
                    min as f64,
                    max as f64,
                    step as f64,
                )
                .disabled(field_disabled)
                .track(false)
                .editor(editor)
                .on_edit({
                    let view = cx.entity();
                    move |window, app| {
                        view.update(app, |this, cx| {
                            this.begin_number_edit(json_path, window, cx);
                        });
                    }
                })
                .on_change(cx.listener(move |this, next: &f64, _w, cx| {
                    this.set_field_value(json_path, Value::from(*next as i64), cx);
                }))
                .into_any_element()
            }
            FieldControl::Float {
                min_centi,
                max_centi,
                step_centi,
            } => {
                let cur = value
                    .as_ref()
                    .and_then(|v| v.as_f64())
                    .unwrap_or(min_centi as f64 / 100.0);
                let editor = (self.number_input_key == Some(json_path))
                    .then(|| self.number_input.clone())
                    .flatten();
                number_field(
                    SharedString::from(format!("float-{json_path}")),
                    *c,
                    cur,
                    min_centi as f64 / 100.0,
                    max_centi as f64 / 100.0,
                    step_centi as f64 / 100.0,
                )
                .disabled(field_disabled)
                .decimals(2)
                .track(false)
                .editor(editor)
                .on_edit({
                    let view = cx.entity();
                    move |window, app| {
                        view.update(app, |this, cx| {
                            this.begin_number_edit(json_path, window, cx);
                        });
                    }
                })
                .on_change(cx.listener(move |this, next: &f64, _w, cx| {
                    this.set_float_field(json_path, *next, cx);
                }))
                .into_any_element()
            }
            FieldControl::Select(opts) => {
                let cur = value
                    .as_ref()
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_string();
                let label = opts
                    .iter()
                    .find(|(tok, _)| *tok == cur)
                    .map(|(_, l)| *l)
                    .unwrap_or(&cur);
                let selected_index = opts
                    .iter()
                    .position(|(token, _)| *token == cur)
                    .unwrap_or(0);
                let options: Vec<SelectOption> = opts
                    .iter()
                    .map(|(token, label)| (SharedString::from(*token), SharedString::from(*label)))
                    .collect();
                let keyboard_options = options.clone();
                let is_open = self.dropdown.as_ref().is_some_and(|d| d.key == json_path);
                let trigger = if field_disabled {
                    select_trigger_disabled(
                        SharedString::from(format!("sel-{json_path}")),
                        *c,
                        SharedString::from(label.to_string()),
                    )
                    .into_any_element()
                } else {
                    select_trigger(
                        SharedString::from(format!("sel-{json_path}")),
                        *c,
                        SharedString::from(label.to_string()),
                        is_open,
                    )
                    .relative()
                    .child(self.select_bounds_probe(json_path, cx))
                    .on_click(cx.listener(move |this, ev: &ClickEvent, _w, cx| {
                        this.activate_select_trigger(
                            json_path,
                            ev,
                            options.clone(),
                            None,
                            selected_index,
                            cx,
                        );
                    }))
                    .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, _w, cx| {
                        let key = ev.keystroke.key.as_str();
                        if matches!(key, "enter" | "space") {
                            cx.stop_propagation();
                        } else if matches!(key, "up" | "down")
                            && this
                                .dropdown
                                .as_ref()
                                .is_none_or(|menu| menu.key != json_path)
                        {
                            let highlighted = if key == "up" && !keyboard_options.is_empty() {
                                (selected_index + keyboard_options.len() - 1)
                                    % keyboard_options.len()
                            } else {
                                selected_index
                            };
                            this.open_select_dropdown(
                                json_path,
                                keyboard_options.clone(),
                                None,
                                highlighted,
                                Point::default(),
                                cx,
                            );
                            cx.stop_propagation();
                        }
                    }))
                    .into_any_element()
                };
                trigger
            }
            FieldControl::FontFamily => {
                let cur = value
                    .as_ref()
                    .and_then(|v| v.as_str().map(str::to_string))
                    .unwrap_or_default();
                let is_open = self.dropdown.as_ref().is_some_and(|d| d.key == json_path);
                // A configured family that is not installed is replaced by the
                // role default (ADR 0017); say so instead of silently
                // showing the typeface that is not in use.
                let missing = font_role_of(json_path)
                    .and_then(|role| self.theme.read(cx).font_spec(role).missing_family.clone());
                let label = if self.font_loading {
                    "Loading fonts…".to_string()
                } else if self.font_error.is_some() {
                    "Fonts unavailable".to_string()
                } else if self.font_loaded && self.system_fonts.is_empty() {
                    "No system fonts found".to_string()
                } else if cur.is_empty() {
                    "(default)".to_string()
                } else if let Some(missing) = missing {
                    format!("{missing} (not installed)")
                } else {
                    cur.clone()
                };
                let fonts = self.system_fonts.clone();
                let selected_font_index = if cur.is_empty() {
                    0
                } else {
                    fonts
                        .iter()
                        .position(|font| font.as_ref() == cur)
                        .map(|index| index + 1)
                        .unwrap_or(0)
                };
                let sentinel = SharedString::from("(default)");
                let click_sentinel = sentinel.clone();
                let key_sentinel = sentinel.clone();
                let mut options = vec![(sentinel.clone(), sentinel.clone())];
                options.extend(fonts.iter().map(|font| (font.clone(), font.clone())));
                let keyboard_options = options.clone();
                let mut trigger = if field_disabled {
                    select_trigger_disabled(
                        SharedString::from(format!("font-{json_path}")),
                        *c,
                        SharedString::from(label),
                    )
                } else {
                    select_trigger(
                        SharedString::from(format!("font-{json_path}")),
                        *c,
                        SharedString::from(label),
                        is_open,
                    )
                }
                .min_w(px(200.0));
                if !field_disabled {
                    trigger = trigger
                        .relative()
                        .child(self.select_bounds_probe(json_path, cx))
                        .on_click(cx.listener(move |this, ev: &ClickEvent, _w, cx| {
                            this.activate_select_trigger(
                                json_path,
                                ev,
                                options.clone(),
                                Some(click_sentinel.clone()),
                                selected_font_index,
                                cx,
                            );
                        }))
                        .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, _w, cx| {
                            let key = ev.keystroke.key.as_str();
                            if matches!(key, "enter" | "space") {
                                cx.stop_propagation();
                            } else if matches!(key, "up" | "down")
                                && this
                                    .dropdown
                                    .as_ref()
                                    .is_none_or(|menu| menu.key != json_path)
                            {
                                let highlighted = if key == "up" && !keyboard_options.is_empty() {
                                    (selected_font_index + keyboard_options.len() - 1)
                                        % keyboard_options.len()
                                } else {
                                    selected_font_index
                                };
                                this.open_select_dropdown(
                                    json_path,
                                    keyboard_options.clone(),
                                    Some(key_sentinel.clone()),
                                    highlighted,
                                    Point::default(),
                                    cx,
                                );
                                cx.stop_propagation();
                            }
                        }));
                }
                if self.font_error.is_some() {
                    h_stack()
                        .items_center()
                        .gap(c.space(4.0))
                        .child(trigger)
                        .child(
                            button(
                                SharedString::from(format!("font-retry-{json_path}")),
                                *c,
                                ButtonVariant::Subtle,
                                ButtonSize::Xs,
                            )
                            .child("Retry")
                            .on_click(cx.listener(
                                |this, _: &ClickEvent, _w, cx| {
                                    this.font_error = None;
                                    this.load_system_fonts(cx);
                                },
                            )),
                        )
                        .into_any_element()
                } else {
                    trigger.into_any_element()
                }
            }
            FieldControl::Text => self.render_text_control(json_path, value, field_disabled, c, cx),
            FieldControl::SftpColumns => {
                self.render_sftp_columns_control(json_path, value, field_disabled, c, cx)
            }
            FieldControl::FontFamilyList => {
                control_below = true;
                self.render_font_list_control(json_path, value, field_disabled, c, cx)
            }
            FieldControl::Segmented(opts) => {
                let current = value
                    .as_ref()
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_owned();
                let view = cx.entity();
                let mut segments =
                    segmented_control(SharedString::from(format!("seg-{json_path}")), *c, current)
                        .variant(SegmentVariant::Outline)
                        .size(SegmentSize::Sm)
                        .disabled(field_disabled);
                for (token, label) in opts {
                    segments = segments.segment(*token, *label);
                }
                segments
                    .on_select(move |token, _window, app| {
                        let token = token.to_string();
                        view.update(app, |this, cx| {
                            this.set_field_value(json_path, Value::String(token), cx);
                        });
                    })
                    .into_any_element()
            }
            FieldControl::Slider { min, int, .. } => {
                unit_in_control = true;
                let current = value.as_ref().and_then(|v| v.as_f64()).unwrap_or(min);
                let readout = slider_readout(current, int, field.meta.unit);
                match self.slider_state(field, current, window, cx) {
                    Some(state) => {
                        // Keyboard focus rings the slider itself (rounded, like the
                        // switch above), not the whole row.
                        let surface = div()
                            .id(SharedString::from(format!("settings-slider-{json_path}")))
                            .rounded(px(c.radius.sm))
                            .border_1()
                            .border_color(gpui::transparent_black())
                            .child(slider_control(&state, *c, readout, field_disabled));
                        if field_disabled {
                            surface.into_any_element()
                        } else {
                            surface
                                .tab_index(0)
                                .focus(|style| style.border_color(c.ring))
                                .on_key_down(cx.listener(
                                    move |this, event: &KeyDownEvent, _w, cx| {
                                        let direction = match event.keystroke.key.as_str() {
                                            "left" | "down" => -1.0,
                                            "right" | "up" => 1.0,
                                            _ => return,
                                        };
                                        this.step_slider(json_path, direction, cx);
                                        cx.stop_propagation();
                                    },
                                ))
                                .into_any_element()
                        }
                    }
                    None => div().into_any_element(),
                }
            }
            FieldControl::Color => {
                let stored = value.as_ref().and_then(|v| v.as_str()).unwrap_or("");
                let picker = self.color_state(json_path, stored, window, cx);
                ColorPicker::new(&picker).into_any_element()
            }
            FieldControl::Tiles(_) => {
                control_below = true;
                self.tile_group_control(field, value.clone(), field_disabled, c, cx)
            }
        };
        let control = if let (Some(unit), false) = (field.meta.unit, unit_in_control) {
            div()
                .flex()
                .items_center()
                .gap(c.space(8.0))
                .child(control)
                .child(
                    div()
                        .text_size(labonair_ui_kit::ui_text(cx, 12.0))
                        .text_color(c.muted)
                        .child(unit),
                )
                .into_any_element()
        } else {
            control
        };

        let modified_in = source.modified_in();
        // T19-007: a search jump briefly pulses the target row so the user
        // can find it among a page's other fields.
        let highlighted = self.highlight == Some(json_path);

        let copied_link = self.last_copied_link_path == Some(json_path);
        let copy_link = icon_button_builder(
            SharedString::from(format!("copy-link-{json_path}")),
            *c,
            if copied_link {
                IconName::Check
            } else {
                IconName::Link
            },
        )
        .variant(ButtonVariant::Subtle)
        .size(ButtonSize::IconXs)
        .shape(IconButtonShape::Square)
        .icon_color(if copied_link { c.success } else { c.muted })
        .tooltip("Copy Link")
        .render()
        .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
            this.copy_setting_link(json_path, cx);
        }))
        .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _window, cx| {
            if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                this.copy_setting_link(json_path, cx);
                cx.stop_propagation();
            }
        }))
        .invisible()
        .group_hover("settings-field-row", |style| style.visible());

        // Reset sits beside the control and appears only for overridden values.
        let mut actions = h_stack().items_center().gap(c.space(2.0)).child(copy_link);
        if script_source {
            actions = actions.child(
                icon_button_builder(
                    SharedString::from(format!("open-script-{json_path}")),
                    *c,
                    IconName::FileCode,
                )
                .variant(ButtonVariant::Subtle)
                .size(ButtonSize::IconXs)
                .shape(IconButtonShape::Square)
                .tooltip("Open init.lua")
                .render()
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.services.open_settings_file(
                        crate::services::SettingsFileTarget::Script,
                        window,
                        cx,
                    );
                })),
            );
        }
        if modified_in.is_some() && !script_source {
            actions = actions.child(
                icon_button_builder(
                    SharedString::from(format!("reset-{json_path}")),
                    *c,
                    IconName::Undo,
                )
                .variant(ButtonVariant::Subtle)
                .size(ButtonSize::IconXs)
                .shape(IconButtonShape::Square)
                .tooltip("Reset to default")
                .render()
                .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                    this.reset_field(json_path, cx);
                }))
                .on_key_down(cx.listener(
                    move |this, event: &KeyDownEvent, _window, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            this.reset_field(json_path, cx);
                            cx.stop_propagation();
                        }
                    },
                )),
            );
        }

        // Secondary notes under the description: hint, override source and the
        // project-scope explanation.
        let mut notes = v_stack().gap(c.space(2.0));
        if let Some(hint) = field.meta.hint {
            notes = notes.child(
                div()
                    .text_size(c.control_space(11.0))
                    .text_color(c.muted.opacity(0.85))
                    .child(hint),
            );
        }
        if let Some(modified_in) = modified_in {
            notes = notes.child(
                div()
                    .text_size(c.control_space(11.0))
                    .text_color(c.muted)
                    .child(SharedString::from(if script_source {
                        format!("Set in {modified_in}")
                    } else {
                        format!("Modified in {modified_in}")
                    })),
            );
        }
        if field_disabled {
            notes = notes.child(
                div()
                    .text_size(c.control_space(11.0))
                    .text_color(c.muted)
                    .child("Unavailable in Project settings."),
            );
        }

        let row = settings_row(
            SharedString::from(format!("row-{json_path}")),
            *c,
            SharedString::from(field.meta.title),
        )
        .description(SharedString::from(field.meta.description))
        .extra(notes)
        .reset(actions);
        let content = if control_below {
            v_stack()
                .child(row)
                .child(
                    div()
                        .px(c.control_space(16.0))
                        .pb(c.control_space(16.0))
                        .child(control),
                )
                .into_any_element()
        } else {
            row.control(control).into_any_element()
        };

        div()
            .id(SharedString::from(format!("field-row-{json_path}")))
            .group("settings-field-row")
            .w_full()
            .min_w_0()
            .when(highlighted, |d| d.bg(c.selected_fill.opacity(0.7)))
            .child(content)
            .into_any_element()
    }

    /// The preview-tile group of a `FieldControl::Tiles` field.
    fn tile_group_control(
        &mut self,
        field: &AnyField,
        value: Option<Value>,
        field_disabled: bool,
        c: &Palette,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let json_path = field.json_path;
        let FieldControl::Tiles(options) = field.control else {
            return div().into_any_element();
        };
        let current = value
            .as_ref()
            .and_then(tile_token)
            .unwrap_or_default()
            .to_owned();
        let stored = value;
        let view = cx.entity();
        let mut group = preview_tile_group(
            SharedString::from(format!("tiles-{json_path}")),
            *c,
            current,
        )
        .disabled(field_disabled);
        for option in options {
            group = group.tile(preview_tile(option.token, option.label, option.preview));
        }
        group
            .on_select(move |token, _window, app| {
                let next = tile_value(stored.as_ref(), token);
                view.update(app, |this, cx| this.set_field_value(json_path, next, cx));
            })
            .into_any_element()
    }

    /// Adjacent tile groups side by side, each under its own heading and
    /// separated by a vertical divider.
    fn render_tile_row(
        &mut self,
        fields: &[AnyField],
        c: &Palette,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let mut row = div()
            .flex()
            .flex_row()
            .w_full()
            .min_w_0()
            .p(c.control_space(16.0));
        for (i, field) in fields.iter().enumerate() {
            let value = self.field_value(field, cx);
            let disabled = field_disabled_in_scope(self.scope, field.json_path);
            let control = self.tile_group_control(field, value, disabled, c, cx);
            if i > 0 {
                row = row.child(
                    div()
                        .w(px(1.0))
                        .flex_shrink_0()
                        .mx(c.space(16.0))
                        .bg(c.border),
                );
            }
            // Each group takes a share by its tile count, so tiles of both
            // groups stay the same width and the row ends at the card edge.
            let mut column = v_stack().flex_1().min_w_0().gap(c.space(10.0));
            if let FieldControl::Tiles(options) = field.control {
                column.style().flex_grow = Some(options.len() as f32);
            }
            row = row.child(
                column
                    .child(
                        div()
                            .text_size(c.control_space(13.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(c.fg)
                            .child(SharedString::from(field.meta.title)),
                    )
                    .child(control),
            );
        }
        row.into_any_element()
    }

    /// Text fields are always real UI-kit `InputState` editors. Their entities
    /// are created once by `SettingsView::ensure_text_inputs`, so virtualized
    /// row rebuilding never turns an active editor into a text preview.
    fn render_text_control(
        &self,
        json_path: &'static str,
        _value: Option<Value>,
        disabled: bool,
        c: &Palette,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let Some(input) = self.text_inputs.get(json_path) else {
            return div()
                .min_w(c.control_space(256.0))
                .text_color(c.muted)
                .child("(input unavailable)")
                .into_any_element();
        };
        let focused = self.text_input_key == Some(json_path);
        let field = text_field_surface(
            SharedString::from(format!("txt-{json_path}")),
            *c,
            if disabled {
                TextFieldState::Disabled
            } else if focused {
                TextFieldState::Focused
            } else {
                TextFieldState::Normal
            },
            text_input(input, *c)
                .disabled(disabled)
                .tab_index(if disabled { -1 } else { 0 })
                .text_color(if disabled { c.muted } else { c.fg }),
        )
        .min_w(c.control_space(256.0));
        if disabled {
            field.into_any_element()
        } else {
            field
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.begin_text_edit(json_path, window, cx);
                }))
                .into_any_element()
        }
    }

    /// Ordered visible-column editor for the SFTP browser
    /// (`FieldControl::SftpColumns`). Each column gets a checkbox
    /// (visible/hidden) and up/down reorder buttons; the stored value is a
    /// JSON array of column tokens in display order.
    fn render_sftp_columns_control(
        &self,
        json_path: &'static str,
        value: Option<Value>,
        disabled: bool,
        c: &Palette,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let visible = sftp_visible_columns(value.as_ref());

        // Rows: the visible columns in order, then the hidden ones.
        let mut ordered = visible.clone();
        for col in SftpColumn::ALL {
            if !ordered.contains(&col) {
                ordered.push(col);
            }
        }

        let mut stack = v_stack().gap(px(2.0));
        for col in ordered {
            let vis_pos = visible.iter().position(|x| *x == col);
            let is_visible = vis_pos.is_some();
            let can_up = vis_pos.is_some_and(|i| i > 0);
            let can_down = vis_pos.is_some_and(|i| i + 1 < visible.len());

            let arrow = |icon: IconName, id: &str, enabled: bool, delta: i32| {
                let tooltip = SharedString::from(format!(
                    "Move {} column {}",
                    col.label(),
                    if delta < 0 { "up" } else { "down" }
                ));
                let enabled = enabled && !disabled;
                let button_id = SharedString::from(format!("{id}-{}", col.token()));
                let mut button = icon_button_builder(button_id, *c, icon)
                    .variant(ButtonVariant::Subtle)
                    .size(ButtonSize::IconXs)
                    .shape(IconButtonShape::Square)
                    .disabled(!enabled);
                if enabled {
                    button = button.tooltip(tooltip);
                    button
                        .render()
                        .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                            this.sftp_columns_move(json_path, col, delta, cx);
                        }))
                } else {
                    button.render()
                }
            };

            stack = stack.child(
                h_stack()
                    .gap(px(4.0))
                    .items_center()
                    .child(
                        checkbox(
                            SharedString::from(format!("sftpcol-{}", col.token())),
                            *c,
                            is_visible,
                        )
                        .label(col.label())
                        .disabled(disabled)
                        .on_click(cx.listener(
                            move |this, checked: &bool, _w, cx| {
                                this.sftp_columns_toggle(json_path, col, *checked, cx);
                            },
                        )),
                    )
                    .child(div().flex_1())
                    .child(arrow(IconName::ArrowUp, "sftpcol-up", can_up, -1))
                    .child(arrow(IconName::ArrowDown, "sftpcol-down", can_down, 1)),
            );
        }
        v_stack()
            .w(px(240.0))
            .gap(px(4.0))
            .child(stack)
            .child(
                div()
                    .text_size(labonair_ui_kit::ui_text(cx, 10.5))
                    .text_color(c.muted)
                    .child(
                        "Order also adjusts by dragging the column headers in the SFTP browser.",
                    ),
            )
            .into_any_element()
    }

    /// Ordered font-family list (`FieldControl::FontFamilyList`, used by
    /// `terminalFontFallbacks`). Each family has move and remove buttons, and a
    /// family that is not installed is marked. A family is added from the
    /// system font list through the shared select trigger.
    fn render_font_list_control(
        &self,
        json_path: &'static str,
        value: Option<Value>,
        disabled: bool,
        c: &Palette,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let families = font_list_values(value.as_ref());
        let missing = font_role_of(json_path)
            .map(|role| {
                self.theme
                    .read(cx)
                    .font_spec(role)
                    .missing_fallbacks
                    .clone()
            })
            .unwrap_or_default();
        let count = families.len();
        let row_text = labonair_ui_kit::ui_text(cx, 12.0);

        let mut stack = v_stack().gap(px(2.0));
        for (index, family) in families.iter().enumerate() {
            let is_missing = missing.contains(family);
            let label = if is_missing {
                format!("{family} (not installed)")
            } else {
                family.clone()
            };
            // `step` is the move direction; `None` removes the entry.
            let action =
                |id: &str, icon: IconName, tooltip: &str, enabled: bool, step: Option<i32>| {
                    let button = icon_button_builder(
                        SharedString::from(format!("fontlist-{id}-{index}")),
                        *c,
                        icon,
                    )
                    .variant(ButtonVariant::Subtle)
                    .size(ButtonSize::IconXs)
                    .shape(IconButtonShape::Square)
                    .disabled(!enabled);
                    if enabled {
                        button
                            .tooltip(SharedString::from(tooltip.to_string()))
                            .render()
                            .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| match step {
                                Some(delta) => this.font_list_move(json_path, index, delta, cx),
                                None => this.font_list_remove(json_path, index, cx),
                            }))
                            .into_any_element()
                    } else {
                        button.render().into_any_element()
                    }
                };
            stack = stack.child(
                h_stack()
                    .gap(px(4.0))
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(row_text)
                            .text_color(if is_missing { c.muted } else { c.fg })
                            .child(SharedString::from(label)),
                    )
                    .child(action(
                        "up",
                        IconName::ArrowUp,
                        "Move up",
                        !disabled && index > 0,
                        Some(-1),
                    ))
                    .child(action(
                        "down",
                        IconName::ArrowDown,
                        "Move down",
                        !disabled && index + 1 < count,
                        Some(1),
                    ))
                    .child(action("remove", IconName::Close, "Remove", !disabled, None)),
            );
        }

        let listed = families.clone();
        let options: Vec<SelectOption> = self
            .system_fonts
            .iter()
            .filter(|font| !listed.contains(&font.to_string()))
            .map(|font| (font.clone(), font.clone()))
            .collect();
        let label = if self.font_loading {
            "Loading fonts…"
        } else if self.font_error.is_some() {
            "Fonts unavailable"
        } else {
            "Add font…"
        };
        let trigger_id = SharedString::from(format!("fontlist-add-{json_path}"));
        let add = if disabled || options.is_empty() {
            select_trigger_disabled(trigger_id, *c, label).into_any_element()
        } else {
            let is_open = self.dropdown.as_ref().is_some_and(|d| d.key == json_path);
            select_trigger(trigger_id, *c, label, is_open)
                .relative()
                .child(self.select_bounds_probe(json_path, cx))
                .on_click(cx.listener(move |this, ev: &ClickEvent, _w, cx| {
                    this.activate_select_trigger(json_path, ev, options.clone(), None, 0, cx);
                }))
                .into_any_element()
        };

        v_stack()
            .w(px(320.0))
            .gap(px(4.0))
            .child(stack)
            .child(add)
            .into_any_element()
    }

    /// The current family list of a `FieldControl::FontFamilyList` field.
    fn font_list_current(&self, json_path: &'static str, cx: &App) -> Vec<String> {
        let value = self
            .field_by_path(json_path)
            .and_then(|field| self.field_value(field, cx));
        font_list_values(value.as_ref())
    }

    fn font_list_write(
        &mut self,
        json_path: &'static str,
        families: &[String],
        cx: &mut Context<Self>,
    ) {
        let arr = Value::Array(
            families
                .iter()
                .map(|name| Value::String(name.clone()))
                .collect(),
        );
        self.set_field_value(json_path, arr, cx);
    }

    /// Append `family` unless the list already has it.
    fn font_list_add(&mut self, json_path: &'static str, family: String, cx: &mut Context<Self>) {
        let mut families = self.font_list_current(json_path, cx);
        if !families.contains(&family) {
            families.push(family);
            self.font_list_write(json_path, &families, cx);
        }
    }

    fn font_list_remove(&mut self, json_path: &'static str, index: usize, cx: &mut Context<Self>) {
        let mut families = self.font_list_current(json_path, cx);
        if index < families.len() {
            families.remove(index);
            self.font_list_write(json_path, &families, cx);
        }
    }

    fn font_list_move(
        &mut self,
        json_path: &'static str,
        index: usize,
        delta: i32,
        cx: &mut Context<Self>,
    ) {
        let mut families = self.font_list_current(json_path, cx);
        let Some(target) = index.checked_add_signed(delta as isize) else {
            return;
        };
        if index < families.len() && target < families.len() {
            families.swap(index, target);
            self.font_list_write(json_path, &families, cx);
        }
    }

    /// Apply a value chosen from an open select. A `FontFamilyList` field adds
    /// the family to its list; every other field takes it as the new value.
    fn choose_dropdown_value(
        &mut self,
        json_path: &'static str,
        value: String,
        cx: &mut Context<Self>,
    ) {
        let is_list = self
            .field_by_path(json_path)
            .is_some_and(|field| matches!(field.control, FieldControl::FontFamilyList));
        if is_list {
            self.font_list_add(json_path, value, cx);
        } else {
            self.set_field_value(json_path, Value::String(value), cx);
        }
    }

    fn sftp_columns_write(
        &mut self,
        json_path: &'static str,
        cols: &[SftpColumn],
        cx: &mut Context<Self>,
    ) {
        let arr = Value::Array(
            cols.iter()
                .map(|col| Value::String(col.token().to_string()))
                .collect(),
        );
        self.set_field_value(json_path, arr, cx);
    }

    fn sftp_columns_toggle(
        &mut self,
        json_path: &'static str,
        col: SftpColumn,
        checked: bool,
        cx: &mut Context<Self>,
    ) {
        let field = self.field_by_path(json_path).copied();
        let cur = field.and_then(|f| self.field_value(&f, cx));
        let mut cols = sftp_visible_columns(cur.as_ref());
        cols.retain(|x| *x != col);
        if checked {
            cols.push(col);
        }
        self.sftp_columns_write(json_path, &cols, cx);
    }

    fn sftp_columns_move(
        &mut self,
        json_path: &'static str,
        col: SftpColumn,
        delta: i32,
        cx: &mut Context<Self>,
    ) {
        let field = self.field_by_path(json_path).copied();
        let cur = field.and_then(|f| self.field_value(&f, cx));
        let mut cols = sftp_visible_columns(cur.as_ref());
        let Some(i) = cols.iter().position(|x| *x == col) else {
            return;
        };
        let j = i as i32 + delta;
        if j < 0 || j as usize >= cols.len() {
            return;
        }
        cols.swap(i, j as usize);
        self.sftp_columns_write(json_path, &cols, cx);
    }

    // ── T19-004: top-level render dispatch ──────────────────────────────

    pub(crate) fn render_body(
        &mut self,
        window: &mut Window,
        c: &Palette,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        // T19-007: search results occupy the main surface and use the same
        // canonical field renderer as ordinary category pages. The sidebar
        // remains stable, so search never replaces the user's orientation.
        if !self.search.trim().is_empty() {
            return self.render_search_body(c, cx);
        }
        self.render_generated_body(window, c, cx)
    }

    fn render_search_body(&mut self, c: &Palette, cx: &mut Context<Self>) -> gpui::AnyElement {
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
    fn render_generated_body(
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
        if self.pages[self.active_area].key == "terminal" && self.active_subpage.is_none() {
            if let Some(font) = blocks.iter_mut().find(|b| b.title == Some("Font")) {
                font.items.insert(0, SectionItem::TerminalPreview);
            }
        }
        // The Background Hosts sub-page opens with the host's live status and
        // session list (unix only: without a service there are no rows).
        if self.pages[self.active_area].key == "terminal"
            && self.active_subpage.is_some_and(|i| {
                self.pages[self.active_area].sub_pages[i].slug == "background-hosts"
            })
        {
            let live = self.background_host_items(cx);
            if let Some(group) = blocks
                .iter_mut()
                .find(|b| b.title == Some(crate::background_host::SECTION))
            {
                group
                    .items
                    .extend(live.into_iter().map(SectionItem::BackgroundHost));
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
    fn block_list(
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
    fn prepare_content_list(&mut self, key: String, blocks: &[SectionBlock]) {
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
    fn full_page_surface(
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
    fn render_block(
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
                SectionItem::EditorPreview => {
                    let theme = self.theme.clone();
                    let preview = self
                        .editor_preview
                        .get_or_insert_with(|| {
                            cx.new(|_| crate::editor_preview::EditorPreview::new(theme))
                        })
                        .clone();
                    div()
                        .w_full()
                        .p(c.space(12.0))
                        .child(preview)
                        .into_any_element()
                }
                SectionItem::About => self.render_about(c, cx),
                SectionItem::TerminalPreview => {
                    let theme = self.theme.clone();
                    let preview = self
                        .terminal_preview
                        .get_or_insert_with(|| {
                            cx.new(|cx| crate::terminal_preview::TerminalPreview::new(theme, cx))
                        })
                        .clone();
                    div()
                        .w_full()
                        .p(c.space(12.0))
                        .child(preview)
                        .into_any_element()
                }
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
    fn render_owner_surface_row(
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
    fn render_subpage_link(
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

/// One virtualized list item: an optional title and the rows of its card.
#[derive(Clone)]
struct SectionBlock {
    title: Option<&'static str>,
    items: Vec<SectionItem>,
}

#[derive(Clone)]
enum SectionItem {
    Field(AnyField),
    OwnerSurface(SettingsSurfaceId),
    /// Live editor-font sample (`crate::editor_preview`).
    EditorPreview,
    /// Live terminal sample (`crate::terminal_preview`).
    TerminalPreview,
    /// The About card (`crate::about`).
    About,
    /// `(slug, title, description)` of a sub-page entry row.
    SubPageLink(&'static str, &'static str, &'static str),
    /// Two or more adjacent tile-group fields shown side by side.
    TileRow(Vec<AnyField>),
    /// A live row of the background-host group (`crate::background_host`).
    BackgroundHost(crate::background_host::HostItem),
}

/// The titles of the sections that have at least one applicable row.
pub(crate) fn section_titles(
    items: &[SettingsPageItem],
    fields: &[AnyField],
    leftover: &[AnyField],
    hidden: &HashSet<&'static str>,
) -> Vec<&'static str> {
    section_blocks(items, fields, leftover, hidden)
        .into_iter()
        .filter_map(|block| block.title)
        .collect()
}

/// Group a page's items into section cards. Rows before the first header form
/// an untitled card; `leftover` fields become a trailing "Other" card; empty
/// sections are dropped.
fn section_blocks(
    items: &[SettingsPageItem],
    fields: &[AnyField],
    leftover: &[AnyField],
    hidden: &HashSet<&'static str>,
) -> Vec<SectionBlock> {
    let mut blocks: Vec<SectionBlock> = Vec::new();
    fn current(blocks: &mut Vec<SectionBlock>) -> &mut SectionBlock {
        if blocks.is_empty() {
            blocks.push(SectionBlock {
                title: None,
                items: Vec::new(),
            });
        }
        let last = blocks.len() - 1;
        &mut blocks[last]
    }
    for item in items {
        match item {
            SettingsPageItem::SectionHeader(label) => blocks.push(SectionBlock {
                title: Some(label),
                items: Vec::new(),
            }),
            SettingsPageItem::Item(path) => {
                if let Some(field) = fields.iter().find(|field| field.json_path == *path) {
                    current(&mut blocks).items.push(SectionItem::Field(*field));
                }
            }
            SettingsPageItem::SubPageLink(slug) => {
                current(&mut blocks)
                    .items
                    .push(SectionItem::SubPageLink(slug, slug, ""));
            }
            SettingsPageItem::OwnerSurface(id) => {
                current(&mut blocks)
                    .items
                    .push(SectionItem::OwnerSurface(*id));
            }
        }
    }
    if !leftover.is_empty() {
        blocks.push(SectionBlock {
            title: Some("Other"),
            items: leftover.iter().copied().map(SectionItem::Field).collect(),
        });
    }
    for block in &mut blocks {
        block.items.retain(|item| match item {
            SectionItem::Field(field) => !hidden.contains(field.json_path),
            SectionItem::SubPageLink(slug, _, _) => !hidden.contains(format!(">{slug}").as_str()),
            _ => true,
        });
    }
    blocks.retain(|block| !block.items.is_empty());
    for block in &mut blocks {
        merge_tile_rows(&mut block.items);
    }
    blocks
}

/// Replace runs of 2+ adjacent `Tiles` fields with one [`SectionItem::TileRow`].
fn merge_tile_rows(items: &mut Vec<SectionItem>) {
    let is_tiles = |item: &SectionItem| matches!(item, SectionItem::Field(f) if matches!(f.control, FieldControl::Tiles(_)));
    let mut out = Vec::with_capacity(items.len());
    let mut run: Vec<AnyField> = Vec::new();
    let flush = |run: &mut Vec<AnyField>, out: &mut Vec<SectionItem>| match run.len() {
        0 => {}
        1 => out.push(SectionItem::Field(run.remove(0))),
        _ => out.push(SectionItem::TileRow(std::mem::take(run))),
    };
    for item in items.drain(..) {
        if is_tiles(&item) {
            if let SectionItem::Field(f) = item {
                run.push(f);
            }
        } else {
            flush(&mut run, &mut out);
            out.push(item);
        }
    }
    flush(&mut run, &mut out);
    *items = out;
}

/// The read-out next to a slider: whole numbers for integer fields, two
/// decimals otherwise, followed by the field's unit.
fn slider_readout(value: f64, int: bool, unit: Option<&str>) -> String {
    let number = if int {
        format!("{}", value.round() as i64)
    } else {
        format!("{value:.2}")
    };
    match unit {
        Some(unit) => format!("{number} {unit}"),
        None => number,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sections_become_cards_and_empty_sections_are_dropped() {
        let fields = crate::schema::all_fields();
        let items = [
            SettingsPageItem::SectionHeader("Empty"),
            SettingsPageItem::SectionHeader("Startup"),
            SettingsPageItem::Item("general.restoreWindowState"),
            SettingsPageItem::OwnerSurface(SettingsSurfaceId::new("surface")),
            SettingsPageItem::Item("general.missing"),
        ];
        let leftover = [fields[0]];
        let blocks = section_blocks(&items, &fields, &leftover, &HashSet::new());
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0].title, Some("Startup"));
        assert_eq!(blocks[0].items.len(), 2);
        assert_eq!(blocks[1].title, Some("Other"));
    }

    #[test]
    fn inapplicable_rows_and_emptied_sections_disappear() {
        let fields = crate::schema::all_fields();
        let items = [
            SettingsPageItem::SectionHeader("Vim"),
            SettingsPageItem::Item("editor.vimHlsearch"),
            SettingsPageItem::SectionHeader("Hints"),
            SettingsPageItem::Item("editor.editorInlayHints"),
            SettingsPageItem::SubPageLink("inline-hints"),
        ];
        let hidden = HashSet::from(["editor.vimHlsearch", ">inline-hints"]);
        let blocks = section_blocks(&items, &fields, &[], &hidden);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].title, Some("Hints"));
        assert_eq!(blocks[0].items.len(), 1);
    }

    #[test]
    fn slider_readouts_format_by_kind() {
        assert_eq!(slider_readout(13.0, true, Some("pt")), "13 pt");
        assert_eq!(slider_readout(1.5, false, None), "1.50");
    }

    #[test]
    fn sftp_column_values_are_filtered_and_deduplicated_in_order() {
        let value = Value::Array(
            ["modified", "unknown", "size", "modified", "permissions"]
                .into_iter()
                .map(|token| Value::String(token.to_owned()))
                .collect(),
        );
        assert_eq!(
            sftp_visible_columns(Some(&value)),
            [
                SftpColumn::Modified,
                SftpColumn::Size,
                SftpColumn::Permissions
            ]
        );
    }

    #[test]
    fn invalid_or_missing_sftp_column_values_use_the_default() {
        let expected = default_sftp_columns();
        assert_eq!(sftp_visible_columns(None), expected);
        assert_eq!(
            sftp_visible_columns(Some(&Value::String("invalid".to_owned()))),
            expected
        );
    }

    #[test]
    fn font_fallback_values_keep_only_normalized_family_names() {
        let value = serde_json::json!(["  Menlo ", "", 3, "Menlo", "Symbols Nerd Font"]);
        assert_eq!(
            font_list_values(Some(&value)),
            ["Menlo", "Symbols Nerd Font"]
        );
        assert!(font_list_values(None).is_empty());
        assert!(font_list_values(Some(&Value::String("Menlo".to_owned()))).is_empty());
    }

    #[test]
    fn project_scope_disables_only_fields_outside_the_project_whitelist() {
        assert!(!field_disabled_in_scope(
            SettingsScope::User,
            "appearance.appFontSize"
        ));
        assert!(!field_disabled_in_scope(
            SettingsScope::Project,
            "general.restoreWindowState"
        ));
        assert!(field_disabled_in_scope(
            SettingsScope::Project,
            "appearance.appFontSize"
        ));
    }
}
