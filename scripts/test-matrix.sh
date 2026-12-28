#!/usr/bin/env bash
# Exercise the real release dispatcher and resident in a private headless
# GNOME Shell Wayland session across mixed-DPI multi-monitor placement,
# monitor hotplug, runtime scale changes, overview, workspace switching,
# Alt+Tab, fullscreen windows, lock screen, rapid Alt+Space and immediate
# reopen after launch. The test never touches the live session.
set -euo pipefail
cd -- "$(dirname -- "$0")/.."
export LC_ALL=C
unset XDG_ACTIVATION_TOKEN

for tool in dbus-run-session gnome-shell gsettings glib-compile-schemas \
    gdbus gio python3 timeout; do
    command -v "$tool" >/dev/null || {
        echo "Wayland session matrix test requires $tool" >&2
        exit 2
    }
done
python3 -c 'import gi; gi.require_version("Gio", "2.0"); gi.require_version("Gtk", "3.0"); from gi.repository import Gio, GLib, Gtk' || {
    echo "Wayland session matrix test requires python3-gi with Gio and Gtk 3" >&2
    exit 2
}

ui=${LILT_MATRIX_UI:-$PWD/target/release/lilt-ui}
dispatch=${LILT_MATRIX_DISPATCH:-$PWD/target/release/lilt}
for bin in "$ui" "$dispatch"; do
    [[ -x $bin ]] || {
        echo "Wayland session matrix test needs release binaries (missing $bin); run ./scripts/release.sh first" >&2
        exit 2
    }
done

shell_version=$(gnome-shell --version | awk '{print $3}')
shell_major=${shell_version%%.*}
[[ $shell_major =~ ^[0-9]+$ ]] || {
    echo "could not determine GNOME Shell major version from: $(gnome-shell --version)" >&2
    exit 2
}

root=$(mktemp -d "${TMPDIR:-/tmp}/lilt-matrix.XXXXXX")
cleanup() { rm -rf -- "$root"; }
trap cleanup EXIT
mkdir -p "$root/run" "$root/config" "$root/cache" "$root/data/applications" \
    "$root/empty" "$root/ctl" "$root/schema" \
    "$root/data/gnome-shell/extensions/liltmatrix@local/schemas"
chmod 700 "$root/run"
host_data_dirs=${XDG_DATA_DIRS:-/usr/local/share:/usr/share}

# A private catalog: eight fixture applications, no host desktop entries.
for name in Editor Terminal Files Weather Calculator Settings Music Videos; do
    printf '[Desktop Entry]\nType=Application\nName=%s\nExec=/bin/true\n' "$name" \
        > "$root/data/applications/$name.desktop"
done
# Only require a token when testing a compositor that grants one. Record
# delivery at the launched application, without storing the token itself.
if [[ ${LILT_MATRIX_REQUIRE_TOKEN:-} == 1 ]]; then
    cat > "$root/check-token.sh" <<'EOF'
test -n "$XDG_ACTIVATION_TOKEN" && : > "$LILT_MATRIX_CTL/token-received"
EOF
    printf '[Desktop Entry]\nType=Application\nName=Editor\nExec=/bin/sh "%s/check-token.sh"\n' "$root" \
        > "$root/data/applications/Editor.desktop"
fi
cat > "$root/schema/org.gnome.shell.extensions.liltmatrix.gschema.xml" <<'LILT_SCHEMA_XML'
<?xml version="1.0" encoding="UTF-8"?>
<schemalist>
  <schema id="org.gnome.shell.extensions.liltmatrix" path="/org/gnome/shell/extensions/liltmatrix/">
    <key name="toggle-lilt" type="as">
      <default>['&lt;Alt&gt;space']</default>
      <summary>Open or focus Lilt</summary>
    </key>
  </schema>
</schemalist>
LILT_SCHEMA_XML
glib-compile-schemas --strict "$root/schema"
cp "$root/schema/gschemas.compiled" "$root/data/gnome-shell/extensions/liltmatrix@local/schemas/gschemas.compiled"
cat > "$root/data/gnome-shell/extensions/liltmatrix@local/metadata.json" <<EOF
{"uuid":"liltmatrix@local","name":"Lilt Matrix Controller","description":"Private controller for scripts/test-matrix.sh","shell-version":["$shell_major"],"version":1,"settings-schema":"org.gnome.shell.extensions.liltmatrix","session-modes":["user","unlock-dialog"]}
EOF
cat > "$root/data/gnome-shell/extensions/liltmatrix@local/extension.js" <<'LILT_EXTENSION_JS'
import {Extension} from "resource:///org/gnome/shell/extensions/extension.js";
import * as Main from "resource:///org/gnome/shell/ui/main.js";
import Meta from "gi://Meta";
import Shell from "gi://Shell";
import GLib from "gi://GLib";
import Gio from "gi://Gio";

const decoder = new TextDecoder();
const encoder = new TextEncoder();

function read(path) {
  try {
    const [ok, bytes] = GLib.file_get_contents(path);
    if (ok) return decoder.decode(bytes);
  } catch (_) {}
  return null;
}

function write(path, text) {
  try {
    GLib.file_set_contents(path, encoder.encode(text));
  } catch (e) {
    console.log("LILTMATRIX write error " + e);
  }
}

