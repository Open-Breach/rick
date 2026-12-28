//! What a file with the execute bit is, by its first bytes: the bit alone
//! says nothing on a drive whose file system has none and shows it on
//! every file (exFAT, NTFS).

use std::path::Path;

use types::Error;

/// What opening a file with the execute bit starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Program {
    /// A program of the machine: ELF or Mach-O.
    Binary,
    /// A script that names its interpreter: `#!`.
    Script,
}

/// What the file at `path` is by its first bytes; `None` for a file that
/// is no program, whatever its mode says.
pub(crate) fn sniff(path: &Path) -> Result<Option<Program>, Error> {
    use std::io::Read as _;
    let mut head = Vec::with_capacity(8);
    std::fs::File::open(path)
        .map_err(Error::from_io)?
        .take(8)
        .read_to_end(&mut head)
        .map_err(Error::from_io)?;
    Ok(of_head(&head))
}

/// What a file that starts with `head` is.
fn of_head(head: &[u8]) -> Option<Program> {
    match head {
        [b'#', b'!', ..] => Some(Program::Script),
        // ELF; Mach-O of 32 and of 64 bits, in either byte order.
        [0x7f, b'E', b'L', b'F', ..]
        | [0xfe, 0xed, 0xfa, 0xce | 0xcf, ..]
        | [0xce | 0xcf, 0xfa, 0xed, 0xfe, ..] => Some(Program::Binary),
        // A universal Mach-O starts with the number of its architectures.
        // A Java class file has the same first four bytes and then its
        // version, which has been 45 or more since the first Java.
        [0xca, 0xfe, 0xba, 0xbe | 0xbf, count @ ..] => <[u8; 4]>::try_from(count)
            .is_ok_and(|count| (1..45).contains(&u32::from_be_bytes(count)))
            .then_some(Program::Binary),
        _ => None,
    }
}

/// The extensions of what is looked at, listened to or unpacked and not
/// run: documents, pictures, audio, video and archives.
const HARMLESS: &[&str] = &[
    "pdf", "doc", "docx", "docm", "odt", "rtf", "xls", "xlsx", "xlsm", "ods", "ppt", "pptx",
    "pptm", "odp", "epub", "txt", "md", "markdown", "log", "csv", "tsv", "htm", "html", "png",
    "jpg", "jpeg", "gif", "bmp", "webp", "tif", "tiff", "ico", "heic", "avif", "svg", "mp3",
    "flac", "wav", "ogg", "oga", "m4a", "aac", "opus", "mp4", "mkv", "mov", "avi", "webm", "m4v",
    "zip", "7z", "rar", "tar", "gz", "bz2", "xz", "zst", "tgz",
];

/// Whether `name` is that of a document, a picture, audio, video or an
/// archive: a program that goes by such a name is not what it looks like.
pub(crate) fn looks_harmless(name: &str) -> bool {
    name.trim_end()
        .rsplit_once('.')
        .is_some_and(|(_, ext)| HARMLESS.iter().any(|known| ext.eq_ignore_ascii_case(known)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_is_told_by_its_first_bytes() {
        let binary: [&[u8]; 7] = [
            b"\x7fELF\x02\x01\x01\0",
            b"\xfe\xed\xfa\xce\0\0\0\x07",
            b"\xfe\xed\xfa\xcf\x01\0\0\x07",
            b"\xce\xfa\xed\xfe\x07\0\0\0",
            b"\xcf\xfa\xed\xfe\x0c\0\0\x01",
            b"\xca\xfe\xba\xbe\0\0\0\x02",
            b"\xca\xfe\xba\xbf\0\0\0\x02",
        ];
        for head in binary {
            assert_eq!(of_head(head), Some(Program::Binary), "{head:x?}");
        }
        assert_eq!(of_head(b"#!/bin/s"), Some(Program::Script));
        let neither: [&[u8]; 8] = [
            b"",
            b"#",
            b"\x7fEL",
            b"\xff\xd8\xff\xe0\0\x10JF",
            b"PK\x03\x04\0\0\0\0",
            b"echo hel",
            // A Java class file, of Java 8.
            b"\xca\xfe\xba\xbe\0\0\0\x34",
            b"\xca\xfe\xba\xbe",
        ];
        for head in neither {
            assert_eq!(of_head(head), None, "{head:x?}");
        }
    }

    #[test]
    fn a_name_looks_harmless_by_its_extension() {
        for name in ["invoice.pdf", "IMG_1.JPG", "a.tar.gz", "clip.mp4", "x.pdf "] {
            assert!(looks_harmless(name), "{name}");
        }
        for name in ["rider", "pdf", "tool.run", "Rick.AppImage", "zip.exe", "a."] {
            assert!(!looks_harmless(name), "{name}");
        }
    }
}
