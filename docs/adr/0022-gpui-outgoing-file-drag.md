# ADR 0022: GPUI outgoing file drags

## Status

Accepted

## Context

Vendored GPUI only receives external file drops. Dragging a file out of a window (for example a remote SFTP entry into Finder) needs an OS drag session, and remote files do not exist locally when the drag starts.

## Decision

1. `Window::start_file_drag(FileDragRequest) -> Result<(), FileDragError>` and the `PlatformWindow::start_file_drag` method start an OS drag session. The types live in `vendor/gpui/src/platform/file_drag.rs`.
2. A request is a non-empty list of `FileDragItem`: `Local` (absolute path of an existing file, copied by the drop target) or `Promise` (a single-component file name, a `FilePromiseKind` of file or directory, and a `FnOnce(&Path) -> Result<(), String> + Send` provider). Constructors reject invalid values.
3. The call is valid only while a mouse-down or mouse-drag event is handled; otherwise it returns `NoMouseEvent`.
4. macOS: items are `NSDraggingItem`s over file URLs or `NSFilePromiseProvider`s. Each promise has its own delegate (`NSFilePromiseProviderDelegate`) that runs the provider on a private `NSOperationQueue`, never the main thread, and reports its error through the completion handler. The source allows copy only.
5. Other platforms use the trait default and return `FileDragError::Unsupported`.

## Consequences

- Callers must run promise providers that block (SFTP) without touching GPUI state; they only get the destination path.
- A promise is fulfilled at most once; a second write request fails.
- Linux and Windows need their own implementation behind the same trait method.
