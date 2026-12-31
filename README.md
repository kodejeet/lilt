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
  <a href="#controls">Controls</a> ·
  <a href="#compatibility">Wayland &amp; X11</a> ·
  <a href="./docs/benchmarks.md">Benchmarks</a> ·
  <a href="https://kodejeet.github.io/lilt/">Site</a>
</p>

<p align="center">
  <img src="./docs/midnight-glass.webp" width="680" alt="Lilt in Midnight Glass with System Monitor selected above six other applications">
</p>

## Quick start

Install as your regular user on x86-64 or ARM64 Linux. The installer selects a prebuilt glibc or musl package. You need Bash, binutils (`readelf`), tar, gzip, standard Linux utilities and [runtime libraries](#linux-distribution-packages). Rust is optional.

```sh
curl -fsSL https://kodejeet.github.io/lilt/install | bash
```

**Uninstall** and keep your settings, theme, history and rollback backup.

```sh
~/.local/bin/lilt --uninstall
```

**Purge instead** to remove Lilt and its saved data in one step.

```sh
~/.local/bin/lilt --uninstall --purge
```

<details>
<summary><h3><strong>VERIFY BEFORE INSTALLING</strong></h3></summary>

Each [Pages deployment](.github/workflows/pages.yml) pins the source archive and four binary archives to a tested commit on `main`. The installer checks the selected SHA-256 before extraction. Bashka can inspect the script. Its review does not cover the compiled binaries.

```sh
curl -fsSL https://kodejeet.github.io/lilt/install | bashka
```

For a review without installation, use `bashka --check`. In a checkout, run `bashka --check < ./install.sh`. Running `./install.sh | bashka` installs Lilt first and sends the printed status messages to Bashka.

**OR**

Download the script and inspect it yourself. Run both blocks in the same shell.

```sh
script="$(mktemp)" &&
  curl -fsSL https://kodejeet.github.io/lilt/install -o "$script" &&
  less "$script"
```

If you approve what you read, run that same copy and remove it afterward.

```sh
bash "$script"
rm -f -- "$script"
```

</details>

The installer shows the compressed download size and the total bytes it will install. It reports an upgrade backup separately. To preview the file list and sizes without changing your installation, run the following command. It downloads and verifies a temporary copy.

```sh
curl -fsSL https://kodejeet.github.io/lilt/install | bash -s -- --dry-run
```

<details>
<summary><h3>Alternative methods to install</h3></summary>

#### Homebrew on Linux

Homebrew manages the build dependencies. Install from the [kodejeet tap](https://github.com/kodejeet/homebrew-tap).

```sh
brew tap kodejeet/tap
brew trust --formula kodejeet/tap/lilt  # Homebrew 7+
brew install kodejeet/tap/lilt
```

Run `lilt` to open the launcher. Use `command -v lilt` to get the path for your desktop shortcut. Remove it with `brew uninstall kodejeet/tap/lilt`.

#### wget

Use the same prerequisites as the curl installer. This works without curl.

```sh
wget -nv -O- https://kodejeet.github.io/lilt/install | bash
```

#### Build from source

Install [stable Rust](https://rustup.rs/) and your distribution’s [build dependencies](#linux-distribution-packages). Use this option if you want to compile locally or your glibc predates 2.34. A failed binary download will never trigger a source build automatically.

```sh
curl -fsSL https://kodejeet.github.io/lilt/install | bash -s -- --from-source
```

Lilt defaults to three parallel Cargo jobs. On a low-memory machine, use `CARGO_BUILD_JOBS=1` before `bash` on the right side of the pipe.

#### Build from a checkout

To build the current `main` with stable Rust, run the following commands.

```sh
git clone https://github.com/kodejeet/lilt.git
cd lilt
./install.sh --from-source
```

For the smaller nightly build, see [Build and test](#build-and-test). For Nix and native package recipes, see [Packaging](#packaging-and-per-user-installation).

</details>

Run `~/.local/bin/lilt` after a per-user install, then [bind Alt+Space](#per-user-installation-and-altspace). Lilt runs on demand unless you enable [resident mode](#optional-resident-mode).

## Controls

Type an app name or abbreviation. Exact matches come first. Lilt uses successful launches to break ties and keeps no query history.

| Action | Shortcut |
| --- | --- |
| Move through results | **↑** / **↓** or **Ctrl+K** / **Ctrl+J** |
| Launch the selected app | **Enter** or left-click |
| Launch a visible result by position | **Alt+1** through **Alt+9** |
| Launch the last visible result | **Alt+0** |
| Select all or paste | **Ctrl+A** or **Ctrl+V** |
| Delete the previous word | **Ctrl+Backspace** or **Ctrl+W** |
| Clear the query | **Ctrl+U** |
| Switch dark and light mode (remembered across launches) | **Ctrl+S** |
| Dismiss | **Esc** or move focus away |

Top-row and keypad digits work. Unavailable slots and repeated launch keys are ignored. Hover to select a result. Right-click, middle-click and scrolling are ignored. See [input and accessibility limits](docs/engineering.md#accessibility-pointer-and-text-limitations).

## Per-user installation and Alt+Space

For a standalone install, including curl or wget, run these commands from any directory.

```sh
lilt --update --dry-run  # Check the published snapshot without installing it
lilt --update            # Verify and install it, keeping settings, theme and history
```

Lilt checks for updates only when asked. It reads the commit and SHA-256 from the [published installer](https://kodejeet.github.io/lilt/install) and verifies the matching binary archive. Use `lilt --update --from-source` to compile the same version locally. Older dispatchers may still compile their first update. Repeat the curl install command to skip that build. A running Lilt systemd user service restarts after an update. Restart a manually launched resident yourself.

Pass the original destination options for custom layouts. Older builds without `--update` can repeat the install command. To roll back a curl or wget installation, append `-s -- --rollback` after `bash`. See [Uninstall](#uninstall) for removal. For packaged installs, use your package manager, such as `brew upgrade kodejeet/tap/lilt` for Homebrew.

From a checkout or unpacked portable tarball, use the local installer.

```sh
./install.sh --check       # inspect the session, installed files and dependencies (no writes)
./install.sh --check --source target/portable  # validate both binaries without writing
./install.sh --dry-run     # preview installation and ownership checks
./install.sh               # install to ~/.local (or unpack the tarball and run ./install.sh)
./install.sh --prefix DIR  # install under a custom prefix
./install.sh --rollback    # restore the previous upgrade snapshot (keeps config and history)
```

<details>
<summary><h3><strong>Installer details and Alt+Space setup</strong></h3></summary>

Lilt checks both executables for the correct architecture, dynamic loader, libc and symbol versions. It explains why it skips an incompatible or outdated build and shows which binaries it uses. A checkout builds from source if no suitable pair is available. Use `--source DIR` to require a particular pair. If that pair fails validation, installation stops.

The installer stages files before replacing them. A failed install restores previous files and removes new ones. Settings, the selected theme and SQLite history survive upgrades, rollback and ordinary removal.

The Breakout icon ships in eight PNG sizes (16, 24, 32, 48, 64, 96, 128 and 256 pixels). Upgrades retire old sizes after verifying their hashes. Rollback restores them. Your desktop looks up `local.lilt.Launcher` in the standard `hicolor` theme. A per-user install puts the files under `${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor/`. If you use a custom prefix, include its `share` directory in `XDG_DATA_DIRS` so the desktop can discover both the app and its icons.

The previous upgrade snapshot lives under `${XDG_STATE_HOME:-$HOME/.local/state}/lilt/install-backup`. Rollback requires the original destination paths and a matching checksum manifest. Legacy snapshots without that manifest are refused. Package-owned files, changed binaries and edited desktop entries are protected. Spaces in binary paths are supported. For `--with-service`, choose a binary directory without apostrophes because systemd rejects them in executable paths.

### Configuration

Edit `${XDG_CONFIG_HOME:-$HOME/.config}/lilt/config`, save, then close and reopen Lilt. This works in resident mode too. The [commented example](packaging/config) lists the portable settings. A bad line produces a warning and leaves the other settings intact.

```ini
results=7
blur=auto
dark_opacity=52
light_opacity=66
```

| Setting | Accepted values and behavior |
| --- | --- |
| `results` | `6`, `7`, or `8` visible apps. |
| `blur` | `auto` requests blur from the desktop and falls back to a nearly opaque panel. `off` skips blur. `external` makes the panel translucent for an existing desktop blur rule. |
| `dark_opacity`, `light_opacity` | Whole percentages from `1` to `100`. Lower values reveal more of the background. These apply only to the glass panel. |

Adjust blur strength in your desktop's settings. With `blur=external`, the background stays sharp unless a rule blurs `local.lilt.Launcher`. See [optional desktop integration](integrations/gnome/README.md) for a GNOME example.

### GNOME

1. Open **Settings → Keyboard → View and Customize Shortcuts**.
2. Under **Windows**, clear or reassign **Activate the window menu** if it owns **Alt+Space**.
3. Under **Custom Shortcuts**, add **Lilt**. Use the absolute command printed by the installer, or run `command -v lilt` for Homebrew. Quote the full path if it contains spaces.
4. Assign **Alt+Space**. Keep the command the same in both modes.

See [GNOME's shortcut instructions](https://help.gnome.org/gnome-help/keyboard-shortcuts-set.html). Lilt has no global keyboard listener. GNOME decides the final window placement and whether to give it focus. Each presentation creates a fresh xdg toplevel so Mutter treats it as a new window; the [Wayland design notes](docs/engineering.md#window-management) explain why exact centering and guaranteed activation cannot be promised.

### KDE Plasma, Sway, Hyprland and Niri

Bind the **dispatcher** once, in the compositor or desktop settings. Replace `lilt` with the absolute path printed by the installer if the session cannot find it. Reassign an existing Alt+Space binding first, such as KRunner on Plasma.

| Desktop or config | Alt+Space binding |
| --- | --- |
| KDE Plasma | In System Settings → Keyboard → Shortcuts, add a command for the installed `lilt` executable and assign Alt+Space. |
| Sway config | `bindsym Mod1+space exec lilt` |
| [Hyprland Lua](https://wiki.hypr.land/configuring/core/binds/) | `hl.bind("ALT + SPACE", hl.dsp.exec_cmd("lilt"))` |
| Hyprland legacy `hyprland.conf` | `bind = ALT, SPACE, exec, lilt` |
| [Niri config.kdl](https://niri-wm.github.io/niri/Configuration%3A-Key-Bindings.html) | In the existing `binds { … }` block, add the line printed by the installer. For example, use `Alt+Space { spawn "/home/alex/.local/bin/lilt"; }` with your own path. |

Layer Shell requests a centered overlay with keyboard focus while visible. Its namespace is `lilt`. It reserves no desktop space. **Esc** dismisses it even if clicking outside leaves keyboard focus on the overlay.

Set `LILT_WAYLAND_SHELL=xdg` for a regular window or `LILT_WAYLAND_SHELL=layer` to require Layer Shell. The default is `auto`. Set the variable on the UI process at startup. If using a resident, set it in the resident’s environment and restart that process. A shortcut cannot change the running resident’s backend.

### X11 sessions (i3, Openbox, XFCE, KDE X11, Cinnamon and MATE)

Bind `lilt` to Alt+Space (or your preferred hotkey) in your window manager or desktop settings:

- **i3:** `bindsym Mod1+space exec --no-startup-id lilt`
- **Openbox (`rc.xml`):** `<keybind key="A-space"><action name="Execute"><command>lilt</command></action></keybind>`
- **XFCE / KDE X11 / Cinnamon / MATE:** Add a custom keyboard shortcut running the installed `lilt` binary.

By default (`LILT_BACKEND=auto`), Lilt prefers native Wayland when available and falls back to X11. Force a backend with `LILT_BACKEND=x11` or `LILT_BACKEND=wayland`. On X11, scale is read from `LILT_SCALE`, `GDK_SCALE`, `QT_SCALE_FACTOR`, or root `RESOURCE_MANAGER` `Xft.dpi`. Run `./scripts/test-x11.sh` (with optional `LILT_X11_WM=openbox|i3|xfwm4|marco|muffin|kwin_x11`) to exercise the X11 backend in a private `Xvfb` display.

</details>

## Compatibility

**0.1.0 development tree · x86-64 and ARM64 Linux · Wayland & X11**

The table combines earlier live desktop checks with isolated reruns. See the [verification handoff](docs/verification-handoff.md) for the scope of the latest tests.

| OS or desktop environment | Status |
| --- | --- |
| Ubuntu 22.04, 24.04, 26.04.1 LTS | Portable glibc 2.34 pair passed `install.sh` (custom prefix, upgrade, `--with-autostart`), `--help`, and `uninstall.sh` on all three releases (`glibc 2.35/2.39/2.43`). Ubuntu 26.04.1 GNOME Shell 50.1 also passed live on-demand/resident checks, `test-scales.sh`, `test-dbus.sh`, and `test-matrix.sh` (23 presentations, 24 hidden checks, activation-token delivery). |
| Debian 12 (bookworm), Debian 13 (trixie) | Portable pair passed container lifecycle (`glibc 2.36/2.41`); Debian 13 also passed `.deb`, tarball, and full X11 WM testing, and Debian 12 passed `gnome-shell --x11`. |
| Fedora 45, Rocky Linux 9, AlmaLinux 9 | Portable pair passed container lifecycle (`glibc 2.44/2.34/2.34`); Fedora 45 also passed `.rpm` build/lifecycle. |
| Arch Linux, openSUSE Tumbleweed, openSUSE Leap 15.6 | Portable pair passed container lifecycle (`glibc 2.44` Arch and Tumbleweed, `2.38` Leap); Arch also passed `PKGBUILD` lifecycle and openSUSE Tumbleweed passed `.rpm` lifecycle. |
| Linux Mint 22 | Official `linuxmintd/mint22-amd64` container passed portable pair lifecycle (`glibc 2.39`). |
| Pop!_OS, EndeavourOS | No official Docker Hub images; Ubuntu-based and Arch-based derivatives covered via Ubuntu 22.04/24.04/26.04 and Arch Linux. |
| Gentoo (stage3) | `PARTIAL`: `gentoo/stage3` detected `glibc 2.43` and `openrc` and loaded `lilt --help`; minimal stage3 lacks `libxkbcommon.so.0`. |
| Alpine Linux (musl), Void Linux (musl & glibc) | Native musl build (`packaging/musl.Dockerfile`, 324,216 B + 3,056,528 B, `/lib/ld-musl-x86_64.so.1`, no `DT_RELR`, no glibc symbols) passed installer (`apk`/`xbps`, OpenRC/runit detection, `--with-autostart`), `uninstall.sh`, and Alpine Xvfb launch without `gio`/`gdbus`. Minimal Alpine needs `libgcc` for `libgcc_s.so.1` with the dynamic musl build. Void glibc also passed with the portable glibc 2.34 pair (`glibc 2.41`). |
| NixOS & Fedora Silverblue | `flake.nix` (`nix build .#lilt`, `.#lilt-wayland-only`, `nix flake check`, `nix develop`) passed on `nixos/nix` (verified at `52fb6e2`). Installer detects `/run/ostree-booted` on simulated Fedora Silverblue (`PARTIAL`; full Silverblue image untested). |
| Wayland (10/10 compositors) | `scripts/test-matrix-wayland.sh` passed real runtime checks (auto role selection, forced xdg-shell fallback, live portable resident `memfd:smithay`) on **Mutter 51.2** (`xdg`), **KWin 6.8.4** (`layer`), **Hyprland 0.57.2** (`layer`, nested in Mutter with `/dev/dri/renderD128`), **Sway 1.12** (`layer`), **Niri 26.04** (`layer`), **Wayfire 0.11** (`layer`), **River (`river-classic 0.3.18`)** (`layer`), **Labwc 0.20.3** (`layer`), **Weston 16.0.93** (`xdg`), and **COSMIC (`cosmic-comp 1.0.0`)** (`layer`). 7 of 10 (Hyprland, Sway, Niri, Wayfire, River, Labwc, COSMIC) also launched `Terminal.desktop` via `wtype`. Non-monolithic `river 0.5.2` requires a separate WM binding `river_layer_shell_v1`. |
| X11 (10/10 DEs/WMs + Xvfb/Xwayland) | `scripts/test-matrix-x11.sh` (reusing `scripts/test-x11.sh`) passed with the portable pair and a running window manager on **KDE Plasma (`kwin_x11`)**, **GNOME Xorg (`gnome-shell --x11` on Debian 12)**, **XFCE (`xfwm4` composited & non-composited)**, **Cinnamon (`muffin`)**, **MATE (`marco`)**, **i3**, **Openbox**, **AwesomeWM**, **bspwm**, and **DWM** (with `Alt+1`/`Alt+2` skipped on `dwm` due to its default `Mod1+digit` tag binding), plus bare Xvfb and an earlier live Xwayland check. |
| ARM64/aarch64 Linux | Cross-compiled `aarch64-unknown-linux-gnu` (`LILT_PORTABLE=1`, stable Rust: 332,560 B + 2,839,312 B, no `DT_RELR`) and executed `--help` under `qemu-aarch64`. Nightly size-optimized builds and live ARM64 sessions remain untested on this x86-64 host. |
| Native Windows and macOS | Unsupported. |

The compatibility workflow builds one x86-64 binary pair on AlmaLinux 9 and runs both executables with `--help` in Debian 13, Fedora 45, Arch Linux and openSUSE Tumbleweed containers. Full 20-entry distribution, 10-compositor Wayland, and 10-DE/WM X11 matrices (with exact verification tiers and known limitations) live in [docs/compatibility-matrix.md](docs/compatibility-matrix.md). Before-and-after Phase 2 vs Phase 6 performance, memory, and 1,000-cycle soak numbers live in [docs/benchmarks.md](docs/benchmarks.md), and the full branch-by-branch AI-agent audit dossier lives in [docs/verification-handoff.md](docs/verification-handoff.md).

In a separate local test, the same portable pair loaded on all four distributions and each container opened a launcher window on a private Mutter 50.1 compositor running on Ubuntu 26.04.1. The portable pair also passed the private GNOME Shell session matrix, including delivery of a Wayland activation token to the selected application. Full desktop sessions on the four container distributions remain untested.

**Binary compatibility.** Both GNU builds disable packed relocations. A native release still depends on the build host’s glibc. The [portable x86-64 build](#portable-x86-64-build) targets glibc 2.34 and newer. The default UI runs on Wayland or X11. Installing from a checkout or tarball requires GNU `readelf` from `binutils`.

The portable pair uses the same code on every distribution. Native musl builds use `packaging/musl.Dockerfile`, and NixOS uses `flake.nix`; see [non-systemd and immutable startup](packaging/init/README.md) for XDG autostart (`./install.sh --with-autostart`), OpenRC, runit, and compositor configs.

| Desktop feature | How Lilt adapts |
| --- | --- |
| Fonts | Tries `LILT_FONT` and known system fonts, then asks Fontconfig’s `fc-match` for installed alternatives. |
| Icons | Reads the active COSMIC, GNOME, KDE or GTK icon theme and follows inherited themes down to `hicolor`. Set `LILT_ICON_THEME` to override the theme name. The resident picks up replaced icons the next time you open the launcher, even if the icon name stays the same. |
| Backend | Automatically prefers native Wayland when `WAYLAND_DISPLAY`/`WAYLAND_SOCKET` is reachable, falling back to X11 when Wayland is absent or unreachable; override with `LILT_BACKEND=auto|wayland|x11` and `LILT_WAYLAND_SHELL=auto|layer|xdg`. |

**Runtime requirements.** Install `libxkbcommon.so.0`, a supported UI font such as Cantarell, DejaVu Sans, Noto Sans, or Liberation Sans, and optionally `gio`/`gdbus` (GLib/GIO), Fontconfig (`fc-match`), and `rsvg-convert` for full SVG support. Without it, Lilt renders vector icons using its built-in renderer. When `gio` is absent, Lilt falls back to parsing desktop-entry `Exec=` directly without a shell (`Terminal=true` tries `xdg-terminal-exec` then `$TERMINAL -e`). D-Bus-activatable entries use `gdbus` to keep the activation call connected; Lilt falls back to `gio launch` if `gdbus` or a session bus is unavailable. Set `LILT_FONT` to override the primary font. Immutable root-owned font files are mapped read-only; user-owned or writable `LILT_FONT` files and mapping failures use the bounded read path. When the primary font lacks a character, Lilt checks up to six read-only system fallback fonts from the common DejaVu, Noto, Droid, Noto CJK, WenQuanYi, FreeSans and Liberation paths (each up to 32 MiB); install a CJK font package such as Noto Sans CJK for CJK app names. Successful launches are recorded in a SQLite database at `$LILT_HISTORY` or `${XDG_STATE_HOME:-$HOME/.local/state}/lilt/history.sqlite3`. Standalone builds bundle SQLite. Debian, RPM, Arch and Nix packages use SQLite 3.45.3 or newer from the package manager. Resident mode needs a D-Bus session bus. On systemd systems the optional login unit sets `MALLOC_ARENA_MAX=2` for Lilt itself and strips that variable from helpers; on non-systemd systems use `./install.sh --with-autostart` or see [packaging/init/README.md](packaging/init/README.md). See [Linux distribution packages](#linux-distribution-packages) for package names.

### Linux distribution packages

Package names verified for the compatibility checks. Runtime packages are enough to run a locally built or installed release; build packages add the compiler, `pkg-config`, `libxkbcommon` headers and desktop validation tools.

| Family | Runtime packages | Build and validation packages |
| --- | --- | --- |
| Debian 13 / Ubuntu 26.04 | `fontconfig`, `libxkbcommon0`, `libc6`, `libglib2.0-bin` (`gio`, `gdbus`), `librsvg2-bin` (`rsvg-convert`), `fonts-cantarell` or `fonts-dejavu-core`, `dbus`, `systemd`; optional `xdg-terminal-exec` | `build-essential`, `pkg-config`, `libxkbcommon-dev`, `xkb-data`, `desktop-file-utils`, `time` |
| Fedora 45 / RHEL family | `fontconfig`, `libxkbcommon`, `glib2` (`gio`, `gdbus`), `librsvg2-tools`, `abattis-cantarell-vf-fonts` or `dejavu-sans-fonts`, `dbus`, `systemd`; optional `xdg-terminal-exec` | `gcc`, `pkgconf-pkg-config`, `libxkbcommon-devel`, `xkeyboard-config`, `desktop-file-utils` |
| Arch Linux | `fontconfig`, `libxkbcommon`, `glib2` (`gio`, `gdbus`), `librsvg`, `cantarell-fonts` or `ttf-dejavu`, `dbus`, `systemd`; optional `xdg-terminal-exec` | `base-devel`, `pkgconf`, `desktop-file-utils` |
| openSUSE Tumbleweed | `fontconfig`, `libxkbcommon0`, `glib2-tools` (`gio`, `gdbus`), `rsvg-convert`, `cantarell-fonts` or `dejavu-fonts`, `dbus-1`, `systemd`; optional `xdg-terminal-exec` | `gcc`, `pkgconf-pkg-config`, `libxkbcommon-devel`, `xkeyboard-config`, `desktop-file-utils` |

The package names above were checked in the container images/repositories (not every optional runtime or validation package was installed in each image); package splits can differ in older releases. On distributions whose packaged Rust is older than this tree requires (notably Debian 13), install stable Rust with rustup before running Cargo. The size-optimized `scripts/release.sh` build also needs nightly Rust with `rust-src` (`rustup toolchain install nightly --component rust-src`); `scripts/release.sh` checks for it and prints that command if missing. Development tests that exercise Wayland keyboard/clipboard behavior additionally need `dbus-run-session`, `wl-copy` and a Wayland session; `scripts/test-scales.sh` needs `dbus-run-session`, `mutter` and `python3-gi`. `scripts/soak.sh` runs the lifecycle soak in a private headless Mutter session and needs `dbus-run-session`, `mutter`, `timeout` and stable Cargo. `scripts/test-dbus.sh` needs `dbus-run-session`, `mutter`, `python3-gi`, `gdbus`, `timeout` and stable Cargo (it builds the probe binaries). `scripts/test-matrix.sh` needs the release binaries from `scripts/release.sh`, `dbus-run-session`, GNOME Shell with headless Wayland virtual-monitor support, `gsettings`, `glib-compile-schemas`, `gdbus`, `gio`, `python3-gi` with Gio and Gtk 3, and `timeout`; it uses a private session, settings, fixtures and history path and never touches the live desktop.

## How it works

- **On demand** runs only while the panel is open. The optional resident keeps the search index, mapped font set and bounded caches in memory, then releases the Wayland surface and pixel buffer on dismissal. Launch history is read from SQLite when a panel opens and written by the launch worker after a successful launch; no database connection is kept while hidden.
- **Search** gives exact matches priority and handles word prefixes, initials, Unicode and small spelling mistakes. Frecency breaks equal match ranks, and the empty-query list is ordered by frecency; choose six, seven or eight visible results.
- **Native Wayland & X11** use software rendering and share one `app.rs` state machine, renderer, catalog, search, icon cache, and SQLite history. No GTK, Qt, Electron, GNOME extension, or extra X11 shared libraries (`libxcb`, `libX11`, `libxkbcommon-x11`) are linked. Wayland-only builds can opt out of `x11rb` via `--no-default-features --features ui`.

In the [Wayland benchmarks](docs/benchmarks.md), the optimized resident probe on the prior optimization commit (`79a1829`) used about 2.4 MiB of proportional memory while hidden and 2.9 MiB while visible, and recorded zero idle CPU ticks over 12 seconds. Both previously measured beta-completion release executables together are 2,165,504 bytes (2.07 MiB), including bundled SQLite, streaming PNG icon decoding, font fallback and SVG-worker code. PNG icons are decoded and downscaled row-by-row to avoid retaining full-size decoded temporaries in glibc's arena; a controlled query run reduced post-query anonymous memory from 3,112 to 1,260 KiB and RSS from 10,656 to 8,852 KiB. The release build uses nightly Rust's `build-std` with immediate abort and maps immutable OS fonts read-only; the measurements include startup trade-offs and the earlier GTK comparison.

## Build and test

Cargo schedules one build job at a time. Development builds are incremental with debug symbols disabled. See [build profiles and trade-offs](docs/engineering.md#build-profiles-and-trade-offs).

Development and tests use stable Rust (a recent stable toolchain is required; this tree uses edition 2024 and let-chains, so Debian 13's rustc 1.85.1 is too old). The size-optimized release script uses nightly Rust with `rust-src` (`rustup toolchain install nightly --component rust-src`), a C toolchain, a compatible linker, `pkg-config` and the `libxkbcommon` development files. `scripts/release.sh` compiles `std` and `panic_abort` with `optimize_for_size` and immediate abort, removes unwind, backtrace and location/formatting metadata, and uses the bundled `rust-lld` for section GC and identical-code folding; it accepts `--target` for `x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu`, `x86_64-unknown-linux-musl`, and `aarch64-unknown-linux-musl` (adding `-Ctarget-feature=-crt-static` on musl). The commands below assume rustup and Cargo’s default `target/` directory. See [Compatibility](#compatibility) for runtime requirements and [Linux distribution packages](#linux-distribution-packages) for other distributions.

Only if prerequisites are missing, these Ubuntu packages cover the build, optional SVG conversion, font rendering and validation tools:

```sh
sudo apt install build-essential pkg-config libxkbcommon-dev xkb-data librsvg2-bin libglib2.0-bin fontconfig fonts-dejavu-core desktop-file-utils time
```

Run from the repository root. Resolve dependencies once and keep the generated lockfile under version control after review. The initial fetch needs access to the Rust package registry.

```sh
cargo +stable fetch --locked
cargo +stable test --locked --no-default-features
./scripts/dev.sh stable
cargo +stable test --locked --all-targets
cargo +stable clippy --locked --all-targets -- -D warnings
cargo +stable clippy --locked --no-default-features --all-targets -- -D warnings
cargo +stable clippy --locked --all-targets --features probe -- -D warnings
cargo +stable check --locked --all-targets --features probe
cargo +stable fmt --all -- --check
./scripts/release.sh
desktop-file-validate packaging/local.lilt.Launcher.desktop
./scripts/test-wayland-headless.sh
./scripts/test-scales.sh
./scripts/test-dbus.sh
./scripts/test-matrix.sh
./scripts/soak.sh
```

The first test command omits the Wayland UI and launch dependencies. It covers ranking, frecency scoring and SQLite history persistence/bounds/fallback, Unicode normalization, edit limits, XDG precedence, visibility filters, bounded input reads, resident catalog refresh and deterministic parser property tests for malformed desktop entries, huge lines and unusual IDs. The full suite adds the UI, renderer golden snapshots (including the light palette) and visible-text assertions, pointer hit-testing/hover/click/cancel/duplicate-suppression tests, Ctrl+S theme-toggle tests, blank/corrupt/malformed font rejection and fallback-font rendering, real `xkbcommon` keyboard/compose/AltGr/Cyrillic/numpad/key-repeat tests, Alt+digit slot mapping, renderer clipping/selection/caret checks, inherited icon themes and SVG output/concurrency bounds, malformed PNG/theme property tests, streaming PNG decode/resize parity with the previous path, install/upgrade/uninstall lifecycle in a private filesystem, real desktop-entry fixtures (including Flatpak/Snap/symlink/unreadable/malformed cases), launch helper failure/D-Bus activation and fallback/terminal/missing-`gio` cases and fake-bus service lifecycle tests. `xkbcommon 0.8.0` is a dev-dependency already present transitively through SCTK; it lets the tests build real keymaps without requiring a running compositor. The deterministic fixture fonts (`ui-test.ttf`, `ui-latin.ttf`, `ui-blank.ttf`) and golden PNGs are under `tests/fixtures/`; regenerate goldens with `LILT_UPDATE_GOLDENS=1 cargo +stable test --locked --bin lilt-ui ui::draw::tests::golden_snapshots`. The GitHub Actions workflow in `.github/workflows/ci.yml` runs formatting, locked Clippy and tests for default, no-default and `probe` feature sets, release build, `desktop-file-validate`, a `Cargo.lock` enforcement check and a clean-container compatibility matrix (Debian 13, Fedora 45, Arch Linux and openSUSE Tumbleweed) that runs the locked tests as an unprivileged user, builds the optimized release binaries and validates the desktop entry.

Use `scripts/test-wayland-headless.sh` to run `scripts/test-wayland.sh` in private Mutter with a virtual keyboard and pointer. It checks warm and one-shot frames, buffer release, duplicate bus ownership, editing, launch history, focus changes, shortcut handling, pointer events and recovery after a failed launch. The wrapper needs Mutter, `dbus-run-session` and Python GObject bindings. The optional paste test uses the private compositor’s clipboard.

```sh
# Running the underlying test directly uses the current session and its clipboard.
LILT_KEY_CLIPBOARD=1 ./scripts/test-wayland-headless.sh
```

The opt-in test requires `/usr/bin/wl-copy`. `scripts/test-scales.sh` runs a private headless Mutter session (it does not touch the live desktop) at 100%, 125%, 150%, 175% and 200% fractional scale and checks the probe's logical/buffer widths and frame callbacks; it needs `dbus-run-session`, `mutter` and `python3-gi`. `scripts/test-dbus.sh` builds the probe binaries and, in a private `dbus-run-session` with headless Mutter, exercises dispatcher fallback for no resident/missing/malformed/rejected-authentication buses, resident failures on missing and rejected-auth buses, direct `Activate`, dispatcher activation, Ping/GetMachineId/Introspect, unknown-method handling, duplicate-resident rejection and propagation of a reachable non-absent activation error. `scripts/test-matrix.sh` drives the real release dispatcher and resident in a private headless GNOME Shell 50 Wayland session with two virtual monitors and a private controller extension: it checks mixed-DPI placement on both monitors in both layouts, live 125/150/200% runtime scale changes, monitor removal/addition, overview and workspace switches, Alt+Tab, fullscreen windows, lock/unlock, 12 rapid Alt+Space dispatches and immediate reopen after an `Editor` launch with persisted history; every dismissal is checked for `memfd=0` and the next open for a fresh 293 px panel, reset query, normal focus and resident liveness. `scripts/soak.sh` runs 500–1,000 `SOAK_CYCLES` (default 600) open/filter/launch/dismiss cycles in a private headless Mutter session against two private desktop entries, checks that hidden RSS, PSS and file descriptors stay bounded with zero retained `memfd` mappings, and verifies persisted history; it pins `LILT_HISTORY` to the fixture directory. The optional offscreen renderer soak runs with `cargo +stable test --locked --release --bin lilt-ui render_soak -- --ignored --nocapture`. The [verification checklist](docs/engineering.md#first-run-checklist) lists automated checks and the remaining manual session checks.

With Sway and `wtype` installed, run `./scripts/test-layer-shell.sh` after building the release. This starts a private headless Sway instance and a temporary catalog. To exercise a portable resident and dispatcher instead, set `LILT_TEST_BIN="$PWD/target/portable"` for the script.

The release builds two small binaries. `scripts/release.sh` requires nightly Rust with `rust-src` and the x86_64 GNU/Linux target. It outputs stripped binaries without unwind tables or backtrace/panic-location symbolization and maps immutable OS font files read-only on first draw; stable Rust remains sufficient for development, tests and the probe scripts. Run `./target/release/lilt` directly in a GNOME Wayland session to try it before installing; `lilt` is the lightweight dispatcher and `lilt-ui` is the pure-Rust software-rendered Wayland UI it starts when no resident is running.

### Portable x86-64 build

From the repository root on an x86-64 Linux machine with Docker and BuildKit, run the same build as CI.

```sh
docker build -f packaging/portable.Dockerfile --output type=local,dest=target/portable .
./scripts/check-portable.sh
./target/portable/lilt
```

To check activation on GNOME with the portable binaries, run the private session matrix on a system with the test dependencies listed above. The optional token check requires the compositor to issue a token when Enter launches the test app.

```sh
LILT_MATRIX_UI="$PWD/target/portable/lilt-ui" \
LILT_MATRIX_DISPATCH="$PWD/target/portable/lilt" \
LILT_MATRIX_REQUIRE_TOKEN=1 ./scripts/test-matrix.sh
```

Keep `lilt` and `lilt-ui` together. The build writes only to `target/portable`. Use `./install.sh --source target/portable` to select that pair explicitly. To test the portable pair, stop any resident first so the dispatcher starts its sibling UI.

On an existing glibc 2.34 build system with the release dependencies and binutils, `./scripts/release.sh --portable` runs the inner build directly. It disables packed relocations and rejects either binary if it needs newer glibc symbols. Running this command on a newer host can fail the check. Use the container build in that case.

## Packaging and per-user installation

Use `target/portable` for the bundled SQLite tarball and `target/system` for Debian and RPM packages. Build the two pairs separately on the [same glibc baseline](#portable-x86-64-build). The packaging script checks SQLite linkage before creating either format.

```sh
docker build -f packaging/portable.Dockerfile --output type=local,dest=target/portable .
docker build -f packaging/portable.Dockerfile --target system --output type=local,dest=target/system .
./scripts/package.sh --tarball --source-tar --deb --checksums --out target/dist
./scripts/package.sh --rpm --checksums --out target/dist   # requires rpmbuild
(cd target/dist && sha256sum -c SHA256SUMS)
```

| Format | Definition / artifact | Notes |
| --- | --- | --- |
| Portable tarball | `lilt-<ver>-linux-<arch>.tar.gz` | Bundles `bin/{lilt,lilt-ui}`, `install.sh`, `uninstall.sh`, `scripts/paths.sh`, shared `packaging/` metadata, `LICENSE`, and `THIRD_PARTY_NOTICES.md`. |
| Debian / Ubuntu `.deb` | `lilt_<ver>-<rel>_amd64.deb` | Installs to `/usr/bin/`, `/usr/share/applications/`, `/usr/lib/systemd/user/lilt.service` (`ExecStart=/usr/bin/lilt-ui --resident`), and `/usr/share/doc/lilt/`. Depends on `libc6 (>= 2.34)`, `libxkbcommon0` and `libsqlite3-0 (>= 3.45.3)`. |
| Fedora / RHEL / openSUSE `.rpm` | [packaging/rpm/lilt.spec](packaging/rpm/lilt.spec) | Supports both `--define "lilt_prebuilt 1"` repackaging and source builds. Requires libxkbcommon and SQLite 3.45.3 or newer. |
| Arch Linux / AUR | [PKGBUILD.in](packaging/arch/PKGBUILD.in), [.SRCINFO.in](packaging/arch/.SRCINFO.in) | `./scripts/package.sh --source-tar` generates both recipes alongside the source archive with its exact SHA-256. Run `makepkg` there for a source build with system SQLite. CI also tests the compiled Arch package. |
| NixOS / Nix | [flake.nix](flake.nix), [flake.lock](flake.lock), [packaging/nix/package.nix](packaging/nix/package.nix) | Verified in `nixos/nix`: exposes `packages.<system>.lilt` (links Nix store `sqlite` per Nixpkgs' `cargoUseSystemLibs`), `packages.<system>.lilt-wayland-only`, `apps.<system>.default`, and `devShells.<system>.default`. |
| Checksums | `target/dist/SHA256SUMS` | Sorted SHA-256 digests for all artifacts in `--out`. |

None of the packages automatically modify desktop shortcuts, enable user services, or touch user configuration or SQLite launch history.

## Optional resident mode

Without a resident, each `lilt` invocation exits when the UI is dismissed or after launching an application. For a warm session, either run `~/.local/bin/lilt --resident` in a terminal and leave it open, or install the optional unit. Start with no existing Lilt UI instance. The resident starts hidden and accepts normal `lilt` invocations on the session bus. Stop a foreground resident with Ctrl+C.

To opt in at login from a checkout or portable tarball, install the optional unit and enable it explicitly. With curl or wget, append `-s -- --with-service` after `bash` in place of the first command below.

```sh
./install.sh --with-service
systemctl --user daemon-reload
systemctl --user enable --now lilt.service
systemctl --user status lilt.service
```

The installed unit runs `~/.local/bin/lilt-ui --resident` with `Environment=MALLOC_ARENA_MAX=2`, capping glibc's per-process malloc arena reservations, and `KillMode=process` so applications launched through Lilt survive a service stop or restart. Helpers strip `MALLOC_ARENA_MAX` from their environment so launched applications are unaffected. The unit retries briefly at startup if the Wayland compositor is not ready yet. The graphical user manager needs the session's Wayland display, desktop, and XDG data directories. If Flatpaks appear on demand but disappear in resident mode, compare `systemctl --user show-environment | grep -E '^(WAYLAND_DISPLAY|XDG_CURRENT_DESKTOP|XDG_DATA_DIRS)='` with the login session. Log out and back in after changing Flatpak integration. No separate custom D-Bus activation service is installed; the resident itself owns `local.lilt.Launcher` and implements `org.freedesktop.Application.Activate` with a small raw D-Bus thread.

On xdg-shell, Lilt uses a shortcut’s activation token to request focus when available. On launch, it requests a separate token for the selected app. Focus remains subject to compositor policy.

The dispatcher keeps the warm path small: it authenticates to the session bus and sends the `org.freedesktop.Application.Activate` call directly without loading GIO, GTK or the UI, then exits when the resident accepts it. If no resident is listening, it `exec`s the sibling `lilt-ui` as a one-shot process. The resident does not read application desktop files until its first presentation; hiding destroys its Wayland surface, viewport and shared-memory buffer while keeping the sorted application index, mapped fonts and bounded icon/glyph caches, with no SQLite connection held.

To keep Lilt installed and return to on-demand use, run `systemctl --user disable --now lilt.service`.

## Uninstall

For standalone installations (including curl and wget), run the installed dispatcher from any directory. Removal uses Bash and works offline.

```sh
lilt --uninstall                   # Keep settings, theme, history and rollback backup
lilt --uninstall --purge --dry-run # Preview removal including user data
lilt --uninstall --purge           # Remove Lilt and its user data
```

Use the original destination options for custom layouts. For Homebrew and distribution packages, use your package manager. Older builds without this flag can use the commands below.

From a checkout or unpacked portable tarball, choose **one** command.

```sh
./uninstall.sh                   # Keep settings, theme, history and rollback backup
./uninstall.sh --purge           # Also delete user data, including SQLite sidecar files
./uninstall.sh --purge --dry-run # Preview a purge without changing anything
```

For an older curl installation, run the command below. Append `--purge` to also delete user data. With wget, use the same `bash -s -- --uninstall` arguments.

```sh
curl -fsSL https://kodejeet.github.io/lilt/install | bash -s -- --uninstall
```

Lilt stops and disables its managed user service when needed, removes its binaries, desktop entry, icons and optional startup files, then reports what it removed and kept. Use the same destination options you used for installation, such as `--prefix DIR`. A purge includes the default history database, saved theme and rollback backup. It leaves custom `LILT_HISTORY` paths and unrelated files alone. After ordinary removal, use the checkout or downloaded installer to purge remaining data.

Edited startup entries, modified executables or icons and package-owned files block removal. Manual shortcuts, unrelated files and external `LILT_HISTORY` paths stay untouched.

## Troubleshooting

For a default per-user install, run the following in a graphical terminal. The first command checks your installation without building or launching anything. The second opens Lilt. Neither needs a Git checkout.

```sh
curl -fsSL https://raw.githubusercontent.com/kodejeet/lilt/main/install.sh | bash -s -- --check 2>&1 | tee lilt-debug.log
"$HOME/.local/bin/lilt"
```

For custom paths, pass the same destination options after `--check` and run the installed dispatcher. Review the log for personal paths before sharing. Include whether the panel appeared, accepted typing and opened via Alt+Space. In on-demand mode, an absent `lilt.service` and an empty journal are normal.

- **No panel appears / backend setup failed.** Lilt uses native Wayland when reachable (`WAYLAND_DISPLAY` / `XDG_RUNTIME_DIR`) and falls back to native X11 (`DISPLAY`) when Wayland is unavailable. Force a backend with `LILT_BACKEND=wayland` or `LILT_BACKEND=x11`. Check the terminal for setup errors. In resident mode, check `systemctl --user status lilt.service` and `journalctl --user -u lilt.service` (or your compositor/XDG autostart logs).
- **Shortcut appears to do nothing.** Confirm the desktop shortcut command is the absolute path printed by `./install.sh` and is unchanged between modes. A duplicate one-shot launch is deliberately ignored. If `lilt` starts `lilt-ui` but focus does not arrive, wait for the compositor to configure the fresh toplevel; GNOME decides placement and focus. Check `pgrep -a lilt-ui` for a stale or hidden resident, then stop it before retrying.
- **Resident starts at login but does not see the right display or Flatpaks.** The user systemd manager must inherit `WAYLAND_DISPLAY`, `XDG_CURRENT_DESKTOP`, `XDG_DATA_DIRS`, `XDG_CONFIG_HOME` and related environment variables. Compare `systemctl --user show-environment | grep -E '^(WAYLAND_DISPLAY|XDG_CURRENT_DESKTOP|XDG_DATA_DIRS|XDG_DATA_HOME)='` with your login shell, then log out and back in after changing Flatpak integration. The unit is `PartOf=graphical-session.target`; enabling the unit does not replace a logout/login verification.
- **An app does not launch.** The panel stays open with `Could not launch that application. Try again.` and writes the reason to stderr. If the message is `Could not start gio launch: ...`, install the GLib/GIO package containing `/usr/bin/gio` (`libglib2.0-bin` on Debian/Ubuntu, `glib2` on Fedora/Arch, `glib2-tools` on openSUSE). `DBusActivatable=true` entries are activated over the session bus with `gdbus` from the same package; if `gdbus` is missing or the session bus is unreachable, Lilt falls back to `gio launch`, and other D-Bus activation failures are reported under `gdbus activation failed: ...`. If a `Terminal=true` entry fails with a message mentioning a missing terminal, install/configure a terminal helper GIO recognizes, such as `xdg-terminal-exec` or the desktop's terminal setting; Lilt intentionally adds no terminal fallback. Stale or edited entries are revalidated before launch and may report `The application changed or is no longer available.`
- **Some icons are neutral rounded squares.** An icon may still be loading, missing or too large. Lilt can display SVG and SVGZ icons without external tools. For artwork that embeds images or uses text, install `rsvg-convert` (`librsvg2-bin` on Pop!_OS, Debian and Ubuntu, `librsvg2-tools` on Fedora, `rsvg-convert` on openSUSE or `librsvg` on Arch). If conversion fails, Lilt looks for a PNG in the theme and its parents. Use `LILT_ICON_THEME` to override the desktop theme. Restart a running resident after changing themes.
- **Text is blank or missing accented/CJK/Cyrillic characters.** Lilt validates candidate fonts by rasterizing sample glyphs and rejects blank or corrupt fonts. It loads a primary font from `LILT_FONT`, known system paths or a bounded Fontconfig lookup via `fc-match`. The renderer caches the loaded font for its lifetime. Immutable root-owned font files are mapped read-only, while user-owned or writable `LILT_FONT` files use the bounded copy path. Missing glyphs search a bounded fallback chain of read-only system fonts (DejaVu Sans, Noto Sans, Droid Sans Fallback, Noto Sans CJK, WenQuanYi and FreeSans when installed). If a script is still missing, install a font covering it (for example a Noto CJK package for CJK app names) or set `LILT_FONT` to a broader `.ttf`/`.otf`. There is no HarfBuzz shaping.
- **Launch ranking did not change, or history should be reset.** Only a successful `catalog::launch` records a launch; failed or dismissed launches do not. History lives at `$LILT_HISTORY` if set, otherwise `${XDG_STATE_HOME:-$HOME/.local/state}/lilt/history.sqlite3`. Delete that file to reset rankings, or point `LILT_HISTORY` at a private path for tests. A missing, corrupt or unwritable history file is ignored or logged and never blocks launching. Exact and other better search ranks still outrank frecency, which only breaks equal ranks and orders the empty-query list.
- **`Ctrl+V` does nothing.** The compositor must advertise `wl_data_device_manager` and the clipboard owner must offer a supported text MIME type (`text/plain`, `text/plain;charset=utf-8`, `UTF8_STRING`, etc.). Selections over 64 KiB or invalid UTF-8 are rejected with a message on stderr. Lilt never modifies the clipboard.
- **A huge or malformed entry/font/icon is ignored.** This is intentional: desktop entries are capped at 512 KiB, the primary font at 8 MiB and fallback fonts at 32 MiB each (at most six), PNG icons at 4 MiB and 2048×2048/4 M pixels, SVG sources at 1 MiB with 4 MiB output, a 5 s per-conversion timeout and a global cap of two active converters plus 32 queued tasks, theme indexes at 64 KiB and clipboard reads at 64 KiB. Launch history keeps at most 512 records with launch counts capped at 1,000,000. See [Bounds and malformed inputs](docs/engineering.md#bounds-and-malformed-inputs).
- **Scaling looks blurry or 1×.** Fractional scaling uses `wp_fractional_scale_v1` and `wp_viewporter` when the compositor advertises them; otherwise integer scale applies. Run `./scripts/test-scales.sh` to check the renderer at 100%, 125%, 150%, 175% and 200% in a private headless Mutter session.
- **Uninstall refused.** Check the reported path for edits or package ownership. Back up your changes before restoring the original file. Use the distribution package manager for package-owned files.

## Beta limitations and manual checks

- **Pointer behavior and limits.** Hover highlights the row under the pointer and left-button press/release on the same row launches it; moving or releasing elsewhere, leaving the surface, non-left buttons and scrolling do not launch. Click-outside dismissal relies on the compositor moving keyboard focus after the click because Lilt uses no global pointer grab; without `wl_pointer` the launcher remains keyboard-operable.
- **Accessibility and IME.** Lilt has no AT-SPI tree, screen-reader integration, `text-input-v3`/IME composition windows or HarfBuzz shaping. Layout text, dead keys, AltGr and `xkbcommon` compose work; `Ctrl+V` handles clipboard paste. Complex script shaping and IME input are documented limitations rather than finished features.
- **Shaping and fallback coverage.** Automatic fallback covers missing glyphs from up to six common system fallback fonts (read-only mapped; primary font metrics and glyph shapes stay unchanged), but it is not a full fontconfig lookup and does not provide HarfBuzz shaping or complex-script reordering. Install a font covering your scripts or set `LILT_FONT`; CJK fallback requires a CJK system font such as Noto Sans CJK or Droid Sans Fallback.
- **Wayland coverage.** Live Wayland testing is on GNOME 50.1/Mutter; fractional scales 100/125/150/175/200% are automated in headless Mutter, and `scripts/test-matrix.sh` automates mixed-DPI multi-monitor placement, monitor hotplug, runtime scale changes, overview/workspace switching, Alt+Tab, fullscreen windows, lock screen, rapid Alt+Space and immediate reopen after launch in a private headless GNOME Shell 50 session. See the [compatibility table](#compatibility) for compositor coverage. A real GNOME logout/login remains a manual check.
- **Launch and service.** `gio launch` handles desktop launch semantics including `Terminal=true`. Without `gio`, Lilt uses the direct launch path described above. For valid `DBusActivatable=true` entries, `gdbus` keeps the session-bus connection open until `org.freedesktop.Application.Activate` returns, avoiding lost activation calls; missing `gdbus` or connection failures fall back to `gio launch`. The D-Bus service's missing-bus, malformed/rejected-auth bus, activation, duplicate-resident and error behavior is covered by `scripts/test-dbus.sh` and fake-bus tests, while a real GNOME logout/login is a manual session check.
- **Deferred to post-stable beta.** Tags, release notes publishing, published release artifacts and system-accent/GTK theme integration remain deferred as tracked in [todos.md](todos.md) (see [CHANGELOG.md](CHANGELOG.md) for unreleased changes); the fixed dark and light palettes, pointer support, `--version`, licensing and third-party notices are present (`LICENSE`, `THIRD_PARTY_NOTICES.md`), along with CI, font fallback, the SVG worker cap, the dedicated D-Bus suite, the Wayland session matrix, the 500–1,000-cycle lifecycle soak (`scripts/soak.sh`) and parser property tests; the offscreen `render_soak` remains a separate rendering stress test.

## Architecture

- [Dispatcher](src/bin/lilt.rs) is the tiny `lilt` command. It speaks the session-bus authentication and `org.freedesktop.Application.Activate` protocol directly, links only the C runtime and Rust support libraries, and falls back to `exec`ing `lilt-ui` when no resident owns the application name.
- [Catalog](src/catalog.rs) discovers XDG desktop entries with pure standard-library code, matching the visibility and precedence rules users expect from GIO: user overrides, hidden tombstones, `NoDisplay`, `OnlyShowIn`/`NotShowIn`, `TryExec`, localized names and Flatpak/Snap exports already in `XDG_DATA_DIRS`. A resident checks directory mtimes and per-entry metadata on each presentation and refreshes the catalog when it detects changes. A worker revalidates the selection, activates valid `DBusActivatable=true` entries with a blocking `gdbus` call (falling back to `gio launch` for `Exec` entries, invalid D-Bus IDs, or a missing helper/session bus), bounds helper diagnostics and checks exit status. Query text never reaches a shell, and oversized, unreadable or malformed entries are skipped by bounded reads.
- [Search](src/search.rs) normalizes names during indexing with compatibility composition and case folding. Exact, word, prefix, acronym, substring, bounded spelling corrections and compact subsequences compete for a fixed set of up to eight slots. Equal ranks follow frecency score, normalized name and desktop ID; exact matches stay ahead, and empty queries list the highest-frecency apps.
- [History](src/history.rs) and [frecency](src/frecency.rs) persist successful launches in SQLite (bundled `rusqlite`, at most 512 records, capped counts, monotonic timestamps) and compute bounded integer scores with a seven-day half-life only when a panel opens. Database failures fall back safely and never fail a launch.
- [Shell selection](src/ui/shell.rs) creates a fresh overlay or xdg toplevel for each presentation. Both use the same input, search, rendering and launch paths.
- [UI](src/ui.rs) is a pure-Rust Wayland client built on `smithay-client-toolkit`, using `tiny-skia` for software rendering and `ttf-parser` to rasterize glyph outlines lazily on demand into cached alpha bitmaps. It has no GTK, GDK, GSK, Cairo, Pango or GLib dependency. It draws an Adwaita-like panel in the default dark Midnight or warm light palette with fractional-scale/viewport support, direct shared-memory pixel fills, a validated read-only-mapped primary font, a bounded automatic fallback chain for missing glyphs, a blinking caret, Alt+1–Alt+0 result launching, light/dark palette toggle via Ctrl+S, pointer hover/click launching, bounded glyph and icon caches, bounded clipboard paste and explicit size/time limits for icon conversion. Lilt rasterizes SVG icons on demand using a bounded worker queue. It uses `rsvg-convert` when available and an isolated built-in renderer otherwise. Modifier state resets on focus loss; pointer press state resets on leave, dismissal and seat capability removal.
- [Service](src/ui/service.rs) owns the D-Bus name and forwards activation commands to the Wayland event loop through a channel, without a GLib main loop. [Draw](src/ui/draw.rs) and [icons](src/ui/icons.rs) contain the software renderer and icon resolver, including golden snapshot, fallback-font, bounded-input and property tests.
- [Build choices, native alternatives, limitations and packaging notes](docs/engineering.md) describe the trade-offs, input/localization and accessibility bounds, compatibility details and manual checks. [Measurement commands and definitions](docs/benchmarks.md) cover startup, search, memory, idle CPU, disk use and build costs.

Lilt searches locally and collects no telemetry. It saves successful launches in SQLite and remembers your Ctrl+S choice in `${XDG_STATE_HOME:-$HOME/.local/state}/lilt/theme`. Typed queries stay in memory. Only an explicit `lilt --update` or `lilt --update --dry-run` checks for a new build. Applications you launch have their own network and privacy settings.

## License

Lilt is released under the MIT License; see [LICENSE](LICENSE). Third-party crate and bundled SQLite licenses and notices are in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
