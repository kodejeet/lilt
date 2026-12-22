# Lilt

A keyboard-driven application launcher for GNOME on Wayland, written in Rust.

![Lilt showing the search field and seven applications with Additional Drivers selected](./docs/screenshot.png)

![Animated demo of Lilt filtering applications, moving the selection and selecting the query](./docs/demo.gif)

The GIF is rendered with the same software renderer from representative fixture entries; the screenshot above shows the live panel.

Type an app name or abbreviation, use **↑** / **↓** (or **Ctrl+K** / **Ctrl+J**) to move through results, and press **Enter** to launch. **Ctrl+A** selects the query; typing, **Backspace** and **Delete** edit or replace it, **Ctrl+Backspace** / **Ctrl+W** delete the previous word, **Ctrl+U** discards the line and **Ctrl+V** pastes text from the Wayland clipboard (text/plain, capped at 64 KiB). The caret blinks while editing. **Esc** or losing keyboard focus closes the panel. Lilt keeps no query history. Pointer actions (hover, click-to-launch and click-outside dismissal) are not implemented in beta; see [Accessibility, pointer and text limitations](docs/engineering.md#accessibility-pointer-and-text-limitations).

## Compatibility

**Current build · 0.1.0 · x86-64 Linux · Wayland**

| OS or desktop environment | Status |
| --- | --- |
| Ubuntu 26.04.1 LTS, GNOME Shell 50.1, Wayland | Tested live on x86-64 in on-demand and resident modes, including real keyboard-handler editing/clipboard checks, a private headless Mutter run at 100%, 125%, 150% and 200% scale, and the full test suite. |
| Debian 13 (trixie), x86-64 | Release build and full headless test suite checked in a clean container; live GNOME Wayland session untested. Debian 13's packaged rustc is 1.85.1, which is too old for this tree's let-chains; install current stable Rust for tests and nightly Rust with `rust-src` for release builds with rustup. |
| Fedora 45 (Fedora/RHEL family), x86-64 | Release build and full headless test suite checked in a clean Fedora 45 container; live GNOME Wayland session and RHEL 10 untested. RHEL 9's glibc 2.34 lacks the loader support expected by the release build's packed relocations. |
| Arch Linux, x86-64 | Release build and full headless test suite checked in a clean container; live GNOME Wayland session untested. |
| openSUSE Tumbleweed, x86-64 | Release build and full headless test suite checked in a clean container; live GNOME Wayland session untested. |
| KDE Plasma on Wayland, Sway, Hyprland and other Wayland compositors | Untested. Requires xdg-shell, shared-memory buffers and a keyboard seat; Lilt uses no pointer protocol. Configure the shortcut in your compositor. Focus and placement may vary. |
| X11-only sessions, including GNOME on Xorg | Unsupported. Lilt requires a Wayland display. |
| ARM64 and other CPU architectures | The current binaries are x86-64 only. Other source builds are untested. |
| Native Windows and macOS | Unsupported. |

The clean-container runs install the distribution's compiler, `libxkbcommon` headers/data, GLib/GIO, `rsvg-convert`, fonts and test tools, then run the locked offline test suite with stable Rust (1.95.0 in the container check unless noted) and the release build with nightly Rust 1.97.0 and `rust-src`. The Fedora 45, Arch Linux and openSUSE Tumbleweed runs set `LILT_FONT` to the distribution's DejaVu Sans path for the system-font test because their font locations differ from the fixed candidate paths. They cover compilation, linking against that distribution's loader/libraries and all non-Wayland tests (catalog, search, renderer goldens, XKB layout tests, launch/helper cases, fake D-Bus service, installer lifecycle and custom input limits). A live Wayland session was only available on Ubuntu; Wayland-specific behavior on the other distributions still needs a desktop session check.

**Binary compatibility.** The current Ubuntu build of `lilt-ui` references `GLIBC_2.43` and requires glibc 2.43 or newer. On older systems, build both executables locally. The x86-64 GNU/Linux release profile uses packed relative relocations, which require a compatible linker and loader (glibc 2.36 or newer). Individual builds can require newer symbols.

**Runtime requirements.** Install `libxkbcommon.so.0`, the `gio` and `gdbus` commands (GLib/GIO) for launching apps, a supported UI font such as Cantarell or DejaVu Sans, and optionally `rsvg-convert` for SVG icons. D-Bus-activatable entries use `gdbus` to keep the activation call connected; Lilt falls back to `gio launch` if `gdbus` or a session bus is unavailable. Set `LILT_FONT` to a specific font file if the usual system paths are unavailable. Immutable root-owned font files are mapped read-only; user-owned or writable `LILT_FONT` files and mapping failures use the bounded read path. `Terminal=true` entries also need a terminal helper that GIO can invoke, such as `xdg-terminal-exec` or a configured desktop terminal; Lilt has no terminal fallback. Resident mode needs a D-Bus session bus. The optional login service uses systemd; its unit sets `MALLOC_ARENA_MAX=2` for Lilt itself and strips that variable from helpers so launched applications keep their normal allocator defaults. See [Linux distribution packages](#linux-distribution-packages) for package names.

### Linux distribution packages

Package names verified for the compatibility checks. Runtime packages are enough to run a locally built or installed release; build packages add the compiler, `pkg-config`, `libxkbcommon` headers and desktop validation tools.

| Family | Runtime packages | Build and validation packages |
| --- | --- | --- |
| Debian 13 / Ubuntu 26.04 | `libxkbcommon0`, `libc6`, `libglib2.0-bin` (`gio`, `gdbus`), `librsvg2-bin` (`rsvg-convert`), `fonts-cantarell` or `fonts-dejavu-core`, `dbus`, `systemd`; optional `xdg-terminal-exec` | `build-essential`, `pkg-config`, `libxkbcommon-dev`, `xkb-data`, `desktop-file-utils`, `time` |
| Fedora 45 / RHEL family | `libxkbcommon`, `glib2` (`gio`, `gdbus`), `librsvg2-tools`, `abattis-cantarell-vf-fonts` or `dejavu-sans-fonts`, `dbus`, `systemd`; optional `xdg-terminal-exec` | `gcc`, `pkgconf-pkg-config`, `libxkbcommon-devel`, `xkeyboard-config`, `desktop-file-utils` |
| Arch Linux | `libxkbcommon`, `glib2` (`gio`, `gdbus`), `librsvg`, `cantarell-fonts` or `ttf-dejavu`, `dbus`, `systemd`; optional `xdg-terminal-exec` | `base-devel`, `pkgconf`, `desktop-file-utils` |
| openSUSE Tumbleweed | `libxkbcommon0`, `glib2-tools` (`gio`, `gdbus`), `rsvg-convert`, `cantarell-fonts` or `dejavu-fonts`, `dbus-1`, `systemd`; optional `xdg-terminal-exec` | `gcc`, `pkgconf-pkg-config`, `libxkbcommon-devel`, `xkeyboard-config`, `desktop-file-utils` |

The package names above were checked in the container images/repositories (not every optional runtime or validation package was installed in each image); package splits can differ in older releases. On distributions whose packaged Rust is older than this tree requires (notably Debian 13), install stable Rust with rustup before running Cargo. Release builds also need nightly Rust with `rust-src` (`rustup toolchain install nightly --component rust-src`); `scripts/release.sh` checks for it and prints that command if missing. Development tests that exercise Wayland keyboard/clipboard behavior additionally need `dbus-run-session`, `wl-copy` and a Wayland session; `scripts/test-scales.sh` needs `mutter` and `python3-gi`.

## How it works

- **On demand** runs only while the panel is open. The optional resident keeps the search index and bounded caches in memory, then releases the Wayland surface and pixel buffer on dismissal.
- **Search** gives exact matches priority and handles word prefixes, initials, Unicode and small spelling mistakes. Choose six, seven or eight visible results.
- **Native Wayland** uses software rendering and supports fractional scaling. GNOME controls placement and focus. No Shell extension is required.

In the [Wayland benchmarks](docs/benchmarks.md), the optimized resident probe used about 2.4 MiB of proportional memory while hidden and 2.9 MiB while visible. It recorded zero idle CPU ticks over 12 seconds. Both release executables together are 1,076,376 bytes (1.03 MiB). The release build uses nightly Rust's `build-std` with immediate abort and maps immutable OS fonts read-only; the measurements include startup trade-offs and the earlier GTK comparison.

## Quick start

With stable Rust for tests and nightly Rust with `rust-src` for release builds installed, plus the [build prerequisites](#build-and-test), run these commands from the repository root.

```sh
./scripts/release.sh
./target/release/lilt
```

For a global hotkey, follow [per-user installation and Alt+Space](#per-user-installation-and-altspace). See [planned features](todos.md) for deferred work.

## Build and test

Cargo schedules one build job at a time. Development builds are incremental with debug symbols disabled. See [build profiles and trade-offs](docs/engineering.md#build-profiles-and-trade-offs).

Development and tests use stable Rust (a recent stable toolchain is required; this tree uses edition 2024 and let-chains, so Debian 13's rustc 1.85.1 is too old). Release builds use nightly Rust with `rust-src` (`rustup toolchain install nightly --component rust-src`), a C toolchain, a compatible linker, `pkg-config` and the `libxkbcommon` development files. `scripts/release.sh` compiles `std` and `panic_abort` with `optimize_for_size` and immediate abort, removes unwind, backtrace and location/formatting metadata, and uses the bundled `rust-lld` for section GC and identical-code folding; it currently supports x86_64 GNU/Linux only. The commands below assume rustup and Cargo’s default `target/` directory. See [Compatibility](#compatibility) for runtime requirements and [Linux distribution packages](#linux-distribution-packages) for other distributions.

Only if prerequisites are missing, these Ubuntu packages cover the build, optional SVG conversion, font rendering and validation tools:

```sh
sudo apt install build-essential pkg-config libxkbcommon-dev xkb-data librsvg2-bin libglib2.0-bin fonts-dejavu-core desktop-file-utils time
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
./scripts/test-scales.sh
```

The first test command omits the Wayland UI and launch dependencies. It covers ranking, Unicode normalization, edit limits, XDG precedence, visibility filters, bounded input reads and resident catalog refresh. The full suite adds the UI, renderer golden snapshots and visible-text assertions, blank/corrupt font rejection, real `xkbcommon` keyboard/compose/AltGr/Cyrillic/numpad/key-repeat tests, renderer clipping/selection/caret checks, inherited icon themes and SVG output bounds, install/upgrade/uninstall lifecycle in a private filesystem, real desktop-entry fixtures (including Flatpak/Snap/symlink/unreadable/malformed cases), launch helper failure/D-Bus activation and fallback/terminal/missing-`gio` cases and fake-bus service lifecycle tests. `xkbcommon 0.8.0` is a dev-dependency already present transitively through SCTK; it lets the tests build real keymaps without requiring a running compositor. The deterministic fixture fonts and golden PNGs are under `tests/fixtures/`; regenerate goldens with `LILT_UPDATE_GOLDENS=1 cargo +stable test --locked --bin lilt-ui ui::draw::tests::golden_snapshots`.

`scripts/test-wayland.sh` builds the instrumented probe binaries, runs a hidden resident through two warm presentations (checking the frame callback and that shared-memory buffers are unmapped while hidden), then checks one-shot presentation, duplicate bus ownership and the keyboard handler (editing shortcuts, synthetic focus-loss modifier reset, rapid double-Enter suppression and launch recovery) against private desktop entries and helper stubs in the live Wayland session. Its opt-in clipboard check exercises real `Ctrl+V` through Wayland `wl_data_device` without running by default:

```sh
# Warning: overwrites then clears the live clipboard. Use a disposable session
# or save/restore clipboard contents around the command.
LILT_KEY_CLIPBOARD=1 ./scripts/test-wayland.sh
```

The opt-in test requires `/usr/bin/wl-copy`. `scripts/test-scales.sh` runs a private headless Mutter session (it does not touch the live desktop) at 100%, 125%, 150% and 200% fractional scale and checks the probe's logical/buffer widths and frame callbacks; it needs `dbus-run-session`, `mutter` and `python3-gi`. The optional offscreen renderer soak runs with `cargo +stable test --locked --release --bin lilt-ui render_soak -- --ignored --nocapture`. The [verification checklist](docs/engineering.md#first-run-checklist) lists automated checks and the remaining manual session checks.

The release builds two small binaries. `scripts/release.sh` requires nightly Rust with `rust-src` and the x86_64 GNU/Linux target. It outputs stripped binaries without unwind tables or backtrace/panic-location symbolization and maps immutable OS font files read-only on first draw; stable Rust remains sufficient for development, tests and the probe scripts. Run `./target/release/lilt` directly in a GNOME Wayland session to try it before installing; `lilt` is the lightweight dispatcher and `lilt-ui` is the pure-Rust software-rendered Wayland UI it starts when no resident is running.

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

The installed unit runs `~/.local/bin/lilt-ui --resident` with `Environment=MALLOC_ARENA_MAX=2`, capping glibc's per-process malloc arena reservations, and `KillMode=process` so applications launched through Lilt survive a service stop or restart. Helpers strip `MALLOC_ARENA_MAX` from their environment so launched applications are unaffected. The unit retries briefly at startup if the Wayland compositor is not ready yet. The graphical user manager needs the session's Wayland display, desktop, and XDG data directories. If Flatpaks appear on demand but disappear in resident mode, compare `systemctl --user show-environment | grep -E '^(WAYLAND_DISPLAY|XDG_CURRENT_DESKTOP|XDG_DATA_DIRS)='` with the login session. Log out and back in after changing Flatpak integration. No separate custom D-Bus activation service is installed; the resident itself owns `local.lilt.Launcher` and implements `org.freedesktop.Application.Activate` with a small raw D-Bus thread.

The dispatcher keeps the warm path small: it authenticates to the session bus and sends the `org.freedesktop.Application.Activate` call directly without loading GIO, GTK or the UI, then exits when the resident accepts it. If no resident is listening, it `exec`s the sibling `lilt-ui` as a one-shot process. The resident does not read application desktop files until its first presentation; hiding destroys its Wayland surface, viewport and shared-memory buffer while keeping the sorted application index, font and bounded icon caches.

To return to on-demand use, run `systemctl --user disable --now lilt.service`. To remove Lilt, stop any resident first and then run the following.

```sh
./uninstall.sh
systemctl --user daemon-reload
```

Remove the custom shortcut in GNOME Settings and restore the window menu binding if desired. The uninstaller retains your config and any modified unit. It checks both installed executables against the digests in the generated desktop file. `tests/install.rs` exercises clean install, upgrade, modified-config preservation and modified-unit refusal/retention in a copied checkout with fake `systemctl`; actual `systemctl --user enable --now`, real logout/login and the desktop shortcut remain manual session checks.

## Troubleshooting

- **No panel appears / `Wayland setup failed`.** Lilt requires a Wayland session with `xdg-shell`, `wl_shm` and a keyboard seat. Check `echo "$WAYLAND_DISPLAY"` and `echo "$XDG_RUNTIME_DIR"` in the same environment that launches Lilt. X11/Xorg sessions are unsupported. Run `./target/release/lilt` from a terminal to see the specific setup error. In resident mode, check `systemctl --user status lilt.service` and `journalctl --user -u lilt.service`.
- **Shortcut appears to do nothing.** Confirm the GNOME custom shortcut command is the absolute path printed by `./install.sh` and is unchanged between modes. A duplicate one-shot launch is deliberately ignored. If `lilt` starts `lilt-ui` but focus does not arrive, wait for the compositor to configure the fresh toplevel; GNOME decides placement and focus. Check `pgrep -a lilt-ui` for a stale or hidden resident, then stop it before retrying.
- **Resident starts at login but does not see the right display or Flatpaks.** The user systemd manager must inherit `WAYLAND_DISPLAY`, `XDG_CURRENT_DESKTOP`, `XDG_DATA_DIRS`, `XDG_CONFIG_HOME` and related environment variables. Compare `systemctl --user show-environment | grep -E '^(WAYLAND_DISPLAY|XDG_CURRENT_DESKTOP|XDG_DATA_DIRS|XDG_DATA_HOME)='` with your login shell, then log out and back in after changing Flatpak integration. The unit is `PartOf=graphical-session.target`; enabling the unit does not replace a logout/login verification.
- **An app does not launch.** The panel stays open with `Could not launch that application. Try again.` and writes the reason to stderr. If the message is `Could not start gio launch: ...`, install the GLib/GIO package containing `/usr/bin/gio` (`libglib2.0-bin` on Debian/Ubuntu, `glib2` on Fedora/Arch, `glib2-tools` on openSUSE). `DBusActivatable=true` entries are activated over the session bus with `gdbus` from the same package; if `gdbus` is missing or the session bus is unreachable, Lilt falls back to `gio launch`, and other D-Bus activation failures are reported under `gdbus activation failed: ...`. If a `Terminal=true` entry fails with a message mentioning a missing terminal, install/configure a terminal helper GIO recognizes, such as `xdg-terminal-exec` or the desktop's terminal setting; Lilt intentionally adds no terminal fallback. Stale or edited entries are revalidated before launch and may report `The application changed or is no longer available.`
- **Some icons are neutral rounded squares.** This is the fallback for a missing icon, a failed conversion, a pending conversion or an unsupported/corrupt/oversized file. Install `rsvg-convert` (`librsvg2-bin` on Debian/Ubuntu, `librsvg2-tools` on Fedora, `rsvg-convert` on openSUSE and `librsvg` on Arch) for SVG icons. PNG icons still work without it. Icon themes are resolved from a fixed seed list and `index.theme` inheritance rather than GSettings.
- **Text is blank or missing accented/CJK/Cyrillic characters.** Lilt validates candidate fonts by rasterizing sample glyphs and rejects blank or corrupt fonts. It loads a single font from `LILT_FONT` or the known Cantarell/Adwaita/Noto/DejaVu paths; immutable root-owned font files are mapped read-only, while user-owned or writable files use the bounded copy path. Set `LILT_FONT` to a known-good `.ttf`/`.otf` (for example DejaVu Sans or Noto Sans) if the default is missing or lacks your app-name glyphs. There is no automatic glyph fallback across multiple fonts yet, and no HarfBuzz shaping.
- **`Ctrl+V` does nothing.** The compositor must advertise `wl_data_device_manager` and the clipboard owner must offer a supported text MIME type (`text/plain`, `text/plain;charset=utf-8`, `UTF8_STRING`, etc.). Selections over 64 KiB or invalid UTF-8 are rejected with a message on stderr. Lilt never modifies the clipboard.
- **A huge or malformed entry/font/icon is ignored.** This is intentional: desktop entries are capped at 512 KiB, fonts at 8 MiB, PNG icons at 4 MiB and 2048×2048/4 M pixels, SVG sources at 1 MiB with 4 MiB output and a 5 s converter timeout, theme indexes at 64 KiB and clipboard reads at 64 KiB. See [Bounds and malformed inputs](docs/engineering.md#bounds-and-malformed-inputs).
- **Scaling looks blurry or 1×.** Fractional scaling uses `wp_fractional_scale_v1` and `wp_viewporter` when the compositor advertises them; otherwise integer scale applies. Run `./scripts/test-scales.sh` to check the renderer at 100%, 125%, 150% and 200% in a private headless Mutter session.
- **Uninstall kept files.** The uninstaller retains user config and refuses to remove a modified unit; it prints the retained paths. Remove them manually only after checking they are yours. The installer refuses to overwrite an unrecognized desktop entry, binary or modified unit.

## Beta limitations and manual checks

- **Keyboard-only.** There is no pointer protocol handling, so hover, click-to-launch and click-outside dismissal are not implemented in beta. The GNOME shortcut and keyboard focus manage the panel.
- **Accessibility and IME.** Lilt has no AT-SPI tree, screen-reader integration, `text-input-v3`/IME composition windows or HarfBuzz shaping. Layout text, dead keys, AltGr and `xkbcommon` compose work; `Ctrl+V` handles clipboard paste. Complex script shaping and IME input are documented limitations rather than finished features.
- **Single font.** App names and queries are drawn with one loaded font and no fallback chain; choose a broader font with `LILT_FONT` if your entries need additional scripts.
- **Wayland coverage.** Live Wayland testing is on GNOME 50.1/Mutter; fractional scales 100/125/150/200% are automated in headless Mutter. Mixed-DPI multi-monitor hotplug, runtime scale changes, overview/workspace switching, lock screen, full-screen windows and immediate reopen after launch remain manual checks in the [first-run checklist](docs/engineering.md#first-run-checklist). Other Wayland compositors are untested.
- **Launch and service.** `gio launch` handles desktop launch semantics including `Terminal=true` (Lilt has no terminal fallback). For valid `DBusActivatable=true` entries, `gdbus` keeps the session-bus connection open until `org.freedesktop.Application.Activate` returns, avoiding lost activation calls; missing `gdbus` or connection failures fall back to `gio launch`. The D-Bus service's missing-bus, failure and restart behavior is covered by fake-bus tests, while a real GNOME logout/login is a manual session check.
- **Still deferred.** CI workflows, parser fuzzing, a global cap on concurrent SVG conversions, a long lifecycle/memory soak, release licensing/versioning/artifacts and light-theme support are tracked as not implemented in [todos.md](todos.md). The optional offscreen `render_soak` is a rendering stress test, not a lifecycle leak soak.

## Architecture

- [Dispatcher](src/bin/lilt.rs) is the tiny `lilt` command. It speaks the session-bus authentication and `org.freedesktop.Application.Activate` protocol directly, links only the C runtime and Rust support libraries, and falls back to `exec`ing `lilt-ui` when no resident owns the application name.
- [Catalog](src/catalog.rs) discovers XDG desktop entries with pure standard-library code, matching the visibility and precedence rules users expect from GIO: user overrides, hidden tombstones, `NoDisplay`, `OnlyShowIn`/`NotShowIn`, `TryExec`, localized names and Flatpak/Snap exports already in `XDG_DATA_DIRS`. A resident checks directory mtimes and per-entry metadata on each presentation and refreshes the catalog when it detects changes. A worker revalidates the selection, activates valid `DBusActivatable=true` entries with a blocking `gdbus` call (falling back to `gio launch` for `Exec` entries, invalid D-Bus IDs, or a missing helper/session bus), bounds helper diagnostics and checks exit status. Query text never reaches a shell, and oversized, unreadable or malformed entries are skipped by bounded reads.
- [Search](src/search.rs) normalizes names during indexing with compatibility composition and case folding. Exact, word, prefix, acronym, substring, bounded spelling corrections and compact subsequences compete for a fixed set of up to eight slots. Equal scores follow normalized name length and desktop ID.
- [UI](src/ui.rs) is a pure-Rust Wayland client built on `smithay-client-toolkit`, using `tiny-skia` for software rendering and `ttf-parser` to rasterize glyph outlines lazily on demand into cached alpha bitmaps. It has no GTK, GDK, GSK, Cairo, Pango or GLib dependency. It draws a dark Adwaita-like panel with fractional-scale/viewport support, direct shared-memory pixel fills, a validated read-only-mapped system font (bounded copy for user/writable files), a blinking caret, bounded glyph and icon caches, bounded clipboard paste and explicit size/time limits for icon conversion. SVG icons are rasterized asynchronously through the system `rsvg-convert` only when first needed. Modifier state resets on focus loss.
- [Service](src/ui/service.rs) owns the D-Bus name and forwards activation commands to the Wayland event loop through a channel, without a GLib main loop. [Draw](src/ui/draw.rs) and [icons](src/ui/icons.rs) contain the software renderer and icon resolver, including golden snapshot and bounded-input tests.
- [Build choices, native alternatives, limitations and packaging notes](docs/engineering.md) describe the trade-offs, input/localization and accessibility bounds, compatibility details and manual checks. [Measurement commands and definitions](docs/benchmarks.md) cover startup, search, memory, idle CPU, disk use and build costs.

The runtime contains no remote search, telemetry, database, shell extension or persistent service unless you enable the optional user unit. Applications that you choose to launch have their own behavior.
