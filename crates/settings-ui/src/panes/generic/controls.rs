// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Tile, text, SFTP-column and font-list controls with their write paths.

use super::*;

impl SettingsView {
    pub(super) fn tile_group_control(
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
        if field.meta.control_layout == crate::schema::FieldControlLayout::Trailing {
            group = group.row();
        }
        for option in options {
            let tile = preview_tile(option.token, option.label, option.preview);
            let tile = if !cfg!(target_os = "macos")
                && json_path == "workspace.notifications.delivery"
                && option.token == "system"
            {
                tile.disabled_with_reason("Available on macOS only")
            } else {
                tile
            };
            group = group.tile(tile);
        }
        group
            .on_select(move |token, _window, app| {
                let next = tile_value(stored.as_ref(), token);
                view.update(app, |this, cx| this.set_field_value(json_path, next, cx));
            })
            .into_any_element()
    }

    pub(super) fn render_tile_row(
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
    pub(super) fn render_text_control(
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
    pub(super) fn render_sftp_columns_control(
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
    pub(super) fn render_font_list_control(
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
    pub(super) fn font_list_current(&self, json_path: &'static str, cx: &App) -> Vec<String> {
        let value = self
            .field_by_path(json_path)
            .and_then(|field| self.field_value(field, cx));
        font_list_values(value.as_ref())
    }

    pub(super) fn font_list_write(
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
    pub(super) fn font_list_add(
        &mut self,
        json_path: &'static str,
        family: String,
        cx: &mut Context<Self>,
    ) {
        let mut families = self.font_list_current(json_path, cx);
        if !families.contains(&family) {
            families.push(family);
            self.font_list_write(json_path, &families, cx);
        }
    }

    pub(super) fn font_list_remove(
        &mut self,
        json_path: &'static str,
        index: usize,
        cx: &mut Context<Self>,
    ) {
        let mut families = self.font_list_current(json_path, cx);
        if index < families.len() {
            families.remove(index);
            self.font_list_write(json_path, &families, cx);
        }
    }

    pub(super) fn font_list_move(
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
    pub(super) fn choose_dropdown_value(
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

    pub(super) fn sftp_columns_write(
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

    pub(super) fn sftp_columns_toggle(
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

    pub(super) fn sftp_columns_move(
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
}
