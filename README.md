<p align="center">
  <img src="./packaging/icons/hicolor/256x256/apps/local.lilt.Launcher.png" width="116" height="116" alt="">
</p>

<h1 align="center">Lilt</h1>

<p align="center">
  <strong>One shortcut. A few letters. Enter.</strong><br>
  A keyboard-driven app launcher for Linux, from GNOME on Ubuntu to Hyprland on Arch.
</p>

<p align="center">
  <a href="#quick-start">Install</a> ·
  <a href="https://github.com/kodejeet/lilt/releases">Releases</a> ·
  <a href="#controls">Controls</a> ·
  <a href="#compatibility">Wayland &amp; X11</a> ·
  <a href="./docs/benchmarks.md">Benchmarks</a> ·
  <a href="https://kodejeet.github.io/lilt/">Site</a>
</p>

<p align="center">
  <img src="./docs/midnight-glass.webp" width="680" alt="Lilt in Midnight Glass with System Monitor selected above six other applications">
</p>

## Quick start

Get the [0.1.0 beta](https://github.com/kodejeet/lilt/releases/tag/v0.1.0) for x86-64 or ARM64 Linux. [Requirements](docs/installation.md#requirements) · [**VERIFY BEFORE INSTALLING**](docs/installation.md#verify-before-installing)

```sh
curl -fsSL https://kodejeet.github.io/lilt/install | bash
```

On [NixOS](docs/installation.md#nixos), the installer uses Nix. For standalone installs, **uninstall** keeps settings, theme, history and the rollback backup.

```sh
lilt --uninstall
```

**Purge instead** to remove Lilt and its saved data.

```sh
lilt --uninstall --purge
```

Run `lilt --update` for the latest published release. [Preview changes or roll back](docs/installation.md#updates-and-rollback).

<details>
<summary><h3>Alternative methods to install</h3></summary>

- [Homebrew on Linux](docs/installation.md#homebrew)
- [wget](docs/installation.md#wget)
- [Build from source](docs/installation.md#build-from-source)
- [Distribution packages and Nix](docs/development.md#packaging)

Use your package manager to update or uninstall a package.

</details>

## Controls

[Bind any free shortcut](docs/usage.md#open-lilt) to `lilt` in your desktop or window manager. **Alt+Space** is a suggestion. Type a few letters and press **Enter**. Exact matches come first. Frequent launches break ties. Lilt never saves your searches.

| Key | Action |
| --- | --- |
| ↑ / ↓ or Ctrl+K / Ctrl+J | Move through results |
| Enter or left-click | Open the selected app |
| Alt+1 … Alt+8 / Alt+0 | Open a visible result by number / the last result |
| Ctrl+S | Toggle dark or light mode (saved) |
| Esc | Dismiss |

[All controls](docs/usage.md#controls) · [Settings](docs/usage.md#configuration) · [Resident mode](docs/usage.md#resident-mode)

## Compatibility

Lilt supports Wayland and X11 on Linux.

| Environment | What worked |
| --- | --- |
| Ubuntu 26.04 · GNOME | ✅ Live Wayland session |
| Arch Linux · Hyprland and Niri | ✅ Tester reports, including manual launch on Niri |
| CachyOS | ✅ Launcher worked in a tester’s session |
| Pop!_OS 26.04 · COSMIC | ✅ Launch and icons confirmed after the fix |
| Debian 12 and 13 | ✅ Headless X11 sessions |
| Fedora 45 · openSUSE Tumbleweed | ✅ Package installation and binary startup in containers |

[Full test matrix](docs/compatibility-matrix.md) · [Troubleshooting](docs/troubleshooting.md) · [Limitations](docs/usage.md#limitations)

## Project

[Contributing](CONTRIBUTING.md) · [Architecture](ARCHITECTURE.md) · [Security](SECURITY.md) · [Changelog](CHANGELOG.md) · [MIT license](LICENSE) · [Third-party notices](THIRD_PARTY_NOTICES.md)
