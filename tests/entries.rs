//! Desktop-entry compatibility matrix using private XDG roots and a child
//! process so locale, desktop and PATH lookups see the fixture environment.
use std::{
    env, fs,
    os::unix::fs::{DirBuilderExt, PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::Command,
};

fn root(label: &str) -> PathBuf {
    let path = env::temp_dir().join(format!("lilt-entries-{label}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::DirBuilder::new().mode(0o700).create(&path).unwrap();
    path
}

fn entry(dir: &Path, id: &str, text: &str) {
    let apps = dir.join("applications");
    fs::create_dir_all(&apps).unwrap();
    fs::write(apps.join(format!("{id}.desktop")), text).unwrap();
}

fn run_case(test: &str, fixture: &Path, envs: &[(&str, &str)]) -> bool {
    let mut command = Command::new(env::current_exe().unwrap());
    command
        .args(["--exact", test, "--nocapture"])
        .env("LILT_ENTRY_FIXTURE", fixture)
        .env("LC_ALL", "C")
        .env("XDG_CONFIG_HOME", fixture.join("config"))
        .env("XDG_CONFIG_DIRS", fixture.join("etc"))
        .env("XDG_CURRENT_DESKTOP", "ubuntu:GNOME");
    for (key, value) in envs {
        command.env(key, value);
    }
    let status = command.status().unwrap();
    fs::remove_dir_all(fixture).unwrap();
    status.success()
}

#[test]
fn real_entry_matrix_covers_launch_metadata_links_and_locales() {
    if let Some(fixture) = env::var_os("LILT_ENTRY_FIXTURE") {
        let fixture = PathBuf::from(fixture);
        let apps = lilt::catalog::discover();
        let by_id = |id: &str| apps.iter().find(|app| &*app.id == id);
        let ids: Vec<&str> = apps.iter().map(|app| &*app.id).collect();

        assert!(
            by_id("terminal.desktop").is_some(),
            "Terminal=true entry missing"
        );
        assert_eq!(
            by_id("terminal.desktop").unwrap().name.as_ref(),
            "Terminal App"
        );
        assert!(
            by_id("dbus.desktop").is_some(),
            "DBusActivatable entry missing"
        );
        assert!(
            by_id("dbus-off.desktop").is_none(),
            "DBusActivatable=false without Exec must be hidden"
        );
        let actions = by_id("actions.desktop").expect("entry with Actions missing");
        assert_eq!(actions.name.as_ref(), "Action App");
        assert_eq!(actions.icon.as_deref(), Some("utilities-terminal"));

        assert!(
            by_id("org.example.Flatpak.desktop").is_some(),
            "Flatpak export missing"
        );
        assert!(
            by_id("snapname_app.desktop").is_some(),
            "Snap export missing"
        );
        assert!(by_id("linked.desktop").is_some(), "symlinked entry missing");
        assert!(
            by_id("chain.desktop").is_some(),
            "chained symlink entry missing"
        );
        assert!(!ids.contains(&"broken.desktop"));
        assert!(!ids.contains(&"dir.desktop"));
        assert!(!ids.contains(&"tombstone.desktop"));

        // Localized names prefer fr_FR, then fr, then the unlocalized Name.
        assert_eq!(
            by_id("locale-exact.desktop").unwrap().name.as_ref(),
            "France"
        );
        assert_eq!(
            by_id("locale-lang.desktop").unwrap().name.as_ref(),
            "Français"
        );
        assert_eq!(
            by_id("locale-default.desktop").unwrap().name.as_ref(),
            "Default"
        );
        assert_eq!(by_id("locale-blank.desktop").unwrap().name.as_ref(), "Base");
        assert_eq!(by_id("case-locale.desktop").unwrap().name.as_ref(), "Case");

        // Malformed, oversized, hidden and filtered files are skipped without aborting.
        for hidden in [
            "invalid-utf8.desktop",
            "invalid-section.desktop",
            "invalid-type.desktop",
            "invalid-name.desktop",
            "invalid-exec.desktop",
            "oversized.desktop",
            "backup.desktop~",
            "only-show.desktop",
            "not-show.desktop",
            "try-missing.desktop",
            "no-display.desktop",
            "hidden.desktop",
            "snap-desktop-without-suffix",
        ] {
            assert!(!ids.contains(&hidden), "{hidden} should not be visible");
        }
        assert!(by_id("try-present.desktop").is_some());
        assert!(by_id("weird.id+symbol.desktop").is_some());

        let unreadable = by_id("unreadable.desktop");
        let unreadable_path = fixture.join("user/applications/unreadable.desktop");
        if fs::File::open(&unreadable_path).is_err() {
            assert!(unreadable.is_none(), "unreadable entry must be skipped");
        }
        // Nothing discovered may be blank or an invalid ID.
        assert!(
            apps.iter()
                .all(|app| !app.name.trim().is_empty() && !app.id.is_empty())
        );
        return;
    }

    let fixture = root("matrix");
    let user = fixture.join("user");
    let system = fixture.join("system");
    let flatpak = fixture.join("flatpak/exports/share");
    let snap = fixture.join("snapd/desktop");
    let bin = fixture.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let helper = bin.join("present-helper");
    fs::write(&helper, "#!/bin/sh\n").unwrap();
    fs::set_permissions(&helper, fs::Permissions::from_mode(0o755)).unwrap();

    entry(
        &user,
        "terminal",
        "[Desktop Entry]\nType=Application\nName=Terminal App\nExec=/bin/true\nTerminal=true\nIcon=utilities-terminal\n",
    );
    entry(
        &user,
        "dbus",
        "[Desktop Entry]\nType=Application\nName=DBus App\nDBusActivatable=true\nIcon=utilities-terminal\n",
    );
    entry(
        &user,
        "dbus-off",
        "[Desktop Entry]\nType=Application\nName=DBus Off\nDBusActivatable=false\n",
    );
    entry(
        &user,
        "actions",
        "[Desktop Entry]\nType=Application\nName=Action App\nExec=/bin/true\nActions=edit;new;\nIcon=utilities-terminal\n\n[Desktop Action edit]\nName=Edit\nExec=/bin/true --edit\n\n[Desktop Action new]\nName=New\nExec=/bin/true\n",
    );
    entry(
        &user,
        "locale-exact",
        "[Desktop Entry]\nType=Application\nName=Default\nName[fr]=Français\nName[fr_FR]=France\nName[de]=Deutsch\nExec=/bin/true\n",
    );
    entry(
        &user,
        "locale-lang",
        "[Desktop Entry]\nType=Application\nName=Default\nName[fr]=Français\nExec=/bin/true\n",
    );
    entry(
        &user,
        "locale-default",
        "[Desktop Entry]\nType=Application\nName=Default\nName[de]=Deutsch\nExec=/bin/true\n",
    );
    entry(
        &user,
        "locale-blank",
        "[Desktop Entry]\nType=Application\nName=Base\nName[fr]=   \nExec=/bin/true\n",
    );
    entry(
        &user,
        "case-locale",
        "[Desktop Entry]\nType=Application\nName=Base\nName[FR]=Case\nExec=/bin/true\n",
    );
    entry(
        &user,
        "tombstone",
        "[Desktop Entry]\nType=Application\nName=Hidden\nExec=/bin/true\nHidden=true\n",
    );
    entry(
        &system,
        "tombstone",
        "[Desktop Entry]\nType=Application\nName=Shadowed\nExec=/bin/true\n",
    );
    entry(
        &user,
        "no-display",
        "[Desktop Entry]\nType=Application\nName=NoDisplay\nExec=/bin/true\nNoDisplay=true\n",
    );
    entry(
        &user,
        "only-show",
        "[Desktop Entry]\nType=Application\nName=KDE only\nExec=/bin/true\nOnlyShowIn=KDE;\n",
    );
    entry(
        &user,
        "not-show",
        "[Desktop Entry]\nType=Application\nName=Not GNOME\nExec=/bin/true\nNotShowIn=GNOME;\n",
    );
    entry(
        &user,
        "try-missing",
        "[Desktop Entry]\nType=Application\nName=Missing helper\nExec=/bin/true\nTryExec=absent-lilt-helper\n",
    );
    entry(
        &user,
        "try-present",
        "[Desktop Entry]\nType=Application\nName=Present helper\nExec=/bin/true\nTryExec=present-helper\n",
    );
    entry(
        &user,
        "weird.id+symbol",
        "[Desktop Entry]\nType=Application\nName=Weird\nExec=/bin/true\n",
    );
    entry(
        &user,
        "invalid-section",
        "Name=No section\nExec=/bin/true\n",
    );
    entry(
        &user,
        "invalid-type",
        "[Desktop Entry]\nType=Link\nName=Link\nURL=https://example.invalid\n",
    );
    entry(
        &user,
        "invalid-name",
        "[Desktop Entry]\nType=Application\nName=\nExec=/bin/true\n",
    );
    entry(
        &user,
        "invalid-exec",
        "[Desktop Entry]\nType=Application\nName=No exec\nExec=\n",
    );
    entry(
        &user,
        "invalid-utf8",
        "[Desktop Entry]\nType=Application\nName=Bad\nExec=/bin/true\n",
    );
    fs::write(
        user.join("applications/invalid-utf8.desktop"),
        [0xff, 0xfe, 0x00, b'\n'],
    )
    .unwrap();
    let mut oversized = b"[Desktop Entry]\nType=Application\nName=Huge\nExec=/bin/true\n".to_vec();
    oversized.resize(512 * 1024 + 1, b'\n');
    fs::write(user.join("applications/oversized.desktop"), oversized).unwrap();
    entry(
        &user,
        "unreadable",
        "[Desktop Entry]\nType=Application\nName=Unreadable\nExec=/bin/true\n",
    );
    fs::set_permissions(
        user.join("applications/unreadable.desktop"),
        fs::Permissions::from_mode(0o000),
    )
    .unwrap();
    fs::write(user.join("applications/backup.desktop~"), "ignored").unwrap();
    entry(
        &flatpak,
        "org.example.Flatpak",
        "[Desktop Entry]\nType=Application\nName=Flatpak App\nExec=/bin/true\n",
    );
    entry(
        &snap,
        "snapname_app",
        "[Desktop Entry]\nType=Application\nName=Snap App\nExec=/bin/true\n",
    );

    // Symlinked entries, including a chain and a broken link.
    fs::create_dir_all(fixture.join("real")).unwrap();
    fs::write(
        fixture.join("real/target.desktop"),
        "[Desktop Entry]\nType=Application\nName=Linked App\nExec=/bin/true\n",
    )
    .unwrap();
    symlink(
        fixture.join("real/target.desktop"),
        user.join("applications/linked.desktop"),
    )
    .unwrap();
    symlink(
        user.join("applications/linked.desktop"),
        user.join("applications/chain.desktop"),
    )
    .unwrap();
    symlink(
        fixture.join("real/missing.desktop"),
        user.join("applications/broken.desktop"),
    )
    .unwrap();
    fs::create_dir_all(user.join("applications/dir.desktop")).unwrap();

    let data_dirs = env::join_paths([&flatpak, &snap, &system]).unwrap();
    let data_dirs = data_dirs.to_str().unwrap().to_owned();
    let user = user.to_str().unwrap().to_owned();
    let bin = bin.to_str().unwrap().to_owned();
    assert!(run_case(
        "real_entry_matrix_covers_launch_metadata_links_and_locales",
        &fixture,
        &[
            ("XDG_DATA_HOME", &user),
            ("XDG_DATA_DIRS", &data_dirs),
            ("PATH", &bin),
            ("LC_ALL", "fr_FR.UTF-8"),
        ],
    ));
}

#[test]
fn flatpak_catalog_refresh_sees_edits_additions_and_removals() {
    if let Some(fixture) = env::var_os("LILT_ENTRY_FIXTURE") {
        let fixture = PathBuf::from(fixture);
        let export = fixture.join("flatpak/exports/share");
        let mut catalog = lilt::catalog::Catalog::new();
        let initial = catalog.refresh().expect("initial Flatpak snapshot");
        assert_eq!(initial.len(), 1);
        assert_eq!(initial[0].name.as_ref(), "Flatpak One");
        assert!(catalog.refresh().is_none());

        // Edit the Flatpak export while restoring mtime, as sync tools do.
        let path = export.join("applications/org.example.One.desktop");
        let original = fs::metadata(&path).unwrap().modified().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(15));
        entry(
            &export,
            "org.example.One",
            "[Desktop Entry]\nType=Application\nName=Flatpak Revised\nExec=/bin/true\n",
        );
        fs::File::open(&path)
            .unwrap()
            .set_modified(original)
            .unwrap();
        let edited = catalog.refresh().expect("Flatpak edit invalidates stamps");
        assert_eq!(edited[0].name.as_ref(), "Flatpak Revised");

        // A new export appears (install) and later disappears (uninstall).
        entry(
            &export,
            "org.example.Two",
            "[Desktop Entry]\nType=Application\nName=Flatpak Two\nExec=/bin/true\n",
        );
        let added = catalog
            .refresh()
            .expect("Flatpak addition invalidates stamps");
        assert_eq!(added.len(), 2);
        assert!(added.iter().any(|app| app.name.as_ref() == "Flatpak Two"));

        fs::remove_file(export.join("applications/org.example.One.desktop")).unwrap();
        let removed = catalog
            .refresh()
            .expect("Flatpak removal invalidates stamps");
        assert_eq!(removed.len(), 1);
        assert_eq!(removed[0].name.as_ref(), "Flatpak Two");
        assert!(catalog.refresh().is_none());
        return;
    }

    let fixture = root("flatpak-refresh");
    let user = fixture.join("user");
    let export = fixture.join("flatpak/exports/share");
    let system = fixture.join("system");
    entry(
        &export,
        "org.example.One",
        "[Desktop Entry]\nType=Application\nName=Flatpak One\nExec=/bin/true\n",
    );
    let data_dirs = env::join_paths([&export, &system]).unwrap();
    let data_dirs = data_dirs.to_str().unwrap().to_owned();
    let user = user.to_str().unwrap().to_owned();
    assert!(run_case(
        "flatpak_catalog_refresh_sees_edits_additions_and_removals",
        &fixture,
        &[("XDG_DATA_HOME", &user), ("XDG_DATA_DIRS", &data_dirs)],
    ));
}
