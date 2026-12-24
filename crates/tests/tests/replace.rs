//! Copies and moves on the local file system through the kernel: what they
//! replace stays until the new entry is complete, and what they bring keeps
//! its metadata.

use std::fs;
use std::path::Path;
use std::sync::Arc;

use ext::{CopyOptions, LinkKind, Provider as _};
use runtime::ProgressSink;
use types::{CancelToken, Error, Location};
use vfs_local::{LocalProvider, PROVIDER_ID};

fn provider() -> LocalProvider {
    LocalProvider::native()
}

fn loc(path: &Path) -> Location {
    Location::new(PROVIDER_ID, platform::paths::from_path(path))
}

/// Copies or moves through the kernel, as a job does.
fn bring(from: &Path, to: &Path, moving: bool, cancel: &CancelToken) -> Result<(), Error> {
    let mounts = vfs::Mounts::new();
    mounts.mount(Arc::new(provider()));
    let (from, to) = (loc(from), loc(to));
    let opts = CopyOptions { overwrite: true };
    let (sink, gate) = (ProgressSink::channel().0, runtime::PauseGate::open());
    runtime::block_on(async {
        if moving {
            vfs::move_entry(&mounts, &from, &to, opts, sink, cancel.clone(), &gate).await
        } else {
            vfs::copy(&mounts, &from, &to, opts, sink, cancel.clone(), &gate).await
        }
    })
}

fn names_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("{e}"))
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// A file, a link and a folder each take the place of each of them, and
/// what a link points to is not touched.
#[test]
fn everything_replaces_everything() {
    let kinds = ["file", "link", "folder"];
    for moving in [false, true] {
        for new in kinds {
            for old in kinds {
                if new == "folder" && old == "folder" {
                    continue; // They merge.
                }
                let what = format!("{new} over {old}, moving: {moving}");
                let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
                let elsewhere = dir.path().join("elsewhere");
                fs::write(&elsewhere, b"precious").unwrap_or_else(|e| panic!("{e}"));
                let make = |kind: &str, side: &str| {
                    let path = dir.path().join(side).join("item");
                    fs::create_dir_all(dir.path().join(side)).unwrap_or_else(|e| panic!("{e}"));
                    match kind {
                        "file" => fs::write(&path, side),
                        "link" => {
                            let provider = provider();
                            let (to, at) = (loc(&elsewhere), loc(&path));
                            return runtime::block_on(provider.link(&to, &at, LinkKind::Symbolic))
                                .map(|_| path);
                        }
                        _ => {
                            fs::create_dir(&path).and_then(|()| fs::write(path.join("inner"), side))
                        }
                    }
                    .unwrap_or_else(|e| panic!("{e}"));
                    Ok(path)
                };
                let (Ok(from), Ok(to)) = (make(new, "new"), make(old, "old")) else {
                    continue; // Windows without developer mode has no links.
                };
                bring(&from, &to, moving, &CancelToken::new())
                    .unwrap_or_else(|e| panic!("{what}: {e}"));
                match new {
                    "file" => assert_eq!(fs::read(&to).ok(), Some(b"new".to_vec()), "{what}"),
                    "link" => {
                        assert_eq!(fs::read_link(&to).ok(), Some(elsewhere.clone()), "{what}");
                    }
                    _ => assert_eq!(names_in(&to), ["inner"], "{what}"),
                }
                assert_eq!(
                    fs::read(&elsewhere).ok(),
                    Some(b"precious".to_vec()),
                    "{what}"
                );
                assert_eq!(names_in(&dir.path().join("old")), ["item"], "{what}");
                assert_eq!(
                    names_in(&dir.path().join("new")).is_empty(),
                    moving,
                    "{what}"
                );
            }
        }
    }
}

/// A folder that a cancelled copy was to put in a file's place leaves the
/// file, and nothing beside it.
#[test]
fn a_cancelled_replacement_of_another_kind_changes_nothing() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let (from, side) = (dir.path().join("from"), dir.path().join("side"));
    fs::create_dir_all(&from).unwrap_or_else(|e| panic!("{e}"));
    fs::create_dir_all(&side).unwrap_or_else(|e| panic!("{e}"));
    fs::write(from.join("a"), b"a").unwrap_or_else(|e| panic!("{e}"));
    fs::write(side.join("x"), b"old").unwrap_or_else(|e| panic!("{e}"));
    let cancel = CancelToken::new();
    cancel.cancel();
    let result = bring(&from, &side.join("x"), false, &cancel);
    assert!(matches!(result, Err(Error::Cancelled)), "{result:?}");
    assert_eq!(fs::read(side.join("x")).ok(), Some(b"old".to_vec()));
    assert_eq!(names_in(&side), ["x"]);
}

/// Folders keep their permissions and their time, set once everything is in
/// them; a folder that was there and is merged into keeps its own.
#[cfg(unix)]
#[test]
fn a_copied_tree_keeps_permissions_and_folder_times() {
    use std::os::unix::fs::PermissionsExt as _;
    use std::time::{Duration, SystemTime};
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let at = |name: &str| dir.path().join(name);
    let then = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    let mode = |path: &Path| {
        let meta = fs::metadata(path).unwrap_or_else(|e| panic!("{e}"));
        meta.permissions().mode() & 0o7777
    };
    let set = |path: &Path, mode: u32| {
        fs::set_permissions(path, fs::Permissions::from_mode(mode))
            .unwrap_or_else(|e| panic!("{e}"));
    };
    for (made, bits) in [("tree", 0o750), ("tree/closed", 0o500), ("there", 0o700)] {
        fs::create_dir(at(made)).unwrap_or_else(|e| panic!("{e}"));
        if made == "tree/closed" {
            fs::write(at("tree/closed/run"), b"#!").unwrap_or_else(|e| panic!("{e}"));
            set(&at("tree/closed/run"), 0o755);
        }
        set(&at(made), bits);
    }
    for folder in ["tree/closed", "tree"] {
        fs::File::open(at(folder))
            .and_then(|f| f.set_modified(then))
            .unwrap_or_else(|e| panic!("{e}"));
    }
    bring(&at("tree"), &at("copy"), false, &CancelToken::new()).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(mode(&at("copy")), 0o750);
    assert_eq!(mode(&at("copy/closed")), 0o500);
    assert_eq!(mode(&at("copy/closed/run")), 0o755);
    for folder in ["copy", "copy/closed"] {
        let time = fs::metadata(at(folder)).and_then(|m| m.modified()).ok();
        assert_eq!(time, Some(then), "{folder}");
    }
    bring(&at("tree"), &at("there"), false, &CancelToken::new()).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(mode(&at("there")), 0o700);
    // Otherwise the test's folder cannot be removed.
    for folder in ["tree/closed", "copy/closed", "there/closed"] {
        set(&at(folder), 0o700);
    }
}
