//! Exercise the per-user installer and uninstaller in a copied checkout with
//! private HOME/XDG directories, without touching the real installation.
use std::{
    env, fs,
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
    process::{Command, Output},
};

const SOURCE: &str = env!("CARGO_MANIFEST_DIR");

const SIZES: [u16; 8] = [16, 24, 32, 48, 64, 96, 128, 256];

fn icon(size: u16) -> String {
    format!("icons/hicolor/{size}x{size}/apps/local.lilt.Launcher.png")
}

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
        for size in SIZES {
            let file = Path::new("packaging").join(icon(size));
            copy(&Path::new(SOURCE).join(&file), &repo.join(file));
        }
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

    fn command(&self, script: &str) -> Command {
        let mut command = Command::new(self.repo.join(script));
        command
            .env_clear()
            .env("HOME", &self.home)
            .env("TMPDIR", &self.root)
            .env("XDG_DATA_HOME", &self.data)
            .env("XDG_CONFIG_HOME", &self.config)
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", self.root.join("fakebin").display()),
            )
            .env("LC_ALL", "C");
        command
    }

    fn run(&self, script: &str, args: &[&str]) -> Output {
        self.command(script).args(args).output().unwrap()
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

    fn use_dispatcher(binary: &Path, desktop: &Path) {
        // Debug binaries may use relocations that the portable installer rejects.
        // Substitute the test dispatcher and its digest after installing the fixture.
        let manifest = fs::read_to_string(desktop).unwrap();
        let old = Fixture::digest(binary);
        copy(Path::new(env!("CARGO_BIN_EXE_lilt")), binary);
        fs::write(desktop, manifest.replace(&old, &Fixture::digest(binary))).unwrap();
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
fn niri_shortcut_and_standalone_check_use_the_installed_dispatcher() {
    let f = Fixture::new("niri");
    if fs::metadata(&f.root).unwrap().uid() == 0 {
        return;
    }
    let bin = f.home.join("local tools");
    let config = f.config.join("niri/config.kdl");
    fs::create_dir_all(config.parent().unwrap()).unwrap();
    let original = "binds { Alt+Space { spawn \"other\"; } }\n";
    fs::write(&config, original).unwrap();
    let output = f
        .command("install.sh")
        .arg("--bin-dir")
        .arg(&bin)
        .env("XDG_CURRENT_DESKTOP", "niri")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let binding = format!(r#"Alt+Space {{ spawn "{}/lilt"; }}"#, bin.display());
    assert!(String::from_utf8_lossy(&output.stdout).contains(&binding));
    assert!(!f.unit().exists());

    // Reproduce a piped --check from outside the source tree.
    let check = || {
        let output = f
            .command("/bin/bash")
            .current_dir(&f.home)
            .args(["-s", "--", "--check", "--bin-dir"])
            .arg(&bin)
            .stdin(fs::File::open(f.repo.join("install.sh")).unwrap())
            .env("XDG_CURRENT_DESKTOP", "Niri:wlroots")
            .env("XDG_SESSION_TYPE", "wayland")
            .env("WAYLAND_DISPLAY", "wayland-1")
            .env("DISPLAY", ":1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    };
    let report = check();
    assert!(report.contains("Niri:wlroots (wayland)") && report.contains("wayland-1"));
    assert!(report.contains(&binding) && report.contains("Absent (optional)"));
    assert!(report.contains(&Fixture::digest(&bin.join("lilt-ui"))));
    fs::remove_file(bin.join("lilt-ui")).unwrap();
    let report = check();
    assert!(
        report
            .lines()
            .any(|s| s.contains("Missing") && s.ends_with("/lilt-ui"))
    );
    assert!(!report.contains(&binding));
    assert!(!bin.join("lilt-ui").exists());
    assert_eq!(fs::read_to_string(config).unwrap(), original);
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
    assert!(!String::from_utf8_lossy(&output.stdout).contains("config.kdl"));
    assert_eq!(
        fs::read_to_string(fixture.settings()).unwrap(),
        packaged_config
    );
    assert!(!fixture.unit().exists());
    assert!(
        fixture
            .desktop_text()
            .contains("Icon=local.lilt.Launcher\nStartupWMClass=Lilt\n")
    );
    for size in SIZES {
        let path = fixture.data.join(icon(size));
        let bytes = fs::read(&path).unwrap();
        assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
        for at in [16, 20] {
            assert_eq!(bytes[at..at + 4], u32::from(size).to_be_bytes());
        }
        assert_eq!(
            bytes,
            fs::read(fixture.repo.join("packaging").join(icon(size))).unwrap()
        );
        assert!(String::from_utf8_lossy(&output.stdout).contains(path.to_str().unwrap()));
    }

    // An untouched file from the previous installer receives the new comments.
    let previous = r#"# Number of visible applications. Choose 6, 7 or 8.
results=7

# Use the translucent Midnight Glass tint when an external compositor rule or
# GNOME extension blurs Lilt without advertising ext_background_effect_v1.
# Set to true or false. LILT_EXTERNAL_BLUR=1 or 0 overrides this setting.
# external_blur=false
"#;
    fs::write(fixture.settings(), previous).unwrap();
    fs::set_permissions(fixture.settings(), fs::Permissions::from_mode(0o600)).unwrap();
    let preview = fixture.run("install.sh", &["--dry-run"]);
    assert!(preview.status.success());
    assert!(String::from_utf8_lossy(&preview.stdout).contains("Would update stock settings"));
    assert_eq!(fs::read_to_string(fixture.settings()).unwrap(), previous);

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

    assert_eq!(
        fs::metadata(fixture.settings())
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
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
    for size in SIZES {
        let path = fixture.data.join(icon(size));
        assert!(!path.exists());
        assert!(String::from_utf8_lossy(&output.stdout).contains(path.to_str().unwrap()));
    }
    assert!(!fixture.unit().exists());
    assert_eq!(
        fs::read_to_string(fixture.settings()).unwrap(),
        "results=8\n"
    );
    assert!(
        String::from_utf8_lossy(&output.stdout).lines().any(|line| {
            line.contains("Kept settings") && line.ends_with(fixture.settings().to_str().unwrap())
        }),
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

    assert!(custom_prefix.join("share").join(icon(128)).is_file());
    assert!(!fixture.data.join(icon(128)).exists());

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
    assert!(!custom_prefix.join("share").join(icon(128)).exists());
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
    assert!(content.contains("Icon=local.lilt.Launcher\n"));
    assert!(content.contains(&format!(
        "Exec=\"{}\" --resident",
        fixture.ui_binary().display()
    )));

    let output = fixture.run("uninstall.sh", &[]);
    assert!(output.status.success());
    assert!(!autostart.exists());

    // An older generated entry did not have an icon.
    fs::write(
        &autostart,
        content.replace("Icon=local.lilt.Launcher\n", ""),
    )
    .unwrap();
    assert!(
        fixture
            .run("install.sh", &["--with-autostart"])
            .status
            .success()
    );
    assert_eq!(fs::read_to_string(&autostart).unwrap(), content);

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
    assert!(SIZES.iter().all(|&s| !f.data.join(icon(s)).exists()));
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

#[test]
fn installer_service_shutdown_and_explicit_purge() {
    let f = Fixture::new("purge");
    if fs::metadata(&f.root).unwrap().uid() == 0 {
        return;
    }
    let manager = f.root.join("fakebin/systemctl");
    fs::write(
        &manager,
        r#"#!/bin/sh
echo "$*" >>"$HOME/actions"
case "$*" in
    "--user is-active --quiet lilt.service"|"--user is-enabled --quiet lilt.service") exit 0 ;;
    "--user show --property=FragmentPath --value lilt.service")
        cat "$HOME/fragment" ;;
    "--user disable --now lilt.service")
        [ ! -e "$HOME/fail-stop" ] && [ -x "$HOME/.local/bin/lilt" ] &&
        [ -f "$XDG_CONFIG_HOME/systemd/user/lilt.service" ] ;;
    "--user daemon-reload") test ! -e "$XDG_CONFIG_HOME/systemd/user/lilt.service" ;;
    *) exit 1 ;;
esac
"#,
    )
    .unwrap();
    let state = f.home.join(".local/state/lilt");
    let backup = state.join("install-backup");
    let actions = f.home.join("actions");
    let fragment = f.home.join("fragment");
    let autostart = f.config.join("autostart/local.lilt.Launcher.desktop");
    let options = ["--with-service", "--with-autostart"];
    let output = f.run("install.sh", &options);
    assert!(output.status.success());
    let report = String::from_utf8_lossy(&output.stdout);
    for file in [
        f.binary(),
        f.ui_binary(),
        f.unit(),
        f.desktop(),
        f.settings(),
        autostart.clone(),
    ] {
        assert!(report.contains(file.to_str().unwrap()), "{report}");
    }
    let upgrade = f.run("install.sh", &options);
    assert!(upgrade.status.success());
    assert!(String::from_utf8_lossy(&upgrade.stdout).contains("Replaced"));
    assert!(!actions.exists());
    let history = ["", "-wal", "-shm", "-journal"]
        .map(|suffix| state.join(format!("history.sqlite3{suffix}")));
    for file in &history {
        fs::write(file, "history").unwrap();
    }
    fs::write(f.settings(), "results=8\n").unwrap();
    fs::write(&fragment, "/other/service").unwrap();
    // A different manager unit, an edited startup file or an unsuccessful
    // stop must leave the installation and user data intact.
    assert!(!f.run("uninstall.sh", &["--purge"]).status.success());
    assert!(
        !fs::read_to_string(&actions)
            .unwrap()
            .contains("disable --now")
    );
    fs::write(&fragment, f.unit().to_str().unwrap()).unwrap();
    fs::write(&actions, "").unwrap();
    let preview = f.run("uninstall.sh", &["--purge", "--dry-run"]);
    assert!(preview.status.success());
    assert!(
        !fs::read_to_string(&actions)
            .unwrap()
            .contains("disable --now")
    );
    fs::write(f.home.join("fail-stop"), "").unwrap();
    assert!(!f.run("uninstall.sh", &["--purge"]).status.success());
    f.assert_installed("v1", "v1-ui");
    assert!(f.settings().exists() && f.unit().exists() && autostart.exists());
    assert!(backup.is_dir() && history.iter().all(|p| p.exists()));
    fs::remove_file(f.home.join("fail-stop")).unwrap();
    fs::write(&actions, "").unwrap();

    let output = f.run("uninstall.sh", &[]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let log = fs::read_to_string(&actions).unwrap();
    assert_eq!(log.matches("--user disable --now lilt.service").count(), 1);
    assert!(log.ends_with("--user daemon-reload\n"));
    let report = String::from_utf8_lossy(&output.stdout);
    for file in [f.binary(), f.ui_binary(), f.unit(), f.desktop(), autostart] {
        assert!(
            !file.exists() && report.contains(file.to_str().unwrap()),
            "{report}"
        );
    }
    assert!(f.settings().exists() && history.iter().all(|p| p.exists()) && backup.is_dir());

    // Purge must work after a normal removal and never sweep unknown files.
    let unrelated = state.join("notes.txt");
    fs::write(&unrelated, "keep").unwrap();
    let output = f.run("uninstall.sh", &["--purge"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report = String::from_utf8_lossy(&output.stdout);
    for file in history.iter().chain([&f.settings(), &backup]) {
        assert!(
            !file.exists() && report.contains(file.to_str().unwrap()),
            "{report}"
        );
    }
    assert_eq!(fs::read_to_string(&unrelated).unwrap(), "keep");
    let again = f.run("uninstall.sh", &["--purge"]);
    assert!(again.status.success());
    assert!(String::from_utf8_lossy(&again.stdout).contains("Nothing to remove"));
    assert_eq!(fs::read_to_string(&actions).unwrap(), log);

    // A single purge command also handles a running, installed service.
    assert!(f.run("install.sh", &options).status.success());
    fs::write(&history[0], "history").unwrap();
    fs::write(&actions, "").unwrap();
    let output = f.run("uninstall.sh", &["--purge"]);
    assert!(output.status.success(), "{output:?}");
    assert!(!f.binary().exists() && !f.ui_binary().exists() && !f.desktop().exists());
    assert!(!f.settings().exists() && !f.unit().exists() && !history[0].exists());
    assert_eq!(fs::read_to_string(&unrelated).unwrap(), "keep");
    assert_eq!(fs::read_to_string(actions).unwrap(), log);
}

#[test]
fn installer_purge_preflights_links_and_edited_files_before_service_changes() {
    let f = Fixture::new("purge-links");
    if fs::metadata(&f.root).unwrap().uid() == 0 {
        return;
    }
    assert!(f.run("install.sh", &["--with-service"]).status.success());
    fs::write(
        f.root.join("fakebin/systemctl"),
        "#!/bin/sh\ntouch \"$HOME/touched\"\n",
    )
    .unwrap();
    let state = f.home.join(".local/state/lilt");
    fs::create_dir_all(&state).unwrap();
    let link = state.join("history.sqlite3");
    std::os::unix::fs::symlink(f.settings(), &link).unwrap();
    assert!(!f.run("uninstall.sh", &["--purge"]).status.success());
    assert!(link.is_symlink() && f.settings().exists());
    fs::remove_file(link).unwrap();
    fs::write(f.unit(), "local changes").unwrap();
    assert!(!f.run("uninstall.sh", &["--purge"]).status.success());
    assert!(!f.home.join("touched").exists());
    f.assert_installed("v1", "v1-ui");
}

#[test]
fn installer_reports_automatic_fallback_and_rejects_an_invalid_explicit_source() {
    let f = Fixture::new("fallback");
    if fs::metadata(&f.root).unwrap().uid() == 0 {
        return;
    }
    let release = f.repo.join("target/release");
    let portable = f.repo.join("target/portable");
    for name in ["lilt", "lilt-ui"] {
        copy(&release.join(name), &portable.join(name));
    }
    fs::write(release.join("lilt"), "malformed").unwrap();
    let output = f.run("install.sh", &["--source", release.to_str().unwrap()]);
    assert!(!output.status.success() && !f.binary().exists());
    let output = f.run("install.sh", &[]);
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("Skipping"));
    assert!(String::from_utf8_lossy(&output.stdout).contains(portable.to_str().unwrap()));
    assert_eq!(
        fs::read(f.binary()).unwrap(),
        fs::read(portable.join("lilt")).unwrap()
    );
}

fn bundle_record(hash: &str, size: u64) -> String {
    let libc = if cfg!(target_env = "musl") {
        "musl"
    } else {
        "glibc"
    };
    format!("# lilt-bundle {}-{libc} {hash} {size}", env::consts::ARCH)
}

#[test]
fn installer_checks_download_before_extracting_from_pipe_or_reviewed_copy() {
    let f = Fixture::new("download");
    if fs::metadata(&f.root).unwrap().uid() == 0 {
        return;
    }
    let curl = f.root.join("fakebin/curl");
    fs::write(
        &curl,
        "#!/bin/sh\necho corrupt > source.tar.gz\necho corrupt > bundle.tar.gz\n",
    )
    .unwrap();
    make_executable(&curl);
    let tar = f.root.join("fakebin/tar");
    fs::write(&tar, "#!/bin/sh\ntouch \"$HOME/extracted\"\n").unwrap();
    make_executable(&tar);
    let reviewed = f.root.join("reviewed-installer");
    let template = fs::read_to_string(f.repo.join("install.sh")).unwrap();
    let injected = template
        .replace("commit=UNSTAMPED", &format!("commit={}", "a".repeat(40)))
        .replace("release=UNSTAMPED", "release=v0.1.0")
        .replace(
            "source_hash=UNSTAMPED",
            &format!("source_hash={}", "0".repeat(64)),
        )
        .replace("digest=UNSTAMPED", &format!("digest={}", "0".repeat(64)))
        .replace("# BUNDLE_PINS", &bundle_record(&"0".repeat(64), 8));
    fs::write(&reviewed, injected).unwrap();
    let tmp = f.root.join("tmp");
    fs::create_dir(&tmp).unwrap();
    for (pipe, from_source) in [(true, false), (false, false), (true, true), (false, true)] {
        let mut bash = Command::new("bash");
        if pipe {
            bash.args(["-s", "--"])
                .stdin(fs::File::open(&reviewed).unwrap());
        } else {
            bash.arg(&reviewed);
        }
        if from_source {
            bash.arg("--from-source");
        }
        // A standalone installer must ignore even a valid checkout in $PWD.
        let output = bash
            .current_dir(&f.repo)
            .env_clear()
            .env("HOME", &f.home)
            .env("TMPDIR", &tmp)
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", f.root.join("fakebin").display()),
            )
            .output()
            .unwrap();
        assert!(!output.status.success(), "{output:?}");
        let archive = if from_source { "source" } else { "bundle" };
        assert!(
            String::from_utf8_lossy(&output.stdout).contains(&format!("{archive}.tar.gz: FAILED")),
            "{output:?}"
        );
        assert!(!f.home.join("extracted").exists() && !f.binary().exists());
        assert_eq!(fs::read_dir(&tmp).unwrap().count(), 0);
    }
}

#[test]
fn installer_migrates_legacy_icons_and_protects_user_files() {
    let f = Fixture::new("icons");
    if fs::metadata(&f.root).unwrap().uid() == 0 {
        return;
    }
    // Recreate the exact pre-icon entry including the executable digests.
    assert!(f.run("install.sh", &[]).status.success());
    let legacy = f
        .desktop_text()
        .split("X-Lilt-Icon-")
        .next()
        .unwrap()
        .replace(
            "Icon=local.lilt.Launcher\nStartupWMClass=Lilt",
            "Icon=system-search-symbolic",
        );
    fs::write(f.desktop(), &legacy).unwrap();
    for size in SIZES {
        fs::remove_file(f.data.join(icon(size))).unwrap();
    }
    let installed = f.data.join(icon(48));
    let other = installed.with_file_name("another-app.png");
    fs::write(&other, "mine").unwrap();
    std::os::unix::fs::symlink(&other, &installed).unwrap();
    assert!(!f.run("install.sh", &[]).status.success());
    fs::remove_file(&installed).unwrap();
    fs::write(&installed, "mine").unwrap();
    assert!(!f.run("install.sh", &[]).status.success());
    assert!(!f.run("uninstall.sh", &["--purge"]).status.success());
    assert_eq!(fs::read_to_string(&installed).unwrap(), "mine");
    fs::remove_file(&installed).unwrap();
    assert_eq!(f.desktop_text(), legacy);

    let cache = f.data.join("icons/hicolor/icon-theme.cache");
    fs::write(&cache, "initial").unwrap();
    let helper = f.root.join("fakebin/gtk-update-icon-cache");
    fs::write(&helper, "#!/bin/sh\necho refresh >> \"$HOME/refresh\"\n").unwrap();
    make_executable(&helper);
    let log = f.home.join("refresh");
    assert!(f.run("install.sh", &["--dry-run"]).status.success());
    assert!(!installed.exists() && !log.exists());
    assert!(f.run("install.sh", &[]).status.success());
    assert!(installed.exists());
    assert!(f.run("install.sh", &["--rollback"]).status.success());
    assert!(!installed.exists());
    assert_eq!(f.desktop_text(), legacy);
    assert_eq!(fs::read_to_string(&log).unwrap().lines().count(), 2);

    assert!(f.run("install.sh", &[]).status.success());
    let original = fs::read(&installed).unwrap();
    let replacement = f.repo.join("packaging").join(icon(48));
    fs::write(&replacement, "new icon").unwrap();
    assert!(f.run("install.sh", &[]).status.success());
    assert_eq!(fs::read_to_string(&installed).unwrap(), "new icon");
    assert!(f.run("install.sh", &["--rollback"]).status.success());
    assert_eq!(fs::read(&installed).unwrap(), original);
    fs::write(&installed, "user edit").unwrap();
    assert!(!f.run("uninstall.sh", &["--purge"]).status.success());
    assert!(f.binary().exists() && f.desktop().exists() && f.settings().exists());
    assert_eq!(fs::read_to_string(&installed).unwrap(), "user edit");
    fs::write(&installed, original).unwrap();
    assert!(f.run("uninstall.sh", &["--purge"]).status.success());
    assert!(!installed.exists());
    assert!(!f.home.join(".local/state/lilt/install-backup").exists());
    assert_eq!(fs::read_to_string(&log).unwrap().lines().count(), 6);
    assert_eq!(fs::read_to_string(&other).unwrap(), "mine");
    assert!(cache.exists());
}

#[test]
fn offline_dispatcher_uninstall() {
    for purge in [false, true] {
        let f = Fixture::new("offline-cli");
        if fs::metadata(&f.root).unwrap().uid() == 0 {
            return;
        }
        let prefix = f.root.join("custom prefix");
        let mut args = vec!["--with-service", "--with-autostart"];
        let (binary, desktop) = if purge {
            args.extend(["--prefix", prefix.to_str().unwrap()]);
            (
                prefix.join("bin/lilt"),
                prefix.join("share/applications/local.lilt.Launcher.desktop"),
            )
        } else {
            (f.binary(), f.desktop())
        };
        let install = f.run("install.sh", &args);
        assert!(
            install.status.success(),
            "{}",
            String::from_utf8_lossy(&install.stderr)
        );
        Fixture::use_dispatcher(&binary, &desktop);
        let ui = binary.with_file_name("lilt-ui");
        let original = fs::read(&ui).unwrap();
        let history = f.home.join(".local/state/lilt/history.sqlite3");
        fs::create_dir_all(history.parent().unwrap()).unwrap();
        fs::write(&history, "keep").unwrap();
        let theme = history.with_file_name("theme");
        fs::write(&theme, "light").unwrap();
        fs::remove_dir_all(&f.repo).unwrap();
        let cli = |args: &[&str]| f.run(binary.to_str().unwrap(), args);
        assert!(!cli(&["--uninstall", "--rollback"]).status.success());
        assert!(!cli(&["--uninstall", "--prefix", "/bogus"]).status.success());
        let preview = cli(&["--uninstall", "--dry-run", "--purge"]);
        assert!(
            preview.status.success(),
            "{}",
            String::from_utf8_lossy(&preview.stderr)
        );
        assert!(String::from_utf8_lossy(&preview.stdout).contains("Would remove"));
        assert!(binary.exists() && ui.exists() && desktop.exists() && history.exists());
        assert_eq!(fs::read_to_string(&theme).unwrap(), "light");
        fs::write(&ui, "edited").unwrap();
        assert!(!cli(&["--uninstall", "--purge"]).status.success());
        assert!(binary.exists() && desktop.exists() && history.exists());
        fs::write(&ui, original).unwrap();
        let remove = if purge {
            cli(&["--uninstall", "--purge"])
        } else {
            cli(&["--uninstall"])
        };
        assert!(
            remove.status.success(),
            "{}",
            String::from_utf8_lossy(&remove.stderr)
        );
        assert!(!binary.exists() && !ui.exists() && !desktop.exists());
        assert!(
            !f.config
                .join("autostart/local.lilt.Launcher.desktop")
                .exists()
        );
        assert_eq!(f.settings().exists(), !purge);
        assert_eq!(history.exists(), !purge);
        assert_eq!(theme.exists(), !purge);
    }
}

#[test]
fn dispatcher_updates_only_verified_snapshots_and_keeps_user_data() {
    let f = Fixture::new("update");
    if fs::metadata(&f.root).unwrap().uid() == 0 {
        return;
    }
    let prefix = f.root.join("custom prefix");
    let binary = prefix.join("bin/lilt");
    let desktop = prefix.join("share/applications/local.lilt.Launcher.desktop");
    let options = [
        "--prefix",
        prefix.to_str().unwrap(),
        "--with-autostart",
        "--with-service",
    ];
    let installed = f.run("install.sh", &options);
    assert!(installed.status.success(), "{installed:?}");
    Fixture::use_dispatcher(&binary, &desktop);
    let original = Fixture::digest(&binary);
    let state = f.home.join(".local/state/lilt");
    fs::create_dir_all(&state).unwrap();
    fs::write(state.join("theme"), "light").unwrap();
    fs::write(state.join("history.sqlite3"), "history").unwrap();
    fs::write(f.settings(), "results=8\n").unwrap();

    // Use a real installer and ELF pair. Only HTTPS is simulated.
    let commit = "a".repeat(40);
    let name = format!("lilt-{commit}");
    let tarball = f.home.join("archive");
    write_binary(&f.repo.join("target/release/lilt"), "v2");
    write_binary(&f.repo.join("target/release/lilt-ui"), "v2-ui");
    fs::rename(f.repo.join("target/release"), f.repo.join("bin")).unwrap();
    fs::rename(&f.repo, f.root.join(&name)).unwrap();
    assert!(
        Command::new("tar")
            .current_dir(&f.root)
            .arg("-czf")
            .arg(&tarball)
            .arg(&name)
            .status()
            .unwrap()
            .success()
    );
    fs::remove_dir_all(f.root.join(&name)).unwrap();

    let curl = f.root.join("fakebin/curl");
    fs::write(
        &curl,
        r#"#!/bin/bash
set -eu
case ${!#} in
    https://kodejeet.github.io/lilt/latest) cp "$HOME/channel" channel ;;
    https://github.com/kodejeet/lilt/releases/download/v0.1.0/lilt-0.1.0-linux-*.tar.gz) cp "$HOME/archive" bundle.tar.gz ;;
    https://github.com/kodejeet/lilt/releases/download/v0.1.0/lilt-0.1.0.tar.gz) cp "$HOME/archive" source.tar.gz ;;
    *) exit 1 ;;
esac
"#,
    )
    .unwrap();
    make_executable(&curl);
    let channel = f.home.join("channel");
    let publish = |hash: &str| {
        let mut contents = String::from("touch \"$HOME/metadata-executed\"\n");
        contents.push_str(&format!(
            "# Lilt update format 1\n# lilt-release v0.1.0 {commit} {hash}\n{}\n",
            bundle_record(hash, fs::metadata(&tarball).unwrap().len())
        ));
        fs::write(&channel, contents).unwrap();
    };
    let cli = |args: &[&str]| f.run(binary.to_str().unwrap(), args);
    for flag in ["--purge", "--uninstall", "--rollback", "--with-service"] {
        assert!(!cli(&["--update", flag]).status.success());
    }
    publish("invalid");
    let malformed = cli(&["--update"]);
    assert!(!malformed.status.success());
    assert!(String::from_utf8_lossy(&malformed.stderr).contains("Invalid Lilt update"));
    publish(&"0".repeat(64));
    let bad = cli(&["--update"]);
    assert!(!bad.status.success());
    assert!(String::from_utf8_lossy(&bad.stdout).contains("bundle.tar.gz: FAILED"));
    let bad = cli(&["--update", "--from-source"]);
    assert!(!bad.status.success());
    assert!(String::from_utf8_lossy(&bad.stdout).contains("source.tar.gz: FAILED"));
    publish(&Fixture::digest(&tarball));
    let valid = fs::read_to_string(&channel).unwrap();
    for malformed in [
        valid.replace("v0.1.0", "../../other"),
        valid.replace("v0.1.0", "v0.1.0;touch$IFS$HOME/metadata-executed"),
        valid.repeat(2),
        format!("{valid}{}\n", bundle_record(&"0".repeat(64), 1)),
    ] {
        fs::write(&channel, malformed).unwrap();
        assert!(!cli(&["--update"]).status.success());
        assert_eq!(Fixture::digest(&binary), original);
        assert!(!f.home.join("metadata-executed").exists());
    }
    fs::write(&channel, valid.replace("# Lilt update format 1", "")).unwrap();
    let old = cli(&["--update"]);
    assert!(old.status.success() && String::from_utf8_lossy(&old.stdout).contains("No compatible"));
    fs::write(&channel, valid).unwrap();
    let preview = cli(&["--update", "--dry-run"]);
    assert!(preview.status.success(), "{preview:?}");
    assert!(String::from_utf8_lossy(&preview.stdout).contains(&commit));
    assert_eq!(Fixture::digest(&binary), original);
    assert!(!state.join("install-backup").exists());

    let update = cli(&["--update"]);
    assert!(update.status.success(), "{update:?}");
    assert!(!f.home.join("metadata-executed").exists());
    assert!(fs::read(&binary).unwrap().ends_with(b"v2"));
    assert!(
        fs::read(binary.with_file_name("lilt-ui"))
            .unwrap()
            .ends_with(b"v2-ui")
    );
    assert!(prefix.join("lib/systemd/user/lilt.service").exists());
    assert!(
        f.config
            .join("autostart/local.lilt.Launcher.desktop")
            .exists()
    );
    assert!(!f.binary().exists());
    assert_eq!(
        Fixture::digest(&state.join("install-backup/binary")),
        original
    );
    assert_eq!(fs::read_to_string(f.settings()).unwrap(), "results=8\n");
    assert_eq!(fs::read_to_string(state.join("theme")).unwrap(), "light");
    assert_eq!(
        fs::read_to_string(state.join("history.sqlite3")).unwrap(),
        "history"
    );
}

#[test]
fn old_icon_sizes_are_owned_backed_up_and_restored() {
    let f = Fixture::new("thirteen-icons");
    if fs::metadata(&f.root).unwrap().uid() == 0 {
        return;
    }
    assert!(f.run("install.sh", &[]).status.success());
    let mut manifest = f
        .desktop_text()
        .split("X-Lilt-Icon-")
        .next()
        .unwrap()
        .to_owned();
    let retired = [22, 36, 72, 192, 512];
    for size in [16, 22, 24, 32, 36, 48, 64, 72, 96, 128, 192, 256, 512] {
        let path = f.data.join(icon(size));
        if retired.contains(&size) {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, "old").unwrap();
        }
        manifest.push_str(&format!(
            "X-Lilt-Icon-{size}-SHA256={}\n",
            Fixture::digest(&path)
        ));
    }
    fs::write(f.desktop(), &manifest).unwrap();
    let big = f.data.join(icon(512));
    fs::write(&big, "modified").unwrap();
    assert!(!f.run("install.sh", &[]).status.success());
    assert_eq!(fs::read_to_string(&big).unwrap(), "modified");
    fs::write(&big, "old").unwrap();
    let preview = f.run("install.sh", &["--dry-run"]);
    assert!(preview.status.success() && big.exists());
    let result = f.run("install.sh", &[]);
    assert!(result.status.success(), "{result:?}");
    let preview_text = String::from_utf8_lossy(&preview.stdout);
    let size = preview_text
        .lines()
        .find(|l| l.contains("Install size"))
        .unwrap();
    assert!(String::from_utf8_lossy(&result.stdout).contains(size));
    assert_eq!(f.desktop_text().matches("X-Lilt-Icon-").count(), 8);
    assert!(retired.iter().all(|&s| !f.data.join(icon(s)).exists()));
    assert!(f.run("install.sh", &["--rollback"]).status.success());
    assert_eq!(f.desktop_text(), manifest);
    assert!(retired.iter().all(|&s| f.data.join(icon(s)).exists()));
    assert!(f.run("uninstall.sh", &["--purge"]).status.success());
    assert!(retired.iter().all(|&s| !f.data.join(icon(s)).exists()));
}

#[test]
fn explicit_source_build_does_not_use_an_existing_binary_pair() {
    let f = Fixture::new("force-build");
    if fs::metadata(&f.root).unwrap().uid() == 0 {
        return;
    }
    fs::create_dir(f.repo.join("src")).unwrap();
    for file in ["Cargo.toml", "Cargo.lock", "build.rs"] {
        fs::write(f.repo.join(file), "").unwrap();
    }
    write_binary(&f.repo.join("target/release/lilt"), "old");
    write_binary(&f.repo.join("target/release/lilt-ui"), "old-ui");
    let fake = f.root.join("fakebin");
    fs::write(
        fake.join("cargo"),
        "#!/bin/sh\necho \"$@\" > \"$HOME/args\"\nexit 1\n",
    )
    .unwrap();
    // The fixture has a private PATH. Rustup toolchains outside /usr/bin
    // must not affect whether the installer reaches the fake Cargo command.
    make_executable(&fake.join("cargo"));
    for tool in ["pkg-config", "rustc"] {
        fs::write(fake.join(tool), "#!/bin/sh\nexit 0\n").unwrap();
        make_executable(&fake.join(tool));
    }
    let dry = f.run("install.sh", &["--from-source", "--dry-run"]);
    assert!(dry.status.success() && String::from_utf8_lossy(&dry.stdout).contains("Would build"));
    assert!(!f.home.join("args").exists());
    assert!(
        !f.run(
            "install.sh",
            &["--from-source", "--source", "target/release"]
        )
        .status
        .success()
    );
    let build = f.run("install.sh", &["--from-source"]);
    assert!(!build.status.success());
    assert!(
        fs::read_to_string(f.home.join("args"))
            .is_ok_and(|args| args.contains("--locked --release --bins")),
        "{build:?}"
    );
    assert!(!f.binary().exists());
}
