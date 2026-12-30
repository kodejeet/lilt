//! Native pure-Rust X11 backend built on `x11rb` (`RustConnection`) and
//! `libxkbcommon`. Reuses `app::App`, `draw::Renderer`, `icons::Cache`,
//! `service` and `lilt::catalog`/`history`/`search` unchanged, keeping zero
//! extra shared-library dependencies and zero unsafe code.
use super::app::{
    App, CARET_BLINK_INTERVAL, KeyOutcome, MAX_PASTE_BYTES, Modifiers, PointerAction,
    PointerButton, PointerKind, application_id, claim_panel_scoped, panel_height, pick_paste_mime,
    pointer_action, rounded_region_spans, visible_index,
};
#[cfg(feature = "probe")]
use super::app::{now_micros, tick};
use super::{draw, icons, service};
use calloop::{
    self, EventLoop, Interest, LoopHandle, Mode, PostAction,
    channel::{Channel, Event as ChannelEvent, Sender},
    generic::Generic,
    timer::{TimeoutAction, Timer},
};
use std::collections::VecDeque;
use std::ffi::OsStr;
use std::os::fd::{AsFd, BorrowedFd};
use std::sync::Arc;
use std::time::Duration;
use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::Event as X11Event;
use x11rb::protocol::randr::{self, NotifyMask};
use x11rb::protocol::shape::{self, SK, SO};
use x11rb::protocol::xkb::{self, EventType as XkbEventType, MapPart, PerClientFlag};
use x11rb::protocol::xproto::{
    self, Atom, AtomEnum, ChangeWindowAttributesAux, ClientMessageEvent, ClipOrdering, Colormap,
    ConfigureWindowAux, ConnectionExt as _, CreateWindowAux, EventMask, Gcontext, Gravity,
    ImageFormat, ImageOrder, InputFocus, NotifyDetail, NotifyMode, PropMode, Property, Rectangle,
    Screen, VisualClass, Window, WindowClass,
};
use x11rb::reexports::x11rb_protocol::parse_display::parse_display;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;
use xkbcommon::xkb as xkbc;

/// Maximum time to wait for a selection owner to answer a paste request.
const PASTE_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_PROPERTY_BYTES: u32 = MAX_PASTE_BYTES as u32;

x11rb::atom_manager! {
    pub Atoms: AtomsCookie {
        _NET_WM_WINDOW_TYPE,
        _NET_WM_WINDOW_TYPE_DIALOG,
        _NET_WM_STATE,
        _NET_WM_STATE_ABOVE,
        _NET_WM_STATE_SKIP_TASKBAR,
        _NET_WM_STATE_SKIP_PAGER,
        _NET_WM_STATE_STICKY,
        _NET_WM_NAME,
        _NET_ACTIVE_WINDOW,
        _NET_SUPPORTED,
        _NET_WORKAREA,
        _NET_WM_PID,
        _MOTIF_WM_HINTS,
        _KDE_NET_WM_BLUR_BEHIND_REGION,
        WM_PROTOCOLS,
        WM_DELETE_WINDOW,
        WM_NAME,
        WM_CLASS,
        WM_HINTS,
        WM_NORMAL_HINTS,
        CLIPBOARD,
        TARGETS,
        INCR,
        UTF8_STRING,
        TEXT,
        STRING,
        ATOM,
        CARDINAL,
        LILT_CLIPBOARD,
        _XKB_RULES_NAMES,
        RESOURCE_MANAGER,
    }
}

struct X11Source(Arc<RustConnection>);

impl AsFd for X11Source {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.stream().as_fd()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Monitor {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    primary: bool,
}

impl Monitor {
    fn contains(self, x: i32, y: i32) -> bool {
        x >= self.x
            && y >= self.y
            && x < self.x.saturating_add(self.width as i32)
            && y < self.y.saturating_add(self.height as i32)
    }
}

#[derive(Debug, Clone, Copy)]
struct VisualFormat {
    depth: u8,
    visual: u32,
    red_mask: u32,
    green_mask: u32,
    blue_mask: u32,
    composited: bool,
}

struct Keyboard {
    ctx: xkbc::Context,
    keymap: xkbc::Keymap,
    state: xkbc::State,
    compose_table: Option<xkbc::compose::Table>,
    compose: Option<xkbc::compose::State>,
    xkb_ext: bool,
    detectable_repeat: bool,
    pressed: [u64; 4],
    core_device_id: Option<u8>,
}

impl Keyboard {
    fn new(conn: &RustConnection, root: Window, rules_atom: Atom) -> Result<Self, String> {
        let mut xkb_ext = false;
        let mut detectable_repeat = false;
        if let Ok(cookie) = xkb::use_extension(conn, 1, 0)
            && let Ok(reply) = cookie.reply()
            && reply.supported
        {
            xkb_ext = true;
            if let Ok(cookie) = xkb::per_client_flags(
                conn,
                xkb::ID::USE_CORE_KBD.into(),
                PerClientFlag::DETECTABLE_AUTO_REPEAT,
                PerClientFlag::DETECTABLE_AUTO_REPEAT,
                xkb::BoolCtrl::default(),
                xkb::BoolCtrl::default(),
                xkb::BoolCtrl::default(),
            ) && let Ok(flags) = cookie.reply()
            {
                detectable_repeat = flags
                    .supported
                    .contains(PerClientFlag::DETECTABLE_AUTO_REPEAT)
                    && flags.value.contains(PerClientFlag::DETECTABLE_AUTO_REPEAT);
            }
            let events = XkbEventType::NEW_KEYBOARD_NOTIFY
                | XkbEventType::MAP_NOTIFY
                | XkbEventType::STATE_NOTIFY;
            let _ = xkb::select_events(
                conn,
                xkb::ID::USE_CORE_KBD.into(),
                XkbEventType::default(),
                events,
                MapPart::default(),
                MapPart::default(),
                &xkb::SelectEventsAux::new(),
            );
        }

        let ctx = xkbc::Context::new(xkbc::CONTEXT_NO_FLAGS);
        let keymap = load_keymap(&ctx, conn, root, rules_atom)?;
        let state = xkbc::State::new(&keymap);
        let compose_table = load_compose_table(&ctx);
        let compose = compose_table
            .as_ref()
            .map(|table| xkbc::compose::State::new(table, xkbc::compose::STATE_NO_FLAGS));
        let mut keyboard = Self {
            ctx,
            keymap,
            state,
            compose_table,
            compose,
            xkb_ext,
            detectable_repeat,
            pressed: [0; 4],
            core_device_id: None,
        };
        if keyboard.xkb_ext {
            keyboard.sync_xkb_state(conn);
        }
        Ok(keyboard)
    }

    fn reload(&mut self, conn: &RustConnection, root: Window, rules_atom: Atom) {
        if let Ok(keymap) = load_keymap(&self.ctx, conn, root, rules_atom) {
            self.keymap = keymap;
            self.state = xkbc::State::new(&self.keymap);
            self.compose = self
                .compose_table
                .as_ref()
                .map(|table| xkbc::compose::State::new(table, xkbc::compose::STATE_NO_FLAGS));
            self.clear_pressed();
            if self.xkb_ext {
                self.sync_xkb_state(conn);
            }
        }
    }

    fn sync_xkb_state(&mut self, conn: &RustConnection) {
        if let Ok(cookie) = xkb::get_state(conn, xkb::ID::USE_CORE_KBD.into())
            && let Ok(reply) = cookie.reply()
        {
            self.core_device_id = Some(reply.device_id);
            self.update_mask(
                reply.base_mods.into(),
                reply.latched_mods.into(),
                reply.locked_mods.into(),
                reply.base_group.max(0) as u32,
                reply.latched_group.max(0) as u32,
                u32::from(u8::from(reply.locked_group)),
            );
        }
    }

    fn update_mask(
        &mut self,
        base_mods: u32,
        latched_mods: u32,
        locked_mods: u32,
        base_group: u32,
        latched_group: u32,
        locked_group: u32,
    ) {
        self.state.update_mask(
            base_mods,
            latched_mods,
            locked_mods,
            base_group,
            latched_group,
            locked_group,
        );
    }

    fn update_from_core_state(&mut self, state: u16) {
        // Core X11 encodes Shift=0, Lock=1, Control=2, Mod1=3, Mod2=4,
        // Mod3=5, Mod4=6, Mod5=7 and XKB layout group in bits 13..=14.
        let lock_bits = u32::from(state & ((1 << 1) | (1 << 4)));
        let depressed = u32::from(state & 0x00ff) & !lock_bits;
        let group = u32::from((state >> 13) & 0x3);
        self.update_mask(depressed, 0, lock_bits, 0, 0, group);
    }

    fn modifiers(&self) -> Modifiers {
        Modifiers {
            ctrl: self
                .state
                .mod_name_is_active(xkbc::MOD_NAME_CTRL, xkbc::STATE_MODS_EFFECTIVE),
            alt: self
                .state
                .mod_name_is_active(xkbc::MOD_NAME_ALT, xkbc::STATE_MODS_EFFECTIVE),
            shift: self
                .state
                .mod_name_is_active(xkbc::MOD_NAME_SHIFT, xkbc::STATE_MODS_EFFECTIVE),
            caps_lock: self
                .state
                .mod_name_is_active(xkbc::MOD_NAME_CAPS, xkbc::STATE_MODS_EFFECTIVE),
            logo: self
                .state
                .mod_name_is_active(xkbc::MOD_NAME_LOGO, xkbc::STATE_MODS_EFFECTIVE),
            num_lock: self
                .state
                .mod_name_is_active(xkbc::MOD_NAME_NUM, xkbc::STATE_MODS_EFFECTIVE),
        }
    }

    fn reset_focus(&mut self) {
        self.clear_pressed();
        if let Some(compose) = self.compose.as_mut() {
            compose.reset();
        }
    }

    fn clear_pressed(&mut self) {
        self.pressed = [0; 4];
    }

