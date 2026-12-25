//! Files on the Windows clipboard: `CF_HDROP` with `Preferred DropEffect`,
//! which Explorer writes and reads, and Rick's own registered format,
//! placed together while the clipboard is open.
//!
//! Which formats are there is known to the system; the contents may be
//! rendered by the program that owns them only when they are asked for,
//! which is why reading them is not for the UI's thread.

use std::os::windows::ffi::{OsStrExt as _, OsStringExt as _};
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use types::Error;
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::{CF_HDROP, CF_UNICODETEXT, DROPEFFECT_COPY, DROPEFFECT_MOVE};
use windows::core::{HSTRING, PCWSTR, w};

use super::drag;
use crate::clipboard::formats;
use crate::traits::ClipboardFiles;

/// How often the clipboard is tried while another program has it open, and
/// how long Rick waits between two tries.
const TRIES: u32 = 10;
const PAUSE: Duration = Duration::from_millis(5);

/// Rick's own format as this process last wrote it, to know its own
/// contents by.
static WRITTEN: Mutex<Option<Vec<u8>>> = Mutex::new(None);

fn failed(error: windows::core::Error) -> Error {
    Error::Io(std::io::Error::other(error))
}

/// The clipboard, open for this thread until dropped.
struct Open;

// `self` is the proof that the clipboard is open.
#[allow(clippy::unused_self)]
impl Open {
    fn new() -> Result<Self, Error> {
        let mut tried = 1;
        loop {
            // SAFETY: a plain call without a window; the matching close is
            // in `drop`, on the same thread.
            match unsafe { OpenClipboard(None) } {
                Ok(()) => return Ok(Self),
                Err(error) if tried >= TRIES => return Err(failed(error)),
                Err(_) => std::thread::sleep(PAUSE),
            }
            tried += 1;
        }
    }

    /// Puts one format on the open, emptied clipboard.
    fn put(&self, format: u32, bytes: &[u8]) -> Result<(), Error> {
        let global = drag::global(bytes).map_err(failed)?;
        // SAFETY: the clipboard is open (`self`) and `global` a moveable
        // block; the system owns it once the call succeeds.
        if let Err(error) = unsafe { SetClipboardData(format, Some(HANDLE(global.0))) } {
            // SAFETY: the call failed, so the block is still Rick's.
            let _ = unsafe { GlobalFree(Some(global)) };
            return Err(failed(error));
        }
        Ok(())
    }

    /// A copy of one format's bytes, `None` when it is not there.
    fn get(&self, format: u32) -> Result<Option<Vec<u8>>, Error> {
        // SAFETY: the clipboard is open (`self`); the block stays the
        // system's and is only read, locked, within its size.
        unsafe {
            if format == 0 || IsClipboardFormatAvailable(format).is_err() {
                return Ok(None);
            }
            let global = HGLOBAL(GetClipboardData(format).map_err(failed)?.0);
            let size = GlobalSize(global);
            if size > formats::LIMIT {
                return Err(formats::too_large());
            }
            let block = GlobalLock(global);
            if block.is_null() {
                return Ok(None);
            }
            let bytes = std::slice::from_raw_parts(block.cast::<u8>(), size).to_vec();
            let _ = GlobalUnlock(global);
            Ok(Some(bytes))
        }
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        // SAFETY: this thread opened the clipboard.
        let _ = unsafe { CloseClipboard() };
    }
}

/// The number of Rick's own format, registered under its name; the same
/// for as long as the session lasts. Zero, which is no format, on failure.
fn rick_format() -> u32 {
    let name = HSTRING::from(formats::RICK);
    // SAFETY: a zero-ended name that lives through the call.
    unsafe { RegisterClipboardFormatW(PCWSTR(name.as_ptr())) }
}

/// The number of `Preferred DropEffect` (`CFSTR_PREFERREDDROPEFFECT`).
fn effect_format() -> u32 {
    // SAFETY: a zero-ended constant.
    unsafe { RegisterClipboardFormatW(w!("Preferred DropEffect")) }
}

pub(crate) fn set_files(files: &ClipboardFiles) -> Result<(), Error> {
    let rick = formats::encode_rick(files);
    let mut contents = vec![(rick_format(), rick.clone())];
    if !files.paths.is_empty() {
        let effect = if files.cut {
            DROPEFFECT_MOVE
        } else {
            DROPEFFECT_COPY
        };
        contents.push((u32::from(CF_HDROP.0), drag::hdrop(&files.paths)));
        contents.push((effect_format(), effect.0.to_le_bytes().to_vec()));
    }
    if files.paths.len() < files.entries.len() {
        // Lines end in CR LF here, and the text in a zero.
        let text = files.text.replace('\n', "\r\n");
        let units = std::ffi::OsStr::new(&text).encode_wide().chain([0]);
        let text = units.flat_map(u16::to_ne_bytes).collect();
        contents.push((u32::from(CF_UNICODETEXT.0), text));
    }
    let open = Open::new()?;
    // SAFETY: the clipboard is open (`open`).
    unsafe { EmptyClipboard() }.map_err(failed)?;
    for (format, bytes) in contents {
        if let Err(error) = open.put(format, &bytes) {
            // All of it or nothing.
            // SAFETY: the clipboard is open (`open`).
            let _ = unsafe { EmptyClipboard() };
            return Err(error);
        }
    }
    *WRITTEN.lock().unwrap_or_else(PoisonError::into_inner) = Some(rick);
    Ok(())
}