function winInfo(w) {
  if (!w) return null;
  const r = w.get_frame_rect();
  let appId = null, sandbox = null, bufferRect = null, pid = null, workspace = null;
  try { appId = w.get_gtk_application_id(); } catch (_) {}
  try { sandbox = w.get_sandboxed_app_id(); } catch (_) {}
  try { pid = w.get_pid(); } catch (_) {}
  try {
    const b = w.get_buffer_rect();
    bufferRect = [b.x, b.y, b.width, b.height];
  } catch (_) {}
  try {
    const ws = w.get_workspace();
    if (ws) workspace = ws.index();
  } catch (_) {}
  return {
    id: w.get_id(),
    title: w.get_title(),
    wm_class: w.get_wm_class(),
    app_id: appId,
    sandbox_app_id: sandbox,
    pid,
    workspace,
    fullscreen: w.is_fullscreen(),
    minimized: w.minimized,
    monitor: w.get_monitor(),
    rect: [r.x, r.y, r.width, r.height],
    buffer_rect: bufferRect,
    layer: w.get_layer(),
    user_time: w.get_user_time(),
  };
}

function windows() {
  return global.get_window_actors()
    .map(a => a.meta_window)
    .filter(w => w && !w.is_override_redirect())
    .map(winInfo);
}

function findWindow(arg) {
  const ws = global.get_window_actors().map(a => a.meta_window).filter(Boolean);
  const byId = ws.find(w => String(w.get_id()) === arg);
  if (byId) return byId;
  return ws.find(w => w.get_title() === arg || w.get_wm_class() === arg) || null;
}

function state() {
  const focus = global.display.focus_window;
  let monitors = [];
  try {
    for (let i = 0; i < global.display.get_n_monitors(); i++) {
      const g = global.display.get_monitor_geometry(i);
      const s = global.display.get_monitor_scale(i);
      monitors.push({index: i, geometry: [g.x, g.y, g.width, g.height], scale: s});
    }
  } catch (e) {
    monitors = ["error " + e];
  }
  const ws = global.workspace_manager;
  let locked = false, sessionMode = null;
  try { locked = Main.screenShield.locked; } catch (_) {}
  try { sessionMode = Main.sessionMode.currentMode; } catch (_) {}
  return JSON.stringify({
    overview: Main.overview.visible,
    shortcuts_ready: Main.actionMode === Shell.ActionMode.NORMAL,
    workspace: ws.get_active_workspace_index(),
    n_workspaces: ws.get_n_workspaces(),
    focus: winInfo(focus),
    windows: windows(),
    locked,
    session_mode: sessionMode,
    monitors,
    focus_app: global.display.focus_app ? global.display.focus_app.get_id() : null,
    focus_window_id: global.display.focus_window ? global.display.focus_window.get_id() : null,
  });
}

export default class LiltMatrixExtension extends Extension {
  enable() {
    this._ctl = GLib.getenv("LILT_MATRIX_CTL");
    this._last = "";
    this._settings = this.getSettings();
    this._spawns = [];
    Main.wm.addKeybinding(
      "toggle-lilt",
      this._settings,
      Meta.KeyBindingFlags.NONE,
      Shell.ActionMode.NORMAL | Shell.ActionMode.OVERVIEW,
      () => this._spawnDispatcher()
    );
    this._timer = GLib.timeout_add(GLib.PRIORITY_DEFAULT, 15, () => {
      const text = read(this._ctl + "/cmd");
      if (!text) return GLib.SOURCE_CONTINUE;
      const cmd = text.trim();
      if (!cmd) return GLib.SOURCE_CONTINUE;
      const [id, ...rest] = cmd.split(" ");
      if (id === this._last) return GLib.SOURCE_CONTINUE;
      this._last = id;
      let result = "ok";
      try { result = this._run(rest.join(" ")); } catch (e) { result = "error: " + e; }
      write(this._ctl + "/ack", JSON.stringify({id, result}));
      return GLib.SOURCE_CONTINUE;
    });
    write(this._ctl + "/ready", JSON.stringify({ctl: this._ctl, schema: this._settings.schema_id}));
    console.log("LILTMATRIX enabled ctl=" + this._ctl);
  }

  disable() {
    if (this._timer) GLib.source_remove(this._timer);
    try { Main.wm.removeKeybinding("toggle-lilt"); } catch (_) {}
    this._timer = 0;
    console.log("LILTMATRIX disabled");
  }

  _spawnDispatcher() {
    try {
      const bin = GLib.getenv("LILT_MATRIX_BIN");
      const idx = this._spawns.length;
      this._spawns.push({idx, state: "running"});
      const proc = Gio.Subprocess.new([bin], Gio.SubprocessFlags.NONE);
      proc.wait_async(null, (p, res) => {
        try {
          p.wait_finish(res);
          this._spawns[idx] = {idx, state: "exit", status: p.get_exit_status()};
        } catch (e) {
          this._spawns[idx] = {idx, state: "error", error: String(e)};
        }
        write(this._ctl + "/spawns", JSON.stringify(this._spawns));
      });
      write(this._ctl + "/spawns", JSON.stringify(this._spawns));
      return "spawned";
    } catch (e) {
      write(this._ctl + "/spawns", JSON.stringify({error: String(e)}));
      return "spawn error: " + e;
    }
  }

