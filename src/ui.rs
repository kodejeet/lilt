//! A small software-rendered Wayland panel. Each presentation creates a fresh
//! xdg toplevel so the compositor gives it normal new-window focus, including
//! after a warm resident reactivation. Hiding destroys the surface, viewport
//! and shared-memory pool; while hidden the resident retains only the sorted
//! application index and font/icon caches.
use lilt::catalog;
use lilt::search::{Hits, Index, MAX_RESULTS};
use smithay_client_toolkit::registry_handlers;
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    delegate_registry,
    dispatch2::Dispatch2,
    output::{OutputHandler, OutputState},
    reexports::{
        calloop::{
            self, EventLoop, LoopHandle,
            channel::{Channel, Event, Sender},
        },
        calloop_wayland_source::WaylandSource,
        client::{
            Connection, Proxy, QueueHandle,
            globals::{GlobalList, registry_queue_init},
            protocol::{wl_keyboard, wl_output, wl_seat, wl_shm, wl_surface},
        },
        protocols::wp::{
            fractional_scale::v1::client::{
                wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
                wp_fractional_scale_v1::{self, WpFractionalScaleV1},
            },
            viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
        },
    },
    registry::{ProvidesRegistryState, RegistryState},
    seat::{
        Capability, SeatHandler, SeatState,
        keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers, RawModifiers, RepeatInfo},
    },
    shell::{
        WaylandSurface,
        xdg::{
            XdgShell, XdgSurface,
            window::{Window, WindowConfigure, WindowDecorations, WindowHandler},
        },
    },
    shm::{
        Shm, ShmHandler,
        slot::{Buffer, SlotPool},
    },
};
#[cfg(feature = "probe")]
use std::time::Instant;
#[cfg(feature = "probe")]
use std::time::{SystemTime, UNIX_EPOCH};
#[cfg(feature = "probe")]
use std::{env, io, io::Write};
use tiny_skia::{Pixmap, PixmapMut};

mod draw;
mod icons;
mod service;

use draw::{HEADER, LIST_PAD, MESSAGE_HEIGHT, ROW, Renderer, WIDTH};

#[cfg(feature = "probe")]
fn now_micros() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_micros() as i64)
}

fn application_id() -> String {
    #[cfg(feature = "probe")]
    {
        format!(
            "{}.Probe.p{}",
            lilt::catalog::APP_ID,
            env::var("LILT_PROBE_GROUP")
                .ok()
                .and_then(|value| value.parse::<u32>().ok())
                .unwrap_or(0)
        )
    }
    #[cfg(not(feature = "probe"))]
    {
        lilt::catalog::APP_ID.to_owned()
    }
}

