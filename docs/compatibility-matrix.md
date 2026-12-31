# Linux compatibility

## Desktop reports and automated checks

A check mark covers only the behavior in its row. Desktop reports refer to the tested sessions. A container check cannot establish how a shortcut, focus or blur behaves on a physical desktop.

| System | Evidence | Scope |
| --- | --- | --- |
| Ubuntu 26.04, GNOME Wayland | ✅ Live desktop | Panel, keyboard, repeated activation and launch. Test a fresh login separately. |
| Arch Linux, Hyprland Wayland | ✅ Tester report | Working launcher. Hotkeys depend on compositor bindings. |
| Arch Linux, Niri Wayland | ✅ Manual launch | The launcher ran directly. This does not verify a configured Alt+Space binding. |
| CachyOS | ✅ Tester report | Reported working. The supplied trace does not establish the desktop or session type. |
| Pop!_OS 26.04, COSMIC Wayland | ✅ Tester follow-up | Panel launched and the missing icons were confirmed fixed on retest. |
| Debian 12 and 13 | ✅ Headless X11 | GNOME Xorg on Debian 12 and the window managers listed below on Debian 13. |
| Fedora 45 and openSUSE Tumbleweed | ✅ Container checks | RPM installation and binary startup. Live desktop behavior still needs confirmation. |

