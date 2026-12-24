// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Generic field renderer: dropdown layer, `render_field`
//! (dispatches on `FieldControl` — the renderer registry), the generated-page
//! renderer (static section headers + trailing "Other" fallback; section
//! navigation lives in the sidebar per `docs/settings.md`), the
//! top-level `render_body` dispatch.
//!
//! Part of `SettingsView` — see `crate::view`.

mod body;
mod controls;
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

/// Agent alert channels that only have a macOS adapter.
fn unsupported_on_this_platform(json_path: &str) -> bool {
    !cfg!(target_os = "macos")
        && (json_path == "workspace.notifications.agentAlertVolume"
            || (json_path.starts_with("workspace.notifications.agentActivity.")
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

    /// The floating options list for an open `Select`/`FontFamily` dropdown.
    /// Rendered as a `deferred` + `anchored` layer so it is not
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
        let mut description = field.meta.description;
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
            // both numeric controls are the shared `NumberField`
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
                // role default (ADR 0010); say so instead of silently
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
                match self.slider_state(field, current, window, cx) {
                    Some(state) => {
                        let readout = slider_readout(state.read(cx).value(), int, field.meta.unit);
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
            FieldControl::ThemeColor => {
                let stored = value.as_ref().and_then(|v| v.as_str()).unwrap_or("");
                self.theme_color_picker(json_path, stored, cx)
                    .into_any_element()
            }
            FieldControl::Tiles(_) => {
                control_below =
                    field.meta.control_layout == crate::schema::FieldControlLayout::Automatic;
                self.tile_group_control(field, value.clone(), field_disabled, c, cx)
            }
            FieldControl::Positions(rows) => {
                let current = value.as_ref().and_then(Value::as_str).unwrap_or_default();
                if let Some(option) = rows
                    .iter()
                    .flat_map(|cells| cells.iter().flatten())
                    .find(|option| option.token == current)
                {
                    description = option.description;
                }
                let view = cx.entity();
                let mut picker = labonair_ui_kit::position_picker(
                    SharedString::from(format!("positions-{json_path}")),
                    *c,
                    current.to_owned(),
                )
                .disabled(field_disabled);
                for cells in rows {
                    picker = picker.row(cells.iter().map(|cell| {
                        cell.map(|o| labonair_ui_kit::position_slot(o.token, o.label))
                    }));
                }
                picker
                    .on_select(move |token, _window, app| {
                        let next = Value::String(token.to_string());
                        view.update(app, |this, cx| this.set_field_value(json_path, next, cx));
                    })
                    .into_any_element()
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
        // a search jump briefly pulses the target row so the user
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
        .description(SharedString::from(description))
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
}

/// One virtualized list item: an optional title and the rows of its card.
#[derive(Clone)]
struct SectionBlock {
    title: Option<&'static str>,
    items: Vec<SectionItem>,
}

#[derive(Clone)]
pub(crate) enum SectionItem {
    Field(AnyField),
    OwnerSurface(SettingsSurfaceId),
    /// Live editor-font sample (`crate::editor_preview`).
    EditorPreview,
    /// Live terminal sample (`crate::terminal_preview`).
    TerminalPreview,
    /// Live tab sample (`crate::tab_preview`).
    TabPreview,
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
#[path = "generic_tests.rs"]
mod tests;
