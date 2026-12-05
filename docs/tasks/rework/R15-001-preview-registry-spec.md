# R15-001 Specification: modular preview registry, audio and video

Implementation specification for an agent that has no other context. Written
2026-12-03 against commit `7ef4024b`. Line numbers are orientation only; search
for the named symbol.

Task file: [R15-001-preview-registry.md](R15-001-preview-registry.md).

---

## 0. How to work with this document

- Read the repository `CLAUDE.md` first. The user's direct instruction wins over
  this spec; this spec wins over the older plan text.
- Code, comments, commits and normative docs are in English.
- New source files start with:
  `// SPDX-License-Identifier: GPL-3.0-or-later` and
  `// Copyright (C) 2026 Snenjih`.
- Never block the GPUI foreground thread with file I/O or decoding.
- No `unwrap()` for predictable runtime errors.
- Never start the app with `open -a Labonair` (a legacy Tauri app has the same
  name). Use `cargo run -p labonair`.
- Gate after every phase: `scripts/check.sh` (fmt, check, clippy `-D warnings`,
  test, crate-deps) and `git diff --check`.
- Work on a feature branch, one commit per phase (more is fine). Do not push or
  open a PR unless the user asks.
- Do not change anything outside this scope. Report unrelated problems instead of
  fixing them.
- Say plainly what was not verified. A green build proves nothing about rendering.
- Where this spec marks something **[verify]**, it has not been proven; check it
  before relying on it.

## 1. Goal and decisions

**Goal.** The Editor's Preview form becomes a set of independent providers behind
a registry. Adding a file type means: one provider module plus one registration
line. Source/Preview toggle, initial mode, Explorer "Open Preview", toolbar and
session restore derive from the registry. All existing previews move into it.
Audio and video playback are added (macOS).

**Decisions confirmed by the user (2026-12-03):**

1. Media **pauses** when its tab is not visible. No background playback, no
   auto-resume.
2. PDF and HTML keep **opening externally**. No native PDF/HTML rendering now.
3. **No FFmpeg.** Keep it simple: AVFoundation only.

**Decisions made by the plan author** (change only with the user):

- The registry stays inside the Editor (`labonair-editor-ui`). The only new crate
  is the UI-free media backend `labonair-editor-media`.
- One provider per extension. No priorities, no "open with" chooser.
- No autoplay. Position, volume and zoom are not persisted.
- Only one medium plays at a time.

**Out of scope:** PDF/HTML rendering, hex/archive/font/JSON viewers,
side-by-side source+preview, third-party or Lua providers, Linux playback,
HEIC/AVIF, mkv/webm/avi/ogg, playlists, subtitles, fullscreen video,
playback speed, raising the remote (SFTP) edit size limit.

## 2. Current state

### 2.1 Files

| Path | Role |
|---|---|
| `crates/editor-ui/src/preview.rs` (~2800 lines incl. tests) | `PreviewView`, `Content` enum, all loading and rendering, `PreviewImageAction`, `open_external` |
| `crates/editor-ui/src/preview_mode.rs` | `PreviewKind`, `ViewMode`, `OpenMode`, `classify`, `open_mode`, `is_preview_only` |
| `crates/editor-ui/src/markdown.rs` | Markdown parser (`MdBlock`, `Inline`, `parse_markdown`) |
| `crates/editor-ui/src/editor.rs` (very large) | `EditorView`: fields `view_mode`, `preview`, `preview_synced`, `preview_disk_dirty` (~1262); `preview_kind`, `view_mode`, `preview_active`, `set_view_mode`, `perform_preview_image_action`, `sync_preview` (~1995–2096); `TogglePreview` handling (~2199); `open_path_with_encoding` (~5416); `check_external` (~5484); `reload_from_disk` (~5543); `save_with_intent` (~5618); `render_file_status` (~8433); `mirror_element` (~8631); toolbar toggle (~9165–9225); render of the preview surface (~12008–12050); `on_key` returns early in preview (~6813); mouse-down ignores preview (~12089) |
| `crates/editor-ui/src/lib.rs` | exports `PreviewImageAction`, `PreviewView`, `OpenMode`, `PreviewKind`, `ViewMode` |
| `crates/filesystem/src/file.rs` | `load_editor_file_lifecycle_with_encoding_sync`, `stat_editor_file_sync`, `StorageFileIdentity`, `EditorLifecycleLoad` |
| `crates/editor/src/lifecycle.rs` | `FileState`, `FileLifecycle`, `can_transition`, `FileIdentity` |
| `crates/editor/src/document.rs` | `Document::{loading, from_uneditable, observe_file}` |
| `crates/editor/src/command_ids.rs`, `command_provider.rs` | `TOGGLE_PREVIEW` = `editor::TogglePreview`, `cmd-shift-v` in `Editor` context |
| `crates/command-palette-core/src/command_id.rs` | `CommandId::PreviewImage{ZoomIn,ZoomOut,ResetZoom,ZoomToActualSize,ZoomToFit}`, legacy `image_viewer::*` aliases, the list of all ids |
| `crates/command-palette-core/src/lib.rs` | closed enum `CommandContext` (has `Preview`) |
| `crates/keymap/src/runtime.rs` | `context_name`, `context_label` (exhaustive matches) |
| `crates/workspace/src/command_provider.rs` | image command handlers (~397), descriptors and default bindings (~1138–1175), `PANE_CONTEXTS`, tests (~1515) |
| `crates/workspace/src/workspace.rs` | `open_file` (~3149), `open_preview` (~3366), `apply_active_preview_image_action` (~3390), `watch_editor` (~3546), remote edit (~5994–6140), `ActiveTabChanged` → `check_external` (~1280), `render_content` (~7800) |
| `crates/workspace/src/pane_view.rs` | `render_pane_area`; zoom paints only the zoomed pane |
| `crates/workspace/src/pane_items/{mod,editor}.rs` | `editor_slot_of_pane`, `editor_binding`, `tab_pane_ids`, mirrors, `release_editor_slot` |
| `crates/workspace/src/session_io.rs` (~240, ~614) | persists and restores `EditorPaneState.preview` |
| `crates/workspace/src/session_v3.rs` | `migrate_preview_pane` (legacy saved Preview panes) |
| `crates/explorer-host/src/lib.rs` | `ExplorerHost`, `open_preview` intent, `PREVIEW_EXTENSIONS`, `is_previewable` |
| `crates/panel-explorer/src/panel_explorer.rs` (~2736) | `can_preview` for the context menu |
| `crates/shell/src/bootstrap.rs` (~2083) | builds `ExplorerHost` |
| `crates/settings-content/src/editor.rs` | `image_viewer_unit`, `editor_max_file_size_mb` (default 10, schema max 512) |

