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
fn missing_gio_reports_clear_error() {
    if env::var_os("LILT_NO_GIO_TEST").is_some() {
        let apps = lilt::catalog::discover();
        assert_eq!(apps.len(), 1);
        let error = lilt::catalog::launch(&apps[0]).expect_err("missing gio must fail");
        assert!(
            error.contains("Could not start gio launch"),
            "missing gio error is unclear: {error}"
        );
        return;
    }
    let root = root("no-gio");
    let apps = root.join("applications");
    fs::create_dir_all(&apps).unwrap();
    fs::write(
        apps.join("test.desktop"),
        "[Desktop Entry]\nType=Application\nName=Test\nExec=/bin/true\n",
    )
    .unwrap();
    let empty_path = root.join("empty-path");
    fs::create_dir_all(&empty_path).unwrap();
    let status = Command::new(env::current_exe().unwrap())
        .args(["--exact", "missing_gio_reports_clear_error"])
        .env("LILT_NO_GIO_TEST", "1")
        .env("PATH", &empty_path)
        .env("XDG_DATA_HOME", &root)
        .env("XDG_DATA_DIRS", root.join("empty"))
        .status();
    fs::remove_dir_all(root).unwrap();
    assert!(status.unwrap().success());
}