    fn press_is_repeat(&mut self, keycode: u8) -> bool {
        let word = (keycode / 64) as usize;
        let bit = 1u64 << (keycode % 64);
        let was_down = self.pressed[word] & bit != 0;
        self.pressed[word] |= bit;
        was_down
    }

    fn release_key(&mut self, keycode: u8) {
        let word = (keycode / 64) as usize;
        let bit = 1u64 << (keycode % 64);
        self.pressed[word] &= !bit;
    }

    fn sync_core_state_if_mismatched(&mut self, core_state: u16) {
        let effective_mods = self.state.serialize_mods(xkbc::STATE_MODS_EFFECTIVE);
        let effective_group = self.state.serialize_layout(xkbc::STATE_LAYOUT_EFFECTIVE);
        let core_mods = u32::from(core_state & 0x00ff);
        let core_group = u32::from((core_state >> 13) & 0x3);
        if !self.xkb_ext || (effective_mods & 0x00ff) != core_mods || effective_group != core_group
        {
            self.update_from_core_state(core_state);
        }
    }

    fn translate_press(
        &mut self,
        keycode: u8,
        core_state: u16,
    ) -> (xkbc::Keysym, Option<String>, Modifiers) {
        self.sync_core_state_if_mismatched(core_state);
        let code = xkbc::Keycode::new(u32::from(keycode));
        let keysym = self.state.key_get_one_sym(code);
        let modifiers = self.modifiers();
        let text = if let Some(compose) = self.compose.as_mut() {
            match compose.feed(keysym) {
                xkbc::FeedResult::Ignored => match compose.status() {
                    xkbc::Status::Composing => None,
                    _ => non_empty_string(self.state.key_get_utf8(code)),
                },
                xkbc::FeedResult::Accepted => match compose.status() {
                    xkbc::Status::Composed => {
                        let out = compose.utf8().and_then(non_empty_string);
                        compose.reset();
                        out
                    }
                    xkbc::Status::Cancelled => {
                        compose.reset();
                        None
                    }
                    xkbc::Status::Composing => None,
                    xkbc::Status::Nothing => non_empty_string(self.state.key_get_utf8(code)),
                },
            }
        } else {
            non_empty_string(self.state.key_get_utf8(code))
        };
        (keysym, text, modifiers)
    }
}

fn non_empty_string(value: String) -> Option<String> {
    (!value.is_empty()).then_some(value)
}

fn load_compose_table(ctx: &xkbc::Context) -> Option<xkbc::compose::Table> {
    let locale = std::env::var_os("LC_ALL")
        .filter(|v| !v.is_empty())
        .or_else(|| std::env::var_os("LC_CTYPE").filter(|v| !v.is_empty()))
        .or_else(|| std::env::var_os("LANG").filter(|v| !v.is_empty()))
        .unwrap_or_else(|| OsStr::new("C").to_os_string());
    xkbc::compose::Table::new_from_locale(ctx, &locale, xkbc::compose::COMPILE_NO_FLAGS).ok()
}

fn parse_xkb_rules_names(bytes: &[u8]) -> (&str, &str, &str, &str, Option<String>) {
    let mut parts = bytes
        .split(|&b| b == 0)
        .map(|s| std::str::from_utf8(s).unwrap_or(""));
    let rules = parts.next().unwrap_or("");
    let model = parts.next().unwrap_or("");
    let layout = parts.next().unwrap_or("");
    let variant = parts.next().unwrap_or("");
    let options = parts.next().filter(|s| !s.is_empty()).map(str::to_owned);
    (rules, model, layout, variant, options)
}

fn load_keymap(
    ctx: &xkbc::Context,
    conn: &RustConnection,
    root: Window,
    rules_atom: Atom,
) -> Result<xkbc::Keymap, String> {
    let raw = conn
        .get_property(false, root, rules_atom, AtomEnum::STRING, 0, 1024)
        .ok()
        .and_then(|cookie| cookie.reply().ok())
        .map(|reply| reply.value)
        .unwrap_or_default();
    let (rules, model, layout, variant, options) = parse_xkb_rules_names(&raw);
    xkbc::Keymap::new_from_names(
        ctx,
        rules,
        model,
        layout,
        variant,
        options,
        xkbc::COMPILE_NO_FLAGS,
    )
    .or_else(|| xkbc::Keymap::new_from_names(ctx, "", "", "", "", None, xkbc::COMPILE_NO_FLAGS))
    .ok_or_else(|| "could not compile X11 keyboard layout".into())
}

enum PastePhase {
    Targets,
    Value { target: Atom, fallback_utf8: bool },
    Incr { target: Atom, buffer: Vec<u8> },
}

struct PendingPaste {
    phase: PastePhase,
    timer: calloop::RegistrationToken,
}

struct Presented {
    window: Window,
    gc: Gcontext,
    colormap: Option<Colormap>,
    format: VisualFormat,
    shadow: draw::ShadowMargins,
    scale: f32,
    anchor_x: i32,
    anchor_y: i32,
    width: u32,
    height: u32,
    mapped: bool,
    had_focus: bool,
    rgba_buf: Vec<u8>,
    frame_buf: Vec<u8>,
    last_time: u32,
    _owner: std::os::unix::net::UnixDatagram,
    #[cfg(feature = "probe")]
    probe_frame_pending: bool,
}

struct State {
    conn: Arc<RustConnection>,
    screen_num: usize,
    root: Window,
    atoms: Atoms,
    cm_atom: Atom,
    randr_major: Option<u32>,
    randr_minor: Option<u32>,
    shape_ext: bool,
    keyboard: Keyboard,
    loop_handle: LoopHandle<'static, State>,
    pending_events: VecDeque<X11Event>,
    pointer_pressed: Option<usize>,
    caret_timer: Option<calloop::RegistrationToken>,
    pending_paste: Option<PendingPaste>,
    #[cfg(not(feature = "probe"))]
    pending_launch: Option<calloop::RegistrationToken>,
    presented: Option<Presented>,
    app: App,
}

impl std::ops::Deref for State {
    type Target = App;

