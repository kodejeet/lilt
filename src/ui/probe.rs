//! Only included in the instrumented executable. Use a tick followed by
//! after-paint, so the frame already contains a completed search snapshot.
use super::Launcher;
use gtk::{glib, prelude::*};
use std::{
    cell::{Cell, RefCell},
    io::{self, Write},
    rc::Rc,
};

#[derive(Default)]
pub(super) struct Probe {
    ready: Cell<bool>,
    armed: Cell<bool>,
}

impl Launcher {
    pub(super) fn observe_frame(self: &Rc<Self>) {
        if self.index.borrow().is_none() {
            return;
        }
        if !self.window.is_visible() {
            if self.resident && !self.probe.ready.replace(true) {
                println!("ready");
                let _ = io::stdout().flush();
            }
            return;
        }
        if self.probe.armed.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        self.window.add_tick_callback(move |_, clock| {
            let Some(ui) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if ui.index.borrow().is_none() {
                return glib::ControlFlow::Continue;
            }
            let handle = Rc::new(RefCell::new(None));
            let slot = handle.clone();
            let weak = weak.clone();
            let id = clock.connect_after_paint(move |clock| {
                let stamp = glib::monotonic_time();
                lilt::sample_visible();
                if let Some(id) = slot.take() {
                    clock.disconnect(id);
                }
                let Some(ui) = weak.upgrade() else { return };
                glib::idle_add_local_once(move || {
                    ui.probe.armed.set(false);
                    ui.dismiss();
                    println!("frame {stamp}");
                    let _ = io::stdout().flush();
                });
            });
            handle.replace(Some(id));
            glib::ControlFlow::Break
        });
    }
}
