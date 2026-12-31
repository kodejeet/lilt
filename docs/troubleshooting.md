# Troubleshooting Lilt

## Reproduce the problem

Open a terminal inside the affected graphical session. For the standalone install, run the following commands.

```sh
command -v lilt
lilt --version
printf 'Desktop=%s Session=%s\n' "$XDG_CURRENT_DESKTOP" "$XDG_SESSION_TYPE"
lilt
```

If `lilt` opens here, compare it with your [desktop shortcut](usage.md#open-lilt). The launcher runs on demand by default. No resident or service is required.

To inspect the installation without launching or rebuilding, run `./install.sh --check` in a checkout or use the public installer. Repeat any custom destination options after `--check`.

```sh
curl -fsSL https://kodejeet.github.io/lilt/install | bash -s -- --check
```

## The shortcut does nothing

- If `command -v lilt` prints nothing, check your PATH. Use the absolute dispatcher path printed by the installer in the shortcut. A desktop session may have a different PATH from a terminal.
- Make sure the desktop actually runs that command. A window menu, KRunner or another launcher might own Alt+Space. Try another free combination.
- Focus and placement depend on the compositor. On Wayland try `LILT_WAYLAND_SHELL=xdg lilt`. If both display servers are available, compare `LILT_BACKEND=wayland lilt` and `LILT_BACKEND=x11 lilt`. Stop a resident first because it keeps its startup environment.
- Check `pgrep -a lilt-ui`. A second one-shot invocation may be ignored while a panel is already open.

## A resident misses applications or the display

Check `systemctl --user status lilt.service` and `journalctl --user -u lilt.service` for a managed service. For other startup methods check the desktop's autostart logs. Compare the session's display and XDG paths with the service environment.

```sh
systemctl --user show-environment | grep -E '^(DISPLAY|WAYLAND_DISPLAY|XDG_CURRENT_DESKTOP|XDG_DATA_DIRS|XDG_DATA_HOME)='
```

A new login may be needed after changing Flatpak integration. Test [on-demand operation](usage.md#resident-mode) separately. A missing user service and empty journal are normal in that mode.

## An app appears but fails to launch

Check the terminal message. Lilt rechecks the selected desktop entry and may reject one that changed or disappeared. Reopen the panel to refresh it.

Install the [GLib utilities](installation.md#linux-distribution-packages) for `gio launch` and `gdbus`. If GIO is unavailable, Lilt has a direct `Exec` fallback. For `Terminal=true` entries check your desktop's terminal helper. The direct fallback tries `xdg-terminal-exec` and then `$TERMINAL -e`.

## Missing or stale icons

Lilt looks up the session icon theme and inherited themes, then `hicolor`. Missing, oversized or invalid icons can appear as placeholders. Reopen the panel after updating an application. Check its desktop file's `Icon=` value and try `LILT_ICON_THEME=hicolor lilt` with no resident running.

Lilt supports SVG and SVGZ without an external converter. For artwork using embedded images or text, try `rsvg-convert`. See [package names](installation.md#linux-distribution-packages). For a report, include the affected icon name, theme, desktop and whether other apps render correctly.

## Text, paste or scaling problems

- Verify that a supported font is installed. Use `LILT_FONT` with a readable path to test a specific font. Some scripts require shaping beyond Lilt's [current capabilities](usage.md#limitations).
- Ctrl+V needs a clipboard owner offering compatible text. On Wayland the compositor must support clipboard access. Invalid UTF-8 or data larger than 64 KiB is rejected.
- On Wayland fractional scaling depends on compositor protocols. On X11 check scale variables and Xft DPI. See [backend settings](usage.md#x11).

## Ranking looks wrong

A successful launch updates local history. Exact matches keep priority. Canceled launches and failures do not count. A missing, unwritable or corrupt history file does not block launching. Use `LILT_HISTORY` with a separate test file to isolate a problem without losing your [saved data](../ARCHITECTURE.md#state-and-privacy).

## Removal is refused

Check the path in the error. Lilt protects modified files, custom startup entries and package-managed installations. Back up any deliberate changes and use the original installer or package manager. See [uninstall options](installation.md#uninstall).

## Still stuck?

[Report a bug](https://github.com/kodejeet/lilt/issues/new?template=bug_report.yml) with your distribution, desktop or window manager, session type, install method and the difference between a shortcut and a direct launch. Share only redacted, relevant lines. Keep private paths, session credentials and application history out of issues. Follow the [security policy](../SECURITY.md) for sensitive reports.
