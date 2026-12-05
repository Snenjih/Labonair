# ADR 0051: Conditional Settings Rows and One Density Control

## Status

Accepted

## Context

Settings showed rows that had no effect in the current configuration (glass
sliders in the Classic style, Vim options in normal mode, minimap options with
the minimap off). Three controls used the words "comfortable" and "compact":
`appearance.uiDensity`, `appearance.tabDensity` and `appearance.paneLayout`.

## Decision

- Settings UI visibility is one declarative table in `labonair-settings-ui`
  (`visibility.rs`): rows, controlling rows and a test on the controllers'
  effective values. A row is shown while any controller is shown and passes, so
  dependencies chain. Pages, sidebar sections and sub-page entry rows all follow
  the table and update on the next frame after any write.
- Hiding is presentation only. Stored values are never rewritten, config files,
  scripts and deep links keep working. Search hits and deep links on a hidden
  row resolve to the control that would show it.
- Capability-owned surfaces apply the same principle in their own view (the
  background editor shows image options only with an image selected).
- `appearance.uiDensity` is the only density setting. `appearance.tabDensity`
  is removed: `compact` UI density gives compact tabs, anything else
  comfortable tabs. There is no migration; an old `tabDensity` key is ignored
  as an unknown key.
- `appearance.paneLayout` keeps its stored values (`comfortable`, `compact`) and
  is labelled as a visual choice: "Pane style", "Cards" or "Flush".

## Consequences

- A new dependent setting needs one table entry; a test rejects unknown paths.
- Runtime editor toggles (for example turning inlay hints on for one editor) do
  not reveal rows; the table follows stored values.
- Someone who combined compact tabs with a default UI density gets comfortable
  tabs.
