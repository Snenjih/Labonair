# 0029: Command id naming and legacy aliases

## Status

Accepted

Relates to: [0018](0018-open-command-and-submenu-contracts.md), [0015](0015-preview-merged-into-editor.md), [0007](0007-hosts-settings-page.md)

## Context

[ADR 0018](0018-open-command-and-submenu-contracts.md) makes the persisted action name the command identity and requires `namespace::Action` ids. The built-in table had drifted: 78 editor ids were `editor.kebab-case`, and several ids carried stale or foreign namespaces (`zed::OpenKeymap`, `connections::OpenHosts` although Hosts is a Settings page, `image_viewer::*` although preview merged into the editor, `diff::CopySelection`). Some Rust constants also carried a prefix that contradicted the id namespace (`DiffGoToHunk = "editor::GoToHunk"`, `EditorToggleSearchSelection = "search::ToggleSelection"`). Default keymaps, the settings keybind migrator and `Toggle File Explorer` (which actually toggles the primary dock) had the same drift.

## Decision

1. **Naming rule.** A command id is `namespace::PascalCase` (`^[a-z_]+::[A-Z][A-Za-z0-9]*$`). The namespace is the owning module (`editor`, `git`, `terminal`, `settings`, `keymap`, `tab`, `pane`, ...). A Rust constant whose name starts with a namespace word must live in that namespace (`EditorFoo` -> `editor::Foo`, `GitFoo` -> `git::Foo`); constants without such a prefix are unconstrained. Both rules are enforced by tests in `labonair-command-palette-core` and `labonair-shell`.
2. **Rename policy.** Only ids that violate the rule change. Conforming ids keep their names even when a different name would now be preferred. Constants are renamed only when they contradict their namespace.
3. **Renames.**
   - `editor.<kebab-case>` -> `editor::<PascalCase>` (78 ids, e.g. `editor.add-cursor` -> `editor::AddCursor`).
   - `zed::OpenKeymap` -> `keymap::OpenKeymap`; `connections::OpenHosts` -> `settings::OpenHosts` (the command opens the Settings Hosts page).
   - `image_viewer::{ZoomIn,ZoomOut,ResetZoom,ZoomToActualSize,ZoomToFit}` -> `editor::PreviewImage{...}` (preview is an editor mode, ADR 0015).
   - `diff::CopySelection` -> `git::CopySelection` (sibling of the other project-diff commands in `git::`).
   - Constants renamed to match their namespace: `Diff{SelectForCompare,CompareWithSelected,ClipboardWithSelection,GoToHunk,GoToPreviousHunk,ToggleSplit}` -> `Editor{...}` (`DiffClipboardWithSelection` -> `EditorDiffClipboardWithSelection`, `DiffToggleSplit` -> `EditorToggleSplitDiff`); `Diff{ToggleStaged,StageAndNext,UnstageAndNext,StageAll,UnstageAll,UndoRestore,RestoreAndNext,CopySelection}` -> `Git{...}`; `EditorToggleSearchSelection` -> `SearchToggleSelection`. Their ids are unchanged except where listed above.
4. **`LEGACY_ALIASES`.** `command_id.rs` keeps a table `old name -> new CommandId`. Aliases are resolved in `CommandId::from_action_name`/`canonical_action_name`, so every reader goes through one place: keymap loading (`keymap::runtime::command_for_action`, validation via `compatibility_action_names`), `command-palette-recent.json`, and the learning history (ids are rewritten to the new name on load). Aliases never become palette rows. Writers always emit the new name (keymap UI, settings v1->v2 keybind migrator, recents, learning). The shipped default keymaps must use current names only (tested).
5. **Removal condition.** Remove an alias two minor releases after the release that introduced the rename, or as soon as a keymap migrator rewrites user files on load, whichever the code implements first. Revisit on 2027-06-01.
6. **Debug commands.** `debug::*` commands (descriptors, handlers, menu actions) exist only under `cfg(debug_assertions)`; the Component Gallery row additionally under the `gallery` feature.
7. **Out of scope.** Moving the remaining id constants into their owner crates is a separate step already decided by ADR 0018.

## Consequences

- User keymaps, recents and learning history written with old names keep working; the first rewrite persists the new name.
- Newly added built-in ids fail the registry test unless they follow the rule.
- Palette title/category prefix duplication (`Diff: ...` in category `Diff`) is not addressed here.
