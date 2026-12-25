//! AVIF: the container read here, the pictures in it decoded by
//! `avif-decode` on `rav1d`, in Rust.
//!
//! An AVIF is a HEIF file: *items* (pictures coded in AV1, or a grid put
//! together of others) with *properties* (size, turn, mirror) and references
//! between them (this one is the transparency of that one). The decoder
//! takes a file with one picture and its transparency and says nothing of
//! the turn, so the container is read here and [`decode`] hands the decoder
//! one such file per coded picture. That covers large photos stored as a
//! grid, and the still picture an animated AVIF begins with.
//!
//! The turn and the mirroring of the container are the picture's; the EXIF
//! orientation, which most files carry as well, is not applied again.

use std::collections::{HashMap, HashSet};

use image::{Rgba, RgbaImage, imageops};

use crate::Orientation;

/// A picture above this is not decoded: 512 MiB as RGBA, the limit the
/// `image` crate sets for the other formats.
const MAX_PIXELS: u64 = 512 * 1024 * 1024 / 4;

/// The smallest tile of a grid the format allows, in pixels.
const MIN_TILE: u32 = 64;

/// The most tiles a grid is put together from. Encoders make tiles of 256
/// pixels a side and more, of which the largest picture has 2048; each tile
/// starts a decoder, and 65536 of them would take a minute.
const MAX_TILES: usize = 4096;

/// The auxiliary type of an item that is the transparency of another.
const ALPHA: &[u8] = b"urn:mpeg:mpegB:cicp:systems:auxiliary:alpha";

/// What a file that does not hold together says.
const DAMAGED: &str = "the AVIF is damaged or cut short";

/// Whether the first bytes are those of an AVIF, still or animated: its
/// brand, or the general one of the container with it among the compatible.
#[must_use]
pub fn is_avif(sniff: &[u8]) -> bool {
    let is_brand = |brand: &[u8]| brand == b"avif" || brand == b"avis";
    let Some((_, body)) = Boxes(sniff).next_open().filter(|b| &b.0 == b"ftyp") else {
        return false;
    };
    let Some(major) = body.get(..4) else {
        return false;
    };
    is_brand(major)
        || (matches!(major, b"mif1" | b"msf1" | b"miaf")
            && body.get(8..).is_some_and(|compatible| {
                compatible.as_chunks::<4>().0.iter().any(|b| is_brand(b))
            }))
}

/// What the container says of the picture, before any pixel is decoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    /// Width and height, cut to size but before the turn.
    pub stored: (u32, u32),
    /// The turn and the mirroring, as the EXIF orientation of the same.
    pub orientation: Orientation,
}

impl Header {
    /// Reads the container of `bytes`.
    ///
    /// # Errors
    ///
    /// A message when the container is damaged or has no still picture.
    pub fn read(bytes: &[u8]) -> Result<Self, String> {
        let container = Container::read(bytes).ok_or(DAMAGED)?;
        let id = container.primary.ok_or("the AVIF has no still picture")?;
        Ok(Self {
            stored: {
                let size = container.size(id).ok_or(DAMAGED)?;
                container
                    .crop(id, size)
                    .map_or(size, |c| (c.width, c.height))
            },
            orientation: container.orientation(id),
        })
    }
}

/// Decodes the picture at its native size, cut to size but not yet turned.
///
/// # Errors
///
/// A message when the file is damaged, too large or of a kind the decoder
/// does not know.
pub fn decode(bytes: &[u8]) -> Result<RgbaImage, String> {
    let container = Container::read(bytes).ok_or(DAMAGED)?;
    let id = container.primary.ok_or("the AVIF has no still picture")?;
    let (width, height) = container.size(id).ok_or(DAMAGED)?;
    check_size(width, height)?;
    let mut picture = if container.kind(id) == Some(*b"grid") {
        decode_grid(&container, id)?
    } else {
        let alpha = container.alpha_of(id);
        container.decode_item(id, alpha, container.is_premultiplied(id, alpha))?
    };
    Ok(match container.crop(id, picture.dimensions()) {
        Some(c) => imageops::crop(&mut picture, c.x, c.y, c.width, c.height).to_image(),
        None => picture,
    })
}

