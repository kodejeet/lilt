# Alternative Resident Startup (Non-systemd & Immutable Systems)

Lilt works on demand without any background process. If you want warm
activation on systems without `systemd --user`, use one of the options below.
None of these are enabled automatically by installers or packages.

## 1. XDG Autostart (OpenRC, runit, XFCE, MATE, Cinnamon, KDE, GNOME, Labwc)

Install the optional autostart file with:

```sh
./install.sh --with-autostart
```

Or copy `packaging/autostart/local.lilt.Launcher.desktop` to
`~/.config/autostart/local.lilt.Launcher.desktop` and set `Exec=` to the full
path of `lilt-ui --resident` if it is not in your session `PATH`.

## 2. Compositor / Window Manager Startup

- **Sway:** `exec lilt-ui --resident`
- **Hyprland:** `exec-once = lilt-ui --resident`
- **Niri:** `spawn-at-startup "lilt-ui" "--resident"`
- **River:** `riverctl spawn "lilt-ui --resident"`
- **Labwc / Wayfire / Openbox:** add `lilt-ui --resident &` to `autostart`
- **i3:** `exec --no-startup-id lilt-ui --resident`
- **AwesomeWM / bspwm / dwm:** launch `lilt-ui --resident &` from `rc.lua`, `bspwmrc`, or `~/.xinitrc`

Ensure a D-Bus session bus is active (`dbus-run-session` or `dbus-launch`) so
the `lilt` dispatcher can activate the resident; without one, `lilt` falls
back automatically to launching `lilt-ui` on demand.

## 3. OpenRC (Alpine Linux, Gentoo)

Start `lilt-ui --resident` from your graphical session (`~/.xinitrc`, display
manager session script, or compositor autostart above) after `dbus-run-session`
sets `DBUS_SESSION_BUS_ADDRESS` and `WAYLAND_DISPLAY` / `DISPLAY`.

## 4. runit (Void Linux)

For a per-user `runsvdir` supervising graphical programs inside an active
session, create `~/.config/service/lilt/run` (`chmod +x`):

```sh
#!/bin/sh
exec lilt-ui --resident
```

Make sure the supervised environment exports `WAYLAND_DISPLAY` or `DISPLAY` and
`DBUS_SESSION_BUS_ADDRESS` (or run on demand via `lilt`).

## 5. Immutable Distributions (Fedora Silverblue, Kinoite, NixOS)

- **Fedora Silverblue / Atomic:** keep `/usr` untouched and install per-user
  with `./install.sh` (prefix `~/.local`), or layer via `rpm-ostree` only if
  desired. Flatpak exports under `~/.local/share/flatpak/exports/share` and
  `/var/lib/flatpak/exports/share` are discovered automatically.
- **NixOS:** use `flake.nix` (`nix profile install`, Home Manager, or
  `environment.systemPackages`) and `systemd.user.services` or XDG autostart
  pointing at `${pkgs.lilt}/bin/lilt-ui --resident`.
