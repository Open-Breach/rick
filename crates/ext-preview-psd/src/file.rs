//! The parts of a Photoshop file around its picture: the header, the image
//! resources and the layers' names.
//!
//! What is wanted of each part is read and the rest passed over, so the
//! pixels of the layers, most of a large file, are never read.

use std::io::Cursor;
use std::sync::Arc;

use image::{ImageFormat, ImageReader, RgbaImage};

use crate::error::PsdError;
use crate::layers::{self, Layers};
use crate::picture::{Colours, Merged};
use crate::profile;
use crate::source::Input;

/// The first four bytes.
pub(crate) const SIGNATURE: &[u8] = b"8BPS";

/// Whether a file starts like one of Photoshop: the signature, which may be
/// that of a text too, and the number of the format.
pub(crate) fn is_photoshop(start: &[u8]) -> bool {
    let number = start.strip_prefix(SIGNATURE);
    number.is_some_and(|number| matches!(number, [0, 1 | 2, ..]))
}

/// Image resources looked at; Photoshop writes a few dozen.
const MAX_RESOURCES: usize = 10_000;

/// The largest thumbnail read; Photoshop's are 160 pixels wide.
const MAX_THUMBNAIL: u64 = 4 * 1024 * 1024;

/// The largest colour profile looked at; most have a few KiB.
const MAX_PROFILE: u64 = 4 * 1024 * 1024;

/// The longest side of a file there is, that of a PSB.
const MAX_SIDE: u32 = 300_000;

/// More pixels than this are not read. Photoshop's own limit for a PSD is
/// 30,000 × 30,000.
const MAX_PIXELS: u64 = 4_000_000_000;

/// The colour mode of a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Black and white, a bit a pixel.
    Bitmap,
    /// Shades of grey.
    Grey,
    /// Up to 256 colours of a table.
    Indexed,
    /// Red, green and blue.
    Rgb,
    /// Four printing inks.
    Cmyk,
    /// Inks of any number, without a picture of their mixture.
    Multichannel,
    /// Greys printed in one to four inks.
    Duotone,
    /// Lightness and two colour axes.
    Lab,
}

impl Mode {
    fn of(number: u16) -> Option<Self> {
        Some(match number {
            0 => Self::Bitmap,
            1 => Self::Grey,
            2 => Self::Indexed,
            3 => Self::Rgb,
            4 => Self::Cmyk,
            7 => Self::Multichannel,
            8 => Self::Duotone,
            9 => Self::Lab,
            _ => return None,
        })
    }

    /// The key of its name.
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Self::Bitmap => "preview-psd-bitmap",
            Self::Grey => "preview-psd-grey",
            Self::Indexed => "preview-psd-indexed",
            Self::Rgb => "preview-psd-rgb",
            Self::Cmyk => "preview-psd-cmyk",
            Self::Multichannel => "preview-psd-multichannel",
            Self::Duotone => "preview-psd-duotone",
            Self::Lab => "preview-psd-lab",
        }
    }
}

/// What the first 26 bytes say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    /// A PSB, the format for large documents: some lengths take 8 bytes.
    pub large: bool,
    /// The channels, the transparency and saved selections included.
    pub channels: u16,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// The bits of a channel: 1, 8, 16 or 32.
    pub bits: u16,
    /// The colour mode.
    pub mode: Mode,
}

impl Header {
    fn read(input: &mut Input) -> Result<Self, PsdError> {
        if input.array::<4>()? != SIGNATURE {
            return Err(PsdError::Unknown);
        }
        let large = match input.u16()? {
            1 => false,
            2 => true,
            _ => return Err(PsdError::Unknown),
        };
        input.array::<6>()?;
        let channels = input.u16()?;
        let height = input.u32()?;
        let width = input.u32()?;
        let bits = input.u16()?;
        let mode = Mode::of(input.u16()?).ok_or(PsdError::Unknown)?;
        if !matches!(bits, 1 | 8 | 16 | 32) {
            return Err(PsdError::Unknown);
        }
        let sides = 1..=MAX_SIDE;
        if !sides.contains(&width) || !sides.contains(&height) || !(1..=56).contains(&channels) {
            return Err(PsdError::Damaged);
        }
        Ok(Self {
            large,
            channels,
            width,
            height,
            bits,
            mode,
        })
    }
}