### 2.2 Current flow

`EditorView::open_path` sets `view_mode = preview_mode::open_mode(path)` (Preview
for image/pdf) and loads **every** file through the text lifecycle. In render, if
`preview_active()`, `sync_preview` lazily creates one embedded `PreviewView` and
feeds it: buffer snapshot for markdown/svg/table (keyed by revision), or
`set_url`/`reload` for image/pdf/html (keyed by path and `preview_disk_dirty`).
`Workspace::open_preview` calls `open_file` and then forces Preview; URLs go to
`cx.open_url`. View mode and preview entity are per document, shared by all split
panes of that document.

### 2.3 Behavior that must survive (regression checklist)

Image:
- Zoom modes Fit / 100 % / Scale, clamped to 0.05–8.0; fit never upscales.
- Buttons −, +, level, "100%", "Fit"; step ×0.8 / ×1.25.
- Click the level to type a percentage (Enter applies, Escape closes);
  right-click resets to 100 %.
- ⌘/Ctrl + scroll zooms around the pointer (×1.1 / ×0.9).
- Pan with left or middle drag.
- Checkerboard behind transparent images, painted for the visible area only.
- Metadata `W × H · FORMAT · N bpp · size`, units from `editor.image_viewer_unit`.

SVG:
- Follows the unsaved buffer; rendered off-thread with `resvg`.
- Initial raster edge ≤ 2048 px; zoom re-raster debounced 150 ms, edge ≤ 4096 px,
  assumed DPR 2.
- Source limit 16 MiB.
- `image_href_resolver.resolve_string` returns `None` (no local/remote refs).

Markdown:
- Follows the unsaved buffer; headings, paragraphs, lists, quotes, rules, pipe
  tables, fenced code, inline bold/italic/code/links/images.
- Fenced code highlighted with the editor highlighter (blocks ≤ 512 KiB).
- Local images only (no remote fetch), loaded off-thread, shown within 640×480.
- Links: `http`, `https`, `mailto` open externally; `#anchor` scrolls to the
  heading (slugs with `-1`, `-2` for duplicates); relative/absolute paths are
  local; every other scheme is ignored.

Table:
- Delimiter by extension (csv `,`, tsv tab, ssv `;`, psv `|`), quoted fields,
  doubled quotes, embedded newlines, error on unterminated quote.
- At most 1000 rows rendered, with "Showing first N of M rows · C columns".
- First row styled as header, 180 px columns, both scroll directions.

External (pdf/html):
- Explanation text and a button that opens the file with the system handler.

General:
- "Open externally" and (for disk-backed content) "Reload".
- Off-thread loading with a `load_generation` guard against stale results.
- `editor::TogglePreview`, toolbar toggle (Eye / FileCode icons, tooltip with ⌘⇧V).
- Image commands and legacy aliases `image_viewer::*` keep working.

Move the existing tests in `preview.rs` and `preview_mode.rs` next to the code
they cover; do not delete coverage. Obsolete only: tests of
`is_previewable`/URL resolution.

### 2.4 Known defects

| ID | Defect | Evidence | Fix in phase |
|---|---|---|---|
| D1 | The load function runs `std::fs::read` on the whole file **before** checking the size limit; `stat_editor_file_sync` (every tab activation) reads it fully again | code read | 1 |
| D2 | A changed binary/too-large file triggers "File change detection failed": `observe_external` wants `ReloadNeeded`, `can_transition(Binary/TooLarge, ReloadNeeded)` is false | inferred from code; write the failing test first | 1 |
| D3 | `PREVIEW_EXTENSIONS` and `classify` have drifted (`txt`, `text`) | code read | 2 |
| D4 | A local Markdown link replaces the embedded preview's content while the tab still belongs to the original file | code read | 4 |
| D5 | Raster images are re-encoded to PNG: GIF/WebP animation is lost | code read | 4 |
| D6 | No size or dimension limit for raster images | code read | 4 |
| D7 | EXIF orientation is ignored | code read (no `orientation` call) | 4 |
| D8 | GPUI image assets are never released (`Image::remove_asset` unused), including each SVG zoom raster | code read | 4 |
| D9 | A mirror pane of a document in Preview mode renders the text mirror (empty for binaries) | inferred from `mirror_element`; confirm in the app | 2 |

## 3. Target architecture

### 3.1 Layout

```text
crates/editor-ui/src/
  markdown.rs                    unchanged
  preview/
    mod.rs                       public surface, builtin_registry(), install()
    provider.rs                  descriptor, input, command, event, traits
    registry.rs                  PreviewRegistry, resolution (pure, unit tested)
    host.rs                      PreviewSession: sync, visibility, events
    shared/
      image_canvas.rs            zoom, pan, checkerboard, zoom toolbar, asset release
      load.rs                    generation guard, debounce
      format.rs                  byte-size formatting
    providers/
      image.rs svg.rs markdown.rs table.rs external.rs fallback.rs
      audio.rs video.rs media_controls.rs
crates/editor-media/             labonair-editor-media (UI-free)
  src/lib.rs                     contract, SUPPORTED, open()
  src/macos.rs                   AVFoundation implementation
  src/fake.rs                    test double (feature "test-support")
```

Delete at the end: `preview.rs`, `preview_mode.rs`.

### 3.2 Contract

Signatures are the target shape; adjust details to satisfy the compiler, not the
responsibilities.

