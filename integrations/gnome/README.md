# Lilt Blur for GNOME Shell 50

Use this optional extension on GNOME Wayland to control the actual blur radius behind Lilt. It adds a Shell background effect only to windows with the application ID `local.lilt.Launcher`. It runs inside GNOME Shell, without a separate background process. The normal Lilt installer leaves your extensions alone.

If you prefer your existing Blur My Shell rule, skip this extension, use `blur=external` and adjust the radius in Blur My Shell. Otherwise, remove Lilt from that rule first so the two effects don't overlap.

## Install from the checkout

Run these commands at the repository root.

```sh
mkdir -p target
gnome-extensions pack --force --out-dir=target integrations/gnome/lilt-blur@kodejeet
gnome-extensions install target/lilt-blur@kodejeet.shell-extension.zip
```

After logging out and back in, run `gnome-extensions enable lilt-blur@kodejeet`. Set the following in `${XDG_CONFIG_HOME:-$HOME/.config}/lilt/config`.

```ini
blur=gnome
blur_radius=30
dark_opacity=52
light_opacity=66
```

Save and reopen the panel. Try `blur_radius=5` and `blur_radius=55` over a patterned background. Larger values blur more. The range is 1–100, with a default of 30. Opacity controls how much background shows through the panel. Switch themes with Ctrl+S.

To stop the effect, set `blur=off` or return to `blur=auto`. To remove the separately installed extension, run `gnome-extensions uninstall lilt-blur@kodejeet`. Lilt's uninstaller does not manage GNOME extensions.
