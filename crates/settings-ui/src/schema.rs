// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Field registry: one declarative entry per generated field, so
//! the entries cannot drift from the typed settings tree.
//!
//! The `SettingField<T>` and `SettingFieldRenderer` registry is scoped to what
//! Labonair needs (`docs/settings.md` §4 Controls): every entry below is
//! a single declarative line naming a real `SettingsContent` value field, a widget
//! kind (`FieldControl`), and copy. `get`/`set` are generated once by the
//! `field!` macro from the field's own Rust type via `serde_json`
//! (`Serialize`/`DeserializeOwned`, already derived on every `SettingsContent`
//! leaf type) — nothing here hand-parses a value, so a field can never drift
//! from its struct definition, unlike a string-keyed table. Adding a new `bool`
//! setting is exactly one `field!` line; no
//! bespoke widget code is written for a type this module already covers
//! (`docs/settings.md` §4 Controls).
//!
//! `AnyField::get`/`set` are plain `fn` pointers (no captures), matching the
//! project's warning to keep pick/write as `fn` pointers rather than
//! closures — every `field!` invocation expands to a non-capturing closure
//! literal, which Rust coerces to a `fn` pointer automatically.

use labonair_settings_content::SettingsContent;
use labonair_ui_kit::{
    ColorSchemeChoice, InterfaceStyleChoice, NotificationDeliveryChoice, PaneLayoutStyle,
    PreviewKind, ServerLifetimeChoice, TabsLocationChoice,
};
use serde_json::Value;

