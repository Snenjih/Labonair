# R15-001 — Modular preview registry, audio and video

Status: open (nothing implemented; `preview.rs` is still 2,786 lines, `crates/editor-media` does not exist)
Owner crate: `labonair-editor-ui` (registry, providers); new UI-free `labonair-editor-media` (macOS AVFoundation backend)

## Goal

The Editor's Preview form becomes providers behind a registry: a new file type is one provider module plus one registration line. All current previews (image, svg, markdown, table, pdf/html external) move into it; audio and video playback are added on macOS.

Decisions (user, 2026-12-03): media pauses when its tab is not visible, never autoplays, no resume; PDF and HTML keep opening externally; no FFmpeg (AVFoundation only); one provider per extension, no priorities; only one medium plays at a time; position/volume/zoom are not persisted. Out of scope: PDF/HTML rendering, hex/archive/font viewers, side-by-side source+preview, third-party/Lua providers, Linux playback, HEIC/AVIF, mkv/webm/avi/ogg, subtitles, fullscreen, playback speed, raising the 5 MiB remote edit limit.

Before code: write two ADRs (next free numbers). Registry ADR: contract, descriptor-driven modes, fallback, visibility rule, Explorer predicate injection, `CommandContext::MediaPreview`. Media ADR: new crate boundary (`unsafe`, system frameworks), AVFoundation, video needs macOS 13, pause when hidden.

## Contracts

- `PreviewDescriptor { id ("preview.*", unique), title, extensions (lower case, no dot, unique across providers), input: Buffer | File, modes: PreviewOnly | Toggle{default} }`. `Buffer` requires `Toggle`. Registration validates this and returns `RegistryError` (no panic).
- `PreviewProvider::{descriptor, create}`; each provider view implements `PreviewContent`: `update_input(PreviewInput::{Buffer{path,language,snapshot} | File{path}})`, `command(PreviewCommand::{Zoom(..)|Media(..)}, viewport)`, `visibility_changed(bool)`, `reveal_fragment(&str)`; emits `PreviewEvent::{OpenPath{path,fragment} | Failed{title,message,details}}`. Object-safe `PreviewHandle` wraps `Entity<T>`.
- `PreviewRegistry::{register, for_path (case-insensitive), is_previewable, skips_text_load, initial_mode, presentation}`; `Presentation::{Source{can_toggle}, Preview{provider,can_toggle}, Fallback{reason: Binary|TooLarge}}`. Rules: no provider + Binary/TooLarge = Fallback; no provider otherwise = Source, no toggle; Buffer provider + Binary/TooLarge = Fallback; File+PreviewOnly + Missing/Error = Source (file-status banner), other except Loading = Preview.
- `builtin_registry()` and `install(registry, cx)` (GPUI global `Rc`); shell bootstrap calls them once before any editor exists; `EditorView::new*` captures the `Rc`.
- Host `PreviewSession` (owned by `EditorView`, replaces `view_mode/preview/preview_synced/preview_disk_dirty`): created lazily in render, dropped when provider or path changes; Buffer input sent on revision change (debounce ~150 ms), File input on path or disk-generation change; switching to Source keeps the session and calls `set_visible(false)`. `Failed` becomes one notification (source `preview`, dedupe key `preview:{provider}:{path}`); content errors while typing (half-written SVG, open CSV quote) show an inline placeholder and no event. `OpenPath` becomes `EditorEvent::PreviewOpenPath`, queued via Workspace `pending_open`, opens the file in Preview if it has one, then `reveal_fragment`.
- Visibility: `Workspace::sync_preview_visibility` (visible = panes of the active tab of the active Space, only the zoomed pane if zoomed) calls `EditorView::set_visible` only on change; triggered by `cx.observe_self`, not from render. Hidden tabs never create a session.
- Split panes: one document = one session and one mode, hosted by the focused group; mirror panes show the toolbar plus "Preview is shown in the focused pane". Never render the same preview entity twice.
- Providers: `preview.image` (png jpg jpeg gif webp bmp ico tif tiff; File, PreviewOnly), `preview.svg` / `preview.markdown` / `preview.table` (svg; md markdown; csv tsv ssv psv; Buffer, Toggle default Source), `preview.pdf` / `preview.html` (File; external button), `preview.audio` (mp3 m4a aac wav aif aiff flac caf), `preview.video` (mp4 m4v mov), `preview.fallback` (not extension-registered; file name, size, reason, "Reveal in Finder" only, never "Open externally"). `txt`/`text`/`.ts` get no provider. Remote URLs keep going to `cx.open_url`; drop the URL/embedded paths.
- Commands: keep `editor::TogglePreview` and `editor::PreviewImage*`; `PreviewImageAction` becomes `PreviewCommand::Zoom`. New `editor::PreviewPlayPause` (space), `PreviewSeekForward` (right, +5 s), `PreviewSeekBackward` (left, -5 s), `PreviewToggleMute` (m), bound only in new `CommandContext::MediaPreview` (`key_context("Preview MediaPreview")`). A provider needing new keyboard commands adds a `PreviewCommand` variant; state this exception in `docs/registries.md`.
- Explorer: remove `PREVIEW_EXTENSIONS`/`is_previewable` from `explorer-host`; add `ExplorerHost::with_previewable(Fn(&Path)->bool)` (default false) wired by the shell to the registry; drops the `editor-ui -> explorer-host` edge.
- Session: `EditorPaneState.preview` stays the persisted boolean; restore sets Preview only if the path has a toggle.
- Crate graph: add `crates/editor-media` (owner `editor`, role `service`, layer `product`) to `scripts/crate-graph.toml`, as an edge of `labonair-editor-ui`; remove the `explorer-host` edge. Update `docs/modules.md`, `architecture.md`, `registries.md` ("Preview registry" + how to add a provider), `gotchas.md`, `README.md`.