    fn deref(&self) -> &App {
        &self.app
    }
}

impl std::ops::DerefMut for State {
    fn deref_mut(&mut self) -> &mut App {
        &mut self.app
    }
}

fn x11_display_scope() -> String {
    let raw = std::env::var("DISPLAY").unwrap_or_else(|_| ":0".into());
    if let Ok(parsed) = parse_display(Some(&raw)) {
        format!("{}:{}.{}", parsed.host, parsed.display, parsed.screen)
    } else {
        raw
    }
}

fn claim_panel(app_id: &str) -> Result<Option<std::os::unix::net::UnixDatagram>, String> {
    claim_panel_scoped(app_id, "x11", &x11_display_scope())
}

fn parse_scale_value(raw: &str) -> Option<f32> {
    let value: f32 = raw.trim().parse().ok()?;
    (value.is_finite() && (0.5..=4.0).contains(&value)).then_some(value)
}

fn parse_xft_dpi(resource_manager: &str) -> Option<f32> {
    for line in resource_manager.lines() {
        let line = line.trim();
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        if key.trim().eq_ignore_ascii_case("Xft.dpi") {
            let dpi: f32 = value.trim().parse().ok()?;
            if dpi.is_finite() && (48.0..=384.0).contains(&dpi) {
                let raw_scale = dpi / 96.0;
                // Quantize to 1/120 steps (matching Wayland's fractional scale
                // representation) so sizes match across both backends.
                let quantized = (raw_scale * 120.0).round() / 120.0;
                return Some(quantized.clamp(0.75, 4.0));
            }
        }
    }
    None
}

fn detect_scale(conn: &RustConnection, root: Window, resource_manager_atom: Atom) -> f32 {
    for var in ["LILT_SCALE", "GDK_SCALE", "QT_SCALE_FACTOR"] {
        if let Ok(raw) = std::env::var(var)
            && let Some(scale) = parse_scale_value(&raw)
        {
            return scale;
        }
    }
    if let Ok(cookie) = conn.get_property(
        false,
        root,
        resource_manager_atom,
        AtomEnum::STRING,
        0,
        64 * 1024,
    ) && let Ok(reply) = cookie.reply()
        && let Ok(text) = std::str::from_utf8(&reply.value)
        && let Some(scale) = parse_xft_dpi(text)
    {
        return scale;
    }
    1.0
}

fn choose_visual_format(screen: &Screen, composited: bool) -> VisualFormat {
    if composited {
        for depth in &screen.allowed_depths {
            if depth.depth != 32 {
                continue;
            }
            for visual in &depth.visuals {
                if visual.class == VisualClass::TRUE_COLOR
                    && visual.red_mask == 0x00ff_0000
                    && visual.green_mask == 0x0000_ff00
                    && visual.blue_mask == 0x0000_00ff
                {
                    return VisualFormat {
                        depth: 32,
                        visual: visual.visual_id,
                        red_mask: visual.red_mask,
                        green_mask: visual.green_mask,
                        blue_mask: visual.blue_mask,
                        composited: true,
                    };
                }
            }
        }
    }
    for depth in &screen.allowed_depths {
        if depth.depth != screen.root_depth {
            continue;
        }
        if let Some(visual) = depth
            .visuals
            .iter()
            .find(|visual| visual.visual_id == screen.root_visual)
        {
            return VisualFormat {
                depth: screen.root_depth,
                visual: visual.visual_id,
                red_mask: visual.red_mask,
                green_mask: visual.green_mask,
                blue_mask: visual.blue_mask,
                composited: false,
            };
        }
    }
    VisualFormat {
        depth: screen.root_depth,
        visual: screen.root_visual,
        red_mask: 0x00ff_0000,
        green_mask: 0x0000_ff00,
        blue_mask: 0x0000_00ff,
        composited: false,
    }
}

fn panel_origin(monitor: Monitor, panel_width: u32, max_panel_height: u32) -> (i32, i32) {
    let x = monitor.x + ((monitor.width as i32 - panel_width as i32) / 2).max(0);
    // Anchor the top edge around the centered full-height slot so filtering
    // from 7 rows to 1 row never jumps the search field vertically.
    let y = monitor.y + ((monitor.height as i32 - max_panel_height as i32) / 2).max(0);
    (x, y)
}

fn pick_monitor(
    monitors: &[Monitor],
    pointer: Option<(i32, i32)>,
    focused_center: Option<(i32, i32)>,
    fallback: Monitor,
) -> Monitor {
    if let Some((px, py)) = pointer
        && let Some(&monitor) = monitors.iter().find(|monitor| monitor.contains(px, py))
    {
        return monitor;
    }
    if let Some((fx, fy)) = focused_center
        && let Some(&monitor) = monitors.iter().find(|monitor| monitor.contains(fx, fy))
    {
        return monitor;
    }
    monitors
        .iter()
        .copied()
        .find(|monitor| monitor.primary)
        .or_else(|| monitors.first().copied())
        .unwrap_or(fallback)
}

fn corner_rects(width: u32, height: u32, radius: f32) -> Vec<Rectangle> {
    rounded_region_spans(width, height, radius, false)
        .into_iter()
        .map(|(x, y, w, h)| Rectangle {
            x: x.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
            y: y.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
            width: w.min(u16::MAX as u32) as u16,
            height: h.min(u16::MAX as u32) as u16,
        })
        .collect()
}

fn channel_shift(mask: u32) -> (u32, u32) {
    if mask == 0 {
        return (0, 0);
    }
    let shift = mask.trailing_zeros();
    let max = mask >> shift;
    (shift, max)
}

/// Convert premultiplied RGBA pixels into the X11 server's ZPixmap layout.
/// Uses a fast in-place-style BGRA copy for standard little-endian 24/32-bit
/// TrueColor visuals and falls back to masked packing otherwise.
fn format_x11_pixels(
    rgba: &[u8],
    out: &mut Vec<u8>,
    format: VisualFormat,
    bits_per_pixel: u8,
    byte_order: ImageOrder,
) {
    let pixel_count = rgba.len() / 4;
    let bpp_bytes = (bits_per_pixel as usize / 8).max(1);
    out.resize(pixel_count * bpp_bytes, 0);

    let standard_bgra = byte_order == ImageOrder::LSB_FIRST
        && bpp_bytes == 4
        && format.red_mask == 0x00ff_0000
        && format.green_mask == 0x0000_ff00
        && format.blue_mask == 0x0000_00ff;
    if standard_bgra {
        for (src, dst) in rgba
            .as_chunks::<4>()
            .0
            .iter()
            .zip(out.as_chunks_mut::<4>().0.iter_mut())
        {
            if format.composited {
                dst[0] = src[2];
                dst[1] = src[1];
                dst[2] = src[0];
                dst[3] = src[3];
            } else {
                // Non-composited 24-bit visuals ignore alpha; un-premultiply
                // partial corner coverage so rounded edges never turn black.
                let alpha = src[3] as u32;
                if alpha == 0 || alpha == 255 {
                    dst[0] = src[2];
                    dst[1] = src[1];
                    dst[2] = src[0];
                } else {
                    dst[0] = ((src[2] as u32 * 255 + alpha / 2) / alpha).min(255) as u8;
                    dst[1] = ((src[1] as u32 * 255 + alpha / 2) / alpha).min(255) as u8;
                    dst[2] = ((src[0] as u32 * 255 + alpha / 2) / alpha).min(255) as u8;
                }
                dst[3] = 255;
            }
        }
        return;
    }

    let (r_shift, r_max) = channel_shift(format.red_mask);
    let (g_shift, g_max) = channel_shift(format.green_mask);
    let (b_shift, b_max) = channel_shift(format.blue_mask);
    for (i, src) in rgba.as_chunks::<4>().0.iter().enumerate() {
        let alpha = src[3] as u32;
        let (r, g, b) = if !format.composited && alpha > 0 && alpha < 255 {
            (
                ((src[0] as u32 * 255 + alpha / 2) / alpha).min(255),
                ((src[1] as u32 * 255 + alpha / 2) / alpha).min(255),
                ((src[2] as u32 * 255 + alpha / 2) / alpha).min(255),
            )
        } else {
            (src[0] as u32, src[1] as u32, src[2] as u32)
        };
        let mut value = ((r * r_max + 127) / 255) << r_shift
            | ((g * g_max + 127) / 255) << g_shift
            | ((b * b_max + 127) / 255) << b_shift;
        if format.composited && bpp_bytes == 4 {
            value |= alpha << 24;
        }
        let dst = &mut out[i * bpp_bytes..(i + 1) * bpp_bytes];
        let encoded = match byte_order {
            ImageOrder::MSB_FIRST => value.to_be_bytes(),
            _ => value.to_le_bytes(),
        };
        if byte_order == ImageOrder::MSB_FIRST {
            dst.copy_from_slice(&encoded[4 - bpp_bytes..]);
        } else {
            dst.copy_from_slice(&encoded[..bpp_bytes]);
        }
    }
}

fn bits_per_pixel_for_depth(conn: &RustConnection, depth: u8) -> u8 {
    conn.setup()
        .pixmap_formats
        .iter()
        .find(|format| format.depth == depth)
        .map_or(32, |format| format.bits_per_pixel)
}

fn decode_clipboard_bytes(bytes: &[u8], latin1: bool) -> Result<String, String> {
    if latin1 {
        Ok(bytes.iter().map(|&byte| char::from(byte)).collect())
    } else {
        std::str::from_utf8(bytes)
            .map(str::to_owned)
            .map_err(|_| "Clipboard text is not valid UTF-8".to_owned())
    }
}

fn wm_size_hints(width: u32, height: u32) -> [u32; 18] {
    // ICCCM WM_SIZE_HINTS: PPosition | PSize | PMinSize | PMaxSize | PWinGravity
    let flags = (1 << 2) | (1 << 3) | (1 << 4) | (1 << 5) | (1 << 9);
    [
        flags,
        0,
        0,
        0,
        0,
        width,
        height,
        width,
        height,
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        u32::from(Gravity::NORTH_WEST),
    ]
}

fn wm_hints() -> [u32; 9] {
    // ICCCM WM_HINTS: InputHint | StateHint, input=true, NormalState=1
    [(1 << 0) | (1 << 1), 1, 1, 0, 0, 0, 0, 0, 0]
}

impl State {
    fn reset_for_presentation(&mut self) {
        #[cfg(not(feature = "probe"))]
        self.cancel_launch_listener();
        self.cancel_paste();
        self.stop_caret_timer();
        self.pointer_pressed = None;
        self.keyboard.reset_focus();
        self.app.reset_query_state();
    }

    fn present(&mut self) -> Result<(), String> {
        if self.presented.is_some() {
            return Ok(());
        }
        if let Some(owner) = claim_panel(&self.app_id)? {
            self.show_window(owner)?;
        }
        Ok(())
    }

    fn query_monitors(&self) -> Vec<Monitor> {
        if let (Some(major), Some(minor)) = (self.randr_major, self.randr_minor) {
            if (major > 1 || (major == 1 && minor >= 5))
                && let Ok(cookie) = randr::get_monitors(&*self.conn, self.root, true)
                && let Ok(reply) = cookie.reply()
            {
                let monitors: Vec<Monitor> = reply
                    .monitors
                    .into_iter()
                    .filter(|monitor| monitor.width > 0 && monitor.height > 0)
                    .map(|monitor| Monitor {
                        x: i32::from(monitor.x),
                        y: i32::from(monitor.y),
                        width: u32::from(monitor.width),
                        height: u32::from(monitor.height),
                        primary: monitor.primary,
                    })
                    .collect();
                if !monitors.is_empty() {
                    return monitors;
                }
            }
            if (major > 1 || (major == 1 && minor >= 2))
                && let Ok(cookie) = randr::get_screen_resources_current(&*self.conn, self.root)
                && let Ok(resources) = cookie.reply()
            {
                let mut monitors = Vec::new();
                for crtc in resources.crtcs {
                    if let Ok(cookie) =
                        randr::get_crtc_info(&*self.conn, crtc, resources.config_timestamp)
                        && let Ok(info) = cookie.reply()
                        && info.width > 0
                        && info.height > 0
                        && !info.outputs.is_empty()
                    {
                        let candidate = Monitor {
                            x: i32::from(info.x),
                            y: i32::from(info.y),
                            width: u32::from(info.width),
                            height: u32::from(info.height),
                            primary: false,
                        };
                        if !monitors.contains(&candidate) {
                            monitors.push(candidate);
                        }
                    }
                }
                if !monitors.is_empty() {
                    return monitors;
                }
            }
        }
        vec![self.fallback_monitor()]
    }

    fn fallback_monitor(&self) -> Monitor {
        let screen = &self.conn.setup().roots[self.screen_num];
        Monitor {
            x: 0,
            y: 0,
            width: u32::from(screen.width_in_pixels),
            height: u32::from(screen.height_in_pixels),
            primary: true,
        }
    }

    fn active_monitor(&self) -> Monitor {
        let fallback = self.fallback_monitor();
        let monitors = self.query_monitors();
        let pointer = self
            .conn
            .query_pointer(self.root)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .map(|reply| (i32::from(reply.root_x), i32::from(reply.root_y)));
        let focused_center = self
            .conn
            .get_property(
                false,
                self.root,
                self.atoms._NET_ACTIVE_WINDOW,
                AtomEnum::WINDOW,
                0,
                1,
            )
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .and_then(|reply| reply.value32().and_then(|mut it| it.next()))
            .filter(|&win| win != 0 && win != self.root)
            .and_then(|win| {
                let geom = self.conn.get_geometry(win).ok()?.reply().ok()?;
                let pos = self
                    .conn
                    .translate_coordinates(win, self.root, 0, 0)
                    .ok()?
                    .reply()
                    .ok()?;
                Some((
                    i32::from(pos.dst_x) + i32::from(geom.width) / 2,
                    i32::from(pos.dst_y) + i32::from(geom.height) / 2,
                ))
            });
        pick_monitor(&monitors, pointer, focused_center, fallback)
    }

