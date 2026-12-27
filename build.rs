fn main() {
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