/// The small JPEG of the whole picture that Photoshop puts in a file.
#[derive(Debug, Clone)]
pub(crate) struct Thumbnail {
    pub jpeg: Arc<[u8]>,
}

impl Thumbnail {
    /// The picture; `None` for one that is damaged or not small.
    pub fn decode(&self) -> Option<RgbaImage> {
        let reader = || ImageReader::with_format(Cursor::new(&self.jpeg[..]), ImageFormat::Jpeg);
        let (width, height) = reader().into_dimensions().ok()?;
        if width.max(height) > 1024 {
            return None;
        }
        Some(reader().decode().ok()?.into_rgba8())
    }
}

/// What the image resources say.
#[derive(Debug, Default)]
pub(crate) struct Resources {
    /// Pixels an inch, across and down.
    pub resolution: Option<(f64, f64)>,
    pub thumbnail: Option<Thumbnail>,
    /// The file says it has no merged picture, and who wrote it.
    pub unmerged: Option<String>,
    /// The index of the colour table that is transparent.
    pub clear: Option<u8>,
    /// Some channel is a spot colour, an ink of its own.
    pub spots: bool,
    /// The colours look different with the colour profile of the file.
    pub profile: bool,
    /// They could not be read to their end.
    pub damaged: bool,
}

/// A file with all that is said about it and the place of its picture.
#[derive(Debug)]
pub(crate) struct Psd {
    pub header: Header,
    pub resources: Resources,
    pub layers: Layers,
    /// The merged picture, or why there is none to show.
    pub picture: Result<Merged, PsdError>,
}

impl Psd {
    /// Reads the file. A damage after the header leaves what was read
    /// before it, and says so in place of the picture.
    pub fn read(input: &mut Input) -> Result<Self, PsdError> {
        let header = Header::read(input)?;
        let mut resources = Resources::default();
        let mut layers = Layers::default();
        let picture = match parts(input, &header, &mut resources, &mut layers) {
            Err(error @ (PsdError::Cancelled | PsdError::Io(_))) => return Err(error),
            picture => picture,
        };
        Ok(Self {
            header,
            resources,
            layers,
            picture,
        })
    }
}

fn parts(
    input: &mut Input,
    header: &Header,
    resources: &mut Resources,
    layers: &mut Layers,
) -> Result<Merged, PsdError> {
    let len = input.len();
    // The colour table of an indexed picture; other modes have nothing or
    // something undocumented here.
    let table = input.u32()?;
    let end = input.end_of(table.into(), len)?;
    let table = if header.mode == Mode::Indexed && table >= 768 {
        Some(input.array::<768>()?)
    } else {
        None
    };
    input.seek(end)?;

    let size = input.u32()?;
    let end = input.end_of(size.into(), len)?;
    // The picture after them may be whole all the same.
    match read_resources(input, end, header, resources) {
        Err(PsdError::Damaged) => resources.damaged = true,
        read => read?,
    }
    input.seek(end)?;

    let size = input.length(header.large)?;
    let end = input.end_of(size, len)?;
    layers::read(input, end, header.large, layers)?;
    input.seek(end)?;

    let colours = match (header.mode, header.bits) {
        (Mode::Bitmap, 1) | (Mode::Grey, 8 | 16 | 32) | (Mode::Duotone, 8 | 16) => Colours::Grey,
        (Mode::Indexed, 8) => {
            let table = table.ok_or(PsdError::Damaged)?;
            Colours::Indexed(Box::new(table), resources.clear)
        }
        (Mode::Rgb, 8 | 16 | 32) => Colours::Rgb,
        (Mode::Cmyk, 8 | 16) => Colours::Cmyk,
        (Mode::Lab, 8 | 16) => Colours::Lab,
        (mode, bits) => {
            return Err(PsdError::Unsupported {
                mode: mode.key(),
                bits,
            });
        }
    };
    // Photoshop fills the place of the picture with white, or with a notice
    // in four languages, neither of them transparent, and does so only for a
    // file with layers. Autodesk SketchBook writes the mark too, before a
    // picture it did merge, and Krita keeps the one of a file it saves again.
    if resources
        .unmerged
        .as_deref()
        .is_some_and(|writer| writer.starts_with("Adobe"))
        && !layers.transparent
        && (layers.damaged || !layers.list.is_empty())
    {
        return Err(PsdError::NoPicture);
    }
    if u64::from(header.width) * u64::from(header.height) > MAX_PIXELS {
        return Err(PsdError::TooLarge(header.width, header.height));
    }
    Merged::read(input, header, colours, layers.transparent)
}

