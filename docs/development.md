# Building and testing Lilt

Install a recent stable Rust toolchain via [rustup](https://rustup.rs/) with Clippy and rustfmt. See the [distribution packages](installation.md#linux-distribution-packages) for system requirements. On Ubuntu the following covers compilation, validation and common helpers.

```sh
sudo apt install build-essential pkg-config libxkbcommon-dev xkb-data librsvg2-bin libglib2.0-bin fontconfig fonts-dejavu-core desktop-file-utils time
```

## Build and test

From the repository root, run the following to build without installing.

```sh
cargo +stable fetch --locked
cargo +stable build --locked --release --bins
./target/release/lilt
```

[Cargo](../.cargo/config.toml) defaults to three build jobs. Set `CARGO_BUILD_JOBS=1` for less parallel work. Keep the two executables together. The development build is incremental. Use `./scripts/dev.sh stable` to build it.

Run the [required checks](../CONTRIBUTING.md#checks), then `./scripts/bench-ci.sh` for [comparable measurements](benchmarks.md). These use the stable toolchain. For the size-optimized build, install `rustup toolchain install nightly --component rust-src` and run `./scripts/release.sh`. Keep those results separate from the stable build.

## Integration tests

Run from the repository root with the release binaries. Some tests need a graphical stack even when using a virtual display. Use private test sessions and never run clipboard tests on a desktop with sensitive clipboard contents.

| Command | Coverage and extra requirements |
| --- | --- |
| `desktop-file-validate packaging/local.lilt.Launcher.desktop` | Desktop entry format |
| `./scripts/test-wayland-headless.sh` | Private Mutter, keyboard, pointer and redraw. Add `LILT_KEY_CLIPBOARD=1` with `wl-copy` for clipboard tests. |
| `./scripts/test-scales.sh` | Mutter virtual displays at multiple scale factors, Python GObject bindings |
| `./scripts/test-layer-shell.sh` | Private Sway with `wtype`, Layer Shell and xdg-shell |
| `./scripts/test-dbus.sh` | Activation, protocol errors and restart in a private session with Mutter, GIO and Python GObject bindings |
| `./scripts/test-matrix.sh` | Multi-monitor headless GNOME Shell, GSettings, GTK 3 and Python GObject bindings |
| `./scripts/test-x11.sh` | Native X11 using Xvfb |
| `./scripts/soak.sh` and `./scripts/soak-x11.sh` | Repeated presentations, history, idle stability and memory in private sessions |

See [engineering notes](engineering.md#first-run-checklist) for manual checks. [The compatibility matrix](compatibility-matrix.md) distinguishes compilation, binary startup and desktop testing.

## Portable Linux builds

CI builds separate x86-64 and ARM64 archives for glibc and musl. All four bundle SQLite. Build on the appropriate architecture with Docker and BuildKit. Use `packaging/portable.Dockerfile` for glibc 2.34+ or `packaging/musl.Dockerfile` for musl.

```sh
docker build -f packaging/portable.Dockerfile --output type=local,dest=target/portable .
./scripts/check-portable.sh
./target/portable/lilt
```

To check activation on GNOME with the portable binaries, run the private session matrix on a system with the test dependencies listed above. The optional token check requires the compositor to issue a token when Enter launches the test app.

```sh
LILT_MATRIX_UI="$PWD/target/portable/lilt-ui" \
LILT_MATRIX_DISPATCH="$PWD/target/portable/lilt" \
LILT_MATRIX_REQUIRE_TOKEN=1 ./scripts/test-matrix.sh
```

Keep `lilt` and `lilt-ui` together. The build writes only to `target/portable`. Use `./install.sh --source target/portable` to select that pair explicitly. To test the portable pair, stop any resident first so the dispatcher starts its sibling UI.

## Packaging

Use `target/portable` for the bundled SQLite tarball and `target/system` for Debian and RPM packages. Build the two pairs separately on the [same glibc baseline](#portable-linux-builds). The packaging script checks SQLite linkage before creating either format.

```sh
docker build -f packaging/portable.Dockerfile --output type=local,dest=target/portable .
docker build -f packaging/portable.Dockerfile --target system --output type=local,dest=target/system .
./scripts/package.sh --tarball --source-tar --deb --checksums --out target/dist
./scripts/package.sh --rpm --checksums --out target/dist   # requires rpmbuild
(cd target/dist && sha256sum -c SHA256SUMS)
```

| Format | Definition / artifact | Notes |
| --- | --- | --- |
| Portable tarball | `lilt-<ver>-linux-<arch>.tar.gz` | Bundles `bin/{lilt,lilt-ui}`, `install.sh`, `uninstall.sh`, `scripts/paths.sh`, shared `packaging/` metadata, `LICENSE`, and `THIRD_PARTY_NOTICES.md`. |
| Debian / Ubuntu `.deb` | `lilt_<ver>-<rel>_<arch>.deb` | Installs to `/usr/bin/`, `/usr/share/applications/`, `/usr/lib/systemd/user/lilt.service` (`ExecStart=/usr/bin/lilt-ui --resident`), and `/usr/share/doc/lilt/`. Depends on `libc6 (>= 2.34)`, `libxkbcommon0` and `libsqlite3-0 (>= 3.45.3)`. |
| Fedora / RHEL / openSUSE `.rpm` | [packaging/rpm/lilt.spec](../packaging/rpm/lilt.spec) | Supports both `--define "lilt_prebuilt 1"` repackaging and source builds. Requires libxkbcommon and SQLite 3.45.3 or newer. |
| Arch Linux | [PKGBUILD.in](../packaging/arch/PKGBUILD.in), [.SRCINFO.in](../packaging/arch/.SRCINFO.in) | `./scripts/package.sh --source-tar` generates both recipes alongside the source archive with its exact SHA-256. Run `makepkg` there for a source build with system SQLite. CI also tests the compiled Arch package. |
| NixOS / Nix | [flake.nix](../flake.nix), [flake.lock](../flake.lock), [packaging/nix/package.nix](../packaging/nix/package.nix) | The flake exposes `packages.<system>.lilt` (links Nix store `sqlite` per Nixpkgs' `cargoUseSystemLibs`), `packages.<system>.lilt-wayland-only`, `apps.<system>.default`, and `devShells.<system>.default`. |
| Checksums | `target/dist/SHA256SUMS` | Sorted SHA-256 digests for all artifacts in `--out`. |

None of the packages automatically modify desktop shortcuts, enable user services, or touch user configuration or SQLite launch history.

Debian, RPM, Arch and Nix builds use system SQLite 3.45.3 or newer. The standalone installer and default source build bundle SQLite. CI builds and checks packages separately from the standalone downloads. Download binaries and `SHA256SUMS` from [Releases](https://github.com/kodejeet/lilt/releases). Package recipes and CI test artifacts do not imply publication in a distro repository.