## Loading and lifecycle (phase 1)

- `crates/filesystem/src/file.rs`: check `meta.len()` against the limit before any full read (today `std::fs::read` runs first); one streaming content-hash identity (FNV-1a, same result as `storage_content_hash`) used by both load and stat, capped at `MAX_HASHED_BYTES = 512 MiB` (above: metadata-derived); add `probe_file_sync` (metadata only; size + mtime + unix inode).
- `crates/editor/src/lifecycle.rs`: allow `Binary | TooLarge -> ReloadNeeded` (a changed binary or too-large file currently yields "File change detection failed"; write the failing test first).
- For `skips_text_load` paths: probe off-thread, `Document::from_uneditable(.., FileState::Binary, ..)`, no language services/git gutter/syntax/session recovery, `check_external`/reload use the probe, save is a silent no-op, explicit "Reload" re-probes.

## Behavior that must survive (regression list)

Image: zoom Fit / 100% / Scale clamped 0.05-8.0, fit never upscales; buttons and step x0.8 / x1.25; click level to type a percentage (Enter/Escape), right-click resets; Cmd/Ctrl+scroll zoom around pointer (x1.1 / x0.9); pan by left/middle drag; checkerboard for visible area only; metadata line `W x H . FORMAT . N bpp . size` honoring `editor.image_viewer_unit`. SVG: follows unsaved buffer, resvg off-thread, initial raster edge <= 2048, zoom re-raster debounced 150 ms edge <= 4096, source limit 16 MiB, no external refs. Markdown: follows buffer; headings, lists, quotes, rules, pipe tables, fenced code (highlighted, blocks <= 512 KiB), inline styles, local images only (off-thread, within 640x480); links `http/https/mailto` open externally, `#anchor` scrolls (slugs with -1, -2), other schemes ignored. Table: delimiter by extension, quoted fields, embedded newlines, error on unterminated quote, first 1000 rows with "Showing first N of M rows . C columns", header row styled, 180 px columns, both scroll axes. General: "Open externally" and "Reload", `load_generation` guard against stale results. Move the existing tests with the code; only the `is_previewable`/URL-resolution tests are obsolete.

## Defects to fix on the way

- D2 as above. D3: `PREVIEW_EXTENSIONS` and `classify` drifted (`txt`, `text`); the registry removes it.
- D4: a local Markdown link replaces the embedded preview content while the tab still belongs to the original file; emit `OpenPath` instead.
- D5: raster images are re-encoded to PNG, losing GIF/WebP animation; pass original bytes to `gpui::Image::from_bytes` and give the `img` an element id; animate only if file <= 20 MiB and w x h <= 4096^2 (mark with a `ponytail:` comment), else show the first frame.
- D6/D7: decode with `image::Limits` (max 16,384 x 16,384, max_alloc 512 MiB), check metadata size first (limit 128 MiB), apply EXIF orientation (`decoder.orientation()` + `apply_orientation`); add `tiff`, `ico` to the workspace `image` features.
- D8: release GPUI image assets (`Image::remove_asset`, `App::drop_image`) when replaced or on view release, including each SVG zoom raster. Verify which call actually frees texture memory.
- D9: a mirror pane of a document in Preview mode renders the text mirror (empty for binaries); confirm in the app, fix as in "Split panes".

