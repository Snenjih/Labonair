# ADR 0009: Multi-hop jump routes and port forwards

## Status

Accepted

## Context

A host's jump host can itself have a jump host, and users need local, remote and dynamic port forwards with visible state. Both are SSH connection capabilities that need typed contracts, prompts for hops and background sessions that have no tab-owned prompt UI, and a statusbar item (permanent chrome).

## Decision

1. **Routes are resolved chains.** `hosts.jump_host_id` is the only persisted link (ssh `-J` semantics). `labonair_ssh_transport::client::resolve_jump_chain` follows it and returns the hops outermost first, or a `JumpRouteError` (`Cycle`, `TooDeep` at `MAX_JUMP_HOPS` = 8, `Missing`, `SelfJump`). The Hosts form uses the same rule. The transport dials hop 1, then opens `direct-tcpip` through each session to the next hop and finally to the target. Targets, hops, connection tests and forwards all resolve credential, stored secret and keep-alive through `labonair_ssh_transport::host_auth::resolve_host_auth`.
2. **Hop sessions** use ids `{session_id}_jump{n}` (`labonair_ssh::hop_session_id` / `split_hop_session_id`); everything that maps events to tabs strips the suffix first. Errors and prompts name the hop (label and index/total).
3. **Prompts go through a broker.** Hop and forward sessions ask host-key trust, password and passphrase questions through `labonair_ssh_transport::prompts::PromptBroker`, which publishes a `PendingPrompt` (`labonair_ssh::PromptKind`, `HopInfo`, `PromptAnswer`) and times out after 300 s. Stored hop secrets are used first; hop host keys use the same known-hosts check as the main hop. That check reports a mismatch whenever a different key of any algorithm is recorded for `host:port`, and fails the connect when `known_hosts` cannot be read or parsed. Terminal connects show hop prompts in the tab's loading screen (`SshConnectionEvent::HopPrompt`, `SshConnectionService::answer_prompt`); forwards surface them as `ForwardState::AwaitingInput` (`SshForwardService::answer_prompt`).
4. **Forwards are a first-class capability.** The contract lives in `labonair-ssh`: `ForwardSpec` with `ForwardKind` `Local` | `Remote` | `Dynamic` (a local SOCKS5 proxy), `ForwardLifetime` `WithConnection` | `Pinned`, `ForwardState`, `ForwardInfo` and the `SshForwardService` trait (`open`, `close`, `restart`, `answer_prompt`, `attach_host`, `detach_host`, `list`, `revision`). `listen_port` 0 picks a free port, reported as `bound_port`. Consumers wait on `revision()` and re-read `list()`; nothing polls.
5. **Engine.** `labonair-ssh-transport::forwards` keeps one SSH session per host, through the host's full jump route, shared by its forwards. Bind failures report a descriptive `Failed` reason. A lost connection moves the host's forwards to `Reconnecting` with exponential backoff (1 s to 30 s) while `forwards.autoReconnect` is on. Remote forwards use `tcpip-forward`.
6. **Lifetime.** `WithConnection` forwards start on `attach_host` (any SSH or SFTP connection) and stop when the last connection calls `detach_host`; each `attach_host` is balanced by exactly one `detach_host`. `Pinned` forwards run until closed. Forwards run in the server ([ADR 0007](0007-server-authoritative-workspace.md)); a server holding a forward is not idle ([ADR 0006](0006-session-host.md)). The wire messages are in [`host-protocol.md`](../host-protocol.md).
7. **Persistence.** Saved forwards are a JSON array (`SavedForward`, `labonair-forwards::saved`) in the `hosts.tunnels` column; ad-hoc forwards are runtime-only and can be saved to a host.
8. **Ownership.** `labonair-forwards` is GPUI-free (quick-spec parser for `-L` / `-R` / `-D`, validation, saved-forward codec, command metadata and submenu builders); `labonair-forwards-ui` owns the view, statusbar item, popover, editor and prompt dialog. `labonair-hosts` only stores the column.
9. **Surfaces.** The statusbar item `forwards` (right side, order 15) is shown only while a forward exists. The palette offers `Port Forwards: New…`, `Start Saved…`, `Stop…`, `Stop All`, `Manage`, `Jump Hosts: Edit Route…` and `Open SSH via…` (a one-off route override, not persisted). Routes are shown in the tab title, tab hover, loading screen and hosts list (`HostView::route_labels`); jump hosts have no statusbar item or menu of their own. Failures and prompts use the Notifications registry.
10. **Settings** (`connections` group, flat keys): `forwardsDefaultListenHost` (`127.0.0.1`), `forwardsAutoReconnect` (`true`), `forwardsConfirmPublicBind` (`true`; a non-loopback bind asks for confirmation).
11. **Security.** Forward commands use the Universal Command Registry and host-access policy for same-user automation. Consumers decide separately whether to expose them to AI or MCP tools. Secrets never enter `ForwardInfo`, logs or persisted forward JSON.

## Consequences

- Configured chains work end to end and hop failures name the hop.
- Forwards show real state, reconnect, and survive tab closes when pinned.
- `labonair-forwards` and `labonair-forwards-ui` depend only on the contract and UI foundation crates listed in `scripts/crate-graph.toml`.
- Production paths are covered by the in-process russh test `forwards_e2e`; the UI is not verified against a real multi-hop network.
