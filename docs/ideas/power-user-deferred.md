# Deferred power-user settings and extensions

Not implemented; each needs an owner contract before any settings key or UI is added (no placeholder settings).

- Terminal link policy (OSC 8): needs a typed link target, cell hit testing, scheme policy and a confirmation.
- SSH agent selection: needs an owner-scoped selection contract and status for the hosted transport.
- Character spacing and per-face fonts: needs a per-face font resolver and cell-width contract.
- Selection colors and copy animation: needs a selection-style owner and a copy-completion lifecycle.
- Smooth pixel scrolling: needs a fractional viewport contract in terminal-core.
- 256-color palette and Ghostty/iTerm theme import: needs a versioned theme schema owned by Theme.
- Updater channels and automatic install: needs signed channel metadata, rollback policy and consent UI.
- Hiding pane headers: needs alternate accessible action access and drag geometry.
- Quick terminal, macOS Dock/menu-bar modes: need a platform window service.
- Developer mode: needs an experimental-flag registry.
- Lua extensions: see `extensions-system.md`; need manifest, permission membrane, per-extension sandbox and unload leases.
