//! Pick one Wayland role per connection. A role owns its wl_surface and is
//! dropped on dismissal, even when the launcher process stays resident.
use super::{Connection, GlobalList, QueueHandle, State, WIDTH, wl_surface::WlSurface};
use smithay_client_toolkit::shell::{
    WaylandSurface,
    wlr_layer::{
        KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
        LayerSurfaceConfigure,
    },
    xdg::{
        XdgShell, XdgSurface,
        window::{Window, WindowConfigure, WindowDecorations, WindowHandler},
    },
};

pub(super) enum Shell {
    Layer(LayerShell),
    Xdg(XdgShell),
}

pub(super) enum Panel {
    Layer { surface: LayerSurface, height: u32 },
    Xdg(Window),
}

impl Shell {
    pub(super) fn bind(globals: &GlobalList, qh: &QueueHandle<State>) -> Result<Self, String> {
        let preference = std::env::var_os("LILT_WAYLAND_SHELL").unwrap_or_default();
        let layer = || LayerShell::bind(globals, qh).map(Self::Layer);
        let xdg = || XdgShell::bind(globals, qh).map(Self::Xdg);
        match preference.to_str() {
            Some("" | "auto") => layer()
                .or_else(|_| xdg())
                .map_err(|err| format!("neither layer-shell nor xdg-shell is available: {err}")),
            Some("xdg") => xdg().map_err(|err| format!("xdg-shell unavailable: {err}")),
            Some("layer") => layer().map_err(|err| format!("layer-shell unavailable: {err}")),
            _ => Err("LILT_WAYLAND_SHELL must be auto, layer or xdg".into()),
        }
    }

    pub(super) fn create(
        &self,
        surface: WlSurface,
        qh: &QueueHandle<State>,
        app_id: &str,
        height: u32,
    ) -> Panel {
        match self {
            Self::Layer(shell) => {
                // No anchors centers the panel. Let the compositor choose the
                // output and keep the workspace available to tiled windows.
                let surface =
                    shell.create_layer_surface(qh, surface, Layer::Overlay, Some("lilt"), None);
                surface.set_size(WIDTH, height);
                surface.set_exclusive_zone(0);
                surface.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
                Panel::Layer { surface, height }
            }
            Self::Xdg(shell) => {
                let window = shell.create_window(surface, WindowDecorations::None, qh);
                window.set_title("Lilt");
                window.set_app_id(app_id.to_owned());
                window.set_min_size(Some((WIDTH, 0)));
                window.set_max_size(Some((WIDTH, 0)));
                Panel::Xdg(window)
            }
        }
    }
}

impl WaylandSurface for Panel {
    fn wl_surface(&self) -> &WlSurface {
        match self {
            Self::Layer { surface, .. } => surface.wl_surface(),
            Self::Xdg(window) => window.wl_surface(),
        }
    }
}

impl Panel {
    pub(super) fn shadow_margins(&self) -> super::draw::ShadowMargins {
        match self {
            Self::Layer { .. } => super::draw::ShadowMargins::ZERO,
            Self::Xdg(_) => super::draw::ShadowMargins::AMBIENT,
        }
    }

    pub(super) fn resize(&mut self, new_height: u32, shadow: super::draw::ShadowMargins) {
        match self {
            Self::Layer { surface, height } => {
                // Avoid a new configure on every caret blink or icon update.
                if *height != new_height {
                    surface.set_size(
                        WIDTH + shadow.left + shadow.right,
                        new_height + shadow.top + shadow.bottom,
                    );
                    *height = new_height;
                }
            }
            Self::Xdg(window) => {
                window.set_window_geometry(shadow.left, shadow.top, WIDTH, new_height)
            }
        }
    }
}

impl State {
    fn panel_closed(&mut self, surface: &WlSurface) {
        if self
            .presented
            .as_ref()
            .is_some_and(|p| p.window.wl_surface() == surface)
        {
            self.dismiss();
        }
    }

    fn panel_configured(&mut self, surface: &WlSurface) {
        let Some(panel) = self
            .presented
            .as_mut()
            .filter(|p| p.window.wl_surface() == surface)
        else {
            return;
        };
        panel.configured = true;
        #[cfg(feature = "probe")]
        super::tick(if panel.mapped {
            "configure_skip"
        } else {
            "configure_draw"
        });
        if panel.mapped {
            let _ = self.conn.flush();
        } else if let Err(error) = self.draw_surface() {
            self.fail(error);
        }
    }
}

impl LayerShellHandler for State {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        self.panel_closed(layer.wl_surface());
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        layer: &LayerSurface,
        _configure: LayerSurfaceConfigure,
        _serial: u32,
    ) {
        #[cfg(feature = "probe")]
        if std::env::var_os("LILT_TIMING").is_some() {
            eprintln!(
                "timing layer configure serial={_serial} size={:?}",
                _configure.new_size
            );
        }
        self.panel_configured(layer.wl_surface());
    }
}

impl WindowHandler for State {
    fn request_close(&mut self, _: &Connection, _: &QueueHandle<Self>, window: &Window) {
        self.panel_closed(window.wl_surface());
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
        if std::env::var_os("LILT_TIMING").is_some() {
            eprintln!(
                "timing configure serial={_serial} size={:?} bounds={:?} state={:?} deco={:?}",
                _configure.new_size,
                _configure.suggested_bounds,
                _configure.state,
                _configure.decoration_mode
            );
        }
        self.panel_configured(window.wl_surface());
    }
}