/// Decodes the tiles of a grid and puts them together.
fn decode_grid(container: &Container, id: u32) -> Result<RgbaImage, String> {
    let alpha = container.alpha_of(id);
    let premultiplied = container.is_premultiplied(id, alpha);
    let grid = container.grid(id).ok_or(DAMAGED)?;
    // The transparency of a grid is a grid of the same tiles.
    let alphas = match alpha {
        Some(alpha) => {
            let alphas = container.grid(alpha).ok_or(DAMAGED)?;
            if (alphas.columns, alphas.tiles.len()) != (grid.columns, grid.tiles.len()) {
                return Err(DAMAGED.to_owned());
            }
            Some(alphas.tiles)
        }
        None => None,
    };
    check_size(grid.width, grid.height)?;
    if grid.tiles.len() > MAX_TILES {
        return Err(format!("the AVIF has too many tiles: {}", grid.tiles.len()));
    }
    let mut picture = RgbaImage::new(grid.width, grid.height);
    let mut tile_size = None;
    for (index, tile) in grid.tiles.iter().enumerate() {
        let alpha = match &alphas {
            Some(alphas) => alphas.get(index).copied(),
            None => container.alpha_of(*tile),
        };
        let premultiplied = premultiplied || container.is_premultiplied(*tile, alpha);
        let decoded = container.decode_item(*tile, alpha, premultiplied)?;
        let (w, h) = *tile_size.get_or_insert(decoded.dimensions());
        let (column, row) = (index % grid.columns, index / grid.columns);
        let place = |at: usize, size: u32| i64::try_from(at).ok().map(|at| at * i64::from(size));
        let (Some(x), Some(y)) = (place(column, w), place(row, h)) else {
            return Err(DAMAGED.to_owned());
        };
        // Tiles are of one size and none lies outside the picture.
        if decoded.dimensions() != (w, h)
            || w.min(h) < MIN_TILE
            || x >= i64::from(grid.width)
            || y >= i64::from(grid.height)
        {
            return Err(DAMAGED.to_owned());
        }
        imageops::replace(&mut picture, &decoded, x, y);
    }
    Ok(picture)
}

/// Refuses a picture above [`MAX_PIXELS`], or without a pixel.
fn check_size(width: u32, height: u32) -> Result<(), String> {
    match u64::from(width) * u64::from(height) {
        0 => Err(DAMAGED.to_owned()),
        pixels if pixels > MAX_PIXELS => {
            Err(format!("the AVIF is too large: {width} × {height} pixels"))
        }
        _ => Ok(()),
    }
}

/// A box: its type and what is in it.
type Box4<'a> = ([u8; 4], &'a [u8]);

/// The boxes that follow each other in some bytes. Ends at the first that
/// does not fit.
struct Boxes<'a>(&'a [u8]);

impl<'a> Boxes<'a> {
    /// The type, the length of the header and that of the box, at the start
    /// of what is left. A length of 0 reaches to the end.
    fn header(&self) -> Option<([u8; 4], usize, usize)> {
        let mut bytes = Bytes(self.0);
        let short = bytes.uint(4)?;
        let kind = bytes.array::<4>()?;
        let (header, size) = match short {
            0 => (8, self.0.len()),
            1 => (16, usize::try_from(bytes.uint(8)?).ok()?),
            _ => (8, usize::try_from(short).ok()?),
        };
        (size >= header).then_some((kind, header, size))
    }

    /// The first box, also where only its beginning is there.
    fn next_open(&self) -> Option<Box4<'a>> {
        let (kind, header, size) = self.header()?;
        Some((kind, self.0.get(header..size.min(self.0.len()))?))
    }
}

