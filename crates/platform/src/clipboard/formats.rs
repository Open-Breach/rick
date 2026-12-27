//! The bytes of the clipboard's file formats, written and read
//! (specs/system-integration.md §5): Rick's own `application/x-rick-entries`,
//! the `text/uri-list`, `x-special/gnome-copied-files` and
//! `application/x-kde-cutselection` of the Linux desktops, and Windows'
//! `CF_HDROP`. No operating system is touched here; every platform and the
//! [`Fake`](crate::Fake) go through it.
//!
//! What is read was written by another program and is not trusted: a list
//! that does not decode is no list, and nothing here can fail other than
//! by saying so.

// Each platform uses its own part; the tests run all of it everywhere.
#![cfg_attr(not(test), allow(dead_code))]

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use types::{Error, VPath};

use crate::traits::{ClipboardEntry, ClipboardFiles};
use crate::{dnd, paths};

/// Rick's own type: the media type on Linux and the registered format's
/// name on Windows.
pub(crate) const RICK: &str = "application/x-rick-entries";
/// The files as `file://` URIs, one per line.
pub(crate) const URI_LIST: &str = "text/uri-list";
/// `copy` or `cut`, then the URIs: GNOME Files and its relatives.
pub(crate) const GNOME: &str = "x-special/gnome-copied-files";
/// `1` for a cut, `0` for a copy, beside a `text/uri-list`: KDE's Dolphin.
pub(crate) const KDE_CUT: &str = "application/x-kde-cutselection";
/// The names plain text goes by on Linux, the best first.
pub(crate) const TEXTS: [&str; 3] = ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain"];

/// The most bytes of one format Rick reads: a list of some hundred
/// thousand long paths fits, a runaway owner does not.
pub(crate) const LIMIT: usize = 64 * 1024 * 1024;

/// The version of the document in [`RICK`]; another one is not read.
const VERSION: u32 = 1;

/// The error of a list that names what this machine cannot reach.
pub(crate) fn elsewhere() -> Error {
    Error::Unsupported("the clipboard names files that are not on this machine")
}

/// The error of a list above [`LIMIT`].
pub(crate) fn too_large() -> Error {
    Error::Unsupported("the clipboard holds more than Rick reads")
}

