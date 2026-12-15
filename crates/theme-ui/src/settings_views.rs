// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Theme-owned views embedded inline on the Settings "Themes" page
//! (ADR 0003): the colour-theme grid and the icon-theme picker.
//!
//! Both are *row stacks*: the Settings page supplies the card, these views
//! contribute rows separated by hairlines. They read and write only the theme
//! owner's state (`ThemeStore` plus the persisted selection through this
//! crate's [`crate::activate_app_theme`] policy); Settings never touches it.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use gpui::prelude::FluentBuilder;
use gpui::{
    canvas, div, px, App, AppContext as _, Bounds, ClickEvent, Context, Entity, Focusable as _,
    InteractiveElement, IntoElement, ListAlignment, ListState, ParentElement, Pixels, Point,
    Render, ScrollHandle, SharedString, StatefulInteractiveElement, Styled, Subscription, Window,
};
use labonair_commands::{Decision, DecisionSender};
use labonair_settings::{Settings as _, SettingsStore, ThemeSettings};
use labonair_theme::registry::Appearance;
use labonair_theme::{IconThemeMeta, Theme, ThemeStore};
use labonair_ui_kit::{
    button, confirm_dialog_floating, context_menu, dialog_surface, divider, file_icon_path,
    folder_icon_path, modal_overlay, preview_tile, preview_tile_group, select_popover,
    select_trigger, settings_row, svg_artwork, svg_path, text_field, text_input, window_overlay,
    Axis, ButtonSize, ButtonVariant, ColorSchemeChoice, ConfirmPrompt, IconName, InputEvent,
    InputState, MenuItem, Palette, PreviewKind, SelectOption, SelectPopoverAnchor, TileMock,
};

/// The persisted per-mode variant name chosen for `family`
/// (`appearance.themeVariantOverrides[family][mode]`), if any.
fn variant_override(overrides: &serde_json::Value, appearance: &str) -> Option<String> {
    overrides.get(appearance)?.as_str().map(str::to_owned)
}

/// The mini-window colours of `family` for one appearance, honouring the user's
/// variant override for that family.
fn family_mock(
    theme: &ThemeStore,
    family: &str,
    appearance: Appearance,
    overrides: &serde_json::Value,
) -> Option<TileMock> {
    let key = match appearance {
        Appearance::Light => "light",
        Appearance::Dark => "dark",
    };
    let (resolved, _warnings): (Theme, _) = theme
        .registry()
        .resolve_family_variant(
            family,
            appearance,
            variant_override(overrides, key).as_deref(),
        )
        .ok()?;
    Some(TileMock::from_theme(&resolved))
}

/// Where a theme family comes from.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Category {
    /// The user's own file in the themes folder.
    Custom,
    /// The built-in default family.
    Default,
    /// Any other family embedded in the app.
    BuiltIn,
}

impl Category {
    const ALL: [Self; 3] = [Self::Custom, Self::Default, Self::BuiltIn];

    fn label(self) -> &'static str {
        match self {
            Self::Custom => "Custom",
            Self::Default => "Default",
            Self::BuiltIn => "Built-in",
        }
    }
}

struct Family {
    id: String,
    name: String,
    category: Category,
}

