# Changelog

All notable changes to Lilt are recorded here. No tagged release or published binary artifacts exist yet.

## Unreleased (`0.1.0` pre-beta)

### Added
- `--version` / `-V` flags on both `lilt` and `lilt-ui`.
- `external_blur=true|false` option in `${XDG_CONFIG_HOME:-$HOME/.config}/lilt/config` for compositors or extensions that blur Lilt without advertising `ext_background_effect_v1` (`LILT_EXTERNAL_BLUR=1|0` overrides it).
- Minimal landing page under `site/` deployed via `.github/workflows/pages.yml` to https://kodejeet.github.io/lilt/, including the `/install` wrapper.
- Native `ubuntu-24.04-arm` (`aarch64`) build, test, and `--version` CI job.

### Changed
- Midnight Glass dark theme (default) with `Ctrl+S` toggle to the warm cream light theme, native Wayland `ext_background_effect_v1` blur, and X11 `_KDE_NET_WM_BLUR_BEHIND_REGION` detection.
- Moved **Per-user installation and Alt+Space** above **Compatibility** and below **Controls** in `README.md`, and unified install commands on `https://kodejeet.github.io/lilt/install`.
- Set `LILT_MAINTAINER` to `kodejeet <kodejeet@users.noreply.github.com>` and `LILT_HOMEPAGE` to `https://kodejeet.github.io/lilt/`.

### Known limitations
- Linux only (Wayland and X11); Windows and macOS are unsupported.
- No AT-SPI screen-reader tree, `text-input-v3`/IME composition windows, or HarfBuzz complex-script shaping.
- Minimal Alpine with the dynamic musl build requires `libgcc` for `libgcc_s.so.1`.
- On `dwm`, the default `Mod1+1..9` tag bindings intercept `Alt+1..9`.
- Full bare-metal logout/login and Hyprland desktop sessions remain manual checks.
