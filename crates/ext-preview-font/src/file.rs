//! The five kinds of font file, told apart by their first bytes, and the
//! font data in them: WOFF and WOFF2 are unpacked here.

use skrifa::raw::{FileRef, TableProvider as _};
use skrifa::{FontRef, Tag};

use crate::error::FontError;

/// The most a file may hold once it is unpacked.
pub const MAX_UNPACKED: u64 = 128 * 1024 * 1024;

/// The most fonts of a collection that are shown, which is far more than
/// any has.
const MAX_FONTS: u32 = 1024;

/// The most a WOFF2 file may hold besides what is packed.
const MAX_BESIDE: u64 = 1024 * 1024;

/// The most tables a font may have; the format knows fewer than eighty.
const MAX_TABLES: u16 = 256;

/// The kind of a font file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// One font as it is, TrueType or OpenType.
    Single,
    /// Several fonts in one file.
    Collection,
    /// WOFF, packed table by table.
    Woff,
    /// WOFF2, packed as a whole.
    Woff2,
}

impl Kind {
    /// The kind of the file that begins with `start`, of which the first
    /// 4 KiB are enough.
    ///
    /// The version number a TrueType font begins with, `00 01 00 00`, also
    /// begins other files, so its list of tables has to look like one.
    #[must_use]
    pub fn of(start: &[u8]) -> Option<Self> {
        match start.get(..4)? {
            b"ttcf" => Some(Self::Collection),
            b"wOFF" => Some(Self::Woff),
            b"wOF2" => Some(Self::Woff2),
            b"OTTO" | b"true" | [0, 1, 0, 0] => {
                let tables = u16::from_be_bytes([*start.get(4)?, *start.get(5)?]);
                let first = start.get(12..16)?;
                ((1..=MAX_TABLES).contains(&tables)
                    && first.iter().all(|b| (0x20..0x7f).contains(b)))
                .then_some(Self::Single)
            }
            _ => None,
        }
    }
}

/// The fonts of a file, unpacked.
pub struct FontFile {
    kind: Kind,
    data: Vec<u8>,
    fonts: u32,
}

impl std::fmt::Debug for FontFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FontFile")
            .field("kind", &self.kind)
            .field("bytes", &self.data.len())
            .field("fonts", &self.fonts)
            .finish()
    }
}

impl FontFile {
    /// The fonts in the bytes of a file.
    ///
    /// # Errors
    ///
    /// Fails for bytes that are no font, for a file that is damaged and for
    /// one that would unpack to more than 128 MiB.
    pub fn new(bytes: Vec<u8>) -> Result<Self, FontError> {
        let kind = Kind::of(&bytes).ok_or(FontError::NotAFont)?;
        let data = match kind {
            Kind::Single | Kind::Collection => bytes,
            Kind::Woff => {
                check_woff(&bytes)?;
                wuff::decompress_woff1(&bytes)
                    .map_err(|_| FontError::Damaged("preview-font-reason-unpacks-not"))?
            }
            // `wuff` has limits of its own for what is packed: 128 MiB, and
            // a hundred times the size of the file.
            Kind::Woff2 => {
                check_woff2(&bytes)?;
                wuff::decompress_woff2(&bytes)
                    .map_err(|_| FontError::Damaged("preview-font-reason-unpacks-not"))?
            }
        };
        let fonts = match FileRef::new(&data) {
            Ok(FileRef::Font(_)) => 1,
            Ok(FileRef::Collection(collection)) => collection.len().min(MAX_FONTS),
            Err(_) => return Err(FontError::Damaged("preview-font-reason-tables-unread")),
        };
        if fonts == 0 {
            return Err(FontError::Damaged("preview-font-reason-no-font"));
        }
        let file = Self { kind, data, fonts };
        file.font(0)?;
        Ok(file)
    }

    /// The kind of the file.
    #[must_use]
    pub fn kind(&self) -> Kind {
        self.kind
    }

    /// How many fonts it holds, at least one.
    #[must_use]
    pub fn fonts(&self) -> u32 {
        self.fonts
    }

    /// The font at `index`, with the tables a font cannot be shown without
    /// all there.
    ///
    /// # Errors
    ///
    /// Fails for a font that is cut off or lacks one of them.
    pub fn font(&self, index: u32) -> Result<FontRef<'_>, FontError> {
        let font = FontRef::from_index(&self.data, index)
            .map_err(|_| FontError::Damaged("preview-font-reason-tables-unread"))?;
        for record in font.table_directory().table_records() {
            let end = u64::from(record.offset()) + u64::from(record.length());
            if NEEDED.contains(&record.tag()) && end > self.data.len() as u64 {
                return Err(FontError::Damaged("preview-font-reason-cut-off"));
            }
        }
        let units = font.head().map_or(0, |head| head.units_per_em());
        if units == 0 {
            return Err(FontError::Damaged("preview-font-reason-no-size"));
        }
        if font.cmap().is_err() {
            return Err(FontError::Damaged("preview-font-reason-characters-unread"));
        }
        Ok(font)
    }
}

/// The tables the sample is drawn from.
const NEEDED: [Tag; 9] = [
    Tag::new(b"CFF "),
    Tag::new(b"CFF2"),
    Tag::new(b"cmap"),
    Tag::new(b"glyf"),
    Tag::new(b"head"),
    Tag::new(b"hhea"),
    Tag::new(b"hmtx"),
    Tag::new(b"loca"),
    Tag::new(b"maxp"),
];

/// Adds up what a WOFF file says it unpacks to, before anything is
/// unpacked: its tables may lie over each other, so that a small file could
/// ask for any amount of memory.
fn check_woff(bytes: &[u8]) -> Result<(), FontError> {
    const HEADER: usize = 44;
    const ENTRY: usize = 20;
    let damaged = || FontError::Damaged("preview-font-reason-tables-unread");
    let number = |at: usize| {
        bytes
            .get(at..at + 4)
            .and_then(|b| b.try_into().ok())
            .map(u32::from_be_bytes)
            .ok_or_else(damaged)
    };
    let tables = bytes
        .get(12..14)
        .and_then(|b| b.try_into().ok())
        .map(u16::from_be_bytes)
        .ok_or_else(damaged)?;
    if tables > MAX_TABLES {
        return Err(damaged());
    }
    let mut total = 0;
    for table in 0..usize::from(tables) {
        let entry = HEADER + table * ENTRY;
        let packed = number(entry + 8)?;
        let unpacked = number(entry + 12)?;
        total += u64::from(packed.max(unpacked));
    }
    if total > MAX_UNPACKED {
        return Err(FontError::TooLarge("preview-font-reason-unpacks-too-large"));
    }
    Ok(())
}

/// Refuses a WOFF2 file with more than [`MAX_BESIDE`] in front of what is
/// packed or behind it. The fonts of a collection are listed there, a byte
/// for each table of each font, and unpacked every one is some thirty.
fn check_woff2(bytes: &[u8]) -> Result<(), FontError> {
    let packed = bytes
        .get(20..24)
        .and_then(|b| b.try_into().ok())
        .map(u32::from_be_bytes)
        .ok_or(FontError::Damaged("preview-font-reason-cut-off"))?;
    if (bytes.len() as u64).saturating_sub(u64::from(packed)) > MAX_BESIDE {
        return Err(FontError::TooLarge("preview-font-reason-list-too-large"));
    }
    Ok(())
}
