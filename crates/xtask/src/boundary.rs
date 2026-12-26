//! The plugins behind the C interface (specs/plugin-boundary.md).
//!
//! Such a plugin carries its own copy of the standard library and of the
//! kernel crates, so it is built apart from the workspace: without the flag
//! that has every library of a workspace build share them
//! (`.cargo/config.toml`), and into a folder of its own, where the kernel
//! crates of this build do not replace those of the other.

use std::env::consts::{DLL_PREFIX, DLL_SUFFIX};
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::Result;

/// The crates that can be built behind the C interface, by their feature
/// `boundary`.
pub const CRATES: [&str; 2] = ["ext-preview-hex", "plugin-probe"];

/// The kernel libraries such a plugin must not share.
const SHARED: [&str; 3] = ["types", "runtime", "ext"];

/// Builds [`CRATES`] of the workspace in the folder `workspace` and gives
/// their libraries, in the same order; with `release` optimised, like the
/// plugins of a release.
///
/// # Errors
///
/// When the build fails, or a library links what it should have a copy of.
pub fn build(workspace: &Path, release: bool) -> Result<Vec<PathBuf>> {
    let mut command = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
    let target = std::path::absolute(workspace.join("target").join("boundary"))?;
    command
        .current_dir(workspace)
        .args(["build", "--lib", "--target-dir"])
        .arg(&target);
    if release {
        command.arg("--release");
    }
    for name in CRATES {
        command.args(["-p", name]);
        command.args(["--features", &format!("{name}/boundary")]);
    }
    // Any flags at all take the place of the configured ones; this one
    // says what holds anyway. An encoded list would win over it.
    command
        .env("RUSTFLAGS", "-C rpath=no")
        .env_remove("CARGO_ENCODED_RUSTFLAGS");
    let status = command.status()?;
    if !status.success() {
        return Err(format!("the plugins behind the C interface were not built: {status}").into());
    }
    let dir = target.join(if release { "release" } else { "debug" });
    CRATES
        .iter()
        .map(|name| {
            let file = format!("{DLL_PREFIX}{}{DLL_SUFFIX}", name.replace('-', "_"));
            let library = dir.join(file);
            stands_alone(&library)?;
            Ok(library)
        })
        .collect()
}

/// Checks that `library` links none of the libraries the binary shares with
/// the plugins of the other kind. Loading it would not show that: Rick has
/// them loaded.
fn stands_alone(library: &Path) -> Result<()> {
    let bytes = std::fs::read(library)?;
    match shared_in(&bytes) {
        None => Ok(()),
        Some(name) => Err(format!("{} links {name}", library.display()).into()),
    }
}

/// The first shared library `bytes` name, as the loader reads a name: from
/// its start or the end of a path to a zero. The whole of it, since the
/// symbols of macOS have the paths of the static libraries that were linked
/// in, `…/libstd-<hash>.rlib(…)`.
fn shared_in(bytes: &[u8]) -> Option<String> {
    let kernel = SHARED.map(|name| format!("{DLL_PREFIX}{name}{DLL_SUFFIX}"));
    let std = format!("{DLL_PREFIX}std-");
    let shared = |name: &str| {
        let hash = name.strip_prefix(&std);
        let hash = hash.and_then(|rest| rest.strip_suffix(DLL_SUFFIX));
        kernel.iter().any(|kernel| kernel == name)
            || hash.is_some_and(|hash| hash.bytes().all(|b| b.is_ascii_hexdigit()))
    };
    let names = bytes.split(|b| matches!(b, 0 | b'/'));
    names
        .filter_map(|name| std::str::from_utf8(name).ok())
        .find(|name| shared(name))
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_library_that_links_a_shared_one_is_found() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let file = dir.path().join("plugin");
        let links = |bytes: String| {
            std::fs::write(&file, bytes).unwrap_or_else(|e| panic!("{e}"));
            stands_alone(&file).is_err()
        };
        let name = |name: &str| format!("{DLL_PREFIX}{name}{DLL_SUFFIX}");
        assert!(links(format!("\0{}\0", name("ext"))));
        assert!(links(format!("\0@rpath/{}\0", name("types"))));
        assert!(links(format!("\0{}\0", name("std-0123456789abcdef"))));
        assert!(links(format!(
            "\0@rpath/{}\0",
            name("std-0123456789abcdef")
        )));
        assert!(!links(
            "\0/lib/libstd-0123456789abcdef.rlib(std.o)\0".into()
        ));
        assert!(!links(format!("\0my{}\0", name("ext"))));
        assert!(!links(format!("\0{}\0", name("ext_preview_hex"))));
    }
}
