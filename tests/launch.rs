//! Exercise the helper's exit status without opening any user application.
use std::{
    env, fs,
    os::unix::fs::{DirBuilderExt, PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::Command,
};

fn root(label: &str) -> PathBuf {
    let path = env::temp_dir().join(format!("lilt-helper-{label}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::DirBuilder::new().mode(0o700).create(&path).unwrap();
    path
}

fn find_in_path(name: &str) -> PathBuf {
    env::split_paths(&env::var_os("PATH").unwrap_or_default())
        .map(|dir| dir.join(name))
        .find(|path| path.is_file())
        .unwrap_or_else(|| panic!("{name} is required for the launch tests"))
}

fn script(path: &Path, body: &str) {
    fs::write(path, body).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn failed_helper_and_stale_entry_are_reported() {
    if let Some(root) = env::var_os("LILT_HELPER_TEST") {
        assert_eq!(env::var_os("XDG_DATA_HOME"), Some(root.clone()));
        assert_eq!(env::var_os("PATH"), Some(root.clone()));
        let apps = lilt::catalog::discover();
        assert_eq!(apps.len(), 1);
        let helper = std::path::Path::new(&root).join("gio");
        assert_eq!(
            helper.read_link().unwrap(),
            std::path::Path::new("/bin/false")
        );
        assert!(lilt::catalog::launch(&apps[0]).is_err());
        fs::remove_file(&helper).unwrap();
        symlink("/bin/true", &helper).unwrap();
        for _ in 0..24 {
            lilt::catalog::launch(&apps[0]).unwrap();
        }
        let path = std::path::Path::new(&root).join("applications/test.desktop");
        fs::write(
            &path,
            "[Desktop Entry]\nType=Application\nName=Replaced\nExec=/bin/true\n",
        )
        .unwrap();
        assert!(lilt::catalog::launch(&apps[0]).is_err());
        fs::remove_file(path).unwrap();
        assert!(lilt::catalog::launch(&apps[0]).is_err());
        return;
    }
    let root = root("false");
    let apps = root.join("applications");
    fs::create_dir(&apps).unwrap();
    fs::write(
        apps.join("test.desktop"),
        "[Desktop Entry]\nType=Application\nName=Test\nExec=/bin/true\n",
    )
    .unwrap();
    symlink("/bin/false", root.join("gio")).unwrap();
    let output = Command::new(env::current_exe().unwrap())
        .args(["--exact", "failed_helper_and_stale_entry_are_reported"])
        .env("PATH", &root)
        .env("LILT_HELPER_TEST", &root)
        .env("XDG_DATA_HOME", &root)
        .env("XDG_DATA_DIRS", root.join("empty"))
        .status();
    fs::remove_dir_all(root).unwrap();
    assert!(output.unwrap().success());
}

#[test]
fn terminal_launch_delegates_to_gio_and_reports_missing_terminal_helper() {
    if let Some(mode) = env::var_os("LILT_TERMINAL_TEST") {
        let root = PathBuf::from(env::var_os("XDG_DATA_HOME").unwrap());
        let apps = lilt::catalog::discover();
        assert_eq!(apps.len(), 1);
        assert_eq!(apps[0].name.as_ref(), "Terminal App");
        match mode.to_str().unwrap() {
            "helper" => {
                lilt::catalog::launch(&apps[0]).expect("fake terminal helper succeeds");
                // GIO may start the terminal helper without waiting for it.
                let mut log = String::new();
                for _ in 0..200 {
                    if let Ok(text) = fs::read_to_string(root.join("terminal.log"))
                        && text.contains("lilt-terminal-probe")
                    {
                        log = text;
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                assert!(
                    log.contains("lilt-terminal-probe"),
                    "terminal helper received unexpected arguments: {log:?}"
                );
            }
            "missing" => {
                let error = lilt::catalog::launch(&apps[0])
                    .expect_err("without a terminal helper gio reports failure");
                assert!(
                    error.contains("gio launch failed"),
                    "unclear helper error: {error}"
                );
                assert!(
                    error.to_ascii_lowercase().contains("terminal"),
                    "error did not mention the missing terminal: {error}"
                );
            }
            other => panic!("unknown terminal test mode {other}"),
        }
        return;
    }

    let gio = find_in_path("gio");
    let root = root("terminal");
    let apps = root.join("applications");
    fs::create_dir_all(&apps).unwrap();
    fs::write(
        apps.join("terminal.desktop"),
        "[Desktop Entry]\nType=Application\nName=Terminal App\nExec=/bin/echo lilt-terminal-probe\nTerminal=true\n",
    )
    .unwrap();

    let bin = root.join("bin");
    fs::create_dir_all(&bin).unwrap();
    symlink(&gio, bin.join("gio")).unwrap();
    let log = root.join("terminal.log");
    script(
        &bin.join("xdg-terminal-exec"),
        &format!(
            "#!/bin/sh\n: > '{}'\nfor arg in \"$@\"; do printf '%s\\n' \"$arg\" >> '{}'; done\nexit 0\n",
            log.display(),
            log.display()
        ),
    );

    let run = |mode: &str, path: &Path| {
        let status = Command::new(env::current_exe().unwrap())
            .args([
                "--exact",
                "terminal_launch_delegates_to_gio_and_reports_missing_terminal_helper",
            ])
            .env("LILT_TERMINAL_TEST", mode)
            .env("PATH", path)
            .env("XDG_DATA_HOME", &root)
            .env("XDG_DATA_DIRS", root.join("empty"))
            .env("XDG_CURRENT_DESKTOP", "GNOME")
            .env("LC_ALL", "C")
            .status();
        assert!(
            status.unwrap().success(),
            "terminal test mode {mode} failed"
        );
    };
    run("helper", &bin);

    let no_helper = root.join("no-helper");
    fs::create_dir_all(&no_helper).unwrap();
    symlink(&gio, no_helper.join("gio")).unwrap();
    run("missing", &no_helper);

    fs::remove_dir_all(root).unwrap();
}

#[test]
fn dbus_activation_uses_gdbus_and_falls_back_when_needed() {
    if let Some(mode) = env::var_os("LILT_DBUS_TEST") {
        let root = PathBuf::from(env::var_os("XDG_DATA_HOME").unwrap());
        let apps = lilt::catalog::discover();
        assert_eq!(apps.len(), 1);
        let gio_log = root.join("gio.log");
        let gdbus_log = root.join("gdbus.log");
        match mode.to_str().unwrap() {
            "token" => {
                lilt::catalog::launch_with_token(&apps[0], Some(r"quoted'\token")).unwrap();
                let log = fs::read_to_string(&gdbus_log).unwrap();
                assert_eq!(
                    log.lines().last(),
                    Some(r"{'activation-token': <'quoted\'\\token'>}")
                );
                assert!(!gio_log.exists());
            }
            "token-exec" | "token-fallback" => {
                lilt::catalog::launch_with_token(&apps[0], Some("fresh")).unwrap();
                assert_eq!(fs::read_to_string(root.join("token.log")).unwrap(), "fresh");
                for invalid in [
                    None,
                    Some(""),
                    Some("\0"),
                    Some("a\nb"),
                    Some(&"a".repeat(4097)),
                ] {
                    lilt::catalog::launch_with_token(&apps[0], invalid).unwrap();
                    assert_eq!(fs::read_to_string(root.join("token.log")).unwrap(), "unset");
                }
            }
            "ok" => {
                lilt::catalog::launch(&apps[0]).expect("gdbus activation succeeds");
                let log = fs::read_to_string(&gdbus_log).unwrap();
                assert_eq!(
                    log.lines().collect::<Vec<_>>(),
                    [
                        "call",
                        "--session",
                        "--dest",
                        "com.example.my-app",
                        "--object-path",
                        "/com/example/my_app",
                        "--method",
                        "org.freedesktop.Application.Activate",
                        "{}",
                    ]
                );
                assert!(
                    !gio_log.exists(),
                    "gio launch must not run for D-Bus entries"
                );
            }
            "error" => {
                let error =
                    lilt::catalog::launch(&apps[0]).expect_err("gdbus failure must be reported");
                assert!(error.contains("gdbus activation failed"), "{error}");
                assert!(error.contains("ServiceUnknown"), "{error}");
                assert!(
                    !gio_log.exists(),
                    "gio launch must not hide the D-Bus activation error"
                );
            }
            "connect" => {
                lilt::catalog::launch(&apps[0])
                    .expect("a missing session bus falls back to gio launch");
                assert!(gio_log.exists());
            }
            "missing" => {
                lilt::catalog::launch(&apps[0]).expect("a missing gdbus falls back to gio launch");
                assert!(gio_log.exists());
            }
            "exec" => {
                lilt::catalog::launch(&apps[0]).expect("Exec entries use gio launch");
                assert!(gio_log.exists());
                assert!(!gdbus_log.exists());
                assert_eq!(
                    fs::read_to_string(root.join("arena.log")).unwrap().trim(),
                    "unset",
                    "launched helpers must not inherit the resident malloc cap"
                );
            }
            "invalid" => {
                lilt::catalog::launch(&apps[0])
                    .expect("an invalid D-Bus app ID falls back to gio launch");
                assert!(gio_log.exists());
                assert!(!gdbus_log.exists());
            }
            other => panic!("unknown D-Bus launch test mode {other}"),
        }
        return;
    }

    let run = |mode: &str, id: &str, dbus: bool, gdbus: Option<&str>| {
        let root = root(&format!("dbus-{mode}"));
        let apps = root.join("applications");
        fs::create_dir_all(&apps).unwrap();
        fs::write(
            apps.join(id),
            format!(
                "[Desktop Entry]\nType=Application\nName=D-Bus App\nExec=/bin/true\nDBusActivatable={dbus}\n"
            ),
        )
        .unwrap();
        let bin = root.join("bin");
        fs::create_dir_all(&bin).unwrap();
        let gio_log = root.join("gio.log");
        let arena_log = root.join("arena.log");
        script(
            &bin.join("gio"),
            &format!(
                "#!/bin/sh\nprintf '%s' \"${{XDG_ACTIVATION_TOKEN-unset}}\" > \"$XDG_DATA_HOME/token.log\"\nprintf '%s\\n' \"${{MALLOC_ARENA_MAX-unset}}\" > '{}'\n: > '{}'\nfor arg in \"$@\"; do printf '%s\\n' \"$arg\" >> '{}'; done\nexit 0\n",
                arena_log.display(),
                gio_log.display(),
                gio_log.display()
            ),
        );
        if let Some(exit_body) = gdbus {
            let gdbus_log = root.join("gdbus.log");
            script(
                &bin.join("gdbus"),
                &format!(
                    "#!/bin/sh\n: > '{}'\nfor arg in \"$@\"; do printf '%s\\n' \"$arg\" >> '{}'; done\n{exit_body}\n",
                    gdbus_log.display(),
                    gdbus_log.display()
                ),
            );
        }
        let status = Command::new(env::current_exe().unwrap())
            .args([
                "--exact",
                "dbus_activation_uses_gdbus_and_falls_back_when_needed",
            ])
            .env("LILT_DBUS_TEST", mode)
            .env("PATH", &bin)
            .env("XDG_DATA_HOME", &root)
            .env("XDG_DATA_DIRS", root.join("empty"))
            .env("XDG_CURRENT_DESKTOP", "GNOME")
            .env("LC_ALL", "C")
            .env("MALLOC_ARENA_MAX", "2")
            .env("XDG_ACTIVATION_TOKEN", "stale")
            .status();
        assert!(
            status.unwrap().success(),
            "D-Bus launch test mode {mode} failed"
        );
        fs::remove_dir_all(root).unwrap();
    };

    run("token", "com.example.my-app.desktop", true, Some("exit 0"));
    run("token-exec", "com.example.my-app.desktop", false, None);
    run("token-fallback", "com.example.my-app.desktop", true, None);
    run("ok", "com.example.my-app.desktop", true, Some("exit 0"));
    run(
        "error",
        "com.example.my-app.desktop",
        true,
        Some(
            "printf '%s\\n' 'Error: GDBus.Error:org.freedesktop.DBus.Error.ServiceUnknown: The name com.example.my-app was not provided by any .service files' >&2\nexit 1",
        ),
    );
    run(
        "connect",
        "com.example.my-app.desktop",
        true,
        Some(
            "printf '%s\\n' 'Error connecting: Could not connect: No such file or directory' >&2\nexit 1",
        ),
    );
    run("missing", "com.example.my-app.desktop", true, None);
    run("exec", "com.example.my-app.desktop", false, Some("exit 0"));
    run("invalid", "invalid.desktop", true, Some("exit 0"));
}

#[test]
fn missing_gio_uses_direct_exec_fallback_and_reports_errors() {
    if let Some(mode) = env::var_os("LILT_NO_GIO_TEST") {
        let apps = lilt::catalog::discover();
        assert_eq!(apps.len(), 1);
        match mode.to_str().unwrap() {
            "direct" => {
                lilt::catalog::launch(&apps[0]).expect("direct Exec fallback works without gio");
            }
            "missing-bin" => {
                let error = lilt::catalog::launch(&apps[0])
                    .expect_err("missing target executable must fail");
                assert!(
                    error.contains("Could not start gio launch"),
                    "missing gio fallback error is unclear: {error}"
                );
            }
            "missing-terminal" => {
                let error = lilt::catalog::launch(&apps[0])
                    .expect_err("Terminal=true without gio or terminal helper must fail");
                assert!(
                    error.to_ascii_lowercase().contains("terminal"),
                    "missing terminal error is unclear: {error}"
                );
            }
            other => panic!("unknown mode {other}"),
        }
        return;
    }
    let run_case = |mode: &str, desktop: &str| {
        let root = root(&format!("no-gio-{mode}"));
        let apps = root.join("applications");
        fs::create_dir_all(&apps).unwrap();
        fs::write(apps.join("test.desktop"), desktop).unwrap();
        let empty_path = root.join("empty-path");
        fs::create_dir_all(&empty_path).unwrap();
        let status = Command::new(env::current_exe().unwrap())
            .args([
                "--exact",
                "missing_gio_uses_direct_exec_fallback_and_reports_errors",
            ])
            .env("LILT_NO_GIO_TEST", mode)
            .env("PATH", &empty_path)
            .env_remove("TERMINAL")
            .env("XDG_DATA_HOME", &root)
            .env("XDG_DATA_DIRS", root.join("empty"))
            .status();
        fs::remove_dir_all(root).unwrap();
        assert!(status.unwrap().success(), "mode {mode} failed");
    };
    run_case(
        "direct",
        "[Desktop Entry]\nType=Application\nName=Test\nExec=/bin/true\n",
    );
    run_case(
        "missing-bin",
        "[Desktop Entry]\nType=Application\nName=Test\nExec=/nonexistent/lilt-missing-bin\n",
    );
    run_case(
        "missing-terminal",
        "[Desktop Entry]\nType=Application\nName=Test\nExec=/bin/true\nTerminal=true\n",
    );
}