/// An open right-click menu on a theme tile.
struct TileMenu {
    dark: bool,
    id: String,
    at: Point<Pixels>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ThemeScrollAxis {
    Horizontal,
    Vertical,
}

#[derive(Clone, Copy, Default)]
enum ThemeScrollGesture {
    #[default]
    Idle,
    Tracking(Option<ThemeScrollAxis>),
}

impl ThemeScrollGesture {
    fn resolve(
        &mut self,
        phase: gpui::TouchPhase,
        candidate: Option<ThemeScrollAxis>,
    ) -> ThemeScrollAxis {
        match phase {
            gpui::TouchPhase::Started => {
                *self = Self::Tracking(candidate);
                candidate.unwrap_or(ThemeScrollAxis::Vertical)
            }
            gpui::TouchPhase::Moved => match *self {
                Self::Idle => candidate.unwrap_or(ThemeScrollAxis::Vertical),
                Self::Tracking(Some(axis)) => axis,
                Self::Tracking(None) => {
                    if let Some(axis) = candidate {
                        *self = Self::Tracking(Some(axis));
                        axis
                    } else {
                        ThemeScrollAxis::Vertical
                    }
                }
            },
            gpui::TouchPhase::Ended => {
                let axis = match *self {
                    Self::Tracking(Some(axis)) => axis,
                    Self::Idle | Self::Tracking(None) => {
                        candidate.unwrap_or(ThemeScrollAxis::Vertical)
                    }
                };
                *self = Self::Idle;
                axis
            }
        }
    }
}

/// The rename dialog of a custom theme.
struct Rename {
    id: String,
    input: Entity<InputState>,
    _subscription: Subscription,
}

type OpenFile = Rc<dyn Fn(PathBuf, &mut App)>;

/// The colour-theme picker: one scrolling row of theme tiles per colour mode,
/// grouped into Custom, Default and Built-in. Each mode picks its own family
/// (`appearance.lightTheme` / `darkTheme`); a family file holds both variants.
pub struct ColorThemeSettings {
    theme: Entity<ThemeStore>,
    themes_dir: PathBuf,
    open_file: OpenFile,
    light_scroll: ScrollHandle,
    dark_scroll: ScrollHandle,
    light_gesture: Rc<RefCell<ThemeScrollGesture>>,
    dark_gesture: Rc<RefCell<ThemeScrollGesture>>,
    menu: Option<TileMenu>,
    rename: Option<Rename>,
    uninstall_confirmation: Option<(String, DecisionSender)>,
    error: Option<SharedString>,
}

impl ColorThemeSettings {
    pub fn new(
        theme: Entity<ThemeStore>,
        themes_dir: PathBuf,
        open_file: impl Fn(PathBuf, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&theme, |_, _, cx| cx.notify()).detach();
        Self {
            theme,
            themes_dir,
            open_file: Rc::new(open_file),
            light_scroll: ScrollHandle::new(),
            dark_scroll: ScrollHandle::new(),
            light_gesture: Rc::default(),
            dark_gesture: Rc::default(),
            menu: None,
            rename: None,
            uninstall_confirmation: None,
            error: None,
        }
    }

    fn path_of(&self, id: &str) -> PathBuf {
        self.themes_dir.join(format!("{id}.json"))
    }

    fn families(&self, cx: &App) -> Vec<Family> {
        let store = self.theme.read(cx);
        let mut families: Vec<Family> = Vec::new();
        for meta in store.list_themes() {
            if families.iter().any(|f| f.id == meta.family_id) {
                continue;
            }
            let category = if !meta.builtin {
                Category::Custom
            } else if meta.family_id == "default" {
                Category::Default
            } else {
                Category::BuiltIn
            };
            families.push(Family {
                id: meta.family_id,
                name: meta.family,
                category,
            });
        }
        families
    }

    fn fail(&mut self, error: String, cx: &mut Context<Self>) {
        self.error = Some(error.into());
        cx.notify();
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        let theme = self.theme.clone();
        let dir = self.themes_dir.clone();
        crate::reload_user_themes(&theme, &dir, cx);
    }

