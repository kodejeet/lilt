//! A small software-rendered Wayland and X11 launcher. Each presentation
//! creates a fresh surface/window, including after a warm resident reactivation.
//! Hiding releases the platform role, surface, buffers and mappings. Shared
//! application state, editing rules, rendering and launch handling live in
//! `app.rs`; Wayland-specific windowing lives here and native X11 in `x11.rs`.
use app::{
    App, CARET_BLINK_INTERVAL, KeyOutcome, MAX_PASTE_BYTES, Modifiers, PointerAction,
    application_id, claim_panel_scoped, panel_height, pick_paste_mime, pointer_action,
    rounded_region_spans, visible_index,
};
#[cfg(test)]
use app::{
    KeyAction, delete_last_word, insert_query_text, layout_height, query_key_action, row_at_point,
};
#[cfg(feature = "probe")]
use app::{now_micros, tick};
use calloop::{
    self, EventLoop, LoopHandle,
    channel::{Channel, Event, Sender},
    timer::{TimeoutAction, Timer},
};
#[cfg(not(feature = "probe"))]
use lilt::catalog;
#[cfg(test)]
use lilt::search::{Hits, Index, MAX_RESULTS};
use smithay_client_toolkit::registry_handlers;
use smithay_client_toolkit::{
    background_effect::{BackgroundEffectHandler, BackgroundEffectState},
    compositor::{CompositorHandler, CompositorState, Region},
    data_device_manager::{
        DataDeviceManagerState,
        data_device::{DataDevice, DataDeviceHandler},
        data_offer::{DataOfferHandler, DragOffer},
    },
    delegate_registry,
    dispatch2::Dispatch2,
    output::{OutputHandler, OutputState},
    reexports::{
        calloop_wayland_source::WaylandSource,
        client::{
            Connection, Proxy, QueueHandle,
            globals::{GlobalList, registry_queue_init},
            protocol::{
                wl_data_device, wl_data_device_manager::DndAction, wl_keyboard, wl_output,
                wl_pointer, wl_seat, wl_shm, wl_surface,
            },
        },
        protocols::ext::background_effect::v1::client::{
            ext_background_effect_manager_v1::Capability as BgCapability,
            ext_background_effect_surface_v1::ExtBackgroundEffectSurfaceV1,
        },
        protocols::wp::{
            fractional_scale::v1::client::{
                wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
                wp_fractional_scale_v1::{self, WpFractionalScaleV1},
            },
            viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
        },
        protocols::xdg::activation::v1::client::xdg_activation_v1::XdgActivationV1,
    },
    registry::{ProvidesRegistryState, RegistryState},
    seat::{
        Capability, SeatHandler, SeatState,
        keyboard::{
            KeyEvent, KeyboardHandler, Keysym, Modifiers as SctkModifiers, RawModifiers, RepeatInfo,
        },
        pointer::{BTN_LEFT, PointerEvent, PointerEventKind, PointerHandler},
    },
    shell::WaylandSurface,
    shm::{
        Shm, ShmHandler,
        slot::{Buffer, SlotPool},
    },
};
use std::ops::{Deref, DerefMut};
#[cfg(not(feature = "probe"))]
use std::time::Duration;
#[cfg(feature = "probe")]
use std::{env, io, io::Write};

mod activation;
mod app;
mod draw;
mod helper;
mod icons;
mod service;
mod shell;
#[cfg(feature = "x11")]
mod x11;

use draw::WIDTH;
#[cfg(test)]
use draw::{HEADER, LIST_PAD, MESSAGE_HEIGHT, ROW};
use shell::{Panel, Shell};

fn wayland_display_scope() -> String {
    let display = std::env::var_os("WAYLAND_DISPLAY").unwrap_or_else(|| "wayland-0".into());
    std::path::PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").unwrap_or_default())
        .join(display)
        .to_string_lossy()
        .into_owned()
}

fn claim_panel(app_id: &str) -> Result<Option<std::os::unix::net::UnixDatagram>, String> {
    claim_panel_scoped(app_id, "wayland", &wayland_display_scope())
}

