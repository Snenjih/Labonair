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
    /// The SFTP browser's ordered visible-column list. The value is a JSON
    /// array of column tokens (`["size","modified","permissions"]`); the
    /// renderer offers a checkbox + reorder control over the fixed set of
    /// columns.
    SftpColumns,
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

mod appearance_fields;

/// Every `SettingsContent` value that is currently exposed as a Settings UI
/// row. Data owned by another capability (for example
/// saved hosts) deliberately has no row here.
/// Order is declaration order within each Settings area; page layout
/// (`pages.rs`) decides on-screen placement, not this list.
pub(crate) fn all_fields() -> Vec<AnyField> {
    use FieldControl::{
        Float, FontFamilyList, Int, Positions, Segmented, Select, SftpColumns, Slider, Switch,
        Text, ThemeColor, Tiles,
    };
    let mut fields = vec![
        // ── general ─────────────────────────────────────────────────────
        field!(
            general.theme,
            "theme",
            Tiles(COLOR_SCHEME_TILES),
            "Color scheme",
            "Auto follows the system appearance; Light and Dark pin it."
        ),
        field!(
            general.restore_window_state,
            "restoreWindowState",
            Switch,
            "Restore window",
            "Restore window size & position on launch."
        ),
        field!(
            general.default_startup_tab,
            "defaultStartupTab",
            Segmented(&[("terminal", "Terminal"), ("empty", "Empty")]),
            "Startup tab",
            "What opens on launch when there is no session to restore."
        ),
        field!(
            general.check_for_updates,
            "checkForUpdates",
            Switch,
            "Check for updates",
            "Check for new versions automatically."
        ),
        field!(
            general.session_restore,
            "sessionRestore",
            Switch,
            "Session restore",
            "Bring back tabs, SSH connections, SFTP paths and editor files on the next launch, and recreate terminal sessions (with scrollback) and resume agents such as claude or codex after the session server restarts."
        ),
        field!(
            general.control_socket,
            "controlSocket",
            Select(&[("off", "Off"), ("on", "On")]),
            "Local control socket",
            "Allow same-user local CLI and automation clients to control this app."
        ),
        field_with_details!(
            general.server_lifetime,
            "serverLifetime",
            Tiles(SERVER_LIFETIME_TILES),
            "Server lifetime",
            "Whether the Labonair server stops when the last app window closes. Sessions always live in the server either way.",
            "",
            "Applies the next time the app starts.",
            FieldControlLayout::Trailing
        ),
        // ── appearance ──────────────────────────────────────────────────
        // Active app-theme selection and variant overrides remain persisted
        // values for the Themes owner, but are intentionally not Settings UI
        // fields. The Themes palette is their only management surface.
        field!(
            appearance.animations,
            "animations",
            Select(&[
                ("system", "System"),
                ("full", "Full"),
                ("reduced", "Reduced (fades only)"),
                ("off", "Off"),
            ]),
            "Animations",
            "How much the interface animates. System is intended to follow the operating system's Reduce motion setting but currently behaves like Full."
        ),
        field!(
            appearance.pane_layout,
            "paneLayout",
            Tiles(PANE_LAYOUT_TILES),
            "Pane style",
            "Cards shows panes as floating rounded blocks with a gap; Flush fills the area edge to edge."
        ),
        field!(
            appearance.pane_highlight,
            "paneHighlight",
            Switch,
            "Highlight active pane",
            "Outline the active pane so it stands out from the others."
        ),
        field!(
            appearance.pane_highlight_single,
            "paneHighlightSingle",
            Switch,
            "Highlight single panes",
            "Also outline a pane that is the only one in its tab."
        ),
        field!(
            appearance.pane_highlight_color,
            "paneHighlightColor",
            ThemeColor,
            "Highlight color",
            "Outline color of the active pane."
        ),
        field_with_details!(
            appearance.pane_highlight_opacity,
            "paneHighlightOpacity",
            Slider { min: 0.0, max: 100.0, intervals: 100, int: true, ticks: false },
            "Highlight opacity",
            "How opaque the active pane outline is.",
            "%",
            "0% is invisible, 100% is fully opaque."
        ),
        field!(
            appearance.font_smoothing,
            "fontSmoothing",
            Select(&[
                ("system", "System default"),
                ("none", "None"),
                ("light", "Light"),
                ("medium", "Medium"),
                ("strong", "Strong"),
            ]),
            "Font smoothing",
            "Glyph weight for all text: UI, editor and terminal. System default leaves rendering untouched; Light/None thin strokes, Medium/Strong thicken them. Applies live, no restart."
        ),
        field!(
            appearance.ui_density,
            "uiDensity",
            Segmented(&[
                ("compact", "Compact"),
                ("default", "Default"),
                ("comfortable", "Comfortable"),
            ]),
            "UI density",
            "Spacing and control sizes across the whole interface."
        ),
        field!(
            appearance.corner_radius_scale,
            "cornerRadiusScale",
            Slider { min: 0.5, max: 2.0, intervals: 30, int: false, ticks: false },
            "Corner radius scale",
            "Multiplier applied to the active theme's rounded corners (1.0 = unchanged)."
        ),
        field!(
            appearance.translucent_surfaces,
            "translucentSurfaces",
            Tiles(INTERFACE_STYLE_TILES),
            "Interface style",
            "Classic keeps surfaces opaque; Glassy lets window chrome and panels show the blurred desktop behind them."
        ),
        field_with_details!(
            appearance.glass_transparency,
            "glassTransparency",
            Slider { min: 0.0, max: 100.0, intervals: 100, int: true, ticks: false },
            "Glass transparency",
            "How see-through Glassy surfaces are.",
            "%",
            "0% is opaque, 100% is the most transparent."
        ),
        field_with_details!(
            appearance.glass_blur,
            "glassBlur",
            Slider { min: 0.0, max: 100.0, intervals: 100, int: true, ticks: false },
            "Glass blur",
            "How strongly the desktop behind Glassy surfaces is blurred.",
            "%",
            "0% is a sharp see-through window, 100% is the strongest blur."
        ),
        field!(
            appearance.tabs_location,
            "tabsLocation",
            Tiles(TAB_LOCATION_TILES),
            "Tab bar location",
            "Choose a horizontal tab bar or the vertical Tabs sidebar."
        ),
        field!(
            appearance.tab_fill_space,
            "tabFillSpace",
            Switch,
            "Fill available space",
            "Tabs share the whole tab strip equally. Off sizes each tab to its title, up to a maximum."
        ),
        field!(
            appearance.tab_shape,
            "tabShape",
            Segmented(&[("round", "Round"), ("soft", "Soft")]),
            "Tab shape",
            "Round tabs are fully rounded pills; Soft uses a smaller corner radius."
        ),
        field!(
            appearance.dim_inactive_panes,
            "dimInactivePanes",
            Switch,
            "Dim inactive panes",
            "Darken panes that are not active so the active one stands out."
        ),
        field!(
            appearance.zen_mode_show_statusbar,
            "zenModeShowStatusbar",
            Switch,
            "Show status bar",
            "Show the bottom status bar. Zen Mode toggles it."
        ),
        // ── terminal ────────────────────────────────────────────────────
        field!(
            terminal.terminal_shell,
            "terminalShell",
            Text,
            "Shell",
            "Program to launch (empty = system default)."
        ),
        field_with_details!(
            terminal.terminal_scrollback,
            "terminalScrollback",
            Int { min: 1000, max: 200_000, step: 1000 },
            "Scrollback lines",
            "Lines of history kept per terminal.",
            "lines",
            "Higher values use more memory."
        ),
        field_with_details!(
            terminal.scrollback_max_size_mb,
            "scrollbackMaxSizeMb",
            Int { min: 1, max: 100, step: 1 },
            "Persisted scrollback size cap",
            "Per-file ceiling for a saved scrollback.",
            "MB",
            "Only applies to persisted scrollback files."
        ),
        field_with_details!(
            terminal.scrollback_retention_days,
            "scrollbackRetentionDays",
            Int { min: 0, max: 365, step: 1 },
            "Persisted scrollback retention",
            "Days a saved scrollback file is kept before cleanup removes it (0 = keep with the session).",
            "days",
            "Cleanup runs when the application starts."
        ),
        field!(
            terminal.terminal_cursor_style,
            "terminalCursorStyle",
            Select(&[
                ("block", "Block"),
                ("underline", "Underline"),
                ("bar", "Bar")
            ]),
            "Cursor style",
            "Shape of the terminal cursor."
        ),
        field!(
            terminal.terminal_cursor_force_style,
            "terminalCursorForceStyle",
            Switch,
            "Force cursor style",
            "Ignore programs that change the cursor shape or blinking, so the cursor style and blink above always apply."
        ),
        field!(
            terminal.terminal_cursor_blink,
            "terminalCursorBlink",
            Switch,
            "Cursor blink",
            "Blink the terminal cursor while the terminal is focused."
        ),
        field_with_details!(
            terminal.terminal_cursor_blink_interval,
            "terminalCursorBlinkInterval",
            Int { min: 100, max: 5000, step: 100 },
            "Cursor blink interval",
            "Time between cursor blink phases.",
            "ms",
            "Only applies while the terminal is focused."
        ),
        field!(
            terminal.terminal_copy_on_select,
            "terminalCopyOnSelect",
            Switch,
            "Copy on select",
            "Copy selected text to the clipboard automatically."
        ),
        field!(
            terminal.terminal_right_click_pastes,
            "terminalRightClickPastes",
            Switch,
            "Right-click pastes",
            "Paste the clipboard on right-click instead of a context menu."
        ),
        field!(
            terminal.terminal_option_as_meta,
            "terminalOptionAsMeta",
            Switch,
            "Option as Meta",
            "macOS: Option+key sends Escape + the key (Option+B = Esc b) instead of the composed character."
        ),
        field!(
            terminal.terminal_word_separator,
            "terminalWordSeparator",
            Text,
            "Word separators",
            "Characters that end a double-click word selection."
        ),
        field!(
            terminal.terminal_scroll_sensitivity,
            "terminalScrollSensitivity",
            Int { min: 1, max: 10, step: 1 },
            "Scroll sensitivity",
            "Multiplier applied to every mouse-wheel scroll step."
        ),
        field!(
            terminal.terminal_fast_scroll_modifier,
            "terminalFastScrollModifier",
            Select(&[
                ("none", "None"),
                ("alt", "Alt"),
                ("ctrl", "Ctrl"),
                ("shift", "Shift")
            ]),
            "Fast-scroll modifier",
            "Held while scrolling, multiplies the scroll step by five."
        ),
        field!(
            terminal.terminal_bell,
            "terminalBell",
            Switch,
            "Audible bell",
            "Play a sound on the terminal bell (macOS only)."
        ),
        field!(
            terminal.confirm_close_terminal_tab,
            "confirmCloseTerminalTab",
            Switch,
            "Confirm close with running shell",
            "Ask before closing a terminal tab whose shell is still running."
        ),
        field_with_details!(
            terminal.terminal_opacity,
            "terminalOpacity",
            Slider { min: 20.0, max: 100.0, intervals: 16, int: true, ticks: false },
            "Background opacity",
            "Terminal background opacity (100 = opaque).",
            "%",
            "Applies to terminal background surfaces."
        ),
        field_with_details!(
            terminal.terminal_minimum_contrast,
            "terminalMinimumContrast",
            Float { min_centi: 100, max_centi: 2100, step_centi: 50 },
            "Minimum contrast",
            "Lighten or darken terminal text that does not reach this contrast ratio against its background.",
            ":1",
            "1.0 is off; 4.5 is the WCAG AA level for text."
        ),
        field!(
            terminal.terminal_environment_variables,
            "terminalEnvironmentVariables",
            Text,
            "Environment variables",
            "Extra env vars for every new shell, as KEY=value,KEY2=value2."
        ),
        field!(
            terminal.terminal_shell_args,
            "terminalShellArgs",
            Text,
            "Shell arguments",
            "Extra arguments appended to the shell, space-separated."
        ),
        field_with_details!(
            terminal.detached_scrollback_lines,
            "detachedScrollbackLines",
            Int { min: 0, max: 200_000, step: 1000 },
            "Background host scrollback",
            "Rows of history the background session host keeps per session.",
            "lines",
            "Only applies to sessions running in the background host."
        ),
        // ── editor ──────────────────────────────────────────────────────
        field!(
            editor.editor_tab_size,
            "editorTabSize",
            Int { min: 2, max: 8, step: 2 },
            "Tab size",
            "Spaces per indentation level."
        ),
        field!(
            editor.editor_word_wrap,
            "editorWordWrap",
            Switch,
            "Word wrap",
            "Wrap long lines to the viewport width."
        ),
        field!(
            editor.editor_line_numbers,
            "editorLineNumbers",
            Switch,
            "Line numbers",
            "Show the line-number gutter."
        ),
        field!(
            editor.editor_relative_line_numbers,
            "editorRelativeLineNumbers",
            Switch,
            "Relative line numbers",
            "Number lines relative to the cursor."
        ),
        field!(
            editor.editor_indent_with_tabs,
            "editorIndentWithTabs",
            Switch,
            "Indent with tabs",
            "Use tab characters instead of spaces."
        ),
        field!(
            editor.editor_auto_close_brackets,
            "editorAutoCloseBrackets",
            Switch,
            "Auto-close brackets",
            "Insert and skip over matching brackets and quotes while typing."
        ),
        field!(
            editor.editor_auto_surround,
            "editorAutoSurround",
            Switch,
            "Surround selections",
            "Wrap selected text when typing an opening bracket or quote."
        ),
        field!(
            editor.editor_drag_and_drop_selection,
            "editorDragAndDropSelection",
            Switch,
            "Drag selected text",
            "Move a selected range by dragging it to another place in the editor."
        ),
        field!(
            editor.editor_multi_cursor_modifier,
            "editorMultiCursorModifier",
            Select(&[
                ("alt", "Alt"),
                ("control", "Control"),
                ("platform", "Platform key (Command / Super)")
            ]),
            "Multi-cursor modifier",
            "Hold this modifier while clicking or dragging to add cursors or select a rectangle."
        ),
        field!(
            editor.editor_mouse_wheel_zoom,
            "editorMouseWheelZoom",
            Switch,
            "Modifier + mouse wheel zoom",
            "Zoom the editor font with the platform modifier and mouse wheel."
        ),
        field_with_details!(
            editor.editor_scroll_sensitivity,
            "editorScrollSensitivity",
            Float { min_centi: 25, max_centi: 500, step_centi: 25 },
            "Scroll sensitivity",
            "Scale normal mouse-wheel scrolling in the editor.",
            "×",
            "Applies while scrolling without Alt."
        ),
        field_with_details!(
            editor.editor_fast_scroll_sensitivity,
            "editorFastScrollSensitivity",
            Float { min_centi: 100, max_centi: 2000, step_centi: 100 },
            "Fast scroll sensitivity",
            "Scale editor scrolling while holding Alt.",
            "×",
            "Applies while scrolling with Alt held."
        ),
        field_with_details!(
            editor.editor_vertical_scroll_margin,
            "editorVerticalScrollMargin",
            Int { min: 0, max: 20, step: 1 },
            "Vertical scroll margin",
            "Keep this many rows around the cursor when it scrolls into view.",
            "lines",
            "The margin shrinks automatically for short editor viewports."
        ),
        field!(
            editor.editor_indentation_guides,
            "editorIndentationGuides",
            Switch,
            "Indentation guides",
            "Show vertical guides for indentation levels."
        ),
        field!(
            editor.editor_whitespace,
            "editorWhitespace",
            Select(&[
                ("none", "None"),
                ("selection", "Selection"),
                ("boundary", "Boundary"),
                ("all", "All")
            ]),
            "Whitespace",
            "Show spaces, tabs, and line endings in the editor."
        ),
        field!(
            editor.editor_whitespace_space,
            "editorWhitespaceSpace",
            Text,
            "Space marker",
            "Single character used to display spaces when whitespace is visible."
        ),
        field!(
            editor.editor_whitespace_tab,
            "editorWhitespaceTab",
            Text,
            "Tab marker",
            "Single character used to display tabs when whitespace is visible."
        ),
        field!(
            editor.editor_minimap,
            "editorMinimap",
            Select(&[
                ("never", "Never"),
                ("auto", "When the document overflows"),
                ("always", "Always")
            ]),
            "Minimap visibility",
            "Choose when a compact code overview appears at the editor edge."
        ),
        field!(
            editor.editor_minimap_display_in,
            "editorMinimapDisplayIn",
            Select(&[("active_editor", "Active editor"), ("all", "All editors")]),
            "Minimap in",
            "Choose whether the minimap appears only in the active editor or in every editor."
        ),
        field!(
            editor.image_viewer_unit,
            "imageViewerUnit",
            Select(&[("binary", "Binary (KiB, MiB)"), ("decimal", "Decimal (kB, MB)")]),
            "Image file size units",
            "Choose binary or decimal units for image metadata."
        ),
        field!(
            editor.editor_minimap_thumb,
            "editorMinimapThumb",
            Select(&[("always", "Always"), ("hover", "On hover")]),
            "Minimap viewport thumb",
            "Choose when the minimap viewport indicator is visible."
        ),
        field!(
            editor.editor_minimap_thumb_border,
            "editorMinimapThumbBorder",
            Select(&[
                ("left_open", "Left open"),
                ("all", "All sides"),
                ("none", "No border")
            ]),
            "Minimap thumb border",
            "Choose which border sides are drawn around the minimap viewport."
        ),
        field!(
            editor.editor_minimap_current_line_highlight,
            "editorMinimapCurrentLineHighlight",
            Select(&[
                ("inherit", "Use editor setting"),
                ("always", "Always"),
                ("never", "Never")
            ]),
            "Minimap current line",
            "Control the current-line background in the minimap."
        ),
        field_with_details!(
            editor.editor_minimap_max_width_columns,
            "editorMinimapMaxWidthColumns",
            Int { min: 20, max: 160, step: 1 },
            "Minimap maximum width",
            "Limit the minimap width in compact text columns.",
            "columns",
            "The minimap uses the smaller of this limit and the available editor width."
        ),
        field!(
            editor.editor_scrollbar_show,
            "editorScrollbarShow",
            Select(&[
                ("auto", "When needed"),
                ("system", "System default"),
                ("always", "Always"),
                ("never", "Never")
            ]),
            "Scrollbar visibility",
            "Choose when editor scrollbars are visible."
        ),
        field!(
            editor.editor_scrollbar_cursors,
            "editorScrollbarCursors",
            Switch,
            "Cursor markers",
            "Show each editor cursor in the vertical scrollbar."
        ),
        field!(
            editor.editor_scrollbar_git_diff,
            "editorScrollbarGitDiff",
            Switch,
            "Git change markers",
            "Show added, modified, and deleted lines in the vertical scrollbar."
        ),
        field!(
            editor.editor_scrollbar_search_results,
            "editorScrollbarSearchResults",
            Switch,
            "Search result markers",
            "Show in-buffer search matches in the vertical scrollbar."
        ),
        field!(
            editor.editor_scrollbar_selected_text,
            "editorScrollbarSelectedText",
            Switch,
            "Selected text markers",
            "Show occurrences of selected text in the vertical scrollbar."
        ),
        field!(
            editor.editor_scrollbar_selected_symbol,
            "editorScrollbarSelectedSymbol",
            Switch,
            "Selected symbol markers",
            "Show occurrences of the symbol at the cursor in the vertical scrollbar."
        ),
        field!(
            editor.editor_scrollbar_diagnostics,
            "editorScrollbarDiagnostics",
            Select(&[
                ("all", "All severities"),
                ("information", "Information and above"),
                ("warning", "Warnings and errors"),
                ("error", "Errors only")
            ]),
            "Diagnostic markers",
            "Set the highest diagnostic severity shown in the vertical scrollbar."
        ),
        field!(
            editor.editor_scrollbar_horizontal,
            "editorScrollbarHorizontal",
            Switch,
            "Horizontal scrollbar",
            "Show a horizontal scrollbar when unwrapped lines overflow."
        ),
        field!(
            editor.editor_scrollbar_vertical,
            "editorScrollbarVertical",
            Switch,
            "Vertical scrollbar",
            "Show a vertical scrollbar when the document overflows."
        ),
        field!(
            editor.editor_bracket_matching,
            "editorBracketMatching",
            Switch,
            "Bracket matching",
            "Highlight matching brackets when the caret is adjacent."
        ),
        field!(
            editor.editor_rulers,
            "editorRulers",
            Text,
            "Rulers",
            "Comma-separated display columns, for example 80,120."
        ),
        field!(
            editor.editor_scroll_beyond_last_line,
            "editorScrollBeyondLastLine",
            Switch,
            "Scroll beyond last line",
            "Allow blank space below the final line."
        ),
        field!(
            editor.editor_sticky_context,
            "editorStickyContext",
            Switch,
            "Sticky context",
            "Keep the current symbol context visible while scrolling."
        ),
        field!(
            editor.editor_diagnostics,
            "editorDiagnostics",
            Switch,
            "Diagnostics",
            "Show syntax and language-service diagnostics."
        ),
        field!(
            editor.editor_diagnostics_max_severity,
            "editorDiagnosticsMaxSeverity",
            Select(&[
                ("all", "All severities"),
                ("information", "Information and above"),
                ("warning", "Warnings and errors"),
                ("error", "Errors only")
            ]),
            "Diagnostic severity",
            "Set the highest severity shown in the editor and Error Lens."
        ),
        field!(
            editor.editor_lsp_document_colors,
            "editorLspDocumentColors",
            Select(&[("off", "Off"), ("inlay", "Inlay preview"), ("inline", "Inline tint")]),
            "Document colors",
            "Choose how colors reported by a language server appear in source files."
        ),
        field!(
            editor.editor_error_lens,
            "editorErrorLens",
            Switch,
            "Error Lens",
            "Show the highest-severity diagnostic message after its source line."
        ),
        field!(
            editor.editor_semantic_tokens,
            "editorSemanticTokens",
            Switch,
            "Semantic tokens",
            "Show semantic token colours when a local provider supports them."
        ),
        field!(
            editor.editor_code_lens,
            "editorCodeLens",
            Switch,
            "Code Lens",
            "Show language-server actions and metadata above declarations when supported."
        ),
        field!(
            editor.editor_inlay_hints,
            "editorInlayHints",
            Switch,
            "Inlay hints",
            "Show inline parameter and type hints when a language server supports them."
        ),
        field!(
            editor.editor_inlay_type_hints,
            "editorInlayTypeHints",
            Switch,
            "Type hints",
            "Show type annotations supplied as inlay hints."
        ),
        field!(
            editor.editor_inlay_parameter_hints,
            "editorInlayParameterHints",
            Switch,
            "Parameter hints",
            "Show parameter labels supplied as inlay hints."
        ),
        field!(
            editor.editor_inlay_other_hints,
            "editorInlayOtherHints",
            Switch,
            "Other hints",
            "Show inlay hints without a type or parameter classification."
        ),
        field!(
            editor.editor_inlay_show_background,
            "editorInlayShowBackground",
            Switch,
            "Hint background",
            "Draw a subtle background behind inline hints."
        ),
        field!(
            editor.editor_git_gutter,
            "editorGitGutter",
            Switch,
            "Git gutter",
            "Show line change markers from the Git review bridge."
        ),
        field!(
            editor.editor_git_word_diff,
            "editorGitWordDiff",
            Switch,
            "Git word diff",
            "Show intra-line Git change decorations without changing gutter markers."
        ),
        field!(
            editor.editor_diff_view_style,
            "editorDiffViewStyle",
            Segmented(&[("split", "Split"), ("unified", "Unified")]),
            "Diff view style",
            "Show diffs side by side or as one unified column."
        ),
        field_with_details!(
            editor.editor_minimum_split_diff_width,
            "editorMinimumSplitDiffWidth",
            Int { min: 0, max: 400, step: 10 },
            "Minimum split diff width",
            "Below this width a split diff renders unified until the view is wide enough again (0 = always split).",
            "columns",
            "Applies to open and new diff views."
        ),
        field!(
            editor.editor_diff_hunk_style,
            "editorDiffHunkStyle",
            Select(&[("stagedHollow", "Staged hollow"), ("unstagedHollow", "Unstaged hollow")]),
            "Diff hunk style",
            "Which hunks a diff draws as an outline instead of a filled block."
        ),
        field!(
            editor.editor_diff_show_stage_restore_buttons,
            "editorDiffShowStageRestoreButtons",
            Switch,
            "Diff stage and restore buttons",
            "Show Stage, Unstage and Restore controls on diff hunks."
        ),
        field!(
            editor.editor_diff_base,
            "editorDiffBase",
            Select(&[("head", "HEAD"), ("defaultBranch", "Default branch")]),
            "Diff base",
            "What the Diff command compares the working tree with."
        ),
        field!(
            editor.editor_diff_collapse_untracked,
            "editorDiffCollapseUntracked",
            Switch,
            "Collapse untracked files in diffs",
            "Fold untracked files the first time a diff lists them."
        ),
        field!(
            editor.editor_diff_solo_show_full_file,
            "editorDiffSoloShowFullFile",
            Switch,
            "Single-file diff shows full file",
            "Start a single-file diff with the whole file instead of only the changes."
        ),
        field_with_details!(
            editor.editor_diff_excerpt_context_lines,
            "editorDiffExcerptContextLines",
            Int { min: 0, max: 50, step: 1 },
            "Diff context lines",
            "Unchanged lines shown around each change in a diff.",
            "lines",
            "Applies to open and new diff views."
        ),
        field_with_details!(
            editor.editor_diff_expand_excerpt_lines,
            "editorDiffExpandExcerptLines",
            Int { min: 1, max: 100, step: 1 },
            "Diff expand step",
            "Lines revealed each time a diff expand control is clicked.",
            "lines",
            "Applies to open and new diff views."
        ),
        field!(
            editor.editor_git_blame_status,
            "editorGitBlameStatus",
            Switch,
            "Git blame in status bar",
            "Show author and commit information for the current line in the editor status bar."
        ),
        field!(
            editor.editor_completion,
            "editorCompletion",
            Switch,
            "Completion",
            "Enable local completion suggestions when supported."
        ),
        field!(
            editor.editor_hover,
            "editorHover",
            Switch,
            "Hover information",
            "Show local hover information when supported."
        ),
        field!(
            editor.editor_format_on_save,
            "editorFormatOnSave",
            Switch,
            "Format on save",
            "Apply the editor's local formatter before saving (off by default)."
        ),
        field!(
            editor.editor_auto_save,
            "editorAutoSave",
            Switch,
            "Auto save",
            "Save after a quiet period following edits (off by default)."
        ),
        field_with_details!(
            editor.editor_auto_save_delay,
            "editorAutoSaveDelay",
            Int { min: 250, max: 60000, step: 250 },
            "Auto-save delay",
            "Quiet period before auto-save.",
            "ms",
            "Only applies when auto save is enabled."
        ),
        field!(
            editor.editor_trim_trailing_whitespace,
            "editorTrimTrailingWhitespace",
            Switch,
            "Trim trailing whitespace",
            "Remove trailing spaces during save (off by default)."
        ),
        field!(
            editor.editor_insert_final_newline,
            "editorInsertFinalNewline",
            Switch,
            "Final newline",
            "Append a final newline during save (off by default)."
        ),
        field!(
            editor.editor_show_cursor_position,
            "editorShowCursorPosition",
            Switch,
            "Cursor position",
            "Show line and column in the editor status affordance."
        ),
        field!(
            editor.editor_show_selection_stats,
            "editorShowSelectionStats",
            Switch,
            "Selection statistics",
            "Show selected character and line counts."
        ),
        field!(
            editor.editor_show_outline,
            "editorShowOutline",
            Switch,
            "Code outline",
            "Expose the document symbol outline affordance."
        ),
        field!(
            editor.editor_selections_menu,
            "editorSelectionsMenu",
            Switch,
            "Selections menu",
            "Show selection and multi-cursor actions in the editor pane header."
        ),
        field!(
            editor.editor_toolbar_breadcrumbs,
            "editorToolbarBreadcrumbs",
            Switch,
            "Breadcrumbs",
            "Show the file path and current symbol in the editor pane header."
        ),
        field!(
            editor.editor_toolbar_quick_actions,
            "editorToolbarQuickActions",
            Switch,
            "Quick actions",
            "Show editor quick actions, including buffer search."
        ),
        field!(
            editor.editor_toolbar_code_actions,
            "editorToolbarCodeActions",
            Switch,
            "Code actions",
            "Show the code actions button when the active language service supports it."
        ),
        field_with_details!(
            editor.editor_autocomplete_debounce_ms,
            "editorAutocompleteDebounceMs",
            Int { min: 50, max: 2000, step: 50 },
            "Completion delay",
            "Debounce local completion requests.",
            "ms",
            "Only affects local completion providers."
        ),
        field_with_details!(
            editor.editor_inlay_edit_debounce_ms,
            "editorInlayEditDebounceMs",
            Int { min: 0, max: 10000, step: 50 },
            "Inlay edit delay",
            "Wait after an edit before requesting inlay hints.",
            "ms",
            "Applies to the active editor buffer."
        ),
        field_with_details!(
            editor.editor_inlay_scroll_debounce_ms,
            "editorInlayScrollDebounceMs",
            Int { min: 0, max: 2000, step: 10 },
            "Inlay scroll delay",
            "Wait after scrolling before requesting inlay hints for the viewport.",
            "ms",
            "Applies to the active editor buffer."
        ),
        field_with_details!(
            editor.editor_error_lens_delay_ms,
            "editorErrorLensDelayMs",
            Int { min: 0, max: 5000, step: 50 },
            "Error Lens delay",
            "Wait before updating inline diagnostic messages.",
            "ms",
            "Applies after diagnostics change."
        ),
        field_with_details!(
            editor.editor_error_lens_spacing,
            "editorErrorLensSpacing",
            Int { min: 0, max: 32, step: 1 },
            "Error Lens spacing",
            "Set the gap between source text and inline diagnostic messages.",
            "em",
            "Applies to the active editor buffer."
        ),
        field_with_details!(
            editor.editor_error_lens_minimum_column,
            "editorErrorLensMinimumColumn",
            Int { min: 0, max: 2000, step: 10 },
            "Error Lens minimum column",
            "Set the earliest display column for inline diagnostic messages.",
            "columns",
            "Applies to the active editor buffer."
        ),
        field_with_details!(
            editor.editor_max_file_size_mb,
            "editorMaxFileSizeMb",
            Int { min: 1, max: 512, step: 1 },
            "Maximum text file size",
            "Reject text loads above this size and keep them out of the edit buffer.",
            "MB",
            "Files above the limit remain unopened in the editor."
        ),
        field!(
            editor.editor_modal_mode,
            "editorMode",
            Segmented(&[("normal", "Normal"), ("vim", "Vim"), ("helix", "Helix")]),
            "Editor mode",
            "Choose normal, Vim, or selection-first Helix editing."
        ),
        field!(
            editor.editor_theme,
            "editorTheme",
            Select(&[
                ("auto", "Auto"),
                ("atomone", "Atom One"),
                ("aura", "Aura"),
                ("copilot", "Copilot"),
                ("github-dark", "GitHub Dark"),
                ("github-light", "GitHub Light"),
                ("nord", "Nord"),
                ("tokyo-night", "Tokyo Night"),
                ("xcode-dark", "Xcode Dark"),
                ("xcode-light", "Xcode Light")
            ]),
            "Syntax theme",
            "Editor colour scheme (auto follows the app theme)."
        ),
        field!(
            editor.vim_hlsearch,
            "vimHlsearch",
            Switch,
            "Vim: highlight search",
            "Highlight all matches of the last search pattern."
        ),
        field!(
            editor.vim_incsearch,
            "vimIncsearch",
            Switch,
            "Vim: incremental search",
            "Show search matches as you type."
        ),
        field!(
            editor.vim_smartcase,
            "vimSmartcase",
            Switch,
            "Vim: smart case",
            "Case-insensitive search unless the pattern has an uppercase letter."
        ),
        field!(
            editor.editor_highlight_current_line,
            "editorHighlightCurrentLine",
            Switch,
            "Highlight current line",
            "Tint the line the caret is on."
        ),
        field!(
            editor.editor_selection_highlight,
            "editorSelectionHighlight",
            Switch,
            "Highlight selected text",
            "Highlight other exact occurrences of the selected text in this buffer."
        ),
        field!(
            editor.editor_rounded_selection,
            "editorRoundedSelection",
            Switch,
            "Rounded selection corners",
            "Round the corners of text-selection backgrounds."
        ),
        field!(
            editor.editor_cursor_style,
            "editorCursorStyle",
            Select(&[
                ("block", "Block"),
                ("underline", "Underline"),
                ("hollow", "Hollow"),
                ("bar", "Bar")
            ]),
            "Cursor style",
            "Shape of the editor caret."
        ),
        field!(
            editor.vim_cursor_shape_normal,
            "vimCursorShapeNormal",
            Select(&[
                ("inherit", "Inherit editor style"),
                ("block", "Block"),
                ("underline", "Underline"),
                ("bar", "Bar")
            ]),
            "Vim: normal cursor shape",
            "Caret shape while Vim is in Normal mode."
        ),
        field!(
            editor.vim_cursor_shape_insert,
            "vimCursorShapeInsert",
            Select(&[
                ("inherit", "Inherit editor style"),
                ("block", "Block"),
                ("underline", "Underline"),
                ("bar", "Bar")
            ]),
            "Vim: insert cursor shape",
            "Caret shape while Vim is in Insert mode."
        ),
        field!(
            editor.vim_cursor_shape_replace,
            "vimCursorShapeReplace",
            Select(&[
                ("inherit", "Inherit editor style"),
                ("block", "Block"),
                ("underline", "Underline"),
                ("bar", "Bar")
            ]),
            "Vim: replace cursor shape",
            "Caret shape while Vim is in Replace mode."
        ),
        field!(
            editor.vim_cursor_shape_visual,
            "vimCursorShapeVisual",
            Select(&[
                ("inherit", "Inherit editor style"),
                ("block", "Block"),
                ("underline", "Underline"),
                ("bar", "Bar")
            ]),
            "Vim: visual cursor shape",
            "Caret shape while Vim is in Visual or Visual Line mode."
        ),
        field!(
            editor.editor_cursor_blink,
            "editorCursorBlink",
            Switch,
            "Cursor blink",
            "Blink the caret while the editor is focused."
        ),
        field_with_details!(
            editor.editor_cursor_blink_interval_ms,
            "editorCursorBlinkIntervalMs",
            Int { min: 100, max: 5000, step: 100 },
            "Cursor blink interval",
            "Time between caret blink phases.",
            "ms",
            "Only applies while the editor is focused."
        ),
        field!(
            editor.search_case_sensitive,
            "searchCaseSensitive",
            Switch,
            "Search: case sensitive",
            "Use case-sensitive matching for new searches."
        ),
        field!(
            editor.search_smart_case,
            "searchSmartCase",
            Switch,
            "Search: smart case",
            "Match case when the query contains uppercase letters."
        ),
        field!(
            editor.search_whole_word,
            "searchWholeWord",
            Switch,
            "Search: whole word",
            "Match complete words for new searches."
        ),
        field!(
            editor.search_regex,
            "searchRegex",
            Switch,
            "Search: regular expressions",
            "Treat new search queries as regular expressions."
        ),
        field!(
            editor.search_wrap,
            "searchWrap",
            Switch,
            "Search: wrap around",
            "Continue from the opposite end after reaching the last match."
        ),
        field!(
            editor.search_center_on_match,
            "searchCenterOnMatch",
            Switch,
            "Search: center current match",
            "Keep the active search result near the middle of the editor viewport."
        ),
        field!(
            editor.search_include_ignored,
            "searchIncludeIgnored",
            Switch,
            "Project search: include ignored files",
            "Include files excluded by Git and ignore rules in project results."
        ),
        field!(
            editor.search_on_type,
            "searchOnType",
            Switch,
            "Project search: search as you type",
            "Update project results while typing; turn off to search with Enter."
        ),
        field!(
            editor.search_seed_from_cursor,
            "searchSeedFromCursor",
            Select(&[
                ("always", "Always"),
                ("selection", "Selection"),
                ("never", "Never")
            ]),
            "Search: seed from buffer",
            "Choose whether a new search uses the selected text or word under the cursor."
        ),
        // ── file_manager ────────────────────────────────────────────────
        field!(
            file_manager.explorer_show_hidden_by_default,
            "explorerShowHiddenByDefault",
            Switch,
            "Explorer: show hidden files by default",
            "Show dotfiles in the sidebar explorer."
        ),
        field!(
            file_manager.explorer_indent_guides,
            "explorerIndentGuides",
            Switch,
            "Explorer: indent guides",
            "Draw thin vertical guides at each tree depth."
        ),
        field!(
            file_manager.explorer_sticky_ancestors,
            "explorerStickyAncestors",
            Switch,
            "Explorer: sticky ancestors",
            "Pin the scrolled-past ancestor folders above the tree."
        ),
        field!(
            file_manager.explorer_auto_reveal_active_file,
            "explorerAutoRevealActiveFile",
            Switch,
            "Explorer: reveal active file",
            "Scroll the tree to the file open in the active editor."
        ),
        field!(
            file_manager.explorer_fold_single_child_dirs,
            "explorerFoldSingleChildDirs",
            Switch,
            "Explorer: fold single-child folders",
            "Collapse a chain of folders with one child into one row."
        ),
        field!(
            file_manager.explorer_git_decorations,
            "explorerGitDecorations",
            Switch,
            "Explorer: Git decorations",
            "Tint changed files and show their status letter in the tree."
        ),
        field!(
            file_manager.scm_file_tree,
            "scmFileTree",
            Switch,
            "Source Control: file tree",
            "Show the change list as a directory tree instead of flat status groups."
        ),
        field!(
            file_manager.sftp_show_hidden_files,
            "sftpShowHiddenFiles",
            Switch,
            "SFTP: show hidden files",
            "Start each SFTP pane with dotfiles visible."
        ),
        field!(
            file_manager.sftp_show_up_folder,
            "sftpShowUpFolder",
            Switch,
            "SFTP: show '..' up-folder row",
            "Show a '..' row at the top of every non-root directory to walk up."
        ),
        field!(
            file_manager.sftp_zebra_striping,
            "sftpZebraStriping",
            Switch,
            "SFTP: zebra striping",
            "Alternate the row background in the SFTP file list."
        ),
        field!(
            file_manager.sftp_relative_times,
            "sftpRelativeTimes",
            Switch,
            "SFTP: relative times",
            "Show '13d ago' instead of an absolute timestamp in the file list."
        ),
        field!(
            file_manager.sftp_columns,
            "sftpColumns",
            SftpColumns,
            "SFTP: columns",
            "Which metadata columns the SFTP browser shows, and in what order."
        ),
        // ── workspace ───────────────────────────────────────────────────
        agent_integration_field!(
            enabled,
            "enabled",
            Switch,
            "Agent integrations",
            "Track status, alerts and keep-awake requests for supported coding agents. Agent brand icons remain visible when tracking is off."
        ),
        agent_integration_field!(
            claude_code,
            "claudeCode",
            Switch,
            "Claude Code",
            "Track Claude Code status and activity."
        ),
        agent_integration_field!(
            codex,
            "codex",
            Switch,
            "Codex",
            "Track Codex status and activity."
        ),
        agent_integration_field!(
            pi,
            "pi",
            Switch,
            "Pi",
            "Track Pi status and activity."
        ),
        agent_integration_field!(
            open_code,
            "openCode",
            Switch,
            "OpenCode",
            "Track OpenCode status and activity."
        ),
        agent_integration_field!(
            keep_awake,
            "keepAwake",
            Switch,
            "Keep computer awake",
            "Prevent idle system sleep while any detected agent is unfinished."
        ),
        {
            let mut field = agent_integration_field!(
                keep_awake_cooldown_minutes,
                "keepAwakeCooldownMinutes",
                Int { min: 0, max: 120, step: 1 },
                "Keep-awake cooldown",
                "How long to prevent idle system sleep after the last agent finishes."
            );
            field.meta.unit = Some("min");
            field.meta.hint = Some("0 minutes releases the keep-awake request as soon as all agents finish.");
            field
        },
        workspace_notification_field!(
            delivery,
            "delivery",
            Tiles(NOTIFICATION_DELIVERY_TILES),
            "Notification delivery",
            "Choose where newly published transient notifications appear."
        ),
        workspace_notification_field!(
            toast_position,
            "toastPosition",
            Positions(TOAST_POSITIONS),
            "Notification position",
            "Window anchor for in-app notification toasts."
        ),
        workspace_notification_field!(
            terminal_programs,
            "terminalPrograms",
            Switch,
            "Terminal program notifications",
            "Let programs in terminals, also remote ones, raise notifications (OSC 9 and OSC 777)."
        ),
        agent_activity_field!(
            working,
            "working",
            show_in_tabs,
            "showInTabs",
            "Working: tab activity",
            "Show the working marker in the agent tab."
        ),
        agent_activity_field!(
            working,
            "working",
            notification,
            "notification",
            "Working: notification",
            "Notify when an agent starts or resumes work."
        ),
        agent_activity_field!(
            working,
            "working",
            dock_badge,
            "dockBadge",
            "Working: Dock badge",
            "Count working agents in the Dock icon badge (macOS only)."
        ),
        agent_activity_field!(
            working,
            "working",
            sound,
            "sound",
            "Working: sound",
            "Play a sound when an agent starts or resumes work (macOS only)."
        ),
        agent_activity_field!(
            blocked,
            "blocked",
            show_in_tabs,
            "showInTabs",
            "Blocked: tab activity",
            "Show the blocked marker in the agent tab."
        ),
        agent_activity_field!(
            blocked,
            "blocked",
            notification,
            "notification",
            "Blocked: notification",
            "Notify when an agent waits for your input."
        ),
        agent_activity_field!(
            blocked,
            "blocked",
            dock_badge,
            "dockBadge",
            "Blocked: Dock badge",
            "Count blocked agents in the Dock icon badge (macOS only)."
        ),
        agent_activity_field!(
            blocked,
            "blocked",
            sound,
            "sound",
            "Blocked: sound",
            "Play a sound when an agent waits for your input (macOS only)."
        ),
        agent_activity_field!(
            error,
            "error",
            show_in_tabs,
            "showInTabs",
            "Error: tab activity",
            "Show the error marker in the agent tab."
        ),
        agent_activity_field!(
            error,
            "error",
            notification,
            "notification",
            "Error: notification",
            "Notify when an agent reports an error."
        ),
        agent_activity_field!(
            error,
            "error",
            dock_badge,
            "dockBadge",
            "Error: Dock badge",
            "Count agents in this state in the Dock icon badge (macOS only)."
        ),
        agent_activity_field!(
            error,
            "error",
            sound,
            "sound",
            "Error: sound",
            "Play a sound when an agent reports an error (macOS only)."
        ),
        agent_activity_field!(
            done,
            "done",
            show_in_tabs,
            "showInTabs",
            "Done: tab activity",
            "Show the done marker in the agent tab."
        ),
        agent_activity_field!(
            done,
            "done",
            notification,
            "notification",
            "Done: notification",
            "Notify when an agent finishes its work."
        ),
        agent_activity_field!(
            done,
            "done",
            dock_badge,
            "dockBadge",
            "Done: Dock badge",
            "Count done agents in the Dock icon badge (macOS only)."
        ),
        agent_activity_field!(
            done,
            "done",
            sound,
            "sound",
            "Done: sound",
            "Play a sound when an agent finishes its work (macOS only)."
        ),
        {
            let mut field = workspace_notification_field!(
                agent_alert_volume,
                "agentAlertVolume",
                Float { min_centi: 0, max_centi: 100, step_centi: 5 },
                "Alert sound volume",
                "Loudness of agent alert sounds (macOS only)."
            );
            field.meta.hint = Some("0 is silent, 1 is full volume.");
            field
        },
        field!(
            workspace.command_palette_search_mode,
            "commandPaletteSearchMode",
            Select(&[
                ("smart", "Smart"),
                ("contains", "Contains"),
                ("startsWith", "Starts with"),
                ("fuzzy", "Fuzzy")
            ]),
            "Search mode",
            "Smart ranks titles, aliases, and common phrasing. Contains, Starts with, and Fuzzy keep their strict matching behavior."
        ),
        field!(
            workspace.command_palette_personalize_search,
            "commandPalettePersonalizeSearch",
            Switch,
            "Personalize search from usage",
            "Use your local command choices to improve suggestions and break ties."
        ),
        field!(
            workspace.command_palette_show_recent,
            "commandPaletteShowRecent",
            Switch,
            "Show recent",
            "Show command suggestions when the search is empty."
        ),
        field!(
            workspace.command_palette_opacity,
            "commandPaletteOpacity",
            Int { min: 35, max: 100, step: 1 },
            "Card opacity",
            "Palette card opacity (%)."
        ),
        field!(
            workspace.command_palette_position,
            "commandPalettePosition",
            Segmented(&[
                ("top", "Top"),
                ("high", "High"),
                ("center", "Center")
            ]),
            "Position",
            "Where the palette opens vertically."
        ),
        field!(
            workspace.command_palette_size,
            "commandPaletteSize",
            Int { min: 50, max: 200, step: 10 },
            "Size",
            "Scale the whole palette (%), 100 = default."
        ),
        field!(
            workspace.command_palette_history_size,
            "commandPaletteHistorySize",
            Int { min: 0, max: 20, step: 1 },
            "Suggestion count",
            "Maximum number of suggestions shown when the search is empty."
        ),
        field!(
            workspace.command_palette_close_on_overlay_click,
            "commandPaletteCloseOnOverlayClick",
            Switch,
            "Close on click-away",
            "Dismiss the palette when clicking outside the card."
        ),
        field!(
            workspace.command_palette_wrap_around,
            "commandPaletteWrapAround",
            Switch,
            "Wrap around",
            "Arrow keys wrap from the last row to the first and back."
        ),
        field!(
            workspace.command_palette_group_sections,
            "commandPaletteGroupSections",
            Switch,
            "Group by category",
            "Show category headings; off shows one flat list."
        ),
        field!(
            workspace.show_nav_history_buttons,
            "showNavHistoryButtons",
            Switch,
            "Show navigation history buttons",
            "Show Back and Forward controls before the tab strip."
        ),
        field!(
            workspace.show_tab_bar_buttons,
            "showTabBarButtons",
            Switch,
            "Show tab bar buttons",
            "Show the Spaces and new-tab controls in the tab bar."
        ),
        field!(
            workspace.show_editor_tab_git_status,
            "showEditorTabGitStatus",
            Switch,
            "Show Git status in editor tabs",
            "Show a colored marker when an open editor file has Git changes."
        ),
        field!(
            workspace.show_editor_tab_diagnostics,
            "showEditorTabDiagnostics",
            Switch,
            "Show diagnostics in editor tabs",
            "Show an error or warning marker when an open editor file has diagnostics."
        ),
        field!(
            workspace.focus_follows_mouse,
            "focusFollowsMouse",
            Switch,
            "Focus follows mouse",
            "Focus a pane by pointing at it. Never while dragging, selecting, or while a menu, dialog or text field is open."
        ),
        field!(
            workspace.autobalance_splits,
            "autobalanceSplits",
            Switch,
            "Autobalance splits",
            "Even out pane sizes when a pane opens or closes. Dividers you moved stay in place."
        ),
        field!(
            workspace.render_diagnostics_overlay,
            "renderDiagnosticsOverlay",
            Switch,
            "Render diagnostics overlay",
            "Show a table of how often and how long each view renders."
        ),
        field!(
            workspace.render_diagnostics_flash,
            "renderDiagnosticsFlash",
            Switch,
            "Repaint flash",
            "Briefly tint every view that was invalidated and re-rendered."
        ),
        field!(
            workspace.show_key_sequence_hints,
            "showKeySequenceHints",
            Switch,
            "Show key sequence hints",
            "After the first key of a chord, list the keys that can follow."
        ),
        field!(
            workspace.confirm_quit_with_active_sessions,
            "confirmQuitWithActiveSessions",
            Switch,
            "Confirm quit with active sessions",
            "Block the first quit attempt while a terminal or SSH shell is still running."
        ),
        // ── connections ─────────────────────────────────────────────────
        field_with_details!(
            connections.ssh_connect_timeout_secs,
            "sshConnectTimeoutSecs",
            Int { min: 1, max: 300, step: 1 },
            "Connect timeout",
            "Time to wait for the initial TCP+SSH handshake before giving up.",
            "s",
            "Hosts can override this default."
        ),
        field_with_details!(
            connections.ssh_keepalive_interval_secs,
            "sshKeepaliveIntervalSecs",
            Int { min: 1, max: 600, step: 1 },
            "Keep-alive interval",
            "Fallback keep-alive ping interval for hosts that do not set their own.",
            "s",
            "Affects connections opened without a host-specific override."
        ),
        field!(
            connections.ssh_keepalive_max_failures,
            "sshKeepaliveMaxFailures",
            Int { min: 1, max: 20, step: 1 },
            "Keep-alive max failures",
            "Fallback missed-ping tolerance for hosts that don't set their own."
        ),
        field!(
            connections.forwards_default_listen_host,
            "forwardsDefaultListenHost",
            Text,
            "Default listen address",
            "Address new port forwards listen on (127.0.0.1 keeps them local)."
        ),
        field!(
            connections.forwards_auto_reconnect,
            "forwardsAutoReconnect",
            Switch,
            "Reconnect automatically",
            "Re-establish port forwards when their SSH connection drops."
        ),
        field!(
            connections.forwards_confirm_public_bind,
            "forwardsConfirmPublicBind",
            Switch,
            "Confirm public bind",
            "Ask for confirmation before a forward listens on a non-loopback address."
        ),
    ];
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
