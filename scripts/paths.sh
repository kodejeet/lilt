# Shared per-user locations. Source only from this repository's scripts.
: "${HOME:?HOME is required}"
data=${XDG_DATA_HOME:-$HOME/.local/share}
config=${XDG_CONFIG_HOME:-$HOME/.config}
binary=$HOME/.local/bin/lilt
desktop=$data/applications/local.lilt.Launcher.desktop
settings=$config/lilt/config
unit=$config/systemd/user/lilt.service

for path in "$binary" "$desktop" "$settings" "$unit"; do
    if [[ $path != /* || -L $path || ( -e $path && ! -f $path ) ]]; then
        printf 'Refusing unsafe path: %s\n' "$path" >&2
        exit 1
    fi
done

# The generated desktop entry records the installed binary's digest. Do
# not replace or remove an unrelated program sharing the short name.
check_ownership() {
    if [[ -f $desktop ]]; then
        grep -Eq '^X-Lilt-SHA256=[0-9a-f]{64}$' "$desktop" || {
            echo "Unmanaged desktop file: $desktop" >&2
            exit 1
        }
    fi
    if [[ -f $binary ]]; then
        digest=$(sha256sum < "$binary")
        if [[ ! -f $desktop ]] || ! grep -Fxq "X-Lilt-SHA256=${digest%% *}" "$desktop"; then
            echo "Unmanaged or modified binary: $binary" >&2
            exit 1
        fi
    fi
}
