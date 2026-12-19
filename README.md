# Lilt

A keyboard-driven application launcher for GNOME on Wayland, written in Rust.

![Lilt showing the search field and seven applications with Additional Drivers selected](./docs/screenshot.png)

Type an app name or abbreviation, use **↑** and **↓** (or **Ctrl+K** and **Ctrl+J**) to move through results, and press **Enter** to launch. **Ctrl+A** selects the query; typing, **Backspace** and **Delete** edit or replace it, while **Ctrl+U** and **Ctrl+W** discard the line or the previous word. **Esc** or switching focus closes the panel. Lilt keeps no query history.

## Compatibility

**Current build · 0.1.0 · x86-64 Linux · Wayland**

| OS or desktop environment | Status |
| --- | --- |
| Ubuntu 26.04.1 LTS, GNOME Shell 50.1, Wayland | Tested on x86-64 in both on-demand and resident modes, including 125% display scaling. |
| Other Linux distributions with GNOME on Wayland, including Fedora, Debian and Arch Linux | Untested. Build from source on the target system and check the runtime requirements below. |
| KDE Plasma on Wayland, Sway, Hyprland and other Wayland compositors | Untested. Requires xdg-shell, shared-memory buffers and a keyboard seat. Configure the shortcut in your compositor. Focus and placement may vary. |
| X11-only sessions, including GNOME on Xorg | Unsupported. Lilt requires a Wayland display. |
| ARM64 and other CPU architectures | The current binaries are x86-64 only. Other source builds are untested. |
| Native Windows and macOS | Unsupported. |

**Binary compatibility.** The current Ubuntu build of `lilt-ui` references `GLIBC_2.43` and requires glibc 2.43 or newer. On older systems, build both executables locally. The x86-64 GNU/Linux release profile uses packed relative relocations, which require a compatible linker and loader (glibc 2.36 or newer). Individual builds can require newer symbols.

**Runtime requirements.** Install `libxkbcommon`, the `gio` command for launching apps and a supported UI font such as Cantarell or DejaVu Sans. You can set `LILT_FONT` to a font file. SVG icons use `rsvg-convert`. Resident mode needs a D-Bus session bus. The optional login service uses systemd.

## How it works

- **On demand** runs only while the panel is open. The optional resident keeps the search index and bounded caches in memory, then releases the Wayland surface and pixel buffer on dismissal.
- **Search** gives exact matches priority and handles word prefixes, initials, Unicode and small spelling mistakes. Choose six, seven or eight visible results.
- **Native Wayland** uses software rendering and supports fractional scaling. GNOME controls placement and focus. No Shell extension is required.

In the [Wayland benchmarks](docs/benchmarks.md), the resident used about 3.15 MiB of proportional memory while hidden and 3.66 MiB while visible. It recorded zero idle CPU ticks over 12 seconds. Both release executables together are about 1.77 MB. The measurements include startup trade-offs and the earlier GTK comparison.

## Quick start

