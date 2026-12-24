//! Files on the Linux clipboard: through the Wayland data-control protocol
//! where the compositor has it, and on X11 (directly or through `XWayland`)
//! everywhere else — the choice `arboard` makes for the text.
//!
//! What a clipboard offers is asked in the background and kept for a
//! moment ([`holds_files`]), so a menu that is drawn many times a second
//! looks a few times a second at most, and only while it is drawn. The
//! contents come from the program that owns the clipboard, at its pace:
//! reading them has a deadline and a bound.

use std::io::Read;
use std::os::fd::AsFd;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use types::Error;
use wl_clipboard_rs::{copy, paste};

use super::clipboard_x11 as x11;
use crate::clipboard::formats;
use crate::traits::ClipboardFiles;

/// How long the owner may stay silent before Rick gives up on it.
pub(super) const SILENCE: Duration = Duration::from_secs(4);
/// How long an answer to "what does it offer" is good for.
const FRESH: Duration = Duration::from_millis(250);
/// How long a menu waits for that answer; later it is taken as a yes.
const PATIENCE: Duration = Duration::from_millis(50);

/// The error of an owner that does not answer.
pub(super) fn silent() -> Error {
    Error::Io(std::io::Error::new(
        std::io::ErrorKind::TimedOut,
        "the program that owns the clipboard does not answer",
    ))
}

pub(super) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Waits until `fd` can be read, for as long as the owner may be silent
/// and not past `deadline`; `false` when the time is up.
pub(super) fn readable(fd: impl AsFd, deadline: Instant) -> Result<bool, Error> {
    let until = deadline.min(Instant::now() + SILENCE);
    loop {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(false);
        }
        let timeout = Timespec::try_from(left).ok();
        match poll(&mut [PollFd::new(&fd, PollFlags::IN)], timeout.as_ref()) {
            Ok(0) | Err(rustix::io::Errno::INTR) => {}
            Ok(_) => return Ok(true),
            Err(error) => return Err(Error::Io(error.into())),
        }
    }
}

/// What the last look found.
#[derive(Default)]
struct Look {
    /// The answer and when it came.
    found: Option<(bool, Instant)>,
    /// A look is on its way.
    running: bool,
}

static LOOK: Mutex<Look> = Mutex::new(Look {
    found: None,
    running: false,
});
static LOOKED: Condvar = Condvar::new();

/// Whether the clipboard may hold files. Looks on a thread of its own when
/// the last answer is old, and waits a moment for it; as long as it is not
/// known, the answer is yes: the paste will tell.
pub(crate) fn holds_files() -> bool {
    let mut look = lock(&LOOK);
    if let Some((holds, at)) = look.found
        && at.elapsed() < FRESH
    {
        return holds;
    }
    if look.running {
        return true;
    }
    look.running = true;
    look.found = None;
    let spawned = std::thread::Builder::new()
        .name("clipboard look".to_owned())
        .spawn(|| {
            let holds = types().is_ok_and(|types| formats::names_files(&types));
            let mut look = lock(&LOOK);
            look.running = false;
            look.found = Some((holds, Instant::now()));
            drop(look);
            LOOKED.notify_all();
        });
    if let Err(error) = spawned {
        tracing::warn!(%error, "no thread to look at the clipboard with");
        look.running = false;
        return true;
    }
    let (look, _) = LOOKED
        .wait_timeout_while(look, PATIENCE, |look| look.running)
        .unwrap_or_else(PoisonError::into_inner);
    look.found.is_none_or(|(holds, _)| holds)
}

/// Forgets the last look: Rick itself changed the clipboard.
fn forget() {
    lock(&LOOK).found = None;
}

/// The types on offer, whichever way the clipboard is reached.
fn types() -> Result<Vec<String>, Error> {
    match wayland::types() {
        Some(types) => types,
        None => x11::Reader::connect()?.types(),
    }
}

