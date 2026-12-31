# Changelog

All notable changes to Lilt are recorded here.

## [0.1.0 Beta](https://github.com/kodejeet/lilt/releases/tag/v0.1.0)

### Added

- Verified x86-64 and ARM64 downloads for glibc and musl, with installation sizes and an explicit `--from-source` option. The default source build allows three Cargo jobs.
- Standalone builds include SQLite. Native packages use system SQLite. Upgrades migrate the app icon from 13 sizes to eight and preserve the originals for rollback.

- SVG and SVGZ icon fallback for desktops without `rsvg-convert`, including COSMIC light and dark theme lookup. Failed vector conversions can use PNGs from an inherited theme.

- `--version` / `-V` flags on both `lilt` and `lilt-ui`.
- Standalone installations now support `lilt --update`, offline `lilt --uninstall` and `lilt --uninstall --purge`. Use `--dry-run` to preview either operation. Ordinary removal keeps settings, theme, history and the rollback backup.
- The [public installer](https://kodejeet.github.io/lilt/install) and updater use the same SHA-256-verified release assets.
- [Configuration](docs/usage.md#configuration) now supports `blur=auto|off|external` and separate dark and light opacity. Saving and reopening applies changes in both on-demand and resident mode. The legacy `external_blur` key still works. An explicit `blur` setting takes priority.
- Native `ubuntu-24.04-arm` (`aarch64`) build, test, and `--version` CI job.

### Changed

- Ctrl+S remembers your light or dark theme across launches.
- Cold starts overlap icon discovery with display setup and skip duplicate icon search paths.
- Midnight Glass dark theme (default) with `Ctrl+S` toggle to the warm cream light theme, native Wayland `ext_background_effect_v1` blur, and X11 `_KDE_NET_WM_BLUR_BEHIND_REGION` detection.
- Shortened the quick start and moved [installation](docs/installation.md), [shortcuts and settings](docs/usage.md) and [troubleshooting](docs/troubleshooting.md) into separate guides.
- Added contribution and security policies, dependency checks and CI measurements for search, activation, binary size and idle resources.
- Set `LILT_MAINTAINER` to `kodejeet <kodejeet@users.noreply.github.com>` and `LILT_HOMEPAGE` to `https://kodejeet.github.io/lilt/`.

### Known limitations

- Linux only (Wayland and X11); Windows and macOS are unsupported.
- No AT-SPI screen-reader tree, `text-input-v3`/IME composition windows, or HarfBuzz complex-script shaping.
- Minimal Alpine with the dynamic musl build requires `libgcc` for `libgcc_s.so.1`.
- On `dwm`, the default `Mod1+1..9` tag bindings intercept `Alt+1..9`.
- Testing a fresh login with the optional resident and a configured shortcut remains a manual check.
