# editor-followups - editing, Git gutter and save-policy gaps

Status: open
Owner crate: `labonair-editor`, `labonair-editor-ui` (bridge: `crates/workspace/src/editor_git_bridge.rs`)

## Goal

Close the missing coverage of the implemented editor features (editing commands, Git gutter and hunk actions, save policies).

## Open acceptance items

- [ ] Every editing command is registered by the Editor owner (`crates/editor/src/command_provider.rs`) with a working keymap override (not audited).
- [ ] Multi-selection operations behave deterministically and undo transactionally on folded and wrapped views (not tested).
- [ ] Native visual check of editing on a real window.
- [ ] Gutter stays aligned after reload and external file change (test or native check).
- [ ] Stage/unstage/discard failures reach the Notifications registry; no inline error surface.
- [ ] `editorGit*` settings have owner, type, default, scope, validation and reset records in `docs/settings.md`.
- [ ] Native visual check of gutter and hunk menu.
- [ ] Tests for autosave and format-on-save failure recovery and for conflict safety (external change while autosave is pending) in `editor-ui`.
- [ ] Opt-in trim-trailing-whitespace and final-newline policies are tested to preserve EOL, BOM and encoding (`policy.rs` only tests the defaults and the autosave clamp).
- [ ] P2 editor capabilities are either implemented or listed once as deferred (in `docs/modules.md` Editor row); remove any dead command or setting.
- [ ] Native visual check of breadcrumbs and save-policy settings.

## Verification gates

scripts/check.sh and git diff --check (plus focused tests)
