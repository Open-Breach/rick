//! Links the Windows import library the vendored unrar sources need, as the
//! build script of `ext-preview-archive` does and explains. In the build of
//! the whole workspace another crate brings it along; in the one of the
//! plugins behind the C interface, where this crate's library is built for
//! the archive preview, none does. This is build configuration, not a
//! `cfg(target_os)` in code.

fn main() {
    // The build script's only channel to cargo is stdout.
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rustc-link-lib=advapi32");
    }
}
