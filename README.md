<div align="center">
  <img src="packaging/macos/icon.png" width="112" height="112" alt="Labonair" />
  <h1>Labonair</h1>

  <p><strong>A native, keyboard-first workspace<br />for local and remote development and operations.</strong></p>

  <p>
    <a href="https://github.com/Snenjih/Labonair/releases"><img src="https://img.shields.io/github/v/release/Snenjih/Labonair?include_prereleases&label=release&color=blue" alt="Latest release" /></a>
    <a href="LICENSE"><img src="https://img.shields.io/badge/license-GPL--3.0--or--later-blue" alt="License: GPL-3.0-or-later" /></a>
    <img src="https://img.shields.io/badge/platform-macOS%20(Apple%20Silicon)-lightgrey" alt="Platform: macOS on Apple Silicon" />
    <img src="https://img.shields.io/badge/built%20with-Rust%20%2B%20GPUI-orange" alt="Built with Rust and GPUI" />
  </p>

  <p>
    <a href="#install">Install</a> ·
    <a href="docs/README.md">Docs</a> ·
    <a href="CHANGELOG.md">Changelog</a> ·
    <a href="CONTRIBUTING.md">Contributing</a> ·
    <a href="https://github.com/Snenjih/Labonair/discussions">Discussions</a>
  </p>
</div>

---

Your terminal, your servers, their files, your code and your Git history
usually live in five different apps. Labonair puts them in one window. It is
written in Rust on [GPUI](https://www.gpui.rs), the GPU-accelerated UI framework
behind Zed, with no Electron and no WebView.

> [!NOTE]
> Labonair is in early development. Expect rough edges, and expect settings and
> data formats to change between versions.

## Features

### Terminals and workspaces

- Local terminals in tabs and split panes, grouped into project or standalone workspaces.
- An optional background session host keeps sessions running after you close the window.

### Remote work

- Saved hosts, SSH terminals, jump hosts and port forwards.
- A two-pane SFTP browser with a transfer queue.
- Browse and edit files on a server like local ones.

### Code and Git

- A code editor with syntax highlighting and language servers.
- Source control, commit history and multi-file diffs, locally and over SSH.

### Made to be yours

- Command palette and fully editable key bindings.
- Color themes, icon themes and backgrounds.
- Scriptable with [Luau](docs/scripting.md), controllable from the [`labonair` CLI](docs/automation.md).
- An optional MCP bridge lets agents work in terminals you explicitly grant. It is off by default.

## Install

| Platform | Support |
| --- | --- |
| macOS on Apple Silicon (M1 or newer) | Supported |
| macOS on Intel | Not supported |
| Linux | Builds from source, no packaged release |
| Windows | Not supported |

**Homebrew** (signs the app for your Mac automatically):

```sh
brew install --cask snenjih/labonair/labonair
```

**Manual:**

1. Download `Labonair_<version>_arm64.dmg` from the [releases page](https://github.com/Snenjih/Labonair/releases/latest).
2. Open it and drag **Labonair** into **Applications**.
3. Labonair is not notarized by Apple yet, so macOS blocks it on first launch.
   Paste this into Terminal once to sign it for your Mac:

   ```sh
   xattr -cr /Applications/Labonair.app && codesign --force --deep --sign - /Applications/Labonair.app
   ```

4. Open Labonair.

This removes the download quarantine flag and applies a local (ad-hoc)
signature, which means Gatekeeper no longer checks the app. Only run it on a
copy you downloaded from this repository's releases.

## Build from source

The Rust toolchain is pinned in [`rust-toolchain.toml`](rust-toolchain.toml) and
installs itself through [rustup](https://rustup.rs).

- **macOS:** Xcode Command Line Tools and the Metal Toolchain
  (`xcodebuild -downloadComponent MetalToolchain`).
- **Linux:** Vulkan loader, libxkbcommon, Wayland/XCB, Fontconfig and OpenSSL
  development libraries.

```sh
git clone https://github.com/Snenjih/Labonair.git
cd Labonair
scripts/dev.sh
```

## Architecture

A Cargo workspace in which every product capability has one owning crate.
`crates/app` and `crates/shell` only compose them.

- [Product scope](docs/product.md)
- [Architecture](docs/architecture.md) and [who owns what](docs/modules.md)
- [Security model](docs/security.md)
- [Decision records](docs/adr/README.md)

## Contributing

Bug reports and focused pull requests are welcome. Please discuss larger
changes first. [CONTRIBUTING.md](CONTRIBUTING.md) explains how.

## Security

Please report vulnerabilities privately, not in a public issue. See
[SECURITY.md](SECURITY.md).

## License

Labonair is licensed under [GPL-3.0-or-later](LICENSE) with the
[additional terms](ADDITIONAL-TERMS.md). The Labonair name, logo and app icon
are not covered by the GPL; see [TRADEMARK.md](TRADEMARK.md).

> Based on Labonair by Snenjih — https://labonair.dev