impl<'a> Iterator for Boxes<'a> {
    type Item = Box4<'a>;

    fn next(&mut self) -> Option<Box4<'a>> {
        let (kind, header, size) = self.header()?;
        let body = self.0.get(header..size)?;
        self.0 = &self.0[size..];
        Some((kind, body))
    }
}

/// Reads numbers, big end first, off the front of some bytes.
struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(taken)
    }

    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.take(N)?.try_into().ok()
    }

    /// A number of `n` bytes, up to 8; 0 for none.
    fn uint(&mut self, n: usize) -> Option<u64> {
        let bytes = self.take(n)?;
        Some(bytes.iter().fold(0, |value, b| value << 8 | u64::from(*b)))
    }

    fn u8(&mut self) -> Option<u8> {
        self.array::<1>().map(|[b]| b)
    }

    fn u16(&mut self) -> Option<u16> {
        self.array().map(u16::from_be_bytes)
    }

    fn u32(&mut self) -> Option<u32> {
        self.array().map(u32::from_be_bytes)
    }

    /// An item number: two bytes, or four in the later versions of a box.
    fn id(&mut self, wide: bool) -> Option<u32> {
        if wide {
            self.u32()
        } else {
            self.u16().map(u32::from)
        }
    }

    /// The version and the flags a *full* box begins with.
    fn version(&mut self) -> Option<(u8, u32)> {
        let [version, a, b, c] = self.array()?;
        Some((version, u32::from_be_bytes([0, a, b, c])))
    }
}

/// Where a part of an item's data lies.
#[derive(Debug, Clone, Copy)]
struct Extent {
    /// In the `idat` box, not at a place in the file.
    inside: bool,
    offset: u64,
    /// 0 reaches to the end.
    length: u64,
}

/// What the `meta` box of a file says, and the file. Everything is found by
/// the number of its item: a grid may have 65536 tiles, and a file made to
/// be slow more items still.
#[derive(Default)]
struct Container<'a> {
    file: &'a [u8],
    idat: &'a [u8],
    /// The item that is the picture.
    primary: Option<u32>,
    /// The types of the items.
    kinds: HashMap<u32, [u8; 4]>,
    extents: HashMap<u32, Vec<Extent>>,
    /// `auxl`: an item and what it belongs to, in the order of the file.
    helpers: Vec<(u32, u32)>,
    /// `prem`: a picture and the transparency its colours are multiplied
    /// with.
    premultiplied: HashSet<(u32, u32)>,
    /// `dimg`: the tiles of a grid.
    tiles: HashMap<u32, Vec<u32>>,
    /// The properties of all items, and which an item has, by number from 1.
    properties: Vec<Box4<'a>>,
    has: HashMap<u32, Vec<usize>>,
    /// The transparency of an item.
    alphas: HashMap<u32, u32>,
}

/// The part of a picture that is to be seen.
struct Crop {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
}

/// A picture put together of equal tiles, row by row.
struct Grid {
    columns: usize,
    width: u32,
    height: u32,
    tiles: Vec<u32>,
}

