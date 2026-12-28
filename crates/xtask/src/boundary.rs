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

/// The plugins that have moved behind the C interface: the bundle takes
/// their libraries from here. Built by their feature `boundary`.
pub const PLUGINS: [&str; 35] = [
    "ext-action-compare",
    "ext-action-compress",
    "ext-action-rename",
    "ext-action-terminal",
    "ext-git",
    "ext-installer",
    "ext-preview-3d",
    "ext-preview-archive",
    "ext-preview-data",
    "ext-preview-ebook",
    "ext-preview-font",
    "ext-preview-heic",
    "ext-preview-hex",
    "ext-preview-icons",
    "ext-preview-mail",
    "ext-preview-markup",
    "ext-preview-media",
    "ext-preview-notebook",
    "ext-preview-office",
    "ext-preview-psd",
    "ext-preview-raw",
    "ext-preview-sheet",
    "ext-search-baloo",
    "ext-search-spotlight",
    "ext-search-tracker",
    "ext-search-walk",
    "ext-search-windows",
    "ext-ssh",
    "ext-svn",
    "ext-vfs-archive",
    "ext-vfs-azure",
    "ext-vfs-gcs",
    "ext-vfs-s3",
    "ext-vfs-trash",
    "ext-zfs",
];

/// The plugins of the tests, which are built the same way and never shipped.
pub const FIXTURES: [&str; 2] = ["plugin-probe", "plugin-panic"];

/// The kernel libraries such a plugin must not share.
const SHARED: [&str; 3] = ["types", "runtime", "ext"];

/// Builds `crates`, some of [`PLUGINS`] and [`FIXTURES`], of the workspace in the
/// folder `workspace` and gives their libraries, in the same order; with
/// `release` optimised, like the plugins of a release. Of `features`, a list
/// as cargo takes one for the whole workspace, they get their own, each
/// written `<crate>/<feature>`.
///
/// A plugin that links another one is built in a run of its own, before it:
/// cargo gives a crate the features of all it builds together, and with the
/// entry points of both there would be two of one name in the library.
///
/// # Errors
///
/// When the build fails, or a library links what it should have a copy of.
pub fn build(
    workspace: &Path,
    crates: &[&str],
    features: Option<&str>,
    release: bool,
) -> Result<Vec<PathBuf>> {
    let target = std::path::absolute(workspace.join("target").join("boundary"))?;
    for round in rounds(workspace, crates)? {
        run(workspace, &target, &round, features, release)?;
    }
    let dir = target.join(if release { "release" } else { "debug" });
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

/// `crates` as they are built together: none in one run with another that
/// links it, and that other first. Its build leaves a library of the one it
/// links as well, without the entry point, where that one's own goes after.
fn rounds<'a>(workspace: &Path, crates: &[&'a str]) -> Result<Vec<Vec<&'a str>>> {
    let mut left = Vec::new();
    for name in crates {
        let manifest = workspace.join("crates").join(name).join("Cargo.toml");
        let manifest: toml::Table = toml::from_str(&std::fs::read_to_string(manifest)?)?;
        let links = manifest.get("dependencies").and_then(toml::Value::as_table);
        left.push((*name, links.cloned().unwrap_or_default()));
    }
    let mut rounds = Vec::new();
    while !left.is_empty() {
        let linked = |name: &str| left.iter().any(|(_, links)| links.contains_key(name));
        let round: Vec<_> = left
            .iter()
            .map(|one| one.0)
            .filter(|n| !linked(n))
            .collect();
        if round.is_empty() {
            return Err("plugins that link each other".into());
        }
        left.retain(|(name, _)| !round.contains(name));
        rounds.push(round);
    }
    Ok(rounds)
}

/// One run of cargo, which builds `crates` into the folder `target`.
fn run(
    workspace: &Path,
    target: &Path,
    crates: &[&str],
    features: Option<&str>,
    release: bool,
) -> Result<()> {
    let mut command = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
    command
        .current_dir(workspace)
        .args(["build", "--lib", "--target-dir"])
        .arg(target);
    if release {
        command.arg("--release");
    }
    // The feature of each of them. With a crate's name before it, it would
    // go to the dependency of that name where a crate has itself as one, for
    // its tests.
    command.args(["--features", "boundary"]);
    for feature in own_features(crates, features.unwrap_or_default()) {
        command.args(["--features", feature]);
    }
    for name in crates {
        command.args(["-p", name]);
    }
    // Any flags at all take the place of the configured ones; this one
    // says what holds anyway. An encoded list would win over it.
    command
        .env("RUSTFLAGS", "-C rpath=no")
        .env_remove("CARGO_ENCODED_RUSTFLAGS")
        // Has cargo put a hash in the name of these libraries too, as it
        // does for every other. Without one, what a run built of a crate
        // with some features takes the place of what another built with
        // others, and cargo does not see that it is no longer there.
        .env("__CARGO_DEFAULT_LIB_METADATA", "boundary");
    let status = command.status()?;
    if !status.success() {
        return Err(format!("the plugins behind the C interface were not built: {status}").into());
    }
    Ok(())
}

/// Those of `features` that are a feature of one of `crates`; cargo refuses
/// one of a crate it does not build.
fn own_features<'a>(crates: &[&str], features: &'a str) -> Vec<&'a str> {
    let features = features.split([',', ' ']);
    let own = |of: &&str| {
        of.split_once('/')
            .is_some_and(|(name, _)| crates.contains(&name))
    };
    features.filter(own).collect()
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
    let shared = |name: &str| {
        // As the standard library is named, and the kernel's in this build.
        let hashed = name.strip_prefix(DLL_PREFIX);
        let hashed = hashed.and_then(|rest| rest.strip_suffix(DLL_SUFFIX)?.split_once('-'));
        kernel.iter().any(|kernel| kernel == name)
            || hashed.is_some_and(|(name, hash)| {
                (name == "std" || SHARED.contains(&name))
                    && hash.bytes().all(|b| b.is_ascii_hexdigit())
            })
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
    fn a_plugin_gets_its_own_features_only() {
        let workspace = "ext-preview-media/gstreamer,tests/gstreamer screenshots";
        let own = |crates: &[&str]| own_features(crates, workspace);
        assert_eq!(own(&PLUGINS), ["ext-preview-media/gstreamer"]);
        assert_eq!(own(&["ext-preview-hex"]), [""; 0]);
        assert_eq!(own_features(&PLUGINS, ""), [""; 0]);
    }

    #[test]
    fn a_plugin_that_links_another_is_built_before_it() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let rounds =
            |crates: &[&'static str]| rounds(&root, crates).unwrap_or_else(|e| panic!("{e}"));
        let [hex, markup, ebook] = ["ext-preview-hex", "ext-preview-markup", "ext-preview-ebook"];
        assert_eq!(
            rounds(&[hex, markup, ebook]),
            [vec![hex, ebook], vec![markup]]
        );
        assert_eq!(rounds(&[markup, hex]), [[markup, hex]]);
        let all = rounds(&PLUGINS);
        let round = |name| all.iter().position(|round| round.contains(&name));
        assert!(round("ext-action-compress") < round("ext-vfs-archive"));
        let mut all = all.concat();
        all.sort_unstable();
        assert_eq!(all, PLUGINS);
    }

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
        assert!(links(format!("\0{}\0", name("ext-0123456789abcdef"))));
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
