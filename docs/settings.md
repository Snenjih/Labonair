# Settings

Related: [`architecture.md`](architecture.md), [`modules.md`](modules.md) (Settings row), [`design-system.md`](design-system.md).

Settings are typed values that change application behavior or presentation. Persisted settings layer default < user < project where project scope is meaningful; runtime-only script values sit above language values and are never written to config files. Settings are a value service, not a feature directory: a setting belongs here only when its owning feature consumes it through the typed settings contract.

## 1. Ownership

Settings does **not** own saved hosts or credentials, theme/icon-theme catalogs, keymap definitions and shortcut editing, notifications, transfer history, command registration, MCP/agent-bridge runtime configuration, statusbar item placement, panel visibility, or any feature management screen. Persisting a value does not transfer ownership: the active theme ID may be stored as a user preference while the theme module owns registry, preview, validation, and selection; keymap data belongs to the keymap module and host records to the hosts module.

| Data | Owner | Rules |
|---|---|---|
| Settings values and schema | `labonair-settings` / `-settings-content` | Values only; typed scopes and defaults. |
| Settings UI and navigation | `labonair-settings-ui` | Renders values and validation; no feature ownership. |
| Host metadata | Hosts | SQLite/domain ownership; no raw secret payload. |
| Credentials, key material | Credentials + Secrets | References and keychain/secret boundary. |
| Workspace, session, layout | Workspace | Versioned snapshots, migration, recovery. |
| Notifications | Notifications | In-memory retained lifecycle; no settings projection. |
| Themes, keymap, transfers | Their owning modules | No parallel Settings management category. |

Workspace dock/sidebar state is persisted by `labonair-workspace` in `workspace-layout.json`. The legacy `workspace.sidebar*`, `workspace.dockLayout`, and v1 `preferences` counterparts are migration input only: not editable Settings fields and never on the project whitelist. Layout migration runs before Settings conversion for v1 input, also handles existing v2 files, and is idempotent (a valid layout file is never overwritten).

## 2. Value model and persistence