With stable Rust and the [build prerequisites](#build-and-test) installed, run these commands from the repository root.

```sh
./scripts/release.sh
./target/release/lilt
```

For a global hotkey, follow [per-user installation and Alt+Space](#per-user-installation-and-altspace). See [planned features](todos.md) for deferred work.

## Build and test

Cargo schedules one build job at a time. Development builds are incremental with debug symbols disabled. See [build profiles and trade-offs](docs/engineering.md#build-profiles-and-trade-offs).

Build with stable Rust, a C toolchain, a compatible linker, `pkg-config` and the `libxkbcommon` development files. The commands below assume rustup and Cargo’s default `target/` directory. See [Compatibility](#compatibility) for runtime requirements.

Only if prerequisites are missing, these Ubuntu packages cover the build, optional SVG conversion and validation tools.

```sh
sudo apt install build-essential pkg-config libxkbcommon-dev librsvg2-bin libglib2.0-bin desktop-file-utils time
```

Run from the repository root. Resolve dependencies once and keep the generated lockfile under version control after review. The initial fetch needs access to the Rust package registry.

```sh
cd "$HOME/projects/extension/gnome/launcher"
cargo +stable fetch --locked
cargo +stable test --locked --no-default-features
./scripts/dev.sh stable
cargo +stable test --locked --all-targets
cargo +stable clippy --locked --all-targets -- -D warnings
cargo +stable clippy --locked --all-targets --features probe -- -D warnings
cargo +stable check --locked --all-targets --features probe
cargo +stable fmt --all -- --check
./scripts/release.sh
desktop-file-validate packaging/local.lilt.Launcher.desktop
./scripts/test-wayland.sh
```

The first test command omits the Wayland UI and launch dependencies. It covers ranking, Unicode normalization, edit limits, XDG precedence, visibility filters and resident catalog refresh in a separate process with private XDG directories. The full suite also builds the UI and covers configuration parsing, panel geometry, inherited icon themes and SVG rasterization to stdout. `scripts/test-wayland.sh` builds the instrumented probe binaries, runs a hidden resident through two warm presentations (checking the frame callback and that shared-memory buffers are unmapped while hidden), then checks one-shot presentation, duplicate bus ownership and the keyboard handler against private desktop entries and helper stubs in the live Wayland session. The [verification checklist](docs/engineering.md#first-run-checklist) covers the remaining manual checks.

The release builds two small binaries. Run `./target/release/lilt` directly in a GNOME Wayland session to try it before installing; `lilt` is the lightweight dispatcher and `lilt-ui` is the pure-Rust software-rendered Wayland UI it starts when no resident is running.

## Per-user installation and Alt+Space

```sh
./install.sh
```

The installer copies an existing release to `~/.local/bin/lilt` and `~/.local/bin/lilt-ui`, writes the desktop entry under `$XDG_DATA_HOME/applications` and creates `$XDG_CONFIG_HOME/lilt/config` only if missing. The defaults are `~/.local/share` and `~/.config`. The one setting, `results=7`, accepts 6, 7 or 8. A running resident reads changes on restart. The installer neither builds code nor edits GNOME preferences. The generated desktop entry records digests for both installed binaries; the installer and uninstaller refuse to overwrite or remove unrecognized files.

1. Open **Settings → Keyboard → View and Customize Shortcuts**.
2. Under **Windows**, clear or reassign **Activate the window menu** if it owns **Alt+Space**.
3. Under **Custom Shortcuts**, add **Lilt**. Use the absolute command printed by the installer. On this host it is `/home/kode/.local/bin/lilt`. Quote the full path if it contains spaces.
4. Assign **Alt+Space**. Keep the command the same in both modes.

See [GNOME's shortcut instructions](https://help.gnome.org/gnome-help/keyboard-shortcuts-set.html). Lilt has no global keyboard listener. GNOME decides the final window placement and whether to give it focus. Each presentation creates a fresh xdg toplevel so Mutter treats it as a new window; the [Wayland design notes](docs/engineering.md#window-management) explain why exact centering and guaranteed activation cannot be promised.

## Optional resident mode

Without a resident, each `lilt` invocation exits when the UI is dismissed or after launching an application. For a warm session, either run `~/.local/bin/lilt --resident` in a terminal and leave it open, or install the optional unit. Start with no existing Lilt UI instance. The resident starts hidden and accepts normal `lilt` invocations on the session bus. Stop a foreground resident with Ctrl+C.

To opt in at login, install the optional unit and enable it explicitly.

```sh
./install.sh --with-service
systemctl --user daemon-reload
systemctl --user enable --now lilt.service
systemctl --user status lilt.service
```

The installed unit runs `~/.local/bin/lilt-ui --resident`. The graphical user manager needs the session's Wayland display, desktop, and XDG data directories. If Flatpaks appear on demand but disappear in resident mode, compare `systemctl --user show-environment | grep -E '^(WAYLAND_DISPLAY|XDG_CURRENT_DESKTOP|XDG_DATA_DIRS)='` with the login session. Log out and back in after changing Flatpak integration. No separate custom D-Bus activation service is installed; the resident itself owns `local.lilt.Launcher` and implements `org.freedesktop.Application.Activate` with a small raw D-Bus thread.

The dispatcher keeps the warm path small: it authenticates to the session bus and sends the `org.freedesktop.Application.Activate` call directly without loading GIO, GTK or the UI, then exits when the resident accepts it. If no resident is listening, it `exec`s the sibling `lilt-ui` as a one-shot process. The resident does not read application desktop files until its first presentation; hiding destroys its Wayland surface, viewport and shared-memory buffer while keeping the sorted application index, font and bounded icon caches.

To return to on-demand use, run `systemctl --user disable --now lilt.service`. To remove Lilt, stop any resident first and then run the following.

```sh
./uninstall.sh
systemctl --user daemon-reload
```

Remove the custom shortcut in GNOME Settings and restore the window menu binding if desired. The uninstaller retains your config and any modified unit. It checks both installed executables against the digests in the generated desktop file.

## Architecture

- [Dispatcher](src/bin/lilt.rs) is the tiny `lilt` command. It speaks the session-bus authentication and `org.freedesktop.Application.Activate` protocol directly, links only the C runtime and Rust support libraries, and falls back to `exec`ing `lilt-ui` when no resident owns the application name.
- [Catalog](src/catalog.rs) discovers XDG desktop entries with pure standard-library code, matching the visibility and precedence rules users expect from GIO: user overrides, hidden tombstones, `NoDisplay`, `OnlyShowIn`/`NotShowIn`, `TryExec`, localized names and Flatpak exports already in `XDG_DATA_DIRS`. A resident checks directory mtimes and per-entry metadata on each presentation and refreshes the catalog when it detects changes. A worker revalidates the selection, runs `gio launch` and checks its exit status. Query text never reaches a shell.
- [Search](src/search.rs) normalizes names during indexing with compatibility composition and case folding. Exact, word, prefix, acronym, substring, bounded spelling corrections and compact subsequences compete for a fixed set of up to eight slots. Equal scores follow normalized name length and desktop ID.
- [UI](src/ui.rs) is a pure-Rust Wayland client built on `smithay-client-toolkit`, using `tiny-skia` for software rendering and `ttf-parser` to rasterize glyph outlines lazily on demand into cached alpha bitmaps. It has no GTK, GDK, GSK, Cairo, Pango or GLib dependency. It draws a dark Adwaita-like panel with fractional-scale/viewport support, direct shared-memory pixel fills, a validated system font, a bounded glyph cache and a bounded icon cache. SVG icons are rasterized asynchronously through the system `rsvg-convert` only when first needed.
- [Service](src/ui/service.rs) owns the D-Bus name and forwards activation commands to the Wayland event loop through a channel, without a GLib main loop. [Draw](src/ui/draw.rs) and [icons](src/ui/icons.rs) contain the software renderer and icon resolver.
- [Build choices, native alternatives, limitations and packaging notes](docs/engineering.md) describe the trade-offs. [Measurement commands and definitions](docs/benchmarks.md) cover startup, search, memory, idle CPU, disk use and build costs.

The runtime contains no remote search, telemetry, database, shell extension or persistent service unless you enable the optional user unit. Applications that you choose to launch have their own behavior.