## Media backend (`labonair-editor-media`, UI-free)

`SUPPORTED = cfg!(target_os = "macos")`; `MediaStatus::{Loading, Ready{duration, video size}, Failed(String)}`; `PlayerState {status, playing, ended, position, volume, muted}`; trait `MediaPlayer {poll, play (seeks to 0 first when ended), pause, seek (clamped), set_volume, set_muted, take_frame (macOS: Option<CVPixelBuffer>)}`; `open(path)`. Two implementations: AVFoundation (`macos.rs`) and a fake (`fake.rs`, feature `test-support`) for `editor-ui` tests. Players are not `Send`; they live in a foreground entity. `open` errors off the main thread (`MainThreadMarker::new()` is `None`).

Dependencies (compiled in a throwaway spike on macOS 26.7.3 / Rust 1.95.0; resolution inside the workspace is not verified): `objc2 0.6`, `objc2-foundation 0.3`, `objc2-av-foundation 0.3.2` (default-features off; features `std AVAsset AVAssetTrack AVPlayer AVPlayerItem AVPlayerItemOutput AVVideoComposition block2 objc2-core-foundation objc2-core-graphics objc2-core-media objc2-core-video`; without `objc2-core-media` the time/duration/seek/pixel-buffer APIs are missing), `objc2-core-media/-core-video/-core-foundation 0.3.2`, `block2 0.6`, `core-video 0.4.3` and `core-foundation =0.10.0` (the versions GPUI uses; no second copy).

Verified API facts (spike, 2026-12-03):

- Request pixel format `420YpCbCr8BiPlanarFullRange` (`420f`, 2 planes) plus Metal compatibility and IOSurface properties. Vendored GPUI asserts that format in `metal_renderer.rs::draw_surfaces` and unwraps texture creation: check `get_pixel_format()` and drop any other frame.
- Without a video composition a rotated clip arrives unrotated; with one from the asset it arrives rotated and `presentationSize` agrees. For audio-only assets the composition is non-nil with `renderSize` 0x0, so set a composition only when `renderSize` > 0; "has video" = non-zero size.
- `videoCompositionWithPropertiesOfAsset:completionHandler:` completes off the main thread (hand the result over through a channel, read in `poll`; wrap the pointer in a type that releases on drop if never read) and is macOS 13+. Check `respondsToSelector`; below 13 video falls back to the Fallback provider, audio still works. The app's `LSMinimumSystemVersion` is 11.0; do not raise it without asking.
- HD output is tagged BT.709 but GPUI's surface shader uses a fixed BT.601 full-range matrix: set composition primaries 709, transfer 709, matrix 601.
- Empty or random files fail with "Cannot Open" and `AVPlayerItemStatus::Failed`: map to `Failed(reason)`. A composition failure on an item that later becomes ready must not fail playback.
- A paused item delivers a first frame, and a new one after seeking while paused: after load/seek keep polling until a frame arrives (cap ~1 s). At end of file a bare `play()` does nothing: seek to zero first.
- Paths with spaces, `#`, `%20`, non-ASCII work via `NSURL::fileURLWithPath`; never build URL strings.
- Seek with `seekToTime_toleranceBefore_toleranceAfter(CMTime::with_seconds(s, 600), kCMTimeZero, kCMTimeZero)`. Frames: `hasNewPixelBufferForItemTime` then `copyPixelBufferForItemTime_itemTimeForDisplay`; wrap with `CVPixelBuffer::wrap_under_get_rule`. Duration NaN/indefinite = `None`.

Not verified: GPUI painting these frames in a window, colors on screen, HDR appearance, mp3/m4a/aac/wav/flac/caf decoding, DRM files. Phase 6 starts with a minimal on-screen check.

## Media UI

