//! The compound file an XLS is in (\[MS-CFB\]): a small file system of
//! streams in chains of sectors.
//!
//! It is read as spreadsheet programs read it, without a look at what does
//! not matter for the streams. `JExcelApi`, with which many programs write
//! their reports, does not sort the directory, for example.

use crate::error::SheetError;
use ext::t;

/// What every compound file starts with.
pub(crate) const MAGIC: &[u8] = b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1";

/// The length of an entry of the directory.
const ENTRY: usize = 128;

/// Streams shorter than this are in small pieces of their own.
const SHORT: usize = 4096;

/// The length of such a piece.
const PIECE: usize = 64;

/// The first of the numbers that stand for no sector.
const NO_SECTOR: u32 = 0xFFFF_FFFA;

/// The kind of an entry that is a stream.
const STREAM: u8 = 2;

/// An opened compound file.
pub(crate) struct Compound<'a> {
    bytes: &'a [u8],
    /// How long a sector is.
    sector: usize,
    /// The sector after each one.
    next: Vec<u32>,
    directory: Vec<u8>,
}

/// A stream of the file: its first sector and its length.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Stream {
    start: u32,
    length: usize,
}

impl<'a> Compound<'a> {
    pub fn open(bytes: &'a [u8]) -> Result<Self, SheetError> {
        Self::read(bytes)
            .ok_or_else(|| SheetError::damaged(t!("preview-sheet-reason-beginning-unread")))
    }

    fn read(bytes: &'a [u8]) -> Option<Self> {
        let sector = match u16_at(bytes, 30)? {
            9 => 512,
            12 => 4096,
            _ => return None,
        };
        let mut file = Self {
            bytes,
            sector,
            next: Vec::new(),
            directory: Vec::new(),
        };
        // No chain is longer than the file, though a damaged one may lead
        // back to its start.
        let sectors = bytes.len() / sector + 1;
        let entries = sector / 4;
        // The table of the chains is itself in sectors, of which the header
        // lists 109, and lists of their own the others.
        let mut parts: Vec<u32> = (0..109)
            .filter_map(|index| u32_at(bytes, 76 + index * 4))
            .collect();
        let mut list = u32_at(bytes, 68)?;
        while parts.len() <= sectors + 109
            && let Some(here) = file.sector(list)
        {
            parts.extend((0..entries - 1).filter_map(|index| u32_at(here, index * 4)));
            list = u32_at(here, (entries - 1) * 4).unwrap_or(u32::MAX);
        }
        for part in parts.into_iter().filter(|part| *part < NO_SECTOR) {
            if file.next.len() >= sectors {
                break;
            }
            let here = file.sector(part).unwrap_or_default();
            let next = (0..entries).map(|index| u32_at(here, index * 4).unwrap_or(u32::MAX));
            file.next.extend(next);
        }
        file.directory = file.chain(u32_at(bytes, 48)?, usize::MAX);
        (file.directory.len() >= ENTRY).then_some(file)
    }

    fn sector(&self, index: u32) -> Option<&'a [u8]> {
        // The header takes the place of the first one.
        let start = usize::try_from(index)
            .ok()?
            .checked_add(1)?
            .checked_mul(self.sector)?;
        let rest = self.bytes.get(start..).filter(|rest| !rest.is_empty())?;
        Some(&rest[..rest.len().min(self.sector)])
    }

    /// The content of the chain that begins with the sector `at`, up to
    /// `length` bytes.
    fn chain(&self, mut at: u32, length: usize) -> Vec<u8> {
        let length = length.min(self.bytes.len());
        let mut data = Vec::new();
        while data.len() < length
            && let Some(part) = self.sector(at)
        {
            data.extend_from_slice(part);
            let next = usize::try_from(at).ok().and_then(|at| self.next.get(at));
            at = next.copied().unwrap_or(u32::MAX);
        }
        data.truncate(length);
        data
    }

    fn entry(&self, index: u32) -> Option<&[u8]> {
        let at = usize::try_from(index).ok()?.checked_mul(ENTRY)?;
        self.directory.get(at..at.checked_add(ENTRY)?)
    }

    /// The stream of this name, in capitals or not. Only those of the file
    /// itself count: a workbook inside the workbook has streams of the same
    /// names.
    pub fn find(&self, name: &str) -> Option<Stream> {
        let mut seen = vec![false; self.directory.len() / ENTRY];
        // The entries form a tree. Its order would lead to the name, if it
        // could be relied on.
        let mut open = vec![u32_at(self.entry(0)?, 76)?];
        while let Some(index) = open.pop() {
            let Some(entry) = self.entry(index) else {
                continue;
            };
            let Some(seen) = usize::try_from(index).ok().and_then(|at| seen.get_mut(at)) else {
                continue;
            };
            if std::mem::replace(seen, true) {
                continue;
            }
            let size = usize::from(u16_at(entry, 64)?).min(64);
            let units: Vec<u16> = (0..size / 2)
                .filter_map(|unit| u16_at(entry, unit * 2))
                .take_while(|unit| *unit != 0)
                .collect();
            if entry[66] == STREAM && String::from_utf16_lossy(&units).eq_ignore_ascii_case(name) {
                return Some(Stream {
                    start: u32_at(entry, 116)?,
                    length: usize::try_from(u32_at(entry, 120)?).ok()?,
                });
            }
            open.extend([u32_at(entry, 68)?, u32_at(entry, 72)?]);
        }
        None
    }

    /// The content of a stream.
    pub fn content(&self, stream: Stream) -> Result<Vec<u8>, SheetError> {
        let data = if stream.length < SHORT {
            self.short(stream)
        } else {
            self.chain(stream.start, stream.length)
        };
        if data.len() < stream.length {
            return Err(SheetError::damaged(t!("preview-sheet-reason-ends-early")));
        }
        Ok(data)
    }

    /// The content of a short stream, whose pieces are in a stream the first
    /// entry of the directory has.
    fn short(&self, stream: Stream) -> Vec<u8> {
        let first = |at| u32_at(&self.directory, at).unwrap_or(u32::MAX);
        let pieces = self.chain(first(116), usize::MAX);
        let next = self.chain(u32_at(self.bytes, 60).unwrap_or(u32::MAX), usize::MAX);
        let mut data = Vec::new();
        let mut at = stream.start;
        while data.len() < stream.length
            && let Ok(index) = usize::try_from(at)
            && let Some(rest) = index.checked_mul(PIECE).and_then(|at| pieces.get(at..))
            && !rest.is_empty()
        {
            data.extend_from_slice(&rest[..rest.len().min(PIECE)]);
            let following = index.checked_mul(4).and_then(|at| u32_at(&next, at));
            at = following.unwrap_or(u32::MAX);
        }
        data.truncate(stream.length);
        data
    }
}

/// The number in the two bytes at `at`, the lower one first.
pub(crate) fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    let bytes = data.get(at..at.checked_add(2)?)?;
    Some(u16::from_le_bytes([bytes[0], bytes[1]]))
}

/// The number in the four bytes at `at`, the lowest one first.
pub(crate) fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    let bytes = data.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}
