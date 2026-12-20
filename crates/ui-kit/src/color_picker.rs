// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! `ColorPicker`: a swatch trigger opening a popover with a colour grid, a hex
//! field and, when the owner allows it, a "Follow theme color" choice.

use gpui::{
    canvas, div, prelude::FluentBuilder, px, AppContext, Bounds, Context, Entity, EventEmitter,
    FocusHandle, Focusable, Hsla, InteractiveElement, IntoElement, KeyDownEvent, ParentElement,
    Pixels, Render, StatefulInteractiveElement, Styled, Subscription, Window,
};
use gpui_component::input::InputEvent;
use labonair_theme_tokens::{parse_color, to_hex, GlobalActiveTheme};

use crate::palette::Palette;
use crate::popover::trigger_popover;
use crate::text_field::{
    text_field, text_field_surface_sized, text_input, InputState, TextFieldSize, TextFieldState,
};
use crate::Tooltip;

/// What the picker holds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ColorChoice {
    /// The theme's primary colour, whatever it currently is.
    Theme,
    Color(Hsla),
}

/// Emitted when the user picks a value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ColorPickerEvent {
    Change(ColorChoice),
}

const SHADES: [usize; 11] = [950, 900, 800, 700, 600, 500, 400, 300, 200, 100, 50];
const PANEL_WIDTH: f32 = 278.0;

fn rows() -> [fn(usize) -> Hsla; 9] {
    use gpui_component as gc;
    [
        gc::stone,
        gc::red,
        gc::orange,
        gc::yellow,
        gc::green,
        gc::cyan,
        gc::blue,
        gc::purple,
        gc::pink,
    ]
}

/// The colour picker view. The owner keeps the value and feeds it back through
/// [`ColorPicker::set_value`].
pub struct ColorPicker {
    value: Option<ColorChoice>,
    follow_theme: bool,
    open: bool,
    bounds: Bounds<Pixels>,
    focus: FocusHandle,
    hex: Option<(Entity<InputState>, Subscription)>,
}

impl EventEmitter<ColorPickerEvent> for ColorPicker {}

impl Focusable for ColorPicker {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ColorPicker {
    pub fn new(value: Option<ColorChoice>, cx: &mut Context<Self>) -> Self {
        Self {
            value,
            follow_theme: false,
            open: false,
            bounds: Bounds::default(),
            focus: cx.focus_handle(),
            hex: None,
        }
    }

    /// Offer "Follow theme color".
    pub fn follow_theme_option(mut self) -> Self {
        self.follow_theme = true;
        self
    }

    pub fn value(&self) -> Option<ColorChoice> {
        self.value
    }

    pub fn set_value(&mut self, value: Option<ColorChoice>, cx: &mut Context<Self>) {
        if self.value != value {
            self.value = value;
            cx.notify();
        }
    }

    fn pick(&mut self, choice: ColorChoice, window: &mut Window, cx: &mut Context<Self>) {
        self.value = Some(choice);
        self.focus.focus(window);
        self.close(cx);
        cx.emit(ColorPickerEvent::Change(choice));
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        self.open = false;
        self.hex = None;
        cx.notify();
    }

    fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let initial = match self.value {
            Some(ColorChoice::Color(color)) => to_hex(color),
            _ => String::new(),
        };
        let input = cx.new(|cx| {
            text_field(window, cx)
                .placeholder("#rrggbb")
                .default_value(initial)
        });
        let subscription = cx.subscribe_in(
            &input,
            window,
            |this, input, event: &InputEvent, window, cx| match event {
                InputEvent::Change => cx.notify(),
                InputEvent::PressEnter { .. } => {
                    if let Ok(color) = parse_color(&input.read(cx).value()) {
                        this.pick(ColorChoice::Color(color), window, cx);
                    }
                }
                _ => {}
            },
        );
        self.hex = Some((input, subscription));
        self.open = true;
        cx.notify();
    }

    fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open {
            self.close(cx);
        } else {
            self.open(window, cx);
        }
    }

    fn swatch(
        &self,
        ix: usize,
        color: Hsla,
        c: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .id(("color-swatch", ix))
            .size(px(20.0))
            .flex_shrink_0()
            .bg(color)
            .border_1()
            .border_color(c.border)
            .cursor_pointer()
            .hover(|s| s.border_color(c.fg))
            .on_hover(cx.listener(move |this, hovered: &bool, window, cx| {
                if let (true, Some((input, _))) = (*hovered, this.hex.as_ref()) {
                    input.update(cx, |input, cx| input.set_value(to_hex(color), window, cx));
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.pick(ColorChoice::Color(color), window, cx)
            }))
    }

    fn panel(&self, c: Palette, cx: &mut Context<Self>) -> gpui::Div {
        let rows = rows();
        let featured = rows[1..]
            .iter()
            .flat_map(|shade| [shade(500), shade(200)])
            .take(12)
            .enumerate()
            .map(|(ix, color)| self.swatch(ix, color, c, cx).into_any_element())
            .collect::<Vec<_>>();
        let grid = rows
            .iter()
            .enumerate()
            .map(|(row, shade)| {
                div().flex().gap(px(2.0)).children(
                    SHADES
                        .iter()
                        .enumerate()
                        .map(|(col, step)| {
                            let ix = 100 + row * SHADES.len() + col;
                            self.swatch(ix, shade(*step), c, cx).into_any_element()
                        })
                        .collect::<Vec<_>>(),
                )
            })
            .collect::<Vec<_>>();
        let theme_selected = self.value == Some(ColorChoice::Theme);
        div()
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            .child(div().flex().gap(px(2.0)).children(featured))
            .child(div().flex().flex_col().gap(px(2.0)).children(grid))
            .when_some(self.hex.as_ref(), |panel, (input, _)| {
                let preview = parse_color(&input.read(cx).value()).ok();
                panel.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .size(px(20.0))
                                .flex_shrink_0()
                                .rounded(px(c.radius.sm))
                                .when_some(preview, |swatch, color| swatch.bg(color)),
                        )
                        .child(
                            text_field_surface_sized(
                                "color-hex",
                                c,
                                TextFieldState::Normal,
                                TextFieldSize::Compact,
                                text_input(input, c),
                            )
                            .flex_1(),
                        ),
                )
            })
            .when(self.follow_theme, |panel| {
                panel.child(
                    div()
                        .id("color-follow-theme")
                        .tab_index(0)
                        .flex()
                        .items_center()
                        .gap_2()
                        .p_1()
                        .rounded(px(c.radius.md))
                        .cursor_pointer()
                        .text_size(c.text(12.0))
                        .text_color(c.fg)
                        .when(theme_selected, |row| row.bg(c.selected_fill))
                        .hover(|s| s.bg(c.hover))
                        .focus(|s| s.bg(c.hover))
                        .child(div().size(px(20.0)).rounded(px(c.radius.sm)).bg(c.primary))
                        .child("Follow theme color")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.pick(ColorChoice::Theme, window, cx)
                        })),
                )
            })
    }
}

impl Render for ColorPicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(active) = cx.try_global::<GlobalActiveTheme>() else {
            return div();
        };
        let c = Palette::from_theme(&active.0);
        let shown = match self.value {
            Some(ColorChoice::Theme) => Some(c.primary),
            Some(ColorChoice::Color(color)) => Some(color),
            None => None,
        };
        let entity = cx.entity();
        let bounds_entity = entity.clone();
        let trigger = div()
            .id("color-picker-trigger")
            .track_focus(&self.focus)
            .tab_index(0)
            .relative()
            .size(px(32.0))
            .rounded(px(c.radius.md))
            .border_1()
            .border_color(if self.open { c.field_ring } else { c.input })
            .focus(|s| s.border_color(c.field_ring))
            .cursor_pointer()
            .p(px(3.0))
            .when_some(shown.filter(|_| !self.open), |trigger, color| {
                let label = if self.value == Some(ColorChoice::Theme) {
                    "Follows theme color".to_string()
                } else {
                    to_hex(color)
                };
                trigger.tooltip(move |window, cx| Tooltip::new(label.clone()).build(window, cx))
            })
            .child(
                div()
                    .size_full()
                    .rounded(px(c.radius.sm))
                    .when_some(shown, |swatch, color| swatch.bg(color)),
            )
            .child(
                canvas(
                    move |bounds, _, cx| {
                        bounds_entity.update(cx, |this, _| this.bounds = bounds);
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
            .on_click(cx.listener(|this, _, window, cx| this.toggle(window, cx)))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if this.open && event.keystroke.key == "escape" {
                    this.close(cx);
                    cx.stop_propagation();
                }
            }));
        let open = self.open.then(|| {
            let bounds = self.bounds;
            let content = self.panel(c, cx).into_any_element();
            trigger_popover(
                bounds,
                px(PANEL_WIDTH),
                c,
                move |window, cx| {
                    // A press on the trigger is left to its own click, which
                    // would otherwise reopen what this just closed.
                    if !bounds.contains(&window.mouse_position()) {
                        entity.update(cx, |this, cx| this.close(cx));
                    }
                },
                content,
            )
        });
        div().child(trigger).children(open)
    }
}