    /// Write `family` as a new custom theme named after `wanted` and select it
    /// for the mode that asked.
    fn begin_rename(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let current = self
            .theme
            .read(cx)
            .registry()
            .family_content(id)
            .map(|f| f.name.clone())
            .unwrap_or_default();
        let input = cx.new(|cx| {
            let mut state = text_field(window, cx);
            state.set_value(current, window, cx);
            state
        });
        let subscription = cx.subscribe(&input, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.finish_rename(cx);
            }
        });
        window.focus(&input.focus_handle(cx));
        self.rename = Some(Rename {
            id: id.to_string(),
            input,
            _subscription: subscription,
        });
        cx.notify();
    }

    fn finish_rename(&mut self, cx: &mut Context<Self>) {
        let Some(rename) = self.rename.take() else {
            return;
        };
        let name = rename.input.read(cx).value().to_string();
        match crate::custom_themes::rename(&self.path_of(&rename.id), &name) {
            Ok(()) => {
                self.error = None;
                self.reload(cx);
            }
            Err(error) => self.fail(error, cx),
        }
        cx.notify();
    }

    pub(crate) fn request_uninstall(
        &mut self,
        id: String,
        decision: DecisionSender,
        cx: &mut Context<Self>,
    ) {
        if let Some((_, pending)) = self.uninstall_confirmation.take() {
            pending.send(Decision::Cancelled);
        }
        self.uninstall_confirmation = Some((id, decision));
        cx.notify();
    }

    pub(crate) fn answer_uninstall(&mut self, decision: Decision, cx: &mut Context<Self>) {
        if let Some((_, sender)) = self.uninstall_confirmation.take() {
            sender.send(decision);
            cx.notify();
        }
    }

    fn tile_menu(&self, menu: &TileMenu, c: Palette, cx: &mut Context<Self>) -> gpui::AnyElement {
        let custom = self
            .families(cx)
            .iter()
            .any(|f| f.id == menu.id && f.category == Category::Custom);
        let view = cx.entity();
        let item = |id: &'static str, label: &'static str, icon: IconName| {
            MenuItem::new(id, label).icon(icon)
        };
        let run = |action: fn(&mut Self, bool, &str, &mut Window, &mut Context<Self>)| {
            let view = view.clone();
            let (dark, id) = (menu.dark, menu.id.clone());
            move |_: &ClickEvent, window: &mut Window, app: &mut App| {
                view.update(app, |this, cx| {
                    this.menu = None;
                    action(this, dark, &id, window, cx);
                });
            }
        };
        let mut items = Vec::new();
        if custom {
            items.push(item("theme-edit", "Edit", IconName::FileCode).on_click(run(
                |this, _, id, _, cx| {
                    let (open, path) = (this.open_file.clone(), this.path_of(id));
                    open(path, cx);
                },
            )));
            items.push(
                item("theme-rename", "Rename\u{2026}", IconName::Pencil).on_click(run(
                    |this, _, id, window, cx| this.begin_rename(id, window, cx),
                )),
            );
        }
        let install = view.clone();
        let install_id = menu.id.clone();
        let install_dark = menu.dark;
        items.push(
            item("theme-duplicate", "Duplicate", IconName::Copy).on_click(
                move |_: &ClickEvent, _, app| {
                    install.update(app, |this, cx| {
                        this.menu = None;
                        cx.notify();
                    });
                    labonair_commands::dispatch_user(
                        app,
                        labonair_theme::command_ids::INSTALL,
                        serde_json::json!({"id": install_id, "mode": if install_dark { "dark" } else { "light" }}),
                    );
                },
            ),
        );
        if custom {
            items.push(MenuItem::separator());
            let uninstall = view.clone();
            let uninstall_id = menu.id.clone();
            items.push(
                item("theme-delete", "Delete\u{2026}", IconName::Trash)
                    .destructive()
                    .on_click(move |_: &ClickEvent, _, app| {
                        uninstall.update(app, |this, cx| {
                            this.menu = None;
                            cx.notify();
                        });
                        dispatch_uninstall(app, &uninstall_id);
                    }),
            );
        }
        let dismiss = {
            let view = view.clone();
            move |_: &mut Window, app: &mut App| {
                view.update(app, |this, cx| {
                    this.menu = None;
                    cx.notify();
                })
            }
        };
        context_menu(menu.at, c, dismiss, items)
    }

    fn mode_section(
        &mut self,
        dark: bool,
        families: &[Family],
        c: Palette,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let (selected, overrides) = ThemeSettings::try_get(cx)
            .map(|s| {
                (
                    if dark {
                        s.dark_theme()
                    } else {
                        s.light_theme()
                    }
                    .to_string(),
                    s.theme_variant_overrides(),
                )
            })
            .unwrap_or_else(|| ("default".to_string(), Default::default()));
        let mode_active = (self.theme.read(cx).mode() == labonair_theme::ThemeMode::Dark) == dark;
        let mode_key = if dark { "dark" } else { "light" };
        let scroll = if dark {
            self.dark_scroll.clone()
        } else {
            self.light_scroll.clone()
        };
        let weak = cx.weak_entity();
        let mut columns = Vec::new();
        let mut first = true;
        for category in Category::ALL {
            let members: Vec<&Family> =
                families.iter().filter(|f| f.category == category).collect();
            if members.is_empty() {
                continue;
            }
            if !first {
                columns.push(
                    div()
                        .w(px(1.0))
                        .h(px(96.0))
                        .flex_none()
                        .bg(c.line_subtle)
                        .into_any_element(),
                );
            }
            first = false;
            let mut group = preview_tile_group(
                format!("theme-{mode_key}-{}", category.label()),
                c,
                selected.clone(),
            )
            .row();
            {
                let store = self.theme.read(cx);
                for family in &members {
                    let family_overrides = overrides.get(&family.id).cloned().unwrap_or_default();
                    let kind = PreviewKind::ColorScheme(if dark {
                        ColorSchemeChoice::Dark
                    } else {
                        ColorSchemeChoice::Light
                    });
                    let tile = preview_tile(family.id.clone(), family.name.clone(), kind);
                    let light =
                        family_mock(store, &family.id, Appearance::Light, &family_overrides);
                    let dark_mock =
                        family_mock(store, &family.id, Appearance::Dark, &family_overrides);
                    group = group.tile(match (light, dark_mock) {
                        (Some(light), Some(dark_mock)) => tile.colors(light, dark_mock),
                        _ => tile.colors(TileMock::from_palette(&c), TileMock::from_palette(&c)),
                    });
                }
            }
            let menu_weak = weak.clone();
            let group = group
                .on_select(move |id, _window, app| crate::set_mode_theme(dark, id, app))
                .on_context_menu(move |id, at, _window, app| {
                    let id = id.to_string();
                    let _ = menu_weak.update(app, |this, cx| {
                        this.menu = Some(TileMenu { dark, id, at });
                        cx.notify();
                    });
                });
            columns.push(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .gap(c.space(8.0))
                    .child(
                        div()
                            .text_size(c.control_space(12.0))
                            .text_color(c.muted)
                            .child(category.label()),
                    )
                    .child(group)
                    .into_any_element(),
            );
        }

        let new_button = button(
            SharedString::from(format!("themes-new-{mode_key}")),
            c,
            ButtonVariant::Subtle,
            ButtonSize::Xs,
        )
        .child("New")
        .on_click(move |_: &ClickEvent, _window, app| {
            labonair_commands::dispatch_user(
                app,
                labonair_theme::command_ids::CREATE,
                serde_json::json!({"name": "Untitled Theme", "base": "default", "mode": if dark { "dark" } else { "light" }}),
            );
        });

        let title = if dark { "Dark Mode" } else { "Light Mode" };
        div()
            .flex()
            .flex_col()
            .w_full()
            .gap(c.space(8.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(c.control_space(16.0))
                    .child(
                        div()
                            .flex()
                            .gap(c.space(6.0))
                            .text_size(c.control_space(14.0))
                            .text_color(c.fg)
                            .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(title))
                            .when(mode_active, |h| {
                                h.child(div().text_color(c.muted).child("\u{2014} Active"))
                            }),
                    )
                    .child(new_button),
            )
            .child(
                div()
                    .id(SharedString::from(format!("themes-scroll-{mode_key}")))
                    .w_full()
                    .overflow_hidden()
                    .px(c.control_space(16.0))
                    .pb(c.control_space(8.0))
                    .flex()
                    .flex_row()
                    .flex_nowrap()
                    .items_start()
                    .gap(c.space(16.0))
                    .track_scroll(&scroll)
                    .children(columns),
            )
            .into_any_element()
    }

    fn rename_dialog(
        &self,
        c: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let rename = self.rename.as_ref()?;
        let view = cx.entity();
        let cancel = view.clone();
        let field = div()
            .h(c.control_space(28.0))
            .px(c.space(8.0))
            .rounded(px(c.radius.md))
            .border_1()
            .border_color(c.primary)
            .child(text_input(&rename.input, c));
        let buttons = div()
            .flex()
            .gap(c.space(8.0))
            .child(
                button(
                    "theme-rename-cancel",
                    c,
                    ButtonVariant::Filled,
                    ButtonSize::Lg,
                )
                .flex_1()
                .justify_center()
                .child("Cancel")
                .on_click(move |_: &ClickEvent, _w, app| {
                    cancel.update(app, |this, cx| {
                        this.rename = None;
                        cx.notify();
                    })
                }),
            )
            .child(
                button("theme-rename-ok", c, ButtonVariant::Action, ButtonSize::Lg)
                    .flex_1()
                    .justify_center()
                    .child("Rename")
                    .on_click(move |_: &ClickEvent, _w, app| {
                        view.update(app, |this, cx| this.finish_rename(cx))
                    }),
            );
        Some(window_overlay(
            window,
            modal_overlay("theme-rename-overlay").child(
                dialog_surface("theme-rename-card", c)
                    .w(px(320.0))
                    .child(
                        div()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_size(c.control_space(15.0))
                            .child("Rename theme"),
                    )
                    .child(field)
                    .child(buttons),
            ),
        ))
    }
}