    fn compositor_active(&self) -> bool {
        self.conn
            .get_selection_owner(self.cm_atom)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .is_some_and(|reply| reply.owner != 0)
    }

    /// Detect compositor-advertised blur support via EWMH `_NET_SUPPORTED`
    /// without relying on WM names or desktop-specific user configuration.
    fn detect_blur_support(&self, composited: bool) -> bool {
        if !composited {
            return false;
        }
        let Ok(cookie) = self.conn.get_property(
            false,
            self.root,
            self.atoms._NET_SUPPORTED,
            self.atoms.ATOM,
            0,
            1024,
        ) else {
            return false;
        };
        let Ok(reply) = cookie.reply() else {
            return false;
        };
        reply.value32().is_some_and(|mut atoms| {
            atoms.any(|atom| atom == self.atoms._KDE_NET_WM_BLUR_BEHIND_REGION)
        })
    }

    fn show_window(&mut self, owner: std::os::unix::net::UnixDatagram) -> Result<(), String> {
        #[cfg(feature = "probe")]
        tick("present");
        let scale = detect_scale(&self.conn, self.root, self.atoms.RESOURCE_MANAGER);
        let composited = self.compositor_active();
        let screen = &self.conn.setup().roots[self.screen_num];
        let format = choose_visual_format(screen, composited);
        let shadow = if format.composited {
            draw::ShadowMargins::AMBIENT
        } else {
            draw::ShadowMargins::ZERO
        };
        self.app.settings = crate::config::load();
        self.app.blur_active = format.composited
            && (self.settings.blur.external()
                || (self.settings.blur == crate::config::Blur::Auto
                    && self.detect_blur_support(true)));

        self.reload_catalog();
        self.reload_history();
        self.reset_for_presentation();

        let (height, pixel_width, pixel_height, _) = self.app.frame_geometry(scale, shadow)?;
        let panel_px_w = ((draw::WIDTH as f32) * scale).round().max(1.0) as u32;
        let max_pixel_height = ((panel_height(self.settings.rows) as f32) * scale)
            .round()
            .max(1.0) as u32;
        let monitor = self.active_monitor();
        let (panel_x, panel_y) = panel_origin(monitor, panel_px_w, max_pixel_height);
        let x = panel_x - (shadow.left as f32 * scale).round() as i32;
        let y = panel_y - (shadow.top as f32 * scale).round() as i32;

        let window = self
            .conn
            .generate_id()
            .map_err(|error| format!("could not allocate X11 window ID: {error}"))?;
        let gc = self
            .conn
            .generate_id()
            .map_err(|error| format!("could not allocate X11 GC ID: {error}"))?;
        let colormap = if format.composited {
            let cmap = self
                .conn
                .generate_id()
                .map_err(|error| format!("could not allocate X11 colormap ID: {error}"))?;
            self.conn
                .create_colormap(xproto::ColormapAlloc::NONE, cmap, self.root, format.visual)
                .map_err(|error| format!("could not create X11 colormap: {error}"))?;
            Some(cmap)
        } else {
            None
        };
        let event_mask = EventMask::EXPOSURE
            | EventMask::KEY_PRESS
            | EventMask::KEY_RELEASE
            | EventMask::BUTTON_PRESS
            | EventMask::BUTTON_RELEASE
            | EventMask::POINTER_MOTION
            | EventMask::ENTER_WINDOW
            | EventMask::LEAVE_WINDOW
            | EventMask::FOCUS_CHANGE
            | EventMask::STRUCTURE_NOTIFY
            | EventMask::PROPERTY_CHANGE;
        let mut aux = CreateWindowAux::new()
            .event_mask(event_mask)
            .border_pixel(0)
            .background_pixel(0);
        if let Some(cmap) = colormap {
            aux = aux.colormap(cmap);
        }
        self.conn
            .create_window(
                format.depth,
                window,
                self.root,
                x.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
                y.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
                pixel_width.min(u16::MAX as u32) as u16,
                pixel_height.min(u16::MAX as u32) as u16,
                0,
                WindowClass::INPUT_OUTPUT,
                format.visual,
                &aux,
            )
            .map_err(|error| format!("could not create X11 window: {error}"))?;
        self.conn
            .create_gc(gc, window, &xproto::CreateGCAux::new())
            .map_err(|error| format!("could not create X11 graphics context: {error}"))?;

        self.set_window_properties(window, pixel_width, pixel_height)?;
        if self.app.blur_active && self.app.settings.blur == crate::config::Blur::Auto {
            self.apply_blur_region(window, height, shadow, scale);
        } else if !format.composited && self.shape_ext {
            self.apply_shape_mask(window, pixel_width, pixel_height, scale);
        }

        self.presented = Some(Presented {
            window,
            gc,
            colormap,
            format,
            shadow,
            scale,
            anchor_x: x,
            anchor_y: y,
            width: pixel_width,
            height: pixel_height,
            mapped: false,
            had_focus: false,
            rgba_buf: Vec::new(),
            frame_buf: Vec::new(),
            last_time: x11rb::CURRENT_TIME,
            _owner: owner,
            #[cfg(feature = "probe")]
            probe_frame_pending: true,
        });
        #[cfg(feature = "probe")]
        tick("surface_created");

        let _ = self.conn.map_window(window);
        // Request focus through EWMH for compliant window managers; MapNotify
        // additionally calls SetInputFocus for minimal/bare X servers.
        self.send_active_window_request(window);
        let _ = self.draw_window();
        let _ = height;
        self.conn
            .flush()
            .map_err(|error| format!("could not flush X11 requests: {error}"))?;
        if self.keyboard.xkb_ext {
            self.keyboard.sync_xkb_state(&self.conn);
        }
        Ok(())
    }

    fn set_window_properties(&self, window: Window, width: u32, height: u32) -> Result<(), String> {
        let _ = self.conn.change_property8(
            PropMode::REPLACE,
            window,
            self.atoms.WM_NAME,
            AtomEnum::STRING,
            b"Lilt",
        );
        let _ = self.conn.change_property8(
            PropMode::REPLACE,
            window,
            self.atoms._NET_WM_NAME,
            self.atoms.UTF8_STRING,
            b"Lilt",
        );
        let _ = self.conn.change_property8(
            PropMode::REPLACE,
            window,
            self.atoms.WM_CLASS,
            AtomEnum::STRING,
            b"lilt\0Lilt\0",
        );
        let _ = self.conn.change_property32(
            PropMode::REPLACE,
            window,
            self.atoms._NET_WM_PID,
            self.atoms.CARDINAL,
            &[std::process::id()],
        );
        let _ = self.conn.change_property32(
            PropMode::REPLACE,
            window,
            self.atoms.WM_PROTOCOLS,
            self.atoms.ATOM,
            &[self.atoms.WM_DELETE_WINDOW],
        );
        let _ = self.conn.change_property32(
            PropMode::REPLACE,
            window,
            self.atoms._NET_WM_WINDOW_TYPE,
            self.atoms.ATOM,
            &[self.atoms._NET_WM_WINDOW_TYPE_DIALOG],
        );
        let _ = self.conn.change_property32(
            PropMode::REPLACE,
            window,
            self.atoms._NET_WM_STATE,
            self.atoms.ATOM,
            &[
                self.atoms._NET_WM_STATE_ABOVE,
                self.atoms._NET_WM_STATE_SKIP_TASKBAR,
                self.atoms._NET_WM_STATE_SKIP_PAGER,
                self.atoms._NET_WM_STATE_STICKY,
            ],
        );
        // Request a borderless window on Motif-aware WMs (Openbox, XFCE,
        // KWin, Mutter, Marco, Muffin, i3).
        let _ = self.conn.change_property32(
            PropMode::REPLACE,
            window,
            self.atoms._MOTIF_WM_HINTS,
            self.atoms._MOTIF_WM_HINTS,
            &[2, 0, 0, 0, 0],
        );
        let _ = self.conn.change_property32(
            PropMode::REPLACE,
            window,
            self.atoms.WM_HINTS,
            self.atoms.WM_HINTS,
            &wm_hints(),
        );
        let _ = self.conn.change_property32(
            PropMode::REPLACE,
            window,
            self.atoms.WM_NORMAL_HINTS,
            AtomEnum::WM_SIZE_HINTS,
            &wm_size_hints(width, height),
        );
        Ok(())
    }

    fn send_active_window_request(&self, window: Window) {
        let event = ClientMessageEvent::new(
            32,
            window,
            self.atoms._NET_ACTIVE_WINDOW,
            [2, x11rb::CURRENT_TIME, 0, 0, 0],
        );
        let _ = self.conn.send_event(
            false,
            self.root,
            EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
            event,
        );
    }

    fn apply_blur_region(
        &self,
        window: Window,
        panel_h: u32,
        shadow: draw::ShadowMargins,
        scale: f32,
    ) {
        let ox = (shadow.left as f32 * scale).round() as i32;
        let oy = (shadow.top as f32 * scale).round() as i32;
        let pw = (draw::WIDTH as f32 * scale).round().max(1.0) as u32;
        let ph = (panel_h as f32 * scale).round().max(1.0) as u32;
        let spans = rounded_region_spans(pw, ph, draw::CORNER_RADIUS * scale, true);
        let mut data = Vec::with_capacity(spans.len() * 4);
        for (x, y, w, h) in spans {
            data.push((ox + x).max(0) as u32);
            data.push((oy + y).max(0) as u32);
            data.push(w);
            data.push(h);
        }
        if !data.is_empty() {
            let _ = self.conn.change_property32(
                PropMode::REPLACE,
                window,
                self.atoms._KDE_NET_WM_BLUR_BEHIND_REGION,
                self.atoms.CARDINAL,
                &data,
            );
        }
    }

