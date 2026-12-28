//! The plugins behind the C interface (specs/plugin-boundary.md).
//!
//! Every plugin exports the same name, so its entry point is behind a feature
//! of its crate, which a build of the workspace leaves off: there several of
//! them go into one binary. The libraries are built apart with it, and into a
//! folder of their own, where they and those of a workspace build, which have
//! the same names, do not replace each other.

use std::env::consts::{DLL_PREFIX, DLL_SUFFIX};
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::Result;

/// The plugins: every `ext-*` crate that is built as a `cdylib`, by its
/// feature `boundary`.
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

/// Builds `crates`, some of [`PLUGINS`] and [`FIXTURES`], of the workspace in
/// the folder `workspace` and gives their libraries, in the same order; with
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
/// When the build fails.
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
    let library = |name: &&str| {
        let stem = name.replace('-', "_");
        dir.join(format!("{DLL_PREFIX}{stem}{DLL_SUFFIX}"))
    };
    Ok(crates.iter().map(library).collect())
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
    // Has cargo put a hash in the name of these libraries too, as it does
    // for every other. Without one, what a run built of a crate with some
    // features takes the place of what another built with others, and cargo
    // does not see that it is no longer there.
    command.env("__CARGO_DEFAULT_LIB_METADATA", "boundary");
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
    fn every_plugin_crate_is_in_the_list() {
        let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let folders = std::fs::read_dir(crates).unwrap_or_else(|e| panic!("{e}"));
        let mut found: Vec<String> = folders
            .filter_map(|entry| {
                let folder = entry.ok()?;
                let name = folder.file_name().to_string_lossy().into_owned();
                let manifest = std::fs::read_to_string(folder.path().join("Cargo.toml")).ok()?;
                let manifest: toml::Table = toml::from_str(&manifest).ok()?;
                let kinds = manifest.get("lib")?.get("crate-type")?.as_array()?;
                let library = kinds.iter().any(|kind| kind.as_str() == Some("cdylib"));
                (name.starts_with("ext-") && library).then_some(name)
            })
            .collect();
        found.sort();
        assert_eq!(found, PLUGINS);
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
}