/// Reads the image resources up to `end`: a signature, a number, a name and
/// the data, each padded to an even length.
fn read_resources(
    input: &mut Input,
    end: u64,
    header: &Header,
    into: &mut Resources,
) -> Result<(), PsdError> {
    for _ in 0..MAX_RESOURCES {
        if input.at() + 12 > end {
            break;
        }
        input.wanted()?;
        let signature = input.array::<4>()?;
        // Photoshop's own, and those of ImageReady and two others.
        if !matches!(&signature, b"8BIM" | b"MeSa" | b"AgHg" | b"PHUT" | b"DCSR") {
            return Err(PsdError::Damaged);
        }
        let number = input.u16()?;
        let name = u64::from(input.u8()?);
        input.seek(input.end_of(name + (name + 1) % 2, end)?)?;
        let size = u64::from(input.u32()?);
        let data_end = input.end_of(size, end)?;
        if &signature == b"8BIM" {
            read_resource(input, number, data_end, header, into)?;
        }
        input.seek((data_end + size % 2).min(end))?;
    }
    Ok(())
}

fn read_resource(
    input: &mut Input,
    number: u16,
    end: u64,
    header: &Header,
    into: &mut Resources,
) -> Result<(), PsdError> {
    let size = end - input.at();
    match number {
        // Two numbers with 16 bits before and after the point, each with
        // the unit it is shown in, which does not change it.
        1005 if size >= 16 => {
            let across = input.u32()?;
            input.u32()?;
            let down = input.u32()?;
            // Some writers have a whole number here, which is next to none.
            if across.min(down) >= 1 << 16 {
                into.resolution = Some((f64::from(across) / 65536.0, f64::from(down) / 65536.0));
            }
        }
        1036 if (29..=MAX_THUMBNAIL).contains(&size) => {
            // 1 is a JPEG, the only format there is.
            if input.u32()? == 1 {
                // Its size and how it would be laid out unpacked.
                input.array::<24>()?;
                #[allow(clippy::cast_possible_truncation)] // at most `MAX_THUMBNAIL`
                let jpeg = input.bytes(size as usize - 28)?;
                into.thumbnail = Some(Thumbnail { jpeg: jpeg.into() });
            }
        }
        // The modes that are left say already that their colours differ, or
        // have none that depend on a profile.
        1039 if matches!(header.mode, Mode::Grey | Mode::Indexed | Mode::Rgb) => {
            #[allow(clippy::cast_possible_truncation)] // at most `MAX_PROFILE`
            let profile = input.bytes(size.min(MAX_PROFILE) as usize)?;
            let linear = header.bits == 32;
            into.profile = !profile::is_usual(&profile, header.mode == Mode::Grey, linear);
        }
        1047 if size >= 2 => into.clear = u8::try_from(input.u16()?).ok(),
        1057 if size >= 9 => {
            input.u32()?;
            if input.u8()? == 0 {
                let units = u64::from(input.u32()?).min(64).min((size - 9) / 2);
                let mut writer = Vec::new();
                for _ in 0..units {
                    writer.push(input.u16()?);
                }
                into.unmerged = Some(String::from_utf16_lossy(&writer));
            }
        }
        // How each channel after the colours is shown; the last byte of an
        // entry that counts is its kind. 1077 came with Photoshop CS3.
        1007 | 1077 if size >= 4 => {
            let entry = if number == 1077 {
                input.u32()?;
                13
            } else {
                14
            };
            for _ in 0..56 {
                if input.at() + entry > end {
                    break;
                }
                let next = input.at() + entry;
                into.spots |= input.array::<13>()?[12] == 2;
                input.seek(next)?;
            }
        }
        _ => {}
    }
    Ok(())
}