    fn apply_shape_mask(&self, window: Window, width: u32, height: u32, scale: f32) {
        let rects = corner_rects(width, height, draw::CORNER_RADIUS * scale);
        if !rects.is_empty() {
            let _ = shape::rectangles(
                &*self.conn,
                SO::SET,
                SK::BOUNDING,
                ClipOrdering::Y_SORTED,
                window,
                0,
                0,
                &rects,
            );
        }
    }

    fn hide_window(&mut self) {
        #[cfg(not(feature = "probe"))]
        self.cancel_launch_listener();
        self.cancel_paste();
        self.stop_caret_timer();
        self.pointer_pressed = None;
        self.keyboard.reset_focus();
        self.modifiers = Modifiers::default();
        let Some(presented) = self.presented.take() else {
            return;
        };
        let _ = self.conn.unmap_window(presented.window);
        let _ = self.conn.free_gc(presented.gc);
        if let Some(cmap) = presented.colormap {
            let _ = self.conn.free_colormap(cmap);
        }
        let _ = self.conn.destroy_window(presented.window);
        let _ = self.conn.flush();
    }

    fn dismiss(&mut self) {
        self.hide_window();
        self.failed = false;
        if !self.resident {
            self.exit = true;
        }
    }

    fn stop_caret_timer(&mut self) {
        if let Some(token) = self.caret_timer.take() {
            self.loop_handle.remove(token);
        }
        self.caret_visible = true;
    }

    fn restart_caret_timer(&mut self) {
        self.stop_caret_timer();
        if self.query.is_empty() || self.query_selected || self.presented.is_none() {
            return;
        }
        let timer = Timer::from_duration(CARET_BLINK_INTERVAL);
        match self
            .loop_handle
            .insert_source(timer, |_, _, state: &mut State| {
                state.caret_visible = !state.caret_visible;
                let drawable = state.presented.as_ref().is_some_and(|p| p.mapped);
                if drawable
                    && !state.query.is_empty()
                    && !state.query_selected
                    && let Err(error) = state.draw_window()
                {
                    state.fail(error);
                }
                TimeoutAction::ToDuration(CARET_BLINK_INTERVAL)
            }) {
            Ok(token) => self.caret_timer = Some(token),
            Err(error) => eprintln!("Lilt: could not start caret timer: {error}"),
        }
    }

    fn finish_edit(&mut self) {
        self.restart_caret_timer();
        self.redraw();
    }

    fn redraw(&mut self) {
        if let Err(error) = self.draw_window() {
            self.fail(error);
        }
    }

    fn draw_window(&mut self) -> Result<(), String> {
        let Some((scale, shadow)) = self.presented.as_ref().map(|p| (p.scale, p.shadow)) else {
            return Ok(());
        };
        let (height, pixel_width, pixel_height, bytes_len) =
            self.app.frame_geometry(scale, shadow)?;
        let Some(mut rgba) = self
            .presented
            .as_mut()
            .map(|p| std::mem::take(&mut p.rgba_buf))
        else {
            return Ok(());
        };
        rgba.resize(bytes_len, 0);
        let render_result =
            self.app
                .render_canvas(&mut rgba, pixel_width, pixel_height, scale, shadow);
        let byte_order = self.conn.setup().image_byte_order;
        let Some(presented) = self.presented.as_mut() else {
            return render_result;
        };
        if let Err(error) = render_result {
            presented.rgba_buf = rgba;
            return Err(error);
        }
        let bpp = bits_per_pixel_for_depth(&self.conn, presented.format.depth);
        format_x11_pixels(
            &rgba,
            &mut presented.frame_buf,
            presented.format,
            bpp,
            byte_order,
        );
        presented.rgba_buf = rgba;
        let resized = presented.width != pixel_width || presented.height != pixel_height;
        if resized {
            presented.width = pixel_width;
            presented.height = pixel_height;
            let _ = self.conn.change_property32(
                PropMode::REPLACE,
                presented.window,
                self.atoms.WM_NORMAL_HINTS,
                AtomEnum::WM_SIZE_HINTS,
                &wm_size_hints(pixel_width, pixel_height),
            );
            let _ = self.conn.configure_window(
                presented.window,
                &ConfigureWindowAux::new()
                    .x(presented.anchor_x)
                    .y(presented.anchor_y)
                    .width(pixel_width)
                    .height(pixel_height),
            );
            if self.app.blur_active && self.app.settings.blur == crate::config::Blur::Auto {
                let win = presented.window;
                let format_scale = presented.scale;
                let shadow = presented.shadow;
                self.apply_blur_region(win, height, shadow, format_scale);
            } else if !presented.format.composited && self.shape_ext {
                let win = presented.window;
                let format_scale = presented.scale;
                self.apply_shape_mask(win, pixel_width, pixel_height, format_scale);
            }
        }
        self.blit_current()?;
        #[cfg(feature = "probe")]
        if let Some(presented) = self.presented.as_ref()
            && presented.mapped
            && presented.probe_frame_pending
        {
            let _ = self.conn.sync();
            self.finish_probe_frame();
        }
        self.conn
            .flush()
            .map_err(|error| format!("could not flush X11 requests: {error}"))
    }

    fn blit_current(&self) -> Result<(), String> {
        let Some(presented) = self.presented.as_ref() else {
            return Ok(());
        };
        if presented.frame_buf.is_empty() || presented.width == 0 || presented.height == 0 {
            return Ok(());
        }
        let bpp = bits_per_pixel_for_depth(&self.conn, presented.format.depth);
        let stride = (presented.width as usize) * (bpp as usize / 8).max(1);
        if stride == 0 {
            return Ok(());
        }
        let max_req = self.conn.maximum_request_bytes().saturating_sub(64);
        let rows_per_chunk = (max_req / stride).max(1).min(presented.height as usize);
        let mut y = 0usize;
        while y < presented.height as usize {
            let chunk_h = rows_per_chunk.min(presented.height as usize - y);
            let start = y * stride;
            let end = start + chunk_h * stride;
            if end > presented.frame_buf.len() {
                break;
            }
            self.conn
                .put_image(
                    ImageFormat::Z_PIXMAP,
                    presented.window,
                    presented.gc,
                    presented.width.min(u16::MAX as u32) as u16,
                    chunk_h.min(u16::MAX as usize) as u16,
                    0,
                    y.min(i16::MAX as usize) as i16,
                    0,
                    presented.format.depth,
                    &presented.frame_buf[start..end],
                )
                .map_err(|error| format!("could not present X11 frame: {error}"))?;
            y += chunk_h;
        }
        Ok(())
    }

    #[cfg(feature = "probe")]
    fn finish_probe_frame(&mut self) {
        let Some(presented) = self.presented.as_mut() else {
            return;
        };
        if !presented.probe_frame_pending {
            return;
        }
        presented.probe_frame_pending = false;
        let scale_120 = (presented.scale * 120.0).round() as u32;
        let width = presented.width;
        let height = presented.height;
        tick("frame");
        let stamp = now_micros();
        lilt::sample_visible();
        if std::env::var_os("LILT_PROBE_SCALE").is_some() {
            println!("scale {scale_120} width {width} height {height}");
        }
        self.hide_window();
        println!("frame {stamp}");
        use std::io::Write;
        let _ = std::io::stdout().flush();
        if !self.resident {
            self.exit = true;
        }
    }

    fn launch_slot(&mut self, slot: usize) {
        let Some(index) = visible_index(&self.hits, slot) else {
            return;
        };
        #[cfg(feature = "probe")]
        {
            let _ = index;
            self.dismiss();
        }
        #[cfg(not(feature = "probe"))]
        {
            if self.pending_launch.is_some() {
                return;
            }
            let app = self.index.app(index).clone();
            if let Err(reason) = self.start_launch(app) {
                self.finish_launch(Err(reason));
            }
        }
    }

    #[cfg(not(feature = "probe"))]
    fn start_launch(&mut self, app: lilt::catalog::App) -> Result<(), String> {
        let (tx, rx) = calloop::channel::channel();
        let token = self
            .loop_handle
            .insert_source(rx, |event, _, state: &mut State| match event {
                ChannelEvent::Msg(result) => state.finish_launch(result),
                ChannelEvent::Closed if state.pending_launch.is_some() => {
                    state.finish_launch(Err("Launch worker stopped".into()));
                }
                ChannelEvent::Closed => {}
            })
            .map_err(|error| format!("Cannot watch launch worker: {error:?}"))?;
        self.pending_launch = Some(token);
        if let Err(error) = super::app::spawn_launch_worker(app, None, tx) {
            self.cancel_launch_listener();
            return Err(error);
        }
        Ok(())
    }

    #[cfg(not(feature = "probe"))]
    fn cancel_launch_listener(&mut self) {
        if let Some(token) = self.pending_launch.take() {
            self.loop_handle.remove(token);
        }
    }

    #[cfg(not(feature = "probe"))]
    fn finish_launch(&mut self, result: Result<(), String>) {
        self.cancel_launch_listener();
        if let Err(reason) = result {
            eprintln!("Lilt: {reason}");
            self.failed = true;
            self.refresh_hits();
            self.redraw();
        } else {
            self.dismiss();
        }
    }

    fn cancel_paste(&mut self) {
        if let Some(paste) = self.pending_paste.take() {
            self.loop_handle.remove(paste.timer);
        }
    }

    fn request_paste(&mut self) {
        if self.pending_paste.is_some() {
            return;
        }
        let Some((window, time)) = self.presented.as_ref().map(|p| (p.window, p.last_time)) else {
            return;
        };
        let has_owner = self
            .conn
            .get_selection_owner(self.atoms.CLIPBOARD)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .is_some_and(|reply| reply.owner != 0);
        if !has_owner {
            return;
        }
        let _ = self.conn.delete_property(window, self.atoms.LILT_CLIPBOARD);
        let _ = self.conn.convert_selection(
            window,
            self.atoms.CLIPBOARD,
            self.atoms.TARGETS,
            self.atoms.LILT_CLIPBOARD,
            time,
        );
        let _ = self.conn.flush();
        let Ok(timer) = self.loop_handle.insert_source(
            Timer::from_duration(PASTE_TIMEOUT),
            |_, _, state: &mut State| {
                state.cancel_paste();
                TimeoutAction::Drop
            },
        ) else {
            return;
        };
        self.pending_paste = Some(PendingPaste {
            phase: PastePhase::Targets,
            timer,
        });
    }

