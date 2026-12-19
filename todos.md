# Future features and beta work

## Current planned features

- [ ] Support `Alt+1` through `Alt+0` to launch the corresponding visible search result: `Alt+1` launches the first result and `Alt+0` launches the last application currently shown.
- [ ] **Beta** — Persist successful launches in SQLite and combine launch frequency and recency for frecency ranking. Keep exact matches first and search latency low.

## Platform compatibility

- [ ] Test and document compatibility for popular Linux distribution families (Debian/Ubuntu, Fedora/RHEL, Arch, openSUSE) on Wayland. Linux only.

## Partially implemented beta items

- [ ] **Renderer regression tests:** add non-blank text assertions for placeholder, query and Escape states; golden snapshots; empty-results and launch-error rendering coverage; and an explicit blank-glyph font rejection regression test.
- [ ] **Keyboard layout coverage:** test US, dead keys, compose, AltGr, non-Latin layouts, accents, numpad Enter/Escape and key repeat.
- [ ] **Focus-loss modifier reset:** add explicit Wayland regression coverage that modifier state clears after focus loss.
- [ ] **Editing polish:** add `Ctrl+V` paste and `Ctrl+Backspace` word deletion (`Ctrl+U` and `Ctrl+W` already exist).
- [ ] **Real desktop-entry coverage:** test installed entries covering `Terminal=true`, `DBusActivatable=true`, `Actions`, localized `Name[...]`, Flatpak and Snap entries, symlinks, unreadable files and invalid desktop files.
- [ ] **Terminal launch:** verify `gio launch` behavior for terminal applications and add a fallback if needed.
- [ ] **Launch edge cases:** add coverage for rapid double-Enter and missing `gio` (launch-failure recovery and repeat suppression already exist).
- [ ] **Catalog refresh:** extend refresh tests to Flatpak export changes (edits, same-second changes, additions and removals are already covered).
- [ ] **Live fractional scaling:** test 100%, 125%, 150% and 200% scales in a live session (offscreen rendering and 125% live testing already exist).
- [ ] **Service lifecycle:** test service restart, logout/login, missing session bus and D-Bus failures (second resident and bus-name conflict are covered).
- [ ] **Missing-helper tests:** explicitly test neutral icon fallback without `rsvg-convert` and clear errors without `gio` (behavior exists; tests do not).
- [ ] **Large and corrupt inputs:** add size limits and bounded reads/decoding for huge font, icon and converted-SVG files; corrupt parse/decode errors are only partially handled.
- [ ] **Install lifecycle:** test clean install → upgrade → uninstall, including modified config/unit behavior; modified config is currently preserved rather than refused.
- [ ] **Documentation:** complete beta limitations, accessibility/IME limitations and troubleshooting documentation; basic compatibility and optional-dependency notes already exist.
- [ ] **Polish and demo:** add blinking caret, hover/selection polish, a GIF demo and a troubleshooting section (screenshot and selection highlight already exist).

## Not implemented beta items

- [ ] **CI:** add a GitHub Actions workflow for `cargo fmt --all -- --check`; locked Clippy with and without `probe` (`-D warnings`); locked tests with default features, `--no-default-features` and `probe`; release build; `desktop-file-validate packaging/local.lilt.Launcher.desktop`; and `Cargo.lock`/`--locked` enforcement.
- [ ] **D-Bus integration tests:** add `dbus-run-session` tests for dispatcher/service activation, fallback exec, second resident, D-Bus failures and missing session bus.
- [ ] **Parser fuzzing:** add parser fuzz/property tests for malformed `.desktop` files, invalid UTF-8, huge lines, weird IDs and malformed fonts/icons.
- [ ] **Pointer support:** decide pointer support for beta; implement click-result and click-outside dismissal if in scope, otherwise document the keyboard-only limitation.
- [ ] **Font fallback:** add fallback for app names outside Cantarell coverage, including accented, Cyrillic, Greek and CJK names.
- [ ] **SVG worker hardening:** cap concurrent `rsvg-convert` conversions and add a timeout/kill for hung conversions.
- [ ] **Lifecycle soak:** run 500–1,000 open/filter/launch/dismiss cycles while tracking RSS, PSS, file descriptor count and `memfd` count for leaks.
- [ ] **Full Wayland matrix:** test mixed-DPI multi-monitor setups, monitor hotplug, runtime scale changes, overview, workspace switch, Alt+Tab, lock screen, fullscreen windows, rapid `Alt+Space` and immediate reopen after launch; verify each case ends hidden with `memfd=0`, query reset and normal focus on next presentation.
- [ ] **License and notices:** choose and add a `LICENSE` and third-party notices.
- [ ] **Versioning and release notes:** add `--version`, a changelog, release notes, known limitations and a version/tag scheme such as `v0.1.0-beta.1`; tag beta after completion.
- [ ] **Release artifacts:** publish checksummed source/binary release artifacts and/or a `.deb`.
- [ ] **Theme support:** add light theme and system accent support (the Midnight palette is currently fixed).