pub(crate) fn files() -> Result<Option<ClipboardFiles>, Error> {
    if let Some(types) = wayland::types() {
        return formats::read_linux(&types?, wayland::fetch);
    }
    let mut reader = x11::Reader::connect()?;
    let types = reader.types()?;
    formats::read_linux(&types, |name| reader.fetch(name))
}

pub(crate) fn set_files(files: &ClipboardFiles) -> Result<(), Error> {
    let contents = formats::encode_linux(files);
    let result = match wayland::set(&contents) {
        Some(result) => result,
        None => x11::set(contents),
    };
    forget();
    result
}

pub(crate) fn clear_files() -> Result<(), Error> {
    let result = wayland::clear().and_then(|()| x11::clear());
    forget();
    result
}

/// The data-control half. `None` where the session is not Wayland or the
/// compositor lacks the protocol, and X11 is asked instead.
mod wayland {
    use super::{
        Error, Instant, Mutex, Read, SILENCE, copy, formats, lock, paste, readable, silent,
    };

    /// Rick's own type as this process last wrote it, to know its own
    /// contents by; under Wayland nobody says whose they are.
    static WRITTEN: Mutex<Option<Vec<u8>>> = Mutex::new(None);

    /// The longest a whole transfer may take.
    const TRANSFER: std::time::Duration = std::time::Duration::from_secs(15);

    fn session() -> bool {
        std::env::var_os("WAYLAND_DISPLAY").is_some_and(|name| !name.is_empty())
    }

    fn failed(error: impl std::error::Error + Send + Sync + 'static) -> Error {
        Error::Io(std::io::Error::other(error))
    }

    /// The types on offer. The compositor knows them; the owner of the
    /// clipboard is not asked.
    pub(super) fn types() -> Option<Result<Vec<String>, Error>> {
        if !session() {
            return None;
        }
        match paste::get_mime_types_ordered(paste::ClipboardType::Regular, paste::Seat::Unspecified)
        {
            Ok(types) => Some(Ok(types)),
            Err(paste::Error::ClipboardEmpty | paste::Error::NoMimeType) => Some(Ok(Vec::new())),
            Err(
                error @ (paste::Error::MissingProtocol { .. }
                | paste::Error::SocketOpenError(_)
                | paste::Error::WaylandConnection(_)
                | paste::Error::NoSeats),
            ) => {
                tracing::debug!(%error, "no data control; the X11 clipboard");
                None
            }
            Err(error) => Some(Err(failed(error))),
        }
    }

    /// One type's bytes, `None` when it is not on offer any more.
    pub(super) fn fetch(name: &str) -> Result<Option<Vec<u8>>, Error> {
        let mut pipe = match paste::get_contents(
            paste::ClipboardType::Regular,
            paste::Seat::Unspecified,
            paste::MimeType::Specific(name),
        ) {
            Ok((pipe, _)) => pipe,
            Err(paste::Error::ClipboardEmpty | paste::Error::NoMimeType) => return Ok(None),
            Err(error) => return Err(failed(error)),
        };
        let deadline = Instant::now() + TRANSFER.max(SILENCE);
        let mut out = Vec::new();
        let mut chunk = vec![0; 64 * 1024];
        loop {
            if !readable(&pipe, deadline)? {
                return Err(silent());
            }
            match pipe.read(&mut chunk) {
                Ok(0) => return Ok(Some(out)),
                Ok(n) => out.extend_from_slice(&chunk[..n]),
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                Err(error) => return Err(Error::Io(error)),
            }
            if out.len() > formats::LIMIT {
                return Err(formats::too_large());
            }
        }
    }

