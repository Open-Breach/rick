//! The check of a bundle's plugins, `.github/scripts/check-plugins.sh`, run
//! here on a bundle with a stand-in for `rick`: one plugin that is refused
//! fails it, whichever it is. It is the only place where the plugins of a
//! bundle are looked at on every platform, so a refused one it lets through
//! ships.
//!
//! The stand-in is a shell script, so the check is not run on Windows.
#![cfg(unix)]

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The plugins of a bundle on Linux: id, name, points.
const PLUGINS: [(&str, &str, &str); 33] = [
    ("action-compare", "Compare", "action"),
    ("action-compress", "Compress and extract", "action"),
    ("action-rename", "Bulk rename", "action"),
    ("action-terminal", "Console", "action"),
    ("git", "Git", "decorator, action"),
    ("installer", "Installer", "provider, decorator, action"),
    ("preview-3d", "3D model preview", "previewer"),
    ("preview-archive", "Archive preview", "previewer"),
    ("preview-data", "Database preview", "previewer"),
    ("preview-ebook", "E-book preview", "previewer"),
    ("preview-font", "Font preview", "previewer"),
    ("preview-heic", "HEIC preview", "previewer"),
    ("preview-hex", "Hex preview", "previewer"),
    ("preview-icons", "Icon preview", "previewer"),
    ("preview-mail", "E-mail preview", "previewer"),
    ("preview-markup", "Markup preview", "previewer"),
    ("preview-media", "Media preview", "previewer"),
    ("preview-notebook", "Notebook preview", "previewer"),
    ("preview-office", "Office preview", "previewer"),
    ("preview-psd", "Photoshop preview", "previewer"),
    ("preview-raw", "Camera RAW preview", "previewer"),
    ("preview-sheet", "Spreadsheet preview", "previewer"),
    ("search-baloo", "Baloo", "search-index"),
    ("search-tracker", "Tracker", "search-index"),
    ("search-walk", "Subdirectory search", "search-index"),
    ("ssh", "SSH", "provider, action"),
    ("svn", "SVN", "decorator, action"),
    ("vfs-archive", "Archives", "provider"),
    ("vfs-azure", "Azure Blob", "provider"),
    ("vfs-gcs", "Google Cloud Storage", "provider"),
    ("vfs-s3", "S3", "provider"),
    ("vfs-trash", "Trash", "provider, decorator, action"),
    ("zfs", "ZFS", "provider, decorator, action"),
];

/// The bundle, whose `rick` prints the file `list` beside it.
fn bundle() -> tempfile::TempDir {
    let bundle = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    for (id, ..) in PLUGINS {
        let dir = bundle.path().join("plugins").join(id);
        fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
        fs::write(dir.join("plugin.toml"), "").unwrap_or_else(|e| panic!("{e}"));
    }
    // Written by a shell: a program this process has open for writing may
    // be open in a child another test starts, and then it does not run.
    let written = Command::new("sh")
        .args([
            "-c",
            "printf '#!/bin/sh\\ncat list\\n' > rick && chmod 755 rick",
        ])
        .current_dir(bundle.path())
        .status()
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(written.success());
    bundle
}

/// Whether the check passes `bundle` when `refused` does not load, and what
/// it printed.
fn check(bundle: &Path, refused: Option<&str>) -> (bool, String) {
    let mut list = String::new();
    for (id, name, points) in PLUGINS {
        let status = if refused == Some(id) {
            "refused: the library exports no entry point"
        } else {
            "loaded"
        };
        writeln!(
            list,
            "{id:<16}  {name:<20}  0.6.2    {points:<27}  {status:<43}  /plugins/{id}"
        )
        .unwrap_or_else(|e| panic!("{e}"));
    }
    fs::write(bundle.join("list"), list).unwrap_or_else(|e| panic!("{e}"));

    let repo: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let output = Command::new("bash")
        .arg(repo.join(".github/scripts/check-plugins.sh"))
        .arg(bundle)
        .env("RUNNER_OS", "Linux")
        .env_remove("RICK_SEVENZIP_DIR")
        .output()
        .unwrap_or_else(|e| panic!("{e}"));
    let printed = String::from_utf8_lossy(&output.stdout).into_owned()
        + &String::from_utf8_lossy(&output.stderr);
    (output.status.success(), printed)
}

#[test]
fn one_refused_plugin_of_a_bundle_fails_the_check() {
    let bundle = bundle();
    let (passed, printed) = check(bundle.path(), None);
    assert!(passed, "{printed}");
    for (id, ..) in PLUGINS {
        let (passed, printed) = check(bundle.path(), Some(id));
        assert!(!passed, "{id} was refused:\n{printed}");
        assert!(
            printed.contains(&format!("{id} plugin not loaded")),
            "{printed}"
        );
    }
}
