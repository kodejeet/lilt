# Shared per-user locations. Source only from this repository's scripts.
: "${HOME:?HOME is required}"
data=${XDG_DATA_HOME:-$HOME/.local/share}
config=${XDG_CONFIG_HOME:-$HOME/.config}
binary=$HOME/.local/bin/lilt
ui_binary=$HOME/.local/bin/lilt-ui
desktop=$data/applications/local.lilt.Launcher.desktop
settings=$config/lilt/config
unit=$config/systemd/user/lilt.service

for path in "$binary" "$ui_binary" "$desktop" "$settings" "$unit"; do
    if [[ $path != /* || -L $path || ( -e $path && ! -f $path ) ]]; then
        printf 'Refusing unsafe path: %s\n' "$path" >&2
        exit 1
    fi
done

# Compare installed files by digest so the scripts only require sha256sum
# (already needed for ownership checks), not diffutils' cmp.
same_contents() {
    [[ $(sha256sum < "$1") == "$(sha256sum < "$2")" ]]
}

# The generated desktop entry records both installed binaries' digests. Do
# not replace or remove unrelated programs sharing the short names.
check_ownership() {
    if [[ -f $desktop ]]; then
        grep -Eq '^X-Lilt-SHA256=[0-9a-f]{64}$' "$desktop" || {
            echo "Unmanaged desktop file: $desktop" >&2
            exit 1
        }
        if [[ -f $ui_binary ]]; then
            grep -Eq '^X-Lilt-UI-SHA256=[0-9a-f]{64}$' "$desktop" || {
                echo "Unmanaged or modified UI binary: $ui_binary" >&2
                exit 1
            }
        fi
    fi
    if [[ -f $binary ]]; then
        digest=$(sha256sum < "$binary")
        if [[ ! -f $desktop ]] || ! grep -Fxq "X-Lilt-SHA256=${digest%% *}" "$desktop"; then
            echo "Unmanaged or modified binary: $binary" >&2
            exit 1
        fi
    fi
    if [[ -f $ui_binary ]]; then
        digest=$(sha256sum < "$ui_binary")
        if [[ ! -f $desktop ]] || ! grep -Fxq "X-Lilt-UI-SHA256=${digest%% *}" "$desktop"; then
            echo "Unmanaged or modified UI binary: $ui_binary" >&2
            exit 1
        fi
    fi
}