#[derive(Serialize, Deserialize)]
struct Document {
    version: u32,
    mode: Mode,
    entries: Vec<Item>,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Mode {
    Copy,
    Cut,
}

/// The path is percent-encoded byte by byte, so a name that is not UTF-8
/// survives the trip.
#[derive(Serialize, Deserialize)]
struct Item {
    provider: String,
    path: String,
}

/// Rick's own type: a JSON document with the mode and, per entry, the
/// provider's id and the path within it.
pub(crate) fn encode_rick(files: &ClipboardFiles) -> Vec<u8> {
    let document = Document {
        version: VERSION,
        mode: if files.cut { Mode::Cut } else { Mode::Copy },
        entries: files
            .entries
            .iter()
            .map(|entry| Item {
                provider: entry.provider.clone(),
                path: paths::percent_encode(entry.path.as_bytes()),
            })
            .collect(),
    };
    // Strings and numbers only: writing them cannot fail.
    serde_json::to_vec(&document).unwrap_or_default()
}

/// Reads [`RICK`]; `None` when it is not a document of this version, or
/// names nothing.
pub(crate) fn decode_rick(bytes: &[u8]) -> Option<ClipboardFiles> {
    // Windows rounds a block up, with zeroes behind the document.
    let end = bytes.iter().rposition(|&b| b != 0).map_or(0, |i| i + 1);
    let document: Document = serde_json::from_slice(&bytes[..end])
        .inspect_err(|error| tracing::warn!(%error, "unreadable {RICK} on the clipboard"))
        .ok()?;
    if document.version != VERSION || document.entries.is_empty() {
        return None;
    }
    let entries = document
        .entries
        .iter()
        .map(|item| {
            let path = paths::percent_decode(&item.path)?;
            (!path.is_empty() && !path.contains(&0)).then(|| ClipboardEntry {
                provider: item.provider.clone(),
                path: VPath::from_bytes(path),
            })
        })
        .collect::<Option<Vec<_>>>()?;
    Some(ClipboardFiles {
        cut: document.mode == Mode::Cut,
        entries,
        ..ClipboardFiles::default()
    })
}

/// Every format a Linux clipboard gets, in one go: Rick's own, the paths
/// as text, and the native lists when any item has a path of this machine.
pub(crate) fn encode_linux(files: &ClipboardFiles) -> Vec<(&'static str, Vec<u8>)> {
    let mut out = vec![(RICK, encode_rick(files))];
    if !files.paths.is_empty() {
        let absolute: Vec<PathBuf> = files.paths.iter().map(|p| dnd::absolute(p)).collect();
        let mut gnome = if files.cut { "cut" } else { "copy" }.to_owned();
        for path in &absolute {
            gnome.push('\n');
            gnome.push_str(&paths::file_uri(path));
        }
        let kde = if files.cut { b"1" } else { b"0" };
        out.push((GNOME, gnome.into_bytes()));
        out.push((URI_LIST, dnd::uri_list(&absolute).into_bytes()));
        out.push((KDE_CUT, kde.to_vec()));
    }
    out.extend(encode_text(&files.text));
    out
}

/// Plain text under every name it is asked for on Linux.
pub(crate) fn encode_text(text: &str) -> impl Iterator<Item = (&'static str, Vec<u8>)> {
    TEXTS
        .into_iter()
        .map(|name| (name, text.as_bytes().to_vec()))
}

/// Whether an offer of these Linux types names files.
pub(crate) fn names_files<S: AsRef<str>>(types: &[S]) -> bool {
    types
        .iter()
        .any(|t| [RICK, GNOME, URI_LIST].contains(&t.as_ref()))
}

/// The files of a Linux clipboard offering `types`: Rick's own type first,
/// then the native lists; `fetch` brings one type's bytes. Only what is
/// needed is fetched.
pub(crate) fn read_linux<S: AsRef<str>>(
    types: &[S],
    mut fetch: impl FnMut(&str) -> Result<Option<Vec<u8>>, Error>,
) -> Result<Option<ClipboardFiles>, Error> {
    let mut get = |name: &str| {
        if types.iter().any(|t| t.as_ref() == name) {
            fetch(name)
        } else {
            Ok(None)
        }
    };
    if let Some(files) = get(RICK)?.and_then(|bytes| decode_rick(&bytes)) {
        return Ok(Some(files));
    }
    if let Some(bytes) = get(GNOME)? {
        let (mode, uris) = match bytes.iter().position(|&b| b == b'\n') {
            Some(end) => (&bytes[..end], &bytes[end + 1..]),
            None => (&bytes[..], &b""[..]),
        };
        let mode = mode.trim_ascii();
        if mode == b"cut" || mode == b"copy" {
            return Ok(native(mode == b"cut", decode_uris(uris)?));
        }
    }
    let Some(bytes) = get(URI_LIST)? else {
        return Ok(None);
    };
    let paths = decode_uris(&bytes)?;
    let cut = get(KDE_CUT)?.is_some_and(|mark| mark.first() == Some(&b'1'));
    Ok(native(cut, paths))
}

/// A native list of paths, `None` when it is empty.
pub(crate) fn native(cut: bool, paths: Vec<PathBuf>) -> Option<ClipboardFiles> {
    (!paths.is_empty()).then(|| ClipboardFiles {
        cut,
        paths,
        ..ClipboardFiles::default()
    })
}

/// The paths of a list of URIs, one per line; comments and empty lines are
/// skipped. A URI that names no file of this machine fails the list: half
/// of it pasted without a word would be worse than nothing.
fn decode_uris(bytes: &[u8]) -> Result<Vec<PathBuf>, Error> {
    bytes
        .split(|&b| matches!(b, b'\n' | b'\r' | 0))
        .filter(|line| !line.is_empty() && !line.starts_with(b"#"))
        .map(|line| {
            dnd::file_uri_path(line)
                .filter(|path| {
                    path.is_absolute() && !path.as_os_str().as_encoded_bytes().contains(&0)
                })
                .ok_or_else(elsewhere)
        })
        .collect()
}

/// The size of Windows' `DROPFILES` header.
const DROPFILES: usize = 20;

/// The paths of a `CF_HDROP` block in UTF-16: a header that says where the
/// names start and whether they are wide, then the names, each ended by a
/// zero, with an empty one at the end. `None` when the block is not that;
/// names that run past its end are left out.
pub(crate) fn decode_hdrop(block: &[u8]) -> Option<Vec<Vec<u16>>> {
    let field = |at: usize| -> Option<u32> {
        let bytes = block.get(at..at + 4)?;
        Some(u32::from_ne_bytes(bytes.try_into().ok()?))
    };
    let start = usize::try_from(field(0)?).ok()?;
    let wide = field(16)? != 0;
    if start < DROPFILES {
        return None;
    }
    let names = block.get(start..)?;
    let units: Vec<u16> = if wide {
        names
            .as_chunks::<2>()
            .0
            .iter()
            .map(|unit| u16::from_ne_bytes(*unit))
            .collect()
    } else if names.is_ascii() {
        names.iter().map(|&b| u16::from(b)).collect()
    } else {
        // The code page of whoever wrote it is not known.
        return None;
    };
    let mut out = Vec::new();
    let mut rest = &units[..];
    while let Some(end) = rest.iter().position(|&u| u == 0) {
        if end == 0 {
            break;
        }
        out.push(rest[..end].to_vec());
        rest = &rest[end + 1..];
    }
    Some(out)
}

/// Whether a `Preferred DropEffect` says the files were cut: a move, and
/// no copy with it.
pub(crate) fn is_move(effect: &[u8]) -> bool {
    const COPY: u8 = 1;
    const MOVE: u8 = 2;
    // The flags are in the lowest byte of a little-endian number.
    effect
        .first()
        .is_some_and(|flags| flags & MOVE != 0 && flags & COPY == 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(provider: &str, path: &[u8]) -> ClipboardEntry {
        ClipboardEntry {
            provider: provider.to_owned(),
            path: VPath::from_bytes(path.to_vec()),
        }
    }

    /// Reads what `formats` offer, as a paste does.
    #[cfg(unix)]
    fn read(formats: &[(&str, &[u8])]) -> Result<Option<ClipboardFiles>, Error> {
        let types: Vec<&str> = formats.iter().map(|(name, _)| *name).collect();
        read_linux(&types, |name| {
            Ok(formats
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, bytes)| bytes.to_vec()))
        })
    }