- **Layers.** Default (embedded `crates/settings-content/assets/settings/default.json`, kept in sync with `SettingsContent::defaults()` by a test), user (`~/.config/labonair/config.json`), project (`<root>/.labonair/settings.json`), plus runtime-only `Script` values from user `init.lua`. Each leaf is an `Option<T>` so a layer can distinguish "unset" from an explicit zero value. Script values are not persisted by settings UI writes; effective Script rows show `Set in init.lua:LINE`, are read-only, and include an open-file action.
- **Content groups.** `SettingsContent` has seven persisted groups: `general`, `appearance`, `terminal`, `editor`, `fileManager`, `workspace`, `connections`. Keys are camelCase. Legacy keys without a field (hosts, mcp, Vim `:set` internals, ...) survive under `_migratedUnknown`; `legacy_migrations` converts `schemaVersion` 1 files once (idempotently), and moves legacy keybinds into `keymap.json`.
- **`general.sessionRestore`** defaults to `true`; an explicit `false` is never rewritten. The Workspace reads it once at app start (shared-storage bootstrap), so toggling it applies on the next start.
- **Project scope.** A project write is accepted only for keys on `PROJECT_SETTINGS_WHITELIST` (`crates/settings/src/project.rs`): `general` startup/restore keys, the `workspace` command-palette keys, and the editor behavior keys (`editor*`, vim cursor shapes). `appearance`, `fileManager`, `terminal`, `connections`, MCP and keymap stay user-only. Malformed project JSON keeps the last good settings.
- **Command-palette search.** `commandPaletteSearchMode` defaults to `smart`; explicit `contains`, `startsWith`, and `fuzzy` values remain supported. `commandPaletteShowRecent` controls empty-query suggestions, and `commandPaletteHistorySize` caps their visible count. `commandPalettePersonalizeSearch` defaults to `true` and is user-only, even though it belongs to the `workspace` group; it is excluded from the project whitelist. Usage/query data belongs to the Command Palette owner and stays in its local versioned history file, not `config.json` ([ADR 0019](adr/0019-smart-command-palette-search.md)).
- **Terminal program notifications** ([ADR 0031](adr/0031-terminal-program-notifications.md)). `terminalNotifications` (bool, default `true`, user-only, live) lets programs raise notifications with `OSC 9 ; message` and `OSC 777 ; notify ; title ; body`. An `OSC 9` payload whose first `;` field is all digits (ConEmu subcommands such as `9;4` progress) is ignored. Text is sanitised, bounded (title 100, body 500 characters) and limited to 3 per session in 10 s.
- **Agent status alerts** ([ADR 0032](adr/0032-agent-status-alert-channels.md)). `agentStatusAlerts` has `needsInput` and `done`, each with `tabBadge`, `notification`, `dockBadge` and `sound` (booleans). Defaults: tab badges on, `done.notification` on, everything else off. While `done.notification` is unset it takes the legacy `agentIntegrationNotify` (default `true`); that key and fallback are removed in the first minor release after the first public release that ships `agentStatusAlerts`. `agentAlertVolume` (`0.0..=1.0`, default `0.5`, clamped on read, `0` is silent) sets the sound level. `dockBadge` (number of agent panes in that state) and `sound` work on macOS only; elsewhere they are ignored with one log line and their rows are disabled. The working spinner is not configurable. All apply live, are user-only and sit in Terminal › Agents.
- **Terminal cursor and fallback fonts** ([ADR 0030](adr/0030-terminal-cursor-force-style-and-font-fallbacks.md)). `terminalCursorForceStyle` (bool, default `false`) makes the configured `terminalCursorStyle` and `terminalCursorBlink` win over programs' DECSCUSR and mode 12 requests in local and detached panes; it applies live. `terminalFontFallbacks` (string array, default `[]`) lists font families tried for terminal glyphs before the built-in fallbacks; names that are not installed are skipped. Both are user-only, like the rest of the `terminal` group.
- **Terminal padding and contrast.** `terminalPaddingX` and `terminalPaddingY` (integer pixels, `-1..=64`, default `-1`) set the space left/right and above/below the terminal text. `-1` is automatic: 9 px in the Comfortable pane layout, none in Compact. Other values apply in both layouts; all are scaled with the UI density. The PTY grid is measured inside the padding, so rows and columns follow, including hosted and SSH panes. `terminalMinimumContrast` (`1.0..=21.0`, default `1.0` = off) lightens or darkens text, only in the renderer, until it reaches that WCAG ratio against its cell background; if no colour on either side reaches it, black or white (whichever contrasts more) is used. Hidden (SGR 8) text is left alone, and over a translucent background the theme's background colour is the reference. Out-of-range values are clamped on read. Both apply live and are user-only.
- **Pane behaviour.** `workspace.focusFollowsMouse` (bool, default `false`): moving the pointer onto a pane focuses it. Only pointer motion counts (a layout change under a resting pointer changes nothing), and never while a button is held, during a drag (tab, pane, divider, files), while the window is inactive, while a dialog, menu, popover, select list or inline rename is open, or while the keyboard is in a text field or other surface inside or above a pane or dock panel. `workspace.autobalanceSplits` (bool, default `false`): when a pane opens or closes (including moves between tabs), pane sizes are evened out per split axis, except around dividers the user moved by drag or keyboard resize (see [`workspace-model.md`](workspace-model.md) §Split sizes). Both apply live (autobalance from the next open or close), are user-only (not on the project whitelist, like the other non-palette `workspace` keys), sit in General › Panes and are consumed by Workspace.
- **Key sequence hints.** `workspace.showKeySequenceHints` (bool, default `true`): after the first stroke of a chord, in the normal keymap or in a key mode, an overlay lists the keys that can follow. Applies live, user-only, General › Keyboard, consumed by Keymap (`labonair-keymap-ui`).
- **Automation control.** `general.controlSocket` (`"off"` | `"on"`, default `"off"`) enables the same-user local Unix control socket and CLI. It is user-only and cannot be set by project files. Existing user configs migrate `automation.controlSocket` in place while loading; an existing `general.controlSocket` wins. Turning it off closes the listener and rejects new clients; the socket uses a private directory/file mode and verifies peer uid ([ADR 0036](adr/0036-local-automation-control-socket-and-cli.md), [ADR 0049](adr/0049-move-control-socket-setting-to-general.md)).
- **Writes.** UI edits update the in-memory store immediately; surgical JSONC text edits (comments and unknown keys preserved) are serialized on one FIFO writer thread (a dedicated thread named `labonair-settings-writer`, not a crate) and flushed at shutdown. File watchers read and parse on the background executor; only applying the parsed layer reaches the GPUI thread. `set_field_value` is the single UI write path.
- **Reset** removes the override from its sparse JSON layer so the next lower-precedence value takes effect; it never writes a duplicate default.

