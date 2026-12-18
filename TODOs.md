# Lilt Beta TODOs

Goal: ship a reliable beta with predictable tiny-memory behavior. Keep changes that affect resident allocations or background work isolated so memory and benchmark measurements stay comparable.

## Beta bar

- [ ] Reliable daily launcher behavior
- [ ] Safe install, upgrade and uninstall
- [ ] Graceful handling of malformed desktop files, fonts and icons
- [ ] Predictable resident memory and idle CPU
- [ ] Documented limitations

## 1. Test suite and CI

- [ ] Add a GitHub Actions workflow for:
  - [ ] `cargo fmt --all -- --check`
  - [ ] Locked Clippy with and without `probe` (`-D warnings`)
  - [ ] Locked tests with default features, `--no-default-features` and `probe`
  - [ ] Release build
  - [ ] `desktop-file-validate packaging/local.lilt.Launcher.desktop`
  - [ ] Enforcing `Cargo.lock` / `--locked`
- [ ] Add renderer regression tests:
  - [ ] Assert non-blank text pixels for app names, placeholder, query and Escape state
  - [ ] Snapshot 6/7/8-row layouts, selected row, empty results and launch-error state
  - [ ] Cover rejection of fonts with no visible glyph outlines (the Cantarell-VF blank-glyph issue)
- [ ] Add `dbus-run-session` integration tests for dispatcher/service activation, fallback exec, second resident and D-Bus failures
- [ ] Add parser fuzz/property tests for malformed `.desktop` files, invalid UTF-8, huge lines, weird IDs and malformed fonts/icons

## 2. Input and UX compatibility

- [ ] Decide pointer support for beta; implement click-result and click-outside dismiss if in scope
- [ ] Test keyboard layouts: US, dead keys, compose, AltGr, non-Latin layouts, accents, numpad Enter/Esc and key repeat
- [ ] Verify modifier state resets correctly after focus loss
- [ ] Add font fallback for app names outside Cantarell coverage (accented, Cyrillic, Greek and CJK names)
- [ ] Optional polish: Ctrl+V paste, Ctrl+U clear, Page Up/Down and Ctrl+Backspace
- [ ] Document accessibility and IME limitations

## 3. Desktop-entry and launch compatibility

- [ ] Test real installed entries covering `Terminal=true`, `DBusActivatable=true`, `Actions`, localized `Name[...]`, Flatpak and Snap entries, symlinks, unreadable files and invalid desktop files
- [ ] Verify `gio launch` behavior for terminal applications; add a fallback if needed
- [ ] Test rapid double-Enter, missing `gio` and launch-failure recovery
- [ ] Test catalog refresh on installs/removals, including same-second edits and Flatpak changes

## 4. Wayland and window behavior matrix

- [ ] Test fractional scales at 100%, 125%, 150% and 200%
- [ ] Test mixed-DPI multi-monitor setups, monitor hotplug and scale changes while the resident is running
- [ ] Test overview, workspace switch, Alt+Tab, lock screen, fullscreen windows, rapid repeated Alt+Space and immediate reopen after launch
- [ ] Verify each case ends hidden with `memfd=0`, query reset and normal focus on next presentation

## 5. Resident and service resilience

- [ ] Test second `--resident`, service restart, logout/login, D-Bus name conflict and missing session bus
- [ ] Verify missing `rsvg-convert` falls back to neutral icons and missing `gio` shows a clear error
- [ ] Harden the SVG worker: cap concurrent conversions and add a timeout/kill for hung `rsvg-convert`
- [ ] Harden handling of huge or corrupt font and icon files
- [ ] Soak test 500–1,000 open/filter/launch/dismiss cycles while tracking RSS, PSS, file descriptor count and `memfd` count for leaks

## 6. Packaging and release readiness

- [ ] Choose and add a `LICENSE` and third-party notices
- [ ] Add `--version`, a changelog, release notes, known limitations and a version/tag scheme such as `v0.1.0-beta.1`
- [ ] Test clean install -> upgrade -> uninstall, including modified config/unit refusal behavior
- [ ] Publish checksummed source/binary release artifacts, or a `.deb` if broader testing is wanted
- [ ] Document supported GNOME/Wayland versions, optional dependencies and beta limitations

## Useful beta polish

- [ ] Light theme / system accent support
- [ ] Blinking caret and subtle hover/selection polish
- [ ] More keyboard shortcuts and clearer error/empty-state copy
- [ ] Screenshot/GIF demo and troubleshooting section

## Explicitly out of scope for beta

- Full AT-SPI screen-reader tree
- Complete IME/text-input-v3 and HarfBuzz shaping
- Plugins, search providers, history, custom themes, GUI settings and X11 support
- GNOME Shell integration or layer-shell positioning

## Suggested order

1. CI + renderer snapshots + D-Bus tests
2. Pointer decision + input/layout/font fallback
3. Desktop-entry and launch compatibility audit
4. Wayland matrix + soak tests
5. Packaging, license and versioning
6. Tag beta
