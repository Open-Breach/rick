//! The directories (IFDs) of a TIFF file, which CR2, NEF, ARW and DNG are
//! built on and CR3 holds small ones of: where the embedded JPEGs lie, and
//! the tags of the photo.

use std::collections::{BTreeSet, VecDeque};

use types::Error;

use crate::found::Found;
use crate::photo::Field;
use crate::source::Source;

/// How many directories of one file are looked at; cameras write up to
/// eight.
const MAX_IFDS: usize = 32;

/// How many entries a directory may have; cameras write up to seventy.
const MAX_ENTRIES: u16 = 512;

/// How many further directories one entry may name.
const MAX_SUB_IFDS: usize = 16;

/// A tag of the photo with more bytes than this has nothing for a row: a
/// maker note, a colour table.
const MAX_FIELD: u64 = 2048;

/// The tags of the first directory that say something of the photo. The
/// others describe the small picture stored there.
const PHOTO_TAGS: [u16; 11] = [
    0x010e, // ImageDescription
    0x010f, // Make
    0x0110, // Model
    ORIENTATION,
    0x011a, // XResolution
    0x011b, // YResolution
    0x0128, // ResolutionUnit
    0x0131, // Software
    0x0132, // DateTime
    0x013b, // Artist
    0x8298, // Copyright
];

const NEW_SUBFILE_TYPE: u16 = 0x00fe;
const IMAGE_WIDTH: u16 = 0x0100;
const IMAGE_LENGTH: u16 = 0x0101;
const BITS_PER_SAMPLE: u16 = 0x0102;
const COMPRESSION: u16 = 0x0103;
const PHOTOMETRIC: u16 = 0x0106;
const STRIP_OFFSETS: u16 = 0x0111;
/// How the photo is turned.
pub(crate) const ORIENTATION: u16 = 0x0112;
const STRIP_BYTE_COUNTS: u16 = 0x0117;
const TILE_OFFSETS: u16 = 0x0144;
const SUB_IFDS: u16 = 0x014a;
const JPEG_OFFSET: u16 = 0x0201;
const JPEG_LENGTH: u16 = 0x0202;
/// The directory of the camera's settings.
pub(crate) const EXIF_IFD: u16 = 0x8769;
/// The directory of the position.
pub(crate) const GPS_IFD: u16 = 0x8825;
const MAKER_NOTE: u16 = 0x927c;
const INTEROP_IFD: u16 = 0xa005;
const DEFAULT_CROP_SIZE: u16 = 0xc620;

/// The start of a TIFF file, of either byte order.
pub(crate) fn is_tiff(bytes: &[u8]) -> bool {
    bytes.starts_with(b"II*\0") || bytes.starts_with(b"MM\0*")
}

/// A TIFF structure within a file: offsets count from `base`.
#[derive(Clone, Copy)]
struct Tiff {
    base: u64,
    big_endian: bool,
}

/// One entry of a directory.
#[derive(Clone, Copy)]
struct Item {
    tag: u16,
    kind: u16,
    count: u32,
    /// Where its value lies in the file.
    at: u64,
}

/// One directory: its entries, and the offset of the next one or 0.
struct Ifd {
    items: Vec<Item>,
    next: u32,
}

impl Item {
    /// The bytes of one number of the value, by the entry's type, and how
    /// many of those a value is made of. `None` for a type there is not.
    fn unit(self) -> Option<(usize, u32)> {
        match self.kind {
            1 | 2 | 6 | 7 => Some((1, 1)),
            3 | 8 => Some((2, 1)),
            4 | 9 | 11 | 13 => Some((4, 1)),
            5 | 10 => Some((4, 2)),
            12 => Some((8, 1)),
            _ => None,
        }
    }

    /// The size of the whole value.
    fn size(self) -> Option<u64> {
        let (bytes, numbers) = self.unit()?;
        Some(bytes as u64 * u64::from(numbers) * u64::from(self.count))
    }
}

impl Ifd {
    fn item(&self, tag: u16) -> Option<Item> {
        self.items.iter().copied().find(|item| item.tag == tag)
    }
}

impl Tiff {
    fn u16(self, bytes: &[u8]) -> u16 {
        let bytes = [bytes[0], bytes[1]];
        if self.big_endian {
            u16::from_be_bytes(bytes)
        } else {
            u16::from_le_bytes(bytes)
        }
    }

    fn u32(self, bytes: &[u8]) -> u32 {
        let bytes = [bytes[0], bytes[1], bytes[2], bytes[3]];
        if self.big_endian {
            u32::from_be_bytes(bytes)
        } else {
            u32::from_le_bytes(bytes)
        }
    }

    /// The TIFF structure at `base`, with the offset of its first
    /// directory.
    fn open(source: &mut Source, base: u64) -> Result<Option<(Self, u32)>, Error> {
        let Some(head) = source.header(base, 8)?.filter(|head| is_tiff(head)) else {
            return Ok(None);
        };
        let tiff = Self {
            base,
            big_endian: head[0] == b'M',
        };
        Ok(Some((tiff, tiff.u32(&head[4..]))))
    }