### Field rules

Every field has a typed definition, a stable key, a default, a documented scope, validation, reset behavior, and a visible description. Unknown values survive migrations when safe; removal needs a deliberate migration or compatibility decision. Before retaining a field, identify its consumers; a field with no consumer is removed or deprecated with a named removal condition, not kept as a placeholder. A parser accepting a field is not evidence it still belongs. Removal checks defaults, migrations, serialization, UI metadata, command IDs, tests, and docs. Migrations are idempotent, preserve user data, and never move ownership of hosts, themes, keymaps, notifications, or transfers into the settings crate.

Every new or changed value records: key and scope (`app`, `workspace`, `host`, or `session`); default and validation; storage file/table and format; load/save/reload and malformed-input behavior; migration and unknown-key decision; live-reload versus restart; secret classification and redaction; owning consumer, UI entry point, and tests.

## 3. Pages and navigation

The visible navigation is a UI taxonomy independent of the persisted groups. Page descriptors (`crates/settings-ui/src/pages.rs`) own a stable key, title, slug, field placements, and persisted-group fallbacks; rows and search routes resolve by full JSON field path. A field has one canonical edit page; explicit placement beats a group fallback, and new fields stay reachable through their group's fallback until placed. Sub-pages (e.g. General › Command Palette, Appearance › Pane Focus, Editor › Minimap & Scrollbar, Languages & Tools › Error Lens & Inlay Hints) are scroll-anchored sections, not management pages.

Current pages, in order: **General, Appearance, Themes, Editor, Languages & Tools, Search & Files, Terminal**, then the owner pages **Keymap** and **Hosts** (`labonair_settings::FIRST_OWNER_PAGE_INDEX` = 7 marks where owner pages start). General includes the user-only local automation control socket. Folded in: tab placement and Zen mode in Appearance (Appearance › Tabs: `tabsLocation`, `tabFillSpace`, `tabBarBackground` (bool, default true: the track strip behind the tabs), `tabDensity` (`comfortable`|`compact`), `tabShape` (`round`|`soft`); parsed by `TabDensity/TabShape::from_setting` in ui-kit, unknown values fall back to the defaults); `restoreWindowState` in General › Startup; update policy in General › Updates; editor Git values in Editor › Git; Explorer/SCM Git values in Search & Files › Explorer & Source Control; SSH defaults in Terminal › Connection (handshake timeout, keep-alive interval/tolerance — the fallback for host records; hosts and credentials stay with Hosts).

Detached sessions ([ADR 0026](adr/0026-session-lifecycle-close-quit-orphans.md)): `terminal.orphanSessions` (`ask` default | `open` | `ignore`) decides what startup does with live background sessions no tab holds: one notification with Open/Manage actions, open them as tabs, or leave them. Exited ones are always acknowledged. Shown in Terminal › Sessions next to `resumeOnRestore`.

`terminal.resumeOnRestore` is the overall resume mode. Legacy `terminal.resumeCommands` and process-name guesses are kept for migration and manual offers; setting the mode to `auto` does not trust or execute them. OSC 7577 reports have a separate trust evaluator, but restore launch is deferred by [ADR 0044](adr/0044-program-resume-phase-one-scope.md); records remain non-executable.

