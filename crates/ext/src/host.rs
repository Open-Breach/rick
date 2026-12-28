//! The services the host lends an extension (specs/plugin-boundary.md §9).
//!
//! An extension reaches the desktop through [`Host`] and through nothing
//! else: the trash, the secrets, Rick's folders, the volumes, starting a
//! program, the terminal and the clipboard's text. The host hands one over
//! with [`Registry::with_host`](crate::Registry::with_host), and an
//! extension takes it from [`Registry::host`](crate::Registry::host) while
//! it registers. A call may wait for the system, so what works in a job
//! makes it on the blocking pool ([`blocking`](crate::blocking)).
//!
//! What asks nothing of the desktop is no service: paths, file system
//! calls, a helper process and the 7-Zip library are the crate `sys`, which
//! an extension links for itself.
//!
//! # Worked example
//!
//! A host that lends the home folder alone. Whatever else an extension
//! asks for, it learns that the host has none.
//!
//! ```
//! use std::path::{Path, PathBuf};
//! use std::sync::Arc;
//!
//! use ext::{Host, Registry};
//! use types::Error;
//!
//! struct HomeOnly;
//!
//! impl Host for HomeOnly {
//!     fn home_dir(&self) -> Result<PathBuf, Error> {
//!         Ok(PathBuf::from("/home/me"))
//!     }
//! }
//!
//! let registry = Registry::with_host(Arc::new(HomeOnly));
//! let host = registry.host().expect("the registry was given one");
//! assert_eq!(host.home_dir().ok(), Some(PathBuf::from("/home/me")));
//! assert!(matches!(
//!     host.trash(Path::new("/home/me/old.txt")),
//!     Err(Error::Unsupported(_))
//! ));
//! ```

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use types::Error;

/// The desktop's services, as the host lends them.
///
/// Every method has a default that answers `Error::Unsupported`: that is
/// what an extension hears of a service the host lacks, and it handles the
/// answer like any other failure.
pub trait Host: Send + Sync {
    /// The directory of `rick.toml` and the extensions' own files. It need
    /// not exist yet.
    ///
    /// # Errors
    ///
    /// `Error::Unsupported` when the host lends none.
    fn config_dir(&self) -> Result<PathBuf, Error> {
        Err(Error::Unsupported("no configuration folder here"))
    }

    /// The user's home directory.
    ///
    /// # Errors
    ///
    /// `Error::Unsupported` when the host lends none.
    fn home_dir(&self) -> Result<PathBuf, Error> {
        Err(Error::Unsupported("no home folder here"))
    }

    /// Every mounted volume.
    ///
    /// # Errors
    ///
    /// `Error::Unsupported` when the host lends none; otherwise the error
    /// from reading the mount table.
    fn volumes(&self) -> Result<Vec<Volume>, Error> {
        Err(Error::Unsupported("no list of volumes here"))
    }

    /// Moves the entry at `path` to the trash.
    ///
    /// # Errors
    ///
    /// `Error::NotFound` when there is no such entry; `Error::Unsupported`
    /// when the host lends no trash or the entry's volume has none;
    /// otherwise the I/O error.
    fn trash(&self, path: &Path) -> Result<TrashedItem, Error> {
        let _ = path;
        Err(NO_TRASH)
    }

    /// Everything in the trash that can be restored. Where the system keeps
    /// the original paths to itself (macOS), that is what Rick trashed, so
    /// [`empty_trash`](Self::empty_trash) may delete more than is listed.
    ///
    /// # Errors
    ///
    /// `Error::Unsupported` when the host lends no trash; otherwise the I/O
    /// error from reading it.
    fn list_trash(&self) -> Result<Vec<TrashedItem>, Error> {
        Err(NO_TRASH)
    }

    /// Puts a trashed entry back at its original path.
    ///
    /// # Errors
    ///
    /// An `AlreadyExists` I/O error when the original path is taken again;
    /// `Error::NotFound` when the item is no longer in the trash;
    /// `Error::Unsupported` when the host lends no trash.
    fn restore_trashed(&self, item: &TrashedItem) -> Result<(), Error> {
        let _ = item;
        Err(NO_TRASH)
    }

    /// Deletes a trashed entry for good.
    ///
    /// # Errors
    ///
    /// `Error::NotFound` when the item is no longer in the trash;
    /// `Error::Unsupported` when the host lends no trash; otherwise the I/O
    /// error.
    fn delete_trashed(&self, item: &TrashedItem) -> Result<(), Error> {
        let _ = item;
        Err(NO_TRASH)
    }

    /// Deletes everything in the trash for good.
    ///
    /// # Errors
    ///
    /// `Error::Unsupported` when the host lends no trash; otherwise the I/O
    /// or platform error.
    fn empty_trash(&self) -> Result<(), Error> {
        Err(NO_TRASH)
    }

    /// The secret stored under `key` in the system's keychain, or `None`
    /// when there is none. A connection's keys are those of
    /// [`secret_key`](crate::secret_key).
    ///
    /// # Errors
    ///
    /// `Error::Unsupported` when no keychain is reachable; otherwise the
    /// platform error.
    fn get_secret(&self, key: &str) -> Result<Option<String>, Error> {
        let _ = key;
        Err(NO_KEYCHAIN)
    }

    /// Stores `secret` under `key`, replacing what was there.
    ///
    /// # Errors
    ///
    /// `Error::Unsupported` when no keychain is reachable; otherwise the
    /// platform error.
    fn store_secret(&self, key: &str, secret: &str) -> Result<(), Error> {
        let _ = (key, secret);
        Err(NO_KEYCHAIN)
    }

