//! Exercise the helper's exit status without opening any user application.
use std::{
    env, fs,
    os::unix::fs::{DirBuilderExt, symlink},
    process::Command,
};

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
    let root = env::temp_dir().join(format!("lilt-helper-{}", std::process::id()));
    fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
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
