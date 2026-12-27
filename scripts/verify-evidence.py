"""Validate matrix rows and their runner logs. No dependencies outside Python 3."""
from pathlib import Path
import re
import sys

# The release gate requires the directly testable targets. Derived distributions
# and optional experiments are never accepted as substitute evidence.
REQUIRED = {
    "distros": "ubuntu-22.04 ubuntu-24.04 ubuntu-26.04 debian-12 debian-13 fedora arch opensuse-tumbleweed opensuse-leap rocky-9 alma-9 linux-mint-22 alpine void-glibc void-musl",
    "wayland": "mutter kwin hyprland sway niri wayfire river labwc weston cosmic",
    "x11": "kwin_x11 gnome-xorg xfce xfce-nocmp cinnamon mate i3 openbox awesome bspwm dwm",
}
OPTIONAL = {"gentoo", "pop-os", "endeavouros", "fedora-silverblue", "nixos"}


def check_log(directory, kind, target, context):
    prefix = "distro" if kind == "distros" else kind
    path = directory / f"{prefix}-{target}.log"
    if path.is_symlink() or not path.is_file():
        raise ValueError("missing or linked log")
    lines = path.read_text(errors="replace").splitlines()
    if not lines or lines[0] != f"LILT_MATRIX={kind}/{target}" or lines[-1] != "LILT_EXIT=0":
        raise ValueError("empty, mismatched or incomplete log, or nonzero exit")
    if any(s.startswith(("LILT_MATRIX=", "LILT_EXIT=")) for s in lines[1:-1]):
        raise ValueError("multiple runs in log")

    def field(name, expected):
        values = [s.split("=", 1)[1] for s in lines if s.startswith(name + "=")]
        if len(values) != 1 or values[0] not in expected:
            raise ValueError(f"missing or invalid {name}")

    if kind == "distros":
        field("DISTRO_RESULT", {"PASS_FULL"})
        if target not in {"nixos", "fedora-silverblue"}:
            field("LIFECYCLE", {"PASS"})
        if sum(s.startswith("Usage: lilt ") for s in lines) < 2:
            raise ValueError("missing binary startup evidence")
    elif kind == "wayland":
        role = "xdg" if target in {"mutter", "weston"} else "layer"
        if context != role:
            raise ValueError(f"expected role {role}")
        field("AUTO_ROLE", {role})
        field("XDG_FALLBACK", {"PASS"})
        field("RESIDENT_PRESENT", {"PASS"})
        launches = {"Terminal"}
        if target in {"mutter", "kwin", "weston"}:
            launches.add("UNSUPPORTED")
        field("WTYPE_LAUNCH", launches)
        field("COMP_RESULT", {"PASS"})
    else:
        manager = {"gnome-xorg": "gnome-shell", "xfce": "xfwm4", "xfce-nocmp": "xfwm4",
                   "mate": "marco", "cinnamon": "muffin"}.get(target, target)
        active = [s[10:] for s in lines if s.startswith("WM_ACTIVE=")]
        if len(active) != 1 or active[0].split(" ")[0] != manager:
            raise ValueError("window manager missing or inactive")
        if target in {"xfce", "xfce-nocmp"}:
            mode = "on" if target == "xfce" else "off"
            if active[0] != f"xfwm4 --compositor={mode}":
                raise ValueError("wrong XFCE compositing mode")
        if not any(s.startswith(f"X11 integration passed ({active[0]}): ") for s in lines):
            raise ValueError("missing X11 completion")
        frames = [re.fullmatch(r"distinct_colors=(\d+) size=([1-9]\d*)x([1-9]\d*)", s)
                  for s in lines if s.startswith("distinct_colors=")]
        if not frames or any(m is None or int(m[1]) < 4 for m in frames):
            raise ValueError("missing rendering evidence")


def verify(directory, kind, partial):
    required = set(REQUIRED[kind].split())
    known = required | (OPTIONAL if kind == "distros" else set())
    column = "role" if kind == "wayland" else "image"
    lines = (directory / f"{kind}.tsv").read_text().splitlines()
    if not lines or lines[0] != f"id\tlabel\t{column}\tstatus\tdetails":
        raise ValueError("empty file or invalid header")
    if len(lines) < 2:
        raise ValueError("no data rows")
    passed = 0
    failed, incomplete, seen = [], [], set()
    for number, line in enumerate(lines[1:], 2):
        fields = line.split("\t")
        if len(fields) != 5 or not all(f.strip() for f in fields):
            failed.append(f"line {number}: expected five nonempty fields")
            continue
        target, _, context, status, _ = fields
        if target not in known or target in seen:
            failed.append(f"line {number}: unknown or duplicate target {target}")
            continue
        seen.add(target)
        if status == "PASS":
            try:
                check_log(directory, kind, target, context)
            except (OSError, ValueError) as exc:
                failed.append(f"{target}: {exc}")
            else:
                passed += 1
        elif partial and status in {"PARTIAL", "DERIVED", "BLOCKED", "SKIPPED"}:
            incomplete.append(f"{target}={status}")
        else:
            failed.append(f"{target}={status}")
    missing = sorted(required - seen)
    if missing:
        (incomplete if partial else failed).append("missing " + ", ".join(missing))
    if not passed and not failed:
        failed.append("no verified PASS rows")
    print(f"PASS={passed} INCOMPLETE={len(incomplete)} FAIL={len(failed)}",
          *failed, *incomplete, sep=" / ")
    return 1 if failed else 3 if incomplete else 0


if __name__ == "__main__":
    try:
        sys.exit(verify(Path(sys.argv[1]), sys.argv[2], sys.argv[3] == "1"))
    except (OSError, ValueError) as error:
        print(f"PASS=0 FAIL=1 / {error}")
        sys.exit(1)
