//! The boxes of a CR3, which is built like an MP4: where its JPEGs and the
//! small TIFF structures with its tags lie.

use types::Error;

use crate::found::Found;
use crate::source::Source;
use crate::tiff::{self, is_photo, is_setting};

/// How many boxes are looked at inside one other; cameras write up to
/// eleven.
const MAX_BOXES: usize = 64;

/// The box of `moov` with the tags and the smallest picture.
const CANON: [u8; 16] = *b"\x85\xc0\xb6\x87\x82\x0f\x11\xe0\x81\x11\xf4\xce\x46\x2b\x6a\x48";

/// The box with the picture of middle size.
const PREVIEW: [u8; 16] = *b"\xea\xf4\x2b\x5e\x1c\x98\x4b\x88\xb9\xfb\xb7\xdc\x40\x6e\x4d\x16";

/// The start of a CR3: a file type box of Canon's brand.
pub(crate) fn is_cr3(bytes: &[u8]) -> bool {
    bytes.get(4..12) == Some(b"ftypcrx ")
}

/// A box: what it is, and where its content starts and ends.
#[derive(Clone, Copy)]
struct Part {
    kind: [u8; 4],
    /// Of a box of the kind `uuid`.
    uuid: Option<[u8; 16]>,
    start: u64,
    end: u64,
}

/// The boxes from `at` to `end`. One that is longer than what holds it is
/// the last, and marks the file as broken; its end may lie after that of the
/// file.
fn parts(
    source: &mut Source,
    mut at: u64,
    end: u64,
    found: &mut Found,
) -> Result<Vec<Part>, Error> {
    let mut parts = Vec::new();
    while parts.len() < MAX_BOXES && end.saturating_sub(at) >= 8 {
        let Some(head) = source.header(at, 8)? else {
            found.broken = true;
            break;
        };
        let mut start = at + 8;
        let mut size = u64::from(be32(&head));
        // No size: up to the end. One: the size follows in eight bytes.
        if size == 0 {
            size = end - at;
        } else if size == 1 {
            let long = source.header(start, 8)?;
            size = long.map_or(0, |long| {
                u64::from(be32(&long)) << 32 | u64::from(be32(&long[4..]))
            });
            start += 8;
        }
        let kind = [head[4], head[5], head[6], head[7]];
        let mut uuid = None;
        if kind == *b"uuid" {
            uuid = source.header(start, 16)?.and_then(|id| id.try_into().ok());
            start += 16;
        }
        let stop = at.saturating_add(size);
        if stop < start {
            found.broken = true;
            break;
        }
        if stop > end {
            found.broken = true;
        }
        parts.push(Part {
            kind,
            uuid,
            start,
            end: stop,
        });
        at = stop;
    }
    Ok(parts)
}

/// Four bytes as a number.
fn be32(bytes: &[u8]) -> u32 {
    u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

/// Looks through the boxes of the file. `None` where there is no `moov`,
/// the box that says what is where.
pub(crate) fn read(source: &mut Source) -> Result<Option<Found>, Error> {
    let mut found = Found::default();
    let top = parts(source, 0, source.size(), &mut found)?;
    let Some(moov) = top.iter().find(|part| part.kind == *b"moov") else {
        return Ok(None);
    };
    for part in parts(source, moov.start, moov.end, &mut found)? {
        if part.uuid == Some(CANON) {
            for part in parts(source, part.start, part.end, &mut found)? {
                match &part.kind {
                    b"CMT1" => found.photo.main = tiff::fields(source, part.start, is_photo)?,
                    b"CMT2" => found.photo.settings = tiff::fields(source, part.start, is_setting)?,
                    b"CMT4" => found.photo.position = tiff::fields(source, part.start, is_setting)?,
                    b"THMB" => framed(source, part, &mut found)?,
                    _ => {}
                }
            }
        } else if part.kind == *b"trak" {
            track(source, part, &mut found)?;
        }
    }
    for part in top.iter().filter(|part| part.uuid == Some(PREVIEW)) {
        // Eight bytes come before the box.
        for part in parts(source, part.start + 8, part.end, &mut found)? {
            if part.kind == *b"PRVW" {
                framed(source, part, &mut found)?;
            }
        }
    }
    Ok(Some(found))
}

/// The JPEG in a box of its own, after a few numbers whose order differs
/// from one version to the next.
fn framed(source: &mut Source, part: Part, found: &mut Found) -> Result<(), Error> {
    let len = usize::try_from(part.end - part.start).map_or(32, |len| len.min(32));
    let head = source.header(part.start, len)?.unwrap_or_default();
    let jpeg = head
        .windows(3)
        .zip(0..)
        .find(|(start, _)| *start == [0xff, 0xd8, 0xff]);
    if let Some((_, skip)) = jpeg {
        let at = part.start + skip;
        found.picture(source, at, part.end - at)?;
    }
    Ok(())
}

/// The first sample of a track: the largest JPEG is one, and the raw data,
/// which is no JPEG, the others.
fn track(source: &mut Source, part: Part, found: &mut Found) -> Result<(), Error> {
    let mut inside = part;
    for kind in [b"mdia", b"minf", b"stbl"] {
        let parts = parts(source, inside.start, inside.end, found)?;
        let Some(part) = parts.into_iter().find(|part| part.kind == *kind) else {
            return Ok(());
        };
        inside = part;
    }
    let (mut at, mut len) = (None, None);
    for part in parts(source, inside.start, inside.end, found)? {
        // Each a version, then a number, the count and the first value; the
        // sizes have the size of every sample first, or none.
        let Some(table) = source.header(part.start, 16)? else {
            continue;
        };
        match &part.kind {
            b"stsz" if be32(&table[4..]) != 0 => len = Some(be32(&table[4..])),
            b"stsz" if be32(&table[8..]) != 0 => len = Some(be32(&table[12..])),
            b"stco" if be32(&table[4..]) != 0 => at = Some(u64::from(be32(&table[8..]))),
            b"co64" if be32(&table[4..]) != 0 => {
                at = Some(u64::from(be32(&table[8..])) << 32 | u64::from(be32(&table[12..])));
            }
            _ => {}
        }
    }
    if let (Some(at), Some(len)) = (at, len) {
        found.picture(source, at, len.into())?;
    }
    Ok(())
}
