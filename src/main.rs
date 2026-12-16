mod config;
mod ui;

use adw::{gdk, glib, prelude::*};
use lilt::catalog::APP_ID;

fn main() -> glib::ExitCode {
    let resident = match std::env::args_os().skip(1).collect::<Vec<_>>().as_slice() {
        [] => false,
        [flag] if flag == "--resident" => true,
        [flag] if flag == "--help" || flag == "-h" => {
            println!(
                "Usage: lilt [--resident]\n  --resident  Start hidden and keep the application index in memory"
            );
            return glib::ExitCode::SUCCESS;
        }
        _ => {
            eprintln!("Usage: lilt [--resident]");
            return glib::ExitCode::FAILURE;
        }
    };

    // This must precede any display initialization, including Adwaita's.
    gdk::set_allowed_backends("wayland");
    glib::set_application_name("Lilt");
    let id = APP_ID;
    #[cfg(feature = "probe")]
    let probe_id = format!(
        "{id}.Probe.p{}",
        std::env::var("LILT_PROBE_GROUP")
            .ok()
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(0)
    );
    #[cfg(feature = "probe")]
    let id = probe_id.as_str();

    let flags = if resident {
        gio::ApplicationFlags::IS_SERVICE
    } else {
        gio::ApplicationFlags::empty()
    };
    let app = adw::Application::builder()
        .application_id(id)
        .flags(flags)
        .build();
    app.connect_startup(move |app| {
        // Only the primary process builds widgets or scans the desktop.
        // An attached application window keeps GApplication alive even hidden.
        let launcher = ui::Launcher::new(app, resident, config::row_count());
        let window = launcher.window.clone();
        app.connect_activate(move |_| launcher.present());
        app.connect_shutdown(move |_| window.destroy());
    });
    // Do not pass our own option to GTK's command line parser.
    app.run_with_args(&["lilt"])
}