fn layout_height(hits: &Hits) -> u32 {
    let count = hits.iter().flatten().count() as u32;
    if count > 0 {
        HEADER + 1 + LIST_PAD * 2 + count * ROW
    } else {
        HEADER + 1 + MESSAGE_HEIGHT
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

#[cfg(feature = "probe")]
fn tick(stage: &str) {
    if env::var_os("LILT_TIMING").is_some() {
        eprintln!("timing {stage} {}", now_micros());
    }
}

struct Presented {
    window: Window,
    fractional_scale: Option<WpFractionalScaleV1>,
    viewport: Option<WpViewport>,
    configured: bool,
    wanted: bool,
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
    xdg_shell: XdgShell,
    shm: Shm,
    fractional_manager: Option<WpFractionalScaleManagerV1>,
    viewporter: Option<WpViewporter>,
    conn: Connection,
    qh: QueueHandle<State>,
    loop_handle: LoopHandle<'static, State>,
    keyboards: Vec<(wl_seat::WlSeat, wl_keyboard::WlKeyboard)>,
    modifiers: Modifiers,
    resident: bool,
    rows: usize,
    app_id: String,
    catalog: catalog::Catalog,
    index: Index,
    renderer: Option<Renderer>,
    icons: icons::Cache,
    query: String,
    hits: Hits,
    selected: usize,
    failed: bool,
    presented: Option<Presented>,
    exit: bool,
    fatal: Option<String>,
    #[cfg(not(feature = "probe"))]
    pending_launch: Option<calloop::RegistrationToken>,
    #[cfg(feature = "probe")]
    probe_frame_pending: bool,
}

impl State {
    fn refresh_hits(&mut self) {
        self.selected = 0;
        self.hits = if self.failed {
            [None; MAX_RESULTS]
        } else {
            self.index.top(&self.query, self.rows)
        };
    }

    fn reset_for_presentation(&mut self) {
        #[cfg(not(feature = "probe"))]
        self.cancel_launch_listener();
        self.query.clear();
        self.failed = false;
        self.refresh_hits();
    }

    fn empty_message(&self) -> &'static str {
        if self.failed {
            "Could not launch that application. Try again."
        } else if self.index.is_empty() && self.query.trim().is_empty() {
            "No visible applications found"
        } else {
            "No matching applications"
        }
    }

    fn fail(&mut self, error: String) {
        if self.fatal.is_none() {
            self.fatal = Some(error);
        }
        self.exit = true;
    }

    /// Refresh the application list at most once per presentation, and only
    /// pay for parsing desktop files when their stamps actually changed.
    fn reload_catalog(&mut self) {
        #[cfg(feature = "probe")]
        tick("catalog");
        if let Some(apps) = self.catalog.refresh() {
            self.index = Index::new(apps);
        }
        #[cfg(feature = "probe")]
        tick("catalog_indexed");
    }

    fn present(&mut self) -> Result<(), String> {
        #[cfg(feature = "probe")]
        tick("present");
        self.reload_catalog();
        self.reset_for_presentation();
        #[cfg(feature = "probe")]
        {
            self.probe_frame_pending = true;
        }
        let configured = if let Some(presented) = self.presented.as_mut() {
            presented.wanted = true;
            presented.configured
        } else {
            self.show_surface()?;
            false
        };
        if configured {
            self.draw_surface()?;
        }
        self.conn
            .flush()
            .map_err(|error| format!("could not flush Wayland requests: {error}"))
    }

    fn show_surface(&mut self) -> Result<(), String> {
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
        let window =
            self.xdg_shell
                .create_window(surface.clone(), WindowDecorations::None, &self.qh);
        window.set_title("Lilt");
        window.set_app_id(self.app_id.clone());
        // Keep the logical width fixed while allowing the height to follow
        // the number of results. A zero dimension means "unset" in xdg-shell.
        window.set_min_size(Some((WIDTH, 0)));
        window.set_max_size(Some((WIDTH, 0)));
        window.commit();
        self.presented = Some(Presented {
            window,
            fractional_scale,
            viewport,
            configured: false,
            wanted: true,
            mapped: false,
            scale_120: 120,
            pool: None,
            buffer: None,
        });
        #[cfg(feature = "probe")]
        tick("surface_created");
        Ok(())
    }

    fn hide_surface(&mut self) {
        #[cfg(not(feature = "probe"))]
        self.cancel_launch_listener();
        self.modifiers = Modifiers::default();
        let Some(presented) = self.presented.take() else {
            return;
        };
        let Presented {
            window,
            fractional_scale,
            viewport,
            buffer,
            pool,
            ..
        } = presented;
        if let Some(viewport) = viewport {
            viewport.destroy();
        }
        if let Some(scale) = fractional_scale {
            scale.destroy();
        }
        // Dropping the window destroys its toplevel, xdg surface and
        // wl_surface. The next presentation creates a fresh toplevel, so the
        // compositor treats it as a new window and focuses it normally.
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

    fn edited(&mut self) {
        self.failed = false;
        self.refresh_hits();
        if let Err(error) = self.draw_surface() {
            self.fail(error);
        }
    }

    fn navigate(&mut self, step: isize) {
        let count = self.hits.iter().flatten().count();
        if count == 0 {
            return;
        }
        self.selected = (self.selected as isize + step).rem_euclid(count as isize) as usize;
        if let Err(error) = self.draw_surface() {
            self.fail(error);
        }
    }

    #[cfg(not(feature = "probe"))]
    fn selected_app(&self) -> Option<&catalog::App> {
        let index = self.hits.get(self.selected).copied().flatten()?;
        Some(self.index.app(index))
    }

    fn launch_selected(&mut self) {
        #[cfg(feature = "probe")]
        {
            self.dismiss();
        }
        #[cfg(not(feature = "probe"))]
        {
            if self.pending_launch.is_some() {
                return;
            }
            let Some(app) = self.selected_app().cloned() else {
                return;
            };
            if let Err(reason) = self.start_launch(app) {
                self.finish_launch(Err(reason));
            }
        }
    }

    // Wait for the helper off the Wayland loop. Removing the listener when
    // dismissed prevents a late completion from hiding a newer presentation.
    #[cfg(not(feature = "probe"))]
    fn start_launch(&mut self, app: catalog::App) -> Result<(), String> {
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
        std::thread::Builder::new()
            .name("lilt-launch".into())
            .spawn(move || {
                let _ = tx.send(catalog::launch(&app));
            })
            .map_err(|e| format!("Cannot start launch worker: {e}"))?;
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
            if let Err(error) = self.draw_surface() {
                self.fail(error);
            }
        } else {
            self.dismiss();
        }
    }

    fn handle_key(&mut self, event: KeyEvent, repeat: bool) {
        if self.presented.is_none() {
            return;
        }
        let keysym = event.keysym;
        if keysym == Keysym::Escape {
            if !repeat {
                self.dismiss();
            }
            return;
        }
        if keysym == Keysym::Up || keysym == Keysym::KP_Up {
            self.navigate(-1);
            return;
        }
        if keysym == Keysym::Down || keysym == Keysym::KP_Down {
            self.navigate(1);
            return;
        }
        if keysym == Keysym::Return || keysym == Keysym::KP_Enter {
            if !repeat {
                self.launch_selected();
            }
            return;
        }
        if keysym == Keysym::BackSpace {
            if self.query.pop().is_some() {
                self.edited();
            }
            return;
        }
        let modifiers_active = self.modifiers.ctrl || self.modifiers.alt || self.modifiers.logo;
        let Some(text) = event.utf8 else {
            return;
        };
        if modifiers_active {
            return;
        }
        let mut changed = false;
        for character in text.chars() {
            if character.is_control() {
                continue;
            }
            if self.query.chars().count() >= lilt::search::MAX_QUERY {
                break;
            }
            self.query.push(character);
            changed = true;
        }
        if changed {
            self.edited();
        }
    }

    fn draw_surface(&mut self) -> Result<(), String> {
        let height = layout_height(&self.hits);
        let message = self.empty_message();
        if !self
            .presented
            .as_ref()
            .is_some_and(|presented| presented.configured)
        {
            return Ok(());
        }
        let Self {
            shm,
            qh: _qh,
            conn,
            renderer,
            icons,
            index,
            query,
            hits,
            selected,
            failed: _,
            presented,
            #[cfg(feature = "probe")]
            probe_frame_pending,
            ..
        } = self;
        let Some(presented) = presented.as_mut() else {
            return Ok(());
        };
        let scale = presented.scale_120 as f32 / 120.0;
        let pixel_width = ((WIDTH as f32) * scale).round().max(1.0) as u32;
        let pixel_height = ((height as f32) * scale).round().max(1.0) as u32;
        let width = pixel_width as i32;
        let pixel_height_i = pixel_height as i32;
        let stride = pixel_width
            .checked_mul(4)
            .and_then(|value| i32::try_from(value).ok())
            .ok_or_else(|| "window is too wide".to_owned())?;
        let pool_len = (pixel_width as usize)
            .checked_mul(pixel_height as usize)
            .and_then(|value| value.checked_mul(4))
            .ok_or_else(|| "window is too large".to_owned())?;

        // A fresh pool avoids retaining a large buffer after the panel shrinks.
        presented.buffer = None;
        presented.pool = None;
        let (format, direct) = shm_format(shm);
        let mut pool = SlotPool::new(pool_len, shm)
            .map_err(|error| format!("could not allocate shared memory: {error}"))?;
        let (buffer, canvas) = pool
            .create_buffer(width, pixel_height_i, stride, format)
            .map_err(|error| format!("could not create buffer: {error}"))?;

        #[cfg(feature = "probe")]
        {
            tick("pool_ready");
        }
        #[cfg(feature = "probe")]
        let init_start = Instant::now();
        if renderer.is_none() {
            *renderer = Some(Renderer::new()?);
        }
        #[cfg(feature = "probe")]
        if env::var_os("LILT_TIMING").is_some() {
            eprintln!(
                "timing renderer_init_us={}",
                init_start.elapsed().as_micros()
            );
        }
        let renderer = renderer.as_mut().expect("renderer initialized");
        let frame = draw::Frame {
            width: WIDTH,
            height,
            scale,
            query,
            hits,
            index: &*index,
            selected: *selected,
            message,
        };

        #[cfg(feature = "probe")]
        let draw_start = Instant::now();
        if direct {
            let mut pixmap = PixmapMut::from_bytes(canvas, pixel_width, pixel_height)
                .ok_or_else(|| "invalid tiny-skia buffer".to_owned())?;
            renderer.render(&mut pixmap, &frame, icons);
        } else {
            let mut pixmap = Pixmap::new(pixel_width, pixel_height)
                .ok_or_else(|| "could not allocate render surface".to_owned())?;
            {
                let mut view = pixmap.as_mut();
                renderer.render(&mut view, &frame, icons);
            }
            for (source, target) in pixmap
                .data()
                .chunks_exact(4)
                .zip(canvas.chunks_exact_mut(4))
            {
                target[0] = source[2];
                target[1] = source[1];
                target[2] = source[0];
                target[3] = source[3];
            }
        }

        #[cfg(feature = "probe")]
        if env::var_os("LILT_TIMING").is_some() {
            eprintln!("timing render_us={}", draw_start.elapsed().as_micros());
        }

        let surface = presented.window.wl_surface().clone();
        presented.window.set_window_geometry(0, 0, WIDTH, height);
        if let Some(viewport) = presented.viewport.as_ref() {
            viewport.set_destination(WIDTH as i32, height as i32);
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
                _qh,
                smithay_client_toolkit::compositor::FrameCallbackData(surface.clone()),
            );
        }
        presented.window.commit();
        presented.buffer = Some(buffer);
        presented.pool = Some(pool);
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
        if changed && let Err(error) = self.draw_surface() {
            self.fail(error);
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
            #[cfg(feature = "probe")]
            tick("frame");
            let stamp = now_micros();
            lilt::sample_visible();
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

impl WindowHandler for State {
    fn request_close(&mut self, _: &Connection, _: &QueueHandle<Self>, window: &Window) {
        let matches = self
            .presented
            .as_ref()
            .is_some_and(|presented| &presented.window == window);
        if matches {
            self.dismiss();
        }
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        window: &Window,
        _configure: WindowConfigure,
        _serial: u32,
    ) {
        #[cfg(feature = "probe")]
        if env::var_os("LILT_TIMING").is_some() {
            eprintln!(
                "timing configure serial={_serial} size={:?} bounds={:?} state={:?} deco={:?}",
                _configure.new_size,
                _configure.suggested_bounds,
                _configure.state,
                _configure.decoration_mode
            );
        }
        let matches = self
            .presented
            .as_ref()
            .is_some_and(|presented| &presented.window == window);
        if !matches {
            return;
        }
        let draw = if let Some(presented) = self.presented.as_mut() {
            presented.configured = true;
            presented.wanted && !presented.mapped
        } else {
            false
        };
        #[cfg(feature = "probe")]
        tick(if draw {
            "configure_draw"
        } else {
            "configure_skip"
        });
        if draw {
            if let Err(error) = self.draw_surface() {
                self.fail(error);
            }
        } else {
            let _ = self.conn.flush();
        }
    }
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
        if capability != Capability::Keyboard
            || self.keyboards.iter().any(|(known, _)| known == &seat)
        {
            return;
        }
        let loop_handle = self.loop_handle.clone();
        match self.seat_state.get_keyboard_with_repeat(
            qh,
            &seat,
            None,
            loop_handle,
            Box::new(|state, _, event| state.handle_key(event, true)),
        ) {
            Ok(keyboard) => self.keyboards.push((seat, keyboard)),
            Err(error) => eprintln!("Lilt: could not create keyboard: {error}"),
        }
    }

    fn remove_capability(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Keyboard
            && let Some(position) = self.keyboards.iter().position(|(known, _)| known == &seat)
        {
            let (_, keyboard) = self.keyboards.remove(position);
            keyboard.release();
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
        if matches {
            #[cfg(not(feature = "probe"))]
            self.dismiss();
        }
    }

    fn press_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        self.handle_key(event, false);
    }

    fn repeat_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        self.handle_key(event, true);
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
        modifiers: Modifiers,
        _: RawModifiers,
        _: u32,
    ) {
        self.modifiers = modifiers;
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

impl ShmHandler for State {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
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

pub fn run(resident: bool, rows: usize) -> Result<(), String> {
    // Discovery is deferred to the first presentation: the resident must not
    // pay for reading 180 desktop files before anyone presses the shortcut.
    let index = Index::new(Vec::new());
    let catalog = catalog::Catalog::new();
    let conn = Connection::connect_to_env()
        .map_err(|error| format!("could not connect to Wayland: {error}"))?;
    let (globals, mut event_queue) = registry_queue_init::<State>(&conn)
        .map_err(|error| format!("could not read Wayland globals: {error}"))?;
    let qh = event_queue.handle();
    let mut event_loop = EventLoop::<State>::try_new()
        .map_err(|error| format!("could not create event loop: {error}"))?;
    let loop_handle = event_loop.handle();
    let compositor = CompositorState::bind(&globals, &qh)
        .map_err(|error| format!("Wayland compositor unavailable: {error}"))?;
    let xdg_shell =
        XdgShell::bind(&globals, &qh).map_err(|error| format!("xdg-shell unavailable: {error}"))?;
    let shm =
        Shm::bind(&globals, &qh).map_err(|error| format!("shared memory unavailable: {error}"))?;
    let (fractional_manager, viewporter) = bind_optional(&globals, &qh);
    let output_state = OutputState::new(&globals, &qh);
    let seat_state = SeatState::new(&globals, &qh);
    let (icon_sender, icon_channel): (Sender<icons::IconEvent>, Channel<icons::IconEvent>) =
        calloop::channel::channel();
    loop_handle
        .insert_source(icon_channel, |event, _, state: &mut State| {
            if let Event::Msg(event) = event {
                let redraw = state.icons.complete(event);
                let visible = state.presented.as_ref().is_some_and(|presented| {
                    presented.wanted && presented.mapped && presented.configured
                });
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
        xdg_shell,
        shm,
        fractional_manager,
        viewporter,
        conn: conn.clone(),
        qh: qh.clone(),
        loop_handle: loop_handle.clone(),
        keyboards: Vec::new(),
        modifiers: Modifiers::default(),
        resident,
        rows,
        app_id: app_id.clone(),
        catalog,
        index,
        renderer: None,
        icons: icons::Cache::new(icon_sender),
        query: String::new(),
        hits: [None; MAX_RESULTS],
        selected: 0,
        failed: false,
        presented: None,
        exit: false,
        fatal: None,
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
                Event::Msg(service::Command::Present) => {
                    if let Err(error) = state.present() {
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

    #[cfg(feature = "probe")]
    if resident {
        println!("ready");
        let _ = io::stdout().flush();
    }

    if !resident {
        state.present()?;
    }

    while !state.exit {
        event_loop
            .dispatch(None, &mut state)
            .map_err(|error| format!("event loop failed: {error}"))?;
    }
    if let Some(error) = state.fatal {
        return Err(error);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use lilt::catalog::App;

    #[test]
    fn panel_height_follows_visible_rows_and_messages() {
        let mut hits = [None; MAX_RESULTS];
        assert_eq!(layout_height(&hits), HEADER + 1 + MESSAGE_HEIGHT);
        hits[0] = Some(0);
        assert_eq!(layout_height(&hits), HEADER + 1 + LIST_PAD * 2 + ROW);
        for slot in &mut hits[1..] {
            *slot = Some(0);
        }
        assert_eq!(
            layout_height(&hits),
            HEADER + 1 + LIST_PAD * 2 + MAX_RESULTS as u32 * ROW
        );
    }

    #[test]
    fn empty_index_and_queries_are_reported() {
        let apps = vec![App {
            id: "terminal.desktop".into(),
            name: "Terminal".into(),
            icon: None,
        }];
        let index = Index::new(apps);
        assert_eq!(index.top("", 7).iter().flatten().count(), 1);
        assert_eq!(index.top("missing", 7).iter().flatten().count(), 0);
        assert!(Index::new(Vec::new()).is_empty());
        assert!(!index.is_empty());
    }
}
