use std::{env, fs, path::PathBuf};

// Share ownership, removal and verified download code with the installer.
// Only explicit CLI management commands invoke the embedded shell code.
fn embed_management() {
    let mut script = String::new();
    for block in include_str!("install.sh")
        .split("# BEGIN CLI management\n")
        .skip(1)
    {
        script.push_str(
            block
                .split_once("# END CLI management\n")
                .expect("unterminated CLI management block")
                .0,
        );
    }
    // Replace each packaging input with a literal here-document. The shell
    // still runs the same rendering and byte-for-byte ownership checks.
    for path in [
        "packaging/local.lilt.Launcher.desktop",
        "packaging/autostart/local.lilt.Launcher.desktop",
        "packaging/lilt.service",
    ] {
        println!("cargo:rerun-if-changed={path}");
        let template = fs::read_to_string(path).expect("read management template");
        let input = format!("done < {path}\n");
        assert_eq!(
            script.matches(&input).count(),
            1,
            "missing input for {path}"
        );
        assert!(template.ends_with('\n') && !template.lines().any(|line| line == "LILT_EOF"));
        script = script.replace(&input, &format!("done <<'LILT_EOF'\n{template}LILT_EOF\n"));
    }
    script.push_str("manage_from_cli \"$@\"\n");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    fs::write(out.join("manage.bash"), script).expect("write CLI management script");
}

fn main() {
    println!("cargo:rerun-if-changed=install.sh");
    embed_management();
    println!("cargo:rerun-if-changed=build.rs");
    let profile = std::env::var("PROFILE").unwrap_or_default();
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if profile == "release" && target_os == "linux" {
        if target_env == "gnu" {
            // Both local and baseline builds must pass the installer. Symbol
            // versions still depend on the glibc used by the build host.
            println!("cargo:rustc-link-arg-bins=-Wl,-z,nopack-relative-relocs");
        }
        println!("cargo:rustc-link-arg-bins=-Wl,--gc-sections");
    }
}