impl<'a> Container<'a> {
    fn read(file: &'a [u8]) -> Option<Self> {
        let find = |wanted: &[u8; 4]| Boxes(file).find(|(kind, _)| kind == wanted);
        let meta = match find(b"meta") {
            Some((_, meta)) => meta.get(4..)?,
            // An animation alone, with no still picture beside it.
            None => find(b"moov").map(|_| [].as_slice())?,
        };
        let mut container = Self {
            file,
            ..Self::default()
        };
        for (kind, body) in Boxes(meta) {
            let mut bytes = Bytes(body);
            match &kind {
                b"pitm" => {
                    let (version, _) = bytes.version()?;
                    container.primary = Some(bytes.id(version > 0)?);
                }
                b"iinf" => container.read_items(bytes)?,
                b"iloc" => container.read_places(bytes)?,
                b"iref" => container.read_references(bytes)?,
                b"iprp" => container.read_properties(body)?,
                b"idat" => container.idat = body,
                _ => {}
            }
        }
        let helpers: HashSet<u32> = container.helpers.iter().map(|h| h.0).collect();
        let transparencies: HashSet<u32> = helpers
            .into_iter()
            .filter(|id| {
                container
                    .property(*id, *b"auxC")
                    .and_then(|p| p.get(4..))
                    .is_some_and(|p| p.starts_with(ALPHA))
            })
            .collect();
        for (helper, of) in &container.helpers {
            if transparencies.contains(helper) {
                container.alphas.entry(*of).or_insert(*helper);
            }
        }
        Some(container)
    }

    /// `iinf`: the items and their types.
    fn read_items(&mut self, mut bytes: Bytes<'a>) -> Option<()> {
        let (version, _) = bytes.version()?;
        bytes.id(version > 0)?;
        for (kind, body) in Boxes(bytes.0) {
            let mut item = Bytes(body);
            // The versions before 2 are not used for pictures.
            let (version, _) = item.version()?;
            if kind != *b"infe" || version < 2 {
                continue;
            }
            let id = item.id(version > 2)?;
            item.take(2)?;
            self.kinds.insert(id, item.array()?);
        }
        Some(())
    }

    /// `iloc`: where the data of the items lies.
    fn read_places(&mut self, mut bytes: Bytes<'a>) -> Option<()> {
        let (version, _) = bytes.version()?;
        let [sizes, more] = bytes.array()?;
        let (offset_size, length_size) = (usize::from(sizes >> 4), usize::from(sizes & 15));
        let base_size = usize::from(more >> 4);
        let index_size = if version > 0 { more & 15 } else { 0 };
        if [offset_size, length_size, base_size, index_size.into()]
            .iter()
            .any(|size| *size > 8)
        {
            return None;
        }
        for _ in 0..bytes.id(version > 1)? {
            let item = bytes.id(version > 1)?;
            let method = if version > 0 { bytes.u16()? & 15 } else { 0 };
            bytes.take(2)?;
            let base = bytes.uint(base_size)?;
            for _ in 0..bytes.u16()? {
                bytes.take(index_size.into())?;
                let offset = base.checked_add(bytes.uint(offset_size)?)?;
                let length = bytes.uint(length_size)?;
                // Data made of that of other items is not known here; such
                // an item has none.
                if method < 2 {
                    self.extents.entry(item).or_default().push(Extent {
                        inside: method == 1,
                        offset,
                        length,
                    });
                }
                if offset_size + length_size + usize::from(index_size) == 0 {
                    // The whole file, once.
                    break;
                }
            }
        }
        Some(())
    }

    /// `iref`: which items belong to which.
    fn read_references(&mut self, mut bytes: Bytes<'a>) -> Option<()> {
        let (version, _) = bytes.version()?;
        for (kind, body) in Boxes(bytes.0) {
            let mut reference = Bytes(body);
            let from = reference.id(version > 0)?;
            let to = (0..reference.u16()?)
                .map(|_| reference.id(version > 0))
                .collect::<Option<Vec<_>>>()?;
            match &kind {
                b"auxl" => self.helpers.extend(to.iter().map(|of| (from, *of))),
                b"prem" => self.premultiplied.extend(to.iter().map(|a| (from, *a))),
                b"dimg" => {
                    self.tiles.insert(from, to);
                }
                _ => {}
            }
        }
        Some(())
    }

