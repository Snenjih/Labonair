# ADR 0015: Local language servers

## Status

Accepted

## Context

Local files get language intelligence from external server processes. Starting a process because a file was opened is a security boundary: the project directory is untrusted input.

## Decision

1. `labonair-editor` owns the servers (`LanguageServers`). The editor view acquires one for its local document; Workspace only hands the shared handle to views and shuts it down on quit.
2. The server table is built in (`ServerSpec`): `rust-analyzer`, `clangd`, `gopls`, `pyright-langserver`, `typescript-language-server`. No user or project setting names a command, argument or environment value.
3. A server starts only if its binary is in an absolute `PATH` entry outside the project root. The `PATH` is the process's plus the entries of the user's login shell (`$SHELL -l -i`, resolved once off the UI thread with a 5 s limit), so an app started from the Dock finds what a terminal finds. If the login shell fails, the process `PATH` alone is used. Nothing is downloaded. A missing binary is silent.
4. One process runs per project root and server, and stops when its last document closes or the app quits.
5. A server that fails to start or crashes is reported once through the problem and notification registries and is not started again until the app restarts. The `Restart language server` command stays available for a crashed one.
6. `rust-analyzer` runs, in trusted projects too, without build scripts, proc macros and checks, and with the compiler and wrappers fixed by environment so project Cargo configuration cannot replace them. `gopls` does not download toolchains.
7. Project trust: when a Space with a local folder is opened and that folder has no answer, Workspace asks once whether it is trusted. Yes and no are stored by canonical path in `trusted_projects.json` in the app data directory, never in the project. Dismissing stores nothing; the question returns when the Space is opened again. Remote Spaces are not asked. If the file exists but cannot be read or parsed, no server starts anywhere, nobody is asked, the file is left untouched and the failure is reported when a server would have started.
8. For a file, the most specific folder containing it that has an answer, or is an open Space folder awaiting one, decides. Only a yes permits a server. A symlinked file must be permitted both where it lies and where it points. Answers apply to open editors without a restart.
9. Files outside every such folder get servers, except from servers that execute project code (`typescript-language-server`, which loads the project's TypeScript). Those start only inside a trusted folder and are never rooted above it.
10. Remote files, including their staged local copies, get no server.

## Consequences

- Rust diagnostics exclude compiler checks and macro expansion.
- Outside Space folders a server that reads project configuration is trusted with it. Adding a server or relaxing item 6 or 9 needs this ADR changed.
- Node resolves modules upward, so a project without its own TypeScript can load one from a parent of the trusted folder.
- A server whose directory is in neither `PATH` is not found.
- The login shell runs the user's shell start-up files once per app run.