    #[test]
    fn rick_s_own_type_carries_provider_path_and_mode() {
        let files = ClipboardFiles {
            cut: true,
            entries: vec![
                entry("local", b"/home/me/a b%.txt"),
                entry("local", b"/home/me/\xff\xfe\n.bin"),
                entry("ssh", b"me@host/srv/\xc3\xa4"),
                entry("local", b"C:\\Users\\me\\x"),
            ],
            ..ClipboardFiles::default()
        };
        let mut bytes = encode_rick(&files);
        assert!(bytes.is_ascii());
        assert_eq!(decode_rick(&bytes), Some(files.clone()));
        // Windows hands the block back with zeroes behind it.
        bytes.extend([0; 7]);
        assert_eq!(decode_rick(&bytes), Some(files));
    }

    #[test]
    fn a_foreign_document_is_no_list_and_never_a_panic() {
        for bytes in [
            &b""[..],
            b"\0\0\0",
            b"{",
            b"[]",
            b"\xff\xff",
            br#"{"version":2,"mode":"copy","entries":[{"provider":"local","path":"/a"}]}"#,
            br#"{"version":1,"mode":"link","entries":[{"provider":"local","path":"/a"}]}"#,
            br#"{"version":1,"mode":"copy","entries":[]}"#,
            br#"{"version":1,"mode":"copy","entries":[{"provider":"local","path":""}]}"#,
            br#"{"version":1,"mode":"copy","entries":[{"provider":"local","path":"/a%2"}]}"#,
            br#"{"version":1,"mode":"copy","entries":[{"provider":"local","path":"/a%00b"}]}"#,
        ] {
            assert_eq!(decode_rick(bytes), None, "{bytes:?}");
        }
        // Nesting without end is refused by the reader, not by the stack.
        assert_eq!(decode_rick(&b"[".repeat(100_000)), None);
    }

