//! What an error says to the user, in the language in use.
//!
//! [`types::Error`] and the crates below this one word their errors in
//! English, for the log. [`said`] is the one place that turns such an error
//! into a text for the window: a sentence an extension or an operation wrote
//! stands as it is, and the kernel's own kinds, the system's I/O errors and
//! the reasons of `platform`, `sys` and `vfs` get a message of the kernel's
//! translation files.
//!
//! ```
//! use ext::{i18n, said};
//! use types::{Error, ExtId};
//!
//! i18n::add_bundled("en", "error-permission-denied = permission denied");
//! i18n::add_bundled("de", "error-permission-denied = Zugriff verweigert");
//! i18n::set_language(Some("de"));
//! assert_eq!(said(&Error::PermissionDenied), "Zugriff verweigert");
//! // The extension's own sentence, without its id before it.
//! let error = Error::Extension {
//!     ext: ExtId("preview-sheet"),
//!     source: "die Arbeitsmappe ist verschlüsselt".into(),
//! };
//! assert_eq!(said(&error), "die Arbeitsmappe ist verschlüsselt");
//! // The reasons of `platform`, `sys` and `vfs`, which know no `t!`.
//! i18n::add_bundled("de", "below-no-application = es ist kein Programm angegeben");
//! i18n::add_bundled("de", "below-exited = { $what } ist fehlgeschlagen ({ $status })");
//! assert_eq!(
//!     said(&Error::Unsupported("no application named")),
//!     "es ist kein Programm angegeben",
//! );
//! let error = Error::Io(std::io::Error::other("umount exited with exit status: 32"));
//! assert_eq!(said(&error), "umount ist fehlgeschlagen (exit status: 32)");
//! ```

use std::error::Error as StdError;
use std::io::{self, ErrorKind};

use types::Error;

use crate::i18n::{self, FluentValue};
use crate::t;

