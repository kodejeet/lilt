# Engineering notes

## Why GTK4

| Approach | Benefits | Costs for this project |
| --- | --- | --- |
| GTK4 and GIO (no libadwaita) | Native text input and IMEs, scaling, accessibility, Adwaita theme, icons, launch contexts and application activation | Generated Rust bindings are expensive to compile. GTK setup, fonts and the graphics driver can dominate startup and memory. |
| Thin dispatcher, resident GTK4 UI | Warm activation avoids loading GTK, GIO and their dependencies; one-shot still starts the UI | Two binaries; the optional resident keeps a hidden process and its renderer resources in memory |
| Direct Wayland with shared-memory buffers and Cairo or pixman | Explicit control over allocations and redraws | Requires xdg-shell, keyboard layouts, input method protocols, text shaping, fractional scale, icon lookup, theme integration and accessibility work. Placement remains compositor-controlled. |
| Layer-shell popup | A compositor supporting the protocol can anchor a launcher to the screen | [GTK4 Layer Shell's compatibility list](https://github.com/wmww/gtk4-layer-shell#supported-desktops) excludes GNOME on Wayland. |
| Separate fuzzy matcher such as [Nucleo](https://github.com/helix-editor/nucleo) | A reusable matcher for large candidate sets | The small app index already needs explicit word scores and bounded transposition handling. A second engine would need another ranking and normalization policy. |

[Fuzzel](https://manpages.ubuntu.com/manpages/noble/man1/fuzzel.1.html) informed the bounded result list and conservative fuzzy matching. [Rofi's desktop-entry mode](https://davatorium.github.io/rofi/current/rofi.1/) demonstrates the usefulness of searching installed applications as a separate action. Lilt has a single purpose.

The project uses safe Rust with `unsafe_code = "forbid"` in its own targets. The UI uses the [GTK4 bindings](https://docs.rs/gtk4/latest/gtk4/) directly; its built-in Adwaita theme supplies the widget styling, so no libadwaita dependency is needed. The direct GIO and GioUnix dependencies share the same binding family. The UI feature can be excluded from headless work, and the `lilt` dispatcher is independent of the library and links only the C runtime. There is no custom executor or permanent index thread.

## Window management

[GDK's allowed backends](https://docs.gtk.org/gdk4/func.set_allowed_backends.html) are restricted to Wayland before creating the application. An X11-only session should fail to open a display. This does not constrain the backends used by launched apps.

A compact GTK4 toplevel uses GTK's default window frame and has no custom header bar or desktop-wide overlay. The application calls [present](https://docs.gtk.org/gtk4/method.Window.present.html) and focuses the entry. GTK4 [removed global window positioning](https://docs.gtk.org/gtk4/migrating-3to4.html). A Wayland popup positioned relative to a parent would require a real parent surface. Mutter chooses placement, workspace and final focus. The [XDG activation protocol](https://wayland.app/protocols/xdg-activation-v1) also lets the compositor decline an activation token. A shortcut invocation or D-Bus reactivation may lack a usable token. No forced focus loop, XWayland fallback, Shell extension or compositor setting is used.

The normal command is the tiny `lilt` dispatcher. It authenticates directly to the session bus (`unix:path=` addresses), performs the `org.freedesktop.DBus.Hello` handshake and calls `org.freedesktop.Application.Activate` on `/local/lilt/Launcher` with an empty `a{sv}` body. It does not link GIO or GTK. A resident owns `local.lilt.Launcher` via [service mode](https://docs.gtk.org/gio/flags.ApplicationFlags.html), suppresses initial activation and keeps its attached window alive while hidden. If the bus is unavailable or no owner is listening, the dispatcher `exec`s its sibling `lilt-ui` as a one-shot process; an error reply from a live owner is reported instead of starting a competing UI. One-shot launches set `GSK_RENDERER=cairo` unless the user already set that variable, which starts faster and uses less memory while the process exits on dismissal. Resident mode stays on GTK's default renderer because its cached GPU paint keeps repeated presentations faster. Probe runs use a process-group-specific application ID and never launch applications. The first resident presentation can still incur renderer and icon setup costs; subsequent activations reuse them.

## Application lifecycle

1. Subscribe to [AppInfoMonitor](https://docs.gtk.org/gio/type_func.AppInfoMonitor.get.html) on the UI context. Start one [shared-pool task](https://docs.rs/gio/latest/gio/fn.spawn_blocking.html) to enumerate, filter, normalize and order a complete snapshot. Typing may begin before results arrive. Enter needs a selected result.
2. [GIO enumeration](https://docs.gtk.org/gio/type_func.AppInfo.get_all.html) handles hidden overrides. `should_show()` further excludes menu-hidden or desktop-inappropriate entries. Exclude Lilt itself. [XDG precedence](https://specifications.freedesktop.org/desktop-entry/1.4/file-naming.html) is by desktop ID. Entries with the same ID collapse. Distinct IDs with the same name remain selectable because they may be separate installations.
3. APT applications normally publish to `/usr/share/applications`. Standard XDG roots also include per-user applications and `/usr/local/share`. [Flatpak exports](https://docs.flatpak.org/en/latest/conventions.html) must be visible through the session's `XDG_DATA_DIRS`. This machine included `~/.local/share/flatpak/exports/share` and `/var/lib/flatpak/exports/share`. Lilt does not scan private sandbox contents or rewrite environment variables.
4. A change invalidates old hits immediately. GIO enumeration re-arms notifications. If another notification arrives during a scan, discard the pending snapshot and scan again. No entry or icon references a previous generation. Reuse row widgets and avoid rebinding unchanged hits. Keep serialized GIcon descriptions in the index, resolving only themed icons and local files for visible entries. GTK handles scale, cache and theme changes.
5. Reopen the selected desktop ID, confirm visibility and display name, and use [asynchronous GIO activation](https://docs.gtk.org/gio/method.AppInfo.launch_uris_async.html) with no URIs. This delegates Exec expansion, D-Bus activation and terminal handling to the desktop. Hide on dispatch. Keep the event loop alive for the callback. An error reopens the UI with a retry message. GIO acceptance cannot guarantee that the target will present a window.

Desktop entries are trusted to the same extent as the GNOME application menu. The query never becomes a command. Avoid adding untrusted writable directories to XDG data paths. The launcher makes no network requests. Session services, file mounts and the programs launched are outside this guarantee.

## Ranking and limits

Names are stored as case-folded Unicode scalar sequences. Non-ASCII input uses GLib compatibility composition before and after case folding. Space and common separators establish word starts. Symbols such as `+` and `#` survive. This is locale-independent, preserves accents and operates on scalars, so a multi-scalar grapheme can count as several edits. The input is limited to 96 characters. A fold expanding beyond 96 normalized scalars yields no result.

The engine tries whole-name equality, whole words, name prefix, consecutive word initials, word prefix, substring, spelling corrections and ordered subsequences, in that order. A 64-bit membership mask rejects impossible matches. Collisions only add candidate work. Short substrings need two characters. Subsequence matches start on a word boundary, require three characters and span at most twice the input length.

The banded Damerau–Levenshtein calculation allows one edit for 4–7 characters and two for 8–32. Outside this range edit matching is disabled. It checks individual words and the whole name, rejects impossible lengths and abandons a row exceeding the budget. Four stack rows include the two-edit crossing case `CA → ABC`. Test cases cover all eight requested queries.

Sorting happens during indexing. Each query keeps at most eight scores using ordered insertion. The ASCII search loop allocates no heap buffers. GTK can still copy the entry text and GLib creates temporary buffers for Unicode normalization. Result order is deterministic by criterion, cost, position, length, normalized name and desktop ID.

## Build profiles and trade-offs

[Cargo configuration](https://doc.rust-lang.org/cargo/reference/config.html) schedules one job at a time by default. This limits overlap between large dependencies on a 16 GB laptop. A single compiler process can still allocate substantial memory and use internal threads. Development builds are incremental, use 16 codegen units and omit debug symbols. Set `CARGO_PROFILE_DEV_DEBUG=line-tables-only` for backtraces. Separate backend directories avoid cache churn but cost disk space.

The standard build uses stable Rust and its default LLVM backend. The release profile uses optimization level 3, ThinLTO, a single codegen unit, no incremental cache and symbol stripping. LTO can increase peak memory and link time. Benchmark before changing it, including a comparison with `CARGO_PROFILE_RELEASE_LTO=off`. No target-native CPU flags are assumed.

The release profile builds both `lilt` and `lilt-ui`; the dispatcher is a small libc-linked executable and the UI carries the GTK4/GIO dependencies. On the development host, Cranelift was added to the existing nightly toolchain and mold plus its libraries were extracted under `target/tools/mold`, leaving the default Rust toolchain and system linker untouched. None of this is required for the default build. On another machine, install only what is missing:

```sh
rustup toolchain install nightly --profile minimal
rustup component add rustc-codegen-cranelift-preview --toolchain nightly
sudo apt install mold
```

`scripts/dev.sh` falls back to `target/tools/mold/usr` when `MOLD=1` and `mold` is not on `PATH`. The Cranelift/mold comparison was slower than stable and saved about 10 MiB of peak process memory, so stable remains the default. See the [measurement protocol](benchmarks.md) for the recorded clean-build results and their source files.

Use any of these from the repository root after the initial dependency resolution.

```sh
./scripts/dev.sh stable --no-default-features --lib
./scripts/dev.sh cranelift
MOLD=1 ./scripts/dev.sh stable
MOLD=1 ./scripts/dev.sh cranelift
./scripts/release.sh
```

[Cranelift preview](https://github.com/rust-lang/rust/blob/main/compiler/rustc_codegen_cranelift/Readme.md) requires a matching nightly component. The script uses Cargo's [unstable codegen backend selection](https://doc.rust-lang.org/cargo/reference/unstable.html#codegen-backend) only for that development invocation. Nightly component availability and codegen support vary. Faster code generation may help iteration while slower generated code and GTK type checking may erase the benefit. Peak memory can rise or fall. Use stable when the component is unavailable or fails.

The opt-in [mold linker](https://github.com/rui314/mold#how-to-use) file selects GCC 12.1 or newer, `-fuse-ld=mold` and [single-threaded linking](https://github.com/rui314/mold/blob/main/docs/mold.md). The optional config uses `--no-threads`. Existing `RUSTFLAGS` or Cargo overrides can supersede these settings. No rustup override or user Cargo configuration is needed.

## First-run checklist

Automated checks completed in this working tree: the locked headless and full tests, probe feature check, Clippy, rustfmt check, `desktop-file-validate`, X11 rejection with no resident running (`GDK_BACKEND=x11 ./target/release/lilt` and `./target/release/lilt-ui` exit with a display failure), and `./scripts/test-wayland.sh` in the live Wayland session. The fixture tests cover all eight sample queries, Unicode, edit limits, top-k prefix preservation and repeated GIO change notifications. The Wayland test covers focus, selection wrap, empty results, Enter/dismissal, reset on reactivation and a harmless GIO launch.

The installed path was exercised in the live GNOME Wayland session: `./install.sh --with-service` installed both binaries, the desktop entry and the unit; the unit was enabled and started; `custom8` was appended to GNOME's custom shortcuts as **Lilt** / `/home/kode/.local/bin/lilt` / `<Alt>space` without altering the existing shortcuts. Synthetic keyboard input through `/dev/uinput` verified actual Alt+Space activation in resident and cold modes, typing/filtering, Up/Down selection, Enter through a disposable desktop fixture, Escape dismissal, focus-loss dismissal through the overview, clearing the query on reactivation and the cold fallback inheriting `GSK_RENDERER=cairo`. AT-SPI confirmed the visible rows and state. `blur-my-shell@aunetx` stayed enabled, active and unchanged. Launching through the installed desktop entry also presented the resident, and a disposable-HOME install/uninstall cycle verified both digests, tamper refusal, config retention and cleanup. Still open for a manual session:

- Compare visible APT, user and Flatpak entries with GNOME. Check icons, a long localized name, accents, an IME and launching a real application rather than the disposable fixture.
- Check light appearance as well as dark, scaling and keyboard focus on multiple monitors.
- Edit a desktop entry while the resident is running, including a file disappearing just before activation. Check shortcut conflict handling and cross-login service startup.

## Branches and future packaging

Keep `main` on the minimal implementation. Use `experiment/native-rendering` for a separately measured renderer, `experiment/search-optimization` for matcher comparisons, `experiment/resident-mode` for further warm-start work and `experiment/gnome-integration` for any separately justified Shell integration. No empty branches, proprietary assets or extension code are needed for this revision.

For a future Debian or Ubuntu package, choose a software license and package identity first. Check the [Debian Rust packaging policy](https://wiki.debian.org/Teams/RustPackaging/Policy) and verify availability of the required binding versions in the target suite. Prepare `debian/control`, `changelog`, `copyright`, `rules` and source format metadata. Use debhelper and dh-cargo with packaged crates, offline build dependencies, system build flags and architecture `any`. Derive runtime shared library requirements through `dh_shlibdeps`. Let distribution tooling manage stripping and debug packages.

Stage both `lilt` and `lilt-ui` in `/usr/bin` (the dispatcher expects its sibling in the same directory) and install the source desktop file in `/usr/share/applications`. Its `Exec=lilt` is suitable for that PATH. Ship the example config in `/usr/share/doc/lilt/examples`. Omit the user unit or adjust its ExecStart to `/usr/bin/lilt-ui --resident` and ensure packaging helpers leave it disabled. Do not run the per-user installer in maintainer scripts or change shortcuts. Build in a clean target-suite chroot, run Lintian, then exercise installation, upgrade and purge in a disposable GNOME session.