fn from_sctk_modifiers(modifiers: SctkModifiers) -> Modifiers {
    Modifiers {
        ctrl: modifiers.ctrl,
        alt: modifiers.alt,
        shift: modifiers.shift,
        caps_lock: modifiers.caps_lock,
        logo: modifiers.logo,
        num_lock: modifiers.num_lock,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BackendChoice {
    Wayland,
    X11,
    Auto { has_wayland: bool, has_x11: bool },
}

fn non_empty_env(name: &str) -> bool {
    std::env::var_os(name).is_some_and(|value| !value.is_empty())
}

fn select_backend(
    preference: Option<&str>,
    session_type: Option<&str>,
    has_wayland: bool,
    has_x11_display: bool,
    x11_compiled: bool,
) -> Result<BackendChoice, String> {
    match preference
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "" | "auto" => {
            if !has_wayland && !has_x11_display {
                return Err(
                    "no display server found (neither WAYLAND_DISPLAY nor DISPLAY is set)".into(),
                );
            }
            if has_wayland && (x11_compiled || !has_x11_display) {
                return Ok(BackendChoice::Auto {
                    has_wayland: true,
                    has_x11: has_x11_display && x11_compiled,
                });
            }
            if has_wayland {
                return Ok(BackendChoice::Wayland);
            }
            if x11_compiled {
                // Honor XDG_SESSION_TYPE=x11 cleanly (and missing WAYLAND_DISPLAY).
                let _ = session_type;
                Ok(BackendChoice::X11)
            } else {
                Err("no Wayland display found and this build does not include X11 support".into())
            }
        }
        "wayland" => Ok(BackendChoice::Wayland),
        "x11" => {
            if x11_compiled {
                Ok(BackendChoice::X11)
            } else {
                Err("this build does not include X11 support".into())
            }
        }
        _ => Err("LILT_BACKEND must be auto, wayland or x11".into()),
    }
}

fn shm_format(shm: &Shm) -> (wl_shm::Format, bool) {
    if shm.formats().contains(&wl_shm::Format::Abgr8888) {
        // tiny-skia stores premultiplied RGBA bytes, which is ABGR8888 in
        // native-endian 32-bit form on little-endian machines.
        (wl_shm::Format::Abgr8888, true)
    } else {
        (wl_shm::Format::Argb8888, false)
    }
}

/// Marker data for protocols with no events of their own.
struct NoEvents;
struct FractionalData;

impl Dispatch2<WpViewporter, State> for NoEvents {
    fn event(
        &self,
        _: &mut State,
        _: &WpViewporter,
        _: <WpViewporter as Proxy>::Event,
        _: &Connection,
        _: &QueueHandle<State>,
    ) {
        unreachable!()
    }
}

impl Dispatch2<WpViewport, State> for NoEvents {
    fn event(
        &self,
        _: &mut State,
        _: &WpViewport,
        _: <WpViewport as Proxy>::Event,
        _: &Connection,
        _: &QueueHandle<State>,
    ) {
        unreachable!()
    }
}

impl Dispatch2<WpFractionalScaleManagerV1, State> for NoEvents {
    fn event(
        &self,
        _: &mut State,
        _: &WpFractionalScaleManagerV1,
        _: <WpFractionalScaleManagerV1 as Proxy>::Event,
        _: &Connection,
        _: &QueueHandle<State>,
    ) {
        unreachable!()
    }
}

impl Dispatch2<WpFractionalScaleV1, State> for FractionalData {
    fn event(
        &self,
        state: &mut State,
        proxy: &WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        _: &Connection,
        _: &QueueHandle<State>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event {
            state.preferred_scale(proxy, scale);
        }
    }
}

struct Presented {
    window: Panel,
    activation_token: Option<String>,
    fractional_scale: Option<WpFractionalScaleV1>,
    viewport: Option<WpViewport>,
    blur: Option<ExtBackgroundEffectSurfaceV1>,
    blur_height: Option<u32>,
    input_height: Option<u32>,
    shadow: draw::ShadowMargins,
    configured: bool,
    _owner: std::os::unix::net::UnixDatagram,
    mapped: bool,
    scale_120: u32,
    pool: Option<SlotPool>,
    buffer: Option<Buffer>,
}

struct State {
    registry_state: RegistryState,
    output_state: OutputState,
    seat_state: SeatState,
    compositor: CompositorState,
    background_effect: BackgroundEffectState,
    external_blur: bool,
    shell: Shell,
    activation: Option<XdgActivationV1>,
    #[cfg(not(feature = "probe"))]
    pending_token: Option<activation::Pending>,
    shm: Shm,
    fractional_manager: Option<WpFractionalScaleManagerV1>,
    viewporter: Option<WpViewporter>,
    data_device_manager: Option<DataDeviceManagerState>,
    data_devices: Vec<DataDevice>,
    conn: Connection,
    qh: QueueHandle<State>,
    loop_handle: LoopHandle<'static, State>,
    keyboards: Vec<(wl_seat::WlSeat, wl_keyboard::WlKeyboard)>,
    pointers: Vec<(wl_seat::WlSeat, wl_pointer::WlPointer)>,
    pointer_pressed: Option<usize>,
    caret_timer: Option<calloop::RegistrationToken>,
    pending_paste: Option<calloop::RegistrationToken>,
    presented: Option<Presented>,
    app: App,
    #[cfg(not(feature = "probe"))]
    pending_launch: Option<calloop::RegistrationToken>,
    #[cfg(feature = "probe")]
    probe_frame_pending: bool,
}

impl Deref for State {
    type Target = App;

    fn deref(&self) -> &App {
        &self.app
    }
}

impl DerefMut for State {
    fn deref_mut(&mut self) -> &mut App {
        &mut self.app
    }
}

impl State {
    fn reset_for_presentation(&mut self) {
        #[cfg(not(feature = "probe"))]
        self.cancel_launch_listener();
        self.cancel_paste_listener();
        self.stop_caret_timer();
        self.pointer_pressed = None;
        self.app.reset_query_state();
    }

    fn present(&mut self, token: Option<String>) -> Result<(), String> {
        // The shortcut is an open request, including while awaiting configure.
        if self.presented.is_some() {
            return Ok(());
        }
        if let Some(owner) = claim_panel(&self.app_id)? {
            self.show_surface(owner, token)?;
        }
        Ok(())
    }

    fn show_surface(
        &mut self,
        owner: std::os::unix::net::UnixDatagram,
        activation_token: Option<String>,
    ) -> Result<(), String> {
        #[cfg(feature = "probe")]
        {
            tick("present");
            self.probe_frame_pending = true;
        }
        let surface = self.compositor.create_surface(&self.qh);
        let (fractional_scale, viewport) = if let (Some(manager), Some(viewporter)) =
            (&self.fractional_manager, &self.viewporter)
        {
            (
                Some(manager.get_fractional_scale(&surface, &self.qh, FractionalData)),
                Some(viewporter.get_viewport(&surface, &self.qh, NoEvents)),
            )
        } else {
            (None, None)
        };
        let window = self
            .shell
            .create(surface, &self.qh, &self.app_id, panel_height(self.rows));
        // Layer surfaces have their own focus policy. Incoming xdg activation
        // applies only to a toplevel. Launching a result uses a fresh token.
        let activation_token = match window {
            Panel::Xdg(_) => activation_token,
            Panel::Layer { .. } => None,
        };
        window.commit();
        let shadow = window.shadow_margins();
        self.presented = Some(Presented {
            window,
            activation_token,
            fractional_scale,
            viewport,
            blur: None,
            blur_height: None,
            input_height: None,
            shadow,
            configured: false,
            _owner: owner,
            mapped: false,
            scale_120: 120,
            pool: None,
            buffer: None,
        });
        #[cfg(feature = "probe")]
        tick("surface_created");
        // Let the compositor configure the window while we scan XDG files.
        self.conn
            .flush()
            .map_err(|e| format!("could not flush Wayland requests: {e}"))?;
        self.reload_catalog();
        self.reload_history();
        self.reset_for_presentation();
        Ok(())
    }

    fn hide_surface(&mut self) {
        #[cfg(not(feature = "probe"))]
        self.cancel_launch_listener();
        self.cancel_paste_listener();
        self.stop_caret_timer();
        self.pointer_pressed = None;
        self.focus_lost();
        let Some(presented) = self.presented.take() else {
            return;
        };
        let Presented {
            window,
            fractional_scale,
            viewport,
            blur,
            buffer,
            pool,
            ..
        } = presented;
        if let Some(blur) = blur {
            blur.destroy();
        }
        if let Some(viewport) = viewport {
            viewport.destroy();
        }
        if let Some(scale) = fractional_scale {
            scale.destroy();
        }
        // Release the role and keyboard focus before another presentation.
        drop(window);
        drop(buffer);
        drop(pool);
        let _ = self.conn.flush();
    }

    fn dismiss(&mut self) {
        self.hide_surface();
        self.failed = false;
        if !self.resident {
            self.exit = true;
        }
    }

    fn finish_edit(&mut self) {
        self.restart_caret_timer();
        if let Err(error) = self.draw_surface() {
            self.fail(error);
        }
    }

    fn redraw(&mut self) {
        if let Err(error) = self.draw_surface() {
            self.fail(error);
        }
    }

    fn stop_caret_timer(&mut self) {
        if let Some(token) = self.caret_timer.take() {
            self.loop_handle.remove(token);
        }
        self.caret_visible = true;
    }

    /// Start a fresh visible caret phase after an edit. The timer only runs
    /// while the query is nonempty, editable and visible, so the hidden
    /// resident never wakes for a caret.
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
                let drawable = state
                    .presented
                    .as_ref()
                    .is_some_and(|presented| presented.mapped && presented.configured);
                if drawable
                    && !state.query.is_empty()
                    && !state.query_selected
                    && let Err(error) = state.draw_surface()
                {
                    state.fail(error);
                }
                TimeoutAction::ToDuration(CARET_BLINK_INTERVAL)
            }) {
            Ok(token) => self.caret_timer = Some(token),
            Err(error) => eprintln!("Lilt: could not start caret timer: {error}"),
        }
    }

    /// Clear modifier state when keyboard focus leaves or the surface hides.
    /// A release or modifier event can be lost when focus moves; never let a
    /// stale Ctrl/Alt/logo state affect the next presentation.
    fn focus_lost(&mut self) {
        self.modifiers = Modifiers::default();
    }

    fn select_row(&mut self, slot: usize) {
        if self.app.select_slot(slot) {
            self.redraw();
        }
    }

    fn launch_slot(&mut self, slot: usize, input: Option<(wl_seat::WlSeat, u32)>) {
        let Some(index) = visible_index(&self.hits, slot) else {
            return;
        };
        #[cfg(feature = "probe")]
        {
            let _ = (index, input);
            self.dismiss();
        }
        #[cfg(not(feature = "probe"))]
        {
            if self.pending_launch.is_some() {
                return;
            }
            let app = self.index.app(index).clone();
            self.request_launch(app, input);
        }
    }

    // Wait for the helper off the Wayland loop. Removing the listener when
    // dismissed prevents a late completion from hiding a newer presentation.
    #[cfg(not(feature = "probe"))]
    fn start_launch(
        &mut self,
        app: catalog::App,
        activation_token: Option<String>,
    ) -> Result<(), String> {
        let (tx, rx) = calloop::channel::channel();
        let token = self
            .loop_handle
            .insert_source(rx, |event, _, state| match event {
                Event::Msg(result) => state.finish_launch(result),
                Event::Closed if state.pending_launch.is_some() => {
                    state.finish_launch(Err("Launch worker stopped".into()));
                }
                Event::Closed => {}
            })
            .map_err(|e| format!("Cannot watch launch worker: {e:?}"))?;
        self.pending_launch = Some(token);
        if let Err(error) = app::spawn_launch_worker(app, activation_token, tx) {
            self.cancel_launch_listener();
            return Err(error);
        }
        Ok(())
    }

    #[cfg(not(feature = "probe"))]
    fn cancel_launch_listener(&mut self) {
        if let Some(pending) = self.pending_token.take() {
            pending.cancel();
        }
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
            if let Err(error) = self.draw_surface() {
                self.fail(error);
            }
        } else {
            self.dismiss();
        }
    }

    fn cancel_paste_listener(&mut self) {
        if let Some(token) = self.pending_paste.take() {
            self.loop_handle.remove(token);
        }
    }

    fn request_paste(&mut self) -> Result<(), String> {
        if self.pending_paste.is_some() {
            return Ok(());
        }
        let Some(offer) = self
            .data_devices
            .iter()
            .find_map(|device| device.data().selection_offer())
        else {
            return Ok(());
        };
        let Some(mime_type) = offer.with_mime_types(pick_paste_mime) else {
            return Ok(());
        };
        let pipe = offer
            .receive(mime_type)
            .map_err(|error| format!("Could not receive clipboard text: {error}"))?;
        self.conn
            .flush()
            .map_err(|error| format!("Could not request clipboard text: {error}"))?;
        let (tx, rx) = calloop::channel::channel();
        let token = self
            .loop_handle
            .insert_source(rx, |event, _, state| match event {
                Event::Msg(result) => state.finish_paste(result),
                Event::Closed if state.pending_paste.is_some() => {
                    state.finish_paste(Err("Clipboard worker stopped".into()));
                }
                Event::Closed => {}
            })
            .map_err(|error| format!("Cannot watch clipboard worker: {error:?}"))?;
        self.pending_paste = Some(token);
        if let Err(error) = std::thread::Builder::new()
            .name("lilt-paste".into())
            .stack_size(64 * 1024)
            .spawn(move || {
                let mut bytes = Vec::new();
                let result = lilt::limited::read_reader_limited(pipe, MAX_PASTE_BYTES, &mut bytes)
                    .map_err(|error| format!("Could not read clipboard text: {error}"))
                    .and_then(|()| {
                        String::from_utf8(bytes)
                            .map_err(|_| "Clipboard text is not valid UTF-8".to_owned())
                    });
                let _ = tx.send(result);
            })
        {
            self.cancel_paste_listener();
            return Err(format!("Cannot start clipboard worker: {error}"));
        }
        Ok(())
    }

    fn finish_paste(&mut self, result: Result<String, String>) {
        self.cancel_paste_listener();
        match result {
            Ok(text) => {
                if self.app.apply_paste(&text) {
                    self.finish_edit();
                }
            }
            Err(reason) => eprintln!("Lilt: {reason}"),
        }
    }

    fn handle_key(&mut self, event: KeyEvent, repeat: bool, input: Option<(wl_seat::WlSeat, u32)>) {
        if self.presented.is_none() {
            return;
        }
        match self
            .app
            .interpret_key(event.keysym, event.utf8.as_deref(), repeat)
        {
            KeyOutcome::Ignore => {}
            KeyOutcome::Dismiss => self.dismiss(),
            KeyOutcome::Launch(slot) => self.launch_slot(slot, input),
            KeyOutcome::Paste => {
                if let Err(error) = self.request_paste() {
                    eprintln!("Lilt: {error}");
                }
            }
            KeyOutcome::Redraw => self.redraw(),
            KeyOutcome::Edited => self.finish_edit(),
            KeyOutcome::SelectionChanged => {
                self.stop_caret_timer();
                self.redraw();
            }
            KeyOutcome::CaretReset => self.restart_caret_timer(),
        }
    }

    fn sync_blur_region(&mut self, height: u32) {
        let supported = self
            .background_effect
            .capabilities()
            .is_some_and(|caps| caps.contains(BgCapability::Blur));
        // A compositor rule or Shell extension can blur the window without
        // advertising the Wayland protocol. Keep this explicitly opt-in.
        self.app.blur_active = self.external_blur;
        let Some(presented) = self.presented.as_mut() else {
            return;
        };
        if !supported {
            if let Some(blur) = presented.blur.take() {
                blur.destroy();
                presented.blur_height = None;
            }
            return;
        }
        if presented.blur.is_none() {
            presented.blur = self
                .background_effect
                .get_background_effect(presented.window.wl_surface(), &self.qh)
                .ok();
            presented.blur_height = None;
        }
        if presented.blur_height == Some(height) {
            self.app.blur_active = true;
            return;
        }
        let Some(blur) = presented.blur.as_ref() else {
            return;
        };
        let Ok(region) = Region::new(&self.compositor) else {
            return;
        };
        let sl = presented.shadow.left as i32;
        let st = presented.shadow.top as i32;
        for (x, y, w, h) in rounded_region_spans(WIDTH, height, draw::CORNER_RADIUS, true) {
            region.add(sl + x, st + y, w as i32, h as i32);
        }
        blur.set_blur_region(Some(region.wl_region()));
        presented.blur_height = Some(height);
        self.app.blur_active = true;
    }

    fn draw_surface(&mut self) -> Result<(), String> {
        let Some((scale, shadow)) = self
            .presented
            .as_ref()
            .filter(|presented| presented.configured)
            .map(|presented| (presented.scale_120 as f32 / 120.0, presented.shadow))
        else {
            return Ok(());
        };
        let (height, pixel_width, pixel_height, pool_len) =
            self.app.frame_geometry(scale, shadow)?;
        self.sync_blur_region(height);
        let width = pixel_width as i32;
        let pixel_height_i = pixel_height as i32;
        let stride = pixel_width
            .checked_mul(4)
            .and_then(|value| i32::try_from(value).ok())
            .ok_or_else(|| "window is too wide".to_owned())?;

        let State {
            compositor,
            shm,
            conn,
            qh,
            activation,
            presented,
            app,
            #[cfg(feature = "probe")]
            probe_frame_pending,
            ..
        } = self;
        let Some(presented) = presented.as_mut() else {
            return Ok(());
        };
        #[cfg(not(feature = "probe"))]
        let _ = &qh;

        // A compositor-owned buffer is never writable. Reuse a released
        // same-size buffer, otherwise drop the mapping before allocating.
        let (format, direct) = shm_format(shm);
        let reusable = match (&presented.buffer, &mut presented.pool) {
            (Some(buffer), Some(pool)) => {
                buffer.height() == pixel_height_i
                    && buffer.stride() == stride
                    && buffer.canvas(pool).is_some()
            }
            _ => false,
        };
        if !reusable {
            presented.buffer = None;
            presented.pool = None;
            let mut pool = SlotPool::new(pool_len, shm)
                .map_err(|error| format!("could not allocate shared memory: {error}"))?;
            let (buffer, _) = pool
                .create_buffer(width, pixel_height_i, stride, format)
                .map_err(|error| format!("could not create buffer: {error}"))?;
            presented.buffer = Some(buffer);
            presented.pool = Some(pool);
        }
        let buffer = presented.buffer.as_ref().expect("frame buffer allocated");
        let pool = presented.pool.as_mut().expect("frame pool allocated");
        let canvas = buffer
            .canvas(pool)
            .ok_or_else(|| "frame buffer is still in use".to_owned())?;

        #[cfg(feature = "probe")]
        tick("pool_ready");
        app.render_canvas(canvas, pixel_width, pixel_height, scale, shadow)?;
        if !direct {
            // ARGB-only compositors need BGRA bytes on this little-endian target.
            for pixel in canvas.as_chunks_mut::<4>().0 {
                pixel.swap(0, 2);
            }
        }

        let surface = presented.window.wl_surface().clone();
        presented.window.resize(height, shadow);
        if !shadow.is_zero()
            && presented.input_height != Some(height)
            && let Ok(input_region) = Region::new(compositor)
        {
            input_region.add(
                shadow.left as i32,
                shadow.top as i32,
                WIDTH as i32,
                height as i32,
            );
            surface.set_input_region(Some(input_region.wl_region()));
            presented.input_height = Some(height);
        }
        if let Some(viewport) = presented.viewport.as_ref() {
            viewport.set_destination(
                (WIDTH + shadow.left + shadow.right) as i32,
                (height + shadow.top + shadow.bottom) as i32,
            );
        } else {
            let buffer_scale = (presented.scale_120 / 120).max(1) as i32;
            surface.set_buffer_scale(buffer_scale);
        }
        surface.damage_buffer(0, 0, width, pixel_height_i);
        buffer
            .attach_to(&surface)
            .map_err(|error| format!("could not attach buffer: {error:?}"))?;
        #[cfg(feature = "probe")]
        if *probe_frame_pending {
            surface.frame(
                qh,
                smithay_client_toolkit::compositor::FrameCallbackData(surface.clone()),
            );
        }
        presented.window.commit();
        if let (Some(activation), Some(token)) =
            (activation.as_ref(), presented.activation_token.take())
        {
            activation.activate(token, &surface);
        }
        presented.mapped = true;
        #[cfg(feature = "probe")]
        tick("commit_flushed");
        conn.flush()
            .map_err(|error| format!("could not flush Wayland requests: {error}"))
    }

    fn preferred_scale(&mut self, proxy: &WpFractionalScaleV1, scale: u32) {
        let changed = {
            let Some(presented) = self.presented.as_mut() else {
                return;
            };
            if presented.fractional_scale.as_ref() != Some(proxy) {
                return;
            }
            let scale = scale.clamp(30, 960);
            if presented.scale_120 == scale {
                false
            } else {
                presented.scale_120 = scale;
                presented.mapped
            }
        };
        if changed {
            self.redraw();
        }
    }
}

