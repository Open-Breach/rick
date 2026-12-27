//! The embedded JPEGs: their size, and their pixels at the size that is
//! wanted; and those of a picture without compression.

use std::io::{Cursor, Read};

use image::RgbaImage;
use image::imageops;
use jpeg_decoder::{CodingProcess, Decoder, PixelFormat};
use types::{CancelToken, Error};

use crate::source::Source;

/// A picture of more pixels than this is not decoded: 512 MiB as RGBA, the
/// limit of the image previewer.
const MAX_PIXELS: u64 = 512 * 1024 * 1024 / 4;

/// The same for a progressive JPEG, of which the decoder holds six bytes a
/// pixel more, however small the picture is wanted: 192 MiB. Cameras write
/// none, as far as was seen.
const MAX_PROGRESSIVE: u64 = 32 * 1024 * 1024;

/// How many segments may come before the size of the picture.
const MAX_SEGMENTS: usize = 64;

/// How many passes a JPEG may be made of. A progressive one has about ten,
/// and each costs time by the size of the picture, however few its bytes.
const MAX_SCANS: usize = 64;

/// How many pixels all passes may go over together: ten passes of a picture
/// of a hundred million pixels, less than a second.
const MAX_WORK: u64 = 1_000_000_000;

/// The most pixels a JPEG of this kind may have to be decoded.
fn most(progressive: bool) -> u64 {
    if progressive {
        MAX_PROGRESSIVE
    } else {
        MAX_PIXELS
    }
}

/// What the header of a JPEG says.
pub(crate) struct Head {
    /// Width and height.
    pub(crate) size: (u32, u32),
    /// The most pixels one of its kind may have.
    pub(crate) most: u64,
}

/// The header of the JPEG at `at`, or `None` where there is none that can be
/// shown: the raw data of the sensor is packed as a JPEG too, a lossless one
/// or one of more than eight bits.
pub(crate) fn head(source: &mut Source, mut at: u64) -> Result<Option<Head>, Error> {
    if source.header(at, 2)?.as_deref() != Some(&[0xff, 0xd8]) {
        return Ok(None);
    }
    at += 2;
    for _ in 0..MAX_SEGMENTS {
        let Some(head) = source.header(at, 4)? else {
            return Ok(None);
        };
        match head[..] {
            // A filling byte before the marker.
            [0xff, 0xff, ..] => at += 1,
            [0xff, kind @ 0xc0..=0xc2, ..] => {
                let Some(frame) = source.header(at + 4, 6)? else {
                    return Ok(None);
                };
                let [bits, h1, h0, w1, w0, colours] = frame[..] else {
                    return Ok(None);
                };
                let (width, height) = (
                    u32::from(u16::from_be_bytes([w1, w0])),
                    u32::from(u16::from_be_bytes([h1, h0])),
                );
                let shown = bits == 8 && matches!(colours, 1 | 3) && width > 0 && height > 0;
                return Ok(shown.then_some(Head {
                    size: (width, height),
                    most: most(kind == 0xc2),
                }));
            }
            // Tables and notes, which say how long they are. Anything else
            // is another kind of JPEG, or none.
            [0xff, 0xc4 | 0xdb | 0xdd | 0xe0..=0xef | 0xfe, high, low] => {
                at += 2 + u64::from(u16::from_be_bytes([high, low]));
            }
            _ => return Ok(None),
        }
    }
    Ok(None)
}

/// The bytes of a JPEG, until its preview is cancelled: the decoder ends
/// with the error of a read, the one way to stop it.
struct Stoppable<'a> {
    bytes: Cursor<&'a [u8]>,
    cancel: &'a CancelToken,
}

impl Read for Stoppable<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.cancel.is_cancelled() {
            return Err(std::io::Error::other("cancelled"));
        }
        self.bytes.read(buf)
    }
}

/// Decodes a JPEG at the smallest of the sizes the format gives for free
/// that still covers `want`, and says whether that is its own size. `None`
/// for one that is damaged, or once `cancel` is cancelled.
pub(crate) fn decode(
    bytes: &[u8],
    want: (u32, u32),
    cancel: &CancelToken,
) -> Option<(RgbaImage, bool)> {
    // The mark of a pass, and the first byte of its length.
    let scans = bytes.windows(3).filter(|mark| *mark == [0xff, 0xda, 0]);
    let scans = scans.count();
    if scans > MAX_SCANS {
        return None;
    }
    let mut decoder = Decoder::new(Stoppable {
        bytes: Cursor::new(bytes),
        cancel,
    });
    decoder.read_info().ok()?;
    let info = decoder.info()?;
    // What was measured is what is decoded.
    let pixels = u64::from(info.width) * u64::from(info.height);
    let most = most(info.coding_process == CodingProcess::DctProgressive);
    if pixels * scans as u64 > MAX_WORK || pixels > most {
        return None;
    }
    let side = |side: u32| u16::try_from(side.max(1)).unwrap_or(u16::MAX);
    let (width, height) = decoder.scale(side(want.0), side(want.1)).ok()?;
    let pixels = decoder.decode().ok()?;
    let rgba = match info.pixel_format {
        PixelFormat::RGB24 => rgba(&pixels),
        PixelFormat::L8 => pixels.iter().flat_map(|&l| [l, l, l, 255]).collect(),
        PixelFormat::L16 | PixelFormat::CMYK32 => return None,
    };
    let image = RgbaImage::from_raw(width.into(), height.into(), rgba)?;
    Some((image, (width, height) == (info.width, info.height)))
}

/// Red, green and blue of every pixel, with the alpha they have not.
fn rgba(rgb: &[u8]) -> Vec<u8> {
    let pixels = rgb.as_chunks::<3>().0.iter();
    pixels.flat_map(|&[r, g, b]| [r, g, b, 255]).collect()
}

/// A picture stored without compression, three bytes a pixel.
pub(crate) fn plain(bytes: &[u8], (width, height): (u32, u32)) -> Option<RgbaImage> {
    RgbaImage::from_raw(width, height, rgba(bytes))
}

/// Fits a picture inside `width` by `height`, never larger than it is.
pub(crate) fn fit(image: &RgbaImage, (width, height): (u32, u32)) -> RgbaImage {
    let (w, h) = image.dimensions();
    if w <= width && h <= height {
        return image.clone();
    }
    let scale = (f64::from(width) / f64::from(w)).min(f64::from(height) / f64::from(h));
    let side = |side: u32| {
        // Below `side`, so the cast is exact.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let side = (f64::from(side) * scale).round().max(1.0) as u32;
        side
    };
    imageops::thumbnail(image, side(w), side(h))
}

/// Turns a picture as the EXIF orientation, 1 to 8, says.
pub(crate) fn turn(image: RgbaImage, orientation: u32) -> RgbaImage {
    match orientation {
        2 => imageops::flip_horizontal(&image),
        3 => imageops::rotate180(&image),
        4 => imageops::flip_vertical(&image),
        5 => imageops::flip_horizontal(&imageops::rotate90(&image)),
        6 => imageops::rotate90(&image),
        7 => imageops::flip_horizontal(&imageops::rotate270(&image)),
        8 => imageops::rotate270(&image),
        _ => image,
    }
}