    /// `iprp`: the properties, and the items that have them.
    fn read_properties(&mut self, body: &'a [u8]) -> Option<()> {
        for (kind, body) in Boxes(body) {
            let mut bytes = Bytes(body);
            match &kind {
                b"ipco" => self.properties = Boxes(body).collect(),
                b"ipma" => {
                    let (version, flags) = bytes.version()?;
                    for _ in 0..bytes.u32()? {
                        let item = bytes.id(version > 0)?;
                        for _ in 0..bytes.u8()? {
                            // The first bit says that a reader must know
                            // the property.
                            let index = if flags & 1 == 1 {
                                bytes.u16()? & 0x7fff
                            } else {
                                u16::from(bytes.u8()? & 0x7f)
                            };
                            self.has.entry(item).or_default().push(index.into());
                        }
                    }
                }
                _ => {}
            }
        }
        Some(())
    }

    fn kind(&self, id: u32) -> Option<[u8; 4]> {
        self.kinds.get(&id).copied()
    }

    /// The first property of an item of a kind.
    fn property(&self, id: u32, kind: [u8; 4]) -> Option<&'a [u8]> {
        self.has
            .get(&id)?
            .iter()
            .filter_map(|index| self.properties.get(index.checked_sub(1)?))
            .find(|(k, _)| *k == kind)
            .map(|(_, body)| *body)
    }

    /// The width and the height of an item.
    fn size(&self, id: u32) -> Option<(u32, u32)> {
        let mut bytes = Bytes(self.property(id, *b"ispe")?);
        bytes.version()?;
        Some((bytes.u32()?, bytes.u32()?))
    }

    /// The part of a picture of a size that is to be seen, from `clap`: some
    /// encoders fill a picture up to a size they can code and say here what
    /// it really has. Nothing where the box makes no sense, as in libavif.
    fn crop(&self, id: u32, (width, height): (u32, u32)) -> Option<Crop> {
        let mut bytes = Bytes(self.property(id, *b"clap")?);
        // A fraction: the size of the part, then how far its middle is from
        // that of the picture.
        let mut fraction = |signed: bool| {
            let (above, below) = (bytes.u32()?, bytes.u32()?);
            let above = if signed {
                i64::from(above.cast_signed())
            } else {
                i64::from(above)
            };
            (below != 0).then_some((above, i64::from(below)))
        };
        let mut whole = || {
            let (above, below) = fraction(false)?;
            (above > 0 && above % below == 0).then_some(above / below)
        };
        let (w, h) = (whole()?, whole()?);
        let mut start = |full: u32, part: i64| {
            let (above, below) = fraction(true)?;
            // Both factors are below 2³³ and 2³².
            let twice = (i64::from(full) - part)
                .checked_mul(below)?
                .checked_add(2 * above)?;
            let below = 2 * below;
            let start = (twice % below == 0).then_some(twice / below)?;
            (start >= 0 && start + part <= i64::from(full)).then_some(start)
        };
        let (x, y) = (start(width, w)?, start(height, h)?);
        Some(Crop {
            x: x.try_into().ok()?,
            y: y.try_into().ok()?,
            width: w.try_into().ok()?,
            height: h.try_into().ok()?,
        })
    }

    /// `irot`, turns to the left by 90°, then `imir`, a mirroring, as the
    /// EXIF orientation of the same.
    fn orientation(&self, id: u32) -> Orientation {
        let first = |kind| self.property(id, kind).and_then(|p| p.first().copied());
        let turns = first(*b"irot").unwrap_or(0) & 3;
        Orientation(match (turns, first(*b"imir").map(|axis| axis & 1)) {
            (0, None) => 1,
            (1, None) => 8,
            (2, None) => 3,
            (_, None) => 6,
            // Axis 0 swaps top and bottom, axis 1 left and right, which is
            // the same after half a turn more.
            (0, Some(0)) | (2, Some(1)) => 4,
            (1, Some(0)) | (3, Some(1)) => 5,
            (2, Some(0)) | (0, Some(1)) => 2,
            _ => 7,
        })
    }

    /// The item that is the transparency of another.
    fn alpha_of(&self, id: u32) -> Option<u32> {
        self.alphas.get(&id).copied()
    }

    /// Whether the colours of an item are multiplied with its transparency.
    fn is_premultiplied(&self, id: u32, alpha: Option<u32>) -> bool {
        alpha.is_some_and(|alpha| self.premultiplied.contains(&(id, alpha)))
    }

    /// The data of an item, its parts joined. No more than the file has:
    /// parts that repeat make no large item of a small file.
    fn data(&self, id: u32) -> Option<Vec<u8>> {
        let mut data = Vec::new();
        for extent in self.extents.get(&id)? {
            let source = if extent.inside { self.idat } else { self.file };
            let rest = source.get(usize::try_from(extent.offset).ok()?..)?;
            let part = match usize::try_from(extent.length).ok()? {
                0 => rest,
                length => rest.get(..length)?,
            };
            if data.len() + part.len() > self.file.len() {
                return None;
            }
            data.extend_from_slice(part);
        }
        (!data.is_empty()).then_some(data)
    }

    /// The layout of an item that is a grid.
    fn grid(&self, id: u32) -> Option<Grid> {
        let data = self.data(id)?;
        let mut bytes = Bytes(&data);
        let [0, flags, rows, columns] = bytes.array()? else {
            return None;
        };
        let (rows, columns) = (usize::from(rows) + 1, usize::from(columns) + 1);
        let wide = flags & 1 == 1;
        let (width, height) = (bytes.id(wide)?, bytes.id(wide)?);
        let tiles = self.tiles.get(&id)?;
        (tiles.len() == rows * columns).then(|| Grid {
            columns,
            width,
            height,
            tiles: tiles.clone(),
        })
    }

    /// Decodes a picture coded in AV1 with its transparency, if it has one.
    fn decode_item(
        &self,
        id: u32,
        alpha: Option<u32>,
        premultiplied: bool,
    ) -> Result<RgbaImage, String> {
        if self.kind(id) != Some(*b"av01") {
            return Err("the AVIF holds a kind of picture that is not supported".to_owned());
        }
        let colour = self.data(id).ok_or(DAMAGED)?;
        let transparency = match alpha {
            Some(alpha) => Some(self.data(alpha).ok_or(DAMAGED)?),
            None => None,
        };
        // The size the coded picture has, whatever the container says of it.
        for coded in [Some(&colour), transparency.as_ref()].into_iter().flatten() {
            let coded = avif_parse::AV1Metadata::parse_av1_bitstream(coded)
                .map_err(|_| DAMAGED.to_owned())?;
            check_size(coded.max_frame_width.get(), coded.max_frame_height.get())?;
        }
        let file = single(&colour, transparency.as_deref(), premultiplied).ok_or(DAMAGED)?;
        let picture = avif_decode::Decoder::from_avif(&file)
            .and_then(avif_decode::Decoder::to_image)
            .map_err(|e| match e {
                avif_decode::Error::Rav1d(_) => DAMAGED.to_owned(),
                e => e.to_string(),
            })?;
        rgba(picture).ok_or_else(|| DAMAGED.to_owned())
    }
}

