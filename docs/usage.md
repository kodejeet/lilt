# Using Lilt

[Shortcuts](#open-lilt) · [Controls](#controls) · [Configuration](#configuration) · [Resident mode](#resident-mode) · [Limitations](#limitations)

## Open Lilt

Run `lilt` in a graphical terminal. Bind that same command to **any available key combination** in your desktop or window manager. Alt+Space is only an example. Lilt has no global keyboard listener or hotkey setting. Bind the dispatcher, `lilt`, even when using resident mode.

If your desktop has a different PATH, use the absolute command printed by the installer or `command -v lilt`. If Alt+Space already opens a window menu or another launcher, choose another key or reassign it.

### GNOME

1. Go to **Settings → Keyboard → View and Customize Shortcuts → Custom Shortcuts**.
2. Add **Lilt** and the command above. Quote paths containing spaces.
3. Assign your preferred keys. To free Alt+Space, check **Windows → Activate the window menu**.

On GNOME, Mutter controls final placement and focus. See [Wayland window management](engineering.md#window-management).

### Plasma, Sway, Hyprland and Niri

| Desktop or config | Alt+Space binding |
| --- | --- |
| KDE Plasma | In System Settings → Keyboard → Shortcuts, add a command for the installed `lilt` executable and assign Alt+Space. |
| Sway config | `bindsym Mod1+space exec lilt` |
| [Hyprland Lua](https://wiki.hypr.land/configuring/core/binds/) | `hl.bind("ALT + SPACE", hl.dsp.exec_cmd("lilt"))` |
| Hyprland legacy `hyprland.conf` | `bind = ALT, SPACE, exec, lilt` |
| [Niri config.kdl](https://niri-wm.github.io/niri/Configuration%3A-Key-Bindings.html) | In the existing `binds { … }` block, add the line printed by the installer. For example, use `Alt+Space { spawn "/home/alex/.local/bin/lilt"; }` with your own path. |

Layer Shell requests a centered overlay with keyboard focus while visible. Its namespace is `lilt`. It reserves no desktop space. **Esc** dismisses it even if clicking outside leaves keyboard focus on the overlay.

Set `LILT_WAYLAND_SHELL=xdg` for a regular window or `LILT_WAYLAND_SHELL=layer` to require Layer Shell. The default is `auto`. Set the variable on the UI process at startup. If using a resident, set it in the resident’s environment and restart that process. A shortcut cannot change the running resident’s backend.

### X11

Use your window manager's shortcut settings. Here are two examples for Alt+Space.

- In i3 use `bindsym Mod1+space exec --no-startup-id lilt`.
- In Openbox add `<keybind key="A-space"><action name="Execute"><command>lilt</command></action></keybind>` to the keyboard section of `rc.xml`.

By default (`LILT_BACKEND=auto`), Lilt prefers native Wayland when available and falls back to X11. Force a backend with `LILT_BACKEND=x11` or `LILT_BACKEND=wayland`. On X11, scale is read from `LILT_SCALE`, `GDK_SCALE`, `QT_SCALE_FACTOR`, or root `RESOURCE_MANAGER` `Xft.dpi`.

## Controls

In-panel controls are fixed. Type an app name or abbreviation. Exact matches come first. Lilt uses the frequency and recency of successful launches to break ties. With an empty query, you see your most used apps. Lilt keeps no query history.

| Action | Shortcut |
| --- | --- |
| Move through results | **↑** / **↓** or **Ctrl+K** / **Ctrl+J** |
| Launch the selected app | **Enter** or left-click |
| Launch a visible result by position | **Alt+1** through **Alt+8** (visible rows only) |
| Launch the last visible result | **Alt+0** |
| Select all or paste | **Ctrl+A** or **Ctrl+V** |
| Delete the previous word | **Ctrl+Backspace** or **Ctrl+W** |
| Clear the query | **Ctrl+U** |
| Switch dark and light mode (remembered across launches) | **Ctrl+S** |
| Dismiss | **Esc** or move focus away |

Top-row and keypad digits work. Unavailable slots and repeated launch keys are ignored. Hover to select a result. Right-click, middle-click and scrolling are ignored. See [input and accessibility limits](engineering.md#accessibility-pointer-and-text-limitations).

## Configuration

Edit `${XDG_CONFIG_HOME:-$HOME/.config}/lilt/config`, save, then close and reopen Lilt. This works in resident mode too. The [commented example](../packaging/config) lists the portable settings. A bad line produces a warning and leaves the other settings intact.

```ini
results=7
blur=auto
dark_opacity=52
light_opacity=66
```

| Setting | Accepted values and behavior |
| --- | --- |
| `results` | `6`, `7` (default) or `8` visible apps. |
| `blur` | `auto` requests blur from the desktop and falls back to a nearly opaque panel. `off` skips blur. `external` makes the panel translucent for an existing desktop blur rule. |
| `dark_opacity`, `light_opacity` | Whole percentages from `1` to `100`. Lower values reveal more of the background. These apply only to the glass panel. |

Adjust blur strength in your desktop's settings. With `blur=external`, the background stays sharp unless a rule blurs `local.lilt.Launcher`. See [optional desktop integration](../integrations/gnome/README.md) for a GNOME example.

The two built-in themes are dark and light. Ctrl+S saves your selection separately from the config file. See [state and privacy](../ARCHITECTURE.md#state-and-privacy).

## Resident mode

By default the UI exits after dismissal or launch. For warm opens, run `lilt --resident` in a terminal and leave it running. Use `lilt` as usual to open the panel. Press Ctrl+C in the resident terminal to stop it.

For login startup with systemd, install the optional unit and enable it explicitly. From a checkout or portable tarball, replace the first line below with `./install.sh --with-service`.

```sh
curl -fsSL https://kodejeet.github.io/lilt/install | bash -s -- --with-service
systemctl --user daemon-reload
systemctl --user enable --now lilt.service
systemctl --user status lilt.service
```

Return to on-demand use with `systemctl --user disable --now lilt.service`. The [startup guide](../packaging/init/README.md) covers non-systemd sessions. For missing apps or display settings, see [troubleshooting](troubleshooting.md).

## Limitations

- Global shortcuts and window focus are controlled by your desktop. Some window managers reserve Alt+digits. Esc dismisses the panel even if the compositor keeps focus on it.
- Lilt supports text input, dead keys, compose and font fallback. Full IME composition, complex-script shaping and an AT-SPI screen reader tree are still missing.
- Blur depends on compositor support. Without it, automatic mode uses a nearly opaque panel.
- Lilt currently targets Linux and has no plugin system. See [engineering notes](engineering.md#accessibility-pointer-and-text-limitations) for details.
