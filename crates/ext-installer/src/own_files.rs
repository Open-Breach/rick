//! What is Rick's in the folder it runs from: the names at the top of
//! Linux's archive that *Install to the standard location* copies
//! (`rick install-rick`, issue 335). Everything else in that folder is
//! left where it is, so the install works from any folder Rick can be
//! started from — a Downloads folder, the home folder — and never copies
//! the place it installs to.
//!
//! The list is explicit, and `cargo xtask bundle` holds its own output
//! against it: a file a later version adds at the top of the bundle stops
//! the bundle (and so tier 1) until it is named here, so nothing Rick
//! ships is dropped by the install without a word. This file has no
//! dependency, so `xtask` includes it as it is.

/// Rick's files at the top of the folder: the binary, its helpers, and
/// the texts the archive carries beside them.
pub const FILES: [&str; 9] = [
    "rick",
    "rick-perms",
    "rick-zfs",
    "third-party.json",
    "LICENSE",
    "README.md",
    "CHANGELOG.md",
    "THIRD-PARTY-LICENSES.md",
    "7-Zip-License.txt",
];

/// Rick's folders at the top: the plugins it ships, the desktop files and
/// icons, the licence texts of what it bundles.
pub const FOLDERS: [&str; 3] = ["plugins", "share", "licenses"];

/// Whether the entry `name` at the top of the folder is Rick's: a file of
/// [`FILES`], a folder of [`FOLDERS`], or a shared library beside the
/// binary (`*.so` or `*.so.<n>`: pdfium, and up to 0.6.2 Rick's own shared
/// libraries and the standard library). A name of the list with the other
/// kind — a folder called `rick` — is not.
#[must_use]
pub fn is_ricks(name: &str, folder: bool) -> bool {
    if folder {
        FOLDERS.contains(&name)
    } else {
        FILES.contains(&name) || name.rsplit('.').next() == Some("so") || name.contains(".so.")
    }
}

#[cfg(test)]
mod tests {
    use super::is_ricks;

    #[test]
    fn the_list_takes_rick_and_leaves_the_rest() {
        for name in [
            "rick",
            "rick-perms",
            "libext.so",
            "libstd-0a1b2c.so",
            "libpdfium.so",
        ] {
            assert!(is_ricks(name, false), "{name}");
        }
        for name in ["plugins", "share", "licenses"] {
            assert!(is_ricks(name, true), "{name}");
        }
        for (name, folder) in [
            (".local", true),
            ("Downloads", true),
            ("rick", true),
            ("plugins", false),
            ("film.iso", false),
            ("notes.txt", false),
            ("solution.sol", false),
        ] {
            assert!(!is_ricks(name, folder), "{name}");
        }
    }
}