pub(crate) fn dispatch_uninstall(app: &mut App, id: &str) {
    labonair_commands::dispatch_user(
        app,
        labonair_theme::command_ids::UNINSTALL,
        serde_json::json!({"id": id}),
    );
}

impl Render for ColorThemeSettings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = Palette::from_theme(self.theme.read(cx));
        let families = self.families(cx);
        let rejected: Vec<(SharedString, SharedString)> = self
            .theme
            .read(cx)
            .rejected_themes()
            .iter()
            .map(|rejected| {
                let name = rejected
                    .path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| rejected.path.display().to_string());
                (name.into(), rejected.reason.to_string().into())
            })
            .collect();

        let light = self.mode_section(false, &families, c, cx);
        let dark = self.mode_section(true, &families, c, cx);

        let themes_dir = self.themes_dir.clone();
        let open_folder = button(
            "themes-open-folder",
            c,
            ButtonVariant::OutlinedGhost,
            ButtonSize::Xs,
        )
        .child("Open themes folder")
        .on_click(move |_: &ClickEvent, _window, app| reveal_dir(&themes_dir, app));

        let menu = self.menu.as_ref().map(|menu| self.tile_menu(menu, c, cx));
        let rename = self.rename_dialog(c, window, cx);
        let confirm = self.uninstall_confirmation.as_ref().map(|(id, _)| {
            let name = families
                .iter()
                .find(|f| f.id.as_str() == id.as_str())
                .map_or(id.clone(), |f| f.name.clone());
            let prompt = ConfirmPrompt::destructive(
                format!("Delete \u{201c}{name}\u{201d}?"),
                "The theme file is removed from the themes folder. This cannot be undone.",
                "Delete",
            );
            let view = cx.entity();
            let cancel = view.clone();
            confirm_dialog_floating(
                "theme-delete-confirm",
                c,
                &prompt,
                move |_, _, app| {
                    cancel.update(app, |this, cx| {
                        this.answer_uninstall(Decision::Cancelled, cx)
                    })
                },
                move |_, _, app| {
                    view.update(app, |this, cx| {
                        this.answer_uninstall(Decision::Confirmed, cx)
                    })
                },
                window,
                cx,
            )
        });

        let light_scroll = self.light_scroll.clone();
        let dark_scroll = self.dark_scroll.clone();
        let light_gesture = self.light_gesture.clone();
        let dark_gesture = self.dark_gesture.clone();
        let view = window.current_view();
        let scroll_capture = canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                window.on_mouse_event(move |event: &gpui::ScrollWheelEvent, phase, window, cx| {
                    if phase != gpui::DispatchPhase::Capture {
                        return;
                    }
                    let (scroll, gesture) = if light_scroll.bounds().contains(&event.position) {
                        (&light_scroll, &light_gesture)
                    } else if dark_scroll.bounds().contains(&event.position) {
                        (&dark_scroll, &dark_gesture)
                    } else {
                        return;
                    };
                    let delta = event.delta.pixel_delta(window.line_height());
                    let candidate = if event.modifiers.shift {
                        Some(ThemeScrollAxis::Horizontal)
                    } else if delta.x == px(0.0) && delta.y == px(0.0) {
                        None
                    } else if delta.x.abs() > delta.y.abs() {
                        Some(ThemeScrollAxis::Horizontal)
                    } else {
                        Some(ThemeScrollAxis::Vertical)
                    };
                    let axis = gesture.borrow_mut().resolve(event.touch_phase, candidate);
                    if axis != ThemeScrollAxis::Horizontal {
                        return;
                    }

                    let horizontal_delta = if event.modifiers.shift {
                        if delta.y != px(0.0) {
                            delta.y
                        } else {
                            delta.x
                        }
                    } else {
                        delta.x
                    };
                    let mut offset = scroll.offset();
                    let next_x =
                        (offset.x + horizontal_delta).clamp(-scroll.max_offset().width, px(0.0));
                    if next_x != offset.x {
                        offset.x = next_x;
                        scroll.set_offset(offset);
                        cx.notify(view);
                    }
                    cx.stop_propagation();
                });
            },
        )
        .absolute()
        .size_full();

        let hairline = || divider(Axis::Horizontal, c.line_subtle);
        div()
            .id("settings-color-themes")
            .flex()
            .flex_col()
            .w_full()
            .gap(c.space(12.0))
            .py(c.control_space(16.0))
            .child(light)
            .child(hairline())
            .child(dark)
            .child(hairline())
            .child(
                settings_row("themes-custom", c, "Custom themes")
                    .description(
                        "Create themes with New or Duplicate, or drop theme files into the themes folder. Each file needs both a light and a dark variant.",
                    )
                    .control(open_folder),
            )
            .children(self.error.clone().map(|error| {
                settings_row("themes-error", c, "Theme error").description(error)
            }))
            .children(rejected.into_iter().enumerate().flat_map(|(index, (name, reason))| {
                [
                    hairline().into_any_element(),
                    settings_row(SharedString::from(format!("themes-rejected-{index}")), c, name)
                        .description(SharedString::from(format!("Ignored: {reason}")))
                        .into_any_element(),
                ]
            }))
            .children(menu)
            .children(rename)
            .children(confirm)
            .when(
                self.menu.is_none()
                    && self.rename.is_none()
                    && self.uninstall_confirmation.is_none(),
                |root| root.child(scroll_capture),
            )
    }
}

