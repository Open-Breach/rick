//! Files on the macOS pasteboard: one item per file with its
//! `public.file-url`, as Finder writes and reads them, and Rick's own type
//! on the first item, written together.
//!
//! The pasteboard counts its changes, so whether it still holds what Rick
//! wrote, and whether the last look at its types is still good, is a
//! comparison of two numbers.

use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use objc2::ClassType as _;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::ProtocolObject;
use objc2_app_kit::{
    NSPasteboard, NSPasteboardItem, NSPasteboardTypeFileURL, NSPasteboardTypeString,
    NSPasteboardURLReadingFileURLsOnlyKey, NSPasteboardWriting,
};
use objc2_foundation::{NSArray, NSData, NSDictionary, NSInteger, NSNumber, NSString, NSURL};
use types::Error;

use crate::clipboard::formats;
use crate::traits::ClipboardFiles;

/// Rick's own type. A uniform type identifier has no slash, so it cannot be
/// `application/x-rick-entries` itself; the contents are the same.
const RICK: &str = "org.open-breach.rick.entries";

/// The change count of the contents this process last wrote.
static WRITTEN: Mutex<Option<NSInteger>> = Mutex::new(None);
/// The last look at the types: the change count and the answer.
static LOOKED: Mutex<Option<(NSInteger, bool)>> = Mutex::new(None);

pub(crate) fn set_files(files: &ClipboardFiles) -> Result<(), Error> {
    autoreleasepool(|_| {
        let mut items: Vec<Retained<NSPasteboardItem>> = Vec::with_capacity(files.paths.len());
        let mut complete = true;
        for path in &files.paths {
            let url = crate::paths::file_uri(&crate::dnd::absolute(path));
            let item = NSPasteboardItem::new();
            // SAFETY: a constant string of `AppKit`.
            let kind = unsafe { NSPasteboardTypeFileURL };
            complete &= item.setString_forType(&NSString::from_str(&url), kind);
            items.push(item);
        }
        if items.is_empty() {
            items.push(NSPasteboardItem::new());
        }
        let first = &items[0];
        complete &= first.setData_forType(
            &NSData::with_bytes(&formats::encode_rick(files)),
            &NSString::from_str(RICK),
        );
        if files.paths.len() < files.entries.len() {
            // SAFETY: a constant string of `AppKit`.
            let kind = unsafe { NSPasteboardTypeString };
            complete &= first.setString_forType(&NSString::from_str(&files.text), kind);
        }
        if !complete {
            return Err(refused());
        }
        let writers: Vec<Retained<ProtocolObject<dyn NSPasteboardWriting>>> = items
            .into_iter()
            .map(ProtocolObject::from_retained)
            .collect();
        let pasteboard = NSPasteboard::generalPasteboard();
        let count = pasteboard.clearContents();
        if !pasteboard.writeObjects(&NSArray::from_retained_slice(&writers)) {
            return Err(refused());
        }
        *WRITTEN.lock().unwrap_or_else(PoisonError::into_inner) = Some(count);
        Ok(())
    })
}

fn refused() -> Error {
    Error::Unsupported("the pasteboard did not take the files")
}

pub(crate) fn files() -> Result<Option<ClipboardFiles>, Error> {
    autoreleasepool(|_| {
        let pasteboard = NSPasteboard::generalPasteboard();
        if let Some(data) = pasteboard.dataForType(&NSString::from_str(RICK)) {
            if data.len() > formats::LIMIT {
                return Err(formats::too_large());
            }
            if let Some(files) = formats::decode_rick(&data.to_vec()) {
                return Ok(Some(files));
            }
        }
        let classes = NSArray::from_slice(&[NSURL::class()]);
        // SAFETY: a constant string of `AppKit`.
        let only_files = unsafe { NSPasteboardURLReadingFileURLsOnlyKey };
        let options =
            NSDictionary::from_slices(&[only_files], &[NSNumber::new_bool(true).as_ref()]);
        // SAFETY: `NSURL` can be read from a pasteboard, and the option's
        // value is the number its key asks for.
        let urls = unsafe { pasteboard.readObjectsForClasses_options(&classes, Some(&options)) };
        // The path of a file reference URL, which Finder writes, is that
        // of the file it stands for.
        let paths: Vec<PathBuf> = urls
            .iter()
            .flat_map(|urls| urls.iter())
            .filter_map(|url| url.downcast::<NSURL>().ok()?.path())
            .map(|path| PathBuf::from(path.to_string()))
            .collect();
        // Finder has no cut, and no way to say one.
        Ok(formats::native(false, paths))
    })
}