    /// Forgets the secret under `key`; a key without a secret is fine.
    ///
    /// # Errors
    ///
    /// `Error::Unsupported` when no keychain is reachable; otherwise the
    /// platform error.
    fn remove_secret(&self, key: &str) -> Result<(), Error> {
        let _ = key;
        Err(NO_KEYCHAIN)
    }

    /// Starts `program` with `args`, detached from Rick and with `dir` as
    /// its working directory, and returns at once.
    ///
    /// # Errors
    ///
    /// `Error::Unsupported` when the host starts no programs; otherwise the
    /// I/O error from starting it.
    fn run_detached(&self, program: &Path, args: &[OsString], dir: &Path) -> Result<(), Error> {
        let _ = (program, args, dir);
        Err(Error::Unsupported("no programs are started here"))
    }

    /// Runs `program` with `args` as the administrator, through the
    /// system's own prompt, and waits for it to end. On Windows an elevated
    /// process shares no pipes with this one, so `--output <file>` is
    /// appended to the arguments there and what the program writes to that
    /// file comes back as its standard output: a program run this way must
    /// honour that flag.
    ///
    /// # Errors
    ///
    /// `Error::Unsupported` when there is no prompt here;
    /// `Error::PermissionDenied` when the user dismissed it or is not
    /// allowed; otherwise the error from starting the program.
    fn run_elevated(&self, program: &Path, args: &[OsString]) -> Result<ElevatedOutput, Error> {
        let _ = (program, args);
        Err(Error::Unsupported("no administrator prompt here"))
    }

    /// Opens a window of the user's terminal in `dir`, running `command` in
    /// it when one is given and the user's shell otherwise.
    ///
    /// # Errors
    ///
    /// `Error::Unsupported` when no terminal is found; otherwise the error
    /// from starting it.
    fn open_terminal(&self, dir: &Path, command: Option<&[String]>) -> Result<(), Error> {
        let _ = (dir, command);
        Err(Error::Unsupported("no terminal here"))
    }

    /// The clipboard's text, `None` when it holds none.
    ///
    /// # Errors
    ///
    /// `Error::Unsupported` when no clipboard is reachable; otherwise the
    /// platform error.
    fn clipboard_text(&self) -> Result<Option<String>, Error> {
        Err(Error::Unsupported("no clipboard here"))
    }
}

/// What a host without a trash answers.
const NO_TRASH: Error = Error::Unsupported("no trash here");
/// What a host without a keychain answers.
const NO_KEYCHAIN: Error = Error::Unsupported("no keychain here");

/// A mounted volume, as far as an extension has asked about one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Volume {
    /// Where it is mounted: a mount point, or a drive root such as `C:\`.
    pub mount_point: PathBuf,
    /// Free bytes available to the user, when the system reports them.
    pub free: Option<u64>,
    /// Whether it is the mount of a running `AppImage`, there only while
    /// that application runs.
    pub app_image: bool,
}

/// An entry in the trash, with enough to put it back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrashedItem {
    /// Where the entry was before it was trashed.
    pub original: PathBuf,
    /// Where the trash keeps it now.
    pub trashed: PathBuf,
    /// When it was trashed.
    pub deleted_at: SystemTime,
}

/// What a command run elevated produced.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ElevatedOutput {
    /// The exit code, when the process ended by itself.
    pub code: Option<i32>,
    /// What it wrote to standard output.
    pub stdout: Vec<u8>,
    /// What it wrote to standard error.
    pub stderr: Vec<u8>,
}

impl ElevatedOutput {
    /// Whether the command ended with exit code 0.
    #[must_use]
    pub fn success(&self) -> bool {
        self.code == Some(0)
    }
}

/// A file-type filter for a file dialogue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DialogFilter {
    /// What the user sees, e.g. `"Images"`.
    pub name: &'static str,
    /// Extensions without the dot, e.g. `&["png", "jpg"]`.
    pub extensions: &'static [&'static str],
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A host that lends nothing.
    struct Bare;

    impl Host for Bare {}

    /// specs/plugin-boundary.md §9: a service the host lacks answers *not
    /// supported*, each of them.
    #[test]
    fn a_service_the_host_lacks_answers_not_supported() {
        let item = TrashedItem {
            original: PathBuf::from("a"),
            trashed: PathBuf::from("b"),
            deleted_at: SystemTime::UNIX_EPOCH,
        };
        let path = Path::new("a");
        let answers = [
            ("config_dir", Bare.config_dir().map(drop)),
            ("home_dir", Bare.home_dir().map(drop)),
            ("volumes", Bare.volumes().map(drop)),
            ("trash", Bare.trash(path).map(drop)),
            ("list_trash", Bare.list_trash().map(drop)),
            ("restore_trashed", Bare.restore_trashed(&item)),
            ("delete_trashed", Bare.delete_trashed(&item)),
            ("empty_trash", Bare.empty_trash()),
            ("get_secret", Bare.get_secret("k").map(drop)),
            ("store_secret", Bare.store_secret("k", "s")),
            ("remove_secret", Bare.remove_secret("k")),
            ("run_detached", Bare.run_detached(path, &[], path)),
            ("run_elevated", Bare.run_elevated(path, &[]).map(drop)),
            ("open_terminal", Bare.open_terminal(path, None)),
            ("clipboard_text", Bare.clipboard_text().map(drop)),
        ];
        for (service, answer) in answers {
            assert!(
                matches!(answer, Err(Error::Unsupported(_))),
                "{service}: {answer:?}"
            );
        }
    }
}