  _run(text) {
    const [verb, ...args] = text.split(/\s+/);
    const arg = args.join(" ");
    switch (verb) {
      case "state": return state();
      case "dispatch": return this._spawnDispatcher();
      case "overview": {
        if (arg === "on") Main.overview.show();
        else if (arg === "off") Main.overview.hide();
        else Main.overview.toggle();
        return "ok";
      }
      case "add_workspace": {
        global.workspace_manager.append_new_workspace(false, global.get_current_time());
        return String(global.workspace_manager.get_n_workspaces());
      }
      case "workspace": {
        const ws = global.workspace_manager.get_workspace_by_index(Number(arg));
        if (!ws) return "missing workspace " + arg;
        ws.activate(global.get_current_time());
        return "ok";
      }
      case "lock": {
        Main.screenShield.lock(true);
        return "locking";
      }
      case "unlock": {
        Main.screenShield.deactivate(false);
        return "unlocking";
      }
      case "fullscreen": {
        const w = findWindow(arg);
        if (!w) return "missing window " + arg;
        w.make_fullscreen();
        return "fullscreen " + w.get_id();
      }
      case "unfullscreen": {
        const w = findWindow(arg);
        if (!w) return "missing window " + arg;
        w.unmake_fullscreen();
        return "unfullscreen " + w.get_id();
      }
      case "focus": {
        const w = findWindow(arg);
        if (!w) return "missing window " + arg;
        w.activate(global.get_current_time());
        return "activated " + w.get_id();
      }
      case "move_monitor": {
        const parts = arg.split(/\s+/);
        const index = Number(parts.pop());
        const title = parts.join(" ");
        const w = findWindow(title);
        if (!w) return "missing window " + title;
        w.move_to_monitor(index);
        return "moved " + w.get_id();
      }
      case "spawns": return JSON.stringify(this._spawns);
      default: return "unknown " + verb;
    }
  }
}
LILT_EXTENSION_JS
cat > "$root/other.py" <<'LILT_OTHER_PY'
import sys

import gi
gi.require_version('Gtk', '3.0')
from gi.repository import Gtk

title = sys.argv[1] if len(sys.argv) > 1 else 'Lilt Matrix Other'
window = Gtk.Window(title=title)
window.set_default_size(420, 260)
label = Gtk.Label(label=title)
window.add(label)
window.connect('destroy', Gtk.main_quit)
window.show_all()
print('other-ready', flush=True)
Gtk.main()
LILT_OTHER_PY
cat > "$root/driver.py" <<'LILT_DRIVER_PY'
#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Drive the private headless GNOME Shell session matrix for Lilt."""
import json
import os
import select
import sqlite3
import subprocess
import sys
import time

import gi
gi.require_version('Gio', '2.0')
from gi.repository import Gio, GLib

ROOT = sys.argv[1]
UI = sys.argv[2]
DISPATCH = sys.argv[3]
RESIDENT_PID = int(sys.argv[4])
HOST_DATA_DIRS = sys.argv[5] if len(sys.argv) > 5 else '/usr/local/share:/usr/share'
CTL = os.path.join(ROOT, 'ctl')
HISTORY = os.environ['LILT_HISTORY']

WIDTH = 460
H_BASE = 293
H_EMPTY = 115
H_ONE = 101

bus = Gio.bus_get_sync(Gio.BusType.SESSION, None)
cmd_seq = 0
presentations = 0
dismissals = 0
other_proc = None
rdp_path = None
RD = 'org.gnome.Mutter.RemoteDesktop.Session'


def dbus_call(dest, path, iface, method, params=None, timeout=5000):
    return bus.call_sync(
        dest, path, iface, method, params, None,
        Gio.DBusCallFlags.NONE, timeout, None,
    ).unpack()


def cmd(text, timeout=5.0):
    global cmd_seq
    cmd_seq += 1
    cid = 'd{}-{}'.format(os.getpid(), cmd_seq)
    tmp = os.path.join(CTL, 'cmd.tmp')
    with open(tmp, 'w') as handle:
        handle.write(cid + ' ' + text)
    os.replace(tmp, os.path.join(CTL, 'cmd'))
    deadline = time.monotonic() + timeout
    ack_path = os.path.join(CTL, 'ack')
    while time.monotonic() < deadline:
        try:
            with open(ack_path) as handle:
                ack = json.load(handle)
            if ack.get('id') == cid:
                return ack.get('result')
        except (FileNotFoundError, json.JSONDecodeError, OSError):
            pass
        time.sleep(0.01)
    raise RuntimeError('controller did not acknowledge {!r}'.format(text))


def state():
    raw = cmd('state')
    try:
        return json.loads(raw)
    except Exception:
        raise RuntimeError('invalid controller state: {!r}'.format(raw))


def spawns():
    raw = cmd('spawns')
    try:
        return json.loads(raw)
    except Exception:
        raise RuntimeError('invalid controller spawns: {!r}'.format(raw))


def wait_for(fn, what, timeout=5.0):
    deadline = time.monotonic() + timeout
    last = None
    while time.monotonic() < deadline:
        try:
            last = fn()
            if last:
                return last
        except Exception as exc:
            last = exc
        time.sleep(0.025)
    raise RuntimeError('timed out waiting for {}: {!r}'.format(what, last))


def resident_alive():
    try:
        os.kill(RESIDENT_PID, 0)
        with open('/proc/{}/stat'.format(RESIDENT_PID)) as handle:
            stat = handle.read().split(') ', 1)[1].split()[0]
    except (ProcessLookupError, FileNotFoundError):
        raise RuntimeError('resident exited unexpectedly')
    if stat == 'Z':
        raise RuntimeError('resident became a zombie')


def memfd_count():
    try:
        with open('/proc/{}/maps'.format(RESIDENT_PID)) as handle:
            return sum(1 for line in handle if 'memfd:' in line)
    except FileNotFoundError:
        raise RuntimeError('resident exited unexpectedly')


def lilt_windows():
    return [w for w in state().get('windows', []) if w and w.get('title') == 'Lilt']


def lilt_window():
    windows = lilt_windows()
    return windows[0] if windows else None


def other_window(title='Lilt Matrix Other'):
    windows = [w for w in state().get('windows', []) if w and w.get('title') == title]
    return windows[0] if windows else None


def focus_is_lilt():
    focus = state().get('focus')
    return bool(focus and focus.get('title') == 'Lilt')


def focus_is(title):
    focus = state().get('focus')
    return bool(focus and focus.get('title') == title)


def monitor_for(s, window):
    monitor = next((m for m in s.get('monitors', []) if m.get('index') == window.get('monitor')), None)
    if monitor is None:
        raise RuntimeError('window monitor missing from state: {!r}'.format(window))
    return monitor


