//! What an error says to the user, in the language in use.
//!
//! [`types::Error`] and the crates below this one word their errors in
//! English, for the log. [`said`] is the one place that turns such an error
//! into a text for the window: a sentence an extension or an operation wrote
//! stands as it is, and the kernel's own kinds, the system's I/O errors and
//! the reasons of `platform` and `vfs` get a message of the kernel's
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
//! ```

use std::io::{self, ErrorKind};

use types::Error;

use crate::t;

/// The reasons `platform` and `vfs` give in English, which lie below the
/// `t!` lookup, and the key of the message that says each.
const BELOW: &[(&str, &str)] = &[];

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
            if let Some(inner) = source.downcast_ref::<Error>() {
                said(inner)
            } else if let Some(io) = source.downcast_ref::<io::Error>() {
                said_io(io)
            } else {
                below(&source.to_string())
            }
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
        return match inner.downcast_ref::<Error>() {
            Some(inner) => said(inner),
            None => below(&inner.to_string()),
        };
    }
    match error.kind() {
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
        _ => error.to_string(),
    }
}

/// The message for a reason of a crate below this one, or `text` itself: a
/// sentence that was translated where it was written, or one only a
/// developer meets.
fn below(text: &str) -> String {
    match BELOW.iter().find(|(english, _)| *english == text) {
        Some((_, key)) => t!(key),
        None => text.to_owned(),
    }
}

#[cfg(test)]
mod tests {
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
}
