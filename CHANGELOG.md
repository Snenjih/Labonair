# Changelog

All notable changes to **Labonair-rust** — the pure-Rust / GPUI hard fork of
Labonair. Format follows [Keep a Changelog](https://keepachangelog.com/);
versions follow [SemVer](https://semver.org/).

## [Unreleased]

### Removed
- **Path-bookmarks feature (T12-003) — removed wholesale.** Deleted the
  model + `bookmarks.json` persistence (the former backend compatibility
  module),
  the `BookmarksView` overlay + `BookmarkEvent` (`labonair-panel-explorer`), the
  bookmarks statusbar item, the `bookmarks::Open` command / `Cmd+Shift+O`
  (`Ctrl+Shift+O`) binding, the Explorer "Bookmark Path" context-menu entry, and
  the seven `bookmarks*` workspace settings (schema, defaults, project
  overrides, v1→v2 migration). The statusbar-item id migration now drops a
  persisted `bookmarks` placement instead of carrying it over. An existing
  `bookmarks.json` on disk is left untouched (inert). The `IconName::Bookmark`
  glyph is kept — the hosts panel reuses it for the "pin to top" marker.

### Added
- **Power-user platform.** Added a public automation event catalog, opt-in same-user Unix control protocol, headless `labonair` CLI with offline settings validation, and a confirmed palette action for linking the bundled executable into a user-owned PATH directory. Luau `init.lua` supports transactional settings/keymaps, palette actions, catalog events, cancellable timers, a safe-mode recovery command, `lab.invoke`, argv-only `lab.exec`, and bounded `lab.fs` helpers. Pane/tab handles and Space listing are available; UI prompts, function-valued bindings, dynamic status items, and layout construction are deferred by ADR 0048; see [CLI](docs/cli.md) and [scripting](docs/scripting.md).
- **Agent and program resume support.** Added authenticated OSC 7577 reporting for local PTYs, private detached-host report records, trust evaluation, `labonair resume` inspection/reporting and `resume wrap`, plus managed Claude Code/Codex skill setup. Safe restore launch, app-host report lifecycle, full record management, and agent hooks remain deferred by ADR 0044; later power-user settings and Lua extensions are deferred by ADR 0046.
- **DiffView rewrite.** The workspace diff is now one scrolling
  multi-file document instead of a one-file rail: per-file headers (fold,
  stage checkbox, file icon, name, directory, `+N −M`, open file), line-number
  gutters, row tints with word diff, staged (hollow) vs unstaged (filled) hunks,
  hover hunk controls (Stage / Unstage / two-step Restore), a toolbar with the
  diff stat, previous/next hunk, Stage / Unstage and go to next, Stage All /
  Unstage All, Commit, and a Unified / Split switch. Split pads aligned rows,
  falls back to unified below `editorMinimumSplitDiffWidth` columns, and the
  choice persists as `editorDiffViewStyle` (new settings, shown in Settings ›
  Editor). The presentation model is `labonair_editor::diff_document`;
  the behavior spec is `docs/parity/diff-view-spec.md`.
- **SFTP browser rework.**
  - Each pane now shows a `LOCAL` / `REMOTE · <host>` label with a live item
    count, a two-row toolbar (up · address · search · refresh · hidden ·
    remote-only `>_ Term`), and a sticky metadata column-header row.
  - Column headers are drag-reorderable (persisted) and have right-edge
    resize grips; the visible set + order is also editable in
    **Settings → File Manager → SFTP browser** (checkbox + ↑/↓ list). New
    `fileManager` settings: `sftpShowHiddenFiles`, `sftpShowUpFolder`,
    `sftpZebraStriping`, `sftpRelativeTimes`, `sftpColumns` (backed by
    `SftpBrowserSettings`, applied live via a `SettingsStore` observer). The
    four v1 `sftpColumn*` booleans migrate into `sftpColumns`.
  - Columns: Size, Last modified, Created (local birth-time; `—` over SFTP),
    Permissions, Type (extension). Timestamps render relative (`13d ago`) by
    default.
  - Alternating "zebra" row backgrounds; a synthetic `..` row at the top of
    every non-root directory (single click walks up); italic symlink names;
    file icons resolved through the active icon theme at the same size as the
    sidebar Explorer.
  - Inline name-filter box (toolbar search), `Copy Name` context-menu entry,
    and a directional drop-target tint on the receiving pane during a
    cross-pane drag.
  - `>_ Term` on the remote pane opens an SSH terminal tab for the host
    (`SftpEvent::OpenRemoteTerminal`).
- **Auto-updater — macOS (T15-005).**
  - `labonair-updater` gained `fetch_manifest` / `download_update`
    (streamed, with progress) / `verify_update` (minisign Ed25519, pre-hashed —
    empty key or signature is a hard failure) / `apply_macos_update` (atomic
    `.app` swap with rollback) / `relaunch`, plus a 6 h auto-check backoff.
  - `labonair-updater-ui::UpdaterView` — native GPUI update dialog
    (available / downloading + progress / ready), a startup background check
    gated on the `checkForUpdates` preference, and a **Check for Updates…**
    entry in the app menu and the command palette. Failures surface in the
    statusbar notification dropdown.
  - `scripts/package-macos.sh` now emits `Labonair_<version>_<arch>.app.tar.gz`
    + a filled `latest.json`, signing the tarball with minisign when
    `LABONAIR_UPDATER_KEY` is set; `.github/workflows/release.yml` uploads both.
  - Decision (Sparkle vs. custom) and signing setup documented in
    `docs/RELEASE.md`.
- **Packaging & release foundation (T15-004).**
  - `scripts/package-macos.sh` — assembles a self-contained `Labonair.app`
    from a `--release` build (`Info.plist`, `AppIcon.icns`, version from
    `crates/app/Cargo.toml`), with opt-in code signing (hardened runtime +
    entitlements), `.dmg` creation and `notarytool` notarization.
  - `packaging/macos/` — `Info.plist` template, `Labonair.entitlements`,
    app icon.
  - `labonair-updater` — predecessor-compatible `latest.json` manifest types,
    platform target key, and a dependency-free `SemVer` version check
    (`UpdateManifest::available()`). Endpoint:
    `github.com/Snenjih/Labonair-rust/releases/latest/download/latest.json`.
    (Download/verify/apply + UI is T15-005.)
  - `scripts/smoke-test.sh` + `crates/app/tests/smoke.rs` — end-to-end release
    verification: build bundle, structurally validate it, then exercise native
    application initialization, a real PTY shell round-trip, and the update
    check.
  - `docs/RELEASE.md` — build/sign/notarize procedure, artifacts, Linux
    perspective, known limitations vs. the original app.
  - `docs/LICENSES.md` — full dependency-tree license audit (result: clear;
    GPUI 0.2.2 is Apache-2.0, no strong-copyleft dependency).

### Known limitations vs. the original app
- No in-app web/URL preview (GPUI has no WebView) — native markdown +
  "open in browser" instead.
- macOS / Linux only, no Windows.
- Auto-update is macOS-only; Linux update path is still TODO.
- No packaged Linux release yet (builds from source).
