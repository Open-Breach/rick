//! The tags of a photo, as rows. They are picked out of the RAW file one by
//! one and put together as a small EXIF block, which `kamadak-exif` reads
//! as it reads the one of a JPEG.

use exif::{Context, Exif, In, Rational, Tag, Value};

use crate::exif_words;
use crate::tiff::{EXIF_IFD, GPS_IFD, ORIENTATION};

/// A value longer than this is cut with an ellipsis in the EXIF section.
const MAX_VALUE: usize = 200;

/// One tag as a TIFF file has it, the lowest byte of a number first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Field {
    pub(crate) tag: u16,
    kind: u16,
    count: u32,
    data: Vec<u8>,
}

impl Field {
    /// The kind of a text.
    const ASCII: u16 = 2;

    /// A tag with its value. A text ends at its first zero: some cameras
    /// fill it up with more.
    pub(crate) fn new(tag: u16, kind: u16, count: u32, mut data: Vec<u8>) -> Self {
        let end = data.iter().position(|byte| *byte == 0);
        if let Some(end) = end.filter(|_| kind == Self::ASCII) {
            data.truncate(end + 1);
        }
        let count = match kind {
            Self::ASCII => u32::try_from(data.len()).unwrap_or(0),
            _ => count,
        };
        Self {
            tag,
            kind,
            count,
            data,
        }
    }

    fn pointer(tag: u16, to: usize) -> Self {
        let to = u32::try_from(to).unwrap_or(0);
        Self::new(tag, 4, 1, to.to_le_bytes().to_vec())
    }
}

/// The tags of a photo by the directory they belong to.
#[derive(Debug, Default)]
pub(crate) struct Photo {
    /// The camera and the turn.
    pub(crate) main: Vec<Field>,
    /// The lens, the exposure and the date.
    pub(crate) settings: Vec<Field>,
    pub(crate) position: Vec<Field>,
}

/// What the tags say, as rows.
#[derive(Debug, Default)]
pub(crate) struct Rows {
    /// The rows for File info, by the keys of their labels.
    pub(crate) info: Vec<(&'static str, String)>,
    /// The rows of the EXIF section.
    pub(crate) exif: Vec<(String, String)>,
}

impl Photo {
    /// The orientation of the photo, 1 to 8; 1 where the file has none.
    pub(crate) fn orientation(&self) -> u32 {
        number(&self.main, ORIENTATION)
            .filter(|turn| (1..=8).contains(turn))
            .unwrap_or(1)
    }

    /// The size of the photo as the camera's settings give it.
    pub(crate) fn pixels(&self) -> Option<(u32, u32)> {
        let side = |tag: Tag| number(&self.settings, tag.number()).filter(|side| *side > 0);
        Some((side(Tag::PixelXDimension)?, side(Tag::PixelYDimension)?))
    }

    /// The tags as rows.
    pub(crate) fn rows(&self) -> Rows {
        let mut reader = exif::Reader::new();
        reader.continue_on_error(true);
        let Ok(exif) = reader
            .read_raw(self.block())
            .or_else(|error| error.distill_partial_result(|_| {}))
        else {
            return Rows::default();
        };
        let value = |tag| shown(exif.get_field(tag, In::PRIMARY)?, &exif);
        let lens = || lens(&exif.get_field(Tag::LensSpecification, In::PRIMARY)?.value);
        let info = [
            ("preview-raw-camera", value(Tag::Make)),
            ("preview-raw-model", value(Tag::Model)),
            ("preview-raw-lens", value(Tag::LensModel).or_else(lens)),
            ("preview-raw-taken", value(Tag::DateTimeOriginal)),
            ("preview-raw-exposure", value(Tag::ExposureTime)),
            ("preview-raw-aperture", value(Tag::FNumber)),
            ("preview-raw-iso", value(Tag::PhotographicSensitivity)),
            ("preview-raw-focal-length", value(Tag::FocalLength)),
        ];
        // A position is a latitude and a longitude that are numbers.
        let located = [Tag::GPSLatitude, Tag::GPSLongitude]
            .into_iter()
            .all(|tag| {
                exif.get_field(tag, In::PRIMARY)
                    .is_some_and(|field| is_real(&field.value))
            });
        let all = exif
            .fields()
            .filter(|field| located || field.tag.context() != Context::Gps)
            .filter_map(|field| {
                let mut value = shown(field, &exif)?;
                if value.chars().count() > MAX_VALUE {
                    value = value.chars().take(MAX_VALUE).collect::<String>() + "…";
                }
                Some((field.tag.to_string(), value))
            })
            .collect();
        let info = info
            .into_iter()
            .filter_map(|(label, value)| Some((label, value?)))
            .collect();
        Rows { info, exif: all }
    }

