fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=LILT_PORTABLE");
    let profile = std::env::var("PROFILE").unwrap_or_default();
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if profile == "release" && target_os == "linux" {
        if target_env == "gnu" {
            // A portable GNU build must link against an older glibc; disabling
            // DT_RELR alone does not lower symbol versions imported from libm.
            let packing = if std::env::var_os("LILT_PORTABLE").is_some() {
                "nopack-relative-relocs"
            } else {
                "pack-relative-relocs"
            };
            println!("cargo:rustc-link-arg-bins=-Wl,-z,{packing}");
        }
        println!("cargo:rustc-link-arg-bins=-Wl,--gc-sections");
    }
}
