# ADR 0003: Settings hold values and host owner surfaces inline

## Status

Accepted

## Context

Settings contain values only ([ADR 0001](0001-modular-product-architecture.md)), yet users expect one Settings window for themes, icon themes, background options and host management instead of pop-ups, palette-only pickers and a dedicated Hosts tab. Hosts and credentials are edited occasionally and are not a working surface.

## Decision

1. Settings may render owner surfaces inline. A `SettingsSurface` registered by its owner (`labonair_settings::SettingsSurfaceRegistry`) has `SettingsSurfaceMode::Inline`; the Settings window embeds the owner's view in a page section. State, persistence and behavior stay with the owner; Settings stores no theme, background, host or credential data.
2. Settings must not own non-settings state, and no feature may add a parallel Settings category. Hosting an owner surface inline is allowed.
3. The category order is Sessions & Host, General, Appearance, Themes, Editor, Terminal, Languages & Tools, Search & Files, then the owner pages Keymap and Hosts (`FIRST_OWNER_PAGE_INDEX` = 8). Pages group values and inline owner surfaces into cards.
4. The Themes page embeds the theme owner's color-theme and icon-theme surfaces and the Background owner's image editor.
5. Every theme family provides a light and a dark variant. Incomplete family files are rejected at load with a notification.
6. Hosts and credentials management is the `Hosts` page, registered by `labonair_hosts_ui::register_settings_surfaces` as an inline `full_page` surface: Settings gives the view the whole content area, the view scrolls itself and owns the keyboard (typing there is not Settings search). There is no Hosts workspace tab.
7. `labonair-hosts` owns the host model and store, `labonair-credentials` owns credentials, `labonair-hosts-ui` owns `HostManagerView`. One `HostManagerView` entity exists: `Workspace` keeps it as the live host-data hub and Settings embeds the same entity.
8. The Hosts page has a list (search, `Hosts | Credentials` switch, filters, sort) and a detail sub-page per host or credential. Detail pages autosave with a status badge; a new host is created once it has an address, a new credential once it has a name.
9. Every entry point (`OpenHosts` command, titlebar global menu, "Edit Host" in the SSH loading screen, "All hosts…" in the new-tab menu) opens Settings on the `hosts` page via `WorkspaceEvent::OpenHosts`. Host selection for connecting stays in the command-palette Hosts submenu.
10. The Keymap owner registers `KeymapManagementView` as an inline `full_page` surface on the `Keymap` page. The titlebar global menu, `Open Keymap` command and Settings search open that page. Keymap management is not a workspace tab; editing the raw `keymap.json` still opens that file in an Editor tab.

## Consequences

- A new owner page needs a registered surface, not a Settings change.
- Deleting a credential resets hosts that authenticated through it to password authentication (owned by `labonair-credentials`).
