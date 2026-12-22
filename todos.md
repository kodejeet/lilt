# Future features and beta work

Status reconciled with the code, tests and docs on December 22, 2026. Unchecked items are not implemented.

## Completed planned features

- [x] Support `Alt+1` through `Alt+0` to launch the corresponding visible search result: `Alt+1` launches the first result and `Alt+0` launches the last application currently shown. Top-row and keypad digits work, repeats and out-of-range slots are ignored, and the query/selection are left intact. Probe builds validate the target slot and dismiss without launching or writing history.
- [x] **Beta** — Persist successful launches in SQLite and combine launch frequency and recency for frecency ranking. Keep exact matches first and search latency low. History is stored with bundled SQLite at `$LILT_HISTORY` or `${XDG_STATE_HOME:-$HOME/.local/state}/lilt/history.sqlite3`, capped at 512 records/1,000,000 launches, read only when a panel opens and written only after `catalog::launch` succeeds; exact ranks remain primary and frecency is the deterministic tie-breaker/empty-query order.

## Platform compatibility

- [x] **Linux distribution compatibility:** test and document compatibility for Debian/Ubuntu, Fedora/RHEL, Arch and openSUSE on Wayland. Linux only. Ubuntu 26.04 was live-tested on GNOME Wayland; Debian 13, Fedora 45, Arch and openSUSE Tumbleweed release builds and headless test suites passed in clean containers, with package names, live-session caveats and the Debian 13 rustc/MSRV note documented. The release-build and headless-test checks now run automatically in the GitHub Actions clean-container matrix.

## Implemented beta items

