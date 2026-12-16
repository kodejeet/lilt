//! Exercise actual GIO resolution with private XDG roots in a fresh process.
//! Even the fixtures' Exec lines are never run.
use gio::glib;
use std::{
    cell::Cell, fs, os::unix::fs::DirBuilderExt, path::Path, process::Command, rc::Rc,
    time::Duration,
};

fn desktop(dir: &Path, id: &str, name: &str, extra: &str) {
    let apps = dir.join("applications");
    fs::create_dir_all(&apps).unwrap();
    let contents = format!(
        "[Desktop Entry]\nType=Application\nName={name}\nExec=/bin/true\nIcon=utilities-terminal\n{extra}\n"
    );
    fs::write(apps.join(format!("{id}.desktop")), contents).unwrap();
}

fn wait_for_change(events: &glib::MainLoop) {
    let timed_out = Rc::new(Cell::new(false));
    let flag = timed_out.clone();
    let stop = events.clone();
    let deadline = glib::timeout_add_local_once(Duration::from_secs(5), move || {
        flag.set(true);
        stop.quit();
    });
    events.run();
    assert!(
        !timed_out.get(),
        "GIO did not report a desktop entry change"
    );
    deadline.remove();
}

#[test]
fn xdg_precedence_visibility_and_exports() {
    if let Some(root) = std::env::var_os("LILT_TEST_CHILD") {
        let root = std::path::PathBuf::from(root);
        assert_eq!(root.file_name().unwrap(), "lilt-fixture");
        let user = root.join("user");
        assert_eq!(
            std::env::var_os("XDG_DATA_HOME").as_deref(),
            Some(user.as_os_str())
        );
        let monitor = gio::AppInfoMonitor::get();
        let mut apps = lilt::catalog::discover();
        apps.sort_by(|a, b| a.id.cmp(&b.id));
        let names: Vec<_> = apps.iter().map(|app| app.name.as_ref()).collect();
        assert_eq!(names, ["Local", "Exported", "System"]);
        assert!(apps.iter().all(|app| app.icon.is_some()));

        // Exercise both event delivery and re-arming, without polling.
        let events = glib::MainLoop::new(None, false);
        let wake = events.clone();
        monitor.connect_changed(move |_| wake.quit());
        desktop(&user, "temporary", "Temporary", "");
        wait_for_change(&events);
        assert!(
            lilt::catalog::discover()
                .iter()
                .any(|app| &*app.id == "temporary.desktop")
        );
        fs::remove_file(user.join("applications/temporary.desktop")).unwrap();
        wait_for_change(&events);
        assert!(
            !lilt::catalog::discover()
                .iter()
                .any(|app| &*app.id == "temporary.desktop")
        );
        return;
    }

    let root = std::env::temp_dir().join(format!("lilt-test-{}", std::process::id()));
    fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
    let fixture = root.join("lilt-fixture");
    let user = fixture.join("user");
    let system = root.join("system");
    let export = root.join("flatpak/exports/share");
    desktop(&system, "a", "Overridden", "");
    desktop(&user, "a", "Local", "OnlyShowIn=GNOME;");
    desktop(&export, "org.test.Exported", "Exported", "");
    desktop(&system, "system", "System", "");
    desktop(&system, "removed", "Shadowed", "");
    desktop(&user, "removed", "Hidden", "Hidden=true");
    desktop(&system, "internal", "Internal", "NoDisplay=true");
    desktop(&system, "other", "Other", "OnlyShowIn=KDE;");
    desktop(&system, "excluded", "Excluded", "NotShowIn=GNOME;");
    desktop(
        &system,
        "missing",
        "Missing",
        "TryExec=/nonexistent/lilt-test",
    );
    desktop(&user, "local.lilt.Launcher", "Lilt", "");

    let status = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "xdg_precedence_visibility_and_exports",
            "--nocapture",
        ])
        .env("LILT_TEST_CHILD", &fixture)
        .env("XDG_DATA_HOME", &user)
        .env(
            "XDG_DATA_DIRS",
            std::env::join_paths([&export, &system]).unwrap(),
        )
        .env("XDG_CONFIG_HOME", root.join("config"))
        .env("XDG_CONFIG_DIRS", root.join("etc"))
        .env("XDG_CURRENT_DESKTOP", "ubuntu:GNOME")
        .env("LC_ALL", "C")
        .status();
    fs::remove_dir_all(root).unwrap();
    assert!(status.unwrap().success());
}