/// Reveal `dir` in the platform file manager, creating it first so the first
/// drop of a theme file has somewhere to go.
fn reveal_dir(dir: &std::path::Path, app: &mut App) {
    if let Err(error) = std::fs::create_dir_all(dir) {
        tracing::warn!("could not create themes folder {dir:?}: {error}");
        return;
    }
    app.reveal_path(dir);
}

/// The icon-theme picker: a select over the registered icon themes plus a
/// small strip of sample file and folder glyphs from the active theme.
pub struct IconThemeSettings {
    theme: Entity<ThemeStore>,
    open: Option<Point<Pixels>>,
    trigger_bounds: Option<Bounds<Pixels>>,
    options: ListState,
}

impl IconThemeSettings {
    pub fn new(theme: Entity<ThemeStore>, cx: &mut Context<Self>) -> Self {
        cx.observe(&theme, |_, _, cx| cx.notify()).detach();
        Self {
            theme,
            open: None,
            trigger_bounds: None,
            options: ListState::new(0, ListAlignment::Top, px(320.0)),
        }
    }

    /// Persist and apply the chosen icon theme.
    fn choose(&mut self, id: &str, cx: &mut Context<Self>) {
        if cx.has_global::<SettingsStore>() {
            let persisted = id.to_owned();
            let _ = cx
                .global_mut::<SettingsStore>()
                .update_user_settings(move |content| {
                    content.appearance.icon_theme = Some(persisted)
                });
        }
        let id = id.to_owned();
        self.theme.update(cx, |theme, cx| {
            let _ = theme.set_active_icon_theme(id, cx);
        });
        self.open = None;
        cx.notify();
    }
}

