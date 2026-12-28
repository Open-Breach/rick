//! The words of the EXIF rows. `kamadak-exif` writes the value of a tag and
//! its unit in English; a value of the standard, such as `manual exposure`,
//! gets a message of the previewer's translation files. The RAW and
//! the HEIC previewer have this file too, with messages of their own.

use exif::{Context, Field, Tag, Value};
use ext::t;

/// `text`, which `kamadak-exif` wrote for `field`, in the language in use.
/// The messages are named `prefix` and the English words
/// (`…-exif-manual-exposure`); what has none stays, and so does a text of
/// the file's own.
pub(crate) fn worded(prefix: &str, field: &Field, text: &str) -> String {
    let own = matches!(field.value, Value::Ascii(_))
        && field.tag.context() != Context::Gps
        && !matches!(
            field.tag,
            Tag::DateTime | Tag::DateTimeOriginal | Tag::DateTimeDigitized
        );
    if own {
        return text.to_owned();
    }
    let word = |english: &str| {
        let key = key(prefix, english);
        let said = t!(&key);
        (said != key).then_some(said)
    };
    let tokens: Vec<&str> = text.split(' ').collect();
    if let [degrees, "deg", minutes, "min", seconds, "sec", side] = tokens[..] {
        return t!(
            &format!("{prefix}-position"),
            degrees = degrees,
            minutes = minutes,
            seconds = seconds,
            side = side
        );
    }
    // A place in the picture: `circle (x=10, y=20, d=5)`.
    if let Some((shape, place)) = text.split_once(" (x=") {
        let shape = word(shape).unwrap_or_else(|| shape.to_owned());
        return format!("{shape} (x={place}");
    }
    // One value, or several as those of a flash; a number has its unit.
    let part = |part: &str| {
        word(part)
            .or_else(|| {
                let (value, unit) = part.split_once(' ')?;
                match (word(value), word(unit)) {
                    (None, None) => None,
                    (said, unit_said) => Some(format!(
                        "{} {}",
                        said.as_deref().unwrap_or(value),
                        unit_said.as_deref().unwrap_or(unit)
                    )),
                }
            })
            .unwrap_or_else(|| part.to_owned())
    };
    text.split(", ").map(part).collect::<Vec<_>>().join(", ")
}

/// The key of the message for `english`: its letters and digits, in lower
/// case, with a dash for all that is between them.
fn key(prefix: &str, english: &str) -> String {
    let words = english.split(|c: char| !c.is_ascii_alphanumeric());
    let mut key = prefix.to_owned();
    for word in words.filter(|word| !word.is_empty()) {
        key.push('-');
        key.push_str(&word.to_ascii_lowercase());
    }
    key
}

#[cfg(test)]
mod tests {
    use super::*;
    use exif::In;

    /// What needs no message: a name, or an abbreviation of the standard.
    const NAMES: &[&str] = &[
        "Modified Huffman",
        "JPEG",
        "PackBits",
        "RGB",
        "YCbCr",
        "cm",
        "D50",
        "D55",
        "D65",
        "D75",
        "sRGB",
    ];

    /// Every value `kamadak-exif` has words for has a message in both
    /// languages, and the English one is those words: an update of the
    /// crate that words one another way shows here.
    #[test]
    fn every_value_of_the_standard_has_its_message() {
        let prefix = format!("{}-exif", env!("CARGO_PKG_NAME").trim_start_matches("ext-"));
        let messages = |language: &str| {
            let path = format!("{}/locales/{language}.ftl", env!("CARGO_MANIFEST_DIR"));
            std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
        };
        let (en, de) = (messages("en"), messages("de"));
        let check = |english: &str| {
            let key = key(&prefix, english);
            assert!(
                en.lines().any(|line| line == format!("{key} = {english}")),
                "{key} = {english}"
            );
            assert!(
                de.lines()
                    .any(|line| line.starts_with(&format!("{key} = "))),
                "{key} has no German"
            );
        };
        let tags = [
            Tag::Compression,
            Tag::PhotometricInterpretation,
            Tag::Orientation,
            Tag::PlanarConfiguration,
            Tag::ResolutionUnit,
            Tag::YCbCrPositioning,
            Tag::ExposureProgram,
            Tag::MeteringMode,
            Tag::LightSource,
            Tag::Flash,
            Tag::ColorSpace,
            Tag::SensingMethod,
            Tag::FileSource,
            Tag::SceneType,
            Tag::CustomRendered,
            Tag::ExposureMode,
            Tag::WhiteBalance,
            Tag::SceneCaptureType,
            Tag::GainControl,
            Tag::Contrast,
            Tag::Saturation,
            Tag::Sharpness,
            Tag::SubjectDistanceRange,
            Tag::CompositeImage,
            Tag::GPSAltitudeRef,
            Tag::GPSDifferential,
        ];
        for tag in tags {
            for number in (0..=u8::MAX).map(u16::from).chain([0xFFFF]) {
                let value = match tag {
                    Tag::FileSource | Tag::SceneType => {
                        Value::Undefined(number.to_le_bytes()[..1].to_vec(), 0)
                    }
                    Tag::GPSAltitudeRef => Value::Byte(number.to_le_bytes()[..1].to_vec()),
                    _ => Value::Short(vec![number]),
                };
                let text = value.display_as(tag).to_string();
                // A number the standard keeps for later stays as it is.
                if text.starts_with('[') {
                    continue;
                }
                for part in text.split(", ").filter(|part| !NAMES.contains(part)) {
                    check(part);
                }
            }
        }
        for (tag, letters) in [
            (Tag::GPSStatus, "AV"),
            (Tag::GPSMeasureMode, "23"),
            (Tag::GPSSpeedRef, "N"),
            (Tag::GPSTrackRef, "TM"),
            (Tag::GPSDestDistanceRef, "MN"),
        ] {
            for letter in letters.bytes() {
                let value = Value::Ascii(vec![vec![letter]]);
                check(&value.display_as(tag).to_string());
            }
        }
        for size in [[1, 1], [2, 1], [2, 2], [4, 1], [4, 2], [4, 4]] {
            let value = Value::Short(size.to_vec());
            let text = value.display_as(Tag::YCbCrSubSampling).to_string();
            text.split(", ").for_each(check);
        }
        for tag in [
            Tag::XResolution,
            Tag::PixelXDimension,
            Tag::GPSAltitude,
            Tag::GPSImgDirection,
            Tag::Temperature,
        ] {
            let field = Field {
                tag,
                ifd_num: In::PRIMARY,
                value: Value::Rational(vec![(72, 1).into()]),
            };
            let text = field.display_value().with_unit(()).to_string();
            check(text.split_once(' ').map_or(text.as_str(), |(_, unit)| unit));
        }
    }
}