    /// The tags as an EXIF block.
    fn block(&self) -> Vec<u8> {
        let mut block = b"II*\0\x08\0\0\0".to_vec();
        let mut main = self.main.clone();
        // The two directories come after this one, which has a pointer more
        // for each that is not empty.
        let named = [(EXIF_IFD, &self.settings), (GPS_IFD, &self.position)];
        let named = named.into_iter().filter(|(_, fields)| !fields.is_empty());
        let named: Vec<_> = named.collect();
        let mut at = block.len() + size(&main) + named.len() * 12;
        for (tag, fields) in &named {
            main.push(Field::pointer(*tag, at));
            at += size(fields);
        }
        write(&mut block, &main);
        for (_, fields) in named {
            write(&mut block, fields);
        }
        block
    }
}

/// The first number of a tag that holds whole ones.
fn number(fields: &[Field], tag: u16) -> Option<u32> {
    let field = fields.iter().find(|field| field.tag == tag)?;
    match (field.kind, field.data.as_slice()) {
        (3, [a, b, ..]) => Some(u16::from_le_bytes([*a, *b]).into()),
        (4, [a, b, c, d, ..]) => Some(u32::from_le_bytes([*a, *b, *c, *d])),
        _ => None,
    }
}

/// The size of a directory with its values.
fn size(fields: &[Field]) -> usize {
    let far = |field: &Field| Some(field.data.len()).filter(|len| *len > 4);
    2 + fields.len() * 12 + 4 + fields.iter().filter_map(far).sum::<usize>()
}

/// Writes a directory, its values right after it.
fn write(block: &mut Vec<u8>, fields: &[Field]) {
    // As many as two directories have, which is far below the most.
    let count = u16::try_from(fields.len()).unwrap_or(u16::MAX);
    let mut at = block.len() + 2 + fields.len() * 12 + 4;
    block.extend(count.to_le_bytes());
    for field in fields {
        block.extend(field.tag.to_le_bytes());
        block.extend(field.kind.to_le_bytes());
        block.extend(field.count.to_le_bytes());
        if field.data.len() > 4 {
            block.extend(u32::try_from(at).unwrap_or(0).to_le_bytes());
            at += field.data.len();
        } else {
            let mut value = field.data.clone();
            value.resize(4, 0);
            block.extend(value);
        }
    }
    block.extend([0; 4]);
    for field in fields.iter().filter(|field| field.data.len() > 4) {
        block.extend(&field.data);
    }
}

/// Whether every number of a value is one: no zero denominator, no `NaN`,
/// nothing infinite. A value that is no number passes.
fn is_real(value: &Value) -> bool {
    match value {
        Value::Rational(v) => v.iter().all(|r| r.denom != 0),
        Value::SRational(v) => v.iter().all(|r| r.denom != 0),
        Value::Float(v) => v.iter().all(|f| f.is_finite()),
        Value::Double(v) => v.iter().all(|f| f.is_finite()),
        _ => true,
    }
}

/// A field's text for its row, by the rules of the image previewer: `None`
/// for a tag without a name, a number that is none and an empty value, and
/// also for bytes `kamadak-exif` cannot read, a comment for one. A date
/// reads `YYYY-MM-DD HH:MM`.
fn shown(field: &exif::Field, exif: &Exif) -> Option<String> {
    field.tag.description()?;
    if !is_real(&field.value) {
        return None;
    }
    let text = match (&field.value, field.tag) {
        (Value::Ascii(texts), Tag::DateTime | Tag::DateTimeOriginal | Tag::DateTimeDigitized) => {
            texts
                .first()
                .and_then(|text| exif::DateTime::from_ascii(text).ok())
                .map(|d| {
                    let (year, month, day) = (d.year, d.month, d.day);
                    format!(
                        "{year:04}-{month:02}-{day:02} {:02}:{:02}",
                        d.hour, d.minute
                    )
                })
        }
        (Value::Rational(times), Tag::ExposureTime) => times.first().copied().map(exposure),
        (value, Tag::LensSpecification) => lens(value),
        _ => None,
    };
    let text = text.unwrap_or_else(|| field.display_value().with_unit(exif).to_string());
    let text = text.trim();
    let bare = text
        .strip_prefix('"')
        .and_then(|text| text.strip_suffix('"'));
    let text = bare.unwrap_or(text).trim();
    (!text.is_empty() && !text.starts_with("0x"))
        .then(|| exif_words::worded("preview-raw-exif", field, text))
}

/// An exposure time as cameras show it: `1/250 s`, `0.3 s`, `2.5 s`. Files
/// have it as 10/2500, 3/10 or 470196/1000000000.
fn exposure(time: Rational) -> String {
    let seconds = time.to_f64();
    let part = (1.0 / seconds).round();
    if seconds > 0.0 && (seconds < 0.25 || part > 1.0 && (seconds * part - 1.0).abs() < 0.01) {
        format!("1/{part} s")
    } else {
        format!("{} s", (seconds * 10.0).round() / 10.0)
    }
}

/// A lens by its focal lengths and largest apertures, `18-55 mm f/3.5-5.6`,
/// where the file does not name it.
fn lens(value: &Value) -> Option<String> {
    let Value::Rational(numbers) = value else {
        return None;
    };
    let known = |number: &Rational| Some(number.to_f64()).filter(|n| n.is_finite() && *n > 0.0);
    let range = |pair: &[Rational]| {
        let (from, to) = (known(pair.first()?)?, known(pair.get(1)?)?);
        let round = |number: f64| (number * 10.0).round() / 10.0;
        Some(match (round(from), round(to)) {
            (from, to) if from < to => format!("{from}-{to}"),
            (from, _) => from.to_string(),
        })
    };
    let lengths = range(numbers.get(..2)?)?;
    let apertures = range(numbers.get(2..4)?).map_or_default(|range| format!(" f/{range}"));
    Some(format!("{lengths} mm{apertures}"))
}