    #[cfg(unix)]
    #[test]
    fn linux_gets_every_format_at_once() {
        use std::os::unix::ffi::OsStringExt as _;
        let odd = PathBuf::from(std::ffi::OsString::from_vec(b"/tmp/\xff.txt".to_vec()));
        let mut files = ClipboardFiles {
            cut: true,
            entries: vec![
                entry("local", b"/tmp/a b"),
                entry("local", b"/tmp/\xff.txt"),
            ],
            paths: vec![PathBuf::from("/tmp/a b"), odd.clone()],
            text: "/tmp/a b\n/tmp/?.txt".to_owned(),
        };
        let formats = encode_linux(&files);
        let get = |formats: &[(&str, Vec<u8>)], name: &str| {
            formats
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, bytes)| String::from_utf8_lossy(bytes).into_owned())
        };
        assert_eq!(
            get(&formats, URI_LIST).as_deref(),
            Some("file:///tmp/a%20b\r\nfile:///tmp/%FF.txt\r\n")
        );
        assert_eq!(
            get(&formats, GNOME).as_deref(),
            Some("cut\nfile:///tmp/a%20b\nfile:///tmp/%FF.txt")
        );
        assert_eq!(get(&formats, KDE_CUT).as_deref(), Some("1"));
        for name in TEXTS {
            assert_eq!(get(&formats, name).as_deref(), Some(&*files.text), "{name}");
        }
        // Another program's paste, from the native lists alone.
        for name in [GNOME, URI_LIST] {
            let only: Vec<(&str, &[u8])> = formats
                .iter()
                .filter(|(n, _)| *n == name || *n == KDE_CUT)
                .map(|(n, b)| (*n, &b[..]))
                .collect();
            let read = read(&only).ok().flatten().unwrap_or_default();
            assert!(read.cut, "{name}");
            assert_eq!(read.paths, [PathBuf::from("/tmp/a b"), odd.clone()]);
        }
        // Without a path of this machine there is no native list.
        files.paths.clear();
        files.cut = false;
        let formats = encode_linux(&files);
        assert_eq!(get(&formats, URI_LIST), None);
        assert_eq!(get(&formats, GNOME), None);
        assert!(get(&formats, RICK).is_some());
        assert_eq!(get(&formats, "text/plain").as_deref(), Some(&*files.text));
    }

    #[cfg(unix)]
    #[test]
    fn rick_s_type_comes_first_and_a_broken_one_gives_way() {
        let rick = encode_rick(&ClipboardFiles {
            entries: vec![entry("ssh", b"/r")],
            ..ClipboardFiles::default()
        });
        let uris: &[u8] = b"file:///n\r\n";
        let both = read(&[(URI_LIST, uris), (RICK, &rick)]).ok().flatten();
        assert_eq!(
            both.map(|f| (f.entries, f.paths)),
            Some((vec![entry("ssh", b"/r")], Vec::new()))
        );
        let broken = read(&[(RICK, b"junk"), (URI_LIST, uris)]).ok().flatten();
        assert_eq!(broken.map(|f| f.paths), Some(vec![PathBuf::from("/n")]));
    }

    #[cfg(unix)]
    #[test]
    fn a_native_list_is_a_copy_unless_the_source_said_cut() {
        let uris: &[u8] = b"# Files\r\nfile:///a%20b\r\nfile://localhost/c\r\n\r\n";
        let paths = vec![PathBuf::from("/a b"), PathBuf::from("/c")];
        let plain = read(&[(URI_LIST, uris)]).ok().flatten();
        assert_eq!(plain, native(false, paths.clone()));
        let kde = read(&[(URI_LIST, uris), (KDE_CUT, b"1")]).ok().flatten();
        assert_eq!(kde, native(true, paths.clone()));
        let kde = read(&[(URI_LIST, uris), (KDE_CUT, b"0")]).ok().flatten();
        assert_eq!(kde, native(false, paths));
        let gnome = read(&[(GNOME, b"cut\nfile:///x\n\0")]).ok().flatten();
        assert_eq!(gnome, native(true, vec![PathBuf::from("/x")]));
        let gnome = read(&[(GNOME, b"copy\nfile:///x")]).ok().flatten();
        assert_eq!(gnome, native(false, vec![PathBuf::from("/x")]));
        assert_eq!(read(&[(GNOME, b"copy")]).ok(), Some(None));
        assert_eq!(read(&[("text/plain", b"/x")]).ok(), Some(None));
    }

    #[cfg(unix)]
    #[test]
    fn a_list_with_a_file_of_another_machine_is_refused_whole() {
        for uri in [
            "file://some-other-host/share/x",
            "sftp://host/x",
            "https://example.com/x",
            "not a uri",
            "file:relative",
        ] {
            let list = format!("file:///a\r\n{uri}\r\n");
            let result = read(&[(URI_LIST, list.as_bytes())]);
            assert!(matches!(result, Err(Error::Unsupported(_))), "{uri}");
        }
    }

    /// A `DROPFILES` block of `names`, as Windows lays it out.
    fn hdrop(wide: bool, names: &[u8]) -> Vec<u8> {
        let mut block = Vec::new();
        block.extend(20u32.to_ne_bytes());
        block.extend([0; 12]);
        block.extend(u32::from(wide).to_ne_bytes());
        block.extend(names);
        block
    }

    #[test]
    fn the_names_of_a_cf_hdrop_are_read_within_its_bounds() {
        let wide =
            |text: &str| -> Vec<u8> { text.encode_utf16().flat_map(u16::to_ne_bytes).collect() };
        let units = |text: &str| -> Vec<u16> { text.encode_utf16().collect() };
        let two = hdrop(true, &wide("C:\\ä b\0D:\\x\0\0rubbish"));
        assert_eq!(
            decode_hdrop(&two),
            Some(vec![units("C:\\ä b"), units("D:\\x")])
        );
        let ansi = hdrop(false, b"C:\\old\0\0");
        assert_eq!(decode_hdrop(&ansi), Some(vec![units("C:\\old")]));
        assert_eq!(decode_hdrop(&hdrop(false, b"C:\\\xe4\0\0")), None);
        // No ending zero, an offset behind the end, too short a header.
        assert_eq!(decode_hdrop(&hdrop(true, &wide("C:\\x"))), Some(vec![]));
        let mut far = hdrop(true, b"");
        far[..4].copy_from_slice(&u32::MAX.to_ne_bytes());
        assert_eq!(decode_hdrop(&far), None);
        assert_eq!(decode_hdrop(&two[..10]), None);
        assert_eq!(decode_hdrop(b""), None);
    }

    #[test]
    fn a_drop_effect_is_a_cut_when_it_moves_and_does_not_copy() {
        assert!(is_move(&2u32.to_le_bytes()));
        assert!(!is_move(&5u32.to_le_bytes()), "Explorer's copy");
        assert!(!is_move(&3u32.to_le_bytes()));
        assert!(!is_move(b""));
    }
}
