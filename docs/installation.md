# Install Lilt on Linux

[Verify the installer](#verify-before-installing) · [Other methods](#other-methods) · [Update or roll back](#updates-and-rollback) · [Uninstall](#uninstall)

Run as your regular user. The standalone installer selects a prebuilt x86-64 or ARM64 archive for glibc 2.34+ or musl. It includes SQLite. Rust is only needed for a local build. [NixOS](#nixos) uses a Nix profile instead.

```sh
curl -fsSL https://kodejeet.github.io/lilt/install | bash
```

Open a new terminal and run `command -v lilt`. If it prints nothing, add `$HOME/.local/bin` to your PATH or use the absolute command the installer prints. [Bind the command to a shortcut](usage.md#open-lilt).

## Requirements

- The script uses Bash, curl or wget, tar, gzip, binutils (`readelf`), SHA-256 verification and standard Linux utilities.
- The launcher needs a graphical Wayland or X11 session, `libxkbcommon.so.0` and a usable font. Minimal musl systems may need `libgcc`.
- Fontconfig, `gio` and `gdbus` improve font discovery and desktop integration. Lilt includes an SVG renderer and can also use `rsvg-convert`. A session bus is needed for resident activation. Systemd is optional.

### Linux distribution packages

These are package names for common systems. The middle column includes optional helpers. A source build also needs current stable Rust and the tools on the right.

| Family | Runtime packages | Build and validation packages |
| --- | --- | --- |
| Debian 13 / Ubuntu 26.04 | `fontconfig`, `libxkbcommon0`, `libc6`, `libglib2.0-bin` (`gio`, `gdbus`), `librsvg2-bin` (`rsvg-convert`), `fonts-cantarell` or `fonts-dejavu-core`, `dbus` | `build-essential`, `pkg-config`, `libxkbcommon-dev`, `xkb-data`, `desktop-file-utils`, `time` |
| Fedora 45 / RHEL family | `fontconfig`, `libxkbcommon`, `glib2` (`gio`, `gdbus`), `librsvg2-tools`, `abattis-cantarell-vf-fonts` or `dejavu-sans-fonts`, `dbus` | `gcc`, `pkgconf-pkg-config`, `libxkbcommon-devel`, `xkeyboard-config`, `desktop-file-utils` |
| Arch Linux | `fontconfig`, `libxkbcommon`, `glib2` (`gio`, `gdbus`), `librsvg`, `cantarell-fonts` or `ttf-dejavu`, `dbus` | `base-devel`, `pkgconf`, `desktop-file-utils` |
| openSUSE Tumbleweed | `fontconfig`, `libxkbcommon0`, `glib2-tools` (`gio`, `gdbus`), `rsvg-convert`, `cantarell-fonts` or `dejavu-fonts`, `dbus-1` | `gcc`, `pkgconf-pkg-config`, `libxkbcommon-devel`, `xkeyboard-config`, `desktop-file-utils` |

For terminal applications, your desktop may also need `xdg-terminal-exec`. For service setup without systemd, see [startup options](../packaging/init/README.md).

## Verify before installing

Each [release](https://github.com/kodejeet/lilt/releases) includes `install.sh`, the source, four portable archives, native packages and `SHA256SUMS`. The installer verifies the chosen archive before extraction. A checksum detects a changed file. It cannot authenticate a publisher who also controls the checksum.

To check a download yourself, put the asset and `SHA256SUMS` from the same release in a fresh directory. Confirm that the expected filename reports `OK` before using it.

```sh
sha256sum --ignore-missing -c SHA256SUMS
```

Bashka can inspect the script. Its review does not cover the compiled binaries.

```sh
curl -fsSL https://kodejeet.github.io/lilt/install | bashka
```

For a review without installation, use `bashka --check`. In a checkout, run `bashka --check < ./install.sh`. Running `./install.sh | bashka` installs Lilt first and sends the printed status messages to Bashka.

Alternatively, download the script and inspect it yourself. Run both blocks in the same shell.

```sh
script="$(mktemp)" &&
  curl -fsSL https://kodejeet.github.io/lilt/install -o "$script" &&
  less "$script"
```

If you approve what you read, run that same copy and remove it afterward.

```sh
bash "$script"
rm -f -- "$script"
```

The installer shows the compressed download size and the total bytes it will install. It reports an upgrade backup separately. To preview the file list and sizes without changing your installation, run the following command. It downloads and verifies a temporary copy.

```sh
curl -fsSL https://kodejeet.github.io/lilt/install | bash -s -- --dry-run
```

## Other methods

### Homebrew

Homebrew manages the build dependencies. Install from the [kodejeet tap](https://github.com/kodejeet/homebrew-tap).

```sh
brew tap kodejeet/tap
brew trust --formula kodejeet/tap/lilt  # Homebrew 7+
brew install kodejeet/tap/lilt
```

Run `lilt` to open the launcher. Use `command -v lilt` to get the path for your desktop shortcut. Remove it with `brew uninstall kodejeet/tap/lilt`.

### wget

Use wget in place of curl with the same runtime requirements.

```sh
wget -nv -O- https://kodejeet.github.io/lilt/install | bash
```

### Build from source

Install [stable Rust](https://rustup.rs/) and your distribution’s [build dependencies](#linux-distribution-packages). Use this option if you want to compile locally or your glibc predates 2.34. A failed binary download will never trigger a source build automatically.

```sh
curl -fsSL https://kodejeet.github.io/lilt/install | bash -s -- --from-source
```

Lilt defaults to three parallel Cargo jobs. On a low-memory machine, use `CARGO_BUILD_JOBS=1` before `bash` on the right side of the pipe.

### Build from a checkout

To build the current `main` with stable Rust, run the following commands.

```sh
git clone https://github.com/kodejeet/lilt.git
cd lilt
./install.sh --from-source
```

See [development and packaging](development.md) for optimized builds, Nix and native packages.

### NixOS

The public installer detects NixOS and uses `nix profile install` with the locked flake inside the verified source archive. This may build locally. To preview, append `-s -- --dry-run` after `bash`. To update, rerun the public installer. To remove Lilt, use `nix --extra-experimental-features "nix-command flakes" profile remove lilt`.

For a declarative setup, use `github:kodejeet/lilt/v0.1.0` as a flake input and select `packages.${system}.lilt`. Update your input and lock file through Nix. The standalone update, rollback and uninstall commands manage only per-user standalone installs.

## Updates and rollback

For a standalone install, including curl or wget, run these commands from any directory.

```sh
lilt --update --dry-run  # Check the latest release without installing it
lilt --update            # Verify and install it, keeping settings, theme and history
```

Lilt checks for updates only when asked. It reads the commit and SHA-256 from the [release manifest](https://kodejeet.github.io/lilt/latest) and verifies the matching binary archive. Use `lilt --update --from-source` to compile the same version locally. Older dispatchers may still compile their first update. Repeat the curl install command to skip that build. A running Lilt systemd user service restarts after an update. Restart a manually launched resident yourself.

Pass the original destination options for custom layouts. Older builds without `--update` can repeat the install command. To roll back a curl or wget installation, append `-s -- --rollback` after `bash`. See [Uninstall](#uninstall) for removal. For packaged installs, use your package manager, such as `brew upgrade kodejeet/tap/lilt` for Homebrew.

### Checkout and tarball options

Choose the operation you need in the checkout or unpacked portable tarball.

| Command | Operation |
| --- | --- |
| `./install.sh --check` | Inspect the session, installation and dependencies without writing. |
| `./install.sh --check --source target/portable` | Check a specific pair of binaries. |
| `./install.sh --dry-run` | Preview files, sizes and ownership checks. |
| `./install.sh` | Install under the default per-user prefix. |
| `./install.sh --prefix DIR` | Install under a custom prefix. Replace `DIR` with the destination. |
| `./install.sh --rollback` | Restore the previous installation while keeping configuration and history. |

### Installed files and backups

Lilt checks both executables for the correct architecture, dynamic loader, libc and symbol versions. It explains why it skips an incompatible or outdated build and shows which binaries it uses. A checkout builds from source if no suitable pair is available. Use `--source DIR` to require a particular pair. If that pair fails validation, installation stops.

The installer stages files before replacing them. A failed install restores previous files and removes new ones. Settings, the selected theme and SQLite history survive upgrades, rollback and ordinary removal.

The Breakout icon ships in eight PNG sizes (16, 24, 32, 48, 64, 96, 128 and 256 pixels). Upgrades retire old sizes after verifying their hashes. Rollback restores them. Your desktop looks up `local.lilt.Launcher` in the standard `hicolor` theme. A per-user install puts the files under `${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor/`. If you use a custom prefix, include its `share` directory in `XDG_DATA_DIRS` so the desktop can discover both the app and its icons.

The previous upgrade snapshot lives under `${XDG_STATE_HOME:-$HOME/.local/state}/lilt/install-backup`. Rollback requires the original destination paths and a matching checksum manifest. Legacy snapshots without that manifest are refused. Package-owned files, changed binaries and edited desktop entries are protected. Spaces in binary paths are supported. For `--with-service`, choose a binary directory without apostrophes because systemd rejects them in executable paths.

## Uninstall

Standalone removal runs offline. Choose **one** of the following.

| Command | Effect |
| --- | --- |
| `lilt --uninstall` | Remove Lilt and keep settings, theme, launch history and rollback backup. |
| `lilt --uninstall --purge --dry-run` | Preview the full removal without changing anything. |
| `lilt --uninstall --purge` | Remove Lilt and its managed data, including the default SQLite database and sidecar files. |

Lilt stops and disables its managed user service when needed. It lists the binaries, desktop entry, icons, optional startup files and user data it removed or retained. It protects changed executables, icons and startup files. Manual shortcuts, unrelated files and custom `LILT_HISTORY` paths are left alone. For a custom layout, pass the same destination options used at install time.

After ordinary removal the dispatcher is gone. To clear retained data later, run `./uninstall.sh --purge` from a checkout or use the public installer with `bash -s -- --uninstall --purge`. For older builds, `./uninstall.sh` or the command below performs ordinary removal.

```sh
curl -fsSL https://kodejeet.github.io/lilt/install | bash -s -- --uninstall
```

Use the original package manager to remove a system package or Homebrew installation. See [troubleshooting](troubleshooting.md) if a file ownership check blocks removal.
