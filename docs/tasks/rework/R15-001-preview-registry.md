# R15-001: Modular preview system (registry) with audio and video

## Status

`⬜ Todo` — specified, nothing implemented.

## Owner

- Module: Editor (`labonair-editor-ui`; new sibling `labonair-editor-media`)
- Capability-matrix row: [`../../modules.md`](../../modules.md) (Editor)
- Composition entry point: preview registry install in `labonair-shell` bootstrap

## Goal

The Editor's previews become providers behind a registry, so a new file type is
one module plus one registration line. All current previews move into it; audio
and video playback are added on macOS.

## Specification

Everything needed to implement this task (current state, contracts, verified
media APIs, phases, edge cases, checks, definition of done) is in
[R15-001-preview-registry-spec.md](R15-001-preview-registry-spec.md). It is the
only plan; keep details there.

## Decisions (user, 2026-12-03)

- Media pauses when its tab is not visible.
- PDF and HTML keep opening externally.
- No FFmpeg; keep it simple.