#[cfg(test)]
mod tests {
    use gpui::{point, size, Modifiers, TestAppContext, VisualTestContext};
    use labonair_theme_tokens::{ActiveTheme, Theme, ThemeMetrics};

    use super::*;

    struct Host {
        picker: Entity<ColorPicker>,
        top: f32,
    }

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .pt(px(self.top))
                .pl(px(40.0))
                .child(div().w(px(32.0)).child(self.picker.clone()))
        }
    }

    fn open_picker(
        top: f32,
        cx: &mut TestAppContext,
    ) -> (Entity<ColorPicker>, &mut VisualTestContext) {
        cx.update(|cx| {
            gpui_component::init(cx);
            cx.set_global(GlobalActiveTheme(ActiveTheme::new(
                Theme::dark(),
                ThemeMetrics::default(),
            )));
        });
        let (host, cx) = cx.add_window_view(|_, cx| Host {
            picker: cx.new(|cx| ColorPicker::new(None, cx).follow_theme_option()),
            top,
        });
        cx.simulate_resize(size(px(600.0), px(600.0)));
        let picker = host.read_with(cx, |host, _| host.picker.clone());
        (picker, cx)
    }

    #[gpui::test]
    fn the_trigger_opens_and_closes_without_choosing(cx: &mut TestAppContext) {
        for top in [50.0, 500.0] {
            let (picker, cx) = open_picker(top, cx);
            for y in [top + 2.0, top + 30.0] {
                let trigger = point(px(56.0), px(y));
                cx.simulate_click(trigger, Modifiers::none());
                assert!(picker.read_with(cx, |p, _| p.open), "opens at {y}");
                cx.simulate_click(trigger, Modifiers::none());
                picker.read_with(cx, |p, _| {
                    assert!(!p.open, "closes at {y}");
                    assert_eq!(p.value(), None, "chooses nothing at {y}");
                });
            }
        }
    }

    #[gpui::test]
    fn outside_clicks_and_escape_close(cx: &mut TestAppContext) {
        let (picker, cx) = open_picker(50.0, cx);
        let trigger = point(px(56.0), px(66.0));
        cx.simulate_click(trigger, Modifiers::none());
        cx.simulate_click(point(px(580.0), px(20.0)), Modifiers::none());
        assert!(!picker.read_with(cx, |p, _| p.open));
        cx.simulate_click(trigger, Modifiers::none());
        cx.simulate_keystrokes("escape");
        assert!(!picker.read_with(cx, |p, _| p.open));
    }

    #[gpui::test]
    fn picking_the_theme_colour_emits_it_and_closes(cx: &mut TestAppContext) {
        let (picker, cx) = open_picker(50.0, cx);
        let events = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let seen = events.clone();
        cx.update(|_, cx| {
            cx.subscribe(&picker, move |_, event: &ColorPickerEvent, _| {
                seen.borrow_mut().push(*event);
            })
            .detach();
        });
        cx.update(|window, cx| {
            picker.update(cx, |picker, cx| picker.pick(ColorChoice::Theme, window, cx));
        });
        cx.run_until_parked();
        assert_eq!(
            *events.borrow(),
            [ColorPickerEvent::Change(ColorChoice::Theme)]
        );
        picker.read_with(cx, |picker, _| assert!(!picker.open));
    }
}