/// The least AVIF there is around one coded picture and its transparency:
/// what the decoder reads.
fn single(colour: &[u8], alpha: Option<&[u8]>, premultiplied: bool) -> Option<Vec<u8>> {
    /// A box of parts.
    fn boxed(kind: [u8; 4], parts: &[&[u8]]) -> Option<Vec<u8>> {
        let size = 8 + parts.iter().map(|p| p.len()).sum::<usize>();
        let mut out = u32::try_from(size).ok()?.to_be_bytes().to_vec();
        out.extend_from_slice(&kind);
        for part in parts {
            out.extend_from_slice(part);
        }
        Some(out)
    }
    /// The version and the flags, both 0.
    const FULL: &[u8] = &[0; 4];
    let count = if alpha.is_some() { 2_u8 } else { 1 };

    // Item 1 is the picture, item 2 the transparency.
    let item = |id| boxed(*b"infe", &[&[2, 0, 0, 0, 0, id, 0, 0], b"av01", &[0]]);
    let mut items = item(1)?;
    let mut references = Vec::new();
    let mut properties = Vec::new();
    if alpha.is_some() {
        items.extend(item(2)?);
        let mut list = boxed(*b"auxl", &[&[0, 2, 0, 1, 0, 1]])?;
        if premultiplied {
            list.extend(boxed(*b"prem", &[&[0, 1, 0, 1, 0, 2]])?);
        }
        references = boxed(*b"iref", &[FULL, &list])?;
        let kind = boxed(*b"auxC", &[FULL, ALPHA, &[0]])?;
        let kinds = boxed(*b"ipco", &[&kind])?;
        // One entry: item 2 has one property, the first.
        let has = boxed(*b"ipma", &[FULL, &[0, 0, 0, 1, 0, 2, 1, 1]])?;
        properties = boxed(*b"iprp", &[&kinds, &has])?;
    }
    let brand = boxed(*b"ftyp", &[b"avif", FULL, b"avif", b"mif1"])?;
    let primary = boxed(*b"pitm", &[FULL, &[0, 1]])?;
    let items = boxed(*b"iinf", &[FULL, &[0, count], &items])?;
    // The places depend on how long the boxes before the data are, and
    // those not on the places: written twice, first with none.
    let front = |start: usize| {
        let mut places = Vec::new();
        let mut at = start;
        for (id, data) in [(1, Some(colour)), (2, alpha)] {
            let Some(data) = data else { continue };
            places.extend_from_slice(&[0, id, 0, 0, 0, 1]);
            places.extend_from_slice(&u32::try_from(at).ok()?.to_be_bytes());
            places.extend_from_slice(&u32::try_from(data.len()).ok()?.to_be_bytes());
            at = at.checked_add(data.len())?;
        }
        let places = boxed(*b"iloc", &[FULL, &[0x44, 0, 0, count], &places])?;
        let meta = boxed(
            *b"meta",
            &[FULL, &primary, &items, &places, &references, &properties],
        )?;
        Some([brand.as_slice(), &meta].concat())
    };
    let start = front(0)?.len() + 8;
    let mut file = front(start)?;
    file.extend(boxed(*b"mdat", &[colour, alpha.unwrap_or_default()])?);
    Some(file)
}