def check_in_monitor(window, s):
    monitor = monitor_for(s, window)
    g = monitor['geometry']
    r = window.get('rect') or [0, 0, 0, 0]
    if not (r[0] >= g[0] and r[1] >= g[1] and
            r[0] + r[2] <= g[0] + g[2] and
            r[1] + r[3] <= g[1] + g[3]):
        raise RuntimeError('window rect {} outside monitor {}'.format(r, monitor))
    return monitor


def wait_visible(expected_height=H_BASE, expect_monitor=None, expect_id=None, what='presentation'):
    def check():
        s = state()
        windows = [w for w in s.get('windows', []) if w and w.get('title') == 'Lilt']
        if len(windows) != 1:
            return None
        w = windows[0]
        if expect_id is not None and w.get('id') != expect_id:
            return None
        r = w.get('rect') or [0, 0, 0, 0]
        if r[2] != WIDTH or r[3] != expected_height:
            return None
        focus = s.get('focus')
        if not (focus and focus.get('id') == w.get('id') and focus.get('title') == 'Lilt'):
            return None
        if expect_monitor is not None and w.get('monitor') != expect_monitor:
            return None
        if memfd_count() < 1:
            return None
        return (s, w)

    return wait_for(check, what, 5.0)


def wait_hidden(label):
    global dismissals

    def check():
        s = state()
        if any(w and w.get('title') == 'Lilt' for w in s.get('windows', [])):
            return None
        if memfd_count() != 0:
            return None
        focus = s.get('focus')
        if focus and focus.get('title') == 'Lilt':
            return None
        return True

    wait_for(check, '{} hidden and unmapped'.format(label), 5.0)
    resident_alive()
    dismissals += 1
    print('[{}] hidden memfd=0'.format(label), flush=True)


def open_fresh(label, expect_monitor=None):
    global presentations
    s = state()
    if s.get('overview'):
        raise RuntimeError('overview was active before {}'.format(label))
    alt_space()
    s, w = wait_visible(H_BASE, expect_monitor, None, '{} fresh presentation'.format(label))
    monitor = check_in_monitor(w, s)
    presentations += 1
    print('[{}] opened monitor={} scale={} rect={} memfd={}'.format(
        label, w['monitor'], monitor['scale'], w['rect'], memfd_count()), flush=True)
    return s, w


def filter_visible(label, text='zzzz', expect_height=H_EMPTY):
    type_text(text)
    s, w = wait_visible(expect_height, None, None, '{} filtered height {}'.format(label, expect_height))
    check_in_monitor(w, s)
    print('[{}] filtered text={!r} rect={} memfd={}'.format(
        label, text, w['rect'], memfd_count()), flush=True)
    return s, w


def filter_and_dismiss(label, text='zzzz', expect_height=H_EMPTY):
    filter_visible(label, text, expect_height)
    tap_keysym(0xff1b)
    wait_hidden(label)


# RemoteDesktop input injection
def keycode(code, press, pause=0.01):
    dbus_call('org.gnome.Mutter.RemoteDesktop', rdp_path, RD,
              'NotifyKeyboardKeycode', GLib.Variant('(ub)', (code, press)))
    time.sleep(pause)


def keysym(sym, press, pause=0.01):
    dbus_call('org.gnome.Mutter.RemoteDesktop', rdp_path, RD,
              'NotifyKeyboardKeysym', GLib.Variant('(ub)', (sym, press)))
    time.sleep(pause)


def tap_keysym(sym):
    keysym(sym, True)
    keysym(sym, False)


def type_text(text):
    for ch in text:
        tap_keysym(ord(ch))


def alt_space(pause=0.01):
    keycode(56, True, pause)
    keycode(57, True, pause)
    keycode(57, False, pause)
    keycode(56, False, pause)


def alt_tab():
    keycode(56, True, 0.03)
    keycode(15, True, 0.03)
    keycode(15, False, 0.03)
    time.sleep(0.15)
    keycode(56, False, 0.03)


def pointer_move(dx, dy):
    dbus_call('org.gnome.Mutter.RemoteDesktop', rdp_path, RD,
              'NotifyPointerMotionRelative', GLib.Variant('(dd)', (dx, dy)))
    time.sleep(0.18)


def pointer_left():
    pointer_move(-6000, 0)


def pointer_right():
    pointer_move(6000, 0)


# GNOME DisplayConfig layout changes
def display_state():
    return dbus_call('org.gnome.Mutter.DisplayConfig',
                     '/org/gnome/Mutter/DisplayConfig',
                     'org.gnome.Mutter.DisplayConfig', 'GetCurrentState')


def apply_layout(connectors, scales, primary, positions):
    serial, monitors, _logical, _props = display_state()
    by_connector = {m[0][0]: m for m in monitors}
    new_logical = []
    expected = []
    for connector in connectors:
        monitor = by_connector[connector]
        mode = next((m for m in monitor[1] if m[6].get('is-current')), None)
        if mode is None:
            mode = next((m for m in monitor[1] if m[6].get('is-preferred')), monitor[1][0])
        scale = float(scales[connector])
        x, y = positions[connector]
        new_logical.append((x, y, scale, 0, connector == primary, [(connector, mode[0], {})]))
        expected.append({
            'geometry': [x, y, int(round(mode[1] / scale)), int(round(mode[2] / scale))],
            'scale': scale,
        })
    dbus_call('org.gnome.Mutter.DisplayConfig',
              '/org/gnome/Mutter/DisplayConfig',
              'org.gnome.Mutter.DisplayConfig', 'ApplyMonitorsConfig',
              GLib.Variant('(uua(iiduba(ssa{sv}))a{sv})', (serial, 1, new_logical, {})), 8000)

    def matches():
        s = state()
        actual = s.get('monitors')
        if not isinstance(actual, list) or len(actual) != len(expected):
            return False
        for index, wanted in enumerate(expected):
            monitor = actual[index]
            if monitor.get('index') != index:
                return False
            if monitor.get('geometry') != wanted['geometry']:
                return False
            if abs(float(monitor.get('scale', 0)) - wanted['scale']) > 0.001:
                return False
        return True

    try:
        wait_for(matches, 'monitor layout {}'.format(list(zip(connectors, expected))), 6.0)
    except Exception as exc:
        raise RuntimeError('{}; actual monitors={}'.format(exc, state().get('monitors')))
    return expected


