//! Exercise XDG desktop-entry discovery with private XDG roots in a fresh
//! process. Fixture Exec lines are never run.
use std::{fs, os::unix::fs::DirBuilderExt, path::Path, process::Command};

fn desktop(dir: &Path, id: &str, name: &str, extra: &str) {
    let apps = dir.join("applications");
    fs::create_dir_all(&apps).unwrap();
    let contents = format!(
        "[Desktop Entry]\nType=Application\nName={name}\nExec=/bin/true\nIcon=utilities-terminal\n{extra}\n"
    );
    fs::write(apps.join(format!("{id}.desktop")), contents).unwrap();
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
        let mut apps = lilt::catalog::discover();
        apps.sort_by(|a, b| a.id.cmp(&b.id));
        let names: Vec<_> = apps.iter().map(|app| app.name.as_ref()).collect();
        assert_eq!(names, ["Local", "Exported", "System"]);
        assert!(apps.iter().all(|app| app.icon.is_some()));

        // A resident Catalog stats entries on each activation and re-reads
        // them only when the set or metadata changed, so additions and
        // removals appear without a monitor daemon or reparsing every file.
        let mut catalog = lilt::catalog::Catalog::new();
        let initial: Vec<_> = catalog
            .refresh()
            .expect("first refresh loads the catalog")
            .into_iter()
            .map(|app| app.id)
            .collect();
        assert_eq!(initial.len(), 3);
        assert!(catalog.refresh().is_none());

        desktop(&user, "a", "Local Renamed", "OnlyShowIn=GNOME;");
        let edited = catalog.refresh().expect("edit invalidates stamps");
        assert!(
            edited
                .iter()
                .any(|app| app.name.as_ref() == "Local Renamed")
        );
        assert!(catalog.refresh().is_none());

        // File synchronization tools can replace content without changing
        // length or mtime. The next activation must still see the new title.
        let path = user.join("applications/a.desktop");
        let old = fs::metadata(&path).unwrap().modified().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(15));
        desktop(&user, "a", "Local Revised", "OnlyShowIn=GNOME;");
        fs::File::open(&path).unwrap().set_modified(old).unwrap();
        let edited = catalog
            .refresh()
            .expect("same-size edit invalidates stamps");
        assert!(edited.iter().any(|a| a.name.as_ref() == "Local Revised"));
        assert!(catalog.refresh().is_none());

        desktop(&user, "temporary", "Temporary", "");
        let added = catalog.refresh().expect("addition invalidates stamps");
        assert!(added.iter().any(|app| &*app.id == "temporary.desktop"));
        assert!(catalog.refresh().is_none());

        fs::remove_file(user.join("applications/temporary.desktop")).unwrap();
        let removed = catalog.refresh().expect("removal invalidates stamps");
        assert!(!removed.iter().any(|app| &*app.id == "temporary.desktop"));
        assert!(catalog.refresh().is_none());
        validate_launch_fields(&user);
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

fn validate_launch_fields(user: &Path) {
    let fixture = user.join("applications/local.lilt.Entry.desktop");

    for (field, valid) in [
        ("", false),
        ("Exec=   ", false),
        ("DBusActivatable=true", true),
        ("Exec=/bin/true", true),
        ("DBusActivatable=false", false),
    ] {
        fs::write(
            &fixture,
            format!("[Desktop Entry]\nType=Application\nName=Entry\n{field}\n"),
        )
        .unwrap();
        let found = lilt::catalog::discover()
            .iter()
            .any(|a| &*a.name == "Entry");
        assert_eq!(found, valid, "launch field {field:?}");
    }
    fs::remove_file(fixture).unwrap();
}
