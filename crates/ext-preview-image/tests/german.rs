//! What a user who chose German reads in the image previewer. The language
//! belongs to the whole process, so this is a test program of its own with
//! one test.

use std::io::Cursor;

use exif::experimental::Writer;
use exif::{Field, In, Tag, Value};
use ext::{PreviewDoc as _, i18n};
use ext_preview_image::ImageDoc;
use ext_preview_image::svg::SvgDoc;

/// A JPEG of one pixel with these tags.
fn photo(fields: &[Field]) -> Vec<u8> {
    let mut jpeg = Cursor::new(Vec::new());
    image::RgbImage::new(1, 1)
        .write_to(&mut jpeg, image::ImageFormat::Jpeg)
        .unwrap_or_else(|e| panic!("{e}"));
    let mut block = Cursor::new(Vec::new());
    let mut writer = Writer::new();
    for field in fields {
        writer.push_field(field);
    }
    writer
        .write(&mut block, false)
        .unwrap_or_else(|e| panic!("{e}"));
    let mut segment = b"Exif\0\0".to_vec();
    segment.extend(block.into_inner());
    let length = u16::try_from(segment.len() + 2).unwrap_or_else(|e| panic!("{e}"));
    let jpeg = jpeg.into_inner();
    [
        &jpeg[..2],
        &[0xFF, 0xE1],
        &length.to_be_bytes(),
        &segment,
        &jpeg[2..],
    ]
    .concat()
}

#[test]
fn the_previewer_speaks_german() {
    i18n::add_bundled("en", include_str!("../locales/en.ftl"));
    i18n::add_bundled("de", include_str!("../locales/de.ftl"));
    i18n::set_language(Some("de"));

    // The values of the standard, with their units; a text of the file's
    // own stays even where it is a word the standard has too.
    let short = |number| Value::Short(vec![number]);
    let ascii = |text: &str| Value::Ascii(vec![text.as_bytes().to_vec()]);
    let ratio = |numbers: &[u32]| Value::Rational(numbers.iter().map(|n| (*n, 1).into()).collect());
    let rows = [
        (Tag::Model, ascii("manual"), "manual"),
        (Tag::Orientation, short(6), "Zeile 0 rechts, Spalte 0 oben"),
        (Tag::XResolution, ratio(&[72]), "72 Pixel pro Zoll"),
        (
            Tag::DateTimeOriginal,
            ascii("    :  :     :  :  "),
            "unbekannt",
        ),
        (
            Tag::Flash,
            short(0x59),
            "ausgelöst, ohne Erkennung des Reflexlichts, automatisch, gegen rote Augen",
        ),
        (
            Tag::SubjectArea,
            Value::Short(vec![10, 20, 5]),
            "Kreis (x=10, y=20, d=5)",
        ),
        (Tag::LightSource, short(99), "[reserved light source 99]"),
        (Tag::ExposureMode, short(1), "manuelle Belichtung"),
        (Tag::FocalLength, ratio(&[50]), "50 mm"),
        (Tag::GPSLatitudeRef, ascii("N"), "N"),
        (Tag::GPSLatitude, ratio(&[50, 7, 30]), "50° 7′ 30″ N"),
        (Tag::GPSLongitudeRef, ascii("E"), "E"),
        (Tag::GPSLongitude, ratio(&[8, 41, 0]), "8° 41′ 0″ E"),
        (
            Tag::GPSAltitude,
            ratio(&[112]),
            "112 m über dem Meeresspiegel",
        ),
    ];
    let fields: Vec<Field> = rows
        .iter()
        .map(|(tag, value, _)| Field {
            tag: *tag,
            ifd_num: In::PRIMARY,
            value: value.clone(),
        })
        .collect();
    let doc = ImageDoc::new(photo(&fields)).unwrap_or_else(|e| panic!("{e}"));
    let shown = &doc.header().exif_all;
    for (tag, _, wanted) in &rows {
        let row = shown.iter().find(|(name, _)| *name == tag.to_string());
        assert_eq!(row.map(|(_, value)| value.as_str()), Some(*wanted), "{tag}");
    }

    // What does not open, in one sentence without the decoder's words.
    let refused = |bytes: &[u8]| match ImageDoc::new(bytes.to_vec()) {
        Err(error) => ext::said(&error),
        Ok(_) => panic!("opened"),
    };
    assert_eq!(
        refused(b"no picture"),
        "das ist kein Bild, das diese Vorschau dekodieren kann"
    );
    assert_eq!(
        refused(b"\x89PNG\r\n\x1a\n\0\0"),
        "das Bild ist beschädigt, unvollständig oder von unbekannter Art"
    );

    // Why an SVG is not drawn.
    for (svg, wanted) in [
        (
            "<svg xmlns='http://www.w3.org/2000/svg'><g></svg>",
            "nicht dargestellt: „g“ erwartet, nicht „svg“ in Zeile 1, Spalte 44",
        ),
        (
            "<svg xmlns='http://www.w3.org/2000/svg' width='0' height='0'/>",
            "nicht dargestellt: das SVG hat eine ungültige Größe",
        ),
    ] {
        let doc = SvgDoc::new("a.svg", svg.as_bytes()).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(doc.parse_error(), Some(wanted), "{:?}", doc.status());
    }
}