/// The reasons `platform`, `sys` and `vfs` give in English, which lie below the
/// `t!` lookup, and the key of the message that says each.
const BELOW: &[(&str, &str)] = &[
    (
        "no clipboard is reachable from this session",
        "below-clipboard-unreachable",
    ),
    (
        "another program keeps the clipboard",
        "below-clipboard-kept",
    ),
    (
        "the program that owns the clipboard does not answer",
        "below-clipboard-silent",
    ),
    (
        "the clipboard names files that are not on this machine",
        "below-clipboard-elsewhere",
    ),
    (
        "the clipboard holds more than Rick reads",
        "below-clipboard-too-much",
    ),
    (
        "the clipboard's file list is not readable",
        "below-clipboard-list-unreadable",
    ),
    (
        "the pasteboard did not take the files",
        "below-clipboard-refused",
    ),
    (
        "no keychain is reachable on this system",
        "below-no-keychain",
    ),
    (
        "the system cannot connect to this kind of share; it takes GVfs with its network backends (the package gvfs-backends, or gvfs-smb and gvfs-nfs)",
        "below-share-no-backend",
    ),
    (
        "the system is connected to the share and shows no folder for it; that takes the FUSE part of GVfs (the package gvfs-fuse)",
        "below-share-no-fuse",
    ),
    (
        "`gio` was not found, and Rick connects to network shares through nothing else; it comes with GLib (the package libglib2.0-bin or glib2)",
        "below-share-no-gio",
    ),
    (
        "this share was not connected by the desktop; the administrator mounted it",
        "below-share-not-ours",
    ),
    ("files on the share are in use", "below-share-in-use"),
    (
        "the host asks for a user name; give one with the address",
        "below-share-user-name",
    ),
    ("the host did not answer in time", "below-share-host-silent"),
    (
        "this system does not connect to network shares",
        "below-share-no-support",
    ),
    (
        "this share cannot be disconnected here",
        "below-share-no-disconnect",
    ),
    (
        "the system could not connect to the share",
        "below-share-not-connected",
    ),
    (
        "the system connected to the share and named no folder for it",
        "below-share-no-folder",
    ),
    (
        "Windows reaches this address through no network client of its own; it takes smb:// on the usual port, dav:// and davs://",
        "below-share-no-client",
    ),
    (
        "Windows gave no answer about the share",
        "below-share-no-answer",
    ),
    ("the volume is no network share", "below-not-a-share"),
    (
        "udisks is not installed: `udisksctl` was not found, and Rick mounts through nothing else",
        "below-no-udisksctl",
    ),
    (
        "udisks is not installed, and Rick mounts drives through nothing else (the package udisks2)",
        "below-no-udisks",
    ),
    ("udisks did not answer in time", "below-udisks-silent"),
    ("this system mounts drives by itself", "below-mounts-itself"),
    (
        "Linux mounts ISO and raw disk images only",
        "below-image-linux",
    ),
    (
        "macOS mounts DMG, ISO and raw disk images only",
        "below-image-macos",
    ),
    (
        "Windows mounts ISO, VHD and VHDX images only",
        "below-image-windows",
    ),
    (
        "udisksctl mount did not name a mount point",
        "below-image-no-mount-point",
    ),
    (
        "hdiutil attach mounted no file system of the image",
        "below-image-no-file-system",
    ),
    (
        "Mount-DiskImage gave the image no drive letter",
        "below-image-no-letter",
    ),
    ("the volume has no drive letter", "below-no-drive-letter"),
    ("no disk utility is installed", "below-no-disk-utility"),
    ("only removable media can be ejected", "below-not-removable"),
    ("cannot trash a filesystem root", "below-trash-root"),
    ("original path is taken", "below-trash-taken"),
    (
        "the trash did not report the new location",
        "below-trash-no-location",
    ),
    (
        "the shell did not recycle the item",
        "below-trash-not-recycled",
    ),
    ("the volume has no Recycle Bin", "below-trash-no-bin"),
    (
        "no terminal emulator found; set $TERMINAL",
        "below-no-terminal",
    ),
    ("no terminal emulator named", "below-terminal-unnamed"),
    ("no application named", "below-no-application"),
    (
        "no application is registered for the file's type or for plain text",
        "below-no-editor-for-type",
    ),
    ("no text editor is registered", "below-no-editor"),
    (
        "the desktop file has no name or Exec line",
        "below-desktop-file-incomplete",
    ),
    ("the Exec line is empty", "below-exec-empty"),
    ("no process started", "below-no-process"),
    (
        "Finder refused to show the Get Info window",
        "below-no-get-info",
    ),
    (
        "the background of this desktop cannot be set",
        "below-no-background",
    ),
    (
        "pkexec is not installed; running a command as the administrator needs polkit",
        "below-no-pkexec",
    ),
    (
        "the privileged helper rick-perms is not installed beside the binary",
        "below-no-helper",
    ),
    (
        "this file system has POSIX or `NFSv4` ACLs, not this kind",
        "below-acl-linux",
    ),
    (
        "this file system has macOS ACLs, not this kind",
        "below-acl-macos",
    ),
    (
        "this file system has NTFS permissions, not this kind",
        "below-acl-windows",
    ),
    (
        "this desktop has no dock Rick knows how to pin to",
        "below-no-dock",
    ),
    (
        "the dock favourite needs the app launcher entry, which is not set up",
        "below-dock-needs-launcher",
    ),
    (
        "Plasma's panels have no task manager",
        "below-no-task-manager",
    ),
    ("gsettings does not have this key", "below-no-gsettings-key"),
    (
        "the default file manager needs the app launcher entry, which is not set up",
        "below-default-needs-launcher",
    ),
    (
        "setting Rick up for all users is not available yet",
        "below-not-for-all-users",
    ),
    (
        "the install location is set up by the installer plugin",
        "below-needs-installer",
    ),
    (
        "this platform has no integration items yet",
        "below-no-integration",
    ),
    ("no provider mounted for this location", "below-no-provider"),
    ("cannot copy a special file", "below-special-file"),
    (
        "the source and the target are the same file",
        "below-same-file",
    ),
    ("the source and the target are the same", "below-same-item"),
    ("the target lies in the folder itself", "below-into-itself"),
    (
        "the source lies in the folder it would replace",
        "below-replaces-its-folder",
    ),
    (
        "something was added or changed while it was moved",
        "below-changed-while-moved",
    ),
    (
        "its copy was removed before the move was done",
        "below-copy-gone",
    ),
    ("the disk lost something meanwhile", "below-disk-lost"),
    ("the file is still being written", "below-still-written"),
];

