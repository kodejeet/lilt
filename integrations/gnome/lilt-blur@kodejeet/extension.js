import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Shell from 'gi://Shell';
import St from 'gi://St';

const LIMIT = 64 * 1024;

// Mirror just the two GNOME settings. Do not change the user's compositor
// defaults, other apps, or any third-party extension's settings.
function configuredRadius(text) {
    let enabled = false;
    let radius = 30;
    for (const raw of text.split('\n')) {
        const line = raw.split('#', 1)[0].trim();
        const mode = /^blur\s*=\s*(auto|off|external|gnome)$/.exec(line);
        if (mode)
            enabled = mode[1] === 'gnome';
        const value = /^blur_radius\s*=\s*([0-9]+)$/.exec(line);
        if (value && +value[1] >= 1 && +value[1] <= 100)
            radius = +value[1];
    }
    return enabled ? radius : null;
}

// Adapt callbacks locally rather than changing shared Gio prototypes in Shell.
function readAsync(object, operation, cancellable, ...args) {
    return new Promise((resolve, reject) => {
        object[`${operation}_async`](...args, GLib.PRIORITY_DEFAULT, cancellable, (source, result) => {
            try {
                resolve(source[`${operation}_finish`](result));
            } catch (error) {
                reject(error);
            }
        });
    });
}

async function readRadius(cancellable) {
    const path = GLib.build_filenamev([GLib.get_user_config_dir(), 'lilt', 'config']);
    const file = Gio.File.new_for_path(path);
    const stream = await readAsync(file, 'read', cancellable);
    try {
        const bytes = await readAsync(stream, 'read_bytes', cancellable, LIMIT + 1);
        if (bytes.get_size() > LIMIT)
            return null;
        return configuredRadius(new TextDecoder('utf-8', {fatal: true}).decode(bytes.get_data()));
    } finally {
        await readAsync(stream, 'close', null);
    }
}

export default class LiltBlur extends Extension {
    enable() {
        this._windows = new Map();
        this._mapId = global.window_manager.connect('map', (_manager, actor) => {
            if (actor.meta_window?.get_wm_class() === 'local.lilt.Launcher')
                this._attach(actor);
        });
    }

    async _attach(actor) {
        if (this._windows.has(actor))
            return;
        const cancellable = new Gio.Cancellable();
        const entry = {cancellable};
        this._windows.set(actor, entry);
        entry.destroyId = actor.connect('destroy', () => {
            cancellable.cancel();
            this._windows.delete(actor);
        });
        try {
            const radius = await readRadius(cancellable);
            if (cancellable.is_cancelled() || radius === null)
                return;

            const panel = new St.Widget({name: 'lilt-backdrop', reactive: false});
            entry.panel = panel;
            const blur = new Shell.BlurEffect({
                mode: Shell.BlurMode.BACKGROUND, radius, brightness: 1.0,
            });
            panel.add_effect_with_name('lilt-blur', blur);
            // Frame geometry excludes the transparent drop shadow. Keep the
            // effect behind the app, including when search shrinks the panel.
            const resize = () => {
                const frame = actor.meta_window.get_frame_rect();
                const buffer = actor.meta_window.get_buffer_rect();
                panel.set_position(frame.x - buffer.x, frame.y - buffer.y);
                panel.set_size(frame.width, frame.height);
            };
            actor.insert_child_at_index(panel, 0);
            resize();
            entry.sizeId = actor.connect('notify::allocation', resize);
        } catch (error) {
            if (!cancellable.is_cancelled() && !error.matches?.(Gio.IOErrorEnum, Gio.IOErrorEnum.NOT_FOUND))
                console.warn(`Lilt Blur: ${error.message}`);
        }
    }

    disable() {
        global.window_manager.disconnect(this._mapId);
        for (const [actor, entry] of this._windows) {
            entry.cancellable.cancel();
            actor.disconnect(entry.destroyId);
            if (entry.sizeId)
                actor.disconnect(entry.sizeId);
            entry.panel?.destroy();
        }
        this._windows.clear();
    }
}
