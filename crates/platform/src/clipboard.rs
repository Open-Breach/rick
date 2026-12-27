//! The system clipboard through `arboard`: on Linux the Wayland
//! data-control protocol where the compositor offers it and X11 (directly
//! or through `XWayland`) everywhere else, the pasteboard on macOS, the
//! Win32 clipboard on Windows.
//!
//! On Linux the text lives in the process that owns the selection, not in
//! the display server: a dropped owner's text survives only where a
//! clipboard manager takes it over (`arboard`'s X11 side hands it over on
//! drop, and without a manager it is gone). So Rick keeps one clipboard
//! for as long as it runs and stays the owner of what it copied, until
//! something else is copied (issue 338). Under Wayland `arboard` picks the
//! data-control route by itself when `WAYLAND_DISPLAY` is set and the
//! compositor has the protocol, and falls back to X11 otherwise: Rick
//! detects nothing itself.
//!
//! Files go past `arboard`, which writes one kind of content at a time and
//! has no way to add a type of its own: `set_files` offers the native list
//! and Rick's type together (specs/system-integration.md §5), written by
//! each system's own module with the bytes of [`formats`].

pub(crate) mod formats;

use std::sync::{Mutex, PoisonError};

use types::Error;

use crate::Native;
#[cfg(target_os = "linux")]
use crate::linux::clipboard as system;
#[cfg(target_os = "macos")]
use crate::macos::clipboard as system;
use crate::traits::{Clipboard, ClipboardFiles};
#[cfg(windows)]
use crate::windows::clipboard as system;

/// The one clipboard of the process, made on first use and kept until the
/// process ends. Dropped again only after an error, so that the next call
/// connects afresh.
static CLIPBOARD: Mutex<Option<arboard::Clipboard>> = Mutex::new(None);

/// Runs `f` on the process's clipboard, making it first when there is
/// none.
fn with_clipboard<T>(
    f: impl FnOnce(&mut arboard::Clipboard) -> Result<T, arboard::Error>,
) -> Result<T, arboard::Error> {
    let mut held = CLIPBOARD.lock().unwrap_or_else(PoisonError::into_inner);
    let clipboard = match held.as_mut() {
        Some(clipboard) => clipboard,
        None => held.insert(arboard::Clipboard::new()?),
    };
    let result = f(clipboard);
    if matches!(&result, Err(error) if !matches!(error, arboard::Error::ContentNotAvailable)) {
        *held = None;
    }
    result
}

impl Clipboard for Native {
    fn set_text(&self, text: &str) -> Result<(), Error> {
        with_clipboard(|clipboard| clipboard.set_text(text)).map_err(convert)
    }

    fn text(&self) -> Result<Option<String>, Error> {
        match with_clipboard(arboard::Clipboard::get_text) {
            Ok(text) => Ok(Some(text)),
            Err(arboard::Error::ContentNotAvailable) => Ok(None),
            Err(error) => Err(convert(error)),
        }
    }

    fn set_files(&self, files: &ClipboardFiles) -> Result<(), Error> {
        system::set_files(files)
    }

    fn files(&self) -> Result<Option<ClipboardFiles>, Error> {
        system::files()
    }

    fn holds_files(&self) -> bool {
        system::holds_files()
    }

    fn clear_files(&self) -> Result<(), Error> {
        system::clear_files()
    }
}

fn convert(error: arboard::Error) -> Error {
    match error {
        arboard::Error::ClipboardNotSupported => {
            Error::Unsupported("no clipboard is reachable from this session")
        }
        other => Error::Io(std::io::Error::other(other)),
    }
}
