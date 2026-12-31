# Lilt 0.1.0 beta checklist

Goal: ship a reliable beta with predictable tiny-memory behavior. Keep changes that affect resident allocations or background work isolated so memory and benchmark measurements stay comparable.

See [contributing](../CONTRIBUTING.md) for scope, [desktop reports](compatibility-matrix.md#desktop-reports-and-automated-checks) for tester coverage and [development](development.md) for commands. Unchecked items still need work.

## Beta bar

- [x] Complete daily launcher session matrix coverage (earlier live GNOME Wayland checks and automated suites pass, including `scripts/test-matrix.sh` in a private headless GNOME Shell 50 session for mixed-DPI/multi-monitor placement, monitor hotplug, runtime scale changes, overview, workspace switching, Alt+Tab, fullscreen windows, lock screen, rapid Alt+Space and immediate reopen after launch; real logout/login remains a manual check)
- [x] Standalone install, update, rollback and offline removal with or without `--purge` (`tests/install.rs`). Real systemd logout/login remains a manual check.
- [x] Graceful handling of malformed desktop files, fonts and icons (bounded reads/decoding, rejection tests and deterministic parser property tests)
- [x] Check memory growth over 1,000 cycles on both backends. See [measured deltas and limits](benchmarks.md) for the warm-up and sampling rules.
- [x] Verify native X11 under eleven WM configurations and bare Xvfb.
- [ ] Confirm the candidate in a real logout/login cycle with a user-configured shortcut and optional resident service.
- [x] Documented limitations (README, engineering notes and troubleshooting)
- [x] Alt+1 through Alt+8 launch visible slots. Alt+0 launches the last result. Top-row and keypad digits work. Repeats and absent slots are ignored.
- [x] Persistent SQLite launch history and bounded frequency/recency (frecency) ranking; exact matches still rank ahead, empty queries list top-frecency apps, history is loaded only on presentation and written only after a successful launch
- [x] Automatic bounded font fallback for missing glyphs (up to six read-only system fonts, primary glyphs/metrics preserved)

## 1. Test suite and CI

- [x] GitHub Actions workflow (`.github/workflows/ci.yml`):
  - [x] `cargo fmt --all -- --check`
  - [x] Locked Clippy for default, Wayland-only, no-default and `probe` features (`-D warnings`)
  - [x] Locked tests for the same four feature configurations
  - [x] Configure `cargo deny --locked check` and [CI benchmarks](benchmarks.md#ci-benchmarks)
  - [ ] Confirm the dependency and benchmark jobs on the beta candidate and review the [font parser maintenance notice](../SECURITY.md#font-parser-maintenance)
  - [x] Release build
  - [x] `desktop-file-validate packaging/local.lilt.Launcher.desktop`
  - [x] Enforcing `Cargo.lock` / `--locked`
  - [x] Clean-container Linux compatibility matrix (Debian 13, Fedora 45, Arch Linux and openSUSE Tumbleweed): locked tests as an unprivileged user, optimized release build and desktop-entry validation
- [x] Renderer regression tests:
  - [x] Assert non-blank text pixels for app names, placeholder, query and Escape state
  - [x] Snapshot 6/7/8-row layouts, selected row, empty results, launch-error and light-palette states (`tests/fixtures/render/`)
  - [x] Cover rejection of fonts with no visible glyph outlines (the Cantarell-VF blank-glyph issue)
  - [x] Verify the light palette keeps identical geometry and the dark palette/fixtures remain unchanged
- [x] Pointer unit/live handler tests: logical row hit-testing across integer/fractional scales, hover/click/cancel/non-left/axis actions, panel-surface filtering, capability release/recycle, pending-launch duplicate suppression and synthetic click launch
- [x] Ctrl+S light/dark palette toggle tests (key repeat ignored, query unchanged, live redraw, saved choice restored on a fresh launch)
- [x] Parser fuzz/property tests for malformed `.desktop` files, invalid UTF-8, huge lines, weird IDs, malformed/mutated fonts and malformed PNG/theme data (`src/catalog.rs`, `src/ui/draw.rs`, `src/ui/icons.rs`)
- [x] PNG icons decode and downscale row-by-row; parity tests compare streaming output byte-for-byte with full decode plus resize across RGB/RGBA/grayscale/alpha/palette/16-bit, equal-size, downscale and upscale cases, with interlaced/APNG fallback and truncated/oversized rejection
- [x] Dedicated `dbus-run-session` integration suite (`scripts/test-dbus.sh`) for dispatcher/service activation, fallback exec, missing/malformed/rejected-auth buses, second resident, missing-bus and rejected-auth resident failures, Ping/GetMachineId/Introspect, unknown methods and non-absent activation errors

## 2. Input and UX compatibility

- [x] Alt+digit result shortcuts implemented and covered by keyboard and Wayland tests
- [x] Pointer support for beta: `wl_pointer` hover highlighting, left-click result launch, click-outside dismissal through compositor focus loss, ignored non-left/scroll events, duplicate-launch suppression and clean seat capability cleanup; covered by unit and live Wayland handler tests and documented limits
- [x] Test keyboard layouts: US, dead keys, compose, AltGr, non-Latin layouts (French, German, Russian), accents, numpad Enter, Escape and key repeat
- [x] Verify modifier state resets correctly after focus loss (direct `KeyboardHandler::leave` regression)
- [x] Font fallback for app names outside Cantarell coverage (accented, Cyrillic, Greek and CJK names), using bounded read-only system fallback fonts; deterministic fixture and host CJK checks in `src/ui/draw.rs`
- [x] Optional polish: Ctrl+V paste, Ctrl+U clear and Ctrl+Backspace/Ctrl+W word deletion (`Ctrl+Delete` clears a selection); Page Up/Down remains intentionally out of scope
- [x] Document accessibility and IME limitations
- [x] Animated GIF demo (`docs/demo.gif`) and troubleshooting section

## 3. Desktop-entry and launch compatibility

- [x] Test real desktop-entry fixtures covering `Terminal=true`, `DBusActivatable=true`, `Actions`, localized `Name[...]`, Flatpak and Snap entries, symlinks, unreadable files and invalid desktop files (`tests/entries.rs`)
- [x] Test GIO terminal handling and the separate direct `Exec` fallback when `gio` is absent.
- [x] Activate valid `DBusActivatable=true` entries over the session bus with `gdbus` (blocking until acknowledged), falling back to `gio launch` for `Exec` entries, invalid D-Bus IDs, missing `gdbus` or connection failures (`tests/launch.rs`, `src/catalog.rs`)
- [x] Test rapid double-Enter, missing `gio` and launch-failure recovery
- [x] Test catalog refresh on installs/removals, including same-second edits and Flatpak changes (`tests/entries.rs`)

## 4. Wayland and window behavior matrix

- [x] Automatic Layer Shell selection and forced xdg-shell on headless Sway, nested KWin and nested Niri. See [verification notes](engineering.md#layer-shell-verification).
- [ ] Check dismissal and repeat activation in a full Hyprland login session. Nested Hyprland passed presentation, shell fallback and a keyboard launch.

- [x] Test fractional scales at 100%, 125%, 150% and 200% (`scripts/test-scales.sh`, private headless Mutter)
- [x] Two warm fresh-surface cycles, hidden `memfd=0`, query reset and Alt+digit launch/history checks (`scripts/test-wayland-headless.sh` and `src/ui.rs` tests)
- [x] Mixed-DPI multi-monitor setup, monitor hotplug and runtime scale changes (`scripts/test-matrix.sh`: both monitor layouts at 2x/1x and 1x/2x, live 125/150/200% scaling, monitor removal/re-addition)
- [x] Overview, workspace switch, Alt+Tab, lock screen, fullscreen windows, rapid repeated Alt+Space and immediate reopen after launch (`scripts/test-matrix.sh`)
- [x] Verify each matrix case ends hidden with `memfd=0`, query reset and normal focus on next presentation (`scripts/test-matrix.sh`: 23 tracked presentations, 24 hidden checks, immediate reopen visible in ~99 ms, `editor` filtered to 89 px and history persisted)

## 5. Resident and service resilience

- [x] Service lifecycle: fake-bus tests cover restart, missing session bus, rejected auth, Hello/RequestName failures, occupied name and D-Bus method handling; second resident and bus-name conflict are covered live; real logout/login is a documented manual check
- [x] Verify the built-in SVG path when `rsvg-convert` is unavailable and direct launches when `gio` is unavailable.
- [x] Bound external inputs: huge/corrupt font, icon, theme, SVG, desktop-entry, helper-diagnostic, launch-history and clipboard reads are limited and tested
- [x] Cap concurrent `rsvg-convert` conversions at two active workers plus a 32-task wait queue (per-conversion timeout/kill and size bounds are implemented and tested; queue overflow falls back to neutral icons)
- [x] Soak test 500–1,000 open/filter/launch/dismiss cycles while tracking RSS, PSS, file descriptor count and `memfd` count (`scripts/soak.sh`; 500-cycle run passed with bounded hidden memory, 9 fds, 0 `memfd` and persisted history)

## 6. Packaging and release readiness

- [x] Choose and add a [LICENSE](../LICENSE) (MIT) and [third-party notices](../THIRD_PARTY_NOTICES.md) covering locked Rust dependencies and bundled SQLite
- [x] Add `--version` and [CHANGELOG.md](../CHANGELOG.md) with known limitations (no git tag or GitHub Release created)
- [x] Test fresh-install failure, upgrade, rollback, uninstall and protection of changed config, startup files and binaries.
- [x] Reject missing or inconsistent matrix evidence. Verify both GNU and musl installer inputs with `readelf`.
- [x] Verify standalone downloads separately from native package artifacts. The public installer tracks the latest verified release.
- [x] Document supported GNOME/Wayland versions, optional dependencies and beta limitations (README compatibility table, Linux distribution packages, limitations and troubleshooting)

## Useful beta polish

- [x] Blinking caret, selection highlight and pointer hover
- [x] More keyboard shortcuts and clear error/empty-state copy (Alt+digit shortcuts plus editing shortcuts and tested empty/error states)
- [x] Light palette toggled with `Ctrl+S` (default dark, warm-cream light palette sampled from the reference screenshot; same layout/geometry)
- [ ] System accent / GTK theme integration (deferred to post-stable beta)

## Revisit after beta

- Native Windows and macOS builds
- Broader configuration and additional themes once behavior is stable
- System accent / GTK theme integration (the fixed dark and light palettes are implemented)

## Explicitly out of scope for beta

- Full AT-SPI screen-reader tree
- Complete IME/text-input-v3 and HarfBuzz shaping
- Plugins, search providers, query history, custom themes and GUI settings
- A required desktop extension. Optional [GNOME integration](../integrations/gnome/README.md) stays separate.
- Page Up/Down

Push the candidate to `release/v0.1.0`. After all checks pass, fast-forward `main` to the same commit with subject `Release Lilt v0.1.0 beta`. The [release workflow](../.github/workflows/release.yml) verifies the candidate and draft asset hashes before publishing the prerelease and updating Pages.
