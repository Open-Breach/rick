//! RAW files for the tests, made as cameras make them but a few KiB small:
//! one of each format ([`photo`]), and the parts to make odd ones of
//! ([`Tiff`], [`boxed`]).
//!
//! Every photo holds pictures of three sizes. Their quarters are red,
//! green, blue and white, row by row, as the camera's sensor saw them; the
//! smallest has black bars, as the ones of cameras do.

use std::io::Cursor;

use image::{ImageFormat, Rgb, RgbImage};

/// Width and height of the largest embedded picture of [`photo`].
pub const LARGE: (u32, u32) = (240, 160);

/// Width and height of the picture of middle size.
pub const MIDDLE: (u32, u32) = (120, 80);

/// A value of a TIFF directory.
#[derive(Debug, Clone)]
pub enum Value {
    /// A text.
    Text(&'static str),
    /// Numbers of two bytes.
    Short(Vec<u16>),
    /// Numbers of four bytes, or offsets.
    Long(Vec<u32>),
    /// Fractions.
    Ratio(Vec<(u32, u32)>),
}

/// A TIFF file in the making.
#[derive(Debug)]
pub struct Tiff {
    big_endian: bool,
    bytes: Vec<u8>,
}

impl Tiff {
    /// The header, of either byte order, and with the mark of a CR2.
    #[must_use]
    pub fn new(big_endian: bool, cr2: bool) -> Self {
        let head = if big_endian { b"MM\0*" } else { b"II*\0" };
        let mut bytes = head.to_vec();
        bytes.extend([0; 4]);
        if cr2 {
            bytes.extend(b"CR\x02\0\0\0\0\0");
        }
        Self { big_endian, bytes }
    }

    /// Adds bytes and answers where they lie.
    pub fn add(&mut self, bytes: &[u8]) -> u32 {
        let at = len(&self.bytes);
        self.bytes.extend(bytes);
        at
    }

    fn short(&self, number: u16) -> [u8; 2] {
        if self.big_endian {
            number.to_be_bytes()
        } else {
            number.to_le_bytes()
        }
    }

    fn long(&self, number: u32) -> [u8; 4] {
        if self.big_endian {
            number.to_be_bytes()
        } else {
            number.to_le_bytes()
        }
    }

    /// Adds a directory, `next` being the offset of the one after it, and
    /// answers where it lies.
    pub fn dir(&mut self, entries: &[(u16, Value)], next: u32) -> u32 {
        let mut dir = self
            .short(u16::try_from(entries.len()).unwrap_or(0))
            .to_vec();
        for (tag, value) in entries {
            let (kind, count, mut data): (u16, usize, Vec<u8>) = match value {
                Value::Text(text) => (2, text.len() + 1, [text.as_bytes(), &[0]].concat()),
                Value::Short(numbers) => (
                    3,
                    numbers.len(),
                    numbers.iter().flat_map(|n| self.short(*n)).collect(),
                ),
                Value::Long(numbers) => (
                    4,
                    numbers.len(),
                    numbers.iter().flat_map(|n| self.long(*n)).collect(),
                ),
                Value::Ratio(numbers) => (
                    5,
                    numbers.len(),
                    numbers
                        .iter()
                        .flat_map(|(a, b)| [self.long(*a), self.long(*b)].concat())
                        .collect(),
                ),
            };
            if data.len() > 4 {
                let at = self.add(&data);
                data = self.long(at).to_vec();
            }
            data.resize(4, 0);
            dir.extend(self.short(*tag));
            dir.extend(self.short(kind));
            dir.extend(self.long(u32::try_from(count).unwrap_or(0)));
            dir.extend(data);
        }
        dir.extend(self.long(next));
        self.add(&dir)
    }