```rust
// provider.rs
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ViewMode { #[default] Source, Preview }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputKind {
    /// Rendered from the editor's text buffer (follows unsaved edits).
    Buffer,
    /// Rendered from the file on disk.
    File,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Modes {
    /// No text form: no toggle, the text is never loaded.
    PreviewOnly,
    /// Both forms, with the toggle.
    Toggle { default: ViewMode },
}

#[derive(Debug)]
pub struct PreviewDescriptor {
    pub id: &'static str,
    pub title: &'static str,
    pub extensions: &'static [&'static str], // lower case, no dot
    pub input: InputKind,
    pub modes: Modes,
}

pub enum PreviewInput {
    Buffer { path: PathBuf, language: Language, snapshot: BufferSnapshot },
    /// Sent on first show and whenever the file changed on disk.
    File { path: PathBuf },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ZoomCommand { In, Out, Reset, ActualSize, Fit }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaCommand { PlayPause, SeekForward, SeekBackward, ToggleMute }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewCommand { Zoom(ZoomCommand), Media(MediaCommand) }

pub enum PreviewEvent {
    /// A local link: the Editor/Workspace opens it as its own document.
    OpenPath { path: PathBuf, fragment: Option<String> },
    /// A user-facing failure; the host turns it into one notification.
    Failed { title: &'static str, message: &'static str, details: String },
}

pub struct PreviewContext { pub theme: Entity<ThemeStore> }

pub trait PreviewProvider: 'static {
    fn descriptor(&self) -> &'static PreviewDescriptor;
    fn create(&self, context: PreviewContext, cx: &mut App) -> Box<dyn PreviewHandle>;
}

/// Implemented by each provider's view.
pub trait PreviewContent: Render + Focusable + EventEmitter<PreviewEvent> + 'static {
    fn update_input(&mut self, input: PreviewInput, cx: &mut Context<Self>);
    fn command(&mut self, _: PreviewCommand, _viewport: Size<Pixels>,
               _: &mut Context<Self>) -> bool { false }
    fn visibility_changed(&mut self, _visible: bool, _: &mut Context<Self>) {}
    /// Scroll to a Markdown-style fragment after load. Ignored by most.
    fn reveal_fragment(&mut self, _: &str, _: &mut Context<Self>) {}
}

/// Object-safe wrapper, blanket-implemented for `Entity<T: PreviewContent>`:
/// view() -> AnyView, focus_handle, update_input, command, set_visible,
/// reveal_fragment, subscribe(callback) -> Subscription.
pub trait PreviewHandle { /* ... */ }
```

Invariants checked at registration:
- `InputKind::Buffer` requires `Modes::Toggle`.
- `id` is non-empty, unique, prefixed `preview.`.
- `extensions` non-empty, lower case, without dot, unique across providers.

### 3.3 Registry

```rust
// registry.rs
pub struct PreviewRegistry { /* providers, by-extension map, fallback */ }
pub enum RegistryError { InvalidDescriptor(..), DuplicateId(..), DuplicateExtension(..) }

impl PreviewRegistry {
    pub fn new(fallback: Rc<dyn PreviewProvider>) -> Self;
    pub fn register(&mut self, p: Rc<dyn PreviewProvider>) -> Result<(), RegistryError>;
    pub fn for_path(&self, path: &Path) -> Option<&Rc<dyn PreviewProvider>>; // case-insensitive
    pub fn is_previewable(&self, path: &Path) -> bool;      // claimed extensions only
    pub fn skips_text_load(&self, path: &Path) -> bool;     // File + PreviewOnly
    pub fn initial_mode(&self, path: &Path) -> ViewMode;
    pub fn presentation(&self, path: &Path, state: &FileState, mode: ViewMode) -> Presentation;
}

pub enum Presentation {
    Source { can_toggle: bool },
    Preview { provider: &'static str, can_toggle: bool },
    Fallback { reason: FallbackReason }, // Binary, TooLarge
}
```

`presentation` rules (pure, test each row):

| Provider for path | File state | Result |
|---|---|---|
| none | Binary or TooLarge | Fallback |
| none | other | Source, no toggle |
| Buffer | Binary or TooLarge | Fallback |
| Buffer / File toggle | other | per `mode`, with toggle |
| File, PreviewOnly | Missing, Error | Source (existing file-status banner) |
| File, PreviewOnly | other except Loading | Preview |
| any File | Loading | the existing loading banner; no session yet |

Ownership: `builtin_registry() -> PreviewRegistry` and
`install(registry, cx)` (stores an `Rc` in a GPUI global). `labonair-shell`
calls them once at bootstrap, before any editor exists. `EditorView::new*`
captures the `Rc` (an empty registry with fallback if none was installed), so
`has_preview()` and friends stay `&self`. Tests that need previews call
`install` before creating the view. A registration error at startup is a
descriptive panic-free startup error, following
[`registries.md`](../../registries.md).

### 3.4 Host and lifecycle

`PreviewSession` (plain struct owned by `EditorView`, replacing the four current
fields): provider id, handle, last synced `(PathBuf, Revision, disk_generation)`,
event subscription, visibility flag.

- Created lazily in render, only when the presentation is Preview or Fallback.
- Dropped on `open_path` and whenever the resolved provider id or path changes
  (peek tabs reuse one view for different files).
- Buffer input: sent when the revision changes; debounce ~150 ms after the first
  delivery. File input: sent when path or disk generation changes.
- Switching to Source keeps the session and calls `set_visible(false)`.
- `PreviewEvent::Failed` → `labonair-notifications`, source `preview`, dedupe key
  `preview:{provider}:{path}`. Content errors while typing (half-written SVG,
  open CSV quote) are shown as the preview's own placeholder and emit **no**
  event.
- `PreviewEvent::OpenPath` → new `EditorEvent::PreviewOpenPath { path, fragment }`.
  Workspace queues it through its `pending_open` mechanism (a `Window` is needed),
  opens the file, selects Preview if it has one, then calls `reveal_fragment`.
- Focus: when the editor's own focus handle is focused while a preview is shown,
  forward focus to the preview so its key context works without a click.
  **[verify]** this does not disturb cursor blink / `editor_focused`.