    fn finish_paste(&mut self, text: Result<String, String>) {
        self.cancel_paste();
        match text {
            Ok(text) => {
                if self.app.apply_paste(&text) {
                    self.finish_edit();
                }
            }
            Err(reason) => eprintln!("Lilt: {reason}"),
        }
    }

    fn handle_selection_notify(&mut self, event: xproto::SelectionNotifyEvent) {
        let Some(window) = self.presented.as_ref().map(|p| p.window) else {
            return;
        };
        if event.requestor != window || event.selection != self.atoms.CLIPBOARD {
            return;
        }
        let Some(phase) = self.pending_paste.as_ref().map(|p| match &p.phase {
            PastePhase::Targets => (0u8, 0, false),
            PastePhase::Value {
                target,
                fallback_utf8,
            } => (1u8, *target, *fallback_utf8),
            PastePhase::Incr { target, .. } => (2u8, *target, false),
        }) else {
            return;
        };
        if phase.0 == 2 {
            return;
        }
        if event.property == 0 {
            if phase.0 == 0 {
                // Some minimal clipboard owners omit TARGETS; try UTF8_STRING once.
                if let Some(paste) = self.pending_paste.as_mut() {
                    paste.phase = PastePhase::Value {
                        target: self.atoms.UTF8_STRING,
                        fallback_utf8: true,
                    };
                }
                let _ = self.conn.delete_property(window, self.atoms.LILT_CLIPBOARD);
                let _ = self.conn.convert_selection(
                    window,
                    self.atoms.CLIPBOARD,
                    self.atoms.UTF8_STRING,
                    self.atoms.LILT_CLIPBOARD,
                    event.time,
                );
                let _ = self.conn.flush();
            } else {
                self.cancel_paste();
            }
            return;
        }
        if event.property != self.atoms.LILT_CLIPBOARD {
            return;
        }
        if phase.0 == 0 {
            let reply = self
                .conn
                .get_property(
                    true,
                    window,
                    self.atoms.LILT_CLIPBOARD,
                    self.atoms.ATOM,
                    0,
                    4096,
                )
                .ok()
                .and_then(|cookie| cookie.reply().ok());
            let Some(reply) = reply else {
                self.cancel_paste();
                return;
            };
            let mut names = Vec::new();
            let mut atom_by_name = Vec::new();
            if let Some(atoms) = reply.value32() {
                for atom in atoms.take(128) {
                    if let Ok(cookie) = self.conn.get_atom_name(atom)
                        && let Ok(name_reply) = cookie.reply()
                        && let Ok(name) = String::from_utf8(name_reply.name)
                    {
                        atom_by_name.push((name.clone(), atom));
                        names.push(name);
                    }
                }
            }
            let chosen = pick_paste_mime(&names).and_then(|chosen| {
                atom_by_name
                    .into_iter()
                    .find(|(name, _)| *name == chosen)
                    .map(|(_, atom)| atom)
            });
            let Some(target) = chosen else {
                self.cancel_paste();
                return;
            };
            if let Some(paste) = self.pending_paste.as_mut() {
                paste.phase = PastePhase::Value {
                    target,
                    fallback_utf8: false,
                };
            }
            let _ = self.conn.convert_selection(
                window,
                self.atoms.CLIPBOARD,
                target,
                self.atoms.LILT_CLIPBOARD,
                event.time,
            );
            let _ = self.conn.flush();
            return;
        }

        let target = phase.1;
        let reply = self
            .conn
            .get_property(
                true,
                window,
                self.atoms.LILT_CLIPBOARD,
                AtomEnum::ANY,
                0,
                MAX_PROPERTY_BYTES / 4 + 1,
            )
            .ok()
            .and_then(|cookie| cookie.reply().ok());
        let Some(reply) = reply else {
            self.cancel_paste();
            return;
        };
        if reply.type_ == self.atoms.INCR {
            if let Some(paste) = self.pending_paste.as_mut() {
                paste.phase = PastePhase::Incr {
                    target,
                    buffer: Vec::new(),
                };
            }
            let _ = self.conn.flush();
            return;
        }
        if reply.bytes_after > 0 || reply.value.len() > MAX_PASTE_BYTES {
            self.finish_paste(Err(format!(
                "Could not read clipboard text: input exceeds the {MAX_PASTE_BYTES} byte limit"
            )));
            return;
        }
        let latin1 = target == self.atoms.STRING;
        self.finish_paste(decode_clipboard_bytes(&reply.value, latin1));
    }

    fn handle_incr_property(&mut self, window: Window, atom: Atom, state: Property) {
        if state != Property::NEW_VALUE || atom != self.atoms.LILT_CLIPBOARD {
            return;
        }
        let matches = self
            .presented
            .as_ref()
            .is_some_and(|presented| presented.window == window)
            && matches!(
                self.pending_paste.as_ref().map(|p| &p.phase),
                Some(PastePhase::Incr { .. })
            );
        if !matches {
            return;
        }
        let reply = self
            .conn
            .get_property(
                true,
                window,
                self.atoms.LILT_CLIPBOARD,
                AtomEnum::ANY,
                0,
                MAX_PROPERTY_BYTES / 4 + 1,
            )
            .ok()
            .and_then(|cookie| cookie.reply().ok());
        let Some(reply) = reply else {
            self.cancel_paste();
            return;
        };
        if reply.value.is_empty() {
            let (target, buffer) = match self.pending_paste.as_mut().map(|p| &mut p.phase) {
                Some(PastePhase::Incr { target, buffer }) => (*target, std::mem::take(buffer)),
                _ => return,
            };
            self.finish_paste(decode_clipboard_bytes(&buffer, target == self.atoms.STRING));
            return;
        }
        let overflow = if let Some(PastePhase::Incr { buffer, .. }) =
            self.pending_paste.as_mut().map(|p| &mut p.phase)
        {
            if reply.bytes_after > 0
                || buffer.len().saturating_add(reply.value.len()) > MAX_PASTE_BYTES
            {
                true
            } else {
                buffer.extend_from_slice(&reply.value);
                false
            }
        } else {
            return;
        };
        if overflow {
            self.finish_paste(Err(format!(
                "Could not read clipboard text: input exceeds the {MAX_PASTE_BYTES} byte limit"
            )));
        } else {
            let _ = self.conn.flush();
        }
    }

    fn handle_pointer(&mut self, window: Window, x: i16, y: i16, kind: PointerKind) {
        let Some((scale, shadow)) = self
            .presented
            .as_ref()
            .filter(|presented| presented.window == window)
            .map(|presented| (presented.scale, presented.shadow))
        else {
            return;
        };
        let action = pointer_action(
            &mut self.pointer_pressed,
            &self.app.hits,
            f32::from(x) / scale - shadow.left as f32,
            f32::from(y) / scale - shadow.top as f32,
            kind,
        );
        match action {
            PointerAction::None => {}
            PointerAction::Select(slot) => {
                if self.app.select_slot(slot) {
                    self.redraw();
                }
            }
            PointerAction::Launch(slot) => self.launch_slot(slot),
        }
    }

    fn handle_key_press(&mut self, event: xproto::KeyPressEvent) {
        let Some(presented) = self.presented.as_mut() else {
            return;
        };
        if event.event != presented.window {
            return;
        }
        presented.last_time = event.time;
        let repeat = self.keyboard.press_is_repeat(event.detail);
        let (keysym, text, modifiers) = self
            .keyboard
            .translate_press(event.detail, event.state.into());
        self.modifiers = modifiers;
        match self.app.interpret_key(keysym, text.as_deref(), repeat) {
            KeyOutcome::Ignore => {}
            KeyOutcome::Dismiss => self.dismiss(),
            KeyOutcome::Launch(slot) => self.launch_slot(slot),
            KeyOutcome::Paste => self.request_paste(),
            KeyOutcome::Redraw => self.redraw(),
            KeyOutcome::Edited => self.finish_edit(),
            KeyOutcome::SelectionChanged => {
                self.stop_caret_timer();
                self.redraw();
            }
            KeyOutcome::CaretReset => self.restart_caret_timer(),
        }
    }

    fn handle_key_release(&mut self, event: xproto::KeyReleaseEvent) {
        if !self.keyboard.detectable_repeat {
            // Core X11 without detectable auto-repeat emits a synthetic
            // KeyRelease + KeyPress pair with identical time and keycode.
            if let Ok(Some(next)) = self.conn.poll_for_event() {
                if let X11Event::KeyPress(ref press) = next
                    && press.time == event.time
                    && press.detail == event.detail
                {
                    self.pending_events.push_back(next);
                    return;
                }
                self.pending_events.push_back(next);
            }
        }
        self.keyboard.release_key(event.detail);
    }

    fn refresh_layout_for_env_change(&mut self) {
        let Some((window, shadow)) = self.presented.as_ref().map(|p| (p.window, p.shadow)) else {
            return;
        };
        let scale = detect_scale(&self.conn, self.root, self.atoms.RESOURCE_MANAGER);
        let panel_px_w = ((draw::WIDTH as f32) * scale).round().max(1.0) as u32;
        let max_pixel_height = ((panel_height(self.settings.rows) as f32) * scale)
            .round()
            .max(1.0) as u32;
        let monitor = self.active_monitor();
        let (panel_x, panel_y) = panel_origin(monitor, panel_px_w, max_pixel_height);
        let x = panel_x - (shadow.left as f32 * scale).round() as i32;
        let y = panel_y - (shadow.top as f32 * scale).round() as i32;
        if let Some(presented) = self.presented.as_mut() {
            presented.scale = scale;
            presented.anchor_x = x;
            presented.anchor_y = y;
        }
        let _ = self
            .conn
            .configure_window(window, &ConfigureWindowAux::new().x(x).y(y));
        self.redraw();
    }