    /// Offers every format in one source, served by a thread that ends
    /// when something else is copied.
    pub(super) fn set(contents: &[(&'static str, Vec<u8>)]) -> Option<Result<(), Error>> {
        if !session() {
            return None;
        }
        let sources = contents
            .iter()
            .map(|(name, bytes)| copy::MimeSource {
                source: copy::Source::Bytes(bytes.clone().into_boxed_slice()),
                mime_type: copy::MimeType::Specific((*name).to_owned()),
            })
            .collect();
        let mut options = copy::Options::new();
        // Every type is named above; `text/uri-list` is not plain text.
        options.omit_additional_text_mime_types(true);
        match options.copy_multi(sources) {
            Ok(()) => {
                *lock(&WRITTEN) = contents
                    .iter()
                    .find(|(name, _)| *name == formats::RICK)
                    .map(|(_, bytes)| bytes.clone());
                Some(Ok(()))
            }
            Err(
                copy::Error::MissingProtocol { .. }
                | copy::Error::SocketOpenError(_)
                | copy::Error::WaylandConnection(_)
                | copy::Error::NoSeats,
            ) => None,
            Err(error) => Some(Err(failed(error))),
        }
    }

    /// Empties the clipboard if it still offers what [`set`] wrote.
    pub(super) fn clear() -> Result<(), Error> {
        let Some(written) = lock(&WRITTEN).take() else {
            return Ok(());
        };
        let Some(types) = types() else {
            return Ok(());
        };
        if types?.iter().any(|name| name == formats::RICK)
            && fetch(formats::RICK)?.is_some_and(|bytes| bytes == written)
        {
            copy::clear(copy::ClipboardType::Regular, copy::Seat::All).map_err(failed)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    use types::VPath;

    use crate::Native;
    use crate::traits::{Clipboard as _, ClipboardEntry, ClipboardFiles};

    /// Waits for the look at the clipboard to say `holds`.
    fn until_it_holds(holds: bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Native.holds_files() != holds {
            assert!(Instant::now() < deadline, "never {holds}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Against the real clipboard, when a display is there (`xvfb-run`, or
    /// a headless Wayland compositor): a short list and one that needs many
    /// pieces go out and come back, Rick's own contents are cleared, and
    /// what another owner put there is not. The texts, which `arboard`
    /// owns, stand for that other owner.
    #[test]
    fn files_go_through_the_display_s_clipboard() {
        if std::env::var_os("DISPLAY").is_none() && std::env::var_os("WAYLAND_DISPLAY").is_none() {
            return;
        }
        let list = |count: usize| {
            let paths: Vec<PathBuf> = (0..count)
                .map(|n| PathBuf::from(format!("/tmp/a folder/file {n}.txt")))
                .collect();
            ClipboardFiles {
                cut: true,
                entries: paths
                    .iter()
                    .map(|path| ClipboardEntry {
                        provider: "local".to_owned(),
                        path: VPath::from_os_str(path.as_os_str()),
                    })
                    .collect(),
                text: format!("{count} paths"),
                paths,
            }
        };
        for count in [2, 30_000] {
            let files = list(count);
            Native.set_files(&files).unwrap_or_else(|e| panic!("{e}"));
            assert!(Native.holds_files());
            let read = Native.files().unwrap_or_else(|e| panic!("{e}"));
            let read = read.unwrap_or_default();
            assert!(read.cut);
            assert!(read.entries == files.entries, "{count} entries");
            assert_eq!(Native.text().ok().flatten(), Some(files.text));
        }
        // What only knows the native list gets the same files.
        let types = super::types().unwrap_or_else(|e| panic!("{e}"));
        assert!(
            types.iter().any(|t| t == "x-special/gnome-copied-files"),
            "{types:?}"
        );

        Native.set_text("a text").unwrap_or_else(|e| panic!("{e}"));
        until_it_holds(false);
        assert_eq!(Native.files().ok(), Some(None));
        Native.clear_files().unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(Native.text().ok().flatten().as_deref(), Some("a text"));

        Native.set_files(&list(1)).unwrap_or_else(|e| panic!("{e}"));
        Native.clear_files().unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(Native.files().ok(), Some(None));
        assert_eq!(Native.text().ok().flatten(), None);
        until_it_holds(false);
    }
}