### 3.5 Visibility (needed to pause media)

There is no "element hidden" callback; Workspace computes visibility.

- Visible editor slots = panes of the active tab of the active Space; if a pane
  is zoomed, only that pane; mapped through `editor_slot_of_pane`.
- `Workspace::sync_preview_visibility(cx)` calls `EditorView::set_visible(bool)`
  **only when the value changes**.
- Trigger it from `cx.observe_self(...)` registered in `Workspace::new`. Do not
  put it in `Workspace::render`.
- `watch_editor` makes Workspace notify when an editor notifies; the
  change-only rule is what ends that loop.
- `EditorView` remembers the flag and applies it to sessions created later.
  A hidden tab never renders, so it never creates a session or decodes anything.
- Minimizing the window or switching to another app does not count as hidden.
- Cover with workspace tests: tab switch, Space switch, zoom another pane,
  close pane.

### 3.6 Split panes (D9)

One document keeps one session and one mode. The focused group hosts the preview.
A mirror pane of a document in Preview/Fallback presentation shows the normal
toolbar plus a placeholder ("Preview is shown in the focused pane"); pressing it
focuses that group, as mirrors do today. Never render the same preview entity
twice and never create a second player.

## 4. Providers

| id | extensions | input | modes |
|---|---|---|---|
| `preview.image` | png jpg jpeg gif webp bmp ico tif tiff | File | PreviewOnly |
| `preview.svg` | svg | Buffer | Toggle, Source |
| `preview.markdown` | md markdown | Buffer | Toggle, Source |
| `preview.table` | csv tsv ssv psv | Buffer | Toggle, Source |
| `preview.pdf` | pdf | File | PreviewOnly |
| `preview.html` | html htm | File | Toggle, Source |
| `preview.audio` | mp3 m4a aac wav aif aiff flac caf | File | PreviewOnly |
| `preview.video` | mp4 m4v mov | File | PreviewOnly |
| `preview.fallback` | (not extension-registered) | File | PreviewOnly |

Notes:
- `txt`/`text` get no provider; Source mode is their presentation. `.ts` is
  TypeScript; do not claim MPEG-TS.
- `pdf` and `html` may share one implementation with two descriptors.
- Markdown no longer loads from disk itself; it is always buffer-fed.
- Remote URLs: no provider handles them; `Workspace::open_preview` keeps using
  `cx.open_url`. Remove the URL/"No address"/`embedded` code paths.

### 4.1 Image (changes beyond 2.3)

- Decode off-thread with limits and orientation (compiles and behaves as shown
  against `image` 0.25.10):

```rust
let mut limits = image::Limits::default();
limits.max_image_width = Some(16_384);
limits.max_image_height = Some(16_384);
limits.max_alloc = Some(512 * 1024 * 1024);
let mut reader = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
reader.limits(limits);
let mut decoder = reader.into_decoder()?;       // fails when over the limits
let orientation = decoder.orientation()?;       // trait image::ImageDecoder
let mut image = image::DynamicImage::from_decoder(decoder)?;
image.apply_orientation(orientation);
```

- Check file size from metadata before reading (limit 128 MiB).
- Add `"tiff", "ico"` to the workspace `image` features (today they only work
  through feature unification with GPUI).
- Animation (GIF, animated WebP): pass the **original bytes** to
  `gpui::Image::from_bytes(ImageFormat::Gif | ImageFormat::Webp, ..)`. GPUI only
  animates an `img` that has an element id (`img(..).id(..)`). GPUI decodes all
  frames into memory, so animate only when the file is ≤ 20 MiB and
  width × height ≤ 4096²; otherwise show the first frame (mark with a
  `ponytail:` comment naming that heuristic).
- Release assets when replaced or on view release: `image.remove_asset(cx)`;
  also drop the atlas texture (`App::drop_image(render_image, window)`).
  **[verify]** which of the two actually frees texture memory; the asset cache is
  keyed by content hash and may be shared by two tabs (re-decoding is acceptable).

### 4.2 Fallback

Shows file name, size, a reason ("Binary file", "Too large for the editor",
"Playback is not supported on this system", provider error) and **"Reveal in
Finder"** only (`cx.reveal_path`). It never offers "Open externally": the file
may be executable. Providers with claimed types (image, svg, pdf, html, audio,
video) keep "Open externally" and add "Reveal".

## 5. File loading and document lifecycle (phase 1)

`crates/filesystem/src/file.rs`:

- Add `const MAX_HASHED_BYTES: u64 = 512 * 1024 * 1024;` (the largest allowed
  `editorMaxFileSizeMb`).
- One identity function used by **both** load and stat: content hash by streaming
  in chunks (same FNV-1a result as `storage_content_hash`) up to the cap; above
  it, derive the hash from metadata without reading. Load and stat must always
  agree, or every tab activation reports a change.
- In the load function, check `meta.len() > limit` before any full read.
- Add `probe_file_sync(path) -> Result<EditorFileStat, EditorFileError>`:
  metadata only, never reads content; identity uses size, mtime and, on unix, the
  inode in `content_hash` (detects atomic replace).

`crates/editor/src/lifecycle.rs`: allow `Binary | TooLarge -> ReloadNeeded` in
`can_transition` (fixes D2). `reload_from_disk` already replaces the document for
non-text results, and `ReloadNeeded` accepts a text snapshot.

`EditorView` for paths where `skips_text_load` is true:
- `open_path`: probe off-thread, build
  `Document::from_uneditable(path, FileState::Binary, Some(identity), read_only)`.
- Do not start language services, git gutter, syntax, session recovery.
- `check_external` and reload use the probe, never `stat_editor_file_sync`;
  a change bumps the disk generation.
- `save` is a silent no-op (today `cmd-s` would report "Save failed").
- Explicit "Reload" button in the provider toolbar re-probes.

Tests: sparse file larger than the limit loads as TooLarge without being read
(use a size above `MAX_HASHED_BYTES` via `File::set_len`); load/stat identity
agreement below and above the cap; probe on an unreadable file succeeds while
content stays untouched; D2 regression.