impl CompositorHandler for State {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        new_factor: i32,
    ) {
        let changed = {
            let Some(presented) = self.presented.as_mut() else {
                return;
            };
            if presented.window.wl_surface() != surface
                || presented.fractional_scale.is_some()
                || new_factor <= 0
            {
                return;
            }
            let scale = (new_factor as u32).min(8) * 120;
            if presented.scale_120 == scale {
                false
            } else {
                presented.scale_120 = scale;
                presented.mapped
            }
        };
        if changed && let Err(error) = self.draw_surface() {
            self.fail(error);
        }
    }

    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: wl_output::Transform,
    ) {
    }

    fn frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _: u32,
    ) {
        #[cfg(feature = "probe")]
        {
            let matches = self
                .presented
                .as_ref()
                .is_some_and(|presented| presented.window.wl_surface() == _surface);
            if !matches || !self.probe_frame_pending {
                return;
            }
            self.probe_frame_pending = false;
            tick("frame");
            let stamp = now_micros();
            lilt::sample_visible();
            if env::var_os("LILT_PROBE_SCALE").is_some()
                && let Some(presented) = &self.presented
            {
                let (width, height) = presented
                    .buffer
                    .as_ref()
                    .map_or((0, 0), |buffer| (buffer.stride() / 4, buffer.height()));
                println!(
                    "scale {} width {width} height {height}",
                    presented.scale_120
                );
            }
            self.hide_surface();
            println!("frame {stamp}");
            let _ = io::stdout().flush();
            if !self.resident {
                self.exit = true;
            }
        }
    }

    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }

    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
}

impl OutputHandler for State {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }

    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}

    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}

    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl SeatHandler for State {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }

    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}

    fn new_capability(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        match capability {
            Capability::Keyboard => {
                if !self
                    .data_devices
                    .iter()
                    .any(|device| device.data().seat() == &seat)
                    && let Some(device) = self
                        .data_device_manager
                        .as_ref()
                        .map(|manager| manager.get_data_device(qh, &seat))
                {
                    self.data_devices.push(device);
                }
                if self.keyboards.iter().any(|(known, _)| known == &seat) {
                    return;
                }
                let loop_handle = self.loop_handle.clone();
                match self.seat_state.get_keyboard_with_repeat(
                    qh,
                    &seat,
                    None,
                    loop_handle,
                    Box::new(|state, _, event| state.handle_key(event, true, None)),
                ) {
                    Ok(keyboard) => self.keyboards.push((seat, keyboard)),
                    Err(error) => eprintln!("Lilt: could not create keyboard: {error}"),
                }
            }
            Capability::Pointer => {
                if self.pointers.iter().any(|(known, _)| known == &seat) {
                    return;
                }
                match self.seat_state.get_pointer(qh, &seat) {
                    Ok(pointer) => self.pointers.push((seat, pointer)),
                    Err(error) => eprintln!("Lilt: could not create pointer: {error}"),
                }
            }
            _ => {}
        }
    }

    fn remove_capability(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        match capability {
            Capability::Keyboard => {
                if let Some(position) = self.keyboards.iter().position(|(known, _)| known == &seat)
                {
                    let (_, keyboard) = self.keyboards.remove(position);
                    keyboard.release();
                }
            }
            Capability::Pointer => {
                if let Some(position) = self.pointers.iter().position(|(known, _)| known == &seat) {
                    let (_, pointer) = self.pointers.remove(position);
                    pointer.release();
                    self.pointer_pressed = None;
                }
            }
            _ => {}
        }
    }

    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, seat: wl_seat::WlSeat) {
        self.keyboards.retain(|(known, keyboard)| {
            let keep = known != &seat;
            if !keep {
                keyboard.release();
            }
            keep
        });
        let had_pointer = self.pointers.iter().any(|(known, _)| known == &seat);
        self.pointers.retain(|(known, pointer)| {
            let keep = known != &seat;
            if !keep {
                pointer.release();
            }
            keep
        });
        if had_pointer {
            self.pointer_pressed = None;
        }
        self.data_devices
            .retain(|device| device.data().seat() != &seat);
    }
}

impl DataDeviceHandler for State {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_data_device::WlDataDevice,
        _: f64,
        _: f64,
        _: &wl_surface::WlSurface,
    ) {
    }

    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_data_device::WlDataDevice) {}

    fn motion(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_data_device::WlDataDevice,
        _: f64,
        _: f64,
    ) {
    }

    fn selection(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_data_device::WlDataDevice,
    ) {
    }

    fn drop_performed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_data_device::WlDataDevice,
    ) {
    }
}

impl DataOfferHandler for State {
    fn source_actions(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &mut DragOffer,
        _: DndAction,
    ) {
    }

    fn selected_action(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &mut DragOffer,
        _: DndAction,
    ) {
    }
}

impl KeyboardHandler for State {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _surface: &wl_surface::WlSurface,
        _: u32,
        _: &[u32],
        _: &[Keysym],
    ) {
        #[cfg(feature = "probe")]
        if env::var_os("LILT_TIMING").is_some() {
            let mine = self
                .presented
                .as_ref()
                .is_some_and(|p| p.window.wl_surface() == _surface);
            eprintln!("timing keyboard_enter mine={mine}");
        }
    }

    fn leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        surface: &wl_surface::WlSurface,
        _: u32,
    ) {
        let matches = self
            .presented
            .as_ref()
            .is_some_and(|presented| presented.window.wl_surface() == surface);
        #[cfg(feature = "probe")]
        if env::var_os("LILT_TIMING").is_some() {
            eprintln!("timing keyboard_leave mine={matches}");
        }
        // A release or modifier event can be lost when keyboard focus moves.
        // Never let a stale Ctrl/Alt/logo state affect the next presentation.
        self.focus_lost();
        if matches {
            #[cfg(not(feature = "probe"))]
            self.dismiss();
        }
    }

    fn press_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        keyboard: &wl_keyboard::WlKeyboard,
        serial: u32,
        event: KeyEvent,
    ) {
        let input = self
            .keyboards
            .iter()
            .find(|(_, key)| key == keyboard)
            .map(|(seat, _)| (seat.clone(), serial));
        self.handle_key(event, false, input);
    }

    fn repeat_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        self.handle_key(event, true, None);
    }

    fn release_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        _: KeyEvent,
    ) {
    }

    fn update_modifiers(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        modifiers: SctkModifiers,
        _: RawModifiers,
        _: u32,
    ) {
        self.modifiers = from_sctk_modifiers(modifiers);
    }

    fn update_repeat_info(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: RepeatInfo,
    ) {
    }
}

fn pointer_kind(kind: &PointerEventKind) -> app::PointerKind {
    match kind {
        PointerEventKind::Enter { .. } => app::PointerKind::Enter,
        PointerEventKind::Leave { .. } => app::PointerKind::Leave,
        PointerEventKind::Motion { .. } => app::PointerKind::Motion,
        PointerEventKind::Press { button, .. } if *button == BTN_LEFT => {
            app::PointerKind::Press(app::PointerButton::Left)
        }
        PointerEventKind::Release { button, .. } if *button == BTN_LEFT => {
            app::PointerKind::Release(app::PointerButton::Left)
        }
        PointerEventKind::Press { .. } => app::PointerKind::Press(app::PointerButton::Other),
        PointerEventKind::Release { .. } => app::PointerKind::Release(app::PointerButton::Other),
        PointerEventKind::Axis { .. } => app::PointerKind::Axis,
    }
}

impl PointerHandler for State {
    fn pointer_frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        pointer: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        let Some((surface, shadow)) = self
            .presented
            .as_ref()
            .filter(|presented| presented.configured)
            .map(|presented| (presented.window.wl_surface().clone(), presented.shadow))
        else {
            return;
        };
        for event in events {
            if event.surface != surface {
                continue;
            }
            let action = pointer_action(
                &mut self.pointer_pressed,
                &self.app.hits,
                event.position.0 as f32 - shadow.left as f32,
                event.position.1 as f32 - shadow.top as f32,
                pointer_kind(&event.kind),
            );
            match action {
                PointerAction::None => {}
                PointerAction::Select(slot) => self.select_row(slot),
                PointerAction::Launch(slot) => {
                    let input = if let PointerEventKind::Release { serial, .. } = event.kind {
                        self.pointers
                            .iter()
                            .find(|(_, p)| p == pointer)
                            .map(|(seat, _)| (seat.clone(), serial))
                    } else {
                        None
                    };
                    self.launch_slot(slot, input);
                }
            }
            if self.presented.is_none() || self.fatal.is_some() {
                break;
            }
        }
    }
}

impl ShmHandler for State {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl BackgroundEffectHandler for State {
    fn background_effect_state(&mut self) -> &mut BackgroundEffectState {
        &mut self.background_effect
    }

    fn update_capabilities(&mut self) {
        let supported = self
            .background_effect
            .capabilities()
            .is_some_and(|caps| caps.contains(BgCapability::Blur));
        // The draw path applies the region and matching palette in one
        // commit, including the first frame after a capability change.
        if self
            .presented
            .as_ref()
            .is_some_and(|p| p.mapped && p.blur.is_some() != supported)
        {
            self.redraw();
        }
    }
}

impl ProvidesRegistryState for State {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }

    registry_handlers![OutputState, SeatState];
}

delegate_registry!(State);
smithay_client_toolkit::delegate_dispatch2!(State);

fn bind_optional(
    globals: &GlobalList,
    qh: &QueueHandle<State>,
) -> (Option<WpFractionalScaleManagerV1>, Option<WpViewporter>) {
    let fractional = globals.bind(qh, 1..=1, NoEvents).ok();
    let viewporter = globals.bind(qh, 1..=1, NoEvents).ok();
    if fractional.is_some() && viewporter.is_some() {
        (fractional, viewporter)
    } else {
        (None, None)
    }
}

fn resolve_external_blur(env_value: Option<&str>, config_value: bool) -> bool {
    match env_value {
        Some("1") => true,
        Some("0") => false,
        _ => config_value,
    }
}

fn setup(
    resident: bool,
    rows: usize,
    external_blur: bool,
) -> Result<(State, EventLoop<'static, State>), String> {
    // Discovery is deferred to the first presentation: the resident must not
    // pay for reading 180 desktop files before anyone presses the shortcut.
    let conn = Connection::connect_to_env()
        .map_err(|error| format!("could not connect to Wayland: {error}"))?;
    let (globals, mut event_queue) = registry_queue_init::<State>(&conn)
        .map_err(|error| format!("could not read Wayland globals: {error}"))?;
    let qh = event_queue.handle();
    let event_loop = EventLoop::<State>::try_new()
        .map_err(|error| format!("could not create event loop: {error}"))?;
    let loop_handle = event_loop.handle();
    let compositor = CompositorState::bind(&globals, &qh)
        .map_err(|error| format!("Wayland compositor unavailable: {error}"))?;
    let background_effect = BackgroundEffectState::new(&globals, &qh);
    let shell = Shell::bind(&globals, &qh)?;
    let shm =
        Shm::bind(&globals, &qh).map_err(|error| format!("shared memory unavailable: {error}"))?;
    let (fractional_manager, viewporter) = bind_optional(&globals, &qh);
    let data_device_manager = DataDeviceManagerState::bind(&globals, &qh).ok();
    let output_state = OutputState::new(&globals, &qh);
    let seat_state = SeatState::new(&globals, &qh);
    let (icon_sender, icon_channel): (Sender<icons::IconEvent>, Channel<icons::IconEvent>) =
        calloop::channel::channel();
    loop_handle
        .insert_source(icon_channel, |event, _, state: &mut State| {
            if let Event::Msg(event) = event {
                let redraw = state.icons.complete(event);
                let visible = state
                    .presented
                    .as_ref()
                    .is_some_and(|presented| presented.mapped && presented.configured);
                // The probe hides on its first frame callback, so a late icon
                // must not replace that frame with a second buffer.
                #[cfg(feature = "probe")]
                let visible = visible && !state.probe_frame_pending;
                if redraw
                    && visible
                    && let Err(error) = state.draw_surface()
                {
                    state.fail(error);
                }
            }
        })
        .map_err(|error| format!("could not watch icon worker: {error:?}"))?;
    let app_id = application_id();
    let mut state = State {
        registry_state: RegistryState::new(&globals),
        output_state,
        seat_state,
        compositor,
        background_effect,
        external_blur: resolve_external_blur(
            std::env::var("LILT_EXTERNAL_BLUR").ok().as_deref(),
            external_blur,
        ),
        shell,
        activation: globals.bind(&qh, 1..=1, NoEvents).ok(),
        #[cfg(not(feature = "probe"))]
        pending_token: None,
        shm,
        fractional_manager,
        viewporter,
        data_device_manager,
        data_devices: Vec::new(),
        conn: conn.clone(),
        qh: qh.clone(),
        loop_handle: loop_handle.clone(),
        keyboards: Vec::new(),
        pointers: Vec::new(),
        pointer_pressed: None,
        caret_timer: None,
        pending_paste: None,
        presented: None,
        app: App::new(
            resident,
            rows,
            app_id.clone(),
            icons::Cache::new(icon_sender),
        ),
        #[cfg(not(feature = "probe"))]
        pending_launch: None,
        #[cfg(feature = "probe")]
        probe_frame_pending: false,
    };
    // Deliver initial seat capabilities, output geometry and shm formats before
    // the launcher can receive its first presentation request.
    event_queue
        .roundtrip(&mut state)
        .map_err(|error| format!("Wayland setup failed: {error}"))?;

    if resident {
        let (sender, channel): (Sender<service::Command>, Channel<service::Command>) =
            calloop::channel::channel();
        loop_handle
            .insert_source(channel, |event, _, state: &mut State| match event {
                Event::Msg(service::Command::Present(token)) => {
                    if let Err(error) = state.present(token) {
                        state.fail(error);
                    }
                }
                Event::Msg(service::Command::Quit) => state.exit = true,
                Event::Closed => {}
            })
            .map_err(|error| format!("could not watch activation channel: {error:?}"))?;
        service::start(&app_id, sender)?;
    }
    WaylandSource::new(conn.clone(), event_queue)
        .insert(loop_handle)
        .map_err(|error| format!("could not watch Wayland socket: {error:?}"))?;

    Ok((state, event_loop))
}

