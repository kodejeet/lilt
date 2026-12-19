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
use tiny_skia::PixmapMut;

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

fn delete_last_word(query: &mut String) {
    let end = query.trim_end().len();
    let boundary = query[..end]
        .char_indices()
        .rev()
        .find(|&(_, character)| character.is_whitespace())
        .map_or(0, |(index, character)| index + character.len_utf8());
    query.truncate(boundary);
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

/// Own the name only while a window is opening or visible. Linux releases
/// abstract socket names on close (including crashes). No messages are sent.
/// The dispatcher can fall back to a one-shot even without a session bus.
fn claim_panel(app_id: &str) -> Result<Option<std::os::unix::net::UnixDatagram>, String> {
    use std::{
        env,
        hash::{DefaultHasher, Hash, Hasher},
        io::ErrorKind,
        os::{
            linux::net::SocketAddrExt,
            unix::net::{SocketAddr, UnixDatagram},
        },
        path::PathBuf,
    };

    let display = env::var_os("WAYLAND_DISPLAY").unwrap_or_else(|| "wayland-0".into());
    let path = PathBuf::from(env::var_os("XDG_RUNTIME_DIR").unwrap_or_default()).join(display);
    // A display can be an absolute path longer than a Unix socket name.
    let mut scope = DefaultHasher::new();
    path.hash(&mut scope);
    let name = format!("{app_id}.panel.{:016x}", scope.finish());
    let address = SocketAddr::from_abstract_name(name.as_bytes()).map_err(|e| e.to_string())?;
    match UnixDatagram::bind_addr(&address) {
        Ok(owner) => Ok(Some(owner)),
        Err(e) if e.kind() == ErrorKind::AddrInUse => Ok(None),
        Err(e) => Err(format!("could not reserve launcher window: {e}")),
    }
}

struct Presented {
    window: Window,
    fractional_scale: Option<WpFractionalScaleV1>,
    viewport: Option<WpViewport>,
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
    query_selected: bool,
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
        self.query_selected = false;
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
        // The shortcut is an open request, including while awaiting configure.
        if self.presented.is_some() {
            return Ok(());
        }
        if let Some(owner) = claim_panel(&self.app_id)? {
            self.show_surface(owner)?;
        }
        Ok(())
    }

    fn show_surface(&mut self, owner: std::os::unix::net::UnixDatagram) -> Result<(), String> {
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
        self.reset_for_presentation();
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
        let ctrl = self.modifiers.ctrl && !self.modifiers.alt && !self.modifiers.logo;
        if ctrl {
            if keysym == Keysym::j || keysym == Keysym::J {
                self.navigate(1);
                return;
            }
            if keysym == Keysym::k || keysym == Keysym::K {
                self.navigate(-1);
                return;
            }
            if keysym == Keysym::a || keysym == Keysym::A {
                if !self.query.is_empty() && !self.query_selected {
                    self.query_selected = true;
                    if let Err(error) = self.draw_surface() {
                        self.fail(error);
                    }
                }
                return;
            }
            if keysym == Keysym::u || keysym == Keysym::U {
                self.query_selected = false;
                if !self.query.is_empty() {
                    self.query.clear();
                    self.edited();
                }
                return;
            }
            if keysym == Keysym::w || keysym == Keysym::W {
                let length = self.query.len();
                if self.query_selected {
                    self.query.clear();
                } else {
                    delete_last_word(&mut self.query);
                }
                self.query_selected = false;
                if self.query.len() != length {
                    self.edited();
                }
                return;
            }
        }
        if keysym == Keysym::BackSpace || keysym == Keysym::Delete {
            if self.query_selected {
                let had_query = !self.query.is_empty();
                self.query_selected = false;
                if had_query {
                    self.query.clear();
                    self.edited();
                }
            } else if keysym == Keysym::BackSpace && self.query.pop().is_some() {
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
        let mut replace_selection = self.query_selected;
        for character in text.chars() {
            if character.is_control() {
                continue;
            }
            if replace_selection {
                self.query.clear();
                self.query_selected = false;
                replace_selection = false;
                changed = true;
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
            query_selected,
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
            query_selected: *query_selected,
            hits,
            index: &*index,
            selected: *selected,
            message,
        };

        #[cfg(feature = "probe")]
        let draw_start = Instant::now();
        let mut pixmap = PixmapMut::from_bytes(canvas, pixel_width, pixel_height)
            .ok_or_else(|| "invalid tiny-skia buffer".to_owned())?;
        renderer.render(&mut pixmap, &frame, icons);
        if !direct {
            // ARGB-only compositors need BGRA bytes on this little-endian target.
            for pixel in canvas.chunks_exact_mut(4) {
                pixel.swap(0, 2);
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
            !presented.mapped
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

fn setup(resident: bool, rows: usize) -> Result<(State, EventLoop<'static, State>), String> {
    // Discovery is deferred to the first presentation: the resident must not
    // pay for reading 180 desktop files before anyone presses the shortcut.
    let index = Index::new(Vec::new());
    let catalog = catalog::Catalog::new();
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
        query_selected: false,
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

    Ok((state, event_loop))
}

pub fn run(resident: bool, rows: usize) -> Result<(), String> {
    // Arbitrate before connecting to Wayland, even when several launches race.
    let owner = if resident {
        None
    } else {
        let Some(owner) = claim_panel(&application_id())? else {
            return Ok(());
        };
        Some(owner)
    };
    let (mut state, mut event_loop) = setup(resident, rows)?;
    #[cfg(feature = "probe")]
    if resident {
        println!("ready");
        let _ = io::stdout().flush();
    }

    if let Some(owner) = owner {
        state.show_surface(owner)?;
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
    #[cfg(not(feature = "probe"))]
    #[ignore = "needs a private XDG fixture and a Wayland session"]
    fn wayland_keyboard() {
        use std::{env, path::Path, time::Duration};
        let root = std::path::PathBuf::from(env::var_os("LILT_KEY_FIXTURE").unwrap());
        assert_eq!(
            env::var_os("XDG_DATA_HOME").as_deref(),
            Some(root.as_os_str())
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
        let (mut ui, mut events) = setup(false, 7).unwrap();
        // Skip registration of the real session-bus service.
        ui.app_id = "local.lilt.KeyTest".into();
        ui.resident = true;
        ui.present().unwrap();
        let original = ui.presented.as_ref().unwrap().window.wl_surface().clone();
        assert!(claim_panel(&ui.app_id).unwrap().is_none());
        // Repeat before the compositor sends the initial configure.
        ui.present().unwrap();
        assert_eq!(
            ui.presented.as_ref().unwrap().window.wl_surface(),
            &original
        );
        let mut wait = |ui: &mut State, ready: fn(&State) -> bool| {
            for _ in 0..200 {
                if ready(ui) {
                    return;
                }
                events.dispatch(Duration::from_millis(20), ui).unwrap();
                assert!(ui.fatal.is_none(), "{:?}", ui.fatal);
            }
            panic!("no response from Wayland or the launch helper");
        };
        wait(&mut ui, |s| s.presented.as_ref().is_some_and(|p| p.mapped));
        let key = |ui: &mut State, keysym, text: Option<&str>, repeat| {
            ui.handle_key(
                KeyEvent {
                    time: 0,
                    raw_code: 0,
                    keysym,
                    utf8: text.map(str::to_owned),
                },
                repeat,
            );
        };
        assert!(
            !ui.keyboards.is_empty(),
            "no keyboard on the first mapped frame"
        );
        assert_eq!(ui.hits.iter().flatten().count(), 2);
        key(&mut ui, Keysym::Up, None, false);
        assert_eq!(ui.selected, 1);
        // A repeated shortcut must not reset selection or clear a query.
        ui.modifiers.alt = true;
        for _ in 0..20 {
            ui.present().unwrap();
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
        ui.present().unwrap();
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
        key(&mut ui, Keysym::Return, None, false);
        assert!(ui.pending_launch.is_none());
        ui.modifiers.alt = true;
        key(&mut ui, Keysym::Escape, None, false);
        assert!(ui.presented.is_none() && !ui.modifiers.alt);
        // A dismissal releases ownership immediately, without a debounce delay.
        ui.present().unwrap();
        assert!(ui.presented.is_some());
        assert!(ui.query.is_empty() && !ui.query_selected);
        key(&mut ui, Keysym::Return, None, true);
        assert!(ui.pending_launch.is_none());
        key(&mut ui, Keysym::Return, None, false);
        wait(&mut ui, |s| s.pending_launch.is_none());
        assert!(ui.failed && ui.presented.is_some());
        key(&mut ui, Keysym::e, Some("editor"), false);
        assert!(!ui.failed);
        assert_eq!(ui.selected_app().unwrap().name.as_ref(), "Editor");
        std::fs::remove_file(root.join("gio")).unwrap();
        std::os::unix::fs::symlink("/bin/true", root.join("gio")).unwrap();
        key(&mut ui, Keysym::KP_Enter, None, false);
        wait(&mut ui, |s| s.pending_launch.is_none());
        assert!(!ui.failed && ui.presented.is_none() && !ui.exit);
    }

    #[test]
    fn duplicate_panel_is_rejected_but_probes_are_independent() {
        let id = format!("local.lilt.Test.p{}", std::process::id());
        let owner = claim_panel(&id).unwrap().unwrap();
        assert!(claim_panel(&id).unwrap().is_none());
        assert!(claim_panel(&format!("{id}.Probe")).unwrap().is_some());
        drop(owner);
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