/// The pixels as RGBA with 8 bits a channel.
fn rgba(picture: avif_decode::Image) -> Option<RgbaImage> {
    /// The upper half of a sample of 16 bits.
    fn high(sample: u16) -> u8 {
        sample.to_be_bytes()[0]
    }
    /// Copies the pixels, each as the channels given.
    macro_rules! copy {
        ($picture:expr, $pixel:ident => $channels:expr) => {{
            let (pixels, width, height) = $picture.into_contiguous_buf();
            let mut out = RgbaImage::new(width.try_into().ok()?, height.try_into().ok()?);
            for (to, $pixel) in out.pixels_mut().zip(pixels) {
                *to = Rgba($channels);
            }
            out
        }};
    }
    use avif_decode::Image;
    Some(match picture {
        Image::Rgb8(i) => copy!(i, p => [p.r, p.g, p.b, 255]),
        Image::Rgba8(i) => copy!(i, p => [p.r, p.g, p.b, p.a]),
        Image::Gray8(i) => copy!(i, p => [p.value(), p.value(), p.value(), 255]),
        Image::Rgb16(i) => copy!(i, p => [high(p.r), high(p.g), high(p.b), 255]),
        Image::Rgba16(i) => copy!(i, p => [high(p.r), high(p.g), high(p.b), high(p.a)]),
        Image::Gray16(i) => {
            copy!(i, p => [high(p.value()), high(p.value()), high(p.value()), 255])
        }
    })
}