## 6. Media backend (`labonair-editor-media`)

### 6.1 Contract (UI-free, no GPUI)

```rust
pub const SUPPORTED: bool = cfg!(target_os = "macos");

pub enum MediaStatus { Loading, Ready { duration: Option<Duration>, video: Option<(u32, u32)> }, Failed(String) }
pub struct PlayerState { pub status: MediaStatus, pub playing: bool, pub ended: bool,
                         pub position: Duration, pub volume: f32, pub muted: bool }

#[cfg(target_os = "macos")]
pub type VideoFrame = core_video::pixel_buffer::CVPixelBuffer; // what gpui::surface takes

pub trait MediaPlayer {
    fn poll(&mut self) -> PlayerState;     // advances loading, reads current state
    fn play(&mut self);                    // seeks to 0 first when ended
    fn pause(&mut self);
    fn seek(&mut self, to: Duration);      // clamped to [0, duration]
    fn set_volume(&mut self, volume: f32); // clamped to [0, 1]
    fn set_muted(&mut self, muted: bool);
    #[cfg(target_os = "macos")]
    fn take_frame(&mut self) -> Option<VideoFrame>; // Some only for a new frame
}
pub fn open(path: &Path) -> Result<Box<dyn MediaPlayer>, MediaError>;
```

The trait exists because there are two implementations: AVFoundation and the
fake used by `editor-ui` tests. Players are not `Send`; they live in a
foreground entity.

### 6.2 Dependencies

Verified to compile on macOS 26.7.3 with Rust 1.95.0:

```toml
[target.'cfg(target_os = "macos")'.dependencies]
objc2 = "0.6"                       # lock has 0.6.4
objc2-foundation = "0.3"            # lock has 0.3.2
objc2-av-foundation = { version = "0.3.2", default-features = false, features = [
  "std", "AVAsset", "AVAssetTrack", "AVPlayer", "AVPlayerItem", "AVPlayerItemOutput",
  "AVVideoComposition", "block2", "objc2-core-foundation", "objc2-core-graphics",
  "objc2-core-media", "objc2-core-video",
] }
objc2-core-media = "0.3.2"
objc2-core-video = "0.3.2"
objc2-core-foundation = "0.3.2"
block2 = "0.6"
core-video = "0.4.3"                # must be the same crate version GPUI uses
core-foundation = "=0.10.0"         # GPUI pins this
```

Without the `objc2-core-media` feature on `objc2-av-foundation`, `currentTime`,
`duration`, `seekToTime…` and `copyPixelBuffer…` do not exist. **[verify]** the
dependency set resolves inside the workspace without a second `core-foundation`
or `core-video`.

### 6.3 Verified facts (throwaway spike, 2026-12-03)

Inputs: system AIFF sounds, a 3840×2160 system `.mov`, a system `.mp4`, a copy of
the `.mov` with a 90° track matrix, a 0-byte and a random-byte `.mp4`, an AIFF
named `odd #1 %20 ü.aiff`.

| # | Fact | Consequence |
|---|---|---|
| F1 | Requesting `420YpCbCr8BiPlanarFullRange` yields `420f`, 2 planes, for mov and mp4 | request it explicitly |
| F2 | Vendored GPUI **asserts** that format in `metal_renderer.rs::draw_surfaces` and `unwrap()`s the Metal texture creation | check `get_pixel_format()` and drop any other frame; request Metal compatibility + IOSurface |
| F3 | Without a video composition, the rotated clip arrives as 3840×2160 (unrotated) | a composition is required |
| F4 | With a composition from the asset, it arrives as 2160×3840 and `presentationSize` agrees | |
| F5 | The composition completion handler runs **off** the main thread | hand the result over through a channel and read it in `poll` |
| F6 | For audio-only assets the composition is non-nil with `renderSize` 0×0; `presentationSize` is 0×0 | only set a composition when `renderSize` > 0; "has video" = non-zero size |
| F7 | Empty or random files fail with "Cannot Open" on the composition and `AVPlayerItemStatus::Failed` | map to `Failed(reason)` |
| F8 | A paused item delivers a first frame, and a new frame after seeking while paused | after load/seek keep polling until a frame arrives (cap ~1 s) |
| F9 | At end of file `rate` is 0 and a bare `play()` does nothing | seek to zero before replaying |
| F10 | `MainThreadMarker::new()` is `None` off the main thread | `open` returns an error there; `cargo test` threads cannot create players |
| F11 | Paths with spaces, `#`, `%20`, non-ASCII work with `NSURL::fileURLWithPath` | never build URL strings |
| F12 | Default output of HD material is tagged BT.709; GPUI's surface shader uses a fixed **BT.601 full-range** matrix. Setting the composition matrix to 601 retags the output | set composition primaries 709, transfer 709, matrix 601 |
| F13 | `videoCompositionWithPropertiesOfAsset:completionHandler:` is macOS **13+**; the synchronous variant is deprecated since 15; the app's `LSMinimumSystemVersion` is **11.0** | check `respondsToSelector`; below 13 report video as unsupported (fallback). Do not raise the minimum version without asking |

**Not verified:** that GPUI actually paints these frames in a window; colors on
screen; HDR material appearance; mp3/m4a/aac/wav/flac/caf decoding; DRM files.
Start phase 6 (video) with a minimal on-screen check.

### 6.4 Reference code (compiled and run in the spike)