def monitor_scale(s, w):
    return check_in_monitor(w, s)['scale']


def activate_workspace(index):
    if state().get('workspace') == index:
        return
    cmd('workspace {}'.format(index))
    wait_for(lambda: state().get('workspace') == index,
             'active workspace {}'.format(index), 5.0)
    time.sleep(0.15)


def focus_other():
    cmd('focus Lilt Matrix Other')
    wait_for(lambda: focus_is('Lilt Matrix Other'), 'helper focused', 5.0)


def start_other():
    env = os.environ.copy()
    env['XDG_DATA_DIRS'] = HOST_DATA_DIRS
    proc = subprocess.Popen(
        [sys.executable, os.path.join(ROOT, 'other.py'), 'Lilt Matrix Other'],
        stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, env=env)
    ready, _, _ = select.select([proc.stdout], [], [], 5.0)
    if not ready:
        proc.kill()
        raise RuntimeError('GTK helper did not start: {}'.format(proc.stderr.read()))
    line = proc.stdout.readline().strip()
    if line != 'other-ready':
        proc.kill()
        raise RuntimeError('GTK helper failed: {!r} {}'.format(line, proc.stderr.read()))
    w = wait_for(
        lambda: (lambda x: x if x and x.get('rect', [0, 0, 0, 0])[2] >= 400 else None)(other_window()),
        'GTK helper window', 5.0)
    print('[helper] window ready rect={}'.format(w['rect']), flush=True)
    return proc


def stop_other(proc):
    if proc is None:
        return
    try:
        proc.terminate()
    except ProcessLookupError:
        pass
    try:
        proc.wait(timeout=3)
    except subprocess.TimeoutExpired:
        proc.kill()
        proc.wait(timeout=3)
    wait_for(lambda: other_window() is None, 'GTK helper window closed', 5.0)


def start_remote_desktop():
    global rdp_path
    rdp_path = dbus_call('org.gnome.Mutter.RemoteDesktop',
                         '/org/gnome/Mutter/RemoteDesktop',
                         'org.gnome.Mutter.RemoteDesktop', 'CreateSession')[0]
    dbus_call('org.gnome.Mutter.RemoteDesktop', rdp_path, RD, 'Start')
    # A shell extension can answer commands before normal keybindings work.
    # Create the virtual keyboard before the first measured Alt+Space.
    keycode(42, True)
    keycode(42, False)
    wait_for(lambda: state().get('overview') or state().get('shortcuts_ready'),
             'GNOME startup', 10.0)
    cmd('overview off')
    wait_for(lambda: state().get('shortcuts_ready'), 'GNOME normal keybinding mode', 10.0)


def history_rows():
    if not os.path.exists(HISTORY):
        return None
    try:
        connection = sqlite3.connect(HISTORY)
        try:
            return connection.execute(
                'SELECT desktop_id, count, last_used FROM launches').fetchall()
        finally:
            connection.close()
    except sqlite3.Error:
        return None


