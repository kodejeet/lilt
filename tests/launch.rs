#![cfg(feature = "ui")]
//! Isolated GIO launch. The only program executed by the fixture is this test.
use lilt::catalog::{self, App};
use std::{env, fs, os::unix::fs::DirBuilderExt, path::PathBuf, process::Command, time::Duration};

#[test]
fn launch_environment() {
    if let Some(root) = env::var_os("LILT_TEST_ENV_ROOT") {
        let root = PathBuf::from(root);
        assert_eq!(root.file_name().unwrap(), "launch-fixture");
        assert_eq!(env::var_os("XDG_DATA_HOME").unwrap(), root.as_os_str());
        if env::args().any(|arg| arg == "--ignored") {
            let value = env::var("GSK_RENDERER").unwrap_or_default();
            fs::write(root.join("received"), value).unwrap();
            return;
        }
        let apps = catalog::discover();
        assert_eq!(apps.len(), 1);
        let context = gio::AppLaunchContext::new();
        let event_loop = gio::glib::MainContext::default();
        let result = std::rc::Rc::new(std::cell::RefCell::new(None));
        let callback = result.clone();
        catalog::launch(&apps[0], &context, move |r| {
            *callback.borrow_mut() = Some(r)
        });
        for _ in 0..500 {
            event_loop.iteration(false);
            if result.borrow().is_some() && root.join("received").is_file() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        result.take().expect("no launch callback").unwrap();
        let renamed = App {
            id: apps[0].id.clone(),
            name: "Replaced".into(),
            icon: None,
        };
        catalog::launch(&renamed, &context, |r| assert!(r.is_err()));
        return;
    }
    let tmp = env::temp_dir().join(format!("lilt-launch-{}", std::process::id()));
    fs::DirBuilder::new().mode(0o700).create(&tmp).unwrap();
    let root = tmp.join("launch-fixture");
    let appdir = root.join("applications");
    fs::create_dir_all(&appdir).unwrap();
    let exe = env::current_exe().unwrap();
    let desktop = format!(
        "[Desktop Entry]\nType=Application\nName=Fixture\nExec=\"{}\" --exact record_renderer --ignored\n",
        exe.display()
    );
    fs::write(appdir.join("local.lilt.EnvTest.desktop"), desktop).unwrap();
    let mut observed = Vec::new();
    for (renderer, internal) in [("cairo", true), ("cairo", false), ("gl", false)] {
        let mut cmd = Command::new(&exe);
        cmd.args(["--exact", "launch_environment"])
            .env("LILT_TEST_ENV_ROOT", &root)
            .env("XDG_DATA_HOME", &root)
            .env("XDG_DATA_DIRS", tmp.join("empty"))
            .env("GSK_RENDERER", renderer)
            .env_remove("LILT_INTERNAL_CAIRO");
        if internal {
            cmd.env("LILT_INTERNAL_CAIRO", "1");
        }
        assert!(cmd.status().unwrap().success());
        observed.push(fs::read_to_string(root.join("received")).unwrap());
        fs::remove_file(root.join("received")).unwrap();
    }
    fs::remove_dir_all(tmp).unwrap();
    assert_eq!(observed, ["", "cairo", "gl"]);
}

#[test]
#[ignore = "called only by the private desktop fixture"]
fn record_renderer() {
    assert!(env::var_os("LILT_TEST_ENV_ROOT").is_some());
    launch_environment();
}
