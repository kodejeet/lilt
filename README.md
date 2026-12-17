# Lilt

A keyboard-driven application launcher for GNOME on Wayland. Type an application name or abbreviation, choose a result with **↑** or **↓**, and press **Enter**. **Esc** dismisses the popup. Losing focus also dismisses it. No query history is written.

**Verified in this working tree.** Dependencies are locked in `Cargo.lock` and fetched locally. On the development host (Ubuntu 26.04, GNOME 50.1 Wayland, stable Rust 1.95.0), the locked headless and UI tests, Clippy, formatting check, probe build, desktop-entry validation, X11-only rejection and the ignored Wayland UI test all passed. The installer, desktop entry and optional resident unit were installed and enabled for the current user, with **Alt+Space** added as a new GNOME custom shortcut without changing existing shortcuts. The live Wayland shortcut was exercised for warm and cold activation, filtering, arrow navigation, launch, dismissal, focus-loss dismissal and reactivation reset. `blur-my-shell@aunetx` remained enabled and active with unchanged settings. Current results and unmet targets are in [Measurement protocol and results](docs/benchmarks.md); raw samples are kept locally under `measurements/`.

## Build and test

Cargo schedules one build job at a time. Development builds are incremental with debug symbols disabled. For quick iterations on discovery and matching, `./scripts/dev.sh stable --no-default-features --lib` skips the GTK bindings. See the [optional Cranelift and mold settings](docs/engineering.md#build-profiles-and-trade-offs).

The target is Ubuntu 26.04 on x86-64 with GNOME 50.1. The inspected machine has GTK 4.22.4 and GLib 2.88 development files; libadwaita is not used. Other Linux systems need compatible development headers, pkg-config, a C linker driver, a current stable Rust toolchain and a Wayland session with a user bus. The commands assume rustup and Cargo's normal `target/` directory.

Only if prerequisites are missing, these Ubuntu packages cover the native build dependencies and the measurement and desktop validation tools.

```sh
sudo apt install build-essential pkg-config libgtk-4-dev libglib2.0-dev desktop-file-utils time
```

Run from the repository root. Resolve dependencies once and keep the generated lockfile under version control after review. The initial fetch needs access to the Rust package registry.

```sh
cd "$HOME/projects/extension/gnome/launcher"
cargo +stable generate-lockfile
cargo +stable fetch --locked
cargo +stable test --locked --no-default-features
./scripts/dev.sh stable
cargo +stable test --locked --all-targets
cargo +stable check --locked --all-targets --features probe
cargo +stable clippy --locked --all-targets
cargo +stable fmt --all -- --check
./scripts/release.sh
desktop-file-validate packaging/local.lilt.Launcher.desktop
./scripts/test-wayland.sh
```

The first test command omits GTK and the launch path. It covers ranking, Unicode, edit limits and actual GIO discovery in a separate process with private XDG directories. The full suite also builds the UI and checks configuration parsing. `scripts/test-wayland.sh` compiles first, then runs the ignored UI test in a real Wayland session with a private desktop fixture whose `Exec` is `/usr/bin/true`; it checks entry focus, wrapping selection, empty results, dismissal, reset on reactivation and GIO launch completion. The [verification checklist](docs/engineering.md#first-run-checklist) covers the remaining manual and installation checks.

The release builds two small binaries. Run `./target/release/lilt` directly in a GNOME Wayland session to try it before installing; `lilt` is the lightweight dispatcher and `lilt-ui` is the GTK4 UI it starts.

## Per-user installation and Alt+Space

```sh
./install.sh
```

The installer copies an existing release to `~/.local/bin/lilt` and `~/.local/bin/lilt-ui`, writes the desktop entry under `$XDG_DATA_HOME/applications` and creates `$XDG_CONFIG_HOME/lilt/config` only if missing. The defaults are `~/.local/share` and `~/.config`. The one setting, `results=7`, accepts 6, 7 or 8. A running resident reads changes on restart. The installer neither builds code nor edits GNOME preferences. The generated desktop entry records digests for both installed binaries; the installer and uninstaller refuse to overwrite or remove unrecognized files.

1. Open **Settings → Keyboard → View and Customize Shortcuts**.
2. Under **Windows**, clear or reassign **Activate the window menu** if it owns **Alt+Space**.
3. Under **Custom Shortcuts**, add **Lilt**. Use the absolute command printed by the installer. On this host it is `/home/kode/.local/bin/lilt`. Quote the full path if it contains spaces.
4. Assign **Alt+Space**. Keep the command the same in both modes.

See [GNOME’s shortcut instructions](https://help.gnome.org/gnome-help/keyboard-shortcuts-set.html). Lilt has no global keyboard listener. GNOME decides the final window placement and whether to give it focus. The entry requests focus immediately. The [Wayland design notes](docs/engineering.md#window-management) explain why exact centering and focus cannot be promised.

## Optional resident mode

The default command exits on dismissal or after a successful launch request finishes. For an occasional warm session, run `~/.local/bin/lilt --resident` in a terminal and leave it open. Start with no existing Lilt instance. The resident starts hidden and accepts normal `lilt` invocations on the session bus. Stop a foreground resident with Ctrl+C.

To opt in at login instead, install the optional unit and enable it explicitly.

```sh
./install.sh --with-service
systemctl --user daemon-reload
systemctl --user enable --now lilt.service
systemctl --user status lilt.service
```

The installed unit runs `~/.local/bin/lilt-ui --resident`. The graphical user manager needs the session's Wayland display, desktop, and XDG data directories. If Flatpaks appear on demand but disappear in resident mode, compare `systemctl --user show-environment | grep -E '^(WAYLAND_DISPLAY|XDG_CURRENT_DESKTOP|XDG_DATA_DIRS)='` with the login session. Log out and back in after changing Flatpak integration. No custom D-Bus activation service is installed.

The dispatcher keeps the warm path tiny: it authenticates to the session bus, sends the `org.freedesktop.Application.Activate` call directly without loading GIO or GTK, and exits when the resident accepts it. If no resident is listening, it `exec`s the sibling `lilt-ui` one-shot with GTK's Cairo renderer unless `GSK_RENDERER` is already set; resident mode stays on GTK's default renderer so each presentation paints quickly.

To return to on-demand use, run `systemctl --user disable --now lilt.service`. To remove Lilt, stop any resident first and then run the following.

```sh
./uninstall.sh
systemctl --user daemon-reload
```

Remove the custom shortcut in GNOME Settings and restore the window menu binding if desired. The uninstaller retains your config and any modified unit. It checks both installed executables against the digests in the generated desktop file.

## Architecture

- [Dispatcher](src/bin/lilt.rs) is the tiny `lilt` command. It speaks the session-bus authentication and `org.freedesktop.Application.Activate` protocol directly, links only the C runtime, and falls back to `exec`ing `lilt-ui` when no resident owns the application name.
- [Catalog](src/catalog.rs) uses GIO’s visibility rules, localized names, XDG overrides and desktop IDs. APT and exported Flatpak apps use the same path. GIO handles launching through a GDK launch context without a shell command assembled by Lilt.
- [Search](src/search.rs) normalizes each name during indexing. Exact, word, prefix, acronym, substring, bounded spelling corrections and compact subsequences compete for a fixed set of up to eight slots. Equal scores follow normalized name and desktop ID.
- [UI](src/ui.rs) uses a single pure GTK4 window with the system Adwaita theme, without a libadwaita dependency. A GIO change monitor schedules fresh snapshots on the shared I/O pool. The main loop owns all widgets. Only visible rows need icons. The enabled blur-my-shell extension is left untouched.
- [Build choices, native alternatives, limitations and Debian packaging](docs/engineering.md) describe the trade-offs. [Measurement commands and definitions](docs/benchmarks.md) cover startup, search, memory, idle CPU, disk use and build costs.

The runtime contains no remote search, telemetry, database, shell extension or persistent service by default. Applications that you choose to launch have their own behavior.
