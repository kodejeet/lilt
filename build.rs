fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=LILT_PORTABLE");
    if std::env::var("PROFILE").as_deref() == Ok("release")
        && std::env::var("TARGET").as_deref() == Ok("x86_64-unknown-linux-gnu")
    {
        // A portable build must also link against an older glibc. Disabling
        // DT_RELR alone does not lower symbol versions imported from libm.
        let packing = if std::env::var_os("LILT_PORTABLE").is_some() {
            "nopack-relative-relocs"
        } else {
            "pack-relative-relocs"
        };
        println!("cargo:rustc-link-arg-bins=-Wl,-z,{packing}");
        println!("cargo:rustc-link-arg-bins=-Wl,--gc-sections");
    }
}