pub fn run(resident: bool, rows: usize, external_blur: bool) -> Result<(), String> {
    let preference = std::env::var("LILT_BACKEND").ok();
    let session_type = std::env::var("XDG_SESSION_TYPE").ok();
    let has_wayland = non_empty_env("WAYLAND_DISPLAY") || non_empty_env("WAYLAND_SOCKET");
    let has_x11_display = non_empty_env("DISPLAY");
    match select_backend(
        preference.as_deref(),
        session_type.as_deref(),
        has_wayland,
        has_x11_display,
        cfg!(feature = "x11"),
    )? {
        BackendChoice::Wayland => run_wayland(resident, rows, external_blur),
        BackendChoice::X11 => run_x11(resident, rows),
        BackendChoice::Auto { has_x11, .. } => match run_wayland(resident, rows, external_blur) {
            Ok(()) => Ok(()),
            Err(wayland_error)
                if has_x11 && wayland_error.starts_with("could not connect to Wayland:") =>
            {
                eprintln!("Lilt: {wayland_error}; falling back to X11");
                run_x11(resident, rows).map_err(|x11_error| format!("{wayland_error}; {x11_error}"))
            }
            Err(error) => Err(error),
        },
    }
}

#[cfg(feature = "x11")]
fn run_x11(resident: bool, rows: usize) -> Result<(), String> {
    x11::run(resident, rows)
}

#[cfg(not(feature = "x11"))]
fn run_x11(_resident: bool, _rows: usize) -> Result<(), String> {
    Err("this build does not include X11 support".into())
}