pub(crate) fn files() -> Result<Option<ClipboardFiles>, Error> {
    let open = Open::new()?;
    if let Some(files) = open
        .get(rick_format())?
        .and_then(|bytes| formats::decode_rick(&bytes))
    {
        return Ok(Some(files));
    }
    let Some(block) = open.get(u32::from(CF_HDROP.0))? else {
        return Ok(None);
    };
    let names = formats::decode_hdrop(&block).ok_or(Error::Unsupported(
        "the clipboard's file list is not readable",
    ))?;
    let paths: Vec<PathBuf> = names
        .iter()
        .map(|name| PathBuf::from(std::ffi::OsString::from_wide(name)))
        .collect();
    if paths.iter().any(|path| !path.is_absolute()) {
        return Err(formats::elsewhere());
    }
    let cut = open
        .get(effect_format())?
        .is_some_and(|effect| formats::is_move(&effect));
    Ok(formats::native(cut, paths))
}

/// Asked of the system, which knows the formats; nobody is waited for.
pub(crate) fn holds_files() -> bool {
    [rick_format(), u32::from(CF_HDROP.0)]
        .into_iter()
        // SAFETY: a plain question about a format's number.
        .any(|format| format != 0 && unsafe { IsClipboardFormatAvailable(format) }.is_ok())
}

pub(crate) fn clear_files() -> Result<(), Error> {
    let written = WRITTEN
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take();
    let Some(written) = written else {
        return Ok(());
    };
    // Open from the look to the emptying, so nobody writes in between.
    let open = Open::new()?;
    let held = open.get(rick_format())?;
    // The block may have been rounded up.
    if held.is_some_and(|held| held.starts_with(&written)) {
        // SAFETY: the clipboard is open (`open`).
        unsafe { EmptyClipboard() }.map_err(failed)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use types::VPath;

    use super::*;
    use crate::traits::ClipboardEntry;

    /// Against the system's clipboard, where the session has one: both
    /// lists go out in one go and come back, the native one alone too, and
    /// only Rick's own contents are cleared.
    #[test]
    fn files_go_through_the_clipboard_and_only_rick_s_are_cleared() {
        if let Err(error) = Open::new() {
            eprintln!("skipped, no clipboard: {error}");
            return;
        }
        let paths = vec![PathBuf::from("C:\\a b\\\u{e4}.txt"), PathBuf::from("D:\\x")];
        let mut files = ClipboardFiles {
            cut: true,
            entries: paths
                .iter()
                .map(|path| ClipboardEntry {
                    provider: "local".to_owned(),
                    path: VPath::from_os_str(path.as_os_str()),
                })
                .collect(),
            paths: paths.clone(),
            text: "one\ntwo".to_owned(),
        };
        set_files(&files).unwrap_or_else(|e| panic!("{e}"));
        assert!(holds_files());
        let read = files_now();
        assert!(read.cut);
        assert_eq!(read.entries, files.entries);
        clear_files().unwrap_or_else(|e| panic!("{e}"));
        assert!(!holds_files());

        // What Explorer leaves: the list and the effect, no type of Rick's.
        for (effect, cut) in [(2u32, true), (5, false)] {
            let open = Open::new().unwrap_or_else(|e| panic!("{e}"));
            // SAFETY: the clipboard is open (`open`).
            unsafe { EmptyClipboard() }.unwrap_or_else(|e| panic!("{e}"));
            open.put(u32::from(CF_HDROP.0), &drag::hdrop(&paths))
                .and_then(|()| open.put(effect_format(), &effect.to_le_bytes()))
                .unwrap_or_else(|e| panic!("{e}"));
            drop(open);
            assert!(holds_files());
            let read = files_now();
            assert_eq!((read.cut, &read.paths), (cut, &paths));
            clear_files().unwrap_or_else(|e| panic!("{e}"));
            assert!(holds_files(), "not Rick's to clear");
        }

        // An item without a path here is there as text, and as itself.
        files.paths.clear();
        set_files(&files).unwrap_or_else(|e| panic!("{e}"));
        let open = Open::new().unwrap_or_else(|e| panic!("{e}"));
        let text = open.get(u32::from(CF_UNICODETEXT.0)).ok().flatten();
        let list = open.get(u32::from(CF_HDROP.0)).ok().flatten();
        drop(open);
        let wide: Vec<u8> = "one\r\ntwo\0"
            .encode_utf16()
            .flat_map(u16::to_ne_bytes)
            .collect();
        assert!(text.is_some_and(|text| text.starts_with(&wide)));
        assert_eq!(list, None);
        assert_eq!(files_now().entries, files.entries);
        clear_files().unwrap_or_else(|e| panic!("{e}"));
    }

    fn files_now() -> ClipboardFiles {
        files()
            .unwrap_or_else(|e| panic!("{e}"))
            .unwrap_or_default()
    }
}
