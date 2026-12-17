#[cfg(feature = "probe")]
mod probe;
#[cfg(all(test, not(feature = "probe")))]
mod tests;
mod view;

use gtk::{gdk, gio, glib, prelude::*};
use lilt::{
    catalog,
    search::{Hits, Index, MAX_RESULTS},
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

pub struct Launcher {
    pub window: gtk::ApplicationWindow,
    view: view::View,
    resident: bool,
    monitor: gio::AppInfoMonitor,
    index: RefCell<Option<Index>>,
    refreshing: Cell<bool>,
    dirty: Cell<bool>,
    hits: Cell<Hits>,
    launching: Cell<bool>,
    failed: Cell<bool>,
    #[cfg(feature = "probe")]
    probe: probe::Probe,
}

impl Launcher {
    pub fn new(app: &gtk::Application, resident: bool, rows: usize) -> Rc<Self> {
        // Discover apps while GTK creates the widgets. GIO dispatches the
        // monitor notifications on this same main context once we yield.
        let monitor = gio::AppInfoMonitor::get();
        let initial = Self::scan();
        let window = gtk::ApplicationWindow::new(app);
        window.set_title(Some("Lilt"));
        window.set_default_size(500, -1);
        window.set_resizable(false);
        let view = view::View::new(&window, rows);
        let ui = Rc::new(Self {
            window,
            view,
            resident,
            monitor,
            index: RefCell::new(None),
            refreshing: Cell::new(true),
            dirty: Cell::new(false),
            hits: Cell::new([None; MAX_RESULTS]),
            launching: Cell::new(false),
            failed: Cell::new(false),
            #[cfg(feature = "probe")]
            probe: probe::Probe::default(),
        });
        ui.connect();
        ui.await_scan(initial);
        ui
    }

    fn connect(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.monitor.connect_changed(move |_| {
            if let Some(ui) = weak.upgrade() {
                ui.refresh();
            }
        });
        let weak = Rc::downgrade(self);
        self.view.entry.connect_changed(move |_| {
            if let Some(ui) = weak.upgrade()
                && ui.window.is_visible()
            {
                ui.failed.set(false);
                ui.render();
            }
        });
        let weak = Rc::downgrade(self);
        self.view.entry.connect_activate(move |_| {
            if let Some(ui) = weak.upgrade()
                && let Some(row) = ui.view.list.selected_row()
            {
                ui.launch(row.index() as usize);
            }
        });
        let weak = Rc::downgrade(self);
        self.view.list.connect_row_activated(move |_, row| {
            if let Some(ui) = weak.upgrade() {
                ui.launch(row.index() as usize);
            }
        });

        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, _| {
            let Some(ui) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            match key {
                gdk::Key::Escape => ui.dismiss(),
                gdk::Key::Up | gdk::Key::KP_Up => ui.navigate(-1),
                gdk::Key::Down | gdk::Key::KP_Down => ui.navigate(1),
                // Let the entry and input method own text editing and Enter.
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
        self.window.add_controller(keys);
        let weak = Rc::downgrade(self);
        self.window.connect_close_request(move |_| {
            if let Some(ui) = weak.upgrade() {
                ui.dismiss();
            }
            glib::Propagation::Stop
        });
        #[cfg(not(feature = "probe"))]
        {
            let weak = Rc::downgrade(self);
            self.window.connect_is_active_notify(move |window| {
                if !window.is_active()
                    && window.is_visible()
                    && let Some(ui) = weak.upgrade()
                {
                    ui.dismiss();
                }
            });
        }
    }

    pub fn present(self: &Rc<Self>) {
        if self.index.borrow().is_none() && !self.refreshing.get() {
            self.refresh();
        }
        self.failed.set(false);
        self.view.entry.set_text("");
        self.render();
        self.window.present();
        self.view.entry.grab_focus();
        #[cfg(feature = "probe")]
        self.observe_frame();
    }

    fn dismiss(&self) {
        self.window.set_visible(false);
        if !self.resident
            && !self.launching.get()
            && let Some(app) = self.window.application()
        {
            app.quit();
        }
    }

    fn refresh(self: &Rc<Self>) {
        if self.refreshing.replace(true) {
            self.dirty.set(true);
            return;
        }
        // Invalidate even if the replacement has equal numeric row indices.
        self.index.replace(None);
        self.render();
        self.await_scan(Self::scan());
    }

    fn scan() -> gio::JoinHandle<Index> {
        gio::spawn_blocking(|| Index::new(catalog::discover()))
    }

    fn await_scan(self: &Rc<Self>, task: gio::JoinHandle<Index>) {
        let weak = Rc::downgrade(self);
        glib::MainContext::default().spawn_local(async move {
            let result = task.await;
            let Some(ui) = weak.upgrade() else { return };
            ui.refreshing.set(false);
            if ui.dirty.replace(false) {
                // An event raced the scan. Discard it and take one new snapshot.
                ui.refresh();
                return;
            }
            match result {
                Ok(index) => {
                    ui.index.replace(Some(index));
                    if ui.window.is_visible() {
                        ui.render();
                    }
                    #[cfg(feature = "probe")]
                    ui.observe_frame();
                }
                Err(_) => {
                    eprintln!("Lilt: application discovery failed");
                    ui.view.status("Could not read installed applications.");
                }
            }
        });
    }

    fn render(&self) {
        let index = self.index.borrow();
        let input = self.view.entry.text();
        let next = index.as_ref().map_or([None; MAX_RESULTS], |apps| {
            apps.top(input.as_str(), self.view.rows.len())
        });
        let previous = self.hits.replace(next);
        for (i, row) in self.view.rows.iter().enumerate() {
            if next[i] != previous[i] {
                row.set(next[i].and_then(|n| index.as_ref().map(|apps| apps.app(n))));
            }
        }
        let found = next[0].is_some();
        self.view.list.set_visible(found);
        if found {
            self.view.select(0);
        }
        if self.failed.get() {
            self.view
                .status("Could not launch that application. Try again.");
        } else if found {
            self.view.status("");
        } else if self.refreshing.get() {
            self.view.status("Finding applications…");
        } else if index.is_none() {
            self.view.status("Could not read installed applications.");
        } else if input.trim().is_empty() {
            self.view.status("No visible applications found");
        } else {
            self.view.status("No matching applications");
        }
    }

    fn navigate(&self, step: i32) {
        let count = self.hits.get().iter().flatten().count() as i32;
        if count > 0 {
            let current = self.view.list.selected_row().map_or(0, |row| row.index());
            self.view
                .select((current + step).rem_euclid(count) as usize);
        }
    }

    #[cfg(not(feature = "probe"))]
    fn launch(self: &Rc<Self>, row: usize) {
        let Some(&Some(i)) = self.hits.get().get(row) else {
            return;
        };
        let index = self.index.borrow();
        let Some(apps) = index.as_ref() else { return };
        if self.launching.replace(true) {
            return;
        }
        // Obtain startup notification data while the window is still focused.
        let context = self.view.entry.display().app_launch_context();
        let weak = Rc::downgrade(self);
        catalog::launch(apps.app(i), &context, move |result| {
            // A missing desktop file can complete synchronously. Defer the UI
            // change until the borrow above and the current GTK signal end.
            glib::idle_add_local_once(move || {
                let Some(ui) = weak.upgrade() else { return };
                ui.launching.set(false);
                if let Err(reason) = result {
                    eprintln!("Lilt: {reason}");
                    ui.failed.set(true);
                    ui.refresh();
                    ui.window.present();
                    ui.view.entry.grab_focus();
                    ui.render();
                } else if !ui.window.is_visible() {
                    ui.dismiss();
                }
            });
        });
        self.window.set_visible(false);
    }

    #[cfg(feature = "probe")]
    fn launch(&self, _: usize) {
        // Instrumented builds must never open applications during measurement.
        self.dismiss();
    }
}