/// The same for the reasons with something in them: `{}` stands for each part
/// that changes, and the names are the arguments of the message, in order.
const BELOW_WITH: &[(&str, &[&str], &str)] = &[
    (
        "gio could not connect ({})",
        &["status"],
        "below-gio-status",
    ),
    (
        "{} exists and was not written by Rick",
        &["what"],
        "below-not-ricks",
    ),
    (
        "the privileged helper failed ({}): {}",
        &["status", "what"],
        "below-helper-failed",
    ),
    ("{} exited with {}", &["what", "status"], "below-exited"),
];

/// What `error` says to the user: a sentence of an operation, of an
/// extension or of the platform, without the id of the extension or the
/// kind of the error before it, and a message for every other error that has
/// one. An error nothing here knows keeps its own words.
#[must_use]
pub fn said(error: &Error) -> String {
    match error {
        Error::NotFound => t!("error-not-found"),
        Error::PermissionDenied => t!("error-permission-denied"),
        Error::Cancelled => t!("error-cancelled"),
        Error::Unsupported(what) => below(what),
        Error::Io(io) => said_io(io),
        // An extension may wrap an error of the kernel or of the system.
        Error::Extension { source, .. } => {
            said_wrapped(source.as_ref()).unwrap_or_else(|| below(&source.to_string()))
        }
    }
}

/// What an I/O error says to the user: the sentence it was made with, or a
/// message for the kind the system gave.
#[must_use]
pub fn said_io(error: &io::Error) -> String {
    // An error made in Rick carries its sentence; one of the system has its
    // number or its kind alone.
    if let Some(inner) = error.get_ref() {
        return said_wrapped(inner).unwrap_or_else(|| {
            let text = inner.to_string();
            // A copy (`Error::replicate`) carries the words of the kind.
            if text == error.kind().to_string() {
                said_kind(error.kind()).unwrap_or(text)
            } else {
                below(&text)
            }
        });
    }
    said_kind(error.kind()).unwrap_or_else(|| error.to_string())
}

