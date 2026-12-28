//! The installer's own errors, carried inside [`types::Error::Extension`].

use std::io;

use ext::i18n::number;
use ext::t;
use types::Error;

use crate::ID;

/// Why an install, update or detection stopped. Every message is what the
/// user reads, so each case has its own.
#[derive(Debug, thiserror::Error)]
pub enum InstallError {
    /// The archive holds source code and no compiled executable.
    #[error("{}", t!("installer-error-source"))]
    Source,
    /// The main executable is built for another machine.
    #[error("{}", t!("installer-error-architecture", found = .found.as_str(), running = .running.as_str()))]
    Architecture {
        /// The archive's machine.
        found: String,
        /// The running machine.
        running: String,
    },
    /// The archive's hash is not the expected one.
    #[error("{}", t!("installer-error-checksum", actual = .actual.as_str(), expected = .expected.as_str()))]
    Checksum {
        /// What the user typed.
        expected: String,
        /// What the file hashes to.
        actual: String,
    },
    /// The destination's volume has less room than the archive unpacks to.
    #[error("{}", t!("installer-error-disk-full", at = .at.as_str(), needed = .needed.as_str(), free = .free.as_str()))]
    DiskFull {
        /// Bytes the archive unpacks to, formatted.
        needed: String,
        /// Bytes free, formatted.
        free: String,
        /// The destination.
        at: String,
    },
    /// The disk filled up while writing.
    #[error("{}", t!("installer-error-storage-full"))]
    StorageFull,
    /// The archive cannot be read to the end.
    #[error("{}", t!("installer-error-corrupt", reason = .0.as_str()))]
    Corrupt(String),
    /// The folder Rick is installed from held far more while it was
    /// copied than when it was read: something writes into it.
    #[error("{}", t!("installer-error-folder-grew", folder = .folder.as_str()))]
    FolderGrew {
        /// The folder Rick runs from.
        folder: String,
    },
    /// A command link or desktop entry of another origin is in the way.
    #[error("{}", t!("installer-error-collision", what = .what.as_str(), holder = .holder.as_str(), fix = .fix.as_str()))]
    Collision {
        /// The path in the way.
        what: String,
        /// What is there, in words ([`crate::install::in_the_way`]).
        holder: String,
        /// How to go on: what to tick or untick in the dialog.
        fix: String,
    },
    /// The app runs from the version about to be replaced.
    #[error("{}", t!("installer-error-running", name = .name.as_str()))]
    Running {
        /// The app's name.
        name: String,
    },
    /// The chosen main executable is not in the archive or is not ELF.
    #[error("{}", t!("installer-error-no-main-executable", name = .0.as_str()))]
    NoMainExecutable(String),
    /// A field of the form does not fit.
    #[error("{0}")]
    Invalid(String),
    /// System-wide scope, before the helper exists.
    #[error("{}", t!("installer-error-system-unavailable"))]
    SystemUnavailable,
    /// The plugin runs on Linux only.
    #[error("{}", t!("installer-error-unsupported"))]
    Unsupported,
    /// No record for the app id.
    #[error("{}", t!("installer-error-no-record", name = .0.as_str()))]
    NoRecord(String),
    /// Nothing to revert to.
    #[error("{}", t!("installer-error-no-previous", name = .0.as_str()))]
    NoPrevious(String),
    /// *Run* on an AppImage built for another machine.
    #[error("{}", t!("installer-error-appimage-architecture", found = .found.as_str(), running = .running.as_str()))]
    AppImageArchitecture {
        /// The AppImage's machine.
        found: String,
        /// The running machine.
        running: String,
    },
    /// *Run* on a file that is named like an AppImage and is no program.
    #[error("{}", t!("installer-error-not-a-program"))]
    NotAProgram,
}

/// Wraps the installer's error in the kernel's.
#[must_use]
pub fn err(error: InstallError) -> Error {
    Error::Extension {
        ext: ID,
        source: Box::new(error),
    }
}

/// An error while reading the archive: the archive is the suspect.
// Taken by value so `map_err(io_read)` reads as the other mappers do.
#[allow(clippy::needless_pass_by_value)]
#[must_use]
pub fn io_read(error: io::Error) -> Error {
    match error.kind() {
        io::ErrorKind::NotFound => Error::NotFound,
        io::ErrorKind::PermissionDenied => Error::PermissionDenied,
        _ => err(InstallError::Corrupt(ext::said_io(&error))),
    }
}

/// An error while writing to the destination: the disk is the suspect.
#[must_use]
pub fn io_write(error: io::Error) -> Error {
    match error.kind() {
        io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => err(InstallError::StorageFull),
        io::ErrorKind::PermissionDenied => Error::PermissionDenied,
        _ => Error::Io(error),
    }
}

/// `12.3 MB`, `640 kB`, `12 bytes`.
#[must_use]
pub fn bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["kB", "MB", "GB", "TB", "PB"];
    if n < 1000 {
        return t!("installer-bytes", count = n);
    }
    // A size for a message: the precision loss is fine.
    #[allow(clippy::cast_precision_loss)]
    let mut value = n as f64;
    let mut unit = "";
    for name in UNITS {
        value /= 1000.0;
        unit = name;
        if value < 1000.0 {
            break;
        }
    }
    if value < 10.0 {
        format!("{} {unit}", number(value, 1))
    } else {
        format!("{value:.0} {unit}")
    }
}
