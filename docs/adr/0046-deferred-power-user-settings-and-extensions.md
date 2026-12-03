# 0046 — Deferred power-user settings and extensions

## Status

Accepted

## Context

The 2026-12-02 power-user specification groups eight substantial terminal,
theme, updater, and workspace changes under WP10, three platform/product
changes under WP10 P3, and a new third-party Lua extension system under WP11.
An audit of the current code shows that these are not isolated settings rows:
most require new owner contracts, rendering/input pipelines, or platform
services that the current product does not expose. Implementing only the
settings fields would publish nonfunctional configuration and create a false
contract.

## Decision

Defer WP10.1 through WP10.11 and WP11. Do not add placeholder settings or UI.
Reopen each item only with the owner contract and acceptance evidence below:

- **WP10.1 link policy:** terminal OSC 8 metadata is parsed by the emulator,
  but `RenderableCell` drops the hyperlink and the terminal view has no link
  hit-testing/click dispatch. Add a typed link target, cell hit testing,
  scheme policy, trusted-link lifecycle, and a Notifications confirmation
  before exposing policy settings.
- **WP10.2 SSH agent selection:** SSH requests currently pass `auth_sock: None`;
  Detached mode uses per-connection socket forwarding under ADR 0024. A custom
  socket setting alone would not select the agent through the detached proxy
  or provide the requested key-count status. Reopen after both App and Detached
  transports expose an owner-scoped selection contract and asynchronous status.
- **WP10.3 character spacing and style faces:** terminal rendering batches text
  into style runs, but there is no per-face bold/italic font resolver or
  cell-width contract for character spacing. Reopen with shaping, fallback,
  metrics, synthetic-style, and terminal-grid tests designed together.
- **WP10.4 selection colors and copy animation:** selection is represented as
  rectangular cell spans painted by the terminal view; there is no selection
  style owner or copy-completion animation lifecycle. Reopen with renderer and
  clipboard event contracts and contrast/accessibility checks.
- **WP10.5 smooth pixel scrolling:** the emulator and viewport use integer
  scroll rows. Fractional offsets would affect viewport mapping, selection,
  mouse hit testing, snapshots, and terminal resize behavior. Reopen after a
  fractional viewport contract exists in terminal-core and both local/hosted
  render paths.
- **WP10.6 extended theme palette/import:** the terminal color contract carries
  the 16 ANSI colors. 256-color support requires a versioned theme schema and
  a consistent theme-to-emulator path; Ghostty/iTerm import also needs bounded
  parsing, validation, and an owner-managed import/write flow. Reopen with the
  Theme owner, not Settings, owning that format and migration.
- **WP10.7 updater channel/automatic install:** the updater consumes one signed
  latest manifest and exposes a user-triggered install flow. Channel selection
  changes manifest selection and automatic install changes trust, startup,
  rollback, and consent behavior. Reopen with signed channel metadata,
  downgrade/rollback policy, and a user-visible confirmation contract.
- **WP10.8 pane header behavior:** pane bars are controls and drag sources, not
  decorative headers. Hiding them changes discoverability, split/close access,
  keyboard focus, and pane-drag hit testing. Reopen after alternate accessible
  action access and drag geometry are designed.
- **WP10.9 Quick terminal:** a global hotkey, edge-pinned window, screen-sharing
  privacy, focus-loss behavior, and geometry require a platform window service
  and a dedicated ADR. There is no cross-platform transient-window owner.
- **WP10.10 macOS launch/Dock behavior:** the requested icon, menu-bar-only
  mode, launch visibility, and client label are macOS-specific. This Linux
  workspace cannot verify Dock activation, app lifecycle, or screen-sharing
  behavior; reopen on a macOS host with a native acceptance matrix.
- **WP10.11 developer mode:** there is no experimental-feature registry or
  owner declaration for flags. A global switch would have no defined consumer
  behavior. Reopen after owners define experimental flags and safe-mode policy.
- **WP11 Lua extensions:** `labonair-scripting` intentionally evaluates one
  user `init.lua` on an isolated worker, but it has no extension manifest/store,
  permission membrane, unloadable contribution leases, or per-extension Lua
  sandbox. The requested `exec`, filesystem, terminal, events, notification,
  and UI permissions form a new security boundary. Do not reuse the init.lua
  worker as an extension sandbox. Reopen only after an extensions owner, threat
  model, local package validation, permission consent/re-consent, and clean
  registry-unload contract are designed in a superseding decision.

The existing idea in `docs/ideas/extensions-system.md` remains exploratory; its
data-only phase plan does not satisfy WP11's requested executable Lua
extensions and permission model.

## Consequences

- WP10 and WP11 have no new settings keys, formats, palette commands, or
  runtime behavior in this change batch.
- The progress matrix records each item as deferred and points to its concrete
  re-entry condition here.
- macOS-only work remains unverified until a macOS host is available. The
  terminal/theme/updater work is deferred because the required contracts are
  absent, not because of the operating system.