    /// The directory at `offset`, `None` where there is none.
    fn ifd(self, source: &mut Source, offset: u32) -> Result<Option<Ifd>, Error> {
        let at = self.base + u64::from(offset);
        let Some(count) = source.header(at, 2)?.map(|bytes| self.u16(&bytes)) else {
            return Ok(None);
        };
        if count == 0 || count > MAX_ENTRIES {
            return Ok(None);
        }
        let len = usize::from(count) * 12;
        let Some(bytes) = source.header(at + 2, len + 4)? else {
            return Ok(None);
        };
        let items = bytes[..len]
            .as_chunks::<12>()
            .0
            .iter()
            .zip(0..)
            .map(|(entry, index): (_, u64)| {
                let mut item = Item {
                    tag: self.u16(&entry[..]),
                    kind: self.u16(&entry[2..]),
                    count: self.u32(&entry[4..]),
                    at: at + 2 + index * 12 + 8,
                };
                if item.size().is_some_and(|size| size > 4) {
                    item.at = self.base + u64::from(self.u32(&entry[8..]));
                }
                item
            })
            .collect();
        Ok(Some(Ifd {
            items,
            next: self.u32(&bytes[len..]),
        }))
    }

    /// The first `most` whole numbers of an entry; none where it holds no
    /// such numbers. A fraction is rounded down.
    fn numbers(self, source: &mut Source, item: Item, most: usize) -> Result<Vec<u32>, Error> {
        let size = match item.kind {
            3 => 2,
            4 | 13 => 4,
            5 => 8,
            _ => return Ok(Vec::new()),
        };
        let count = most.min(usize::try_from(item.count).unwrap_or(usize::MAX));
        let bytes = source.header(item.at, count * size)?.unwrap_or_default();
        Ok(bytes
            .chunks_exact(size)
            .map(|number| match size {
                2 => u32::from(self.u16(number)),
                4 => self.u32(number),
                _ => self
                    .u32(number)
                    .checked_div(self.u32(&number[4..]))
                    .unwrap_or(0),
            })
            .collect())
    }

    /// The one whole number of an entry of `ifd`.
    fn number(self, source: &mut Source, ifd: &Ifd, tag: u16) -> Result<Option<u32>, Error> {
        match ifd.item(tag) {
            Some(item) if item.count == 1 => Ok(self.numbers(source, item, 1)?.first().copied()),
            _ => Ok(None),
        }
    }

    /// The entries of `ifd` that `wanted` picks, with their values, the
    /// lowest byte of a number first.
    fn fields(
        self,
        source: &mut Source,
        ifd: &Ifd,
        wanted: impl Fn(u16) -> bool,
    ) -> Result<Vec<Field>, Error> {
        let mut fields = Vec::new();
        for item in ifd.items.iter().filter(|item| wanted(item.tag)) {
            let (Some((unit, _)), Some(size)) = (item.unit(), item.size()) else {
                continue;
            };
            let len = match usize::try_from(size) {
                Ok(len) if (1..=MAX_FIELD).contains(&size) => len,
                _ => continue,
            };
            let Some(mut data) = source.header(item.at, len)? else {
                continue;
            };
            if self.big_endian {
                data.chunks_exact_mut(unit).for_each(<[u8]>::reverse);
            }
            fields.push(Field::new(item.tag, item.kind, item.count, data));
        }
        Ok(fields)
    }
}

/// The tags that `wanted` picks of the TIFF structure at `base`, whose first
/// directory holds nothing else, as a CR3 has them.
pub(crate) fn fields(
    source: &mut Source,
    base: u64,
    wanted: fn(u16) -> bool,
) -> Result<Vec<Field>, Error> {
    if let Some((tiff, first)) = Tiff::open(source, base)?
        && let Some(ifd) = tiff.ifd(source, first)?
    {
        return tiff.fields(source, &ifd, wanted);
    }
    Ok(Vec::new())
}

/// Whether a tag of the first directory says something of the photo.
pub(crate) fn is_photo(tag: u16) -> bool {
    PHOTO_TAGS.contains(&tag)
}

/// Whether a tag of the camera's settings has something for a row.
pub(crate) fn is_setting(tag: u16) -> bool {
    !matches!(tag, MAKER_NOTE | INTEROP_IFD)
}