impl Render for IconThemeSettings {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = Palette::from_theme(self.theme.read(cx));
        let (themes, active_id): (Vec<IconThemeMeta>, String) = {
            let store = self.theme.read(cx);
            (
                store.list_icon_themes(),
                store.active_icon_theme_id().to_owned(),
            )
        };
        let label = themes
            .iter()
            .find(|meta| meta.id == active_id)
            .map(|meta| meta.name.clone())
            .unwrap_or_else(|| active_id.clone());

        let weak = cx.weak_entity();
        let trigger = select_trigger("icon-theme-select", c, label, self.open.is_some())
            .relative()
            .child(
                canvas(
                    move |bounds, _window, app| {
                        let _ = weak.update(app, |this, cx| {
                            if this.trigger_bounds != Some(bounds) {
                                this.trigger_bounds = Some(bounds);
                                cx.notify();
                            }
                        });
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .on_click(cx.listener(|this, event: &ClickEvent, _window, cx| {
                this.open = match this.open {
                    Some(_) => None,
                    None => Some(
                        this.trigger_bounds
                            .map(|bounds| bounds.bottom_left())
                            .unwrap_or_else(|| event.position()),
                    ),
                };
                cx.notify();
            }));

        let preview = {
            let store = self.theme.read(cx);
            let icons = store.icon_theme();
            let color = icons.color_icons;
            let glyph = |path: SharedString| {
                if color {
                    svg_artwork(path)
                        .size(px(16.0))
                        .flex_none()
                        .into_any_element()
                } else {
                    svg_path(path, c.fg).into_any_element()
                }
            };
            let mut strip = div().flex().items_center().gap(c.space(10.0));
            strip = strip.child(glyph(folder_icon_path(icons, "src", false)));
            for name in ["main.rs", "index.ts", "README.md", "Cargo.toml", "app.py"] {
                strip = strip.child(glyph(file_icon_path(icons, name)));
            }
            strip
        };

        let popover = self.open.map(|at| {
            let options: Vec<SelectOption> = themes
                .iter()
                .map(|meta| {
                    (
                        SharedString::from(meta.id.clone()),
                        SharedString::from(meta.name.clone()),
                    )
                })
                .collect();
            if self.options.item_count() != options.len() {
                self.options.reset(options.len());
            }
            let weak = cx.weak_entity();
            let dismiss_weak = weak.clone();
            select_popover(
                SelectPopoverAnchor::new("icon-theme-menu", at, self.options.clone()),
                c,
                &options,
                &active_id,
                move |_window, app| {
                    let _ = dismiss_weak.update(app, |this, cx| {
                        this.open = None;
                        cx.notify();
                    });
                },
                move |id, _window, app| {
                    let id = id.clone();
                    let _ = weak.update(app, |this, cx| this.choose(&id, cx));
                },
            )
        });

        div()
            .id("settings-icon-themes")
            .w_full()
            .child(
                settings_row("icon-theme", c, "Icon theme")
                    .description("The icon set used for files and folders.")
                    .control(
                        div()
                            .flex()
                            .items_center()
                            .gap(c.space(16.0))
                            .child(preview)
                            .child(trigger),
                    ),
            )
            .when_some(popover, |root, popover| root.child(popover))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variant_override_reads_the_requested_mode() {
        let overrides = serde_json::json!({ "light": "Day", "dark": "Night" });
        assert_eq!(
            variant_override(&overrides, "light").as_deref(),
            Some("Day")
        );
        assert_eq!(
            variant_override(&overrides, "dark").as_deref(),
            Some("Night")
        );
        assert_eq!(variant_override(&serde_json::Value::Null, "dark"), None);
    }
}