/// What the error inside another one says, when it is one of the kernel or
/// of the system.
fn said_wrapped(inner: &(dyn StdError + Send + Sync + 'static)) -> Option<String> {
    if let Some(inner) = inner.downcast_ref::<Error>() {
        return Some(said(inner));
    }
    inner.downcast_ref::<io::Error>().map(said_io)
}

/// The message for the kind of an I/O error, when there is one.
fn said_kind(kind: ErrorKind) -> Option<String> {
    Some(match kind {
        ErrorKind::NotFound => t!("error-not-found"),
        ErrorKind::PermissionDenied => t!("error-permission-denied"),
        ErrorKind::AlreadyExists => t!("error-already-exists"),
        ErrorKind::DirectoryNotEmpty => t!("error-directory-not-empty"),
        ErrorKind::NotADirectory => t!("error-not-a-directory"),
        ErrorKind::IsADirectory => t!("error-is-a-directory"),
        ErrorKind::ResourceBusy => t!("error-busy"),
        ErrorKind::StorageFull => t!("error-no-space"),
        ErrorKind::QuotaExceeded => t!("error-quota"),
        ErrorKind::ReadOnlyFilesystem => t!("error-read-only"),
        ErrorKind::FileTooLarge => t!("error-file-too-large"),
        ErrorKind::InvalidFilename => t!("error-invalid-name"),
        ErrorKind::CrossesDevices => t!("error-crosses-devices"),
        ErrorKind::ExecutableFileBusy => t!("error-program-runs"),
        ErrorKind::ConnectionRefused => t!("error-connection-refused"),
        ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted | ErrorKind::BrokenPipe => {
            t!("error-connection-lost")
        }
        ErrorKind::NotConnected => t!("error-not-connected"),
        ErrorKind::TimedOut => t!("error-timed-out"),
        ErrorKind::HostUnreachable | ErrorKind::NetworkUnreachable | ErrorKind::NetworkDown => {
            t!("error-unreachable")
        }
        ErrorKind::UnexpectedEof => t!("error-unexpected-end"),
        ErrorKind::OutOfMemory => t!("error-out-of-memory"),
        _ => return None,
    })
}

/// The message for a reason of a crate below this one or for the words of an
/// error that was copied into a text, or `text` itself: a sentence that was
/// translated where it was written, or one only a developer meets.
fn below(text: &str) -> String {
    // The words of a kernel error, with the kind before them.
    for kind in ["I/O error: ", "unsupported: "] {
        if let Some(rest) = text.strip_prefix(kind) {
            return below(rest);
        }
    }
    let plain = [Error::NotFound, Error::PermissionDenied, Error::Cancelled];
    if let Some(error) = plain.iter().find(|error| error.to_string() == text) {
        return said(error);
    }
    if let Some(error) = of_the_system(text) {
        return said_io(&error);
    }
    if let Some((_, key)) = BELOW.iter().find(|(english, _)| *english == text) {
        return t!(key);
    }
    for (english, names, key) in BELOW_WITH {
        if let Some(parts) = parts_of(english, text) {
            let args: Vec<(&str, FluentValue<'_>)> = names
                .iter()
                .zip(parts)
                .map(|(name, part)| (*name, FluentValue::from(part)))
                .collect();
            return i18n::lookup(key, &args);
        }
    }
    text.to_owned()
}

/// The error of the system whose words `text` is, number and all:
/// `Permission denied (os error 13)`, or what this system says for it. A
/// sentence that only ends with such words is none.
fn of_the_system(text: &str) -> Option<io::Error> {
    let (_, number) = text.strip_suffix(')')?.rsplit_once("(os error ")?;
    let error = io::Error::from_raw_os_error(number.parse().ok()?);
    (error.to_string() == text).then_some(error)
}

/// What stands in `text` for each `{}` of `pattern`, when the rest is the
/// same.
fn parts_of<'a>(pattern: &str, text: &'a str) -> Option<Vec<&'a str>> {
    let mut fixed = pattern.split("{}");
    let mut rest = text.strip_prefix(fixed.next()?)?;
    let mut parts = Vec::new();
    while let Some(words) = fixed.next() {
        // The last words end the text, wherever else they stand in it.
        let (part, after) = if fixed.clone().next().is_none() {
            (rest.strip_suffix(words)?, "")
        } else {
            rest.split_once(words)?
        };
        parts.push(part);
        rest = after;
    }
    rest.is_empty().then_some(parts)
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::fs;
    use std::path::Path;

    use super::*;

    #[test]
    fn a_sentence_stands_without_the_kind_before_it() {
        let sentence = || "the disk said no".to_owned();
        for error in [
            Error::Io(io::Error::other(sentence())),
            Error::Unsupported("the disk said no"),
            Error::Extension {
                ext: types::ExtId("demo"),
                source: sentence().into(),
            },
            Error::Extension {
                ext: types::ExtId("demo"),
                source: Box::new(Error::Io(io::Error::other(sentence()))),
            },
            Error::unreachable(sentence()),
        ] {
            assert_eq!(said(&error), sentence(), "{error}");
        }
    }

    #[test]
    fn an_error_of_the_system_has_a_message_by_its_kind() {
        // The key stands for the message: no translation file is loaded.
        let full = io::Error::from(ErrorKind::StorageFull);
        assert_eq!(said(&Error::Io(full)), t!("error-no-space"));
        let unknown = io::Error::from(ErrorKind::Other);
        assert_eq!(said_io(&unknown), unknown.to_string());
    }

    #[test]
    fn a_copied_error_says_what_the_first_one_did() {
        // Two of the system by their numbers, which every system has.
        let number = |kind: ErrorKind| {
            (1..200)
                .find(|n| io::Error::from_raw_os_error(*n).kind() == kind)
                .unwrap_or_else(|| panic!("no number for {kind}"))
        };
        let number_of = |kind| io::Error::from_raw_os_error(number(kind));
        for (error, key) in [
            (
                number_of(ErrorKind::PermissionDenied),
                "error-permission-denied",
            ),
            (number_of(ErrorKind::AlreadyExists), "error-already-exists"),
            (ErrorKind::StorageFull.into(), "error-no-space"),
            (io::Error::other(Error::NotFound), "error-not-found"),
            (
                io::Error::other(io::Error::from(ErrorKind::TimedOut)),
                "error-timed-out",
            ),
        ] {
            let error = Error::Io(error);
            assert_eq!(said(&error), t!(key), "{error:?}");
            // An error in an error has lost its kind with the copy.
            if !matches!(&error, Error::Io(io) if io.kind() == ErrorKind::Other) {
                assert_eq!(said(&error.replicate()), t!(key), "{error:?}");
            }
            let wrapped = Error::Extension {
                ext: types::ExtId("demo"),
                source: Box::new(error),
            };
            assert_eq!(said(&wrapped), t!(key), "{wrapped:?}");
        }
        // The copy of an extension's error has the text alone.
        for (source, key) in [
            (Error::PermissionDenied, "error-permission-denied"),
            (
                Error::Unsupported("no application named"),
                "below-no-application",
            ),
            (
                Error::Io(number_of(ErrorKind::AlreadyExists)),
                "error-already-exists",
            ),
        ] {
            let error = Error::Extension {
                ext: types::ExtId("demo"),
                source: Box::new(source),
            };
            assert_eq!(said(&error.replicate()), t!(key), "{error}");
        }
        // A sentence about such an error keeps all it says.
        let sentence = format!("{}: {}", "/a/b", number_of(ErrorKind::PermissionDenied));
        assert_eq!(said_io(&io::Error::other(sentence.clone())), sentence);
    }

    #[test]
    fn the_parts_of_a_reason_are_found() {
        let parts = |pattern, text| parts_of(pattern, text);
        assert_eq!(
            parts("{} exited with {}", "umount exited with exit status: 32"),
            Some(vec!["umount", "exit status: 32"])
        );
        assert_eq!(
            parts("gio could ({})", "gio could (a (b))"),
            Some(vec!["a (b)"])
        );
        assert_eq!(
            parts("failed ({}): {}", "failed (1): a): b"),
            Some(vec!["1", "a): b"])
        );
        for text in ["gio could", "gio could (1) now", "the gio could (1)"] {
            assert_eq!(parts("gio could ({})", text), None, "{text}");
        }
    }

    /// `text` with `{}` for each `{…}`: a format string and a message are
    /// then the same.
    fn emptied(text: &str) -> String {
        let mut pieces = text.split('{');
        let mut out = pieces.next().unwrap_or_default().to_owned();
        for piece in pieces {
            out.push_str("{}");
            out.push_str(piece.split_once('}').map_or(piece, |(_, after)| after));
        }
        out
    }

    /// Adds what stands between quotes in the Rust files under `folder`,
    /// its lines joined where a backslash ends one.
    fn quoted(folder: &Path, into: &mut BTreeSet<String>) {
        let entries = fs::read_dir(folder).unwrap_or_else(|e| panic!("{}: {e}", folder.display()));
        for path in entries.flatten().map(|entry| entry.path()) {
            if path.is_dir() {
                quoted(&path, into);
            } else if path.extension().is_some_and(|e| e == "rs") {
                let source = fs::read_to_string(&path).unwrap_or_else(|e| panic!("{e}"));
                let mut lines = source.split("\\\n");
                let mut joined = lines.next().unwrap_or_default().to_owned();
                for line in lines {
                    joined.push_str(line.trim_start());
                }
                into.extend(joined.split('"').map(emptied));
            }
        }
    }

    /// A reason that is reworded where it is made would fall back to English
    /// unnoticed.
    #[test]
    fn every_reason_is_still_given_and_has_its_message() {
        let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let mut given = BTreeSet::new();
        for name in ["platform", "sys", "vfs", "vfs-local", "vfs-rick"] {
            quoted(&crates.join(name).join("src"), &mut given);
        }
        let messages = |language: &str| -> BTreeMap<String, String> {
            let file = crates.join(format!("../locales/{language}.ftl"));
            fs::read_to_string(&file)
                .unwrap_or_else(|e| panic!("{}: {e}", file.display()))
                .lines()
                .filter_map(|line| line.split_once(" = "))
                .map(|(key, text)| (key.to_owned(), emptied(text)))
                .collect()
        };
        let (english, german) = (messages("en"), messages("de"));
        let plain = BELOW.iter().copied();
        let with = BELOW_WITH.iter().map(|(text, names, key)| {
            assert_eq!(text.matches("{}").count(), names.len(), "{text}");
            (*text, *key)
        });
        for (text, key) in plain.chain(with) {
            assert!(given.contains(text), "nobody says {text:?} any more");
            assert_eq!(english.get(key).map(String::as_str), Some(text), "{key}");
            assert!(german.get(key).is_some_and(|de| de != text), "{key}");
        }
    }
}