def main():
    global other_proc, presentations
    start_remote_desktop()
    wait_for(lambda: len(state().get('monitors', [])) == 2, 'two virtual monitors', 5.0)

    print('--- mixed-DPI multi-monitor placement ---', flush=True)
    apply_layout(['Meta-1', 'Meta-0'], {'Meta-1': 2.0, 'Meta-0': 1.0}, 'Meta-1',
                 {'Meta-1': (0, 0), 'Meta-0': (960, 0)})
    pointer_left()
    s, w = open_fresh('mixed-dpi scale-2 monitor', expect_monitor=0)
    if monitor_scale(s, w) != 2.0:
        raise RuntimeError('expected scale 2.0 monitor, got {}'.format(monitor_scale(s, w)))
    filter_and_dismiss('mixed-dpi scale-2 monitor')

    pointer_right()
    s, w = open_fresh('mixed-dpi scale-1 monitor', expect_monitor=1)
    if monitor_scale(s, w) != 1.0:
        raise RuntimeError('expected scale 1.0 monitor, got {}'.format(monitor_scale(s, w)))
    filter_and_dismiss('mixed-dpi scale-1 monitor')

    apply_layout(['Meta-0', 'Meta-1'], {'Meta-0': 1.0, 'Meta-1': 2.0}, 'Meta-0',
                 {'Meta-0': (0, 0), 'Meta-1': (1920, 0)})
    pointer_left()
    s, w = open_fresh('swapped mixed-dpi scale-1 monitor', expect_monitor=0)
    if monitor_scale(s, w) != 1.0:
        raise RuntimeError('expected scale 1.0 monitor, got {}'.format(monitor_scale(s, w)))
    filter_and_dismiss('swapped mixed-dpi scale-1 monitor')

    pointer_right()
    s, w = open_fresh('swapped mixed-dpi scale-2 monitor', expect_monitor=1)
    if monitor_scale(s, w) != 2.0:
        raise RuntimeError('expected scale 2.0 monitor, got {}'.format(monitor_scale(s, w)))
    filter_and_dismiss('swapped mixed-dpi scale-2 monitor')

    print('--- live runtime scale changes ---', flush=True)
    apply_layout(['Meta-0'], {'Meta-0': 1.0}, 'Meta-0', {'Meta-0': (0, 0)})
    pointer_left()
    s, w = open_fresh('live scale base')
    window_id = w['id']
    for scale in (1.25, 1.5, 2.0):
        apply_layout(['Meta-0'], {'Meta-0': scale}, 'Meta-0', {'Meta-0': (0, 0)})
        s2, w2 = wait_visible(H_BASE, expect_monitor=0, expect_id=window_id,
                              what='live scale {}'.format(scale))
        monitor = check_in_monitor(w2, s2)
        if abs(float(monitor['scale']) - scale) > 0.001:
            raise RuntimeError('live scale {} not active in state: {}'.format(scale, monitor))
        print('[live scale {}] resized in place rect={} monitor={} memfd={}'.format(
            scale, w2['rect'], monitor['geometry'], memfd_count()), flush=True)
    filter_visible('live scale filter', 'zzzz', H_EMPTY)
    if lilt_window().get('id') != window_id:
        raise RuntimeError('window id changed during live scaling')
    tap_keysym(0xff1b)
    wait_hidden('live runtime scale changes')

    print('--- monitor hotplug ---', flush=True)
    s, w = open_fresh('hotplug add')
    window_id = w['id']
    filter_visible('hotplug add pre', 'zzzz', H_EMPTY)
    apply_layout(['Meta-0', 'Meta-1'], {'Meta-0': 2.0, 'Meta-1': 1.5}, 'Meta-0',
                 {'Meta-0': (0, 0), 'Meta-1': (960, 0)})
    s2, w2 = wait_visible(H_EMPTY, expect_monitor=0, expect_id=window_id,
                          what='hotplug add keeps panel')
    check_in_monitor(w2, s2)
    print('[hotplug add] hot-added Meta-1 at 150%; panel stayed visible rect={} memfd={}'.format(
        w2['rect'], memfd_count()), flush=True)
    tap_keysym(0xff1b)
    wait_hidden('hotplug add')

    apply_layout(['Meta-0', 'Meta-1'], {'Meta-0': 1.0, 'Meta-1': 1.5}, 'Meta-0',
                 {'Meta-0': (0, 0), 'Meta-1': (1920, 0)})
    pointer_left()
    s, w = open_fresh('hotplug remove')
    window_id = w['id']
    filter_visible('hotplug remove pre', 'zzzz', H_EMPTY)
    apply_layout(['Meta-0'], {'Meta-0': 1.0}, 'Meta-0', {'Meta-0': (0, 0)})
    s2, w2 = wait_visible(H_EMPTY, expect_monitor=0, expect_id=window_id,
                          what='hotplug remove keeps panel')
    check_in_monitor(w2, s2)
    print('[hotplug remove] removed Meta-1; panel survived rect={} memfd={}'.format(
        w2['rect'], memfd_count()), flush=True)
    tap_keysym(0xff1b)
    wait_hidden('hotplug remove')

    apply_layout(['Meta-0', 'Meta-1'], {'Meta-0': 1.0, 'Meta-1': 1.5}, 'Meta-0',
                 {'Meta-0': (0, 0), 'Meta-1': (1920, 0)})
    pointer_left()
    s, w = open_fresh('after hotplug readd left', expect_monitor=0)
    filter_and_dismiss('after hotplug readd left')
    pointer_right()
    s, w = open_fresh('after hotplug readd right', expect_monitor=1)
    if monitor_scale(s, w) != 1.5:
        raise RuntimeError('expected re-added monitor scale 1.5, got {}'.format(monitor_scale(s, w)))
    filter_and_dismiss('after hotplug readd right')

    print('--- overview ---', flush=True)
    apply_layout(['Meta-0', 'Meta-1'], {'Meta-0': 1.0, 'Meta-1': 1.0}, 'Meta-0',
                 {'Meta-0': (0, 0), 'Meta-1': (1920, 0)})
    pointer_left()
    open_fresh('overview')
    filter_visible('overview pre', 'zzzz', H_EMPTY)
    cmd('overview on')
    wait_for(lambda: state().get('overview') is True, 'overview shown', 5.0)
    wait_hidden('overview')
    cmd('overview off')
    wait_for(lambda: not state().get('overview'), 'overview hidden', 5.0)
    pointer_left()
    open_fresh('after overview')
    filter_and_dismiss('after overview')

    print('--- workspace switch ---', flush=True)
    if state().get('n_workspaces', 0) < 2:
        cmd('add_workspace')
        wait_for(lambda: state().get('n_workspaces', 0) >= 2, 'second workspace', 5.0)
    activate_workspace(0)
    pointer_left()
    open_fresh('workspace 0')
    filter_visible('workspace 0 pre', 'zzzz', H_EMPTY)
    cmd('workspace 1')
    wait_for(lambda: state().get('workspace') == 1, 'workspace 1 active', 5.0)
    wait_hidden('workspace switch')
    pointer_left()
    s, w = open_fresh('workspace 1')
    if w.get('workspace') is not None and w.get('workspace') != 1:
        raise RuntimeError('window not on workspace 1: {}'.format(w))
    filter_and_dismiss('workspace 1')
    activate_workspace(0)
    pointer_left()
    s, w = open_fresh('workspace 0 reopen')
    if w.get('workspace') is not None and w.get('workspace') != 0:
        raise RuntimeError('window not on workspace 0: {}'.format(w))
    filter_and_dismiss('workspace 0 reopen')

    print('--- Alt+Tab ---', flush=True)
    other_proc = start_other()
    pointer_left()
    focus_other()
    open_fresh('Alt+Tab')
    filter_visible('Alt+Tab pre', 'zzzz', H_EMPTY)
    alt_tab()
    wait_for(lambda: focus_is('Lilt Matrix Other'), 'helper focus after Alt+Tab', 5.0)
    wait_hidden('Alt+Tab')
    pointer_left()
    open_fresh('after Alt+Tab')
    filter_and_dismiss('after Alt+Tab')

    print('--- fullscreen window ---', flush=True)
    focus_other()
    cmd('fullscreen Lilt Matrix Other')
    wait_for(lambda: (lambda w: bool(w and w.get('fullscreen')))(other_window()),
             'helper fullscreen', 5.0)
    pointer_left()
    open_fresh('fullscreen')
    filter_visible('fullscreen pre', 'zzzz', H_EMPTY)
    tap_keysym(0xff1b)
    wait_hidden('fullscreen Escape')
    wait_for(lambda: focus_is('Lilt Matrix Other') and bool((other_window() or {}).get('fullscreen')),
             'helper focus restored after fullscreen', 5.0)
    pointer_left()
    open_fresh('after fullscreen')
    filter_and_dismiss('after fullscreen')
    wait_for(lambda: focus_is('Lilt Matrix Other'), 'helper focus after fullscreen dismiss', 5.0)
    cmd('unfullscreen Lilt Matrix Other')
    wait_for(lambda: (lambda w: bool(w and not w.get('fullscreen')))(other_window()),
             'helper unfullscreen', 5.0)
    focus_other()

    print('--- lock screen ---', flush=True)
    pointer_left()
    open_fresh('lock screen')
    filter_visible('lock screen pre', 'zzzz', H_EMPTY)
    cmd('lock')
    wait_for(lambda: state().get('locked') is True and
             state().get('session_mode') == 'unlock-dialog', 'locked unlock-dialog session', 5.0)
    wait_hidden('lock screen')
    cmd('unlock')
    wait_for(lambda: state().get('locked') is False and
             state().get('session_mode') == 'user', 'unlocked user session', 6.0)
    time.sleep(0.25)
    pointer_left()
    open_fresh('after unlock')
    filter_and_dismiss('after unlock')

    print('--- rapid Alt+Space ---', flush=True)
    focus_other()
    pointer_left()
    before = spawns()
    count = 12
    for _ in range(count):
        alt_space(0.004)
    s, w = wait_visible(H_BASE, what='rapid open')
    check_in_monitor(w, s)

    def rapid_done():
        current = spawns()
        fresh = current[len(before):]
        if len(fresh) < count:
            return False
        return all(entry.get('state') == 'exit' and entry.get('status') == 0 for entry in fresh)

    wait_for(rapid_done, 'rapid dispatchers exited', 8.0)
    fresh = spawns()[len(before):]
    if len(fresh) != count:
        raise RuntimeError('expected {} dispatcher spawns, got {}'.format(count, len(fresh)))
    if len(lilt_windows()) != 1:
        raise RuntimeError('rapid Alt+Space created multiple windows: {}'.format(len(lilt_windows())))
    if not focus_is_lilt() or memfd_count() < 1:
        raise RuntimeError('rapid presentation not focused/mapped')
    print('[rapid Alt+Space] {} dispatchers exited 0, single window rect={} memfd={}'.format(
        count, w['rect'], memfd_count()), flush=True)
    filter_visible('rapid pre', 'zzzz', H_EMPTY)
    tap_keysym(0xff1b)
    wait_hidden('rapid Alt+Space')
    wait_for(lambda: focus_is('Lilt Matrix Other'), 'helper focus after rapid', 5.0)
    stop_other(other_proc)
    other_proc = None

    print('--- immediate reopen after launch ---', flush=True)
    if os.path.exists(HISTORY):
        raise RuntimeError('isolated history existed before launch test: {}'.format(HISTORY))
    pointer_left()
    open_fresh('launch Editor')
    type_text('editor')
    s, w = wait_visible(H_ONE, what='Editor filtered to one result')
    check_in_monitor(w, s)
    print('[launch Editor] filtered rect={} memfd={}'.format(w['rect'], memfd_count()), flush=True)
    tap_keysym(0xff0d)
    wait_hidden('launch Enter')

    started = time.monotonic()
    alt_space(0.004)
    s, w = wait_visible(H_BASE, what='immediate reopen after launch')
    elapsed_ms = int(round((time.monotonic() - started) * 1000))
    check_in_monitor(w, s)
    presentations += 1
    print('[immediate reopen] visible in {} ms rect={} memfd={}'.format(
        elapsed_ms, w['rect'], memfd_count()), flush=True)

    filter_visible('reopen query reset', 'editor', H_ONE)
    tap_keysym(0xff1b)
    wait_hidden('reopen query reset')
    rows = wait_for(lambda: history_rows() or None, 'persisted launch history', 5.0)
    if len(rows) != 1 or rows[0][0] != 'Editor.desktop' or rows[0][1] < 1 or rows[0][2] <= 0:
        raise RuntimeError('unexpected history rows: {!r}'.format(rows))
    print('[history] Editor.desktop count={} last_used={}'.format(rows[0][1], rows[0][2]), flush=True)
    if os.environ.get('LILT_MATRIX_REQUIRE_TOKEN') == '1':
        wait_for(lambda: os.path.isfile(os.path.join(CTL, 'token-received')),
                 'Editor received XDG_ACTIVATION_TOKEN', 5.0)
        print('[activation] Editor received a Wayland activation token', flush=True)

    pointer_left()
    open_fresh('final reset')
    filter_and_dismiss('final reset')
    if lilt_windows() or memfd_count() != 0:
        raise RuntimeError('final state not hidden/memfd=0')
    resident_alive()
    print('[matrix] passed {} tracked presentations and {} hidden checks'.format(
        presentations, dismissals), flush=True)