```rust
fn attributes() -> Retained<NSDictionary<NSString, AnyObject>> {
    let format = NSNumber::new_u32(kCVPixelFormatType_420YpCbCr8BiPlanarFullRange);
    let yes = NSNumber::new_bool(true);
    let surface: Retained<NSDictionary<NSString, AnyObject>> = NSDictionary::new();
    // CFString and NSString are toll-free bridged.
    let key = |k: &objc2_core_foundation::CFString| -> &NSString {
        unsafe { &*(k as *const _ as *const NSString) }
    };
    unsafe {
        NSDictionary::from_slices(
            &[key(kCVPixelBufferPixelFormatTypeKey),
              key(kCVPixelBufferMetalCompatibilityKey),
              key(kCVPixelBufferIOSurfacePropertiesKey)],
            &[&**format as &AnyObject, &**yes as &AnyObject, &**surface as &AnyObject],
        )
    }
}

// 1. availability (F13)
let sel = objc2::sel!(videoCompositionWithPropertiesOfAsset:completionHandler:);
let available: bool = unsafe {
    objc2::msg_send![objc2::class!(AVVideoComposition), respondsToSelector: sel]
};

// 2. asset + async composition (F5)
let url = NSURL::fileURLWithPath(&NSString::from_str(path));
let asset = AVURLAsset::URLAssetWithURL_options(&url, None);
let (tx, rx) = std::sync::mpsc::channel::<Result<usize, String>>();
let handler = block2::RcBlock::new(move |c: *mut AVVideoComposition, e: *mut NSError| {
    let result = match Retained::retain(c) {
        Some(c) => Ok(Retained::into_raw(c) as usize),
        None => Err(e.as_ref().map(|e| e.localizedDescription().to_string()).unwrap_or_default()),
    };
    let _ = tx.send(result);
});
AVVideoComposition::videoCompositionWithPropertiesOfAsset_completionHandler(&asset, &handler);

// 3. later, on the main thread
let base = Retained::from_raw(pointer as *mut AVVideoComposition);
let item = AVPlayerItem::playerItemWithAsset(&asset, mtm);
if base.renderSize().width > 0.0 && base.renderSize().height > 0.0 {   // F6
    let comp: Retained<AVMutableVideoComposition> = objc2::msg_send![&*base, mutableCopy];
    comp.setColorPrimaries(Some(&NSString::from_str("ITU_R_709_2")));        // F12
    comp.setColorTransferFunction(Some(&NSString::from_str("ITU_R_709_2")));
    comp.setColorYCbCrMatrix(Some(&NSString::from_str("ITU_R_601_4")));
    item.setVideoComposition(Some(&comp));
}
let output = AVPlayerItemVideoOutput::initWithPixelBufferAttributes(
    AVPlayerItemVideoOutput::alloc(), Some(&attributes()));
item.addOutput(&output);
let player = AVPlayer::playerWithPlayerItem(Some(&item), mtm);

// 4. frames
let time = item.currentTime();
if output.hasNewPixelBufferForItemTime(time) {
    if let Some(frame) =
        output.copyPixelBufferForItemTime_itemTimeForDisplay(time, std::ptr::null_mut())
    {
        let raw = (&*frame) as *const _ as core_video::pixel_buffer::CVPixelBufferRef;
        let buffer = CVPixelBuffer::wrap_under_get_rule(raw); // trait core_foundation::base::TCFType
        // F2: forward only if buffer.get_pixel_format() is 420f
    }
}

// seek (exact)
player.seekToTime_toleranceBefore_toleranceAfter(
    CMTime::with_seconds(seconds, 600), kCMTimeZero, kCMTimeZero);
// state: item.status(), item.error(), item.duration().seconds() (NaN/indefinite => None),
// item.presentationSize(), player.rate(), player.play(), player.pause(),
// player.setVolume(v), player.setMuted(b)
```

If the sender of the composition result is never read (view closed while
loading), release the pointer: wrap the value in a type that reconstructs the
`Retained` on drop instead of passing a bare `usize`.

A composition failure on a file whose item status becomes ready (possible for
unusual audio) must not fail playback: continue without a composition and let the
item status decide.

## 7. Media UI (`providers/audio.rs`, `video.rs`, `media_controls.rs`)

- Register the two providers only when `labonair_editor_media::SUPPORTED`;
  otherwise the types fall through to Fallback.
- Layout: video = `gpui::surface(frame).object_fit(ObjectFit::Contain).size_full()`
  above a transport bar; audio = centered file name and size above the same bar.
  `surface` ignores corner radii.
- Transport bar from `labonair-ui-kit`: play/pause (`IconName::PlayFilled` /
  `IconName::DebugPause`), position slider, `m:ss / m:ss` (`h:mm:ss` from one
  hour; `--:--` when unknown), mute (`IconName::AudioOn` / `AudioOff`), volume
  slider, "Open externally", "Reveal".
- Sliders: `slider`, `SliderState`, `SliderEvent`. gpui-component 0.5.1 only
  emits `Change`; there is no release event. Use a 0..1 fraction. While playing,
  push the position with `SliderState::set_value` in render, but not within
  ~300 ms of a user change. Seek disabled when duration is unknown.
- Tick: one spawned task per view, only while loading, playing, or waiting for a
  frame (F8): about 16 ms for video, 200 ms for audio. Notify only on a new frame
  or state change. The task ends when the entity is gone.
- Never autoplay (including peek tabs and session restore).
- `visibility_changed(false)` pauses. Becoming visible does not resume.
- One playing medium app-wide: a GPUI global holding a `WeakEntity` of the
  current one; starting playback pauses the previous.
- Disk change: dispose the player, create a new one, paused at 0.
- View release: pause and drop the player.
- Text sizes through `labonair_ui_kit::ui_text`; `crates/shell/tests/typography_guard.rs`
  rejects literal `.text_size(px(..))`.

## 8. Commands, keymap, integration

### 8.1 Commands

- Keep ids `editor::TogglePreview`, `editor::PreviewImage*` and the legacy
  aliases. Replace `PreviewImageAction` with `PreviewCommand::Zoom`.
- New ids: `editor::PreviewPlayPause` (`space`), `editor::PreviewSeekForward`
  (`right`, +5 s), `editor::PreviewSeekBackward` (`left`, −5 s),
  `editor::PreviewToggleMute` (`m`).
- New `CommandContext::MediaPreview` so these bindings never steal keys from text:
  add the variant, `context_name`/`context_label`, `PANE_CONTEXTS`, and fix every
  other exhaustive match. Media views set `key_context("Preview MediaPreview")`;
  image views keep `"Preview"`.
- Register like the image commands (descriptors and handlers in
  `crates/workspace/src/command_provider.rs`, routed via
  `Workspace::apply_active_preview_command`). Commands that the active preview
  does not handle do nothing.
