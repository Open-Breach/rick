//! The plugins behind the C interface (specs/plugin-boundary.md).
//!
//! Such a plugin carries its own copy of the standard library and of the
//! kernel crates, so it is built apart from the workspace: without the flag
//! that has every library of a workspace build share them
//! (`.cargo/config.toml`), and into a folder of its own, where the kernel
//! crates of this build do not replace those of the other.

use std::env::consts::{DLL_PREFIX, DLL_SUFFIX};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::Result;

/// The crates that can be built behind the C interface, by their feature
/// `boundary`.
pub const CRATES: [&str; 2] = ["ext-preview-hex", "plugin-probe"];

/// The kernel libraries such a plugin must not share.
const SHARED: [&str; 3] = ["types", "runtime", "ext"];

/// How to build.
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Optimised, like the plugins of a release.
    pub release: bool,
    /// The workspace, when it is not the one in the current folder.
    pub workspace: Option<PathBuf>,
    /// Where the build goes; `boundary` in the target folder of the
    /// workspace otherwise.
    pub target_dir: Option<PathBuf>,
    /// Variables the crates read while they are built.
    pub env: Vec<(OsString, OsString)>,
    /// Another toolchain, by its name in rustup.
    pub toolchain: Option<String>,
}

/// Builds the plugins of `crates`, some of [`CRATES`], and gives their
/// libraries, in the same order.
///
/// # Errors
///
/// When the build fails, or a library links what it should have a copy of.
pub fn build(crates: &[&str], options: &Options) -> Result<Vec<PathBuf>> {
    let mut command = match &options.toolchain {
        Some(toolchain) => {
            let mut command = Command::new("rustup");
            command.args(["run", toolchain, "cargo"]);
            // Those of the toolchain this runs under.
            command.env_remove("CARGO").env_remove("RUSTC");
            command
        }
        None => Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into())),
    };
    let workspace = options.workspace.clone().unwrap_or_default();
    let target = options
        .target_dir
        .clone()
        .unwrap_or_else(|| workspace.join("target").join("boundary"));
    let target = std::path::absolute(target)?;
    if options.workspace.is_some() {
        command.current_dir(&workspace);
    }
    command
        .args(["build", "--lib", "--target-dir"])
        .arg(&target);
    if options.release {
        command.arg("--release");
    }
    for name in crates {
        command.args(["-p", name]);
        command.args(["--features", &format!("{name}/boundary")]);
    }
    // Any flags at all take the place of the configured ones; this one
    // says what holds anyway. An encoded list would win over it.
    command
        .env("RUSTFLAGS", "-C rpath=no")
        .env_remove("CARGO_ENCODED_RUSTFLAGS")
        .envs(options.env.iter().cloned());
    let status = command.status()?;
    if !status.success() {
        return Err(format!("the plugins behind the C interface were not built: {status}").into());
    }
    let dir = target.join(if options.release { "release" } else { "debug" });
    crates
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
    let named = |name: &str| {
        // As the loader reads it: a name of its own, or the end of a path.
        let mut found = bytes.windows(name.len() + 1);
        found.any(|w| matches!(w[0], 0 | b'/') && &w[1..] == name.as_bytes())
    };
    let kernel = SHARED.map(|name| format!("{DLL_PREFIX}{name}{DLL_SUFFIX}"));
    let std = format!("{DLL_PREFIX}std-");
    match kernel.iter().chain([&std]).find(|name| named(name)) {
        None => Ok(()),
        Some(name) => Err(format!("{} links {name}", library.display()).into()),
    }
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
        assert!(!links(format!("\0my{}\0", name("ext"))));
        assert!(!links(format!("\0{}\0", name("ext_preview_hex"))));
    }
}