    fn next_event(&mut self) -> Result<Option<X11Event>, String> {
        if let Some(event) = self.pending_events.pop_front() {
            return Ok(Some(event));
        }
        self.conn
            .poll_for_event()
            .map_err(|error| format!("X11 connection lost: {error}"))
    }

    fn drain_events(&mut self) {
        while !self.exit {
            let event = match self.next_event() {
                Ok(Some(event)) => event,
                Ok(None) => break,
                Err(error) => {
                    self.fail(error);
                    break;
                }
            };
            self.dispatch_event(event);
        }
        let _ = self.conn.flush();
    }

    fn dispatch_event(&mut self, event: X11Event) {
        match event {
            X11Event::Expose(ev) => {
                if ev.count == 0
                    && self
                        .presented
                        .as_ref()
                        .is_some_and(|p| p.window == ev.window)
                {
                    let _ = self.blit_current();
                }
            }
            X11Event::MapNotify(ev) => {
                if let Some(presented) = self.presented.as_mut()
                    && presented.window == ev.window
                {
                    presented.mapped = true;
                    // On bare Xvfb or WMs that do not focus mapped dialogs
                    // immediately, request keyboard focus once mapped.
                    let _ = self.conn.set_input_focus(
                        InputFocus::PARENT,
                        ev.window,
                        x11rb::CURRENT_TIME,
                    );
                    let _ = self.blit_current();
                    #[cfg(feature = "probe")]
                    if self
                        .presented
                        .as_ref()
                        .is_some_and(|p| p.probe_frame_pending)
                    {
                        let _ = self.conn.sync();
                        self.finish_probe_frame();
                    }
                    let _ = self.conn.flush();
                }
            }
            X11Event::UnmapNotify(ev) => {
                if self
                    .presented
                    .as_ref()
                    .is_some_and(|p| p.window == ev.window && p.mapped)
                {
                    #[cfg(not(feature = "probe"))]
                    self.dismiss();
                }
            }
            X11Event::DestroyNotify(ev) => {
                if self
                    .presented
                    .as_ref()
                    .is_some_and(|p| p.window == ev.window)
                {
                    #[cfg(not(feature = "probe"))]
                    self.dismiss();
                }
            }
            X11Event::FocusIn(ev) => {
                if let Some(presented) = self.presented.as_mut()
                    && presented.window == ev.event
                {
                    presented.had_focus = true;
                    if self.keyboard.xkb_ext {
                        self.keyboard.sync_xkb_state(&self.conn);
                    }
                }
            }
            X11Event::FocusOut(ev) => {
                let had_focus = self
                    .presented
                    .as_ref()
                    .filter(|p| p.window == ev.event)
                    .map(|p| p.had_focus);
                if let Some(had_focus) = had_focus
                    && ev.mode == NotifyMode::NORMAL
                    && !matches!(ev.detail, NotifyDetail::INFERIOR | NotifyDetail::POINTER)
                {
                    self.keyboard.reset_focus();
                    self.modifiers = Modifiers::default();
                    if had_focus {
                        #[cfg(not(feature = "probe"))]
                        self.dismiss();
                    }
                }
            }
            X11Event::ClientMessage(ev) => {
                if self
                    .presented
                    .as_ref()
                    .is_some_and(|p| p.window == ev.window)
                    && ev.type_ == self.atoms.WM_PROTOCOLS
                    && ev.data.as_data32()[0] == self.atoms.WM_DELETE_WINDOW
                {
                    self.dismiss();
                }
            }
            X11Event::KeyPress(ev) => self.handle_key_press(ev),
            X11Event::KeyRelease(ev) => self.handle_key_release(ev),
            X11Event::ButtonPress(ev) => {
                if let Some(presented) = self.presented.as_mut()
                    && presented.window == ev.event
                {
                    presented.last_time = ev.time;
                }
                let button = if ev.detail == 1 {
                    PointerButton::Left
                } else {
                    PointerButton::Other
                };
                self.handle_pointer(ev.event, ev.event_x, ev.event_y, PointerKind::Press(button));
            }
            X11Event::ButtonRelease(ev) => {
                if let Some(presented) = self.presented.as_mut()
                    && presented.window == ev.event
                {
                    presented.last_time = ev.time;
                }
                let button = if ev.detail == 1 {
                    PointerButton::Left
                } else {
                    PointerButton::Other
                };
                self.handle_pointer(
                    ev.event,
                    ev.event_x,
                    ev.event_y,
                    PointerKind::Release(button),
                );
            }
            X11Event::MotionNotify(ev) => {
                if let Some(presented) = self.presented.as_mut()
                    && presented.window == ev.event
                {
                    presented.last_time = ev.time;
                }
                self.handle_pointer(ev.event, ev.event_x, ev.event_y, PointerKind::Motion);
            }
            X11Event::EnterNotify(ev) => {
                self.handle_pointer(ev.event, ev.event_x, ev.event_y, PointerKind::Enter);
            }
            X11Event::LeaveNotify(ev) => {
                self.handle_pointer(ev.event, ev.event_x, ev.event_y, PointerKind::Leave);
            }
            X11Event::SelectionNotify(ev) => self.handle_selection_notify(ev),
            X11Event::PropertyNotify(ev) => {
                if ev.window == self.root {
                    if ev.atom == self.atoms._XKB_RULES_NAMES {
                        self.keyboard
                            .reload(&self.conn, self.root, self.atoms._XKB_RULES_NAMES);
                    } else if ev.atom == self.atoms.RESOURCE_MANAGER {
                        self.refresh_layout_for_env_change();
                    } else if ev.atom == self.atoms._NET_SUPPORTED
                        && self.settings.blur == crate::config::Blur::Auto
                        && let Some((win, composited, scale, shadow)) = self
                            .presented
                            .as_ref()
                            .map(|p| (p.window, p.format.composited, p.scale, p.shadow))
                    {
                        let supported = self.detect_blur_support(composited);
                        if supported != self.app.blur_active {
                            self.app.blur_active = supported;
                            if supported {
                                let h = super::app::layout_height(&self.app.hits);
                                self.apply_blur_region(win, h, shadow, scale);
                            } else {
                                let _ = self.conn.delete_property(
                                    win,
                                    self.atoms._KDE_NET_WM_BLUR_BEHIND_REGION,
                                );
                            }
                            self.redraw();
                        }
                    }
                } else {
                    self.handle_incr_property(ev.window, ev.atom, ev.state);
                }
            }
            X11Event::RandrScreenChangeNotify(_) | X11Event::RandrNotify(_) => {
                self.refresh_layout_for_env_change();
            }
            X11Event::XkbNewKeyboardNotify(ev) => {
                if self
                    .keyboard
                    .core_device_id
                    .is_none_or(|id| ev.device_id == id)
                {
                    self.keyboard
                        .reload(&self.conn, self.root, self.atoms._XKB_RULES_NAMES);
                }
            }
            X11Event::XkbMapNotify(ev) => {
                if self
                    .keyboard
                    .core_device_id
                    .is_none_or(|id| ev.device_id == id)
                {
                    self.keyboard
                        .reload(&self.conn, self.root, self.atoms._XKB_RULES_NAMES);
                }
            }
            X11Event::XkbStateNotify(ev) => {
                self.keyboard.update_mask(
                    ev.base_mods.into(),
                    ev.latched_mods.into(),
                    ev.locked_mods.into(),
                    ev.base_group.max(0) as u32,
                    ev.latched_group.max(0) as u32,
                    u32::from(u8::from(ev.locked_group)),
                );
                self.modifiers = self.keyboard.modifiers();
            }
            X11Event::Error(err) => {
                // Transient races (e.g. SetInputFocus right as a window unmaps
                // or a clipboard owner exiting) must never crash the launcher.
                let _ = err;
            }
            _ => {}
        }
    }
}

fn setup(resident: bool) -> Result<(State, EventLoop<'static, State>), String> {
    let rows = crate::config::DEFAULT_ROWS;
    let display = std::env::var("DISPLAY").ok();
    let (conn, screen_num) = RustConnection::connect(display.as_deref())
        .map_err(|error| format!("could not connect to X11: {error}"))?;
    let conn = Arc::new(conn);
    let root = conn.setup().roots[screen_num].root;
    let atoms = Atoms::new(&*conn)
        .map_err(|error| format!("could not request X11 atoms: {error}"))?
        .reply()
        .map_err(|error| format!("could not intern X11 atoms: {error}"))?;
    let cm_name = format!("_NET_WM_CM_S{screen_num}");
    let cm_atom = conn
        .intern_atom(false, cm_name.as_bytes())
        .map_err(|error| format!("could not request compositor atom: {error}"))?
        .reply()
        .map_err(|error| format!("could not intern compositor atom: {error}"))?
        .atom;

    let (randr_major, randr_minor) = randr::query_version(&*conn, 1, 5)
        .ok()
        .and_then(|cookie| cookie.reply().ok())
        .map(|reply| (Some(reply.major_version), Some(reply.minor_version)))
        .unwrap_or((None, None));
    if randr_major.is_some() {
        let _ = randr::select_input(
            &*conn,
            root,
            NotifyMask::SCREEN_CHANGE | NotifyMask::CRTC_CHANGE | NotifyMask::OUTPUT_CHANGE,
        );
    }
    let shape_ext = conn
        .extension_information(shape::X11_EXTENSION_NAME)
        .ok()
        .flatten()
        .is_some()
        && shape::query_version(&*conn)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .is_some();
    let _ = conn.change_window_attributes(
        root,
        &ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE),
    );
    let keyboard = Keyboard::new(&conn, root, atoms._XKB_RULES_NAMES)?;
    let _ = conn.flush();

