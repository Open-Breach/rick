//! What the EXIF block of a photo says, as rows.

use exif::{Context, Exif, In, Rational, Tag, Value};

use crate::exif_words;

/// A value longer than this is cut with an ellipsis in the EXIF section.
const MAX_VALUE: usize = 200;

/// What the tags say, as rows.
#[derive(Debug, Default)]
pub(crate) struct Rows {
    /// The rows for File info, by the keys of their labels.
    pub(crate) info: Vec<(&'static str, String)>,
    /// The rows of the EXIF section.
    pub(crate) exif: Vec<(String, String)>,
}

/// The tags of an EXIF block as rows. The orientation is left out: the
/// container has turned the photo already.
pub(crate) fn rows(block: Vec<u8>) -> Rows {
    let mut reader = exif::Reader::new();
    reader.continue_on_error(true);
    let Ok(exif) = reader
        .read_raw(block)
        .or_else(|error| error.distill_partial_result(|_| {}))
    else {
        return Rows::default();
    };
    let value = |tag| shown(exif.get_field(tag, In::PRIMARY)?, &exif);
    let info = [
        ("preview-heic-camera", Tag::Make),
        ("preview-heic-model", Tag::Model),
        ("preview-heic-lens", Tag::LensModel),
        ("preview-heic-taken", Tag::DateTimeOriginal),
        ("preview-heic-exposure", Tag::ExposureTime),
        ("preview-heic-aperture", Tag::FNumber),
        ("preview-heic-iso", Tag::PhotographicSensitivity),
        ("preview-heic-focal-length", Tag::FocalLength),
    ];
    let info = info
        .into_iter()
        .filter_map(|(label, tag)| Some((label, value(tag)?)))
        .collect();
    // A position is a latitude and a longitude that are numbers.
    let located = [Tag::GPSLatitude, Tag::GPSLongitude]
        .into_iter()
        .all(|tag| {
            exif.get_field(tag, In::PRIMARY)
                .is_some_and(|field| is_real(&field.value))
        });
    let exif = exif
        .fields()
        .filter(|field| field.ifd_num == In::PRIMARY && field.tag != Tag::Orientation)
        .filter(|field| located || field.tag.context() != Context::Gps)
        .filter_map(|field| {
            let mut value = shown(field, &exif)?;
            if value.chars().count() > MAX_VALUE {
                value = value.chars().take(MAX_VALUE).collect::<String>() + "…";
            }
            Some((field.tag.to_string(), value))
        })
        .collect();
    Rows { info, exif }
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
/// also for bytes `kamadak-exif` cannot read, a camera's own notes for one.
/// A date reads `YYYY-MM-DD HH:MM`.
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
        // `5.960000038` as an iPhone writes it.
        (Value::Rational(lengths), Tag::FocalLength) => lengths
            .first()
            .map(|length| format!("{} mm", (length.to_f64() * 100.0).round() / 100.0)),
        _ => None,
    };
    let text = text.unwrap_or_else(|| field.display_value().with_unit(exif).to_string());
    let text = text.trim();
    let bare = text
        .strip_prefix('"')
        .and_then(|text| text.strip_suffix('"'));
    let text = bare.unwrap_or(text).trim();
    (!text.is_empty() && !text.starts_with("0x"))
        .then(|| exif_words::worded("preview-heic-exif", field, text))
}

/// An exposure time as cameras show it: `1/250 s`, `0.3 s`, `2.5 s`. An
/// iPhone has it as 1/121 or 8333/1000000.
fn exposure(time: Rational) -> String {
    let seconds = time.to_f64();
    let part = (1.0 / seconds).round();
    let short =
        seconds > 0.0 && (seconds < 0.25 || part > 1.0 && (seconds * part - 1.0).abs() < 0.01);
    if short {
        format!("1/{part} s")
    } else {
        format!("{} s", (seconds * 10.0).round() / 10.0)
    }
}
