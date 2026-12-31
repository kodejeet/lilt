# Lilt beta verification

> Historical snapshot. See [current architecture](../ARCHITECTURE.md), [desktop reports](compatibility-matrix.md) and [benchmark methods](benchmarks.md#ci-benchmarks) for the current build.

## Audit follow-up · December 27, 2026

The six development branches form a single stack from `main` at `f4773bd` to the audited Phase 6 commit `0bc840a`. Corrections live on `feat/compatibility-matrix`. Sections 1–3 below record the history through that audit. Earlier desktop observations, package hashes and logs belong to those builds. Use the current runners in section 7 for new evidence.

### What changed and how to verify it

| Area | Change | Evidence |
| --- | --- | --- |
| ELF compatibility | Require GNU `readelf`, an appropriate ELF64 machine, dynamic loader and libc. Reject malformed or unsupported versions, `DT_RELR` and `GLIBC_ABI_DT_RELR`. GNU builds disable packed relocations. | `scripts/test-portable.sh` covers missing and malformed inspection output, wrong architecture, version limits and packed relocations. See [measured disk cost](benchmarks.md). |
| Failed installs | Stage all files, including missing settings, on their destination filesystems before replacement. Restore prior contents and remove fresh files on error. | `tests/install.rs` exercises unwritable config and injected rename failures during fresh installs and upgrades. |
| Rollback and removal | Check package ownership, binary digests, desktop contents and affected startup entries before writing. Refuse altered or older snapshots without a matching path and digest manifest. Quote paths with spaces in systemd units. Refuse executable paths containing apostrophes when installing a unit. | Installer tests include edits, invalid snapshots, different prefixes, modified startup entries and spaced paths. A generated unit passed `systemd-analyze verify`. |
| Matrix evidence | Check the schema, expected targets, unique IDs, status, runner identity, inner proof and final command exit. Count log errors in both local and overall failures. | `scripts/test-verify-matrix.sh` uses disposable fixtures. It covers empty or absent inputs, incomplete statuses, invalid records, wrong targets, marker-only output and nonzero final exits. |
| Runtime assertions | Require a rendered and dismissible X11 fallback, a failed-launch diagnostic, one settled panel after 20 activations and controlled exit on both X server shutdown and loss. | `scripts/qa-functional.sh` passed all 13 cases. X11 manager tests now require a live process and a claimed root window before and after each run. |
| Stability | Check exact X11 launch records and bound RSS, PSS, private dirty pages, high-water mark and descriptors. Only the expected disappearing-window property race is ignored. Tighten Wayland end limits. | Both 1,000-cycle tests passed. [Benchmarks](benchmarks.md) list bounds, sampling and measured deltas. |
| Packaging | Generate Arch recipes with a SHA-256 of the committed source archive, track `flake.lock`, exercise actual package installs in disposable containers. | See package checks below. A distribution row for the portable binaries alone says nothing about a native package. |

### Runtime and build evidence

- Formatting, locked metadata, unchanged `Cargo.lock`, Clippy with warnings denied and locked tests passed for default, Wayland-only UI, no defaults and probe. Desktop validation, release builds, portable checks, bare Xvfb, headless Sway, five fractional scales and private D-Bus checks passed.
- The original bare Mutter audit passed resident, duplicate and one-shot steps but failed keyboard setup four times with `no keyboard on the first mapped frame`. That compositor had no keyboard seat. `scripts/test-wayland-headless.sh` creates virtual input in a private bus and Mutter session. The original first-frame assertions and the opt-in clipboard test passed there. This does not reproduce a logged-in session.
- Ten Wayland compositors passed role selection, forced xdg fallback and resident presentation. Seven launched the Terminal fixture with `wtype`. Mutter, KWin and Weston lacked virtual keyboard support for this test. All eleven X11 configurations passed. Dwm captures Alt+digits, so those two shortcuts are excluded there.
- Both ARM64 binaries ran `--help` under QEMU. The ARM64 build requires glibc up to 2.39. The glibc 2.34 baseline applies to the portable x86-64 pair. No native ARM64 desktop was used.

### Repeated checks and package scope

The first isolated GNOME attempts intermittently timed out before the dispatcher started. Waiting for keyboard readiness alone did not resolve the issue. The test session now clears GNOME’s competing Alt+Space window-menu binding in its temporary settings, following the README setup. Eight consecutive runs passed, alternating between the native binaries and the unpacked portable tarball. Each recorded 23 presentations, 24 hidden-state checks and activation-token delivery.

The strict local run passed all 36 targets. The 15 distribution containers exercised the portable or musl pair through install, upgrade, rollback and removal. The other 21 targets covered Wayland and X11. A slow regional mirror caused the initial openSUSE timeout. The final Leap runner uses the signed base repository over direct HTTPS. Optional and derived distributions remain separate.

The portable tarball, Debian package, Fedora RPM and Arch package passed installation and removal. Native package tests also check both help commands, launcher metadata and refusal to overwrite a package-owned executable. The local Fedora RPM uses digest verification because the test package is unsigned. The pinned default Nix build passed its check and install phases, file checks and both help commands in a Nix container. The Nix derivation skips tests with mutable filesystem or system-tool assumptions. Its result does not cover a full NixOS login.

The first Arch build exposed missing system fonts during `makepkg` tests. The recipe now declares Fontconfig, DejaVu and GLib as test dependencies. The subsequent unprivileged build and its tests passed. Use the generated `PKGBUILD`, `.SRCINFO` and matching archive together.

### Installed files observed on December 27

The following files were read for comparison only. They are separate from the newly built binaries.

| File | Bytes | SHA-256 |
| --- | ---: | --- |
| `~/.local/bin/lilt` | 56,512 | `42e148c0578551d56b1ac694f8a03f4ac4ec8d86d7c31d03302086d4f53506c2` |
| `~/.local/bin/lilt-ui` | 2,320,368 | `4095a486ea79184d52932e8f48c8e7102ee2e54bac7ba51ca7f8457024653de0` |

The active installation, live clipboard, service and desktop were left alone. The pre-existing untracked `docs/size-and-runtime-qa.md` was preserved.

## 1. Branch Stack & Exact Commit Graph

The six branches form one linear history. The graph below ends at the pre-audit tip. The [verified follow-up](https://github.com/kodejeet/lilt/actions/runs/52150148008) ends at `096fb4b`, which includes all six phases.

```text
main (f4773bd)
 └─ feat/portable-linux
     ├─ 867b218  Add a glibc 2.34 build and improve desktop discovery and Wayland activation (21 files, +992/-361)
     ├─ 63e4722  Verify Wayland token delivery and restore focus for clipboard testing (3 files, +28/-1)
     └─ 2465208  Document Linux runtime discovery and Phase 1 portability verification (2 files, +22/-2)
         └─ feat/wayland-layer-shell
             └─ 694e25d  Use Layer Shell overlays on supporting Wayland compositors with xdg-shell fallback (8 files, +364/-109)
                 └─ feat/native-x11
                     └─ 1d9e581  Add pure-Rust native X11 backend sharing renderer and app logic (15 files, +4066/-636)
                         └─ feat/linux-packaging
                             ├─ 1200313  Add reproducible Linux packaging and hardened installer with rollback
                             └─ 6f31248  Fix Nix package build and record Nix, Arch, and X11 WM verification (3 files, +13/-5)
                                 └─ feat/extended-compat
                                     └─ 52fb6e2  Extend Linux compatibility for musl, ARM64, non-systemd, and immutable roots (19 files, +717/-93)
                                         └─ feat/compatibility-matrix
                                             ├─ 1d5655c  Add automated distro/Wayland/X11 compatibility matrices and multi-verifier (9 files, +1118/-61)
                                             └─ 0bc840a  Add 1,000-cycle X11 soak, functional QA, benchmarks and handoff
```

The graph records the base of the follow-up. Run `git log --oneline 0bc840a..HEAD` to inspect the follow-up commits.

## 2. Core Engineering Principles Audit

| Principle | Status | Concrete Evidence |
| --- | --- | --- |
| One shared codebase | **PASS** | Wayland (`src/ui.rs`, `src/ui/shell.rs`) and X11 (`src/ui/x11.rs`) both drive `src/ui/app.rs`, `draw.rs`, `icons.rs`, `service.rs`, `catalog.rs`, `search.rs`, `frecency.rs`, `history.rs`. Zero distro-specific launcher implementations. |
| Runtime capability detection | **PASS** | `LILT_BACKEND=auto\|wayland\|x11` detects reachable Wayland then falls back to X11; `LILT_WAYLAND_SHELL=auto\|layer\|xdg` checks `zwlr_layer_shell_v1` in registry; X11 checks `_NET_WM_CM_S<n>` + 32-bit ARGB visual vs `SHAPE` mask; catalog checks `gio` vs shell-free `Exec=` fallback. |
| No GTK/Qt/Electron/browser/heavy deps | **PASS** | `scripts/verify-matrix.sh` checks `Cargo.lock` has zero `gtk`, `qt`, `webkit`, `electron`, `tao`, `winit`, `cairo`, `pango`, `gio`, `glib`. Native/portable `lilt-ui` links only `libxkbcommon.so.0`, `libm.so.6`, `libc.so.6`. Zero `libX11`, `libxcb`, `libxkbcommon-x11`, or `libsqlite3.so`. |
| `unsafe_code = "deny"` invariant | **PASS** | `scripts/verify-matrix.sh` confirms exactly one `unsafe` block across `src/`: `MmapOptions::new().len(length).map(file)` in `src/ui/draw.rs:369`. `src/ui/x11.rs` uses pure-Rust `x11rb` (`default-features = false`, no `allow-unsafe-code`). |
| Zero idle CPU, bounded memory, no polling | **PASS** | 15 s Wayland idle: `0 ticks (0.0000%)`. 30 s post-1,000-cycle X11 idle: `0 ticks (0.0000%)`. Wayland 1,000-cycle soak: 0 B growth cycles 300–1,000. X11 1,000-cycle soak: 0 B growth cycles 250–1,000. Clean-FD resident: `10 FDs` (Wayland), `10 FDs` (X11). |
| Preserve existing features & shortcuts | **PASS** | Verified live/headless: `Alt+1`–`Alt+8` + `Alt+0` (`Alt+9` ignored with `results=8`), `Ctrl+J`/`K`, `Ctrl+A`, `Backspace`/`Ctrl+Backspace`/`Ctrl+W`/`Ctrl+U`, `Ctrl+V` (Unicode/64 KiB cap), `Ctrl+S` (dark/light luminance `42.0 → 231.9 → 42.0`), pointer hover/click/cancel, SQLite frecency ranking. |

---

## 3. Phase-by-Phase Work & Proof

### Phase 1 — Portable glibc 2.34 & Discovery (`feat/portable-linux`: `867b218`, `63e4722`, `2465208`)
- **What changed:** `packaging/portable.Dockerfile` (AlmaLinux 9 glibc 2.34 builder), `scripts/check-portable.sh`, `scripts/test-portable.sh`, `build.rs` (`-Wl,-z,nopack-relative-relocs` when `LILT_PORTABLE=1`), `src/session.rs` (shared bus lookup), `src/ui/activation.rs` (Wayland `xdg_activation_v1` incoming/outgoing tokens, 150 ms cap), bounded Fontconfig `fc-match` fallback (`src/ui/draw.rs`), inherited icon-theme lookup (`src/ui/icons.rs`), `scripts/test-matrix.sh` token check.
- **Proof:** `check-portable.sh` + `test-portable.sh` pass (`glibc <= 2.34`, no `DT_RELR`, no `GLIBC_ABI_`/`GLIBC_PRIVATE`); loaded on Debian 13, Fedora 45, Arch, openSUSE Tumbleweed and later 15 distros in Phase 6; `LILT_MATRIX_REQUIRE_TOKEN=1 ./scripts/test-matrix.sh` confirmed launched fixture receives a fresh activation token.

### Phase 2 — Wayland Layer Shell & xdg-shell Fallback (`feat/wayland-layer-shell`: `694e25d`)
- **What changed:** `src/ui/shell.rs` (178 lines) abstracts `zwlr_layer_shell_v1` overlay vs `xdg_wm_base` toplevel behind one surface interface; `LILT_WAYLAND_SHELL=auto|layer|xdg` override; `scripts/test-layer-shell.sh`.
- **Measured baseline (rebuilt cleanly on this host via detached worktree `694e25d`):** `lilt` `56,512 B`, `lilt-ui` `2,160,496 B` (total `2,217,008 B`; recorded portable pair `2,295,960 B`); cold p50 `15.87 ms`, warm p50 `22.42 ms`, hidden `Private_Dirty` `1,288 kB`, 0 idle ticks.
- **Proof:** Headless Sway (`layer` + `xdg` + launch), nested KWin 6.6.7 & Niri 26.04 (Phase 2); re-verified in Phase 6 across all 10 Wayland compositors including previously blocked Hyprland 0.57.2.

### Phase 3 — Native X11 Backend (`feat/native-x11`: `1d9e581`)
- **What changed:**
  - Extracted shared logic into `src/ui/app.rs` (719 lines): `App`, `Modifiers`, `claim_panel_scoped` (UID + backend + canonical `parse_display`), `frame_dimensions`/`frame_geometry`, `spawn_launch_worker`.
  - Added pure-Rust `src/ui/x11.rs` (2,354 lines) using `x11rb 0.14.0` (`default-features = false`, `randr`, `shape`, `xkb`) + existing `libxkbcommon.so.0`. EWMH/ICCCM dialog hints, `_NET_WM_CM_S<n>` 32-bit ARGB vs 24-bit `SHAPE` mask + un-premultiplied corner edges, reusable `rgba_buf`/`frame_buf`, chunked `PutImage`, `_XKB_RULES_NAMES` + XKB extension + compose + `DETECTABLE_AUTO_REPEAT` + core-state mismatch sync, `TARGETS`/`INCR` clipboard (64 KiB cap, 2 s timeout, UTF-8 vs ISO-8859-1 `STRING`), RandR 1.5/1.2 multi-monitor, `LILT_SCALE`/`GDK_SCALE`/`QT_SCALE_FACTOR`/`Xft.dpi`, live resize.
  - Added `LILT_BACKEND=auto|wayland|x11` (`src/ui.rs`), optional Cargo feature `x11` (`default = ["ui", "x11"]`), Cinnamon/MATE/XFCE icon theme lookup (`src/ui/icons.rs`), `DESKTOP_STARTUP_ID` stripping, `scripts/test-x11.sh`.
- **Intentional trade-off:** `xmodmap` edits not reflected in `_XKB_RULES_NAMES` are not imported (avoids linking `libxkbcommon-x11.so.0` and unsafe FFI).
- **Size impact:** Native `lilt` `+0 B`, `lilt-ui` `+146,688 B` (`2,307,184 B` at Phase 3); portable `2,446,744 B`. Zero new shared libraries (`readelf -d` still `libxkbcommon.so.0`, `libm.so.6`, `libc.so.6`).
- **Proof:** `scripts/test-x11.sh` (all steps) passed on bare Xvfb, live Xwayland (Phase 3), and in Phase 6 on all 10/10 X11 DEs/WMs (11 targets); `qa-functional.sh` (all 13 parts) + `soak-x11.sh` (1,000 cycles, 0 B growth cycles 250–1000, 0 idle ticks).

### Phase 4 — Universal Linux Packaging (`feat/linux-packaging`: `1200313`, `6f31248`)
- **What changed:** `packaging/metadata.sh`, `scripts/package.sh` (`SOURCE_DATE_EPOCH`, sorted numeric-owner tar, `gzip -n -9`, `dpkg-deb --root-owner-group`, RPM clamping, `SHA256SUMS`), `packaging/rpm/lilt.spec` (`_userunitdir` fallback, soname requires), `packaging/arch/PKGBUILD` + `.SRCINFO` (`options=('!lto' '!debug')`), `flake.nix` + `packaging/nix/package.nix` (`sqlite` in `buildInputs`, `waylandOnly` option, FHS tests skipped in pure sandbox), upgraded `install.sh`, `uninstall.sh`, `scripts/paths.sh`, `tests/install.rs`.
- **Bugs caught & fixed:**
  - Fedora `rpmbuild` lacked `systemd-rpm-macros` → added `%if %{undefined _userunitdir}` fallback.
  - Arch `/etc/makepkg.conf` `CFLAGS="-flto=auto"` broke `ld.lld` linking bundled `libsqlite3-sys` → `options=('!lto' '!debug')`.
  - Nixpkgs `cargoUseSystemLibs` forced `LIBSQLITE3_SYS_USE_PKG_CONFIG=1` → added `sqlite` to `buildInputs` (`6f31248`).
- **Proof:** Byte-for-byte reproducible `lilt-0.1.0.tar.gz`, `lilt-0.1.0-linux-x86_64.tar.gz`, `lilt_0.1.0-1_amd64.deb`; verified install/upgrade/refusal/rollback/uninstall across Debian 13, Ubuntu 26.04 (`apt-get --no-install-recommends`), Fedora 45, openSUSE Tumbleweed, Arch (`makepkg` 1,932,745 B), and Nix (`nix flake show`, `build .#lilt`, `build .#lilt-wayland-only`, `flake check`, `devShell`).

### Phase 5 — Extended Platform Compatibility (`feat/extended-compat`: `52fb6e2`)
- **What changed:**
  - `build.rs`, `scripts/release.sh`, `scripts/check-portable.sh`: support `x86_64`/`aarch64` GNU & musl (`-Ctarget-feature=-crt-static` on musl; `PT_INTERP` checks).
  - `packaging/musl.Dockerfile` (+ `.dockerignore`): Alpine native musl build (`324,216 B` + `3,056,528 B`, stable Rust).
  - `src/catalog.rs`: NixOS & Flatpak export dirs appended when `XDG_DATA_DIRS` is unset; shell-free `parse_desktop_exec` & `launch_exec_direct` fallback **only** when `gio` returns `NotFound` (`Terminal=true` tries `xdg-terminal-exec` then `$TERMINAL -e`).
  - `src/ui/draw.rs` & `src/ui/icons.rs`: non-Debian font locations (`dejavu/`, `TTF/`, `noto/`, `cantarell/`, `adwaita/`, `liberation/`) and `<dir>/pixmaps` across `data_dirs()`.
  - `packaging/autostart/local.lilt.Launcher.desktop`, `packaging/init/README.md`, `install.sh --with-autostart`, `uninstall.sh`, `scripts/paths.sh` (`/run/ostree-booted`, `openrc`/`runit`/`s6`, `alpine`/`void`/`gentoo`, `apk`/`xbps-query`/`qfile`).
- **Bugs caught & fixed:**
  - `xbps-query -o "$path"` exits `0` on unowned files on Void Linux → fixed `scripts/paths.sh` to check non-empty stdout (`[[ -n $(xbps-query -o "$path" 2>/dev/null || true) ]]`); re-verified `runit` detection + `/usr/bin/bash` ownership refusal on Void musl & glibc.
  - `nix build .#lilt` failed on `optional_xdg_autostart_installs_preserves_modifications_and_removes` (FHS bash path) and untracked `packaging/autostart/local.lilt.Launcher.desktop` → added to `checkFlags` and staged/committed; re-verified `nix build .#lilt` (`checkPhase` + `installPhase` + `autostart.desktop.example`).
- **Proof:** Alpine musl runtime launched `AlpineDemo` on Xvfb **without `gio`/`gdbus`/`rsvg-convert`** (empty stderr); OpenRC detected on Alpine; `runit` + `xbps` refusal verified on Void musl & glibc; simulated `/run/ostree-booted` verified on `fedora:45`; `aarch64-unknown-linux-gnu` cross-built (`LILT_PORTABLE=1`, no `DT_RELR`) and executed `--help` under `qemu-aarch64`; Phase 5 portable glibc 2.34 rebuilt (`60,424 B` + `2,400,272 B`).

### Phase 6 — Compatibility Matrices, Multi-Verifier & Aggressive QA (`feat/compatibility-matrix`: `1d5655c` and `0bc840a`)
- **Scripts added/updated:** `scripts/test-matrix-distros.sh`, `scripts/test-matrix-wayland.sh`, `scripts/test-matrix-x11.sh`, `scripts/verify-matrix.sh`, `scripts/soak-x11.sh`, `scripts/qa-functional.sh`, `scripts/test-scales.sh` (`2100x1260` for all 5 scales including `175%`), `scripts/test-x11.sh` (`0.6s` `has-pixels` settle + `LILT_X11_SKIP_ALT_DIGITS`), `.github/workflows/ci.yml` (`musl`, `arm64-cross`, weekly/`workflow_dispatch` `extended-matrix`).
- **Real bugs/quirks caught & fixed during Phase 6 testing:**
  1. **Minimal `opensuse/tumbleweed` lacks `gawk`** → `scripts/paths.sh` previously printed `awk: command not found` and `Libc: unknown unknown`. Rewrote `detect_distro_family`, `detect_libc`, `elf_arch`, and `elf_max_glibc` in pure Bash; re-verified `glibc 2.44` on Tumbleweed.
  2. **RHEL 9 / Alma 9 / Rocky 9 ship `coreutils-single`**, conflicting with `dnf install coreutils` → omitted `coreutils` from `dnf` list in `test-matrix-distros.sh`.
  3. **Arch `sway`/`labwc`/`kwin_wayland` fscaps return `EPERM` without `CAP_SYS_NICE`** → added `--cap-add=SYS_NICE`.
  4. **`su` drops Docker `--group-add` DRM render group**, hiding `/dev/dri/renderD128` → switched `test-matrix-wayland.sh` to `setpriv --groups="$dri_g"`.
  5. **Hyprland 0.57.2 (Aquamarine 0.16.0)** uses Lua config (`hl.config(...)`) and failed nested in Sway (`xdg_wm_base` v5 vs v6) and headless without seatd/logind, **but succeeded cleanly nested inside headless Mutter 51.2 with `/dev/dri/renderD128`** (both `layer`, `xdg`, and `wtype` `Terminal.desktop` launch!).
  6. **COSMIC (`cosmic-comp 1.0.0`)** stalled at `eglQuerySurface` (`BAD_SURFACE`) inside Mutter, **but succeeded cleanly nested inside GLES2 Sway with `/dev/dri/renderD128`** (including `wtype` launch!).
  7. **Non-monolithic `river 0.5.2`** closes layer surfaces and leaves `xdg_toplevel` unconfigured without a separate WM binding `river_layer_shell_v1` → tested cleanly against Arch `river-classic 0.3.18` (and documented `river 0.5.2` limitation honestly).
  8. **`docker run -i` hung after `kwin_x11` exited** in `test-matrix-x11.sh` → dropped `-i`, added `</dev/null` and `--kill-after=5`.
  9. **`dwm` default `Mod1+1..9` tag-switching binding** intercepts `Alt+1`/`Alt+2` before Lilt sees them → added `LILT_X11_SKIP_ALT_DIGITS=1` for `dwm` while still verifying every other `test-x11.sh` step.
  10. **`i3` ignored `$HOME/.config/i3/config`** because `test-x11.sh` overrides `HOME="$root"` → passed explicit `i3 -c /tmp/wm-home/.config/i3/config`.
  11. **Mutter rejects scale `1.75` on `1920x1080`** (non-integer logical dimensions) → updated `scripts/test-scales.sh` virtual monitor to `2100x1260` (divisible by `1.0`, `1.25`, `1.5`, `1.75`, `2.0`).
  12. **`LILT_WAYLAND_SHELL=bogus` without a reachable socket** prints `could not connect to Wayland` before validating `LILT_WAYLAND_SHELL` (minor UX ordering note; validation is covered when connected in `test-layer-shell.sh`).
  13. **`soak-x11.sh` Python scanner hit transient `BadWindow`** on `XQueryTree` race → the original broad error handler has since been narrowed to the disappearing-window property race.
  14. **Transient first-run `test-matrix.sh` timeout** (`mixed-dpi scale-2 monitor` right after `test-scales.sh` + `test-dbus.sh`); immediate standalone re-run passed in 15 s (23/24 checks + activation token).

---

## 4. Functional Checklist Coverage Map

| Feature | Wayland evidence | X11 evidence | Status |
| --- | --- | --- | --- |
| Cold startup & warm activation | `phase6-activation.txt` (`n=30`, cold p50 `15.75 ms`, warm p50 `23.17 ms`) | `clean-fd-and-x11-bench.log` (`n=30`, cold p50 `15.79 ms`, warm p50 `9.54 ms`) | Verified |
| Resident & on-demand modes | `test-dbus.sh`, `test-matrix.sh`, `test-matrix-wayland.sh` | `test-x11.sh`, `qa-functional.sh`, `soak-x11.sh` | Verified |
| Rapid repeated activation | `test-matrix.sh` (12 rapid `Alt+Space`, 1 window) | `qa-functional.sh` #12 (20 parallel `lilt` calls, all exit 0, one rendered window after settling) | Verified |
| Keyboard nav & shortcuts (`↑`/`↓`, `Ctrl+J/K`, editing) | Unit tests + `test-wayland.sh` (prior phases) + `wtype` in 7 compositors | `test-x11.sh` + `qa-functional.sh` #4 | Verified |
| `Alt+1` through `Alt+0` | Unit tests (`alt_digits_select_visible_result_slots`) | `qa-functional.sh` #3 (`Alt+1..8` + `Alt+0` launch, `Alt+9` ignored w/ `results=8`) | Verified |
| Clipboard & Unicode input | Unit tests + `test-wayland.sh` (prior phases) | `test-x11.sh` (ASCII + >64 KiB cap) + `qa-functional.sh` #7 (CJK `日本語`) | Verified |
| Multiple keyboard layouts | `xkbcommon` unit tests (DE/RU/AltGr/compose) | `test-x11.sh` (`setxkbmap ru` live reload + keycode 26) | Verified |
| Pointer hover & click | Unit tests + `test-wayland.sh` (prior phases) | `qa-functional.sh` #6 (right/middle/drag-cancel ignored, left launches) | Verified |
| Dark/light theme switching (`Ctrl+S`) | Unit tests | `qa-functional.sh` #5 (`luma 42.0 → 231.9 → 42.0`) | Verified |
| Live discovery & refresh | `tests/catalog.rs` / `flatpak_catalog_refresh` | `qa-functional.sh` #7 (`FreshAdded` added/launched/deleted live) | Verified |
| Flatpak & Snap discovery | `src/catalog.rs` unit/integration tests | `qa-functional.sh` #7 (`FlatpakApp`, `SnapApp` via `XDG_DATA_DIRS`) | Verified |
| Icon themes & missing icons | `src/ui/icons.rs` unit/property tests | `IconCorrupt` fixture + `test-x11.sh` | Verified |
| Font discovery & fallback | `src/ui/draw.rs` unit tests + multi-distro font checks | Alpine `/usr/share/fonts/dejavu/DejaVuSans.ttf` + `test-x11.sh` | Verified |
| SQLite persistence & ranking | `history` tests + `test-matrix.sh` (`count=1`) | `qa-functional.sh` #8 (`Epsilon`×3, `Beta`×1, restart, `Alt+1`→`Epsilon`) | Verified |
| Successful & failed launches | `tests/launch.rs` (direct fallback + `Terminal=true`) | `qa-functional.sh` #9 (`ZzzBrokenApp` stays open and emits a diagnostic) + Alpine direct `Exec=` | Verified |
| D-Bus activation & unavailable services | `test-dbus.sh` (missing/malformed/rejected-auth/duplicate/`AccessDenied`) | `test-x11.sh` + `tests/launch.rs` | Verified |
| Focus acquisition & dismissal | `test-matrix.sh` (`Escape`, overview, workspace, Alt+Tab, fullscreen, lock) | `test-x11.sh` (`Escape`, `FocusOut`) | Verified |
| Multi-monitor placement & hotplug | `test-matrix.sh` (mixed-DPI 2×/1× & 1×/2×, add/remove) | `qa-functional.sh` #11 (RandR 1.5 `MON2` `x=1210` → `delmonitor` `x=730`) | Verified |
| Scaling `100/125/150/175/200%` | `test-scales.sh` at `2100x1260` (all 5: `460/575/690/805/920 px`) | `qa-functional.sh` #10 (`Xft.dpi 96/120/144/168/192`: `460/575/690/805/920 px`) | Verified |
| Mixed-DPI configurations | `test-matrix.sh` (2×/1× & 1×/2×) | Single root `Xft.dpi` (X11 protocol limit; documented) | Wayland verified / X11 limit |
| Workspace switch & fullscreen | `test-matrix.sh` | `x11-i3-overlay.log` (`I3_OVER_FULLSCREEN_OK`, `I3_WORKSPACE_SWITCH_OK`) | Verified |
| Screen lock & unlock | `test-matrix.sh` | Not applicable / untested on X11 lockers (`xsecurelock`/`i3lock`) | Wayland verified / X11 untested |
| Display server disconnection | `wayland-disconnect.log` (clean exit `Broken pipe` on `kill -9`) | `qa-functional.sh` #13 (controlled error exit after SIGTERM while hidden and SIGKILL while visible) | Verified |
| Missing dependencies | `tests/launch.rs` (`gio` absent) + `missing-libxkbcommon.log` (`rc=127`) | Alpine no-`gio`/no-`gdbus`/no-`rsvg-convert` runtime | Verified |
| Install, upgrade, rollback, uninstall | `tests/install.rs` + Phase 4 containers + Phase 6 15-distro matrix | Same installer across Linux | Verified |

---

## 5. Host scope and historical test resources

- The installed executable hashes above were compared before and after the isolated rerun.
- **Local Docker images cached/built:** `ubuntu:22.04`, `ubuntu:24.04`, `debian:12`, `rockylinux/rockylinux:9`, `almalinux:9`, `opensuse/leap:15.6`, `linuxmintd/mint22-amd64:latest`, `gentoo/stage3:latest`, `ghcr.io/void-linux/void-glibc:latest`, `ghcr.io/void-linux/void-musl:latest`, `lilt-wayland-arch`, `lilt-x11-trixie`, `lilt-x11-bookworm`. No running containers remain.
- **No host system packages installed, no `binfmt_misc` changes, no changes to the live service, no tags, no PRs, no releases.**
- **Temporary artifacts** (`target/qa-final/`, `target/matrix-results/`, `target/arm64/`, `target/musl/`, `target/portable/`, `target/dist/`) live strictly inside gitignored `target/`. `target/phase2-wt` worktree is removed cleanly.

---

## 6. Known Limitations & Remaining Untested Items

1. **Non-monolithic `river 0.5.2`:** closes layer surfaces and never configures `xdg_toplevel` without a separate WM binding `river_layer_shell_v1`. Monolithic `river-classic 0.3.18` passes completely.
2. **`dwm` default `Mod1+1..9` keybinding:** steals `Alt+1`/`Alt+2` before Lilt receives them (all other shortcuts/pointer/launch/clipboard/DPI/layout tests pass).
3. **`xmodmap` custom remaps** not reflected in `_XKB_RULES_NAMES` are intentionally out of scope.
4. **X11 mixed-DPI per-monitor:** X11 root `RESOURCE_MANAGER` `Xft.dpi` is screen-global (unlike Wayland per-output fractional scale).
5. **X11 screen lockers** (`i3lock`, `xsecurelock`, `gnome-screensaver`) were not exercised.
6. **`LILT_WAYLAND_SHELL=bogus` error order:** when no Wayland socket is reachable, connection error reports before shell-override validation.
7. **Musl Dockerfile uses stable Rust** (so `target/musl/lilt-ui` links `libgcc_s.so.1` and is 3.06 MiB rather than nightly `-Zbuild-std` ~2.4 MiB).
8. **ARM64/aarch64:** cross-compiled and executed `--help` under `qemu-aarch64`; nightly size-optimized ARM64 builds and live ARM64 compositors remain untested on this x86-64 host.
9. **Pop!_OS & EndeavourOS:** no official Docker Hub images; base Ubuntu/Arch verified.
10. **Fedora Silverblue:** verified via simulated `/run/ostree-booted`; full ~2 GiB Silverblue container image not pulled (`--with-silverblue`).
11. **Gentoo `stage3`:** minimal image lacks `libxkbcommon.so.0` (only dispatcher `--help` and `openrc` detection verified).
12. **Phase 4 `target/dist/` packages** predate Phase 5/6; rebuild via `./scripts/package.sh` before publishing a release.

---

## 7. Reproduce the checks

Run as a regular user with Docker and the development tools listed in the README. Use a clean checkout with full history and a fresh results directory. The strict verifier also expects both ARM64 executables under `target/arm64`. Use the cross-build from CI and copy the pair from `target/aarch64-unknown-linux-gnu/release`. The default ARM64 test is CPU emulation only.

The distribution runner starts one job at a time by default. Set `LILT_MATRIX_JOBS` to 2, 3 or 4 to overlap downloads. Each invocation replaces its own TSV. Keep optional runs in separate directories. A partial diagnostic run still needs a verified pass in each matrix and rejects explicit failures, malformed rows or invalid PASS logs.

```sh
# 1. Core Rust, lockfile, formatting, Clippy, and all 4 feature sets
cargo +stable fmt --all -- --check
cargo +stable metadata --locked --format-version 1 > /dev/null
git diff --exit-code -- Cargo.lock
cargo +stable clippy --locked --all-targets -- -D warnings
cargo +stable clippy --locked --no-default-features --features ui --all-targets -- -D warnings
cargo +stable clippy --locked --no-default-features --all-targets -- -D warnings
cargo +stable clippy --locked --features probe --all-targets -- -D warnings
cargo +stable test --locked
cargo +stable test --locked --no-default-features --features ui
cargo +stable test --locked --no-default-features
cargo +stable test --locked --features probe
desktop-file-validate packaging/local.lilt.Launcher.desktop

# 2. Release & portable ABI checks
./scripts/release.sh
docker build -f packaging/portable.Dockerfile --output type=local,dest=target/portable .
docker build -f packaging/musl.Dockerfile --output type=local,dest=target/musl .
./scripts/check-portable.sh target/portable
./scripts/check-portable.sh target/musl
./scripts/test-portable.sh

# 3. Functional, scaling, D-Bus, and Wayland session suites (all isolated)
./scripts/test-x11.sh
./scripts/qa-functional.sh
LILT_KEY_CLIPBOARD=1 ./scripts/test-wayland-headless.sh
./scripts/test-scales.sh
./scripts/test-dbus.sh
LILT_MATRIX_REQUIRE_TOKEN=1 ./scripts/test-matrix.sh

# 4. 1,000-cycle soaks (Wayland & X11)
SOAK_CYCLES=1000 ./scripts/soak.sh
SOAK_CYCLES=1000 SOAK_IDLE_SECONDS=30 ./scripts/soak-x11.sh

# 5. Strict coverage and evidence checks
./scripts/test-verify-matrix.sh
export LILT_MATRIX_DIR="$(mktemp -d)"
./scripts/test-matrix-distros.sh --core
./scripts/test-matrix-wayland.sh --dri
./scripts/test-matrix-x11.sh --rebuild-image
./scripts/verify-matrix.sh

# 6. Separate package checks
./scripts/test-packages.sh deb
./scripts/test-packages.sh rpm
./scripts/test-packages.sh arch
LILT_MATRIX_DIR="$(mktemp -d)" ./scripts/test-matrix-distros.sh --with-nix nixos
```

Use `--dri` when the Docker daemon can expose a render node. Without it, GPU-dependent compositors may be blocked. The default extended distro list includes derived and simulated targets. These are ineligible for a strict pass. The weekly/manual CI job uses `--allow-partial` for the documented subset. The strict gate covers 15 direct distro targets, ten compositors and eleven X11 configurations.

## 8. Independent verification checklist

Verify the candidate from a checkout with full history.

- [ ] `git merge-base --is-ancestor f4773bd HEAD` confirms the original base.
- [ ] `git merge-base --is-ancestor 096fb4b HEAD` confirms all six phases and the reviewed follow-up.
- [ ] `git grep -n '\bunsafe\b' src/` shows only `src/ui/draw.rs:369` (plus comments).
- [ ] `readelf -d target/release/lilt-ui target/portable/lilt-ui` shows zero `libX11`, `libxcb`, `libxkbcommon-x11`, `libgtk`, `libQt`, `libsqlite3`, `libgcc_s`.
- [ ] Run `./scripts/verify-matrix.sh` on the newly generated directory. Inspect all reported gaps or failed rows.
- [ ] `target/qa-final/{soak-wayland-1000,soak-x11-1000,qa-functional-x11,wayland-scales-5,wayland-dbus,wayland-gnome-matrix-release-recheck,clean-fd-and-x11-bench,clean-wayland-fd,x11-i3-overlay}.log` confirm raw numbers cited in Sections 3–4 and `docs/benchmarks.md`.
- [ ] Compare installed binary hashes before and after your run against your own baseline.
- [ ] Compare `git status -sb` with your starting state and preserve unrelated local work.
