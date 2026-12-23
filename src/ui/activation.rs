//! A compositor may decline activation. Keep the panel and the selected
//! application usable without a token, including on older Wayland sessions.
use super::{Connection, Dispatch2, NoEvents, Proxy, QueueHandle, State};
use smithay_client_toolkit::reexports::protocols::xdg::activation::v1::client::xdg_activation_v1::XdgActivationV1;
#[cfg(not(feature = "probe"))]
use {
    super::{Duration, TimeoutAction, Timer, catalog, wl_seat},
    smithay_client_toolkit::reexports::protocols::xdg::activation::v1::client::xdg_activation_token_v1::{self, XdgActivationTokenV1},
};

impl Dispatch2<XdgActivationV1, State> for NoEvents {
    fn event(
        &self,
        _: &mut State,
        _: &XdgActivationV1,
        _: <XdgActivationV1 as Proxy>::Event,
        _: &Connection,
        _: &QueueHandle<State>,
    ) {
        unreachable!()
    }
}

#[cfg(not(feature = "probe"))]
pub(super) struct Pending {
    request: XdgActivationTokenV1,
    app: catalog::App,
}

#[cfg(not(feature = "probe"))]
impl Pending {
    pub(super) fn cancel(self) {
        self.request.destroy();
    }
}

#[cfg(not(feature = "probe"))]
impl State {
    pub(super) fn request_launch(
        &mut self,
        app: catalog::App,
        input: Option<(wl_seat::WlSeat, u32)>,
    ) {
        use smithay_client_toolkit::shell::WaylandSurface;
        // The same pending_launch guard covers both token acquisition and
        // the worker. Repeated Enter/click cannot queue another launch.
        if let (Some(activation), Some(panel), Some((seat, serial))) =
            (&self.activation, &self.presented, input)
            && let Ok(timer) = self.loop_handle.insert_source(
                Timer::from_duration(Duration::from_millis(150)),
                |_, _, state| {
                    state.pending_launch = None; // calloop drops this timer below
                    state.complete_token(None);
                    TimeoutAction::Drop
                },
            )
        {
            let request = activation.get_activation_token(&self.qh, TokenData);
            request.set_serial(serial, &seat);
            request.set_surface(panel.window.wl_surface());
            if let Some(id) = app.id.strip_suffix(".desktop") {
                request.set_app_id(id.to_owned());
            }
            request.commit();
            self.pending_launch = Some(timer);
            self.pending_token = Some(Pending { request, app });
            return;
        }
        self.dispatch_launch(app, None);
    }

    fn complete_token(&mut self, token: Option<String>) {
        if let Some(Pending { request, app }) = self.pending_token.take() {
            request.destroy();
            self.cancel_launch_listener();
            self.dispatch_launch(app, token);
        }
    }

    fn dispatch_launch(&mut self, app: catalog::App, token: Option<String>) {
        if let Err(reason) = self.start_launch(app, token) {
            self.finish_launch(Err(reason));
        }
    }
}

#[cfg(not(feature = "probe"))]
struct TokenData;

#[cfg(not(feature = "probe"))]
impl Dispatch2<XdgActivationTokenV1, State> for TokenData {
    fn event(
        &self,
        state: &mut State,
        proxy: &XdgActivationTokenV1,
        event: xdg_activation_token_v1::Event,
        _: &Connection,
        _: &QueueHandle<State>,
    ) {
        // A response may already be in the event queue after dismissal.
        if let xdg_activation_token_v1::Event::Done { token } = event
            && state
                .pending_token
                .as_ref()
                .is_some_and(|p| p.request == *proxy)
        {
            state.complete_token(Some(token));
        }
    }
}
