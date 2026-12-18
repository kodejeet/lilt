use super::*;
use std::path::Path;

// Run through scripts/test-wayland.sh in a real session. The script supplies
// a private desktop entry so this test cannot accidentally launch a user app.
#[test]
#[ignore = "requires a Wayland display and the private desktop fixture"]
fn wayland_launch() {
    gdk::set_allowed_backends("wayland");
    let fixture = "local.lilt.SmokeTest.desktop";
    let target = gio_unix::DesktopAppInfo::new(fixture).expect("missing fixture");
    let expected = glib::user_data_dir().join("applications").join(fixture);
    assert_eq!(target.filename().as_ref(), Some(&expected));
    assert_eq!(
        target.commandline().as_deref(),
        Some(Path::new("/usr/bin/true"))
    );

    let app = gtk::Application::builder()
        .application_id("local.lilt.WindowTest")
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    let context = glib::MainContext::default();
    let _owner = context.acquire().unwrap();
    app.register(None::<&gio::Cancellable>).unwrap();
    let ui = Launcher::new(&app, true, 7);
    ui.present();
    while ui.refreshing.get() {
        context.iteration(true);
    }
    let focus = GtkWindowExt::focus(&ui.window).expect("window must have a focus widget");
    assert!(focus == ui.view.entry || focus.is_ancestor(&ui.view.entry));

    let selected = || ui.view.list.selected_row().unwrap().index();
    for _ in 0..500 {
        ui.view.entry.set_text("LiltFixture");
        assert_eq!(selected(), 0);
        ui.navigate(-1);
        assert_eq!(selected(), 1);
        ui.navigate(1);
        assert_eq!(selected(), 0);
        ui.view.entry.set_text("xyz-no-such-app-0987654321");
        assert!(!ui.view.list.is_visible());
        assert!(ui.hits.get().iter().all(Option::is_none));
    }
    ui.view.entry.emit_activate();
    assert!(ui.window.is_visible());

    ui.view.entry.set_text("LiltFixtureOne");
    let first = ui.hits.get()[0].unwrap();
    assert_eq!(&*ui.index.borrow().as_ref().unwrap().app(first).id, fixture);
    ui.view.entry.emit_activate();
    assert!(!ui.window.is_visible());
    while ui.launching.get() {
        context.iteration(true);
    }
    assert!(!ui.failed.get());
    ui.present();
    assert!(ui.view.entry.text().is_empty());
    ui.window.close();
    assert!(!ui.window.is_visible());
    ui.window.destroy();
}
