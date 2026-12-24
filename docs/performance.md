# Performance

Related: [`architecture.md`](architecture.md), [`testing.md`](testing.md), [`design-system.md`](design-system.md) (Motion).

Performance is the motive of the port. The GPUI-native architecture (no WebView, no IPC, no JSON round-trips) removes the structural overhead of a WebView-based stack; this document holds the target budgets, the measurement method, the regression checklist, and the hot-path guards already in the code. It is measure-first and adds no speculative micro-optimization. There are no benchmark targets in the workspace; every budget below is a **target, not a measured claim**. Nothing is `Verified` until a reproducible release-build measurement is recorded on a macOS host with a graphical session (CI/container runners have no display server and cannot produce credible GPU, frame-time, or RSS numbers).

## 1. Budgets (macOS Apple Silicon, release build)

| Area | Target | State |
|---|---|---|
| Cold start to visible window | < 400 ms | Pending native measurement. |
| Start to interactive (first terminal keypress echoes) | < 700 ms | Pending native measurement. |
| Idle RSS, one tab | < 150 MB | Pending native measurement. |
| Terminal output | No visible hitch at 200k lines; bounded scrollback (`terminal.terminalScrollback`, default 5000) | Source guards exist; native workload pending. |
| Large lists | 5k-row Explorer/SFTP/Git-Graph stay virtualized and scroll at display refresh rate; directory enumeration is measured separately | Source guards exist; native workload pending. |
| Git status | One poll per interval (2 s local, scaled for remote), no overlap, skipped without a repo root | Source guard and tests; runtime measurement pending. |
| Command-palette search | Smart rank of a synthetic 500-document catalog: p50 97 µs / p95 170 µs, 200 query samples, release profile; MacBook Air Apple M4 (Mac16,13), macOS 26.7.1, Rust 1.95.0, measured 2026-11-29 | Measured with `smart_search::tests::benchmark_500_documents`; fixed exact, multi-token, acronym, and typo queries; the 4 ms p95 target is met. |
| UI foreground | No filesystem, process, network, or database blocking on the GPUI thread, except the known spots listed in [architecture.md](architecture.md) §8 (pane creation, per-pane SSH restore list) | Code review and async boundaries; profiler evidence pending. |

Reference for a WebView-based build: a multi-hundred-ms cold start and roughly 250-400 MB idle with one webview; any Rust number materially worse is a regression to investigate.

## 2. Measurement method

Use `cargo run --release -p labonair` (or the packaged bundle, see [`testing.md`](testing.md)); record results with the machine and date in the task handoff.

| Metric | How to measure |
|---|---|
| Cold start to window visible | Wall-clock from process spawn to first paint (`tracing` `info!("Labonair-rust starting")` to first `render`). |
| Start to interactive | First keypress in a terminal echoes. |
| Idle RSS | `footprint` / Activity Monitor, one Home tab, 30 s after launch. |
| RSS, 6 terminals + 3 editors | Same, after opening them and running `yes \| head -c 5M` in one. |
| Terminal throughput | `time seq 1 200000` in a pane; watch for frame hitching. |
| Large-list scroll | Explorer on a 5k-entry dir, SFTP on a large remote dir, Git-Graph on a 5k-commit repo; flick-scroll and look for dropped frames. |
| Git status cadence | `RUST_LOG=labonair=debug`; one `git_get_workspace_state` per interval, no pile-up. |

### Render-path tracing

The render path is instrumented through the opt-in `labonair::perf` tracing target (normal runs do not enable it):

```sh
RUST_LOG=labonair::perf=trace cargo run -p labonair
```

Every core render emits a `render` span with a `view` field (`shell`, `titlebar`, `workspace`, `status_bar`, and the Explorer, SCM, Git Graph, Snippets panels); the target also covers `settings_recompute` and `active_theme_recompute`. Empty deferred Workspace queues are skipped without `mem::take`.

| Scenario | Expected renders | Capture |
|---|---|---|
| Idle, unfocused terminal, 10 s (cursor blink and PTY output off) | 0 spans after initial paint | trace on a graphical macOS host |
| Tab switch | Workspace and the changed tab child; shell at most two paints | trace spans + `heaptrack`/`dhat` |
| Terminal typing | Terminal child only; no shell render | trace spans + allocation sample |
| Panel toggle / split resize | Workspace and the affected dock/panel only | trace spans |
| Settings field change | Settings recompute, active theme only if relevant, affected view | trace spans |

Views without a cached style re-render on every window draw, so the shell, Workspace and status bar spans appear on every draw, not only when their state changed. Read the "Expected renders" column as the views that were invalidated and use the per-view diagnostics below to tell them apart.

### Per-view render diagnostics

GPUI draws one scene per window (one `CAMetalLayer`) and re-renders every view without a cached style on each draw, so there is no frame rate per area. The measurable unit is the `render` call of a view. Turn the diagnostics on from the palette (`Toggle: Render Diagnostics Overlay`, `Toggle: Repaint Flash`) or with `workspace.renderDiagnosticsOverlay` / `workspace.renderDiagnosticsFlash` ([ADR 0023](adr/0023-render-diagnostics.md)); both are off by default and cost one global lookup per render while off.

| Column | Meaning |
|---|---|
| Render/s | `render` calls in the last second. Close to the draw rate for every view, because a draw re-renders all uncached views; the overlay's own refresh timer adds a few per second. |
| Invalid/s | Renders of a view that was invalidated (`notify` on it or a descendant) since the previous frame. This is the column that points at the cause: the changed leaf and its ancestors count, siblings do not. |
| Last ms, Avg ms | Duration of the view's `render` body (last render, and mean over the window). Layout, paint and GPU time are not included. |