[CI](../.github/workflows/ci.yml) builds x86-64 and ARM64 binaries for glibc and musl. It tests the portable glibc binaries in Debian 13, Fedora 45, Arch and openSUSE containers and runs separate package lifecycles. The broader compositor matrix runs separately. See [requirements](installation.md#requirements) and [known limits](usage.md#limitations).

## Historical automated matrix

The tables combine the December 26, 2026 snapshot at `0bc840a` with the December 27 audit reruns on `feat/compatibility-matrix`. Earlier live sessions and zero-growth observations are historical. See the [audit record](verification-handoff.md) and [soak measurements](benchmarks.md).

The strict gate covers 15 direct installation targets, ten Wayland compositors and eleven X11 configurations. The installation rows exercise portable binaries. Package builds and installation tests are separate. An X11 pass now requires the manager to remain alive and own the root window’s redirect mask through the test. Current runs use the additional MATE schema packages in the revised test image.

## Verification Tier Definitions

Every row uses one exact classification matching real executed evidence (never inferred from compilation alone):

| Tier | Meaning |
| --- | --- |
| **Full desktop session verified** | Exercised inside a real logged-in desktop session (or complete GNOME Shell session with virtual monitors/input). |
| **Nested compositor verified** | Executed inside a compositor nested within another headless compositor (e.g., Hyprland inside headless Mutter). |
| **Headless runtime verified** | Launched and exercised real UI/input/window/IPC behavior in a private headless compositor or `Xvfb` session. |
| **Binary startup verified** | Portable or native binaries loaded cleanly through the OS dynamic linker and ran `--help` / installer lifecycle without a live display server. |
| **Build verified** | Compiled and linked cleanly for the target architecture/libc/package format. |
| **Configuration validated only** | Config syntax accepted by the compositor checker without runtime execution. |
| **Failed** | Tested and failed with a real unresolved defect. |
| **Untested** | Not tested on this host (reason stated explicitly). |

---

## Distribution Matrix (20 entries)

| Distribution & version | Arch | libc | DE / WM tested | Display backend | Test environment | Tier | Passed / failed functionality | Known limitations |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| **Ubuntu 26.04.1 LTS** | `x86_64` | glibc 2.43 | GNOME Shell 50.1, Mutter 50.1, Xvfb, Xwayland | Wayland (`xdg-shell`), X11 (`x11rb`) | Host desktop (Phase 1 live), private headless Mutter, private GNOME Shell 50.1, private Xvfb, `ubuntu:26.04` container | **Full desktop session verified** (Wayland) / **Headless runtime verified** (X11) | Live Wayland on-demand & resident; `test-scales.sh` (100/125/150/175/200%); `test-dbus.sh`; `test-matrix.sh` (23/24 checks + activation token); 1,000-cycle Wayland soak (0 B growth cycles 300–1000); 1,000-cycle X11 soak + 30s idle (0 B growth cycles 250–1000, 0 ticks); `qa-functional.sh` (all 13 parts); `apt-get install --no-install-recommends` `.deb` (Phase 4) | Installed executables were left untouched. One transient `test-matrix.sh` cold startup timeout occurred on the first Phase 6 run; standalone re-run passed in 15s. |
| **Ubuntu 24.04** | `x86_64` | glibc 2.39 | — | — | `ubuntu:24.04` container | **Binary startup verified** | `install.sh --check`, custom-prefix install, upgrade, `--with-autostart`, `lilt`/`lilt-ui --help`, `uninstall.sh` (`target/portable`) | No desktop session run in container. |
| **Ubuntu 22.04** | `x86_64` | glibc 2.35 | — | — | `ubuntu:22.04` container | **Binary startup verified** | Same portable glibc 2.34 lifecycle as above | No desktop session run in container. |
| **Debian 13 (trixie)** | `x86_64` | glibc 2.41 | Openbox, i3, xfwm4 (on/off), marco, muffin, kwin_x11, AwesomeWM, bspwm, dwm | X11 (`x11rb`) | `debian:trixie` & `lilt-x11-trixie` containers | **Headless runtime verified** | Full `.deb` + tarball + rollback + refusal (Phase 4); portable lifecycle (Phase 6); 10/10 X11 WM targets via `scripts/test-x11.sh`; `i3` fullscreen + workspace switch | Packaged `rustc` 1.85.1 is too old for edition 2024 let-chains; build from source with rustup. |
| **Debian 12 (bookworm)** | `x86_64` | glibc 2.36 | GNOME Xorg (`gnome-shell --x11 --mode=user`) | X11 (`x11rb`) | `debian:12` & `lilt-x11-bookworm` containers | **Headless runtime verified** | Portable glibc 2.34 lifecycle; full `scripts/test-x11.sh` suite under `gnome-shell --x11` | Wayland session not tested on Debian 12. |
| **Fedora 45** | `x86_64` | glibc 2.44 | — | — | `fedora:45` container | **Binary startup verified** | `.rpm` build, `rpm -ivh --nosignature`, `rpm -qf`, refusal, upgrade, `rpm -e` (Phase 4); portable lifecycle (Phase 6) | Live Fedora desktop session untested. |
| **Arch Linux** | `x86_64` | glibc 2.44 | Mutter 51.2, KWin 6.8.4, Hyprland 0.57.2, Sway 1.12, Niri 26.04, Wayfire 0.11, river-classic 0.3.18, Labwc 0.20.3, Weston 16.0.93, COSMIC 1.0.0 | Wayland (`layer` & `xdg`) | `archlinux:latest` & `lilt-wayland-arch` containers | **Headless runtime verified** / **Nested compositor verified** | `PKGBUILD` build (`options=('!lto' '!debug')`), `pacman -U/-Qo/-R`, refusal (Phase 4); portable lifecycle (Phase 6); 10/10 Wayland compositors (7/10 launched `Terminal.desktop` via `wtype`) | The audit used containers. See later desktop reports above. |
| **openSUSE Tumbleweed** | `x86_64` | glibc 2.44 | — | — | `opensuse/tumbleweed:latest` container | **Binary startup verified** | `.rpm` install/remove (Phase 4); portable lifecycle after `awk`-free `scripts/paths.sh` fix (Phase 6) | Minimal container lacks `gawk` (now handled in pure Bash). Live desktop untested. |
| **openSUSE Leap 15.6** | `x86_64` | glibc 2.38 | — | — | `opensuse/leap:15.6` container | **Binary startup verified** | Portable glibc 2.34 lifecycle | Live desktop untested. |
| **Rocky Linux 9** | `x86_64` | glibc 2.34 | — | — | `rockylinux/rockylinux:9` container | **Binary startup verified** | Portable glibc 2.34 lifecycle (exact baseline glibc version) | Ships `coreutils-single` instead of `coreutils`. Live desktop untested. |
| **AlmaLinux 9** | `x86_64` | glibc 2.34 | — | — | `almalinux:9` container (also portable build host) | **Binary startup verified** | Builds `target/portable` (`packaging/portable.Dockerfile`); portable lifecycle | Ships `coreutils-single`. Live desktop untested. |
| **Linux Mint 22** | `x86_64` | glibc 2.39 | — | — | `linuxmintd/mint22-amd64:latest` container | **Binary startup verified** | Portable glibc 2.34 lifecycle | Cinnamon X11 compositor (`muffin`) tested separately in `debian:trixie`. |
| **Pop!_OS** | `x86_64` | — | COSMIC (`cosmic-comp 1.0.0`) tested on Arch | — | No official Docker Hub image | **Untested** in this container pass. See the later COSMIC desktop report above. | Derived from Ubuntu; `cosmic-comp 1.0.0` passed nested on Arch | No official container image published on Docker Hub. |
| **EndeavourOS** | `x86_64` | — | — | — | No official Docker Hub image | **Untested** (distro image unavailable; base Arch Linux verified) | Derived from Arch Linux | No official container image published on Docker Hub. |
| **NixOS** | `x86_64` | Nix store glibc | — | — | `nixos/nix:latest` container | **Build verified** + **Binary startup verified** | `nix flake show`, `nix build .#lilt` (`checkPhase` + `installPhase` + `autostart.desktop.example`), `.#lilt-wayland-only`, `nix flake check`, `nix develop` (verified at `52fb6e2`) | Full NixOS VM / desktop session untested. `distros.tsv` marks `SKIPPED` unless `--with-nix` is passed. |
| **Alpine Linux** | `x86_64` | musl 1.2.6 | Xvfb (no WM) | X11 (`x11rb`) | `alpine:latest` container | **Headless runtime verified** | Native musl build (`packaging/musl.Dockerfile`); `apk` ownership check; OpenRC detection; `--with-autostart`; font load `/usr/share/fonts/dejavu/DejaVuSans.ttf`; Xvfb launch of `AlpineDemo` via direct shell-free `Exec=` fallback with zero `gio`/`gdbus`/`rsvg-convert` | Missing `libxkbcommon.so.0` test returned `rc=127` (also lacked `libgcc_s.so.1` because musl Dockerfile uses stable Rust). |
| **Void Linux (glibc)** | `x86_64` | glibc 2.41 | — | — | `ghcr.io/void-linux/void-glibc:latest` container | **Binary startup verified** | Portable glibc 2.34 lifecycle, `xbps-query -o` ownership refusal, `runit` detection | Live Void desktop untested. |
| **Void Linux (musl)** | `x86_64` | musl 1.2.6 | — | — | `ghcr.io/void-linux/void-musl:latest` container | **Binary startup verified** | Native musl binary lifecycle, `runit` detection (`sv` + `/etc/sv`), `xbps-query -o /usr/bin/bash` ownership refusal | Live Void musl desktop untested. |
| **Gentoo (stage3)** | `x86_64` | glibc 2.43 | — | — | `gentoo/stage3:latest` container | **Binary startup verified** (dispatcher only) | `install.sh --check` detected `glibc 2.43` and `openrc`; `lilt --help` executed cleanly | Minimal `stage3` lacks `libxkbcommon.so.0`, so `lilt-ui` was not loaded in stage3. |
| **Fedora Silverblue** | `x86_64` | glibc 2.44 (simulated) | — | — | `fedora:45` container with `/run/ostree-booted` | **Configuration validated only** (simulated OSTree) | `install.sh --check` detected `Immutable root: ostree` and recommended `~/.local` | Full `quay.io/fedora-ostree-desktops/silverblue` image (~2 GiB) not pulled; pass `--with-silverblue`. |
| **ARM64 / `aarch64` Linux** | `aarch64` | glibc 2.39 (trixie cross sysroot) | — | — | `debian:trixie` cross-build + `qemu-aarch64` | **Binary startup verified** | Cross-compiled `aarch64-unknown-linux-gnu` (`LILT_PORTABLE=1`, stable Rust: 332,560 B + 2,839,312 B, no `DT_RELR`); both ran `--help` under `qemu-aarch64` | No native ARM64 hardware or host `binfmt_misc` handler; nightly size-optimized ARM64 build and live ARM64 sessions untested. |

---

## Wayland Compositor Matrix (10/10 verified)

All 10 compositors were exercised by `scripts/test-matrix-wayland.sh` inside `lilt-wayland-arch` (`target/portable` + `target/probe/release/lilt-ui`, `--cap-add=SYS_NICE`, `setpriv --groups=<render-gid>`).

| Compositor | Version | Role (`auto`) | `xdg` fallback | Resident (`memfd:smithay`) | `wtype` launch | Test environment | Tier | Known limitations |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| **GNOME / Mutter** | 50.1 (host), 51.2 (Arch) | `xdg` | Pass | Pass | Unsupported (`wtype` lacks virtual-keyboard on Mutter) | Host live + private headless Mutter + GNOME Shell 50.1 + Arch container | **Full desktop session verified** | Live typing/clipboard verified on host GNOME 50.1 (`test-wayland.sh` prior phases); `test-matrix.sh` covers 23/24 checks + activation token. |
| **KDE Plasma / KWin** | 6.8.4 | `layer` | Pass | Pass | Unsupported (`wtype` virtual keyboard) | Nested in headless Mutter 51.2 (`/dev/dri/renderD128`) | **Nested compositor verified** | Prior Phase 2 nested KWin 6.6.7 also tested keyboard focus/filtering/launch. Full Plasma desktop untested. |
| **Hyprland** | 0.57.2 | `layer` | Pass | Pass | **Pass (`Terminal`)** | Nested in headless Mutter 51.2 (`/dev/dri/renderD128`, Lua config `hl.config`) | **Nested compositor verified** | Previously blocked in Phase 2 (config-only); now fully runtime verified including `wtype` typing and app launch. Full bare-metal session untested. |
| **Sway** | 1.12 | `layer` | Pass | Pass | **Pass (`Terminal`)** | Headless `WLR_BACKENDS=headless` (`pixman`) | **Headless runtime verified** | Full desktop session untested. |
| **Niri** | 26.04 | `layer` | Pass | Pass | **Pass (`Terminal`)** | Nested in headless Sway with software rendering | **Nested compositor verified** | Full desktop session untested. |
| **Wayfire** | 0.11 | `layer` | Pass | Pass | **Pass (`Terminal`)** | Headless `WLR_BACKENDS=headless` (`pixman`) | **Headless runtime verified** | Full desktop session untested. |
| **River** | `river-classic` 0.3.18 | `layer` | Pass | Pass | **Pass (`Terminal`)** | Headless `WLR_BACKENDS=headless` (`pixman`) | **Headless runtime verified** | Non-monolithic `river 0.5.2` closes layer surfaces and leaves `xdg_toplevel` unconfigured unless a separate River WM binds `river_layer_shell_v1`. |
| **Labwc** | 0.20.3 | `layer` | Pass | Pass | **Pass (`Terminal`)** | Headless `WLR_BACKENDS=headless` (`pixman`) | **Headless runtime verified** | Full desktop session untested. |
| **Weston** | 16.0.93 | `xdg` | Pass | Pass | Unsupported (`wtype`) | Headless `weston --backend=headless` | **Headless runtime verified** | Weston lacks `zwlr_layer_shell_v1`, correctly triggering `xdg-shell` fallback. |
| **COSMIC (`cosmic-comp`)** | 1.0.0 | `layer` | Pass | Pass | **Pass (`Terminal`)** | Nested in headless GLES2 Sway (`/dev/dri/renderD128`) | **Nested compositor verified** | Nested inside Mutter stalled at `eglQuerySurface` (`BAD_SURFACE`); GLES2 Sway parent works cleanly. Full COSMIC desktop untested. |

---

## X11 DE / WM Matrix (10/10 DEs/WMs, 11 targets + Xvfb/Xwayland)

All container runs reused `scripts/test-x11.sh` (scaling, live DPI 144→96, warm activation, filtering, `Escape`, `Return`, `Alt+1`/`Alt+2`, `Ctrl+W`/`Ctrl+U`, pointer click launch, `Ctrl+S`, `FocusOut`, `xclip` clipboard + >64 KiB rejection, live `setxkbmap ru` layout switch) against Phase 5 `target/portable`.

| DE / WM | Executable tested | Test environment | Tier | Passed / failed functionality | Known limitations |
| --- | --- | --- | --- | --- | --- |
| **Bare Xvfb** | `Xvfb` (no WM) | Host Ubuntu 26.04 + `qa-functional.sh` + `soak-x11.sh` | **Headless runtime verified** | Full `test-x11.sh`; all 13 `qa-functional.sh` parts (`Alt+1..8`/`Alt+0`, `Alt+9` ignored, CJK paste, Flatpak/Snap, live refresh, SQLite restart, 5 `Xft.dpi` scales, RandR 1.5 virtual multi-monitor + hotplug, 20-call burst, disconnect); 1,000-cycle soak + 30s idle (0 B growth cycles 250–1000, 0 ticks) | No compositor (uses 24-bit visual + `SHAPE` mask). |
| **Xwayland** | Live host Xwayland (Phase 3) | Ubuntu 26.04 (`LILT_BACKEND=x11`) | **Full desktop session verified** (Phase 3 smoke) | Verified live Xwayland launch on Phase 3 (`1d9e581`) | Wayland remains preferred default under `LILT_BACKEND=auto`. |
| **KDE Plasma X11** | `kwin_x11 --no-kactivities` | `lilt-x11-trixie` | **Headless runtime verified** | Full `scripts/test-x11.sh` passed | Full Plasma session untested. |
| **GNOME Xorg** | `gnome-shell --x11 --mode=user` | `lilt-x11-bookworm` (Debian 12) | **Headless runtime verified** | Full `scripts/test-x11.sh` passed | GNOME 49/50 dropped X11 session; tested on Debian 12 GNOME 43. |
| **XFCE (composited)** | `xfwm4 --compositor=on` | `lilt-x11-trixie` | **Headless runtime verified** | Full `scripts/test-x11.sh` passed (after `0.6s` `has-pixels` settle) | Full `xfce4-session` untested. |
| **XFCE (non-composited)** | `xfwm4 --compositor=off` | `lilt-x11-trixie` | **Headless runtime verified** | Full `scripts/test-x11.sh` passed | Exercises `SHAPE` rounded corners. |
| **Cinnamon** | `muffin --replace` | `lilt-x11-trixie` | **Headless runtime verified** | Full `scripts/test-x11.sh` passed | Full `cinnamon-session` untested. |
| **MATE** | `marco --replace` | `lilt-x11-trixie` | **Headless runtime verified** | Full `scripts/test-x11.sh` passed | Full `mate-session` untested. |
| **i3** | `i3 -c /tmp/wm-home/.config/i3/config` | `lilt-x11-trixie` | **Headless runtime verified** | Full `scripts/test-x11.sh` passed + opened over fullscreen window & after `i3-msg workspace 2` | Minimal test config used to avoid `i3-config-wizard`. |
| **Openbox** | `openbox` | `lilt-x11-trixie` | **Headless runtime verified** | Full `scripts/test-x11.sh` passed | Full Openbox session untested. |
| **AwesomeWM** | `awesome` | `lilt-x11-trixie` | **Headless runtime verified** | Full `scripts/test-x11.sh` passed | Default config used. |
| **bspwm** | `bspwm` | `lilt-x11-trixie` | **Headless runtime verified** | Full `scripts/test-x11.sh` passed | Minimal `bspwmrc` used. |
| **DWM** | `dwm` | `lilt-x11-trixie` | **Headless runtime verified** | `scripts/test-x11.sh` passed with `LILT_X11_SKIP_ALT_DIGITS=1` | `dwm`'s default `MODKEY = Mod1Mask` intercepts `Alt+1..9` for tag switching before Lilt receives them. |
| **Native Windows / macOS** | — | — | **Untested** (unsupported) | — | Linux Wayland and X11 only. |