    /// The file, whose first directory lies at `first`.
    #[must_use]
    pub fn finish(mut self, first: u32) -> Vec<u8> {
        let first = self.long(first);
        self.bytes[4..8].copy_from_slice(&first);
        self.bytes
    }
}

fn len(bytes: &[u8]) -> u32 {
    u32::try_from(bytes.len()).unwrap_or(u32::MAX)
}

/// A JPEG whose quarters are red, green, blue and white, between black bars
/// at the top and the bottom of `bars` pixels each.
#[must_use]
pub fn jpeg((width, height): (u32, u32), bars: u32) -> Vec<u8> {
    let picture = RgbImage::from_fn(width, height, |x, y| {
        if y < bars || y >= height - bars {
            return Rgb([0, 0, 0]);
        }
        match (x < width / 2, y < height / 2) {
            (true, true) => Rgb([255, 0, 0]),
            (false, true) => Rgb([0, 255, 0]),
            (true, false) => Rgb([0, 0, 255]),
            (false, false) => Rgb([255, 255, 255]),
        }
    });
    let mut bytes = Cursor::new(Vec::new());
    // Writing to memory does not fail.
    let _ = picture.write_to(&mut bytes, ImageFormat::Jpeg);
    bytes.into_inner()
}

/// The start of a lossless JPEG, as the raw data of the sensor is packed.
#[must_use]
pub fn sensor_data() -> Vec<u8> {
    let mut bytes = vec![0xff, 0xd8, 0xff, 0xc3, 0, 17, 14];
    bytes.extend([0x10, 0, 0x10, 0, 3, 1, 0x11, 0, 2, 0x11, 0, 3, 0x11, 0]);
    bytes.resize(4096, 0x5a);
    bytes
}

/// `jpeg` with an EXIF block of its own that says it is to be turned.
#[must_use]
pub fn turned_jpeg(jpeg: &[u8], turn: u16) -> Vec<u8> {
    let mut block = Tiff::new(false, false);
    let dir = block.dir(&[(0x0112, Value::Short(vec![turn]))], 0);
    let block = [b"Exif\0\0".as_slice(), &block.finish(dir)].concat();
    let size = u16::try_from(block.len() + 2).unwrap_or(2).to_be_bytes();
    [&jpeg[..2], &[0xff, 0xe1], &size, &block, &jpeg[2..]].concat()
}

/// The tags of the camera, with the turn of the photo.
fn camera(make: &'static str, model: &'static str, turn: u16) -> Vec<(u16, Value)> {
    vec![
        (0x010f, Value::Text(make)),
        (0x0110, Value::Text(model)),
        (0x0112, Value::Short(vec![turn])),
    ]
}

/// The tags of the settings; `size` where the camera says there how large
/// the photo is.
fn settings(size: Option<(u32, u32)>) -> Vec<(u16, Value)> {
    let mut tags = vec![
        (0x829a, Value::Ratio(vec![(10, 2500)])),
        (0x829d, Value::Ratio(vec![(28, 10)])),
        (0x8827, Value::Short(vec![400])),
        (0x9003, Value::Text("2026:11:06 12:34:56")),
        (0x920a, Value::Ratio(vec![(35, 1)])),
    ];
    if let Some((width, height)) = size {
        tags.push((0xa002, Value::Long(vec![width])));
        tags.push((0xa003, Value::Long(vec![height])));
    }
    tags.push((0xa434, Value::Text("Rick 24-70mm F2.8")));
    tags
}

/// The tags that say where a JPEG lies: as the camera's preview, or as the
/// one strip of a picture of its own.
fn place(strip: bool, at: u32, jpeg: &[u8]) -> Vec<(u16, Value)> {
    let (compression, start, size) = if strip {
        (7, 0x0111, 0x0117)
    } else {
        (6, 0x0201, 0x0202)
    };
    let mut tags = vec![
        (0x0103, Value::Short(vec![compression])),
        (start, Value::Long(vec![at])),
        (size, Value::Long(vec![len(jpeg)])),
    ];
    if strip {
        tags.push((0x0106, Value::Short(vec![6])));
    }
    tags
}

/// A box of a CR3 with these parts.
#[must_use]
pub fn boxed(kind: [u8; 4], parts: &[&[u8]]) -> Vec<u8> {
    let body = parts.concat();
    let size = u32::try_from(8 + body.len()).unwrap_or(0);
    [&size.to_be_bytes(), kind.as_slice(), &body].concat()
}

/// A photo of the format, `cr2`, `cr3`, `nef`, `arw` or `dng`, that is to
/// be turned as the EXIF orientation `turn` says. Where the format allows,
/// the largest picture says so of itself as well.
#[must_use]
pub fn photo(format: &str, turn: u16) -> Vec<u8> {
    let large = turned_jpeg(&jpeg(LARGE, 0), turn);
    let (middle, small) = (jpeg(MIDDLE, 0), jpeg((40, 30), 2));
    match format {
        "cr3" => cr3(turn, &large, &middle, &small),
        "cr2" => cr2(turn, &large, &small),
        "arw" => arw(turn, &large, &middle, &small),
        _ => sub_dirs(format == "nef", turn, &large, &middle, &small),
    }
}

/// Four directories in a chain: the largest picture, the smallest, a strip
/// of plain pixels, and the raw data as a lossless JPEG.
fn cr2(turn: u16, large: &[u8], small: &[u8]) -> Vec<u8> {
    let mut file = Tiff::new(false, true);
    let raw = file.add(&sensor_data());
    let raw = file.dir(&place(true, raw, &sensor_data())[..3], 0);
    let pixels = file.add(&[7; 300]);
    let pixels = file.dir(
        &[
            (0x0103, Value::Short(vec![6])),
            (0x0111, Value::Long(vec![pixels])),
            (0x0117, Value::Long(vec![300])),
        ],
        raw,
    );
    let at = file.add(small);
    let next = file.dir(&place(false, at, small), pixels);
    let settings = file.dir(&settings(Some((6000, 4000))), 0);
    let at = file.add(large);
    let mut first = camera("Canon", "Canon EOS R0", turn);
    first.extend(place(true, at, large));
    first.push((0x8769, Value::Long(vec![settings])));
    let first = file.dir(&first, next);
    file.finish(first)
}

/// The first directory with the picture of middle size, further ones for
/// the smallest and the largest, and the raw data in one of its own.
fn arw(turn: u16, large: &[u8], middle: &[u8], small: &[u8]) -> Vec<u8> {
    let mut file = Tiff::new(false, false);
    let at = file.add(large);
    let last = file.dir(&place(false, at, large), 0);
    let at = file.add(small);
    let next = file.dir(&place(false, at, small), last);
    let raw = file.dir(
        &[
            (0x00fe, Value::Long(vec![0])),
            (0x0100, Value::Short(vec![6048])),
            (0x0101, Value::Short(vec![4024])),
            (0x0103, Value::Short(vec![32767])),
            (0x0106, Value::Short(vec![32803])),
        ],
        0,
    );
    let settings = file.dir(&settings(Some((6000, 4000))), 0);
    let at = file.add(middle);
    let mut first = camera("SONY", "ILCE-0", turn);
    first.extend(place(false, at, middle));
    first.push((0x014a, Value::Long(vec![raw])));
    first.push((0x8769, Value::Long(vec![settings])));
    let first = file.dir(&first, next);
    file.finish(first)
}

/// NEF and DNG: a few plain pixels first, and directories under it for the
/// JPEGs and the raw data, which a DNG packs as a lossless JPEG.
fn sub_dirs(nef: bool, turn: u16, large: &[u8], middle: &[u8], small: &[u8]) -> Vec<u8> {
    let mut file = Tiff::new(nef, false);
    let mut subs = Vec::new();
    for jpeg in [small, large, middle] {
        let at = file.add(jpeg);
        let mut tags = vec![(0x00fe, Value::Long(vec![1]))];
        tags.extend(place(!nef, at, jpeg));
        subs.push(file.dir(&tags, 0));
    }
    let at = file.add(&sensor_data());
    let mut raw = vec![
        (0x00fe, Value::Long(vec![0])),
        (0x0100, Value::Long(vec![6064])),
        (0x0101, Value::Long(vec![4040])),
        (0x0103, Value::Short(vec![if nef { 34713 } else { 7 }])),
        (0x0106, Value::Short(vec![32803])),
        (0x0111, Value::Long(vec![at])),
        (0x0117, Value::Long(vec![len(&sensor_data())])),
    ];
    if !nef {
        raw.push((0xc620, Value::Ratio(vec![(12000, 2), (4000, 1)])));
    }
    subs.insert(1, file.dir(&raw, 0));
    let settings = file.dir(&settings(None), 0);
    let mut first = if nef {
        camera("NIKON CORPORATION", "NIKON Z 0", turn)
    } else {
        camera("LEICA CAMERA AG", "LEICA M0", turn)
    };
    first.push((0x00fe, Value::Long(vec![1])));
    first.push((0x0100, Value::Long(vec![160])));
    first.push((0x0101, Value::Long(vec![120])));
    first.push((0x014a, Value::Long(subs)));
    first.push((0x8769, Value::Long(vec![settings])));
    let first = file.dir(&first, 0);
    file.finish(first)
}

/// The boxes of a CR3: the tags and the smallest picture in `moov`, the one
/// of middle size in a box of its own, the largest as the first track of
/// the media data and the raw data as the second.
fn cr3(turn: u16, large: &[u8], middle: &[u8], small: &[u8]) -> Vec<u8> {
    let tags = |tags: &[(u16, Value)]| {
        let mut file = Tiff::new(false, false);
        let first = file.dir(tags, 0);
        file.finish(first)
    };
    let framed = |kind, version: &[u8], jpeg: &[u8]| {
        let size = len(jpeg).to_be_bytes();
        boxed(kind, &[version, &[0, 1, 0, 1], &size, jpeg])
    };
    let track = |at: usize, jpeg: &[u8]| {
        let at = u64::try_from(at).unwrap_or(0).to_be_bytes();
        let one = [0, 0, 0, 1];
        let table = [
            boxed(
                *b"stsz",
                &[&[0; 4], &[0; 4], &one, &len(jpeg).to_be_bytes()],
            ),
            boxed(*b"co64", &[&[0; 4], &one, &at]),
        ];
        let table = boxed(*b"stbl", &[&table.concat()]);
        let media = boxed(*b"mdia", &[&boxed(*b"minf", &[&table])]);
        boxed(*b"trak", &[&boxed(*b"tkhd", &[&[0; 8]]), &media])
    };
    let head = boxed(*b"ftyp", &[b"crx ", &[0, 0, 0, 1], b"crx isom"]);
    let canon = b"\x85\xc0\xb6\x87\x82\x0f\x11\xe0\x81\x11\xf4\xce\x46\x2b\x6a\x48";
    let preview = b"\xea\xf4\x2b\x5e\x1c\x98\x4b\x88\xb9\xfb\xb7\xdc\x40\x6e\x4d\x16";
    let moov = |start: usize| {
        let facts = [
            boxed(*b"CMT1", &[&tags(&camera("Canon", "Canon EOS R0", turn))]),
            boxed(*b"CMT2", &[&tags(&settings(Some((6000, 4000))))]),
            framed(*b"THMB", &[0; 4], small),
        ];
        let facts = boxed(*b"uuid", &[canon, &facts.concat()]);
        let tracks = [
            track(start, large),
            track(start + large.len(), &sensor_data()),
        ];
        boxed(*b"moov", &[&facts, &tracks.concat()])
    };
    let middle = framed(*b"PRVW", &[0; 6], middle);
    let middle = boxed(*b"uuid", &[preview, &[0; 8], &middle]);
    let start = head.len() + moov(0).len() + middle.len() + 8;
    let data = boxed(*b"mdat", &[large, &sensor_data()]);
    [head, moov(start), middle, data].concat()
}