- [x] **Renderer regression tests:** non-blank text assertions for placeholder, query, Escape label and app names; golden snapshots for 6/7/8 rows, selection, empty-results and launch-error states; caret visibility; and explicit blank-glyph/corrupt/oversized font rejection tests.
- [x] **Font fallback:** automatic bounded fallback for app names outside the primary font's coverage, including accented, Cyrillic, Greek and CJK names, using up to six read-only system fallback fonts from common DejaVu/Noto/Droid/Noto CJK/WenQuanYi/FreeSans paths (≤ 32 MiB each), preserving primary metrics/glyphs and keeping no fallback required on minimal systems. Deterministic Latin-only fixture coverage plus a host CJK check and malformed/mutated font property tests are in `src/ui/draw.rs`.
- [x] **SVG worker concurrency cap:** global cap of two active `rsvg-convert` conversions with a bounded 32-task waiting queue across caches; excess pending icons fail immediately to the neutral fallback. Per-conversion 5 s timeout/kill, 128 KiB worker stack, input/output bounds and malformed input tests remain in `src/ui/icons.rs`.
- [x] **Lifecycle soak:** `scripts/soak.sh` runs 500–1,000 (default 600) open/filter/launch/dismiss cycles in a private headless Mutter session and checks RSS, PSS, file descriptors, `memfd` mappings and persisted history. A 500-cycle run ended at RSS 8,112 KiB (baseline 8,048), PSS 3,456 KiB (baseline 3,450), 9 fds (max 9) and 0 `memfd` mappings.
- [x] **Parser fuzzing/properties:** deterministic property tests cover random and mutated desktop-entry text, invalid UTF-8, huge lines, max-size files and weird IDs in `src/catalog.rs`; malformed/mutated font bytes in `src/ui/draw.rs`; and malformed PNG headers/theme data in `src/ui/icons.rs`.
- [x] **CI:** `.github/workflows/ci.yml` runs `cargo fmt --all -- --check`, locked Clippy with default, `--no-default-features` and `probe` (`-D warnings`), locked tests with default, `--no-default-features` and `probe`, release build, `desktop-file-validate packaging/local.lilt.Launcher.desktop` and `Cargo.lock` enforcement. It also runs a clean-container Linux compatibility matrix for Debian 13, Fedora 45, Arch Linux and openSUSE Tumbleweed that tests as an unprivileged user, builds the optimized release binaries and validates the desktop entry.
- [x] **Keyboard layout coverage:** tests cover US, dead keys (`us_intl`), compose, AltGr (Mod5), French/German/Russian layouts and accents, numpad Enter, Escape and key repeat.
- [x] **Focus-loss modifier reset:** explicit Wayland regression coverage invokes `KeyboardHandler::leave` with synthetic modifiers and verifies dismissal plus full modifier reset; Escape dismissal also clears modifiers.
- [x] **Editing polish:** `Ctrl+V` Wayland clipboard paste (bounded UTF-8 text) and `Ctrl+Backspace`/`Ctrl+W` previous-word deletion are implemented with `Ctrl+U`, `Ctrl+A` and selection handling; `Ctrl+Delete` also clears a selection. Page Up/Down remains out of scope.
- [x] **Real desktop-entry coverage:** private-fixture matrix covers `Terminal=true`, `DBusActivatable=true`, `Actions`, localized `Name[...]`, Flatpak and Snap exports, symlink chains, unreadable files, unrepresentable IDs and malformed/oversized/invalid desktop files.
- [x] **Terminal launch:** verified `gio launch` delegates `Terminal=true` to the session terminal helper (`xdg-terminal-exec` in tests) and reports a clear failure when no terminal helper exists; no launcher fallback was needed, and the behavior/error is documented.
- [x] **Launch edge cases:** rapid double-Enter suppresses duplicate launch workers; missing `gio`, failing helpers and stale entries report clear recoverable errors and launch recovery is covered. Valid `DBusActivatable=true` entries use a blocking `gdbus` activation so calls are delivered, with `gio launch` fallback for `Exec`, invalid IDs, missing `gdbus` or connection failures (`tests/launch.rs`, `src/catalog.rs` tests).
- [x] **Catalog refresh:** Flatpak export edit (including restored mtime), addition and removal are covered alongside existing catalog refresh tests.
- [x] **Live fractional scaling:** private headless Mutter test verifies 100%, 125%, 150% and 200% scales (expected 460/575/690/920 px buffers and frame callbacks).
- [x] **Service lifecycle:** fake-bus tests cover restart, missing session bus, rejected authentication, `Hello`/`RequestName` failures, occupied name, oversized messages and supported/unknown D-Bus methods; second resident and bus-name conflict are covered live. A real GNOME logout/login is documented as a manual session check.
- [x] **Missing-helper tests:** explicit neutral icon fallback without `rsvg-convert` and clear `Could not start gio launch` error without `gio` are tested.
- [x] **Large and corrupt inputs:** bounded reads/validation/decoding for desktop entries (512 KiB), primary fonts (8 MiB) and fallback fonts (up to 6 × 32 MiB read-only), glyph cache/geometry, icon themes (64 KiB), PNG/SVG inputs/outputs and dimensions (PNG decoded and downscaled row-by-row to avoid full-size temporaries), SVG timeout/kill and worker/queue caps, GIO diagnostics (4 KiB), launch history (512 records/capped counters) and clipboard (64 KiB) are implemented and tested.
- [x] **Install lifecycle:** clean install → upgrade → uninstall with private XDG dirs and fake `systemctl` verifies binary/desktop digests, modified config preservation and refusal/retention of a modified unit.
- [x] **Documentation:** beta limitations, pointer/accessibility/IME/text-shaping/fallback limits, runtime/build packages for Debian/Ubuntu, Fedora/RHEL, Arch and openSUSE, testing commands and troubleshooting are documented.
- [x] **Polish and demo:** blinking caret, selection highlight, animated `docs/demo.gif` and troubleshooting section are present; hover is intentionally omitted with keyboard-only/no-pointer beta scope documented.

## Deferred to post-stable beta

These items are intentionally deferred and were not implemented or released in this beta-completion change:

- [ ] **D-Bus integration tests:** add a dedicated `dbus-run-session` integration suite for dispatcher/service activation, fallback exec, second resident, D-Bus failures and missing session bus (fake-bus unit tests and the live Wayland script cover parts, but not this suite).
- [ ] **Pointer support:** excluded from keyboard-only beta and documented as a limitation; click-result, hover and click-outside dismissal are not implemented.
- [ ] **Full Wayland matrix:** test mixed-DPI multi-monitor setups, monitor hotplug, runtime scale changes and overview/workspace switch, Alt+Tab, lock screen, fullscreen windows, rapid `Alt+Space` and immediate reopen after launch; verify each case ends hidden with `memfd=0`, query reset and normal focus on next presentation (scale changes 100–200%, two warm fresh-surface cycles and the lifecycle soak are covered).
- [ ] **License and notices:** choose and add a `LICENSE` and third-party notices.
- [ ] **Versioning and release notes:** add `--version`, a changelog, release notes, known limitations and a version/tag scheme such as `v0.1.0-beta.1`; no tag or release was created in this change.
- [ ] **Release artifacts:** publish checksummed source/binary release artifacts and/or a `.deb`; nothing was published in this change.
- [ ] **Theme support:** add light theme and system accent support (the Midnight palette is currently fixed).
