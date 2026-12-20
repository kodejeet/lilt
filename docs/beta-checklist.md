# Lilt Beta TODOs

Goal: ship a reliable beta with predictable tiny-memory behavior. Keep changes that affect resident allocations or background work isolated so memory and benchmark measurements stay comparable.

Status is reconciled with [the authoritative TODO list](../todos.md); unchecked items are not implemented.

## Beta bar

- [ ] Reliable daily launcher behavior (live GNOME Wayland checks and automated tests pass; the remaining manual session matrix is listed in [engineering.md](engineering.md#first-run-checklist))
- [x] Safe install, upgrade and uninstall (`tests/install.rs`; real systemd logout/login remains a manual check)
- [x] Graceful handling of malformed desktop files, fonts and icons (bounded reads/decoding and rejection tests)
- [x] Predictable resident memory and idle CPU (previously measured hidden idle 0 CPU ticks and ~3.2–3.5 MiB PSS with bounded caches; a long lifecycle soak is still open)
- [x] Documented limitations (README, engineering notes and troubleshooting)

## 1. Test suite and CI

- [ ] Add a GitHub Actions workflow for:
  - [ ] `cargo fmt --all -- --check`
  - [ ] Locked Clippy with and without `probe` (`-D warnings`)
  - [ ] Locked tests with default features, `--no-default-features` and `probe`
  - [ ] Release build
  - [ ] `desktop-file-validate packaging/local.lilt.Launcher.desktop`
  - [ ] Enforcing `Cargo.lock` / `--locked`
- [x] Add renderer regression tests:
  - [x] Assert non-blank text pixels for app names, placeholder, query and Escape state
  - [x] Snapshot 6/7/8-row layouts, selected row, empty results and launch-error state (`tests/fixtures/render/`)
  - [x] Cover rejection of fonts with no visible glyph outlines (the Cantarell-VF blank-glyph issue)
- [ ] Add `dbus-run-session` integration tests for dispatcher/service activation, fallback exec, second resident and D-Bus failures (fake-bus service tests and live `scripts/test-wayland.sh` cover parts; a dedicated `dbus-run-session` suite is not present)
- [ ] Add parser fuzz/property tests for malformed `.desktop` files, invalid UTF-8, huge lines, weird IDs and malformed fonts/icons (bounded/malformed fixture tests exist; fuzzing/property coverage is not present)

## 2. Input and UX compatibility

- [x] Decide pointer support for beta: out of scope for keyboard-only beta; click-result/click-outside are not implemented and the limitation is documented
- [x] Test keyboard layouts: US, dead keys, compose, AltGr, non-Latin layouts (French, German, Russian), accents, numpad Enter, Escape and key repeat
- [x] Verify modifier state resets correctly after focus loss (direct `KeyboardHandler::leave` regression)
- [ ] Add font fallback for app names outside Cantarell coverage (accented, Cyrillic, Greek and CJK names); a single loaded `LILT_FONT` can be chosen manually
- [x] Optional polish: Ctrl+V paste, Ctrl+U clear and Ctrl+Backspace/Ctrl+W word deletion (`Ctrl+Delete` clears a selection); Page Up/Down remains intentionally out of scope
- [x] Document accessibility and IME limitations
- [x] Screenshot/GIF demo (`docs/screenshot.png`, `docs/demo.gif`) and troubleshooting section

## 3. Desktop-entry and launch compatibility

- [x] Test real desktop-entry fixtures covering `Terminal=true`, `DBusActivatable=true`, `Actions`, localized `Name[...]`, Flatpak and Snap entries, symlinks, unreadable files and invalid desktop files (`tests/entries.rs`)
- [x] Verify `gio launch` behavior for terminal applications; no launcher fallback added because GIO delegates to `xdg-terminal-exec`/the terminal helper and reports a clear error when none is available (`tests/launch.rs`)
- [x] Activate valid `DBusActivatable=true` entries over the session bus with `gdbus` (blocking until acknowledged), falling back to `gio launch` for `Exec` entries, invalid D-Bus IDs, missing `gdbus` or connection failures (`tests/launch.rs`, `src/catalog.rs`)
- [x] Test rapid double-Enter, missing `gio` and launch-failure recovery
- [x] Test catalog refresh on installs/removals, including same-second edits and Flatpak changes (`tests/entries.rs`)

## 4. Wayland and window behavior matrix

- [x] Test fractional scales at 100%, 125%, 150% and 200% (`scripts/test-scales.sh`, private headless Mutter)
- [ ] Test mixed-DPI multi-monitor setups, monitor hotplug and scale changes while the resident is running
- [ ] Test overview, workspace switch, Alt+Tab, lock screen, fullscreen windows, rapid repeated Alt+Space and immediate reopen after launch
- [ ] Verify each case ends hidden with `memfd=0`, query reset and normal focus on next presentation (the live Wayland script covers warm fresh surfaces, `memfd=0` and reset for two presentable cycles)

## 5. Resident and service resilience

- [x] Service lifecycle: fake-bus tests cover restart, missing session bus, rejected auth, Hello/RequestName failures, occupied name and D-Bus method handling; second resident and bus-name conflict are covered live; real logout/login is a documented manual check
- [x] Verify missing `rsvg-convert` falls back to neutral icons and missing `gio` shows a clear error
- [x] Bound external inputs: huge/corrupt font, icon, theme, SVG, desktop-entry, helper-diagnostic and clipboard reads are limited and tested
- [ ] Cap concurrent `rsvg-convert` conversions (per-conversion timeout/kill and size bounds are implemented and tested)
- [ ] Soak test 500–1,000 open/filter/launch/dismiss cycles while tracking RSS, PSS, file descriptor count and `memfd` count for leaks (only the optional offscreen `render_soak` exists)

## 6. Packaging and release readiness

- [ ] Choose and add a `LICENSE` and third-party notices
- [ ] Add `--version`, a changelog, release notes, known limitations and a version/tag scheme such as `v0.1.0-beta.1`
- [x] Test clean install → upgrade → uninstall, including modified config preservation and modified unit refusal/retention (`tests/install.rs`)
- [ ] Publish checksummed source/binary release artifacts, or a `.deb` if broader testing is wanted
- [x] Document supported GNOME/Wayland versions, optional dependencies and beta limitations (README compatibility table, Linux distribution packages, limitations and troubleshooting)

## Useful beta polish

- [ ] Light theme / system accent support
- [x] Blinking caret and selection highlight (hover omitted because pointer support is out of scope)
- [x] More keyboard shortcuts and clear error/empty-state copy (extra editing shortcuts and tested empty/error states)

## Explicitly out of scope for beta

- Full AT-SPI screen-reader tree
- Complete IME/text-input-v3 and HarfBuzz shaping
- Plugins, search providers, history, custom themes, GUI settings and X11 support
- GNOME Shell integration or layer-shell positioning
- Page Up/Down
- Alt+1–Alt+0 result shortcuts (planned feature in `todos.md`)
- SQLite persistent launch/frecency ranking (planned beta feature in `todos.md`)

## Suggested order

1. CI + persistent fuzz/property tests + `dbus-run-session` integration tests
2. Font fallback, pointer decision follow-up, remaining Wayland matrix
3. SVG worker concurrency cap, lifecycle soak
4. Packaging, license and versioning
5. Tag beta