fn run_wayland(resident: bool, rows: usize, external_blur: bool) -> Result<(), String> {
    // Arbitrate before connecting to Wayland, even when several launches race.
    let owner = if resident {
        None
    } else {
        let Some(owner) = claim_panel(&application_id())? else {
            return Ok(());
        };
        Some(owner)
    };
    let (mut state, mut event_loop) = setup(resident, rows, external_blur)?;
    #[cfg(feature = "probe")]
    if resident {
        println!("ready");
        let _ = io::stdout().flush();
    }

    if let Some(owner) = owner {
        let token = std::env::var("XDG_ACTIVATION_TOKEN")
            .ok()
            .filter(|s| lilt::session::valid_activation_token(s));
        state.show_surface(owner, token)?;
    }

    while !state.exit {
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
    use lilt::catalog::App;
    use xkbcommon::xkb;

    #[test]
    #[cfg(not(feature = "probe"))]
    #[ignore = "needs a private XDG fixture and a Wayland session"]
    fn wayland_keyboard() {
        use std::{env, path::Path, time::Duration};
        let root = std::path::PathBuf::from(env::var_os("LILT_KEY_FIXTURE").unwrap());
        assert_eq!(
            env::var_os("XDG_DATA_HOME").as_deref(),
            Some(root.as_os_str())
        );
        let expected_history = root.join("history.sqlite3");
        assert_eq!(
            env::var_os("LILT_HISTORY").as_deref(),
            Some(expected_history.as_os_str())
        );
        if env::var_os("PATH").as_deref() != Some(root.as_os_str()) {
            let status = std::process::Command::new(env::current_exe().unwrap())
                .args([
                    "--exact",
                    "ui::tests::wayland_keyboard",
                    "--ignored",
                    "--test-threads=1",
                ])
                .env("PATH", &root)
                .status()
                .unwrap();
            assert!(status.success());
            return;
        }
        assert_eq!(
            root.join("gio").read_link().unwrap(),
            Path::new("/bin/false")
        );
        let (mut ui, mut events) = setup(false, 7, false).unwrap();
        // Skip registration of the real session-bus service.
        ui.app_id = "local.lilt.KeyTest".into();
        ui.resident = true;
        ui.present(None).unwrap();
        let original = ui.presented.as_ref().unwrap().window.wl_surface().clone();
        assert!(claim_panel(&ui.app_id).unwrap().is_none());
        // Repeat before the compositor sends the initial configure.
        ui.present(None).unwrap();
        assert_eq!(
            ui.presented.as_ref().unwrap().window.wl_surface(),
            &original
        );
        fn wait(
            ui: &mut State,
            events: &mut EventLoop<'static, State>,
            ready: impl Fn(&State) -> bool,
        ) {
            for _ in 0..200 {
                if ready(ui) {
                    return;
                }
                events.dispatch(Duration::from_millis(20), ui).unwrap();
                assert!(ui.fatal.is_none(), "{:?}", ui.fatal);
            }
            panic!("no response from Wayland or the launch helper");
        }
        wait(&mut ui, &mut events, |s| {
            s.presented.as_ref().is_some_and(|p| p.mapped)
        });
        let key = |ui: &mut State, keysym, text: Option<&str>, repeat| {
            ui.handle_key(
                KeyEvent {
                    time: 0,
                    raw_code: 0,
                    keysym,
                    utf8: text.map(str::to_owned),
                },
                repeat,
                None,
            );
        };
        assert!(
            !ui.keyboards.is_empty(),
            "no keyboard on the first mapped frame"
        );
        assert!(!ui.light, "dark theme must be the default");
        ui.modifiers.ctrl = true;
        key(&mut ui, Keysym::s, Some("s"), false);
        assert!(ui.light, "Ctrl+S did not switch to the light palette");
        assert!(ui.query.is_empty(), "Ctrl+S inserted text into the query");
        key(&mut ui, Keysym::s, Some("s"), true);
        assert!(ui.light, "Ctrl+S key repeat toggled the theme back");
        key(&mut ui, Keysym::s, Some("s"), false);
        assert!(!ui.light, "second Ctrl+S press did not restore dark");
        ui.modifiers.ctrl = false;
        assert_eq!(ui.hits.iter().flatten().count(), 2);

        // Pointer frames only affect the presented surface: hover selects the
        // row under the logical pointer position, non-matching surfaces and
        // cancelled or non-left clicks do nothing, and removing/re-adding the
        // seat pointer capability releases and recreates the pointer cleanly.
        assert!(
            !ui.pointers.is_empty(),
            "no pointer on the first mapped frame"
        );
        let shadow = ui.presented.as_ref().unwrap().shadow;
        let pointer_surface = ui.presented.as_ref().unwrap().window.wl_surface().clone();
        let other_surface = ui.compositor.create_surface(&ui.qh);
        let pointer = ui.pointers[0].1.clone();
        let conn = ui.conn.clone();
        let qh = ui.qh.clone();
        let row_y = |slot: usize| {
            shadow.top as f64 + (HEADER + 1 + LIST_PAD) as f64 + (slot as f64 + 0.5) * ROW as f64
        };
        let x = shadow.left as f64 + WIDTH as f64 * 0.5;
        PointerHandler::pointer_frame(
            &mut ui,
            &conn,
            &qh,
            &pointer,
            &[PointerEvent {
                surface: other_surface.clone(),
                position: (x, row_y(1)),
                kind: PointerEventKind::Motion { time: 1 },
            }],
        );
        assert_eq!(
            ui.selected, 0,
            "pointer event for another surface moved selection"
        );
        PointerHandler::pointer_frame(
            &mut ui,
            &conn,
            &qh,
            &pointer,
            &[PointerEvent {
                surface: pointer_surface.clone(),
                position: (WIDTH as f64 * 0.5, row_y(1)),
                kind: PointerEventKind::Motion { time: 2 },
            }],
        );
        assert_eq!(ui.selected, 1, "hover did not select the pointed row");
        PointerHandler::pointer_frame(
            &mut ui,
            &conn,
            &qh,
            &pointer,
            &[PointerEvent {
                surface: pointer_surface.clone(),
                position: (WIDTH as f64 * 0.5, row_y(1)),
                kind: PointerEventKind::Press {
                    time: 3,
                    button: BTN_LEFT,
                    serial: 1,
                },
            }],
        );
        assert_eq!(ui.pointer_pressed, Some(1));
        PointerHandler::pointer_frame(
            &mut ui,
            &conn,
            &qh,
            &pointer,
            &[PointerEvent {
                surface: pointer_surface.clone(),
                position: (WIDTH as f64 * 0.5, 10.0),
                kind: PointerEventKind::Release {
                    time: 4,
                    button: BTN_LEFT,
                    serial: 2,
                },
            }],
        );
        assert!(ui.pointer_pressed.is_none() && ui.pending_launch.is_none());
        PointerHandler::pointer_frame(
            &mut ui,
            &conn,
            &qh,
            &pointer,
            &[PointerEvent {
                surface: pointer_surface.clone(),
                position: (WIDTH as f64 * 0.5, row_y(0)),
                kind: PointerEventKind::Motion { time: 5 },
            }],
        );
        assert_eq!(ui.selected, 0);
        let seat = ui.pointers[0].0.clone();
        let pointer_count = ui.pointers.len();
        SeatHandler::remove_capability(&mut ui, &conn, &qh, seat.clone(), Capability::Pointer);
        assert_eq!(ui.pointers.len(), pointer_count - 1);
        SeatHandler::new_capability(&mut ui, &conn, &qh, seat.clone(), Capability::Pointer);
        SeatHandler::new_capability(&mut ui, &conn, &qh, seat, Capability::Pointer);
        assert_eq!(ui.pointers.len(), pointer_count);
        other_surface.destroy();
        events.dispatch(Duration::from_millis(20), &mut ui).unwrap();
        assert!(ui.presented.is_some() && ui.fatal.is_none());

        key(&mut ui, Keysym::Up, None, false);
        assert_eq!(ui.selected, 1);
        // A repeated shortcut must not reset selection or clear a query.
        ui.modifiers.alt = true;
        for _ in 0..20 {
            ui.present(None).unwrap();
            assert_eq!(
                ui.presented.as_ref().unwrap().window.wl_surface(),
                &original
            );
            assert_eq!(ui.selected, 1);
        }
        ui.modifiers.alt = false;
        key(&mut ui, Keysym::Down, None, true);
        assert_eq!(ui.selected, 0);
        ui.modifiers.ctrl = true;
        key(&mut ui, Keysym::j, None, false);
        assert_eq!(ui.selected, 1);
        key(&mut ui, Keysym::k, None, false);
        assert_eq!(ui.selected, 0);
        ui.modifiers.ctrl = false;
        key(&mut ui, Keysym::e, Some("e"), false);
        ui.present(None).unwrap();
        assert_eq!(ui.query, "e");
        key(&mut ui, Keysym::BackSpace, None, false);
        ui.modifiers.ctrl = true;
        key(&mut ui, Keysym::a, Some("a"), false);
        assert!(ui.query.is_empty());
        ui.modifiers.ctrl = false;
        key(&mut ui, Keysym::a, Some("Α\n"), false);
        assert_eq!(ui.query, "Α");
        key(&mut ui, Keysym::BackSpace, None, true);
        assert!(ui.query.is_empty());
        key(&mut ui, Keysym::t, Some("visual studio code"), false);
        assert_eq!(ui.query, "visual studio code");
        ui.modifiers.ctrl = true;
        key(&mut ui, Keysym::w, None, false);
        assert_eq!(ui.query, "visual studio ");
        key(&mut ui, Keysym::w, None, false);
        assert_eq!(ui.query, "visual ");
        key(&mut ui, Keysym::U, None, false);
        assert!(ui.query.is_empty());
        key(&mut ui, Keysym::j, None, false);
        assert_eq!(ui.selected, 1);
        key(&mut ui, Keysym::K, None, false);
        assert_eq!(ui.selected, 0);
        ui.modifiers.ctrl = false;
        key(&mut ui, Keysym::e, Some("editor"), false);
        ui.modifiers.ctrl = true;
        key(&mut ui, Keysym::a, Some("a"), false);
        assert_eq!(ui.query, "editor");
        assert!(ui.query_selected);
        key(&mut ui, Keysym::w, None, false);
        assert!(ui.query.is_empty() && !ui.query_selected);
        ui.modifiers.ctrl = false;
        key(&mut ui, Keysym::e, Some("editor"), false);
        ui.modifiers.ctrl = true;
        key(&mut ui, Keysym::A, Some("A"), false);
        assert!(ui.query_selected);
        key(&mut ui, Keysym::BackSpace, None, false);
        assert!(ui.query.is_empty() && !ui.query_selected);
        ui.modifiers.ctrl = false;
        key(&mut ui, Keysym::e, Some("editor"), false);
        ui.modifiers.ctrl = true;
        key(&mut ui, Keysym::a, Some("a"), false);
        assert!(ui.query_selected);
        key(&mut ui, Keysym::Delete, None, false);
        assert!(ui.query.is_empty() && !ui.query_selected);
        ui.modifiers.ctrl = false;
        key(&mut ui, Keysym::e, Some("editor"), false);
        key(&mut ui, Keysym::Delete, None, false);
        assert_eq!(ui.query, "editor");
        ui.modifiers.ctrl = true;
        key(&mut ui, Keysym::a, Some("a"), false);
        assert!(ui.query_selected);
        key(&mut ui, Keysym::u, None, false);
        assert!(ui.query.is_empty() && !ui.query_selected);
        ui.modifiers.ctrl = false;
        key(&mut ui, Keysym::e, Some("editor"), false);
        ui.modifiers.ctrl = true;
        key(&mut ui, Keysym::a, Some("a"), false);
        assert!(ui.query_selected);
        ui.modifiers.ctrl = false;
        key(&mut ui, Keysym::t, Some("t"), false);
        assert_eq!(ui.query, "t");
        assert!(!ui.query_selected);
        ui.modifiers.ctrl = true;
        key(&mut ui, Keysym::u, None, false);
        assert!(ui.query.is_empty());
        ui.modifiers.ctrl = false;
        key(&mut ui, Keysym::x, Some(&"x".repeat(200)), false);
        assert_eq!(ui.query.len(), lilt::search::MAX_QUERY);
        // A Wayland keyboard-leave event clears held Ctrl/Alt/Shift/logo state
        // and dismisses the focused panel so the next presentation cannot
        // interpret stale modifiers.
        let (_, keyboard) = ui.keyboards[0].clone();
        let conn = ui.conn.clone();
        let qh = ui.qh.clone();
        let surface = ui.presented.as_ref().unwrap().window.wl_surface().clone();
        ui.modifiers = Modifiers {
            ctrl: true,
            alt: true,
            shift: true,
            logo: true,
            caps_lock: true,
            num_lock: true,
        };
        KeyboardHandler::leave(&mut ui, &conn, &qh, &keyboard, &surface, 0);
        assert!(ui.presented.is_none());
        assert!(
            !ui.modifiers.ctrl
                && !ui.modifiers.alt
                && !ui.modifiers.shift
                && !ui.modifiers.logo
                && !ui.modifiers.caps_lock
                && !ui.modifiers.num_lock
        );
        key(&mut ui, Keysym::Return, None, false);
        assert!(ui.pending_launch.is_none());
        // Escape dismissal goes through the same hide path and clears modifiers.
        ui.present(None).unwrap();
        ui.modifiers.alt = true;
        key(&mut ui, Keysym::Escape, None, false);
        assert!(ui.presented.is_none() && !ui.modifiers.alt);
        // A dismissal releases ownership immediately, without a debounce delay.
        ui.present(None).unwrap();
        assert!(ui.presented.is_some());
        assert!(ui.query.is_empty() && !ui.query_selected);
        key(&mut ui, Keysym::Return, None, true);
        assert!(ui.pending_launch.is_none());
        key(&mut ui, Keysym::Return, None, false);
        wait(&mut ui, &mut events, |s| s.pending_launch.is_none());
        assert!(ui.failed && ui.presented.is_some());
        key(&mut ui, Keysym::e, Some("editor"), false);
        assert!(!ui.failed);
        assert_eq!(
            ui.index.app(ui.hits[ui.selected].unwrap()).name.as_ref(),
            "Editor"
        );
        std::fs::remove_file(root.join("gio")).unwrap();
        std::os::unix::fs::symlink("/bin/true", root.join("gio")).unwrap();
        key(&mut ui, Keysym::KP_Enter, None, false);
        wait(&mut ui, &mut events, |s| s.pending_launch.is_none());
        assert!(!ui.failed && ui.presented.is_none() && !ui.exit);
        let history = lilt::history::History::load_from(&expected_history);
        assert_eq!(history.len(), 1, "successful launch was not recorded");
        assert!(
            lilt::history::load_scores_from(&expected_history, lilt::frecency::now_unix_secs(),)
                .contains_key("Editor.desktop")
        );

        // Alt+digit launches the corresponding visible slot, ignores repeats
        // and out-of-range slots, Alt+0 launches the last visible match and a
        // successful launch records history.
        ui.present(None).unwrap();
        wait(&mut ui, &mut events, |s| {
            s.presented.as_ref().is_some_and(|p| p.mapped)
        });
        key(&mut ui, Keysym::t, Some("term"), false);
        assert_eq!(ui.hits.iter().flatten().count(), 1);
        ui.modifiers.alt = true;
        key(&mut ui, Keysym::_1, None, true);
        assert!(ui.pending_launch.is_none() && ui.presented.is_some());
        key(&mut ui, Keysym::_2, None, false);
        assert!(ui.pending_launch.is_none() && ui.presented.is_some());
        assert_eq!(
            lilt::history::History::load_from(&expected_history).len(),
            1,
            "ignored Alt+digit changed launch history"
        );
        key(&mut ui, Keysym::_1, None, false);
        ui.modifiers.alt = false;
        wait(&mut ui, &mut events, |s| s.pending_launch.is_none());
        assert!(!ui.failed && ui.presented.is_none() && !ui.exit);
        let history = lilt::history::History::load_from(&expected_history);
        assert_eq!(history.len(), 2, "Alt+1 launch was not recorded");

        ui.present(None).unwrap();
        wait(&mut ui, &mut events, |s| {
            s.presented.as_ref().is_some_and(|p| p.mapped)
        });
        key(&mut ui, Keysym::t, Some("term"), false);
        ui.modifiers.alt = true;
        key(&mut ui, Keysym::KP_0, None, false);
        ui.modifiers.alt = false;
        wait(&mut ui, &mut events, |s| s.pending_launch.is_none());
        assert!(!ui.failed && ui.presented.is_none() && !ui.exit);
        let history = lilt::history::History::load_from(&expected_history);
        assert_eq!(history.len(), 2, "Alt+0 should update the existing entry");
        assert!(
            lilt::history::load_scores_from(&expected_history, lilt::frecency::now_unix_secs(),)
                .contains_key("Terminal.desktop")
        );

        // A second Enter while the first launch is still waiting on gio must
        // not spawn another helper or dismiss a newer presentation.
        std::fs::remove_file(root.join("gio")).unwrap();
        let log = root.join("gio.log");
        let script = format!(
            "#!/bin/sh\n/bin/sleep 0.2\n/bin/echo invoked >> '{}'\n",
            log.display()
        );
        std::fs::write(root.join("gio"), script).unwrap();
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(root.join("gio"), std::fs::Permissions::from_mode(0o755))
                .unwrap();
        }
        ui.present(None).unwrap();
        wait(&mut ui, &mut events, |s| {
            s.presented.as_ref().is_some_and(|p| p.mapped)
        });
        key(&mut ui, Keysym::Return, None, false);
        assert!(ui.pending_launch.is_some());
        key(&mut ui, Keysym::Return, None, false);
        assert!(ui.pending_launch.is_some());
        wait(&mut ui, &mut events, |s| s.pending_launch.is_none());
        assert!(!ui.failed && ui.presented.is_none() && !ui.exit);
        assert_eq!(
            std::fs::read_to_string(&log)
                .unwrap_or_default()
                .lines()
                .count(),
            1,
            "rapid double Enter spawned more than one launch"
        );

        // Clicking a result selects and launches it; clicking again while the
        // first launch worker is pending must not spawn a second helper.
        std::fs::remove_file(root.join("gio")).unwrap();
        let pointer_log = root.join("pointer.log");
        std::fs::write(
            root.join("gio"),
            format!(
                "#!/bin/sh\n/bin/sleep 0.2\n/bin/echo pointer >> '{}'\n",
                pointer_log.display()
            ),
        )
        .unwrap();
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(root.join("gio"), std::fs::Permissions::from_mode(0o755))
                .unwrap();
        }
        ui.present(None).unwrap();
        wait(&mut ui, &mut events, |s| {
            s.presented.as_ref().is_some_and(|p| p.mapped)
        });
        assert_eq!(ui.hits.iter().flatten().count(), 2);
        let shadow = ui.presented.as_ref().unwrap().shadow;
        let pointer_surface = ui.presented.as_ref().unwrap().window.wl_surface().clone();
        let pointer = ui.pointers.first().expect("seat pointer").1.clone();
        let conn = ui.conn.clone();
        let qh = ui.qh.clone();
        let x = shadow.left as f64 + WIDTH as f64 * 0.5;
        let row_y = |slot: usize| {
            shadow.top as f64 + (HEADER + 1 + LIST_PAD) as f64 + (slot as f64 + 0.5) * ROW as f64
        };
        let click = |slot: usize, time: u32| {
            [
                PointerEvent {
                    surface: pointer_surface.clone(),
                    position: (x, row_y(slot)),
                    kind: PointerEventKind::Press {
                        time,
                        button: BTN_LEFT,
                        serial: time,
                    },
                },
                PointerEvent {
                    surface: pointer_surface.clone(),
                    position: (x, row_y(slot)),
                    kind: PointerEventKind::Release {
                        time: time + 1,
                        button: BTN_LEFT,
                        serial: time + 1,
                    },
                },
            ]
        };
        let events_first = click(1, 10);
        PointerHandler::pointer_frame(&mut ui, &conn, &qh, &pointer, &events_first);
        assert!(ui.pending_launch.is_some(), "click did not start a launch");
        let events_second = click(0, 20);
        PointerHandler::pointer_frame(&mut ui, &conn, &qh, &pointer, &events_second);
        assert!(ui.pending_launch.is_some());
        wait(&mut ui, &mut events, |s| s.pending_launch.is_none());
        assert!(!ui.failed && ui.presented.is_none() && !ui.exit);
        assert_eq!(
            std::fs::read_to_string(&pointer_log)
                .unwrap_or_default()
                .lines()
                .count(),
            1,
            "pointer click while pending spawned another launch"
        );

        // Opt-in live clipboard check for a private compositor session; it is
        // skipped in the normal live-session script so it cannot overwrite the
        // user's clipboard.
        if env::var_os("LILT_KEY_CLIPBOARD").is_some() {
            assert!(
                Path::new("/usr/bin/wl-copy").is_file(),
                "wl-copy is required for the live clipboard check"
            );
            assert!(
                std::process::Command::new("/usr/bin/wl-copy")
                    .arg("clipboard text")
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .status()
                    .unwrap()
                    .success()
            );
            // The pointer launch hid the last surface. Mutter sends selection
            // offers only once this client has keyboard focus again.
            ui.present(None).unwrap();
            wait(&mut ui, &mut events, |s| {
                s.data_devices
                    .iter()
                    .any(|device| device.data().selection_offer().is_some())
            });
            // A live session can deliver a keyboard-leave for a previous
            // surface just after a new one maps. Dismissal cancels the paste,
            // so settle the presentation and retry if focus was lost.
            let mut pasted = false;
            for _ in 0..5 {
                if ui.presented.is_none() {
                    ui.present(None).unwrap();
                }
                wait(&mut ui, &mut events, |s| {
                    s.presented.as_ref().is_some_and(|p| p.mapped)
                });
                for _ in 0..10 {
                    if ui.presented.is_none() {
                        break;
                    }
                    events.dispatch(Duration::from_millis(20), &mut ui).unwrap();
                    assert!(ui.fatal.is_none(), "{:?}", ui.fatal);
                }
                if ui.presented.is_none() {
                    continue;
                }
                ui.modifiers.ctrl = true;
                key(&mut ui, Keysym::v, None, false);
                ui.modifiers.ctrl = false;
                for _ in 0..50 {
                    if ui.query == "clipboard text" && ui.pending_paste.is_none() {
                        pasted = true;
                        break;
                    }
                    if ui.presented.is_none() {
                        break;
                    }
                    events.dispatch(Duration::from_millis(20), &mut ui).unwrap();
                    assert!(ui.fatal.is_none(), "{:?}", ui.fatal);
                }
                if pasted {
                    break;
                }
            }
            let _ = std::process::Command::new("/usr/bin/wl-copy")
                .arg("--clear")
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
            assert!(pasted && !ui.failed && ui.query == "clipboard text");
        }
    }

    #[test]
    #[cfg(not(feature = "probe"))]
    #[ignore = "needs a private XDG fixture and a headless or live Wayland session"]
    fn wayland_lifecycle_soak() {
        use std::{env, fs, path::Path, time::Duration};
        let root = std::path::PathBuf::from(
            env::var_os("LILT_SOAK_FIXTURE").expect("set LILT_SOAK_FIXTURE (run scripts/soak.sh)"),
        );
        let expected_history = root.join("history.sqlite3");
        assert_eq!(
            env::var_os("XDG_DATA_HOME").as_deref(),
            Some(root.as_os_str())
        );
        assert_eq!(
            env::var_os("LILT_HISTORY").as_deref(),
            Some(expected_history.as_os_str())
        );
        if env::var_os("PATH").as_deref() != Some(root.as_os_str()) {
            let status = std::process::Command::new(env::current_exe().unwrap())
                .args([
                    "--exact",
                    "ui::tests::wayland_lifecycle_soak",
                    "--ignored",
                    "--test-threads=1",
                    "--nocapture",
                ])
                .env("PATH", &root)
                .status()
                .unwrap();
            assert!(status.success());
            return;
        }
        let cycles: usize = env::var("LILT_SOAK_CYCLES")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(600);
        assert!(
            (500..=1000).contains(&cycles),
            "soak cycles must be 500..=1000"
        );
        assert_eq!(
            root.join("gio").read_link().unwrap(),
            Path::new("/bin/true")
        );

        #[derive(Clone, Copy)]
        struct Sample {
            rss_kib: u64,
            pss_kib: u64,
            fds: usize,
            memfds: usize,
        }
        fn sample() -> Sample {
            let rollup = fs::read_to_string("/proc/self/smaps_rollup").unwrap_or_default();
            let kib = |key: &str| {
                rollup
                    .lines()
                    .find_map(|line| line.strip_prefix(key))
                    .and_then(|rest| rest.split_whitespace().next())
                    .and_then(|value| value.parse().ok())
                    .unwrap_or(0)
            };
            let fds = fs::read_dir("/proc/self/fd")
                .map(|entries| entries.count())
                .unwrap_or(0);
            let maps = fs::read_to_string("/proc/self/maps").unwrap_or_default();
            let memfds = maps.lines().filter(|line| line.contains("memfd:")).count();
            Sample {
                rss_kib: kib("Rss:"),
                pss_kib: kib("Pss:"),
                fds,
                memfds,
            }
        }

        let (mut ui, mut events) = setup(false, 7, false).unwrap();
        ui.app_id = format!("local.lilt.SoakTest.p{}", std::process::id());
        ui.resident = true;
        fn wait(
            ui: &mut State,
            events: &mut EventLoop<'static, State>,
            ready: impl Fn(&State) -> bool,
        ) {
            for _ in 0..400 {
                if ready(ui) {
                    return;
                }
                events.dispatch(Duration::from_millis(10), ui).unwrap();
                assert!(ui.fatal.is_none(), "{:?}", ui.fatal);
            }
            panic!("timed out waiting for a soak lifecycle transition");
        }
        fn key(ui: &mut State, keysym: Keysym, text: Option<&str>) {
            ui.handle_key(
                KeyEvent {
                    time: 0,
                    raw_code: 0,
                    keysym,
                    utf8: text.map(str::to_owned),
                },
                false,
                None,
            );
        }
        let run_cycle = |ui: &mut State, events: &mut EventLoop<'static, State>, i: usize| {
            ui.present(None).unwrap();
            wait(ui, events, |s| {
                s.presented.as_ref().is_some_and(|p| p.mapped)
            });
            assert!(ui.query.is_empty(), "query was not reset before cycle {i}");
            assert!(!ui.failed);
            if i.is_multiple_of(2) {
                key(ui, Keysym::e, Some("e"));
            } else {
                key(ui, Keysym::t, Some("t"));
            }
            assert!(!ui.query.is_empty());
            assert!(ui.hits.iter().flatten().count() >= 1);
            if i.is_multiple_of(3) {
                ui.modifiers.alt = true;
                key(ui, Keysym::_1, None);
                ui.modifiers.alt = false;
            } else {
                key(ui, Keysym::Return, None);
            }
            wait(ui, events, |s| {
                s.pending_launch.is_none() && s.presented.is_none()
            });
            assert!(!ui.failed, "launch failed in cycle {i}");
            assert!(!ui.exit, "resident exited in cycle {i}");
        };

        let warmup = 32.min(cycles / 2);
        for i in 0..warmup {
            run_cycle(&mut ui, &mut events, i);
        }
        let baseline = sample();
        assert_eq!(baseline.memfds, 0, "hidden baseline retained memfd buffers");
        let mut max_memfds = 0usize;
        let mut max_fds = baseline.fds;
        for i in warmup..cycles {
            run_cycle(&mut ui, &mut events, i);
            let current = sample();
            assert_eq!(
                current.memfds, 0,
                "hidden cycle {i} retained a memfd buffer"
            );
            max_memfds = max_memfds.max(current.memfds);
            max_fds = max_fds.max(current.fds);
            if (i + 1) % 100 == 0 || i + 1 == cycles {
                println!(
                    "soak cycles={} rss_kib={} pss_kib={} fds={} memfds={}",
                    i + 1,
                    current.rss_kib,
                    current.pss_kib,
                    current.fds,
                    current.memfds
                );
            }
        }
        let end = sample();
        println!(
            "soak baseline rss_kib={} pss_kib={} fds={} memfds={}",
            baseline.rss_kib, baseline.pss_kib, baseline.fds, baseline.memfds
        );
        println!(
            "soak end rss_kib={} pss_kib={} fds={} memfds={} max_fds={} max_memfds={}",
            end.rss_kib, end.pss_kib, end.fds, end.memfds, max_fds, max_memfds
        );
        assert_eq!(end.memfds, 0, "hidden resident retained a memfd buffer");
        assert!(
            end.fds <= baseline.fds,
            "file descriptors leaked: baseline {} end {}",
            baseline.fds,
            end.fds
        );
        assert!(
            end.rss_kib <= baseline.rss_kib + 1024,
            "RSS grew by {} KiB over {} cycles",
            end.rss_kib.saturating_sub(baseline.rss_kib),
            cycles - warmup
        );
        assert!(
            end.pss_kib <= baseline.pss_kib + 512,
            "PSS grew by {} KiB over {} cycles",
            end.pss_kib.saturating_sub(baseline.pss_kib),
            cycles - warmup
        );
        let history = lilt::history::History::load_from(&expected_history);
        assert_eq!(history.len(), 2, "soak launches were not persisted");
    }

    #[test]
    fn duplicate_panel_is_rejected_but_probes_are_independent() {
        let id = format!("local.lilt.Test.p{}", std::process::id());
        let owner = claim_panel(&id).unwrap().unwrap();
        assert!(claim_panel(&id).unwrap().is_none());
        assert!(claim_panel(&format!("{id}.Probe")).unwrap().is_some());
        assert!(
            claim_panel_scoped(&id, "x11", &wayland_display_scope())
                .unwrap()
                .is_some()
        );
        drop(owner);
    }

    #[test]
    fn backend_selection_prefers_wayland_and_validates_overrides() {
        assert_eq!(
            select_backend(None, Some("wayland"), true, true, true).unwrap(),
            BackendChoice::Auto {
                has_wayland: true,
                has_x11: true
            }
        );
        assert_eq!(
            select_backend(Some("auto"), Some("wayland"), true, true, false).unwrap(),
            BackendChoice::Wayland
        );
        assert_eq!(
            select_backend(None, Some("x11"), false, true, true).unwrap(),
            BackendChoice::X11
        );
        assert_eq!(
            select_backend(Some("x11"), Some("wayland"), true, true, true).unwrap(),
            BackendChoice::X11
        );
        assert_eq!(
            select_backend(Some("wayland"), Some("x11"), false, true, true).unwrap(),
            BackendChoice::Wayland
        );
        assert!(select_backend(Some("x11"), None, true, true, false).is_err());
        assert!(select_backend(None, None, false, true, false).is_err());
        assert!(select_backend(None, None, false, false, true).is_err());
        assert!(select_backend(Some("bogus"), None, true, true, true).is_err());
    }

    #[test]
    fn word_delete_matches_readline() {
        for (before, after) in [
            ("foo bar", "foo "),
            ("foo bar   ", "foo "),
            ("foo   bar", "foo   "),
            ("foo", ""),
            (" foo", " "),
            ("   ", ""),
            ("", ""),
            ("café déjà", "café "),
        ] {
            let mut query = before.to_owned();
            delete_last_word(&mut query);
            assert_eq!(query, after, "from {before:?}");
        }
    }

    #[test]
    fn panel_height_follows_visible_rows_and_messages() {
        let mut hits = [None; MAX_RESULTS];
        assert_eq!(layout_height(&hits), HEADER + 1 + MESSAGE_HEIGHT);
        hits[0] = Some(0);
        assert_eq!(
            layout_height(&hits),
            HEADER + 1 + LIST_PAD + draw::LIST_BOTTOM + ROW
        );
        for slot in &mut hits[1..] {
            *slot = Some(0);
        }
        assert_eq!(
            layout_height(&hits),
            HEADER + 1 + LIST_PAD + draw::LIST_BOTTOM + MAX_RESULTS as u32 * ROW
        );
    }

    #[test]
    fn empty_index_and_queries_are_reported() {
        let apps = vec![App {
            id: "Terminal.desktop".into(),
            name: "Terminal".into(),
            icon: None,
        }];
        let index = Index::new(apps);
        assert_eq!(index.top("", 7).iter().flatten().count(), 1);
        assert_eq!(index.top("missing", 7).iter().flatten().count(), 0);
        assert!(Index::new(Vec::new()).is_empty());
        assert!(!index.is_empty());
    }

    const COMPOSE_FIXTURE: &str = r#"