`terminal.resumeRules` is a user-only array of rules with `program`, optional `directory`, `argumentPrefix`, `flags` (`keep|drop|refuse` plus `none|one|optional|many` arity), and `allowPrivilegeBypass`. The typed rules and conservative evaluator are present, but restore does not consume them yet; current reports remain inspectable and non-executable ([ADR 0044](adr/0044-program-resume-phase-one-scope.md)).

Port forwards ([ADR 0016](adr/0016-multi-hop-jump-routes-and-port-forwards.md)): three flat keys in the `connections` group, shown in the `Port forwards` group on the Terminal page: `forwardsDefaultListenHost` (`"127.0.0.1"`, listen address of new forwards), `forwardsAutoReconnect` (`true`) and `forwardsConfirmPublicBind` (`true`, confirm non-loopback binds). Forwards themselves are stored with their host, not in Settings.


Target (not yet true): the pinned product taxonomy has fifteen slots (General, Appearance, Keymap, Editor, Languages & Tools, Search & Files, Window & Layout, Panels, Debugger, Terminal, Version Control, Collaboration, AI, Network, Developer). A page appears only when it has owner-backed settings or links to its owner's editor; never add empty or inert placeholder pages. Do not add a category for a registry, catalog, connection list, history view, or workflow; remove empty, duplicate, or unused categories and migrate only values that still have a consumer.

### Owner surfaces

Capability-owned surfaces register through `SettingsSurfaceRegistry` (stable ID, searchable title/description, action label, page placement, `SettingsSurfaceMode`); the registry feeds navigation and search from one snapshot, and Settings invokes the owner action without a feature-specific renderer branch. The owner keeps all state, persistence, and notifications.

- `Link` surfaces show their action button. `Inline` surfaces with an inline builder are embedded; search navigates to their section.
- **Themes** hosts the theme owner's color-theme and icon-theme surfaces and the Background owner's image editor inline as section rows ([ADR 0006](adr/0006-settings-hosts-owner-surfaces-inline.md)); Settings keeps no catalogs, preview, image state, or persistence. There is no `Shortcuts` or `Icon Themes` category.
- **Keymap** links to the Keymap-owned editor (the same Workspace Keymap tab as the titlebar global menu); Settings holds no binding state.
- **Hosts** embeds the Hosts owner's management view as a `full_page` inline surface ([ADR 0007](adr/0007-hosts-settings-page.md)): it owns its whole page, scrolls itself, and receives the keyboard (typing there is never Settings search). Settings stores no host or credential data.
- No other module may add a parallel Settings category.

### Deep links

Every JSON-backed row can copy a `labonair://settings/<json-path>` link. The macOS app receives it through GPUI's open-URL callback, validates the path against the field registry, opens Settings on the owning page, scrolls to the field and briefly highlights it. Unknown or malformed paths (empty, containing `/`, `?`, `#`) are ignored and never open an unrelated page.

## 4. Settings window and controls

