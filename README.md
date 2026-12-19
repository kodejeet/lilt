# Lilt

A keyboard-driven application launcher for GNOME on Wayland. Type an application name or abbreviation, choose a result with **↑** or **↓**, and press **Enter**. **Esc** dismisses the popup. Losing focus also dismisses it. No query history is written.

![Lilt application launcher showing the search field and application results](docs/screenshot.png)

**Previous installation checks.** Dependencies are locked in `Cargo.lock` and fetched locally. On the development host (Ubuntu 26.04, GNOME 50.1 Wayland, stable Rust 1.95.0), the locked headless and UI tests, probe-feature tests, Clippy, formatting check, release build, desktop-entry validation and live Wayland probe test all passed. The installer, desktop entry and optional resident unit were installed and enabled for the current user, with **Alt+Space** kept as a GNOME custom shortcut without changing existing shortcuts. Synthetic keyboard input exercised the installed shortcut for warm and cold activation, filtering, arrow selection and wrapping, launching a disposable desktop entry through `gio launch`, Escape dismissal, focus-loss dismissal, query reset on reactivation and one-shot exit. `blur-my-shell@aunetx` remained enabled, active at version 80 with its settings untouched. The installed resident maps no GTK, GIO, GLib, GDK, GSK, Cairo or Pango libraries. Current measurements are in [Measurement protocol and results](docs/benchmarks.md); raw samples are kept locally under `measurements/` (ignored by Git).

The [branch comparison](docs/benchmarks.md) covers the newer source and private probes. The installed service has not been replaced by this build.

## Build and test

Cargo schedules one build job at a time. Development builds are incremental with debug symbols disabled. See [build profiles and trade-offs](docs/engineering.md#build-profiles-and-trade-offs).

The target is Ubuntu 26.04 on x86-64 with GNOME 50.1 Wayland and stable Rust. The x86-64 GNU/Linux release uses packed relative relocations and needs a compatible linker and loader (glibc 2.36 or newer). Other Linux systems need a C toolchain and linker, `libxkbcommon` development files, a Wayland session and a user bus. GTK, GLib, GIO and Cairo development headers are **not** build dependencies of Lilt. The launcher calls `/usr/bin/gio launch` only when you choose an application, and calls `rsvg-convert` on demand for SVG icons. The commands assume rustup and Cargo's normal `target/` directory.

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
- [Catalog](src/catalog.rs) discovers XDG desktop entries with pure standard-library code, matching the visibility and precedence rules users expect from GIO: user overrides, hidden tombstones, `NoDisplay`, `OnlyShowIn`/`NotShowIn`, `TryExec`, localized names and Flatpak exports already in `XDG_DATA_DIRS`. A resident checks directory mtimes and per-entry metadata on each presentation and reparses only changed files. Launching revalidates the selected entry and hands it to `gio launch` on demand; query text never reaches a shell.
- [Search](src/search.rs) normalizes names during indexing with compatibility composition and case folding. Exact, word, prefix, acronym, substring, bounded spelling corrections and compact subsequences compete for a fixed set of up to eight slots. Equal scores follow normalized name length and desktop ID.
- [UI](src/ui.rs) is a pure-Rust Wayland client built on `smithay-client-toolkit`, using `tiny-skia` for software rendering and `ttf-parser` to rasterize glyph outlines lazily on demand into cached alpha bitmaps. It has no GTK, GDK, GSK, Cairo, Pango or GLib dependency. It draws a dark Adwaita-like panel with fractional-scale/viewport support, direct shared-memory pixel fills, a validated system font, a bounded glyph cache and a bounded icon cache. SVG icons are rasterized asynchronously through the system `rsvg-convert` only when first needed.
- [Service](src/ui/service.rs) owns the D-Bus name and forwards activation commands to the Wayland event loop through a channel, without a GLib main loop. [Draw](src/ui/draw.rs) and [icons](src/ui/icons.rs) contain the software renderer and icon resolver.
- [Build choices, native alternatives, limitations and packaging notes](docs/engineering.md) describe the trade-offs. [Measurement commands and definitions](docs/benchmarks.md) cover startup, search, memory, idle CPU, disk use and build costs.

The runtime contains no remote search, telemetry, database, shell extension or persistent service unless you enable the optional user unit. The enabled `blur-my-shell@aunetx` extension is left untouched. Applications that you choose to launch have their own behavior.