<dead_acute> <e> : "é" U00e9
<dead_acute> <a> : "á" U00e1
<dead_acute> <space> : "'" U0027
<dead_grave> <a> : "à" U00e0
<Multi_key> <apostrophe> <e> : "é" U00e9
<Multi_key> <a> <e> : "æ" U00e6
<Multi_key> <o> <c> : "©" U00a9
"#;

    /// A small xkbcommon client mirroring SCTK's keymap, modifier and compose
    /// handling so tests drive the real editing rules with physical keys.
    struct Xkb {
        keymap: xkb::Keymap,
        state: xkb::State,
        compose: xkb::compose::State,
    }

    impl Xkb {
        fn new(layout: &str, variant: &str, options: Option<&str>) -> Self {
            let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
            let keymap = xkb::Keymap::new_from_names(
                &context,
                "evdev",
                "pc105",
                layout,
                variant,
                options.map(str::to_owned),
                xkb::COMPILE_NO_FLAGS,
            )
            .unwrap_or_else(|| panic!("cannot compile layout {layout:?}"));
            let table = xkb::compose::Table::new_from_buffer(
                &context,
                COMPOSE_FIXTURE,
                "en_US.UTF-8",
                xkb::compose::FORMAT_TEXT_V1,
                xkb::compose::COMPILE_NO_FLAGS,
            )
            .expect("fixture compose table");
            let state = xkb::State::new(&keymap);
            let compose = xkb::compose::State::new(&table, xkb::compose::STATE_NO_FLAGS);
            Self {
                keymap,
                state,
                compose,
            }
        }

        fn code(&self, name: &str) -> xkb::Keycode {
            self.keymap
                .key_by_name(name)
                .unwrap_or_else(|| panic!("missing key {name:?}"))
        }

        fn modifiers(&self) -> Modifiers {
            Modifiers {
                ctrl: self
                    .state
                    .mod_name_is_active(xkb::MOD_NAME_CTRL, xkb::STATE_MODS_EFFECTIVE),
                alt: self
                    .state
                    .mod_name_is_active(xkb::MOD_NAME_ALT, xkb::STATE_MODS_EFFECTIVE),
                shift: self
                    .state
                    .mod_name_is_active(xkb::MOD_NAME_SHIFT, xkb::STATE_MODS_EFFECTIVE),
                caps_lock: self
                    .state
                    .mod_name_is_active(xkb::MOD_NAME_CAPS, xkb::STATE_MODS_EFFECTIVE),
                logo: self
                    .state
                    .mod_name_is_active(xkb::MOD_NAME_LOGO, xkb::STATE_MODS_EFFECTIVE),
                num_lock: self
                    .state
                    .mod_name_is_active(xkb::MOD_NAME_NUM, xkb::STATE_MODS_EFFECTIVE),
            }
        }

        fn press_named(&mut self, name: &str) -> KeyEvent {
            let code = self.code(name);
            self.state.update_key(code, xkb::KeyDirection::Down);
            let keysym = self.state.key_get_one_sym(code);
            let utf8 = match self.compose.feed(keysym) {
                xkb::FeedResult::Ignored => None,
                xkb::FeedResult::Accepted => match self.compose.status() {
                    xkb::Status::Composed => self.compose.utf8(),
                    xkb::Status::Nothing => Some(self.state.key_get_utf8(code)),
                    _ => None,
                },
            };
            KeyEvent {
                time: 0,
                raw_code: code.raw().saturating_sub(8),
                keysym,
                utf8,
            }
        }

        fn release_named(&mut self, name: &str) {
            let code = self.code(name);
            self.state.update_key(code, xkb::KeyDirection::Up);
        }

        fn tap_named(&mut self, name: &str) -> (KeyEvent, Modifiers) {
            let event = self.press_named(name);
            let modifiers = self.modifiers();
            self.release_named(name);
            (event, modifiers)
        }

        fn with_modifiers(&mut self, held: &[&str], name: &str) -> (KeyEvent, Modifiers) {
            for modifier in held {
                self.press_named(modifier);
            }
            let result = self.tap_named(name);
            for modifier in held.iter().rev() {
                self.release_named(modifier);
            }
            result
        }
    }

    fn apply(
        query: &mut String,
        selected: &mut bool,
        event: &KeyEvent,
        modifiers: Modifiers,
        repeat: bool,
    ) -> KeyAction {
        query_key_action(
            query,
            selected,
            modifiers,
            event.keysym,
            event.utf8.as_deref(),
            repeat,
        )
    }

    fn type_named_keys(xkb: &mut Xkb, query: &mut String, selected: &mut bool, names: &[&str]) {
        for name in names {
            let (event, modifiers) = xkb.tap_named(name);
            apply(query, selected, &event, modifiers, false);
        }
    }

    #[test]
    fn us_layout_types_edits_and_clears_like_a_single_line_field() {
        let mut xkb = Xkb::new("us", "", None);
        let (mut query, mut selected) = (String::new(), false);
        type_named_keys(
            &mut xkb,
            &mut query,
            &mut selected,
            &["AD03", "AC03", "AD08", "AD05", "AD09", "AD04"],
        );
        assert_eq!(query, "editor");
        let (event, modifiers) = xkb.with_modifiers(&["LFSH"], "AD03");
        assert_eq!(
            apply(&mut query, &mut selected, &event, modifiers, false),
            KeyAction::Edited
        );
        assert_eq!(query, "editorE");
        let (event, modifiers) = xkb.tap_named("BKSP");
        assert_eq!(
            apply(&mut query, &mut selected, &event, modifiers, false),
            KeyAction::Edited
        );
        assert_eq!(query, "editor");
        let (event, modifiers) = xkb.tap_named("DELE");
        assert_eq!(
            apply(&mut query, &mut selected, &event, modifiers, false),
            KeyAction::Ignore
        );
        assert_eq!(query, "editor");

        let (event, modifiers) = xkb.with_modifiers(&["LCTL"], "AC01");
        assert_eq!(
            apply(&mut query, &mut selected, &event, modifiers, false),
            KeyAction::SelectionChanged
        );
        assert!(selected);
        let (event, modifiers) = xkb.tap_named("AD03");
        assert_eq!(
            apply(&mut query, &mut selected, &event, modifiers, false),
            KeyAction::Edited
        );
        assert_eq!(query, "e");
        assert!(!selected);

        type_named_keys(
            &mut xkb,
            &mut query,
            &mut selected,
            &["AC03", "AD08", "AD05", "AD09", "AD04"],
        );
        assert_eq!(query, "editor");
        let (event, modifiers) = xkb.with_modifiers(&["LCTL"], "AC01");
        apply(&mut query, &mut selected, &event, modifiers, false);
        let (event, modifiers) = xkb.with_modifiers(&["LCTL"], "AD03");
        assert_eq!(
            apply(&mut query, &mut selected, &event, modifiers, false),
            KeyAction::Ignore
        );
        assert_eq!(query, "editor");
        let (event, modifiers) = xkb.with_modifiers(&["LCTL"], "AD03");
        assert_eq!(
            apply(&mut query, &mut selected, &event, modifiers, false),
            KeyAction::Ignore
        );
        let (event, modifiers) = xkb.tap_named("BKSP");
        assert_eq!(
            apply(&mut query, &mut selected, &event, modifiers, false),
            KeyAction::Edited
        );
        assert_eq!(query, "");
        assert!(!selected);
    }

    #[test]
    fn dead_keys_compose_altgr_accents_and_non_latin_layouts_type_text() {
        // US international: dead acute and dead grave compose with the next key.
        let mut xkb = Xkb::new("us_intl", "", None);
        let (mut query, mut selected) = (String::new(), false);
        let (dead_acute, modifiers) = xkb.tap_named("AC11");
        assert_eq!(dead_acute.keysym, Keysym::dead_acute);
        assert_eq!(
            apply(&mut query, &mut selected, &dead_acute, modifiers, false),
            KeyAction::Ignore
        );
        let (event, modifiers) = xkb.tap_named("AD03");
        assert_eq!(
            apply(&mut query, &mut selected, &event, modifiers, false),
            KeyAction::Edited
        );
        assert_eq!(query, "é");
        let (dead_grave, modifiers) = xkb.tap_named("TLDE");
        assert_eq!(dead_grave.keysym, Keysym::dead_grave);
        apply(&mut query, &mut selected, &dead_grave, modifiers, false);
        let (event, modifiers) = xkb.tap_named("AC01");
        apply(&mut query, &mut selected, &event, modifiers, false);
        assert_eq!(query, "éà");
        let (dead_acute, modifiers) = xkb.tap_named("AC11");
        apply(&mut query, &mut selected, &dead_acute, modifiers, false);
        let (space, modifiers) = xkb.tap_named("SPCE");
        apply(&mut query, &mut selected, &space, modifiers, false);
        assert_eq!(query, "éà'");

        // Compose key sequences via Multi_key.
        let mut xkb = Xkb::new("us", "", Some("compose:ralt"));
        let (multi, modifiers) = xkb.tap_named("RALT");
        assert_eq!(multi.keysym, Keysym::Multi_key);
        apply(&mut query, &mut selected, &multi, modifiers, false);
        let (apostrophe, modifiers) = xkb.tap_named("AC11");
        apply(&mut query, &mut selected, &apostrophe, modifiers, false);
        let (event, modifiers) = xkb.tap_named("AD03");
        apply(&mut query, &mut selected, &event, modifiers, false);
        assert_eq!(query, "éà'é");
        let (multi, modifiers) = xkb.tap_named("RALT");
        apply(&mut query, &mut selected, &multi, modifiers, false);
        let (a, modifiers) = xkb.tap_named("AC01");
        apply(&mut query, &mut selected, &a, modifiers, false);
        let (e, modifiers) = xkb.tap_named("AD03");
        apply(&mut query, &mut selected, &e, modifiers, false);
        assert_eq!(query, "éà'éæ");

        // French layout direct accented keys.
        let mut xkb = Xkb::new("fr", "", None);
        let mut french = String::new();
        let mut selected = false;
        for name in ["AE02", "AE07", "AE09", "AE10"] {
            let (event, modifiers) = xkb.tap_named(name);
            apply(&mut french, &mut selected, &event, modifiers, false);
        }
        assert_eq!(french, "éèçà");

        // German AltGr is Mod5, not Alt; it must still insert text.
        let mut xkb = Xkb::new("de", "", None);
        let (event, modifiers) = xkb.with_modifiers(&["RALT"], "AD01");
        assert!(!modifiers.alt && !modifiers.ctrl && !modifiers.logo);
        assert_eq!(event.utf8.as_deref(), Some("@"));
        let mut altgr = String::new();
        let mut selected = false;
        assert_eq!(
            apply(&mut altgr, &mut selected, &event, modifiers, false),
            KeyAction::Edited
        );
        assert_eq!(altgr, "@");
        // Ctrl+Alt is a shortcut modifier, not AltGr, and inserts nothing.
        let (event, modifiers) = xkb.with_modifiers(&["LCTL", "LALT"], "AD03");
        assert_eq!(
            apply(&mut altgr, &mut selected, &event, modifiers, false),
            KeyAction::Ignore
        );
        assert_eq!(altgr, "@");

        // Russian layout produces Cyrillic letters from the same physical keys.
        let mut xkb = Xkb::new("ru", "", None);
        let mut russian = String::new();
        let mut selected = false;
        for name in ["AC01", "AD03", "AC02"] {
            let (event, modifiers) = xkb.tap_named(name);
            apply(&mut russian, &mut selected, &event, modifiers, false);
        }
        assert_eq!(russian, "фуы");
    }

    #[test]
    fn numpad_enter_escape_and_key_repeat_have_stable_semantics() {
        let mut xkb = Xkb::new("us", "", None);
        let (mut query, mut selected) = (String::new(), false);
        let (kp_enter, modifiers) = xkb.tap_named("KPEN");
        assert_eq!(kp_enter.keysym, Keysym::KP_Enter);
        assert_eq!(
            apply(&mut query, &mut selected, &kp_enter, modifiers, false),
            KeyAction::Launch
        );
        assert_eq!(
            apply(&mut query, &mut selected, &kp_enter, modifiers, true),
            KeyAction::Ignore
        );
        let (return_key, modifiers) = xkb.tap_named("RTRN");
        assert_eq!(return_key.keysym, Keysym::Return);
        assert_eq!(
            apply(&mut query, &mut selected, &return_key, modifiers, false),
            KeyAction::Launch
        );
        assert_eq!(
            apply(&mut query, &mut selected, &return_key, modifiers, true),
            KeyAction::Ignore
        );
        let (escape, modifiers) = xkb.tap_named("ESC");
        assert_eq!(escape.keysym, Keysym::Escape);
        assert_eq!(
            apply(&mut query, &mut selected, &escape, modifiers, false),
            KeyAction::Dismiss
        );
        assert_eq!(
            apply(&mut query, &mut selected, &escape, modifiers, true),
            KeyAction::Ignore
        );

        let (event, modifiers) = xkb.tap_named("AD03");
        assert_eq!(
            apply(&mut query, &mut selected, &event, modifiers, false),
            KeyAction::Edited
        );
        assert_eq!(query, "e");
        assert_eq!(
            apply(&mut query, &mut selected, &event, modifiers, true),
            KeyAction::Edited
        );
        assert_eq!(query, "ee");
        let (down, modifiers) = xkb.tap_named("DOWN");
        assert_eq!(
            apply(&mut query, &mut selected, &down, modifiers, true),
            KeyAction::Navigate(1)
        );
        let (up, modifiers) = xkb.tap_named("UP");
        assert_eq!(
            apply(&mut query, &mut selected, &up, modifiers, true),
            KeyAction::Navigate(-1)
        );
    }

    #[test]
    fn visible_slot_requires_a_mapped_result() {
        let mut hits = [None; lilt::search::MAX_RESULTS];
        hits[0] = Some(4);
        hits[2] = Some(7);
        assert_eq!(visible_index(&hits, 0), Some(4));
        assert_eq!(visible_index(&hits, 1), None);
        assert_eq!(visible_index(&hits, 2), Some(7));
        assert_eq!(visible_index(&hits, lilt::search::MAX_RESULTS), None);
    }

    #[test]
    fn ctrl_s_toggles_theme_once_per_press_without_editing() {
        let ctrl = Modifiers {
            ctrl: true,
            ..Modifiers::default()
        };
        let mut query = String::from("editor");
        let mut selected = true;
        for keysym in [Keysym::s, Keysym::S] {
            assert_eq!(
                query_key_action(&mut query, &mut selected, ctrl, keysym, Some("s"), false),
                KeyAction::ToggleTheme,
                "{keysym:?}"
            );
            assert_eq!(
                query_key_action(&mut query, &mut selected, ctrl, keysym, Some("s"), true),
                KeyAction::Ignore,
                "repeat {keysym:?}"
            );
        }
        assert_eq!(query, "editor");
        assert!(selected);
        let ctrl_alt = Modifiers {
            ctrl: true,
            alt: true,
            ..Modifiers::default()
        };
        assert_eq!(
            query_key_action(
                &mut query,
                &mut selected,
                ctrl_alt,
                Keysym::s,
                Some("s"),
                false
            ),
            KeyAction::Ignore
        );
        let plain = Modifiers::default();
        selected = false;
        assert_eq!(
            query_key_action(
                &mut query,
                &mut selected,
                plain,
                Keysym::s,
                Some("s"),
                false
            ),
            KeyAction::Edited
        );
        assert_eq!(query, "editors");
    }

    fn pointer_hits(count: usize) -> Hits {
        let mut hits = [None; MAX_RESULTS];
        for (slot, entry) in hits.iter_mut().take(count).enumerate() {
            *entry = Some(slot + 10);
        }
        hits
    }

    fn row_center(slot: usize) -> (f32, f32) {
        let top = (HEADER + 1 + LIST_PAD) as f32;
        let y = top + slot as f32 * ROW as f32 + ROW as f32 * 0.5;
        (WIDTH as f32 * 0.5, y)
    }

    #[test]
    fn pointer_hit_testing_matches_the_drawn_row_rectangles() {
        let hits = pointer_hits(7);
        let top = (HEADER + 1 + LIST_PAD) as f32;
        for slot in 0..7 {
            let y = top + slot as f32 * ROW as f32;
            assert_eq!(row_at_point(&hits, 100.0, y + 0.5), None);
            assert_eq!(row_at_point(&hits, 100.0, y + 1.0), Some(slot));
            assert_eq!(row_at_point(&hits, 100.0, y + ROW as f32 * 0.5), Some(slot));
            assert_eq!(row_at_point(&hits, draw::ROW_INSET, y + 2.0), Some(slot));
            assert_eq!(
                row_at_point(
                    &hits,
                    WIDTH as f32 - draw::ROW_INSET - 0.01,
                    y + ROW as f32 - 1.0 - 0.01
                ),
                Some(slot)
            );
            assert_eq!(row_at_point(&hits, 100.0, y + 0.999), None);
            assert_eq!(row_at_point(&hits, 100.0, y + ROW as f32 - 1.0), None);
        }
        // Surface-local pointer coordinates stay logical at fractional and
        // integer output scales, so a click on the same drawn row resolves to
        // that row regardless of the scale used to rasterize its buffer.
        for scale in [1.0f32, 1.25, 1.5, 2.0] {
            for slot in 0..7 {
                let logical = row_center(slot);
                let physical_y = logical.1 * scale;
                assert_eq!(
                    row_at_point(&hits, logical.0, physical_y / scale),
                    Some(slot),
                    "scale {scale} slot {slot}"
                );
            }
        }
        assert_eq!(row_at_point(&hits, 100.0, top), None);
        assert_eq!(row_at_point(&hits, 100.0, top - 1.0), None);
        assert_eq!(row_at_point(&hits, 100.0, 10.0), None);
        assert_eq!(
            row_at_point(&hits, 100.0, top + 7.0 * ROW as f32 + 5.0),
            None
        );
        assert_eq!(row_at_point(&hits, draw::ROW_INSET - 0.01, top + 5.0), None);
        assert_eq!(
            row_at_point(&hits, WIDTH as f32 - draw::ROW_INSET, top + 5.0),
            None
        );
        assert_eq!(row_at_point(&hits, f32::NAN, top + 5.0), None);
        assert_eq!(row_at_point(&hits, 100.0, f32::INFINITY), None);
        assert_eq!(row_at_point(&pointer_hits(0), 100.0, top + 5.0), None);
    }

    #[test]
    fn pointer_hover_press_release_and_cancel_actions() {
        use smithay_client_toolkit::seat::pointer::BTN_RIGHT;

        let hits = pointer_hits(4);
        let (x, y) = row_center(1);
        let (_, y0) = row_center(0);
        let (_, y2) = row_center(2);
        let (_, y3) = row_center(3);
        let mut pressed = None;
        let enter = PointerEventKind::Enter { serial: 1 };
        let leave = PointerEventKind::Leave { serial: 2 };
        let motion = PointerEventKind::Motion { time: 3 };
        let left_press = PointerEventKind::Press {
            time: 4,
            button: BTN_LEFT,
            serial: 5,
        };
        let left_release = PointerEventKind::Release {
            time: 6,
            button: BTN_LEFT,
            serial: 7,
        };
        let right_press = PointerEventKind::Press {
            time: 8,
            button: BTN_RIGHT,
            serial: 9,
        };
        let right_release = PointerEventKind::Release {
            time: 10,
            button: BTN_RIGHT,
            serial: 11,
        };
        let axis = PointerEventKind::Axis {
            time: 12,
            horizontal: Default::default(),
            vertical: Default::default(),
            source: None,
        };

        // Enter and motion hover-select rows without launching; leaving clears
        // an in-progress press.
        assert_eq!(
            pointer_action(&mut pressed, &hits, x, y, pointer_kind(&enter)),
            PointerAction::Select(1)
        );
        assert_eq!(pressed, None);
        assert_eq!(
            pointer_action(&mut pressed, &hits, x, y0, pointer_kind(&motion)),
            PointerAction::Select(0)
        );
        assert_eq!(
            pointer_action(&mut pressed, &hits, x, 10.0, pointer_kind(&motion)),
            PointerAction::None
        );
        assert_eq!(
            pointer_action(&mut pressed, &hits, x, y2, pointer_kind(&left_press)),
            PointerAction::Select(2)
        );
        assert_eq!(pressed, Some(2));
        assert_eq!(
            pointer_action(&mut pressed, &hits, x, y2, pointer_kind(&left_release)),
            PointerAction::Launch(2)
        );
        assert_eq!(pressed, None);
        assert_eq!(
            pointer_action(&mut pressed, &hits, x, y2, pointer_kind(&left_release)),
            PointerAction::None
        );

        // Releasing on another row or after leaving the panel cancels the click.
        assert_eq!(
            pointer_action(&mut pressed, &hits, x, y, pointer_kind(&left_press)),
            PointerAction::Select(1)
        );
        assert_eq!(
            pointer_action(&mut pressed, &hits, x, y2, pointer_kind(&left_release)),
            PointerAction::None
        );
        assert_eq!(pressed, None);
        assert_eq!(
            pointer_action(&mut pressed, &hits, x, y, pointer_kind(&left_press)),
            PointerAction::Select(1)
        );
        assert_eq!(
            pointer_action(&mut pressed, &hits, x, y, pointer_kind(&leave)),
            PointerAction::None
        );
        assert_eq!(pressed, None);
        assert_eq!(
            pointer_action(&mut pressed, &hits, x, y, pointer_kind(&left_release)),
            PointerAction::None
        );

        // Non-left buttons and scroll axes never select or launch.
        assert_eq!(
            pointer_action(&mut pressed, &hits, x, y0, pointer_kind(&right_press)),
            PointerAction::None
        );
        assert_eq!(
            pointer_action(&mut pressed, &hits, x, y0, pointer_kind(&right_release)),
            PointerAction::None
        );
        assert_eq!(
            pointer_action(&mut pressed, &hits, x, y3, pointer_kind(&axis)),
            PointerAction::None
        );
        assert_eq!(pressed, None);
    }

    #[test]
    fn alt_digits_select_visible_result_slots() {
        let alt = Modifiers {
            alt: true,
            ..Modifiers::default()
        };
        let mut query = String::from("keep");
        let mut selected = true;
        for (keysym, expected) in [
            (Keysym::_1, KeyAction::LaunchResult(0)),
            (Keysym::_2, KeyAction::LaunchResult(1)),
            (Keysym::_9, KeyAction::LaunchResult(8)),
            (Keysym::_0, KeyAction::LaunchLast),
            (Keysym::KP_1, KeyAction::LaunchResult(0)),
            (Keysym::KP_9, KeyAction::LaunchResult(8)),
            (Keysym::KP_0, KeyAction::LaunchLast),
        ] {
            assert_eq!(
                query_key_action(
                    &mut query,
                    &mut selected,
                    alt,
                    keysym,
                    Some("ignored"),
                    false
                ),
                expected,
                "{keysym:?}"
            );
            assert_eq!(
                query_key_action(
                    &mut query,
                    &mut selected,
                    alt,
                    keysym,
                    Some("ignored"),
                    true
                ),
                KeyAction::Ignore,
                "repeat {keysym:?}"
            );
        }
        assert_eq!(query, "keep");
        assert!(selected);
        let ctrl_alt = Modifiers {
            ctrl: true,
            alt: true,
            ..Modifiers::default()
        };
        assert_eq!(
            query_key_action(&mut query, &mut selected, ctrl_alt, Keysym::_1, None, false),
            KeyAction::Ignore
        );
        let plain = Modifiers::default();
        assert_eq!(
            query_key_action(
                &mut query,
                &mut selected,
                plain,
                Keysym::_1,
                Some("1"),
                false
            ),
            KeyAction::Edited
        );
        assert_eq!(query, "1");
    }

    #[test]
    fn paste_mime_selection_and_control_editing_are_bounded() {
        let mimes = |list: &[&str]| list.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert_eq!(
            pick_paste_mime(&mimes(&["image/png", "TEXT/PLAIN;CHARSET=UTF-8"])),
            Some("TEXT/PLAIN;CHARSET=UTF-8".into())
        );
        assert_eq!(
            pick_paste_mime(&mimes(&["text/plain;charset=utf-8"])),
            Some("text/plain;charset=utf-8".into())
        );
        assert_eq!(
            pick_paste_mime(&mimes(&["text/plain;charset=iso-8859-1"])),
            Some("text/plain;charset=iso-8859-1".into())
        );
        assert_eq!(pick_paste_mime(&mimes(&["image/png", "text/html"])), None);
        assert_eq!(pick_paste_mime(&[]), None);

        let mut query = String::from("old");
        let mut selected = true;
        assert!(insert_query_text(
            &mut query,
            &mut selected,
            "line one\nline\ttwo\rcontrol\u{7}",
            true
        ));
        assert_eq!(query, "line one line two control");
        assert!(!selected);
        query = "x".repeat(lilt::search::MAX_QUERY - 2);
        assert!(insert_query_text(&mut query, &mut selected, "abcdef", true));
        assert_eq!(query.chars().count(), lilt::search::MAX_QUERY);
        assert!(query.ends_with("ab"));
        assert!(!insert_query_text(&mut query, &mut selected, "z", true));
        query.clear();
        selected = false;
        assert!(!insert_query_text(
            &mut query,
            &mut selected,
            "\u{7}\n",
            false
        ));
        assert!(query.is_empty());

        let ctrl = Modifiers {
            ctrl: true,
            ..Modifiers::default()
        };
        let event = |keysym, text: Option<&str>| KeyEvent {
            time: 0,
            raw_code: 0,
            keysym,
            utf8: text.map(str::to_owned),
        };
        let mut query = String::from("alpha beta gamma");
        let mut selected = false;
        assert_eq!(
            query_key_action(
                &mut query,
                &mut selected,
                ctrl,
                Keysym::BackSpace,
                None,
                false
            ),
            KeyAction::Edited
        );
        assert_eq!(query, "alpha beta ");
        assert_eq!(
            query_key_action(&mut query, &mut selected, ctrl, Keysym::w, None, false),
            KeyAction::Edited
        );
        assert_eq!(query, "alpha ");
        assert_eq!(
            query_key_action(&mut query, &mut selected, ctrl, Keysym::Delete, None, false),
            KeyAction::CaretReset
        );
        assert_eq!(query, "alpha ");
        assert_eq!(
            query_key_action(
                &mut query,
                &mut selected,
                Modifiers::default(),
                Keysym::BackSpace,
                None,
                false
            ),
            KeyAction::Edited
        );
        assert_eq!(query, "alpha");
        let v_repeat = query_key_action(&mut query, &mut selected, ctrl, Keysym::v, None, true);
        assert_eq!(v_repeat, KeyAction::Ignore);
        let v = query_key_action(&mut query, &mut selected, ctrl, Keysym::v, None, false);
        assert_eq!(v, KeyAction::Paste);
        let query_event = event(Keysym::a, Some("a"));
        assert_eq!(
            query_key_action(&mut query, &mut selected, ctrl, Keysym::a, None, false),
            KeyAction::SelectionChanged
        );
        assert!(selected);
        assert_eq!(
            query_key_action(
                &mut query,
                &mut selected,
                ctrl,
                Keysym::BackSpace,
                None,
                false
            ),
            KeyAction::Edited
        );
        assert!(query.is_empty() && !selected);
        query = "text".into();
        assert_eq!(
            query_key_action(&mut query, &mut selected, ctrl, Keysym::a, None, false),
            KeyAction::SelectionChanged
        );
        assert_eq!(
            query_key_action(
                &mut query,
                &mut selected,
                Modifiers::default(),
                query_event.keysym,
                query_event.utf8.as_deref(),
                false
            ),
            KeyAction::Edited
        );
        assert_eq!(query, "a");
        assert_eq!(
            query_key_action(&mut query, &mut selected, ctrl, Keysym::u, None, false),
            KeyAction::Edited
        );
        assert!(query.is_empty());
        query = "keep".into();
        assert_eq!(
            query_key_action(&mut query, &mut selected, ctrl, Keysym::a, None, false),
            KeyAction::SelectionChanged
        );
        assert_eq!(
            query_key_action(
                &mut query,
                &mut selected,
                Modifiers::default(),
                Keysym::Delete,
                None,
                false
            ),
            KeyAction::Edited
        );
        assert!(query.is_empty() && !selected);
    }

    #[test]
    fn external_blur_env_overrides_config() {
        assert!(!resolve_external_blur(None, false));
        assert!(resolve_external_blur(None, true));
        assert!(resolve_external_blur(Some("1"), false));
        assert!(!resolve_external_blur(Some("0"), true));
        assert!(resolve_external_blur(Some("other"), true));
    }
}