Probed views: `shell`, `titlebar`, `workspace`, `status_bar`, `explorer_panel`, `scm_panel`, `git_graph_panel`, `snippets_panel`, `terminal`, `editor`. The repaint flash tints a view for 300 ms after it was invalidated; the shell and titlebar are measured but do not flash. To find what keeps repainting an idle window, turn the overlay on, leave the window alone and read which `Invalid/s` stays above zero. Use the Metal HUD for frame rate, GPU time and memory: `MTL_HUD_ENABLED=1 scripts/dev.sh`.

The graphical sign-off is still open: run the above on macOS, attach traces plus `dhat`/`heaptrack` samples for tab switch and terminal typing, and replace the pending states with measured milliseconds and peak bytes.

## 3. Manual regression checklist (before a release)

- [ ] Cold start feels instant (side by side with the reference if possible); typing into a fresh local terminal right after launch has no lag.
- [ ] `seq 1 200000` in a pane: scrollback stays smooth and memory settles afterwards (buffer bounded).
- [ ] Open/close about 20 terminal and editor tabs in a loop: RSS returns close to baseline (sessions and pane maps dropped on close).
- [ ] Explorer and SFTP on a large directory: smooth scroll, bounded virtualized rows; directory-load latency recorded separately from first paint.
- [ ] Git-Graph on a large repo: only visible rows render. Git panel: with `RUST_LOG=labonair=debug` the poll cadence holds and leaving a repo stops useful work.
- [ ] Retina: 1x and 2x displays render crisp text; drag a window between displays with different scale factors.
- [ ] `appearance.animations = reduced` / `off` collapse animations per [`design-system.md`](design-system.md) Motion.

## 4. Hot-path guards (in the code)

- **Terminal PTY.** A bounded queue with coalesced wakeups; views wait for session notifications instead of a 16 ms poll (`crates/terminal-core/src/session.rs`, `crates/workspace/src/views/terminal.rs`). PTY bytes are copied into the agent broadcast tap only while an agent subscriber exists.
- **Terminal search.** Marks its scrollback index dirty while output arrives; navigation refreshes at once, render-time highlight refresh is rate limited (`crates/terminal-core/src/engine.rs`).
- **Settings.** UI writes commit in memory and are serialized on one FIFO writer thread, flushed at shutdown; watcher reads, JSONC parsing, schema validation, and project filtering run on the background executor, and only applying the parsed layer reaches the GPUI thread (`crates/settings/src/store.rs`, `watch.rs`; `crates/settings-ui/src/view.rs`).
- **Editor.** Display layouts and document symbols are cached by buffer revision and relevant configuration; repaints copy only visible rows (`crates/editor/src/display.rs`, `crates/editor-ui/src/editor.rs`).
- **Session.** Session capture (tabs, pane trees, identity) reads workspace state on the GPUI thread (`snapshot_tab` in `crates/workspace/src/session_io.rs`); scrollback compression and file I/O run on the background executor, and periodic window-geometry saves are throttled and run off the GPUI thread (`crates/shell/src/app_shell.rs`). Quit and window close are the bounded exceptions: the final shared-Workspace sync and lease release block the GPUI thread for at most `QUIT_SYNC_TIMEOUT` (500 ms, `crates/workspace/src/shared_workspace.rs`); on timeout a warning is logged, quit continues, and the server releases the lease when the connection closes. The quit finalizer (`finalize_quit` in `crates/shell/src/bootstrap.rs`) also writes the window geometry and flushes queued settings writes synchronously. "Quit and Stop All Sessions" bounds its scrollback save (2 s) and its host stop (3 s, `HostControl`), logs a timeout, and quits anyway (`crates/workspace/src/host_sessions.rs`). Workspace metadata is batched and shell metadata read under one session access (`crates/workspace/src/workspace.rs`).
- **Lists.** Explorer: a `generation` counter discards stale async directory reads, with lazy expansion (`crates/panel-explorer/src/panel_explorer.rs`). SFTP and Git-Graph rows use `uniform_list` so only visible rows build elements; remote listing is async (`crates/sftp-ui/src/view.rs`, `crates/panel-git-graph/src/panel_git_graph.rs`).
- **Git status poll.** Refresh guards prevent overlap and stale results (`crates/panel-scm/src/panel_scm.rs`, 2 s local interval).
- **Startup.** Backend workers start through `Composition::spawn_workers` and the window opens without waiting on them; fonts are registered once (`crates/theme/src/fonts.rs`).
- **AI.** The frontend is parked; backend streaming remains for the rebuild.

Deferred (need a profiler and a real workload): streaming/paging directory enumeration for Explorer/SFTP (loaders still collect and sort a directory before the first list shows); pausing the Git poll while the panel is off-screen or the window unfocused (needs a visibility signal from `AppShell`; low payoff at 2 s); glyph-run caching in the terminal renderer beyond GPUI's own.

## 5. Platform notes

- **macOS (primary).** The main window uses a transparent native titlebar (`appears_transparent: true`) with the shell's own titlebar; menus are native (`cx.set_menus` via `labonair_shell::init_menus`, `crates/shell/src/menu.rs`); GPUI's Metal renderer is scale-factor aware and all sizes are logical `px(..)`, so Retina is automatic (terminal cell metrics derive from `text_system().ch_advance`); window bounds persist (`crates/shell/src/window_state.rs`).
- **Linux (later).** Keep it buildable (CI has an informational Linux check job): no macOS-only APIs outside window setup and `menu.rs`; the view layer is renderer-agnostic (logical `px`, theme tokens, no platform branches in feature views). Open items: file-dialog/open-in-browser shims, keychain backend (`keyring` already abstracts it), font fallback list.
