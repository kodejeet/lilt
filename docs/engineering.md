# Engineering notes

## Why this architecture

| Approach | Benefits | Costs for this project |
| --- | --- | --- |
| GTK4 and GIO (previous revision) | Mature widgets, input methods, accessibility, theme and icon integration, launch contexts | A resident hidden GTK process retained about 35 MiB PSS / 118 MiB RSS after presentation, and cold startup loaded GTK/GIO/GSK and graphics drivers. |
| Thin dispatcher, resident GTK4 UI (previous revision) | Warm activations skipped the dispatcher's UI startup | The UI process still kept GTK, GIO, font and renderer resources resident; warm p50 was about 20 ms, but the memory and RSS cost stayed high. |
| Pure-Rust Wayland client with software rendering (`tiny-skia`/`ttf-parser`, current) | No GTK/GIO/GLib/Cairo/Pango/GSK mapped in either binary; direct control of shared-memory buffers and allocations; lazy glyph outlines avoid preloading outline geometry for every glyph; one source language across dispatcher, catalog, search, D-Bus service and UI | Must handle Wayland lifecycle, keyboard events, fractional scaling, text shaping-free glyph drawing, icon lookup and desktop-entry parsing directly. No screen-reader accessibility or IME text-input integration yet. |
| Direct Wayland with Cairo or pixman | Existing 2D APIs | Adds a large shared-library dependency and does not remove the toolkit/RSS concerns as effectively. |
| Layer-shell popup | A compositor supporting the protocol can anchor a launcher to the screen | GNOME on Wayland does not expose `wlr-layer-shell`; placement remains compositor-controlled. |
| Separate fuzzy matcher such as [Nucleo](https://github.com/helix-editor/nucleo) | Reusable matcher for large candidate sets | The small application index already has explicit word scores and bounded transposition handling; a second engine would add dependencies and a ranking policy. |

[Fuzzel](https://manpages.ubuntu.com/manpages/noble/man1/fuzzel.1.html) informed the bounded result list and conservative fuzzy matching. [Rofi's desktop-entry mode](https://davatorium.github.io/rofi/current/rofi.1/) demonstrates the usefulness of searching installed applications as a separate action. Lilt has a single purpose.

The project uses safe Rust with `unsafe_code = "forbid"` in its own targets. The runtime links only the C runtime, `libm`, `libgcc_s` and `libxkbcommon` (the last through `smithay-client-toolkit`'s xkbcommon keyboard feature). No GTK, GDK, GSK, GIO, GLib, Cairo, Pango or graphics-driver libraries are linked or mapped. `gio` and `rsvg-convert` are optional external helpers invoked only for launching or SVG icon conversion. The `ui` feature can be excluded for headless catalog/search work; there is no custom executor thread, monitor daemon or permanent index task.

## Runtime structure

The process is split into two binaries:

- `lilt` is the dispatcher. It authenticates to the user session bus over a Unix socket, sends `org.freedesktop.DBus.Hello`, then calls `org.freedesktop.Application.Activate` on the resident with an empty `a{sv}` body. It does not load the UI or GIO. If the bus is unavailable or no owner is listening, it `exec`s the sibling `lilt-ui` with the same arguments. A live owner that returns an error is reported instead of starting a competing instance.
- `lilt-ui` is the one-shot UI. With `--resident` it also starts a small thread that owns `local.lilt.Launcher` on the session bus and implements the `org.freedesktop.Application` and `org.freedesktop.DBus.Peer`/`Introspectable` methods needed by the dispatcher. Incoming activation requests are forwarded as `Command::Present` through a calloop channel into the Wayland event loop. The thread uses ordinary blocking sockets and never enters a GLib/GIO main loop.

Probe builds (`--features probe`) use a process-group-specific application ID, never launch applications and hide after the first frame callback so measurements and `scripts/test-wayland.sh` can run without touching real windows or applications.

## Window management

Wayland gives the compositor final authority over placement, workspace, scale and focus. Lilt creates no parent surface and does not try to emulate global positioning or force focus loops.

Repeated activations while Lilt is opening or visible keep the current surface, search text and selection. A resident ignores the extra request. In one-shot mode, several shortcut invocations may arrive before the first window is mapped. The first process reserves an abstract Linux socket name scoped to the application and Wayland display before connecting to the compositor. Later invocations exit successfully without mapping another window. The resident uses the same reservation while visible. The socket carries no messages and leaves no file. Closing the panel releases it, so reopening needs no timer.

While the panel has focus, typing filters and `↑`/`↓` or `Ctrl+K`/`Ctrl+J` move through results. In the query, `Ctrl+A` selects all (typing replaces it, while `Backspace` and `Delete` clear it), `Ctrl+U` discards the line, and `Ctrl+W` kills the previous word using readline semantics. Dismissing resets the query and selection.

Opening Lilt from the hidden state creates a fresh `xdg_toplevel` with a new `wl_surface`, `xdg_surface` and `xdg_toplevel`, fixed logical width and result-dependent height. It flushes the initial xdg-shell request before checking the catalog. The compositor can prepare its configure event while Lilt reads metadata. Drawing starts only after configuration. The next presentation creates another fresh toplevel, so Mutter treats it as a new window and gives it normal new-window focus even after a warm resident reactivation. Hiding destroys the toplevel, xdg surface, wl_surface, fractional-scale/viewport objects and the shared-memory pool. The resident keeps no mapped surface and no retained shm buffer while hidden.

This replaces the earlier GTK window reuse approach. Reusing an unmapped configured Wayland surface from a hidden resident proved unreliable: Mutter's `xdg_activation` validation requires a valid seat/serial activation token, and without a token a remapped old window is treated as demanding attention rather than activating. The one-shot path has the same fresh-toplevel lifecycle. The trade-off is a compositor configure round trip on every presentation (visible in warm latency measurements), which is part of the reason warm p50 is higher than the previous GTK resident while hidden memory is roughly an order of magnitude lower.

The normal command is the tiny `lilt` dispatcher; it never loads the Wayland UI itself. The resident starts hidden and creates no catalog scan or Wayland surface until the first presentation. On dismissal it destroys the surface and returns to the event loop; on Escape or focus loss it resets the query for the next presentation. Applications are launched only after Enter on a selected result.

## Application discovery and lifecycle

The catalog is a pure-standard-library scan of XDG application directories:

1. `XDG_DATA_HOME/applications` (default `~/.local/share/applications`) is searched before `XDG_DATA_DIRS` (default `/usr/local/share:/usr/share`); each directory contributes `applications/`. Earlier roots own a desktop ID, including a `Hidden=true` tombstone that suppresses later system entries. Lilt's own desktop entry is excluded.
2. Entries are parsed only for `[Desktop Entry]` fields. `Type=Application`, `Hidden`, `NoDisplay`, `OnlyShowIn`/`NotShowIn` against `XDG_CURRENT_DESKTOP`, `TryExec` against `PATH`, and localized `Name[locale]` keys are handled. Lilt requires a nonempty `Exec` or `DBusActivatable=true`. Discovery never runs the entry. Flatpak exports already present in `XDG_DATA_DIRS` are included the same way.
3. A resident `Catalog` keeps the discovered snapshot along with directory mtimes and per-entry path, change time (including nanoseconds), inode and length. On each presentation it compares directory mtimes first; if unchanged, it checks only the known entries' metadata. No directory listing, sorting or file parsing is repeated when nothing changed. A change reparses the catalog from the same ordered set of paths. Checking inode and change time also catches same-size edits with a restored modification time. This avoids a permanent monitor task and its CPU wakeups.
4. On Enter, the selected desktop ID is resolved again under the same roots, parsed, checked for visibility and compared by display name. Only then does Lilt spawn `gio launch <desktop-file>` with standard streams redirected, on demand. GIO handles `Exec` expansion, terminal handling and D-Bus activation for the application. The query never becomes a command. A short-lived worker waits for the helper and reports its exit status through calloop. Success dismisses the panel. Failure leaves the panel available with an error. Dismissal removes the listener so a late completion cannot dismiss a newer presentation.

Desktop entries are trusted to the same extent as the GNOME application menu. Avoid adding untrusted writable directories to XDG data paths. The launcher makes no network requests. Session services, mounts and the programs launched are outside this guarantee.

## Search and ranking

Names and input are normalized with pure-Rust Unicode compatibility normalization and case folding (`unicode-normalization`), instead of GLib. Non-ASCII input composes and folds consistently; spaces and common separators establish word starts, while symbols such as `+` and `#` survive. The query is limited to 96 characters. A query whose normalized form exceeds 96 scalars returns no hits.

Results are kept in an ordered top-k array of at most eight slots. Scoring tries whole-name equality, whole-word equality, name prefix, word initials, word prefix, substring, bounded spelling corrections and ordered subsequences. A 64-bit scalar membership mask rejects impossible queries early. Short substrings need at least two characters; subsequence matches must start at a word boundary, use at least three characters and span at most twice the query length.

Each name has an extra eight-byte filter for word starts, adjacent pairs and two-letter initials. A collision only adds work. The scorer computes an upper bound on useful edit costs from the last visible result and handles single edits by comparing suffixes. The banded Damerau-Levenshtein matcher allows one edit for 4–7 characters and two edits for 8–32 characters. It checks individual words and the whole name, rejects impossible length differences, abandons a row beyond the edit budget and includes the two-edit crossing case `CA -> ABC` via four stack rows. Tests cover the requested queries and Unicode cases. The ASCII search loop allocates no heap buffers. Results are deterministic by criterion, cost, position, length, normalized name and desktop ID.

## Rendering and icons

- The panel is drawn directly into a shared-memory buffer with `tiny-skia` (`Abgr8888` direct path when the compositor advertises it; otherwise an in-place `Argb8888` channel swap). Pixel work is done on CPU with no GPU/EGL/Vulkan driver loaded. Flat panel rows and corner coverage are filled directly; borders, text and icons use `tiny-skia` primitives. The layout uses the compact dark purple Midnight palette (`#28212c` body, `#251e29` header, lavender field border and search icon, pink selection chevron and return arrow, Cantarell/DejaVu fallback fonts) rather than a live GTK theme.
- Fractional scale is taken from `wp_fractional_scale_v1` when available through `wp_viewporter`, falling back to integer buffer scale otherwise. The logical width stays 460 px; height follows visible rows or message area. The probe uses monitor scale 1.25 on this host.
- A single font is loaded on first draw from `LILT_FONT` or known system paths (`Cantarell-VF.otf`, `AdwaitaSans-Regular.ttf`, `NotoSans-Regular.ttf`, `DejaVuSans.ttf`). Candidate fonts are validated by rasterizing sample glyphs, so a font without usable visible outlines is skipped instead of silently drawing no text. `ttf-parser` reads outlines lazily; `tiny-skia` rasterizes each newly seen glyph into a coverage bitmap cached up to 512 entries, with basic ellipsis fitting. There is no HarfBuzz shaping or IME text-input protocol integration.
- Icons resolve themed names across existing roots/size/context directories, expanding `index.theme` `Inherits=` chains from a seed list (`Yaru-purple-dark`, `Yaru-dark`, `Yaru`, `Adwaita`, `hicolor`, `gnome`, `Humanity`, `HighContrast`) and preferring 64 px (`32x32@2x` or `64x64`) bitmaps where available. PNG bitmaps are decoded once and downscaled by premultiplied area averaging (or bilinearly upscaled when needed) before caching; SVG/SVGZ files are converted on demand with `rsvg-convert` on a short-lived 128 KiB-stack worker thread so the first frame never blocks on a subprocess. Missing or pending icons draw a neutral rounded-square fallback. The icon cache is bounded to 96 entries and 2 MiB, with pending conversions reserving their target pixel budget so arbitrary queries cannot grow it without bound. Theme settings are not read through GSettings to avoid spawning a daemon/process; the seed list covers the host's configured `Yaru-purple-dark` theme and its parents.

While hidden, the resident retains the sorted application index (after first presentation), the font and the bounded icon/glyph caches. It does not retain a Wayland buffer, pool or mapped surface. During a presentation, a redraw can reuse a buffer only after the compositor releases it and both stride and height match. Hiding drops the pool and buffer. On the development host the hidden installed service measured 0 CPU ticks over 15 s and about 6.3 MiB RSS / 3.5 MiB PSS after a presentation; before first presentation it is about 4.9 MiB RSS / 2.2 MiB PSS because the catalog has not been parsed. Shared library pages are counted by RSS but apportioned in PSS.

## Build profiles and trade-offs

[Cargo configuration](.cargo/config.toml) schedules one job at a time by default to limit peak memory on a small laptop. A single compiler process can still allocate substantial memory and use internal threads. The default development profile is incremental, uses 16 codegen units and omits debug symbols. Set `CARGO_PROFILE_DEV_DEBUG=line-tables-only` for backtraces.

The stable release profile uses size optimization (`s` for Lilt and `z` for most dependencies), optimization level 3 for tiny-skia and ttf-parser, full LTO, one codegen unit, symbol stripping and no incremental compilation. Production panics abort the process without unwinding. Tests retain unwinding. The x86-64 GNU/Linux build asks the linker to pack relative relocations. Use a linker supporting `-z pack-relative-relocs` and a compatible loader (glibc 2.36 or later). The Ubuntu target supports both. This trade-off saves relocation bytes but limits portability to older systems. No target-native CPU extensions are required. Both programs retain separate copies of Rust runtime code. The UI includes the Wayland client, tiny-skia, ttf-parser and Unicode normalization statically.

The optional [Cranelift](https://github.com/rust-lang/rust/blob/main/compiler/rustc_codegen_cranelift/Readme.md) and [mold](https://github.com/rui314/mold#how-to-use) configurations are for experimental comparison only. Cranelift requires a nightly toolchain with `rustc-codegen-cranelift-preview`; `MOLD=1` uses an installed `mold` or `target/tools/mold/usr`. Neither is required or enabled by default. Earlier GTK-era comparisons remain in `measurements/` for history; the two branches have different dependency graphs.

## First-run checklist

Automated checks completed in this working tree:

- Locked tests with default features, `--no-default-features` and `--features probe`; `cargo fmt --all -- --check`; locked Clippy with `-D warnings` for default and probe builds; `desktop-file-validate packaging/local.lilt.Launcher.desktop`.
- `scripts/test-wayland.sh` in the live GNOME 50.1 Wayland session: resident ready, two fresh-surface warm presentations with frame callbacks, no shared-memory buffer retained while hidden, and a one-shot presentation.
- `scripts/bench.sh activation` with `SAMPLES=30 IDLE_SECONDS=15`: probe cold and warm samples, hidden process CPU ticks and RSS/PSS (`measurements/rust-activation.txt`). `scripts/bench.sh search` and `scripts/bench.sh build release` recorded in `measurements/rust-*.txt`.
- Installed through `./install.sh --with-service` and enabled `lilt.service`: binary SHA-256 values match the release build and desktop-entry digests; `ldd`/`/proc/PID/maps` show only `libxkbcommon`, `libgcc_s`, `libm`, `libc` and loader; no GTK/GIO/GLib/Cairo/Pango/GSK/libGL mappings; hidden idle 0 CPU ticks over 15 s.
- Live synthetic keyboard checks through GNOME's `custom8` **Alt+Space** shortcut: first and repeated warm opens receive keyboard focus; filtering, Enter launch with a disposable desktop fixture, Down and Up selection/wrap, Escape dismissal, focus-loss dismissal through the overview, query reset after dismissal and one-shot fallback launch (then process exit) all worked. The disposable fixture entries were removed afterward, and the catalog refresh test covers additions, edits and removals.
- `blur-my-shell@aunetx` reported enabled, active and version 80 after installation.

Still open for a manual session:

- Compare visible APT, user and Flatpak entries with GNOME; check icon choices, long localized names, accents, a real application launch, an IME and pointer-free keyboard-only use with non-ASCII layouts.
- Check a light desktop theme (Lilt intentionally uses its dark Midnight palette), fractional scale changes, multiple monitors and focus behavior from other windows or lock-screen shortcuts.
- Edit, add and remove desktop entries while a resident is running, including a file disappearing just before activation; check shortcut conflict handling and cross-login service startup.
- Accessibility tooling is not integrated (no AT-SPI tree); this is a documented limitation of the lightweight client.

## Packaging notes

A future Debian or Ubuntu package should depend on `libxkbcommon0` and `libc6`, recommend `librsvg2-bin` for SVG icons and `libglib2.0-bin` for `/usr/bin/gio`, and only build-depend on the C toolchain, `pkg-config` and `libxkbcommon-dev` (plus the Rust toolchain packaging chain). Stage both `lilt` and `lilt-ui` in `/usr/bin` (the dispatcher expects its sibling in the same directory), install the source desktop file in `/usr/share/applications` (its `Exec=lilt` works on that PATH), and ship the example config in `/usr/share/doc/lilt/examples`. Omit the user unit or adjust its `ExecStart` to `/usr/bin/lilt-ui --resident` and leave it disabled. Do not run the per-user installer in maintainer scripts or change GNOME shortcuts. Build in a clean target-suite chroot, run Lintian, then exercise install, upgrade and purge in a disposable GNOME session.