/// Extra copy/behaviour a rendered field carries beyond title+description
/// (`docs/settings.md` §2 Field rules: "title, description, and where
/// applicable unit, range, placeholder, requires_restart").
#[derive(Clone, Copy)]
pub(crate) struct SettingsFieldMetadata {
    pub title: &'static str,
    pub description: &'static str,
    pub unit: Option<&'static str>,
    pub hint: Option<&'static str>,
    pub control_layout: FieldControlLayout,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FieldControlLayout {
    Automatic,
    Trailing,
}

/// The renderer-registry key: which Rust-type-shaped widget a field gets
/// (`docs/settings.md` §4 Controls). `Select`'s pairs are
/// `(serialized token, human label)` — labels are never the raw Rust variant
/// name (the project's warning).
#[derive(Clone, Copy)]
pub(crate) enum FieldControl {
    Switch,
    Int {
        min: i64,
        max: i64,
        step: i64,
    },
    /// `step`/`min`/`max` are expressed in hundredths so the descriptor stays
    /// a plain `i64` (mirrors the old `FieldKind::Float`).
    Float {
        min_centi: i64,
        max_centi: i64,
        step_centi: i64,
    },
    Select(&'static [(&'static str, &'static str)]),
    FontFamily,
    Text,
    /// An ordered subset of a fixed option set. The value is a JSON array of
    /// option tokens in display order; the renderer offers a checkbox and
    /// reorder buttons per option.
    OrderedChoices(&'static OrderedChoices),
    /// A short closed choice shown as a segmented control (`(token, label)`
    /// pairs, like [`Self::Select`]).
    Segmented(&'static [(&'static str, &'static str)]),
    /// An equally spaced bounded slider; integer fields round to whole numbers.
    Slider {
        min: f64,
        max: f64,
        intervals: usize,
        int: bool,
        ticks: bool,
    },
    /// A closed choice shown as radio-style preview tiles (Apple-style).
    Tiles(&'static [TileOption]),
    /// A closed spatial choice: rows of sub-buttons in one position tile.
    /// `None` leaves a cell empty.
    Positions(&'static [&'static [Option<PositionOption>]]),
    /// A colour that can also follow the theme.
    ThemeColor,
    /// An ordered list of font family names (a JSON array of strings). Entries
    /// can be moved and removed, a family is added from the system font list,
    /// and names that are not installed are marked.
    FontFamilyList,
}

/// The option set of a [`FieldControl::OrderedChoices`] field.
pub(crate) struct OrderedChoices {
    /// `(token, label)` pairs.
    pub options: &'static [(&'static str, &'static str)],
    /// Tokens shown when the stored value is absent or unreadable.
    pub default: &'static [&'static str],
    /// Hint rendered under the list.
    pub note: &'static str,
}

impl OrderedChoices {
    pub(crate) fn label_of(&self, token: &str) -> &'static str {
        self.options
            .iter()
            .find(|(t, _)| *t == token)
            .map_or("", |(_, label)| label)
    }
}

/// One preview tile of a [`FieldControl::Tiles`] field. `token` is the stored
/// value (for the interface-style bool: `"classic"` = `false`,
/// `"glassy"` = `true`, see [`tile_token`]).
#[derive(Clone, Copy)]
pub(crate) struct TileOption {
    pub token: &'static str,
    pub label: &'static str,
    pub preview: PreviewKind,
}

/// One sub-button of a [`FieldControl::Positions`] field. `description`
/// replaces the row description while this position is selected.
#[derive(Clone, Copy)]
pub(crate) struct PositionOption {
    pub token: &'static str,
    pub label: &'static str,
    pub description: &'static str,
}

/// The tile token a stored value selects. Strings select their own token; the
/// `translucentSurfaces` bool selects `glassy` (true) or `classic` (false).
pub(crate) fn tile_token(value: &Value) -> Option<&str> {
    match value {
        Value::String(token) => Some(token.as_str()),
        Value::Bool(true) => Some("glassy"),
        Value::Bool(false) => Some("classic"),
        _ => None,
    }
}

/// The inverse of [`tile_token`] for a field whose stored type is a bool
/// (interface style) or a string (everything else), decided by `current`.
pub(crate) fn tile_value(current: Option<&Value>, token: &str) -> Value {
    if matches!(current, Some(Value::Bool(_))) || matches!(token, "classic" | "glassy") {
        Value::Bool(token == "glassy")
    } else {
        Value::String(token.to_owned())
    }
}

const COLOR_SCHEME_TILES: &[TileOption] = &[
    TileOption {
        token: "system",
        label: "Auto",
        preview: PreviewKind::ColorScheme(ColorSchemeChoice::Auto),
    },
    TileOption {
        token: "light",
        label: "Light",
        preview: PreviewKind::ColorScheme(ColorSchemeChoice::Light),
    },
    TileOption {
        token: "dark",
        label: "Dark",
        preview: PreviewKind::ColorScheme(ColorSchemeChoice::Dark),
    },
];

const SERVER_LIFETIME_TILES: &[TileOption] = &[
    TileOption {
        token: "tiedToApp",
        label: "Stop with the app",
        preview: PreviewKind::ServerLifetime(ServerLifetimeChoice::TiedToApp),
    },
    TileOption {
        token: "detached",
        label: "Keep running in the background",
        preview: PreviewKind::ServerLifetime(ServerLifetimeChoice::Detached),
    },
];

const INTERFACE_STYLE_TILES: &[TileOption] = &[
    TileOption {
        token: "classic",
        label: "Classic",
        preview: PreviewKind::InterfaceStyle(InterfaceStyleChoice::Classic),
    },
    TileOption {
        token: "glassy",
        label: "Glassy",
        preview: PreviewKind::InterfaceStyle(InterfaceStyleChoice::Glassy),
    },
];

const PANE_LAYOUT_TILES: &[TileOption] = &[
    TileOption {
        token: "comfortable",
        label: "Cards",
        preview: PreviewKind::PaneLayout(PaneLayoutStyle::Comfortable),
    },
    TileOption {
        token: "compact",
        label: "Flush",
        preview: PreviewKind::PaneLayout(PaneLayoutStyle::Compact),
    },
];

const TAB_LOCATION_TILES: &[TileOption] = &[
    TileOption {
        token: "titlebar",
        label: "Tab bar",
        preview: PreviewKind::TabsLocation(TabsLocationChoice::Titlebar),
    },
    TileOption {
        token: "sidebar",
        label: "Sidebar",
        preview: PreviewKind::TabsLocation(TabsLocationChoice::Sidebar),
    },
];

const fn position(
    token: &'static str,
    label: &'static str,
    description: &'static str,
) -> Option<PositionOption> {
    Some(PositionOption {
        token,
        label,
        description,
    })
}

const TOAST_POSITIONS: &[&[Option<PositionOption>]] = &[
    &[
        position("topLeft", "Top left", "Displayed top left"),
        position("topCenter", "Top center", "Displayed top center"),
        position("topRight", "Top right", "Displayed top right"),
    ],
    &[
        position("bottomLeft", "Bottom left", "Displayed bottom left"),
        position("bottomCenter", "Bottom center", "Displayed bottom center"),
        position("bottomRight", "Bottom right", "Displayed bottom right"),
    ],
];

const NOTIFICATION_DELIVERY_TILES: &[TileOption] = &[
    TileOption {
        token: "inApp",
        label: "In-App",
        preview: PreviewKind::NotificationDelivery(NotificationDeliveryChoice::InApp),
    },
    TileOption {
        token: "system",
        label: "System",
        preview: PreviewKind::NotificationDelivery(NotificationDeliveryChoice::System),
    },
];

/// One generated settings row: a stable deep-link path into the merged
/// `SettingsContent` tree, the widget it renders as, and its copy. `get`/
/// `set` are produced by the `field!` macro below from the field's own type —
/// see the module doc comment. Every member is individually `Copy` (a
/// `&'static str`, two `Copy` descriptor types, and two non-capturing `fn`
/// pointers), so the whole struct is too — cheap to copy out of the
/// `Vec<AnyField>` wherever a render closure needs to outlive the borrow.
#[derive(Clone, Copy)]
pub(crate) struct AnyField {
    /// Dot-separated path matching `SettingsStore::source_of`'s convention,
    /// e.g. `"terminal.terminalFontSize"` (rule 7: stable deep-link slugs).
    pub json_path: &'static str,
    pub control: FieldControl,
    pub meta: SettingsFieldMetadata,
    pub get: fn(&SettingsContent) -> Option<Value>,
    /// Returns `false` (rejecting the write) if `v` doesn't deserialize into
    /// the field's real type.
    pub set: fn(&mut SettingsContent, Value) -> bool,
    /// Removes the field from a sparse layer. This is distinct from writing
    /// the default value: the layered store must be able to fall through to a
    /// lower-precedence layer after Reset.
    pub clear: fn(&mut SettingsContent),
}

impl AnyField {
    /// The area this field belongs to — the first `json_path` segment,
    /// matching a `labonair_settings_content::areas::AreaMeta::target_module`.
    pub(crate) fn area(&self) -> &'static str {
        self.json_path.split('.').next().unwrap_or("")
    }
}

macro_rules! meta {
    ($title:expr, $desc:expr) => {
        SettingsFieldMetadata {
            title: $title,
            description: $desc,
            unit: None,
            hint: None,
            control_layout: FieldControlLayout::Automatic,
        }
    };
}

/// Add the small amount of context that makes numeric and delayed settings
/// readable without turning the registry into a second schema.
macro_rules! field_with_details {
    ($area:ident.$field:ident, $json:literal, $control:expr, $title:expr, $desc:expr, $unit:expr, $hint:expr $(, $layout:expr)?) => {{
        let mut field = field!($area.$field, $json, $control, $title, $desc);
        field.meta.unit = Some($unit);
        field.meta.hint = Some($hint);
        $(field.meta.control_layout = $layout;)?
        field
    }};
}

/// Generate one [`AnyField`]. `get`/`set` round-trip through `serde_json`
/// using the field's own `Serialize`/`Deserialize` impl (already derived on
/// every `SettingsContent` leaf type) — the widget/copy is the only thing a
/// new entry has to state; the marshalling can never drift from the struct.
macro_rules! field {
    ($area:ident.$field:ident, $json:literal, $control:expr, $title:expr, $desc:expr) => {
        AnyField {
            json_path: concat!(stringify!($area), ".", $json),
            control: $control,
            meta: meta!($title, $desc),
            get: |c| {
                c.$area
                    .$field
                    .clone()
                    .and_then(|v| serde_json::to_value(v).ok())
            },
            set: |c, v| match serde_json::from_value(v) {
                Ok(parsed) => {
                    c.$area.$field = Some(parsed);
                    true
                }
                Err(_) => false,
            },
            clear: |c| {
                c.$area.$field = None;
            },
        }
    };
}

macro_rules! agent_integration_field {
    ($field:ident, $key:literal, $control:expr, $title:expr, $desc:expr) => {
        AnyField {
            json_path: concat!("workspace.agentIntegrations.", $key),
            control: $control,
            meta: meta!($title, $desc),
            get: |c| {
                c.workspace
                    .agent_integrations
                    .as_ref()
                    .and_then(|settings| settings.$field)
                    .and_then(|value| serde_json::to_value(value).ok())
            },
            set: |c, v| match serde_json::from_value(v) {
                Ok(value) => {
                    c.workspace
                        .agent_integrations
                        .get_or_insert_with(Default::default)
                        .$field = Some(value);
                    true
                }
                Err(_) => false,
            },
            clear: |c| {
                let clear_parent =
                    c.workspace
                        .agent_integrations
                        .as_mut()
                        .is_some_and(|settings| {
                            settings.$field = None;
                            *settings == Default::default()
                        });
                if clear_parent {
                    c.workspace.agent_integrations = None;
                }
            },
        }
    };
}

macro_rules! workspace_notification_field {
    ($field:ident, $key:literal, $control:expr, $title:expr, $desc:expr) => {
        AnyField {
            json_path: concat!("workspace.notifications.", $key),
            control: $control,
            meta: meta!($title, $desc),
            get: |c| {
                c.workspace
                    .notifications
                    .as_ref()
                    .and_then(|settings| settings.$field)
                    .and_then(|value| serde_json::to_value(value).ok())
            },
            set: |c, v| match serde_json::from_value(v) {
                Ok(value) => {
                    c.workspace
                        .notifications
                        .get_or_insert_with(Default::default)
                        .$field = Some(value);
                    true
                }
                Err(_) => false,
            },
            clear: |c| {
                let clear_parent = c.workspace.notifications.as_mut().is_some_and(|settings| {
                    settings.$field = None;
                    *settings == Default::default()
                });
                if clear_parent {
                    c.workspace.notifications = None;
                }
            },
        }
    };
}

macro_rules! agent_activity_field {
    ($status:ident, $status_key:literal, $field:ident, $field_key:literal, $title:expr, $desc:expr) => {
        AnyField {
            json_path: concat!(
                "workspace.notifications.agentActivity.",
                $status_key,
                ".",
                $field_key
            ),
            control: FieldControl::Switch,
            meta: meta!($title, $desc),
            get: |c| {
                c.workspace
                    .notifications
                    .as_ref()
                    .and_then(|settings| settings.agent_activity.as_ref())
                    .and_then(|activity| activity.$status.as_ref())
                    .and_then(|status| status.$field)
                    .map(Value::Bool)
            },
            set: |c, v| match v.as_bool() {
                Some(on) => {
                    c.workspace
                        .notifications
                        .get_or_insert_with(Default::default)
                        .agent_activity
                        .get_or_insert_with(Default::default)
                        .$status
                        .get_or_insert_with(Default::default)
                        .$field = Some(on);
                    true
                }
                None => false,
            },
            clear: |c| {
                let clear_parent = c.workspace.notifications.as_mut().is_some_and(|settings| {
                    if let Some(activity) = &mut settings.agent_activity {
                        if let Some(status) = &mut activity.$status {
                            status.$field = None;
                            if *status == Default::default() {
                                activity.$status = None;
                            }
                        }
                        if *activity == Default::default() {
                            settings.agent_activity = None;
                        }
                    }
                    *settings == Default::default()
                });
                if clear_parent {
                    c.workspace.notifications = None;
                }
            },
        }
    };
}

/// The five typography settings of one role (ADR 0010). Every role gets the
/// same fields, in the same order, with the same controls; only the area, the
/// copy and the numeric bounds differ. Keep new typography settings here so no
/// role can gain one the others lack.
macro_rules! typography_fields {
    (
        $area:ident,
        family: ($family:ident, $family_key:literal),
        size: ($size:ident, $size_key:literal, $size_min:expr, $size_max:expr),
        weight: ($weight:ident, $weight_key:literal),
        line_height: ($line:ident, $line_key:literal, $line_min_centi:expr),
        ligatures: ($lig:ident, $lig_key:literal),
        what: $what:literal $(,)?
    ) => {
        [
            field!(
                $area.$family,
                $family_key,
                FieldControl::FontFamily,
                "Font family",
                concat!(
                    "Typeface for ",
                    $what,
                    ". A family name or a CSS-style list; ",
                    "the first installed family is used."
                )
            ),
            field_with_details!(
                $area.$size,
                $size_key,
                FieldControl::Int {
                    min: $size_min,
                    max: $size_max,
                    step: 1
                },
                "Font size",
                concat!("Size of ", $what, "."),
                "pt",
                "Applies live."
            ),
            field_with_details!(
                $area.$weight,
                $weight_key,
                FieldControl::Int {
                    min: 100,
                    max: 900,
                    step: 50
                },
                "Font weight",
                concat!("Weight of ", $what, ", from thin (100) to black (900)."),
                "",
                "Families without that exact weight use the nearest one they have."
            ),
            field!(
                $area.$line,
                $line_key,
                FieldControl::Float {
                    min_centi: $line_min_centi,
                    max_centi: 250,
                    step_centi: 5
                },
                "Line height",
                concat!(
                    "Vertical line spacing of ",
                    $what,
                    " as a multiple of the font size."
                )
            ),
            field!(
                $area.$lig,
                $lig_key,
                FieldControl::Switch,
                "Ligatures",
                concat!(
                    "Contextual alternates and programming ligatures in ",
                    $what,
                    "."
                )
            ),
        ]
    };
}

mod appearance_core_fields;
mod appearance_fields;
mod connections_fields;
mod editor_fields;
mod file_manager_fields;
mod general_fields;
mod terminal_fields;
mod workspace_fields;

/// Every `SettingsContent` value that is currently exposed as a Settings UI
/// row. Data owned by another capability (for example
/// saved hosts) deliberately has no row here.
/// Order is declaration order within each Settings area; page layout
/// (`pages.rs`) decides on-screen placement, not this list.
pub(crate) fn all_fields() -> Vec<AnyField> {
    use FieldControl::FontFamilyList;
    let mut fields = general_fields::fields();
    fields.extend(appearance_core_fields::fields());
    fields.extend(terminal_fields::fields());
    fields.extend(editor_fields::fields());
    fields.extend(file_manager_fields::fields());
    fields.extend(workspace_fields::fields());
    fields.extend(connections_fields::fields());
    fields.extend(appearance_fields::fields());
    fields.extend(typography_fields!(
        appearance,
        family: (app_font_family, "appFontFamily"),
        size: (app_font_size, "appFontSize", 9, 24),
        weight: (app_font_weight, "appFontWeight"),
        line_height: (app_line_height, "appLineHeight", 100),
        ligatures: (app_font_ligatures, "appFontLigatures"),
        what: "interface text",
    ));
    fields.extend(typography_fields!(
        editor,
        family: (editor_font_family, "editorFontFamily"),
        size: (editor_font_size, "editorFontSize", 8, 32),
        weight: (editor_font_weight, "editorFontWeight"),
        line_height: (editor_line_height, "editorLineHeight", 100),
        ligatures: (editor_font_ligatures, "editorFontLigatures"),
        what: "editor text",
    ));
    fields.extend(typography_fields!(
        terminal,
        family: (terminal_font_family, "terminalFontFamily"),
        size: (terminal_font_size, "terminalFontSize", 8, 32),
        weight: (terminal_font_weight, "terminalFontWeight"),
        line_height: (terminal_line_height, "terminalLineHeight", 80),
        ligatures: (terminal_font_ligatures, "terminalFontLigatures"),
        what: "terminal text",
    ));
    fields.push(field!(
        terminal.terminal_font_fallbacks,
        "terminalFontFallbacks",
        FontFamilyList,
        "Fallback fonts",
        "Families tried, in order, for glyphs the terminal font lacks; they come before the built-in fallbacks. Families that are not installed are marked."
    ));
    // The background session host is unix-only.
    #[cfg(not(unix))]
    let fields: Vec<AnyField> = fields
        .into_iter()
        .filter(|f| {
            !matches!(
                f.json_path,
                "general.serverLifetime" | "terminal.detachedScrollbackLines"
            )
        })
        .collect();
    fields
}

#[cfg(test)]
#[path = "schema/registry_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "schema/field_registry_tests.rs"]
mod field_registry_tests;
