# R14-012 — WP11 Lua extensions

## Status

Deferred by [ADR 0046](../../adr/0046-deferred-power-user-settings-and-extensions.md)

## Owner

Future `extensions` capability with its own sandbox and lifecycle; it must not
reuse the user `init.lua` worker as an extension permission boundary.

## Decision

No extension crate, package install path, manifest, or permission API was
introduced. The existing scripting runtime has no per-extension sandbox,
permission membrane, or revocable registration leases. ADR 0046 records the
required threat model and re-entry conditions.

## Re-entry conditions

- Threat model and versioned local package manifest.
- Path-traversal/symlink-safe install and recoverable local store.
- Per-extension sandbox budgets and absent-by-default permission APIs.
- Consent and re-consent flow for permission growth.
- Owner-routed contributions with clean disable/uninstall removal.
- Install validation, isolation, budget, and unregistration tests.