try:
    main()
except Exception:
    import traceback
    traceback.print_exc()
    try:
        print('LAST STATE: {}'.format(json.dumps(state())), file=sys.stderr, flush=True)
    except Exception as state_error:
        print('state unavailable: {}'.format(state_error), file=sys.stderr, flush=True)
    try:
        print('LAST SPAWNS: {}'.format(json.dumps(spawns())), file=sys.stderr, flush=True)
    except Exception as spawn_error:
        print('spawns unavailable: {}'.format(spawn_error), file=sys.stderr, flush=True)
    sys.exit(1)
finally:
    if other_proc is not None:
        try:
            stop_other(other_proc)
        except Exception:
            try:
                other_proc.kill()
            except Exception:
                pass
    if rdp_path:
        try:
            dbus_call('org.gnome.Mutter.RemoteDesktop', rdp_path, RD, 'Stop')
        except Exception:
            pass
LILT_DRIVER_PY
cat > "$root/session.sh" <<'LILT_SESSION_SH'
set -eu
root=$1
ui=$2
dispatch=$3
export XDG_RUNTIME_DIR="$root/run"
export XDG_CONFIG_HOME="$root/config"
export XDG_CACHE_HOME="$root/cache"
export XDG_DATA_HOME="$root/data"
export XDG_CURRENT_DESKTOP=GNOME
export GDK_BACKEND=wayland
export LC_ALL=C
export WAYLAND_DISPLAY=wayland-0
export GSETTINGS_BACKEND=keyfile
export LILT_MATRIX_CTL="$root/ctl"
export LILT_MATRIX_BIN="$dispatch"
export LILT_HISTORY="$root/history.sqlite3"
export LILT_MATRIX_HOST_DATA_DIRS="$4"

