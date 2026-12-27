//! Exercise the per-user installer and uninstaller in a copied checkout with
//! private HOME/XDG directories, without touching the real installation.
use std::{
    env, fs,
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
    process::{Command, Output},
};

const SOURCE: &str = env!("CARGO_MANIFEST_DIR");

fn copy(source: &Path, destination: &Path) {
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::copy(source, destination).unwrap();
}

fn make_executable(path: &Path) {
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

fn write_binary(path: &Path, label: &str) {
    // Use a real native dynamic ELF, distinct for each upgrade generation.
    let source = path.with_extension("c");
    fs::write(&source, "int main(void) { return 0; }").unwrap();
    assert!(
        Command::new("cc")
            .arg("-Wl,-z,nopack-relative-relocs")
            .arg(&source)
            .arg("-o")
            .arg(path)
            .status()
            .unwrap()
            .success()
    );
    let mut bytes = fs::read(path).unwrap();
    bytes.extend_from_slice(label.as_bytes());
    fs::write(path, bytes).unwrap();
}

struct Fixture {
    root: PathBuf,
    repo: PathBuf,
    home: PathBuf,
    data: PathBuf,
    config: PathBuf,
}

impl Fixture {
    fn new(label: &str) -> Self {
        let root = env::temp_dir().join(format!("lilt-install-{label}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let repo = root.join("repo");
        fs::create_dir_all(repo.join("target/release")).unwrap();
        for script in ["install.sh", "uninstall.sh"] {
            copy(&Path::new(SOURCE).join(script), &repo.join(script));
            make_executable(&repo.join(script));
        }
        copy(
            &Path::new(SOURCE).join("scripts/paths.sh"),
            &repo.join("scripts/paths.sh"),
        );
        for file in ["local.lilt.Launcher.desktop", "config", "lilt.service"] {
            copy(
                &Path::new(SOURCE).join("packaging").join(file),
                &repo.join("packaging").join(file),
            );
        }
        copy(
            &Path::new(SOURCE).join("packaging/autostart/local.lilt.Launcher.desktop"),
            &repo.join("packaging/autostart/local.lilt.Launcher.desktop"),
        );
        write_binary(&repo.join("target/release/lilt"), "v1");
        write_binary(&repo.join("target/release/lilt-ui"), "v1-ui");

        let home = root.join("home");
        let data = root.join("data");
        let config = root.join("config");
        let fakebin = root.join("fakebin");
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&data).unwrap();
        fs::create_dir_all(&config).unwrap();
        fs::create_dir_all(&fakebin).unwrap();
        let systemctl = fakebin.join("systemctl");
        fs::write(&systemctl, "#!/bin/sh\nexit 1\n").unwrap();
        make_executable(&systemctl);
        Self {
            root,
            repo,
            home,
            data,
            config,
        }
    }

    fn run(&self, script: &str, args: &[&str]) -> Output {
        Command::new(self.repo.join(script))
            .args(args)
            .env_clear()
            .env("HOME", &self.home)
            .env("XDG_DATA_HOME", &self.data)
            .env("XDG_CONFIG_HOME", &self.config)
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", self.root.join("fakebin").display()),
            )
            .env("LC_ALL", "C")
            .output()
            .unwrap()
    }

    fn binary(&self) -> PathBuf {
        self.home.join(".local/bin/lilt")
    }

    fn ui_binary(&self) -> PathBuf {
        self.home.join(".local/bin/lilt-ui")
    }

    fn desktop(&self) -> PathBuf {
        self.data.join("applications/local.lilt.Launcher.desktop")
    }

    fn settings(&self) -> PathBuf {
        self.config.join("lilt/config")
    }

    fn unit(&self) -> PathBuf {
        self.config.join("systemd/user/lilt.service")
    }

    fn desktop_text(&self) -> String {
        fs::read_to_string(self.desktop()).unwrap()
    }

    fn digest(path: &Path) -> String {
        let output = Command::new("sha256sum").arg(path).output().unwrap();
        assert!(output.status.success());
        String::from_utf8(output.stdout)
            .unwrap()
            .split_whitespace()
            .next()
            .unwrap()
            .to_owned()
    }

    fn assert_installed(&self, label: &str, ui_label: &str) {
        assert!(fs::read(self.binary()).unwrap().ends_with(label.as_bytes()));
        assert!(
            fs::read(self.ui_binary())
                .unwrap()
                .ends_with(ui_label.as_bytes())
        );
        let desktop = self.desktop_text();
        assert!(
            desktop.contains(&format!("Exec=\"{}\"", self.binary().display())),
            "desktop entry does not point at installed dispatcher: {desktop}"
        );
        assert!(desktop.contains(&format!(
            "X-Lilt-SHA256={}",
            Self::digest(&self.repo.join("target/release/lilt"))
        )));
        assert!(desktop.contains(&format!(
            "X-Lilt-UI-SHA256={}",
            Self::digest(&self.repo.join("target/release/lilt-ui"))
        )));
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn clean_install_upgrade_and_uninstall_preserve_modified_files() {
    let fixture = Fixture::new("lifecycle");
    if fs::metadata(&fixture.root).unwrap().uid() == 0 {
        eprintln!("skipping: install scripts intentionally refuse root");
        return;
    }
    let packaged_config = fs::read_to_string(Path::new(SOURCE).join("packaging/config")).unwrap();
    let packaged_unit =
        fs::read_to_string(Path::new(SOURCE).join("packaging/lilt.service")).unwrap();

    // Clean install without the optional unit.
    let output = fixture.run("install.sh", &[]);
    assert!(
        output.status.success(),
        "install failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    fixture.assert_installed("v1", "v1-ui");
    assert_eq!(
        fs::read_to_string(fixture.settings()).unwrap(),
        packaged_config
    );
    assert!(!fixture.unit().exists());

    // Upgrade replaces both binaries and updates desktop digests but keeps the
    // existing config untouched.
    write_binary(&fixture.repo.join("target/release/lilt"), "v2");
    write_binary(&fixture.repo.join("target/release/lilt-ui"), "v2-ui");
    let output = fixture.run("install.sh", &[]);
    assert!(
        output.status.success(),
        "upgrade failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    fixture.assert_installed("v2", "v2-ui");
    assert_eq!(
        fs::read_to_string(fixture.settings()).unwrap(),
        packaged_config
    );

    // Modified configuration is preserved by another upgrade.
    fs::write(fixture.settings(), "results=8\n").unwrap();
    let output = fixture.run("install.sh", &[]);
    assert!(output.status.success());
    assert_eq!(
        fs::read_to_string(fixture.settings()).unwrap(),
        "results=8\n"
    );

    // Optional unit install, then a normal uninstall removes the unmodified
    // unit and binaries while retaining user settings.
    let output = fixture.run("install.sh", &["--with-service"]);
    assert!(
        output.status.success(),
        "service install failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(fs::read_to_string(fixture.unit()).unwrap(), packaged_unit);
    let output = fixture.run("uninstall.sh", &[]);
    assert!(
        output.status.success(),
        "uninstall failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!fixture.binary().exists());
    assert!(!fixture.ui_binary().exists());
    assert!(!fixture.desktop().exists());
    assert!(!fixture.unit().exists());
    assert_eq!(
        fs::read_to_string(fixture.settings()).unwrap(),
        "results=8\n"
    );
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("Retained your settings"),
        "uninstall output did not mention retained settings"
    );

    // A locally modified unit is refused by install --with-service and kept
    // by uninstall along with the binaries and desktop entry.
    let output = fixture.run("install.sh", &["--with-service"]);
    assert!(output.status.success());
    fs::write(fixture.unit(), "modified unit\n").unwrap();
    fixture.assert_installed("v2", "v2-ui");
    let output = fixture.run("install.sh", &["--with-service"]);
    assert!(
        !output.status.success(),
        "installer overwrote a modified unit"
    );
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("Modified unit"),
        "unexpected refusal: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        fs::read_to_string(fixture.unit()).unwrap(),
        "modified unit\n"
    );
    let output = fixture.run("uninstall.sh", &[]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("Modified unit"));
    assert_eq!(
        fs::read_to_string(fixture.unit()).unwrap(),
        "modified unit\n"
    );
    fixture.assert_installed("v2", "v2-ui");
    assert_eq!(
        fs::read_to_string(fixture.settings()).unwrap(),
        "results=8\n"
    );
}

#[test]
fn custom_prefix_check_dry_run_rollback_and_history_preservation() {
    let fixture = Fixture::new("prefix-rollback");
    if fs::metadata(&fixture.root).unwrap().uid() == 0 {
        eprintln!("skipping: install scripts intentionally refuse root");
        return;
    }
    let state = fixture.root.join("state");
    fs::create_dir_all(state.join("lilt")).unwrap();
    let history = state.join("lilt/history.sqlite3");
    fs::write(&history, "keep-history").unwrap();
    let custom_prefix = fixture.root.join("space prefix");
    let custom_prefix_str = custom_prefix.to_str().unwrap();

    let run_with_state = |script: &str, args: &[&str]| {
        Command::new(fixture.repo.join(script))
            .args(args)
            .env_clear()
            .env("HOME", &fixture.home)
            .env("XDG_DATA_HOME", &fixture.data)
            .env("XDG_CONFIG_HOME", &fixture.config)
            .env("XDG_STATE_HOME", &state)
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", fixture.root.join("fakebin").display()),
            )
            .env("LC_ALL", "C")
            .output()
            .unwrap()
    };

    // --check reports host metadata without writing any files.
    let output = run_with_state("install.sh", &["--check", "--prefix", custom_prefix_str]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("Architecture:") && stdout.contains("Libc:"));
    assert!(!custom_prefix.exists());

    // --dry-run prints plan without creating files.
    let output = run_with_state("install.sh", &["--dry-run", "--prefix", custom_prefix_str]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!custom_prefix.exists());

    // A quoted apostrophe is valid in a desktop entry, but systemd rejects
    // it in the executable path. Refuse the unit before writing any files.
    let apostrophe = fixture.root.join("user's prefix");
    let path = apostrophe.to_str().unwrap();
    let output = run_with_state("install.sh", &["--prefix", path, "--with-service"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("apostrophe"));
    assert!(!apostrophe.exists());
    let output = run_with_state("install.sh", &["--prefix", path, "--dry-run"]);
    assert!(output.status.success());

    // Install v1 to custom prefix, then upgrade to v2 with config and history present.
    let output = run_with_state(
        "install.sh",
        &["--prefix", custom_prefix_str, "--with-service"],
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        fs::read(custom_prefix.join("bin/lilt"))
            .unwrap()
            .ends_with(b"v1")
    );
    let rendered_unit =
        fs::read_to_string(custom_prefix.join("lib/systemd/user/lilt.service")).unwrap();
    assert!(rendered_unit.contains(&format!(
        "ExecStart=\"{}\" --resident",
        custom_prefix.join("bin/lilt-ui").display()
    )));
    fs::write(fixture.settings(), "results=6\n").unwrap();

    write_binary(&fixture.repo.join("target/release/lilt"), "v2");
    write_binary(&fixture.repo.join("target/release/lilt-ui"), "v2-ui");
    let output = run_with_state(
        "install.sh",
        &["--prefix", custom_prefix_str, "--with-service"],
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        fs::read(custom_prefix.join("bin/lilt"))
            .unwrap()
            .ends_with(b"v2")
    );

    // A different prefix cannot direct a rollback into the original tree.
    assert!(
        !run_with_state("install.sh", &["--rollback"])
            .status
            .success()
    );
    let installed = custom_prefix.join("bin/lilt");
    let desktop = custom_prefix.join("share/applications/local.lilt.Launcher.desktop");
    for path in [
        &installed,
        &desktop,
        &custom_prefix.join("lib/systemd/user/lilt.service"),
    ] {
        let original = fs::read(path).unwrap();
        let edited = [original.as_slice(), b"# user edit\n"].concat();
        fs::write(path, &edited).unwrap();
        let output = run_with_state("install.sh", &["--rollback", "--prefix", custom_prefix_str]);
        assert!(!output.status.success(), "overwrote {}", path.display());
        assert_eq!(fs::read(path).unwrap(), edited);
        fs::write(path, original).unwrap();
    }

    // Explicit --rollback restores v1 while preserving config and history.
    let output = run_with_state("install.sh", &["--rollback", "--prefix", custom_prefix_str]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        fs::read(custom_prefix.join("bin/lilt"))
            .unwrap()
            .ends_with(b"v1")
    );
    assert!(
        fs::read(custom_prefix.join("bin/lilt-ui"))
            .unwrap()
            .ends_with(b"v1-ui")
    );
    assert_eq!(
        fs::read_to_string(fixture.settings()).unwrap(),
        "results=6\n"
    );
    assert_eq!(fs::read_to_string(&history).unwrap(), "keep-history");

    // Uninstalling custom prefix removes binaries/desktop/unit, keeps config & history.
    let output = run_with_state("uninstall.sh", &["--prefix", custom_prefix_str]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!custom_prefix.join("bin/lilt").exists());
    assert!(!custom_prefix.join("bin/lilt-ui").exists());
    assert!(
        !custom_prefix
            .join("share/applications/local.lilt.Launcher.desktop")
            .exists()
    );
    assert!(!custom_prefix.join("lib/systemd/user/lilt.service").exists());
    assert_eq!(
        fs::read_to_string(fixture.settings()).unwrap(),
        "results=6\n"
    );
    assert_eq!(fs::read_to_string(&history).unwrap(), "keep-history");
}

#[test]
fn optional_xdg_autostart_installs_preserves_modifications_and_removes() {
    let fixture = Fixture::new("autostart");
    if fs::metadata(&fixture.root).unwrap().uid() == 0 {
        eprintln!("skipping: install scripts intentionally refuse root");
        return;
    }
    let autostart = fixture.config.join("autostart/local.lilt.Launcher.desktop");
    let output = fixture.run("install.sh", &["--with-autostart"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let content = fs::read_to_string(&autostart).unwrap();
    assert!(content.contains(&format!(
        "Exec=\"{}\" --resident",
        fixture.ui_binary().display()
    )));

    let output = fixture.run("uninstall.sh", &[]);
    assert!(output.status.success());
    assert!(!autostart.exists());

    // Modified autostart entries are refused by install and kept by uninstall.
    let output = fixture.run("install.sh", &["--with-autostart"]);
    assert!(output.status.success());
    fs::write(&autostart, "custom autostart\n").unwrap();
    let output = fixture.run("install.sh", &["--with-autostart"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("Modified autostart"));
    let output = fixture.run("uninstall.sh", &[]);
    assert!(!output.status.success());
    fixture.assert_installed("v1", "v1-ui");

    assert_eq!(
        fs::read_to_string(&autostart).unwrap(),
        "custom autostart\n"
    );
}

#[test]
fn failed_install_reverts_fresh_and_upgraded_files() {
    let f = Fixture::new("failure");
    if fs::metadata(&f.root).unwrap().uid() == 0 {
        return;
    }
    let dir = f.config.join("lilt");
    fs::create_dir_all(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o555)).unwrap();
    let output = f.run("install.sh", &[]);
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(!output.status.success());
    assert!(!f.binary().exists() && !f.ui_binary().exists() && !f.desktop().exists());

    // Inject a late rename failure after the binaries, desktop and settings.
    let fail = f.root.join("fakebin/mv");
    let inject = || {
        fs::write(&fail, "#!/bin/bash\nif [[ ${!#} == */lilt.service ]]; then exit 1; fi\nexec /usr/bin/mv \"$@\"\n").unwrap();
        make_executable(&fail);
    };
    inject();
    assert!(!f.run("install.sh", &["--with-service"]).status.success());
    assert!(!f.binary().exists() && !f.ui_binary().exists() && !f.desktop().exists());
    assert!(!f.settings().exists() && !f.unit().exists());
    fs::remove_file(&fail).unwrap();
    assert!(f.run("install.sh", &[]).status.success());
    let before = f.desktop_text();
    fs::write(f.settings(), "results=8\n").unwrap();
    write_binary(&f.repo.join("target/release/lilt"), "v2");
    inject();
    assert!(!f.run("install.sh", &["--with-service"]).status.success());
    assert!(fs::read(f.binary()).unwrap().ends_with(b"v1"));
    assert_eq!(f.desktop_text(), before);
    assert_eq!(fs::read_to_string(f.settings()).unwrap(), "results=8\n");
    assert!(!f.unit().exists());
}