    let event_loop = EventLoop::<State>::try_new()
        .map_err(|error| format!("could not create event loop: {error}"))?;
    let loop_handle = event_loop.handle();
    let (icon_sender, icon_channel): (Sender<icons::IconEvent>, Channel<icons::IconEvent>) =
        calloop::channel::channel();
    loop_handle
        .insert_source(icon_channel, |event, _, state: &mut State| {
            if let ChannelEvent::Msg(event) = event {
                let redraw = state.icons.complete(event);
                let visible = state.presented.as_ref().is_some_and(|p| p.mapped);
                #[cfg(feature = "probe")]
                let visible = visible
                    && state
                        .presented
                        .as_ref()
                        .is_some_and(|p| !p.probe_frame_pending);
                if redraw && visible {
                    state.redraw();
                }
            }
        })
        .map_err(|error| format!("could not watch icon worker: {error:?}"))?;

    let app_id = application_id();
    let state = State {
        conn: Arc::clone(&conn),
        screen_num,
        root,
        atoms,
        cm_atom,
        randr_major,
        randr_minor,
        shape_ext,
        keyboard,
        loop_handle: loop_handle.clone(),
        pending_events: VecDeque::new(),
        pointer_pressed: None,
        caret_timer: None,
        pending_paste: None,
        #[cfg(not(feature = "probe"))]
        pending_launch: None,
        presented: None,
        app: App::new(
            resident,
            rows,
            app_id.clone(),
            icons::Cache::new(icon_sender),
        ),
    };

    if resident {
        let (sender, channel): (Sender<service::Command>, Channel<service::Command>) =
            calloop::channel::channel();
        loop_handle
            .insert_source(channel, |event, _, state: &mut State| match event {
                ChannelEvent::Msg(service::Command::Present(_token)) => {
                    if let Err(error) = state.present() {
                        state.fail(error);
                    }
                }
                ChannelEvent::Msg(service::Command::Quit) => state.exit = true,
                ChannelEvent::Closed => {}
            })
            .map_err(|error| format!("could not watch activation channel: {error:?}"))?;
        service::start(&app_id, sender)?;
    }

    loop_handle
        .insert_source(
            Generic::new(X11Source(conn), Interest::READ, Mode::Level),
            |_, _, state: &mut State| {
                state.drain_events();
                Ok(PostAction::Continue)
            },
        )
        .map_err(|error| format!("could not watch X11 socket: {error:?}"))?;

    Ok((state, event_loop))
}

pub(super) fn run(resident: bool) -> Result<(), String> {
    let owner = if resident {
        None
    } else {
        let Some(owner) = claim_panel(&application_id())? else {
            return Ok(());
        };
        Some(owner)
    };
    let (mut state, mut event_loop) = setup(resident)?;
    #[cfg(feature = "probe")]
    if resident {
        println!("ready");
        use std::io::Write;
        let _ = std::io::stdout().flush();
    }
    if let Some(owner) = owner {
        state.show_window(owner)?;
    }
    while !state.exit {
        // Replies requested inside handlers can pull X11 events into x11rb's
        // internal buffer; always drain and flush before returning to epoll.
        state.drain_events();
        if state.exit {
            break;
        }
        event_loop
            .dispatch(None, &mut state)
            .map_err(|error| format!("event loop failed: {error}"))?;
    }
    if let Some(error) = state.fatal.take() {
        return Err(error);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xkb_rules_names_parses_null_separated_fields() {
        let raw = b"evdev\0pc105\0us,ru\0,winkeys\0grp:alt_shift_toggle\0";
        assert_eq!(
            parse_xkb_rules_names(raw),
            (
                "evdev",
                "pc105",
                "us,ru",
                ",winkeys",
                Some("grp:alt_shift_toggle".into())
            )
        );
        assert_eq!(parse_xkb_rules_names(b""), ("", "", "", "", None));
    }

    #[test]
    fn xft_dpi_and_scale_env_parsing_are_bounded() {
        assert_eq!(parse_xft_dpi("Xft.dpi:\t144\n"), Some(1.5));
        assert_eq!(parse_xft_dpi("Xft.antialias: 1\nXft.dpi: 192"), Some(2.0));
        assert_eq!(parse_xft_dpi("Xft.dpi: 96"), Some(1.0));
        assert_eq!(parse_xft_dpi("Xft.dpi: 9999"), None);
        assert_eq!(parse_xft_dpi("Xft.dpi: NaN"), None);
        assert_eq!(parse_scale_value("1.25"), Some(1.25));
        assert_eq!(parse_scale_value("0"), None);
        assert_eq!(parse_scale_value("9.0"), None);
    }

    #[test]
    fn monitor_selection_prefers_pointer_then_focus_then_primary() {
        let left = Monitor {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
            primary: true,
        };
        let right = Monitor {
            x: 1920,
            y: 0,
            width: 2560,
            height: 1440,
            primary: false,
        };
        let monitors = [left, right];
        assert_eq!(
            pick_monitor(&monitors, Some((2100, 300)), Some((100, 100)), left),
            right
        );
        assert_eq!(
            pick_monitor(&monitors, None, Some((2500, 400)), left),
            right
        );
        assert_eq!(pick_monitor(&monitors, None, None, right), left);
        assert_eq!(panel_origin(right, 460, 293), (1920 + 1050, 573));
    }

    #[test]
    fn corner_shape_rects_cover_panel_height_symmetrically() {
        let rects = corner_rects(460, 293, 12.0);
        assert!(!rects.is_empty());
        assert!(rects[0].x > 0 && rects[0].width < 460);
        assert_eq!(rects[0].x, rects.last().unwrap().x);
        assert_eq!(rects[0].width, rects.last().unwrap().width);
        let covered_rows: u32 = rects.iter().map(|rect| u32::from(rect.height)).sum();
        assert_eq!(covered_rows, 293);

        // Strict inset blur spans never poke outside the rounded silhouette.
        let radius = draw::CORNER_RADIUS;
        let strict = rounded_region_spans(460, 293, radius, true);
        let strict_rows: u32 = strict.iter().map(|&(_, _, _, h)| h).sum();
        assert_eq!(strict_rows, 293);
        for &(x, y, w, h) in &strict {
            for py in [y as f32, (y + h as i32) as f32] {
                for px in [x as f32, (x + w as i32) as f32] {
                    let dx = (radius - px).max(px - (460.0 - radius)).max(0.0);
                    let dy = (radius - py).max(py - (293.0 - radius)).max(0.0);
                    assert!(
                        dx * dx + dy * dy <= radius * radius + 0.01,
                        "blur span corner ({px}, {py}) exceeded radius {radius}"
                    );
                }
            }
        }
    }

    #[test]
    fn pixel_conversion_handles_composited_and_opaque_bgra_and_generic_masks() {
        let rgba = [100u8, 50, 25, 128, 10, 20, 30, 255];
        let mut out = Vec::new();
        let composited = VisualFormat {
            depth: 32,
            visual: 1,
            red_mask: 0x00ff_0000,
            green_mask: 0x0000_ff00,
            blue_mask: 0x0000_00ff,
            composited: true,
        };
        format_x11_pixels(&rgba, &mut out, composited, 32, ImageOrder::LSB_FIRST);
        assert_eq!(out, [25, 50, 100, 128, 30, 20, 10, 255]);

        let opaque = VisualFormat {
            composited: false,
            depth: 24,
            ..composited
        };
        format_x11_pixels(&rgba, &mut out, opaque, 32, ImageOrder::LSB_FIRST);
        assert_eq!(out[3], 255);
        assert_eq!(&out[4..8], &[30, 20, 10, 255]);
        assert!(
            out[2] > 180,
            "partial corner red was not un-premultiplied: {}",
            out[2]
        );

        let rgb565 = VisualFormat {
            depth: 16,
            visual: 2,
            red_mask: 0xf800,
            green_mask: 0x07e0,
            blue_mask: 0x001f,
            composited: false,
        };
        format_x11_pixels(
            &[255, 0, 0, 255],
            &mut out,
            rgb565,
            16,
            ImageOrder::LSB_FIRST,
        );
        assert_eq!(out, 0xf800u16.to_le_bytes());
    }

    #[test]
    fn clipboard_decoding_handles_utf8_and_latin1() {
        assert_eq!(
            decode_clipboard_bytes(b"caf\xc3\xa9", false).unwrap(),
            "café"
        );
        assert!(decode_clipboard_bytes(b"caf\xe9", false).is_err());
        assert_eq!(decode_clipboard_bytes(b"caf\xe9", true).unwrap(), "café");
    }

    #[test]
    fn x11_display_scope_canonicalizes_equivalent_displays() {
        let a = parse_display(Some(":0")).unwrap();
        let b = parse_display(Some(":0.0")).unwrap();
        let c = parse_display(Some("unix/:0")).unwrap();
        let d = parse_display(Some(":0.1")).unwrap();
        let key = |p: &x11rb::reexports::x11rb_protocol::parse_display::ParsedDisplay| {
            format!("{}:{}.{}", p.host, p.display, p.screen)
        };
        assert_eq!(key(&a), key(&b));
        assert_eq!(key(&b), key(&c));
        assert_ne!(key(&a), key(&d));
    }

    #[test]
    fn repeat_bitmap_tracks_all_x11_keycodes() {
        let ctx = xkbc::Context::new(xkbc::CONTEXT_NO_FLAGS);
        let keymap = xkbc::Keymap::new_from_names(
            &ctx,
            "evdev",
            "pc105",
            "us",
            "",
            None,
            xkbc::COMPILE_NO_FLAGS,
        )
        .expect("us keymap");
        let state = xkbc::State::new(&keymap);
        let mut kb = Keyboard {
            ctx,
            keymap,
            state,
            compose_table: None,
            compose: None,
            xkb_ext: false,
            detectable_repeat: true,
            pressed: [0; 4],
            core_device_id: None,
        };
        assert!(!kb.press_is_repeat(38));
        assert!(kb.press_is_repeat(38));
        assert!(!kb.press_is_repeat(255));
        assert!(kb.press_is_repeat(255));
        kb.release_key(38);
        assert!(!kb.press_is_repeat(38));
        kb.reset_focus();
        assert!(!kb.press_is_repeat(255));
    }
}