/// Asked of the pasteboard, which knows the types; the contents are not
/// touched. The answer is kept until the pasteboard changes.
pub(crate) fn holds_files() -> bool {
    autoreleasepool(|_| {
        let pasteboard = NSPasteboard::generalPasteboard();
        let count = pasteboard.changeCount();
        let mut looked = LOOKED.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((at, holds)) = *looked
            && at == count
        {
            return holds;
        }
        // SAFETY: a constant string of `AppKit`.
        let url = unsafe { NSPasteboardTypeFileURL }.to_string();
        let holds = pasteboard.types().is_some_and(|types| {
            types.iter().any(|t| {
                let name = t.to_string();
                name == RICK || name == url
            })
        });
        *looked = Some((count, holds));
        holds
    })
}

// The other systems' versions can fail.
#[allow(clippy::unnecessary_wraps)]
pub(crate) fn clear_files() -> Result<(), Error> {
    let written = WRITTEN
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take();
    autoreleasepool(|_| {
        let pasteboard = NSPasteboard::generalPasteboard();
        if written == Some(pasteboard.changeCount()) {
            pasteboard.clearContents();
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use types::VPath;

    use super::*;
    use crate::traits::ClipboardEntry;

    /// Against the general pasteboard: the files go out as URLs and as
    /// Rick's own type and come back, the URLs alone as a copy, and only
    /// Rick's own contents are cleared.
    #[test]
    fn files_go_through_the_pasteboard_and_only_rick_s_are_cleared() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let paths = vec![dir.path().join("a b.txt"), dir.path().join("c.txt")];
        for path in &paths {
            std::fs::write(path, "x").unwrap_or_else(|e| panic!("{e}"));
        }
        let written = ClipboardFiles {
            cut: true,
            entries: paths
                .iter()
                .map(|path| ClipboardEntry {
                    provider: "local".to_owned(),
                    path: VPath::from_os_str(path.as_os_str()),
                })
                .collect(),
            paths: paths.clone(),
            text: String::new(),
        };
        set_files(&written).unwrap_or_else(|e| panic!("{e}"));
        assert!(holds_files());
        let read = files().ok().flatten().unwrap_or_default();
        assert!(read.cut);
        assert_eq!(read.entries, written.entries);
        clear_files().unwrap_or_else(|e| panic!("{e}"));
        assert!(!holds_files());

        // What Finder leaves: the URLs alone.
        let urls: Vec<Retained<NSURL>> = paths
            .iter()
            .map(|path| NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy())))
            .collect();
        let urls: Vec<Retained<ProtocolObject<dyn NSPasteboardWriting>>> = urls
            .into_iter()
            .map(ProtocolObject::from_retained)
            .collect();
        let pasteboard = NSPasteboard::generalPasteboard();
        pasteboard.clearContents();
        assert!(pasteboard.writeObjects(&NSArray::from_retained_slice(&urls)));
        assert!(holds_files());
        let read = files().ok().flatten().unwrap_or_default();
        assert_eq!((read.cut, read.paths), (false, paths));
        clear_files().unwrap_or_else(|e| panic!("{e}"));
        assert!(holds_files(), "not Rick's to clear");
    }
}