- Update the alias/search terms of `Toggle Source / Preview` and any command
  tests or docs that enumerate all ids. **[verify]** how the palette decides the
  active context for `Preview` commands and mirror it for `MediaPreview`.
- A future provider that needs new keyboard commands adds a `PreviewCommand`
  variant and registers the command; that is the one exception to "one module plus
  one line", and must be stated in the registry docs.

### 8.2 Explorer

- Remove `PREVIEW_EXTENSIONS` and `is_previewable` from `explorer-host`.
- Add `ExplorerHost::with_previewable(impl Fn(&Path) -> bool + 'static)`,
  default `false`; add `ExplorerHost::is_previewable(&Path)`.
- `panel-explorer` uses the host method; the shell wires it to the installed
  registry. Drop the `editor-ui -> explorer-host` edge (only `preview.rs` uses it).
- Move the host's `is_previewable` test to the registry.

### 8.3 Workspace

- `open_preview`: unchanged semantics; use `has_preview()` instead of
  `preview_kind()`.
- Handle `EditorEvent::PreviewOpenPath` (3.4).
- Visibility sync (3.5).
- Session: `EditorPaneState.preview` stays the persisted boolean; restore sets
  Preview only if the path has a toggle; PreviewOnly files need nothing. A saved
  `preview: true` for a type without a provider is ignored. Keep
  `session_v3::migrate_preview_pane`.

### 8.4 Remote files (SFTP)

Remote files are copied to a temp file that keeps the original name, so providers
resolve normally. `ssh-transport` already caps this at **5 MiB**
(`MAX_REMOTE_READ_BYTES`), so larger remote media are rejected with the existing
error. Keep it. PreviewOnly documents never become dirty, so nothing is uploaded;
temp cleanup stays in `release_editor_slot`.

### 8.5 Crate graph and docs

- Add `crates/editor-media` to workspace members; package
  `labonair-editor-media`, lib `labonair_editor_media`.
- `scripts/crate-graph.toml`: `[[crate]]` entry (owner `editor`, role `service`,
  layer `product`), `"labonair-editor-media" = []`, add it to
  `labonair-editor-ui` edges, remove `labonair-explorer-host` from them. The
  checker fails on both undeclared and unused declared edges. `explorer-host`
  needs no change there.
- Update `docs/modules.md` (Editor row), `docs/architecture.md`,
  `docs/registries.md` (new "Preview registry" section covering owner, lifecycle,
  ids, duplicate behavior, plus a "how to add a provider" checklist),
  `docs/gotchas.md` (F2, F3, F5, F12, GIF element id), `docs/README.md`
  (ADR index).
- Packaging: system frameworks only; no new entitlements expected. **[verify]**
  `scripts/package-macos.sh` bundle plays media.
- CI has an informational Linux `cargo check`; keep it compiling through
  `cfg(target_os = "macos")`.

## 9. ADRs (write before code)

Next free numbers are 0049 and 0050; check again before creating them.

**0049 Preview provider registry.** Supersedes 0015 (set 0015 to
"Superseded by 0049", update links). Restate what stays: Preview is an Editor
content form, no separate tab, `editor::TogglePreview`, per-pane persisted flag,
URLs to the browser, legacy session migration. New: registry and contract,
descriptor-driven modes, fallback, one provider per extension, visibility rule,
Explorer predicate injection, text load skipped for PreviewOnly, new
`CommandContext::MediaPreview`.

**0050 Native media backend.** New crate for the lifecycle/platform boundary
(`unsafe`, system frameworks), AVFoundation and no FFmpeg (size, licensing, build
complexity), supported containers, video requires macOS 13, pause when hidden.

## 10. Phases

Each phase leaves the app working. Verify line = what must be true before moving on.

**Phase 0 — ADRs.** 0049, 0050, index updates.
Verify: links resolve; 0015 marked superseded.

**Phase 1 — safe loading** (section 5).
Verify: new filesystem and lifecycle tests; D1, D2 fixed.

**Phase 2 — registry and host behind the old renderer.**
Create `preview/{mod,provider,registry,host}.rs`. Register one temporary adapter
that wraps the existing `PreviewView` for each current type. Rewire `EditorView`
(presentation, toggle, sync, mirror placeholder), Explorer predicate, shell
install, session restore, command routing. Delete `preview_mode.rs` and
`PREVIEW_EXTENSIONS`.
Removal condition for the adapter: end of phase 3.
Verify: registry unit tests (duplicates, invalid descriptors, case, no
extension, dotfile, every row of the presentation table); a test iterating the
whole registry checking initial mode and toggle availability; existing editor and
workspace tests; visibility tests.

**Phase 3 — one provider per commit:** table, markdown, svg, image, pdf/html,
fallback. Move tests with the code. Then delete `preview.rs` and the adapter.
Verify: checklist 2.3; no reference to `PreviewView` remains.

**Phase 4 — defects** D4, D5, D6, D7, D8 (section 4.1, 3.4), image features.
Verify: one regression test each (local link emits `OpenPath`; GIF bytes passed
through; rotated JPEG fixture swaps dimensions; over-limit image rejected;
oversized animation falls back to a still).

**Phase 5 — media backend and audio.** Crate, contract, macOS implementation
without video frames, fake player, audio provider, transport, commands, context,
visibility pause, single playback.
Verify: fake-player tests in `editor-ui` (no autoplay, hide pauses, second player
pauses first, seek clamp, replay after end, disk change resets); a
`harness = false` integration test in `editor-media` that runs on the main thread,
writes a short WAV, loads it, reads the duration and a missing/garbage file error
(spin `NSRunLoop` while polling); crate-deps.

**Phase 6 — video.** First put one frame on screen in the running app. Then frame
polling, `surface`, rotation, color, macOS 13 gate.
Verify: format guard test; native check list (section 12).

**Phase 7 — docs and close-out.** Section 8.5, update the task status.
Verify: full gate, native matrix recorded.

## 11. Edge cases