- Register audio/video providers only when `SUPPORTED`; otherwise those types fall through to Fallback.
- Video = `gpui::surface(frame).object_fit(Contain).size_full()` above a transport bar (`surface` ignores corner radii); audio = centered name and size above the same bar. Bar from `labonair-ui-kit`: play/pause, position slider, `m:ss / m:ss` (`h:mm:ss` from one hour, `--:--` unknown), mute, volume slider, "Open externally", "Reveal". Text sizes via `labonair_ui_kit::ui_text` (`crates/shell/tests/typography_guard.rs` rejects literal `.text_size(px(..))`).
- gpui-component 0.5.1 sliders emit only `Change` (no release event): 0..1 fraction; while playing push position with `SliderState::set_value` in render but not within ~300 ms of a user change; seek disabled when duration is unknown.
- One spawned tick task per view, only while loading/playing/waiting for a frame (~16 ms video, 200 ms audio), notify only on a new frame or state change.
- Never autoplay (peek tabs and session restore included); `visibility_changed(false)` pauses, becoming visible does not resume; one playing medium app-wide (GPUI global holding a `WeakEntity`); disk change disposes the player and creates a new paused one at 0; view release pauses and drops it.
- Remote files are copied to a temp file with the original name; `ssh-transport` caps this at 5 MiB (`MAX_REMOTE_READ_BYTES`); keep it.
- Keep the non-macOS build compiling through `cfg(target_os = "macos")` (CI has an informational Linux `cargo check`).

## Phases (each ends green)

0. ADRs and index updates. 1. Safe loading (above); tests: sparse file above `MAX_HASHED_BYTES` loads as TooLarge unread, load/stat identity agree below and above the cap, probe works without touching content, D2 regression. 2. Registry + host behind the old renderer with one temporary adapter wrapping `PreviewView` per type (remove at the end of phase 3); rewire `EditorView`, Explorer predicate, shell install, session restore, command routing, mirror placeholder; delete `preview_mode.rs`; tests: every presentation-table row, duplicates/invalid descriptors, case, dotfile, an iteration over the whole registry, visibility (tab switch, Space switch, zoom another pane, close pane). 3. One provider per commit: table, markdown, svg, image, pdf/html, fallback; then delete `preview.rs` and the adapter. 4. D4-D8 with one regression test each (local link emits `OpenPath`; GIF bytes pass through; rotated JPEG swaps dimensions; over-limit image rejected; oversized animation falls back to a still). 5. Media backend + audio: fake-player tests (no autoplay, hide pauses, second player pauses first, seek clamp, replay after end, disk change resets) and a `harness = false` integration test in `editor-media` on the main thread (writes a short WAV, reads duration, garbage-file error; spin `NSRunLoop` while polling). 6. Video (first one frame on screen, then polling, `surface`, rotation, color, macOS 13 gate; format guard test). 7. Docs and close-out.

## Edge cases to cover

Case-insensitive extension, bare dotfile has none; text file named `.png` -> image error placeholder with Reveal; binary `.md` -> Fallback; rename/save under another extension re-resolves; untitled buffer has no preview; toggle with unsaved edits previews the buffer and Source keeps cursor/scroll/undo; PreviewOnly files never save/autosave/format/LSP/git-gutter/recover; 0-byte/truncated/corrupt files give placeholder or Fallback; file changed, deleted or on an unmounted volume; permission denied (one notification); iCloud placeholder stays Loading without blocking; peek tab reused for another file disposes the old session; session restore with many media tabs creates nothing hidden; unsupported codec or DRM -> Fallback with reason; video without audio and audio in mp4/mov (zero video size = audio layout); rotated, odd-sized, HDR/10-bit video (non-420f frames dropped); macOS 11/12 video -> Fallback; rapid slider drag (AVPlayer supersedes pending seeks, unverified); Markdown link to missing/executable/archive uses the normal open path; no remote images or script execution in-app; space/arrow keys only bound in `MediaPreview`; theme switch re-renders; remote media over 5 MiB uses the existing "too large" notification.

## Done criteria

- [ ] ADRs accepted, docs updated (including the preview note in `docs/modules.md`).
- [ ] `preview.rs`, `preview_mode.rs`, `PREVIEW_EXTENSIONS` gone; a new view-only provider needs only its module and one registration line.
- [ ] Toggle, initial mode and Explorer previewability come only from the registry; regression list holds; D1-D9 fixed or reported.
- [ ] Audio and video play on macOS, hidden tabs are paused; files above the editor limit are never loaded into memory by the editor.
- [ ] Native checks recorded (add them to `native-verification.md` when starting): every extension from Explorer (single/double click, "Open Preview"); toggle by button, Cmd-Shift-V, palette; split image/markdown/video, zoom panes, switch Spaces; video landscape, phone-portrait, HDR, no audio, colors vs QuickTime; each audio format, tab switch while playing, second medium; >1 GB video memory stays flat; repeated tab close leak check; restart with preview tabs; packaged bundle plays media.
- [ ] `scripts/check.sh` and `git diff --check` pass.