# GNOME also binds Alt+Space to its window menu. Only change the private
# keyfile under the temporary XDG_CONFIG_HOME, never the user's dconf.
gsettings set org.gnome.desktop.wm.keybindings activate-window-menu "[]"
gsettings --schemadir "$root/schema" set org.gnome.shell.extensions.liltmatrix \
    toggle-lilt "['<Alt>space']"
gsettings set org.gnome.shell enabled-extensions "['liltmatrix@local']"
gsettings set org.gnome.shell disable-user-extensions false
gsettings set org.gnome.shell disable-extension-version-validation true
if gsettings writable org.gnome.desktop.interface enable-animations >/dev/null 2>&1; then
    gsettings set org.gnome.desktop.interface enable-animations false
fi
if gsettings writable org.gnome.desktop.interface enable-hot-corners >/dev/null 2>&1; then
    gsettings set org.gnome.desktop.interface enable-hot-corners false
fi

gnome-shell --headless --wayland --no-x11 --wayland-display=wayland-0 \
    --virtual-monitor 1920x1080 --virtual-monitor 1920x1080 \
    >"$root/shell.out" 2>"$root/shell.err" &
shellpid=$!
respid=
finish() {
    [ -n "$respid" ] && kill "$respid" 2>/dev/null || true
    [ -n "$respid" ] && wait "$respid" 2>/dev/null || true
    kill "$shellpid" 2>/dev/null || true
    for _ in $(seq 1 30); do
        kill -0 "$shellpid" 2>/dev/null || break
        sleep 0.05
    done
    kill -9 "$shellpid" 2>/dev/null || true
    wait "$shellpid" 2>/dev/null || true
}
trap finish EXIT

for _ in $(seq 1 300); do
    [ -s "$LILT_MATRIX_CTL/ready" ] && break
    sleep 0.05
done
if [ ! -s "$LILT_MATRIX_CTL/ready" ]; then
    echo "matrix controller extension never became ready" >&2
    tail -60 "$root/shell.err" >&2
    exit 1
fi

env -u GSETTINGS_BACKEND XDG_DATA_DIRS="$root/empty" MALLOC_ARENA_MAX=2 "$ui" --resident \
    >"$root/resident.out" 2>"$root/resident.err" &
respid=$!
for _ in $(seq 1 200); do
    if gdbus call --session --dest org.freedesktop.DBus \
        --object-path /org/freedesktop/DBus \
        --method org.freedesktop.DBus.NameHasOwner local.lilt.Launcher \
        2>/dev/null | grep -q true; then
        break
    fi
    sleep 0.05
done
if ! gdbus call --session --dest org.freedesktop.DBus \
    --object-path /org/freedesktop/DBus \
    --method org.freedesktop.DBus.NameHasOwner local.lilt.Launcher \
    2>/dev/null | grep -q true; then
    echo "matrix resident never owned local.lilt.Launcher" >&2
    cat "$root/resident.err" >&2
    exit 1
fi

python3 "$root/driver.py" "$root" "$ui" "$dispatch" "$respid" "$4"
LILT_SESSION_SH
set +e
timeout -k 5 150 dbus-run-session -- bash "$root/session.sh" "$root" "$ui" "$dispatch" "$host_data_dirs" >"$root/run.out" 2>"$root/run.err"
status=$?
set -e
if (( status != 0 )); then
    echo "Wayland session matrix test failed (exit $status)" >&2
    echo "--- driver output" >&2
    cat "$root/run.out" >&2
    echo "--- session/driver errors" >&2
    tail -80 "$root/run.err" >&2
    if [ -s "$root/shell.err" ]; then
        echo "--- gnome-shell stderr (tail)" >&2
        tail -40 "$root/shell.err" >&2
    fi
    if [ -s "$root/resident.err" ]; then
        echo "--- resident stderr" >&2
        tail -40 "$root/resident.err" >&2
    fi
    exit "$status"
fi
cat "$root/run.out"
echo "Wayland session matrix passed: mixed-DPI, hotplug, live scale, overview, workspace, Alt+Tab, fullscreen, lock, rapid Alt+Space, immediate launch reopen"