| # | Case | Required behavior | Phase |
|---|---|---|---|
| E1 | `A.PNG`, no extension, dotfile such as `.md` with no stem | case-insensitive; `Path::extension` semantics, so a bare dotfile has none | 2 |
| E2 | Text file named `.png`; binary file named `.md` | image error placeholder with Reveal; binary `.md` → Fallback, never lossy text | 2, 3 |
| E3 | Rename or save under another extension | session dropped and re-resolved; no provider → Source | 2 |
| E4 | Untitled buffer | no preview (no path) | 2 |
| E5 | Toggle with unsaved edits | preview shows the buffer; Source keeps cursor, scroll, undo | 2 |
| E6 | Half-typed SVG, unterminated CSV quote | inline placeholder, toggle usable, no notification per keystroke | 3 |
| E7 | Fast typing in large Markdown/SVG/CSV | debounce, background work, stale results dropped | 3 |
| E8 | Buffer type above the editor limit | Fallback "too large" | 2 |
| E9 | PreviewOnly file: save, autosave, format-on-save, LSP, git gutter, recovery | all inactive, nothing written | 2 |
| E10 | 0-byte, truncated, corrupt file | error placeholder or Fallback, no panic | 3, 5 |
| E11 | Decompression bomb, huge image, huge animation | rejected by limits | 4 |
| E12 | File changed or atomically replaced | reload on next activation or Reload; player reset | 1, 5 |
| E13 | File deleted or volume unmounted | missing banner; playback stops | 2, 5 |
| E14 | Permission denied | readable error, one notification | 3 |
| E15 | iCloud placeholder or network volume | stays in Loading; UI never blocks | 5 |
| E16 | Peek tab reused for another file | old session and player disposed | 2, 5 |
| E17 | Tab hidden, Space switched, another pane zoomed, switched to Source | media pauses, no auto-resume | 2, 5 |
| E18 | Split panes of one document | one session; mirrors show the placeholder | 2 |
| E19 | Pane/tab/window closed, also while loading | player dropped, late callbacks harmless | 5 |
| E20 | Session restore with many media tabs | no autoplay, hidden tabs create nothing | 2, 5 |
| E21 | Unsupported codec in a supported container, DRM | `Failed` → Fallback with reason | 5 |
| E22 | Unknown or indefinite duration; end of file | seek disabled; replay from 0 | 5 |
| E23 | Video without audio; audio in a `.mp4`/`.mov` | video view decided by provider; audio-only content shows the audio layout (zero video size) | 6 |
| E24 | Rotated, odd-sized, HDR or 10-bit video | composition applies rotation and SDR 709/601; non-420f frames dropped | 6 |
| E25 | macOS 11/12 | video → Fallback with reason; audio works | 6 |
| E26 | Rapid slider drag | each change seeks; AVPlayer supersedes pending seeks **[verify]**; no feedback loop | 5 |
| E27 | `.mkv .webm .avi .ogg`, `.heic .avif` | unclaimed → Fallback if binary | 3 |
| E28 | `.ts` source file | stays TypeScript | 2 |
| E29 | Markdown link to missing file, executable or archive | normal open path: missing banner, or Fallback with Reveal only | 4 |
| E30 | Markdown remote images, SVG external refs, HTML scripts | not fetched, not executed in-app | 3 |
| E31 | Space/arrow keys | bound only in `MediaPreview`; text editing and focused inputs unaffected | 5 |
| E32 | Non-macOS build | no media providers; compiles | 5 |
| E33 | Theme switch while a preview is open | re-renders with the new palette | 3 |
| E34 | Remote media above 5 MiB | existing "too large" SSH notification | — |

## 12. Manual native checks (record each result)

Use disposable fixtures only; follow [`testing.md`](../../testing.md).

1. Open one file of every extension in section 4 from Explorer (single and double
   click, context "Open Preview").
2. Every item of checklist 2.3.
3. Toggle by button, `cmd-shift-v`, palette.
4. Split an image, a Markdown and a video tab; zoom panes; move between Spaces.
5. Video: landscape, portrait recorded on a phone, HDR, no audio track; compare
   colors with QuickTime Player; resize the window; open menus over the video.
6. Audio: each claimed format; switch tabs while playing; start a second medium.
7. Large video (> 1 GB): memory in Activity Monitor must not grow by the file size.
8. Close tabs repeatedly and watch memory for leaks (images and video).
9. Restart the app with preview tabs open.
10. Packaged bundle (`scripts/package-macos.sh`): audio and video play.

To make a rotated test clip without extra tools, copy a `.mov` and set the video
track matrix to 90° (Python, `-I`, paths as arguments):

```python
import struct, sys
data = bytearray(open(sys.argv[1], "rb").read()); i = 0
while (i := data.find(b"tkhd", i)) >= 0:
    version = data[i + 4]
    base = i + 8 + (32 if version == 1 else 20) + 16
    w, h = struct.unpack(">II", data[base + 36:base + 44])
    if w and h:
        data[base:base + 36] = struct.pack(">9i", 0, 0x10000, 0, -0x10000, 0, 0, h, 0, 0x40000000)
    i += 4
open(sys.argv[2], "wb").write(data)
```

## 13. Definition of done

- [ ] ADRs 0049 and 0050 accepted-form, 0015 superseded, docs updated.
- [ ] `preview.rs`, `preview_mode.rs`, `PREVIEW_EXTENSIONS` are gone.
- [ ] A new view-only provider needs only its module and one line in
      `builtin_registry` (plus tests).
- [ ] Toggle, initial mode and Explorer previewability come only from the registry.
- [ ] Checklist 2.3 holds; D1–D9 fixed or explicitly reported with reason.
- [ ] Audio and video play on macOS; hidden tabs are paused.
- [ ] Files above the editor limit are never loaded into memory by the editor.
- [ ] `scripts/check.sh` and `git diff --check` pass.
- [ ] Native checks of section 12 recorded, or listed as not performed.

## 14. Final report expected from the implementing agent

State: phases completed, commits, gate output, which **[verify]** items were
resolved and how, which manual checks were performed, deviations from this spec
with reasons, and anything left open.