- One native window, one dense tree rail plus one content surface. Initial bounds 1120x860 logical pixels scaled by `ui_font_size / 16`; minimum 626x240.
- **Rail:** about 22% of the window width, clamped to 226-320 px, on the sidebar surface with a right border. It has 10 px side/bottom inset and a 40 px top inset below the native titlebar, a shared search field above the navigation, and each category row shows a colored `category_chip` (selected: sunken fill, semibold label). Root selection and disclosure are separate; pages start collapsed, section children are scroll anchors, and search results/deep links expand a page only to reveal a section. Owner pages sit below the value categories with a gap.
- **Content pane:** the header holds back/forward buttons through visited pages (also `cmd-[` / `cmd-]`), the page title, the scope selector, and the JSON action. Content has at least 400 px for descriptions and controls and a 24 px inset.
- **Scope:** visible `User` / `Project` segments (only with an active project) are the only scope choice for an edit; the outlined JSON action opens that scope's file. The control uses shared medium button geometry and supports click, Tab, Enter/Space, Left/Right. In Project scope, fields off the whitelist keep their value and explanatory description but are inert (not focusable or activatable); commit or cancel an active edit against its original scope before switching targets. Never defer a predictable whitelist failure until after a user edit.
- **Modified values** show the reset action beside the title and identify whether the override comes from User or Project.
- **Pages are section cards:** each section is one `settings_group` card (see [`design-system.md`](design-system.md) §Settings widgets) under a 15 px semibold title, and one virtualized list item; fields are `settings_row`s with notes (hint, "Modified in ...", project-scope explanation) in the leading column. No card in a card; inline owner views contribute rows to the host card. Search, section navigation, and field pages use bounded/virtualized lists (GPUI variable-height list); no page eagerly builds an unbounded number of rows.
- **Controls** are chosen by `FieldControl`: `Switch`, `Int`, `Float`, `Select` (longer lists), `FontFamily`, `FontFamilyList` (ordered family list, e.g. terminal fallbacks), `Text`, `SftpColumns`, `Segmented` (two to four short choices, e.g. density, tab location), `Slider` (bounded numbers: font size, line height, corner radius, terminal opacity; the focused row steps with arrow keys), `Tiles` (radio-style preview tiles for color scheme, interface style, pane layout; `translucentSurfaces` is the Classic/Glassy bool) and `Color`. Generated field UI is preferred; a custom pane is exceptional, only when the interaction cannot be a field, and must use standard Settings chrome and UI-kit components.
- **Editing:** text and numbers use real `InputState` editors when activated; selects open from the keyboard with arrow/Enter selection. Interactive controls expose visible focus and keyboard operation where GPUI 0.2.2 allows; it has no native accessibility roles, so do not claim screen-reader parity.
- **Typography** is declared once per role by `typography_fields!` in `schema.rs`, so UI, editor and terminal always carry the same five fields (family, size, weight, line height, ligatures) in the same order; the `FontFamily` row lists the shared `FontCatalog` and marks a configured family that is not installed. The Terminal page's fallback list (`terminalFontFallbacks`) is a `FontFamilyList` row: entries can be moved or removed, a family is added from the system font list, and entries that are not installed are marked (ADR 0030).
- **Settings → app state** has one bridge: `labonair_theme_ui::install_settings_bridge` re-derives the whole `ThemeStore` (colour mode, typography, metrics, themes) on every `SettingsStore` change, whoever wrote it. Writers only write settings; nothing calls the theme setters on its own (ADR 0017).
- **Errors and notices** go to the notification registry, never to a Settings-only toast/banner. System-font discovery shows its loading state, reports failures as a notification, and offers an in-place retry.
- **No duplicate controls:** a value has one canonical editor; other surfaces may preview or invoke an action but not build a second form. Document scope (global, user, profile, project, workspace) and never silently write project data into user settings.

## Key modes in `keymap.json`

A block with `"mode"` (name `a-z0-9_-`) applies only while that mode is active ([ADR 0033](adr/0033-key-modes-in-keymap-file.md)). `"exclusive": true` swallows keys the mode does not bind; otherwise they reach the normal keymap and the focused view. Escape leaves the most recent mode unless the mode binds it. Modes nest, the most recent first. `keymap::EnterMode` takes the mode name, or `{"name": "resize", "once": true}` to leave again after one binding; `keymap::ExitMode` and `keymap::ExitAllModes` take nothing. The status bar shows the active mode, and the keymap editor lists modes read-only. An invalid file keeps the last good keymap.

Example: a resize mode. `ctrl-shift-r` enters it, the arrows or `h j k l` move dividers, `=` resets them, Escape or `enter` leaves.

<!-- resize-mode-example -->
```jsonc
[
  { "bindings": { "ctrl-shift-r": ["keymap::EnterMode", "resize"] } },
  { "mode": "resize", "exclusive": true, "bindings": {
      "h": "pane::ResizeLeft",   "left": "pane::ResizeLeft",
      "l": "pane::ResizeRight",  "right": "pane::ResizeRight",
      "k": "pane::ResizeUp",     "up": "pane::ResizeUp",
      "j": "pane::ResizeDown",   "down": "pane::ResizeDown",
      "=": "pane::ResetSizes",
      "enter": "keymap::ExitMode"
  } }
]
```
