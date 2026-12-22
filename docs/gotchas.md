# Gotchas

Non-obvious API behavior, constraints and fixed-bug lessons, grouped by topic. Entries describe the code as of when they were recorded; where a symbol was later renamed, the current code and normative docs win. Add new findings under the matching heading.

Index: [GPUI](#gpui) · [Terminal and alacritty_terminal](#terminal-and-alacritty_terminal) · [Editor and Vim](#editor-and-vim) · [Settings and keymap](#settings-and-keymap) · [Composition and ownership](#composition-and-ownership) · [SSH, SFTP, transfers](#ssh-sftp-transfers) · [Build, test, toolchain](#build-test-toolchain) · [Native launch and screenshots](#native-launch-and-screenshots)

## GPUI

- **Full-color UI SVG artwork uses `svg_artwork(path)` from `labonair-ui-kit`.** It rasterizes at the element's output device-pixel size with 2x oversampling and caches each asset/size pair; `svg()` is monochrome, while `img()` keeps its fixed 2x SVG raster and is for raster images/previews.
- **`.hover(..)` may be applied once per `Stateful` element.** A second call panics at render time with "hover style already set". `ui-kit::ListItem` therefore offers `hover_style(f)` (replaces the default hover fill, applied before `.extra(..)`); call sites such as hosts rows and SCM file rows use it instead of calling `.hover` inside `.extra`.
- **`uniform_list` needs a uniform item height.** It measures item 0 and reuses it. Mixed section-header and command rows (keymap view) must share one fixed height (`ROW_HEIGHT == SECTION_HEIGHT`, wrapped in `div().h(..).w_full()`), otherwise a shorter header overlaps the rows below.
- **`flex_1()` only works inside a flex container.** The editor text area collapsed to 0 px height (all rows clipped by `overflow_hidden`) because `editor_surface_container` was a default block element and the text area's children are absolutely positioned. Fix: make the container a flex row so the viewport fills the height beside the minimap.
- **`Window::with_element_offset` is prepaint-only.** A custom flyout must apply the offset while prepainting its child and call the child's `paint` directly; applying it again in `paint` trips a debug assertion when the dropdown opens (`ui-kit` `context_menu.rs`, `popover.rs`).
- **Context-menu submenus must place from measured bounds.** `labonair-ui-kit::context_menu` measures the real panel in prepaint and places it against the viewport on both axes: prefers right/below, flips independently to left/above, clamps only when larger than the viewport. The absolute host uses `FlexStart` so cross-axis layout does not inflate measured bounds. Fixed-size assumptions plus `snap_to_window` clamping put flyouts on top of their parent.
- **`MouseDownEvent::position` is window-space.** A global menu anchor must keep the event's x and use the titlebar bottom as y; a local element coordinate reproduces the top-left/opposite-side placement bug.
- **`StyledText::with_highlights` ranges are UTF-8 byte offsets.** Keep original byte spans while matching normalized text and only pass ranges at character boundaries; ranges based on lowercased or transliterated text can split a multibyte character.
- **Capture a keystroke without running its action with `App::intercept_keystrokes`, not `on_key_down`.** Interceptors run before action matching and `cx.stop_propagation()` there suppresses dispatch; `on_key_down` runs after global bindings. `gpui-component`'s `Input` also binds `up`/`down`/`enter` as actions in its own `"Input"` context, so an ancestor `on_key_down` never sees them while an `Input` is focused (hand-roll one view-level key router, as `HostManagerView::on_search_key` and the keymap view do).
- **`gpui::Keystroke`'s `Display` prints platform glyphs (`⌘⇧P`), not a parseable string.** `labonair-keymap-ui::keystroke::to_binding_string` emits `cmd-shift-p` in `normalize_single_keystroke` order (ctrl, alt, shift, cmd) so it round-trips through `Keystroke::parse`. Lone-modifier taps (`key == "cmd"`) are dropped during capture.
- **`App::prompt_for_paths(PathPromptOptions)`** (GPUI 0.2.2) returns a oneshot receiver; call it through `Context`'s `Deref` to `App` (resolving through `BorrowMut<App>` is ambiguous).
- **`bool::then_some` evaluates eagerly.** `(contexts.len() == 1).then_some(contexts[0])` panicked for an empty slice; use `first().copied().filter(..)`.
- **`Option<&Path>::cloned()` does not exist** for `WorkspaceIdentity::project_root()`; use `map(Path::to_path_buf)`.
- Stand-alone element views reaching into another view: a chrome view may call `workspace.update(cx, |w, cx| w.render_*(cx))` inside its own `render` (titlebar does this for `render_tab_bar`).
- Preview layers (app theme, icon theme) are separate transient, non-persisted slots in `ThemeStore`; `icon_theme()` resolves the preview before the active id, so already-rendering consumers (Explorer) pick it up with no second registry. Each palette page emits its own preview events so switching pages cannot leave another preview active.
- Background image layers must be added before their content in the element tree; appended after it they composite over the UI on every redraw.
- `Window` render must not load or sync state (see Settings). Do not write project-settings I/O or notifications from `Workspace::render`.
- **GPUI resolves exactly one font family name, and an unknown one is not an error.** `TextSystem::resolve_font` silently walks its own fallback list, whose first entry `.ZedMono` is Lilex. A CSS stack (`"Inter Variable", sans-serif`) or `font_family("monospace")` therefore renders in an unrelated monospace font at every weight. Resolve stacks once with `labonair-theme-tokens::typography::resolve` against the `FontCatalog` (ADR 0010); use `code_font(cx)` instead of `"monospace"`.
- **GPUI's macOS text system selects faces, not variable-font axes.** A bundled variable font renders every weight as its default instance, so ship static instances (Inter: Regular/Medium/SemiBold/Bold + italics, family `Inter`). Weights a family lacks snap to the nearest face (JetBrains Mono has no SemiBold: 600 and 700 both resolve to Bold).
- **`gpui::TestAppContext` uses a no-op text system** (`all_font_names()` is empty, every font resolves to the same id), so unit tests cannot prove that a family or weight resolves. Check that on the real platform text system (a throwaway `Application::run` example calling `init_fonts` + `resolve_font`/`get_font_for_id`), as was done for ADR 0010.
- **Text sizes and fonts reach views only through the typography helpers.** `ui_text(cx, px_at_13)`/`Palette::text` for sizes, `themed_root` for window roots, `code_font(cx)` for code-like chrome text; `crates/shell/tests/typography_guard.rs` fails on `.text_size(px(<n>))`, `.text_xs()…`, and `font_family("mono…")` outside the ui-kit. Inside a `move` closure that outlives `render`, hoist the size (`let size = ui_text(cx, 9.5);`) or use `Palette::text` — `cx` cannot be captured.

## Terminal and alacritty_terminal

- **Do not size a new PTY from `window.viewport_size()`.** That includes shell chrome. Keep the initial 80x24 grid until the terminal canvas reports its own bounds, then resize once; otherwise there is a startup redraw burst and flicker.
- **First terminal in an empty Space inherited the previous Space's cwd.** `Workspace::apply_space_switch` now clears the active tab when the destination has none, and cwd/render lookups ignore tabs outside the active Space.
- **Project identity is never derived from a terminal cwd.** `WorkspaceContext` starts standalone and becomes `Project` only via an explicit `WorkspaceTransition::OpenProject { root }`. Explorer and Git roots resolve the explicit project root first; only standalone workspaces fall back to the active terminal cwd (Explorer may then use home; Git stays unscoped).
- **alacritty_terminal 0.24.2 APIs used:** `Term::set_options(Config)` re-tunes scrollback (`grid.update_history`), `default_cursor_style` and `semantic_escape_chars` live; `Term::cursor_style() -> CursorStyle { shape, blinking }` (respects DECSCUSR); `Selection::new(SelectionType::Semantic, point, side)` + `include_all()` for word selection (double-click, `click_count >= 2`).
- **Blinking cursor is renderer-side.** `RenderableCursor` carries `blinking`; `AlacEvent::CursorBlinkingChange` is ignored. `TerminalView` drives a blink task from `terminalCursorBlinkInterval`, holds the cursor solid for one interval after key/output, blinks only while focused.
- **Settings must be pushed into live panes.** `Workspace::reapply_terminal_settings` (from the shell's `SettingsStore` observer) calls `apply_runtime_config` on each pane and `cx.notify()`s each `TerminalView`; without an observer, `terminalOpacity` only changed on the next unrelated repaint, and scrollback/cursor style were spawn-only. Wheel step is multiplied by `terminalScrollSensitivity` (x5 with `terminalFastScrollModifier`); `confirmCloseTerminalTab` gates closing a running local pane; line height/weight flow through `theme_ui::font_overrides_from_settings`.
- **A tab bar in the sidebar** (`tabsLocation == "sidebar"`) is `TabsPanel` (`crates/workspace/src/tabs_panel.rs`) owned by Workspace: `init_docks` auto-places it only if a persisted layout had it; otherwise `Workspace::sync_tabs_in_sidebar` decides, called after `init_docks` and from a `SettingsStore` observer in `shell/src/bootstrap.rs` (no-op when dock membership already matches). Tab rows use `render_tab(sidebar: true)` with click-anchored menus. There is no titlebar in this mode (ADR 0002): the `Titlebar` entity renders only the menu button and must be mounted in exactly one place per frame (sidebar footer while `tabs_panel_visible`, else the window-corner inset).

## Editor and Vim

- **Editor `Revision` values restart per loaded buffer.** `(path, revision)` is not a global identity; a reload or different buffer can repeat a revision number. Re-apply each typed buffer-change event or add an independent buffer generation to any dedupe key.
- **Normalize the font stack:** pass only the first family to GPUI while keeping the theme fallback chain (a separate rendering issue from the zero-height bug).
- **Local Vim gaps (as of 2026-10-11, `crates/editor/src/vim.rs`):** `toggle_case` keeps only the first char of an expanding case mapping (`ß` becomes `S`, not `SS`) and works from cursor/count only, not on a Visual selection; uppercase `C` deletes to line end without applying a pending count and without copying to the register.

## Settings and keymap

- **Keep project-settings loading out of render.** Project settings sync from the typed `WorkspaceTransition` boundary and the explicit refresh command only; rejected-key notifications are deduplicated there. The pure `WorkspaceContext` owns transition mutation and no-op detection.
- **Project settings are keyed by explicit workspace identity**, never by the active terminal cwd.
- **Removed areas stay removed.** The `personalization` wire type and the pre-v2 settings migrator were deleted; never add them back to `SettingsContent` or the schema. Removed fields (e.g. `notify_on_errors`) are ignored on deserialize and reported as unknown-key warnings.
- **Settings navigation:** removing `Themes`/`Hosts`/`Shortcuts` from `AREAS` also required removing their panes, registry rows and deep-link tests; later the Hosts page returned as a full Settings page (see ADR 0003).
- **`OpenShortcuts` compatibility:** the old `settings::OpenShortcuts` action name maps to `OpenKeymapJson`, preserving old user keymap files without a second Shortcuts surface.
- **Command metadata is shared.** `labonair-commands-core` holds the UI-free identity, descriptor, argument and error types. `labonair-commands::Commands` owns each descriptor and handler and resolves built-in and runtime names with `descriptor_by_name`; owner crates define open `CommandId` values next to their commands. `CommandId` and `CommandSubmenu` are string newtypes; constant patterns on them are not exhaustive, so always add `_`. Keymap core must not depend on GPUI (`KeybindDisplay` stays in the palette crate). The workspace empty-state hint shows the registered Command Palette binding (`⌘P`).
- **`jsonc-parser` 0.23** exposes byte ranges on AST nodes (`parse_to_ast`, `Ranged`); `keymap::file::remove_user_binding_override` uses them for a surgical text edit (delete property span plus one adjacent comma, drop an emptied block), re-parses, and returns `Err` rather than write a file that would not round-trip. `parse_to_serde_value` has no ranges (validation only).

## Composition and ownership

- **Typed events instead of shell hooks.** `Workspace` emits `WorkspaceEvent::OpenHosts`; the shell subscribes and opens the Hosts palette page. Re-export new event types from `crates/shell/src/shell.rs` (the composition-root boundary) or the shell cannot name them. Titlebar likewise emits `TitlebarEvent`; bootstrap delegates.
- **Host contracts instead of owner entities.** `Workspace`/`TerminalView` hold `labonair_background_host::BackgroundHost` (layer callback plus a `BackgroundPulse` entity the background crate bumps on store notify), `LayerScope` lives in that leaf crate and is re-exported by `labonair-background`. Explorer holds `labonair_explorer_host::ExplorerHost` (four callbacks) and the composition root calls `ExplorerView::notify_active_file_changed` from the workspace observer; `DraggedPaths`, `quote_paths`, `shell_quote`, `is_previewable`, `PREVIEW_EXTENSIONS` live in `labonair-explorer-host`.
- **Persistence moves with UI state.** A capability's store and its persistence module belong to the same crate (`labonair-background` took both); a split owner keeps the old facade alive.
- **Share one `SecretsState`.** `AppInner.secrets` is an `Arc<SecretsState>`; a second instance would split the cache and give inconsistent reads. `labonair-persistence::Database` is `Clone` (`Arc<Mutex<_>>`), so panels receive the handle directly. `AppInner::snippet_run` is an `Arc` so the injected SSH executor and cancellation share one run registry.
- **One error surface.** Operation errors go to the statusbar notification registry (structured, neutral summary, expandable details, source id, dedupe key). Immediate-decision prompts stay modal: transfer conflict/file error, SFTP permission validation, editor external-change. `labonair-notifications-core` is UI-free; `labonair-notifications` adapts it and owns the statusbar item and dropdown (history, read state, unread badge from read state). Status items consumed by `labonair-panel` must not depend back on notifications; constructing entities in that module needs `gpui::AppContext` imported.
- **Registration signatures.** Metadata-only command composition passes `None` for owner entities that only exist at runtime (Hosts, Workspace); name complex callback types (`OpenRawHandler`) to satisfy `clippy::type_complexity`; workspace-owned commands have no shell fallback in the metadata-only registry.
- **Transfers wire format.** `TransferStatus` needs `#[serde(rename_all = "snake_case")]`; without it worker payloads like `"status": "running"` fail to decode even though everything compiles (regression test in `labonair-transfers`).

## SSH, SFTP, transfers

- **SFTP must not own host authentication.** SSH creates the authenticated session; SFTP receives an opaque `SftpSessionHandle` (`SftpSessionService` / `SftpBrowserService`) and exposes only remote filesystem operations.
- **Close SSH when SFTP subsystem setup fails**, otherwise the authenticated session stays registered; normal tab retirement closes the SFTP handle before disconnecting SSH.
- **Snippet execution:** local runs use `labonair_snippets::exec` (`LocalRunRegistry`, `LocalRunEvent`); SSH runs go through the `SshCommandExecutor` trait with `SnippetRunEvent`s.
- **Host and credential secrets** are resolved at the composition boundary; the `Host` read model must never contain secrets (store test enforces it).

- **SSH sessions cannot rely on `env` channel requests for `COLORTERM`.** `sshd` only accepts variables listed in `AcceptEnv`, so `COLORTERM=truecolor` is exported by the bootstrap script typed into the remote shell (`ssh-transport/src/shell_integration.rs`) while `TERM=xterm-256color` travels in the PTY request. Programs started before the bootstrap runs (e.g. a remote `ForceCommand`) may not see `COLORTERM`.

## Build, test, toolchain

- **Metal Toolchain is required** to compile GPUI on macOS: `xcodebuild -downloadComponent MetalToolchain`. In a sandbox, GPUI checks also fail when Metal compilation cannot write Clang modules to the user's compiler cache; allow that cache path. Pure SSH/SFTP/logic crates compile without it.
- **Sandboxed `cargo test --workspace` failures that are environmental:** the AI end-to-end SSE test (`client::tests::end_to_end_streams_openai_sse_over_http`) binds a local listener (`Operation not permitted`), and the Settings file-watcher test needs file-event permission. Rerun them with loopback/FS permission.
- **Interrupted parallel rebuild after `cargo clean`** (e.g. during low disk) can leave stale artifact locks and misleading `syn`/`serde` errors. Stop only the stale build PIDs, recreate the regenerable target dir, rerun serially.
- **Clippy runs with `-D warnings`** (`scripts/check.sh`); the crate graph is enforced by `scripts/check-crate-deps.sh` against `scripts/crate-graph.toml` and must stay acyclic.
- **Cross-crate API breaks compile fine but fail at runtime** when wire attributes are lost (see transfers); add decoder regression tests for serialized contracts.

## Native launch and screenshots

- **Never launch through the shared display name.** `open -a Labonair` can resolve the legacy Tauri app. Use `cargo run -p labonair` or the absolute path of the Rust bundle/binary; the native bundle id is `com.labonair.rust` (the legacy app used `com.labonair.app`).
- **Reliable macOS launch form is `open -n -W <absolute .app path>`** (LaunchServices). Launching the executable directly can initialize AppKit without a visible window, and in one runner aborted after about a second with `Abort trap: 6` in `NSApplication`/`_RegisterApplication`. The smoke launch check therefore resolves the exact new Rust PID, checks it with `ps` at both ends of the 5 s interval, and kills that PID. From a restricted shell `open` can fail with LaunchServices error `-10827`; do not accept such runs as GUI evidence.
- **`scripts/screenshot.sh` fails closed:** it resolves the exact Rust process PID, filters CoreGraphics windows by it (layer 0), and refuses when none matches; there is no full-display fallback, and the legacy app is never a valid target. It also validates the command path of the PID against `target/debug/labonair` and the packaged bundle executable, so launch by absolute path or `cargo run -p labonair`; a `./target/debug/labonair` launch produces `$REPO_ROOT/./target/...` and was rejected before normalization was added.
- **`screencapture` needs Screen Recording permission** for the runner; without it the window is found but capture is denied. Keep the visual matrix `Pending` and never substitute a screenshot of another application.
- In some sessions the desktop exposes no Labonair window at all (only another app's); a visual check cannot be marked passed from such an environment.

## SSH forwards and jump hosts

- **tokio `start_paused` auto-advances the clock during real I/O** (sockets, spawned blocking work), so timing tests that mix paused time with real connections are flaky. Use real short timeouts for tests that touch sockets; keep `start_paused` for pure timer logic.
- **`sed -i` on macOS** treats the next argument as a backup suffix and can leave `*-E` backup files behind (`sed -i -E ...`). Use `sed -i '' -E` or edit with a proper tool, and check `git status` for stray files.
- **russh `forwarded-tcpip` dispatch** is keyed by the (address, port) the server reports; a `listen_port = 0` request returns a server-assigned port and some servers report a different address string. The handler falls back to the only registered forward when exactly one matches the port.
- **Jump hop `Handle`s must outlive the final stream.** Dropping an intermediate session closes the `direct-tcpip` channel the next hop runs over; `ChainedStream` owns every hop handle together with the final stream.
- **Hop session ids end in `_jumpN`** (`hop_session_id`). Strip the suffix with `split_hop_session_id` before looking up a tab or connection by session id, or hop events miss their tab.

## gpui-component typography

- **`gpui_component::Theme` carries its own `font_family` / `mono_font_family` / `font_size`** (defaults `.SystemUIFont`, Menlo, 16 px). `Root`, `Tooltip`, input search/context popovers and the dialog/notification layers read them directly and render outside `themed_root`, so they ignored the typography settings. `sync_gpui_component_theme` mirrors the Ui family into `font_family` and the Editor spec into `mono_*`. `font_size` stays untouched: `Root` turns it into the window rem size (ADR 0010 §7), so tooltips keep the default 16 px text.

## GPUI key dispatch, contexts and pending chords

- **Binding precedence is context depth, then registration order** (`vendor/gpui/src/keymap.rs`). A binding without a context counts as the deepest, so a flag on the window root's key context cannot take precedence over view or global bindings, and nothing swallows unbound keys. Key modes therefore resolve in `App::intercept_keystrokes` against private `gpui::Keymap`s.
- **A pending chord lives in the window** (`Window::pending_input_keystrokes`, `Context::observe_pending_input`): while a longer binding can match, the key is held for 1 s, then replayed. Replayed keys do not pass interceptors. Interceptors run before the new stroke is taken, so `has_pending_keystrokes` is true there during a chord.
- **`stop_propagation` in an interceptor prevents actions, bubble key listeners and text input.** Releasing a lone modifier is dispatched as a keystroke named after it.
- **A status item that was not drawn is not invalidated by `notify`;** call `refresh_windows` when it may become non-empty.

## GPUI pointer motion and popups

- **A ui-kit menu's dismiss backdrop does not block the window.** `context_menu` / `popover_menu` backdrops are laid out relative to the (possibly tiny) opener, and only the card occludes, so `on_mouse_move` on views elsewhere still fires while a menu is open. Code that must stand still then asks `labonair_ui_kit::take_popup_on_screen`: popups paint a marker whose `window.on_mouse_event` capture listener lives exactly as long as the popup and runs before bubble-phase `on_mouse_move` handlers.
- **`Hitbox::is_hovered` honours `occlude`, and file drops arrive as `MouseMove` with `pressed_button: Some(Left)` plus an active drag** (`vendor/gpui/src/window.rs`).

## Outgoing file drags

- **`Window::start_file_drag` reads `[NSApp currentEvent]`:** AppKit needs a mouse-down/drag event, so call it from a mouse-down or mouse-move handler, not from a deferred task (`NoMouseEvent`). The window lock must not be held across `beginDraggingSessionWithItems`; the session may call back into the view.
- **`NSFilePromiseProvider` holds its delegate weakly:** the delegate is kept alive through `userInfo`. Without a delegate-provided `NSOperationQueue` the write callback would run on the main queue and block the UI.
- **`vendor/gpui` is outside the workspace, so `cargo test -p gpui` does not run;** the pure `file_drag.rs` tests compile standalone (needs only `thiserror`).
