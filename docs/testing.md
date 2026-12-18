# Testing and Visual Verification

Related: [`architecture.md`](architecture.md) §11 (verification gates), [`design-system.md`](design-system.md) (review rule), [`performance.md`](performance.md).

## 1. Automated gates

`scripts/check.sh` is the canonical local and CI gate (`.github/workflows/ci.yml`, macOS job on pushes to `main` and manual dispatch; pull requests run the Linux check-only job, which is the required PR check): `cargo fmt --check`, `cargo check --workspace --all-targets`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo machete` (install once: `cargo install cargo-machete --version 0.9.2 --locked`), `scripts/check-crate-deps.sh` (crate-graph rules) and `scripts/lint-repo.py`. Test the public contract and the user flow of what you change. A green build is evidence for the checks it ran only; it does not close visual, security, remote, or workflow verification, and it never proves a surface renders.

`scripts/smoke-test.sh` builds the macOS bundle (`scripts/package-macos.sh`), verifies its structure (executable, `Info.plist` lint, icon, `PkgInfo`, version substituted, identifier `com.labonair.rust`, signature when `LABONAIR_SIGN_IDENTITY` is set), runs `cargo test -p labonair --test smoke` (native app init, PTY shell round-trip, update-manifest check), and with `LABONAIR_SMOKE_LAUNCH=1` opens the exact bundled Rust app for 5 s. A process-only smoke test proves startup and survival, not rendering.

## 2. Command tests with `test-support`

Enable the `test-support` feature on the `labonair-commands` dependency in an owner crate that tests command dispatch. For dispatcher tests, use `gpui::TestAppContext`, install a `Commands` global and `CommandServices` with `FakeResolver` and `FakeHostAccess`, then use `record_calls` to register a classified descriptor with a recording handler. It captures validated arguments, actor, resolved target, window, `force`, and the host snapshot. Drive a dispatch task from `cx.update`, call `cx.run_until_parked()`, and assert the result and recorded call. Use `RecordingSink` for user-facing errors and `FakeResolver::answer_next` to test target changes during the Automation policy check. For owner behavior, register the real owner handlers with the owner fixture and dispatch through `Commands`; do not replace them with a recorder. The dispatcher examples are in `crates/commands/src/dispatch_tests.rs`; Workspace uses the same fakes in `crates/workspace/src/command_test_support.rs`.

## 3. Native visual verification

A visual check must prove the **native Rust** app rendered. A successful launch, or a screenshot of a window named `Labonair`, is not enough: the legacy Tauri app (`/Applications/Labonair.app`) may be installed under the same display name.

**Launch targets (explicit only):**

```text
scripts/dev.sh                                  (builds the host and CLI, then runs the app)
target/release/bundle/macos/Labonair.app        (built by scripts/package-macos.sh)
```

Never use `open -a Labonair`. For a packaged check, open the absolute bundle path with `open -n -W`, or run the executable directly, and identify the process by its exact path `target/release/bundle/macos/Labonair.app/Contents/MacOS/labonair` (the debug build is `target/debug/labonair`). The native bundle ID is `com.labonair.rust`; the legacy app uses a different one.

**Fail closed.** A capture helper must find a layer-0 window owned by the exact Rust PID and never fall back to the application name or the frontmost unrelated window. Even an explicit PID must resolve to the exact native executable before capture.

**Helpers:**

- `scripts/package-macos.sh` builds the canonical bundle.
- `scripts/screenshot.sh [out.png] [rust_pid]` (default `shots/labonair.png`; PID also via `LABONAIR_RUST_PID`, else it looks for the debug/bundle executable) validates the PID against the native executable paths, resolves the layer-0 window with CoreGraphics, and captures it with `screencapture`. It distinguishes an invalid PID from a macOS Screen Recording permission failure.
- `scripts/capture-macos-native.sh <out.png>` launches the packaged bundle with `open -n`, resolves its new PID, waits for the window, delegates to `screenshot.sh`, prints binary/PID/artifact, and kills the process. It infers no surface or state.

**Permissions.** Grant Screen Recording (System Settings > Privacy & Security > Screen Recording) to the terminal or runner executing the scripts; Accessibility is separately required for keyboard/pointer interaction. If permission blocks capture or interaction, record the limitation and leave visual acceptance open; never accept a capture without exact process ownership or infer success from a build.

**Linux.** An isolated Xvfb launch may supplement layout diagnosis when no macOS window server is available. Record the exact PID and label it non-release evidence: Linux is build-prepared, not a packaged target, and an Xvfb capture never closes macOS visual acceptance.

## 4. Capture procedure

Preconditions: a macOS host with a graphical session; a disposable application profile or fixture data (never real passwords, private keys, bearer tokens, host addresses, or other secrets); the bundle built from the commit under review; no legacy app, reference renderer, or generic frontmost-window screenshot.

1. Build: `scripts/package-macos.sh`.
2. Launch the exact executable and keep its PID; the process must stay alive while you prepare the state:

   ```text
   BUNDLE_BINARY="$PWD/target/release/bundle/macos/Labonair.app/Contents/MacOS/labonair"
   "$BUNDLE_BINARY" &
   RUST_PID=$!
   ```

3. Prepare one state using section 5, and inspect the whole surface: focus, clipping, anchoring, loading/error copy, adjacent shell zones. Preparation is not evidence.
4. Capture: `scripts/screenshot.sh <path>.png "$RUST_PID"`.
5. Inspect the PNG. Reject it if the state is not visible, another app appears, a secret is visible, or the layout is clipped or mis-anchored.
6. Record the absolute screenshot path, Rust PID, host, and commit in the task handoff. Capture one state per image. If a state cannot be produced or inspected truthfully, leave it pending with the blocker; do not force it with a mock overlay, and create a bounded task for the owner instead. A temporary `/tmp` image or terminal log is not a durable capture.

## 5. State coverage

For a shell or layout change verify the applicable states: ready, keyboard focus, empty, narrow window, loading, error and overlay/expanded. Drive each through its canonical command with a disposable fixture (never real hosts or credentials), and check anchoring, clipping, focus return and that errors are redacted and reach the problem screen or Notifications. Surface-specific pending checks are in [`tasks/native-verification.md`](tasks/native-verification.md).