/// Looks through every directory of the file. `None` where not even the
/// first can be read.
pub(crate) fn read(source: &mut Source) -> Result<Option<Found>, Error> {
    let Some((tiff, first)) = Tiff::open(source, 0)? else {
        return Ok(None);
    };
    let mut found = Found::default();
    let mut waiting = VecDeque::from([first]);
    let mut seen = BTreeSet::new();
    while let Some(offset) = waiting.pop_front() {
        // A directory may name one that names it.
        if seen.len() >= MAX_IFDS || !seen.insert(offset) {
            continue;
        }
        let Some(ifd) = tiff.ifd(source, offset)? else {
            if offset == first {
                return Ok(None);
            }
            found.broken = true;
            continue;
        };
        if offset == first {
            photo(tiff, source, &ifd, &mut found)?;
        }
        pictures(tiff, source, &ifd, &mut found)?;
        if let Some(item) = ifd.item(SUB_IFDS) {
            waiting.extend(tiff.numbers(source, item, MAX_SUB_IFDS)?);
        }
        if ifd.next != 0 {
            waiting.push_back(ifd.next);
        }
    }
    Ok(Some(found))
}

/// The tags of the photo: of the first directory, and of the two it names.
fn photo(tiff: Tiff, source: &mut Source, ifd: &Ifd, found: &mut Found) -> Result<(), Error> {
    let photo = &mut found.photo;
    photo.main = tiff.fields(source, ifd, is_photo)?;
    for (tag, fields) in [
        (EXIF_IFD, &mut photo.settings),
        (GPS_IFD, &mut photo.position),
    ] {
        if let Some(offset) = tiff.number(source, ifd, tag)?
            && let Some(ifd) = tiff.ifd(source, offset)?
        {
            *fields = tiff.fields(source, &ifd, is_setting)?;
        }
    }
    // Some cameras write the date and the exposure here.
    let known: Vec<u16> = photo.settings.iter().map(|field| field.tag).collect();
    let more = tiff.fields(source, ifd, |tag| {
        matches!(tag, 0x829a..=0x829d | 0x8822..=0x8827 | 0x9000..=0x920a)
            && tag != GPS_IFD
            && !known.contains(&tag)
    })?;
    photo.settings.extend(more);
    Ok(())
}

/// What a directory says of a picture: the size of the raw one, or where a
/// JPEG lies.
fn pictures(tiff: Tiff, source: &mut Source, ifd: &Ifd, found: &mut Found) -> Result<(), Error> {
    if tiff.number(source, ifd, NEW_SUBFILE_TYPE)? == Some(0) {
        if let Some(item) = ifd.item(DEFAULT_CROP_SIZE)
            && let [width, height] = tiff.numbers(source, item, 2)?[..]
        {
            found.crop = larger(found.crop, (width, height));
        }
        if let Some(width) = tiff.number(source, ifd, IMAGE_WIDTH)?
            && let Some(height) = tiff.number(source, ifd, IMAGE_LENGTH)?
        {
            found.raw = larger(found.raw, (width, height));
        }
    }
    // The colours of a sensor, a mask or a depth map are no picture, though
    // DNG packs them as JPEGs too.
    if tiff
        .number(source, ifd, PHOTOMETRIC)?
        .is_some_and(|kind| !matches!(kind, 0..=2 | 6))
    {
        return Ok(());
    }
    if let Some(at) = tiff.number(source, ifd, JPEG_OFFSET)?
        && let Some(len) = tiff.number(source, ifd, JPEG_LENGTH)?
    {
        found.picture(source, tiff.base + u64::from(at), u64::from(len))?;
    }
    if matches!(tiff.number(source, ifd, COMPRESSION)?, Some(6 | 7))
        && ifd.item(TILE_OFFSETS).is_none()
        && let Some(at) = tiff.number(source, ifd, STRIP_OFFSETS)?
        && let Some(len) = tiff.number(source, ifd, STRIP_BYTE_COUNTS)?
    {
        found.picture(source, tiff.base + u64::from(at), u64::from(len))?;
    }
    // Some write their small picture without compression, and a few no JPEG:
    // red, green and blue of a byte each, in one piece.
    if tiff.number(source, ifd, NEW_SUBFILE_TYPE)? == Some(1)
        && tiff.number(source, ifd, COMPRESSION)? == Some(1)
        && tiff.number(source, ifd, PHOTOMETRIC)? == Some(2)
        && let Some(bits) = ifd.item(BITS_PER_SAMPLE)
        && tiff.numbers(source, bits, 4)? == [8, 8, 8]
        && let Some(width) = tiff.number(source, ifd, IMAGE_WIDTH)?
        && let Some(height) = tiff.number(source, ifd, IMAGE_LENGTH)?
        && let Some(at) = tiff.number(source, ifd, STRIP_OFFSETS)?
        && let Some(len) = tiff.number(source, ifd, STRIP_BYTE_COUNTS)?
    {
        let at = tiff.base + u64::from(at);
        found.plain(source, at, (width, height), len.into());
    }
    Ok(())
}

/// The larger of two sizes by their area; one without an area is none.
fn larger(known: Option<(u32, u32)>, new: (u32, u32)) -> Option<(u32, u32)> {
    let area = |(width, height): (u32, u32)| u64::from(width) * u64::from(height);
    [known, Some(new)]
        .into_iter()
        .flatten()
        .filter(|size| area(*size) > 0)
        .max_by_key(|size| area(*size))
}
