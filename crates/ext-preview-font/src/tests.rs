//! The fonts here are made by `tests/fixtures/make.py`.

use std::time::{Duration, Instant};

use super::*;

const TTF: &[u8] = include_bytes!("../tests/fixtures/latin.ttf");
const WOFF: &[u8] = include_bytes!("../tests/fixtures/latin.woff");
const WOFF2: &[u8] = include_bytes!("../tests/fixtures/latin.woff2");
const OTF: &[u8] = include_bytes!("../tests/fixtures/latin.otf");
const TTC: &[u8] = include_bytes!("../tests/fixtures/two.ttc");
const GREEK: &[u8] = include_bytes!("../tests/fixtures/greek.ttf");
const SYMBOL: &[u8] = include_bytes!("../tests/fixtures/symbol.ttf");
const VARIABLE: &[u8] = include_bytes!("../tests/fixtures/variable.ttf");
/// Each glyph is made of eight others, fourteen times over.
const PARTS: &[u8] = include_bytes!("../tests/fixtures/parts.ttf");
/// Each subroutine calls the next one forty times, eight times over.
const CALLS: &[u8] = include_bytes!("../tests/fixtures/calls.otf");
/// A number of each glyph depends on ten thousand axes.
const AXES: &[u8] = include_bytes!("../tests/fixtures/axes.woff");
/// The dictionary that goes with each glyph has 600 KB.
const DICTIONARY: &[u8] = include_bytes!("../tests/fixtures/dictionary.woff");
/// The dictionary has a long number that is read a hundred thousand times.
const MATRIX: &[u8] = include_bytes!("../tests/fixtures/matrix.woff");
/// A glyph has two thousand accents, whose name stands behind half a million others.
const NAMES: &[u8] = include_bytes!("../tests/fixtures/names.woff");
/// Each glyph has eight parts of thirty thousand empty contours.
const CONTOURS: &[u8] = include_bytes!("../tests/fixtures/contours.woff");
const CFF: &[u8] = include_bytes!("../tests/fixtures/cff.otf");
const CFF2: &[u8] = include_bytes!("../tests/fixtures/cff2.otf");

/// Without its messages a lookup answers with the key.
fn english() {
    ext::i18n::add_bundled("en", include_str!("../locales/en.ftl"));
}

fn open(bytes: &[u8]) -> FontDoc {
    english();
    FontDoc::new(bytes.to_vec()).unwrap_or_else(|e| panic!("{e}"))
}

fn request(width: u32, height: u32) -> RenderRequest {
    RenderRequest {
        width,
        height,
        scale: 1.0,
        dark: false,
    }
}

/// The pixels of a frame, which a failed comparison does not print.
#[derive(PartialEq)]
struct Picture {
    width: u32,
    height: u32,
    data: Vec<u8>,
}

impl std::fmt::Debug for Picture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "a picture of {} × {}", self.width, self.height)
    }
}

fn pixels(frame: Result<Frame, Error>) -> Picture {
    match frame {
        Ok(Frame::Rgba {
            width,
            height,
            data,
        }) => {
            assert_eq!(data.len(), width as usize * height as usize * 4);
            Picture {
                width,
                height,
                data: data.to_vec(),
            }
        }
        other => panic!("no picture: {other:?}"),
    }
}

fn row(doc: &FontDoc, key: &str) -> Option<String> {
    let sections = doc.sections();
    let row = sections[0].rows.iter().find(|(name, _)| name == key)?;
    Some(row.1.clone())
}

/// Whatever is wrong with the bytes, opening and drawing them ends with a
/// picture or with an error. Not through the document, whose guard would
/// hide a panic.
fn survives(bytes: &[u8]) -> Result<(), FontError> {
    let file = FontFile::new(bytes.to_vec())?;
    for index in 0..file.fonts().min(3) {
        let font = file.font(index)?;
        let facts = Facts::of(&font);
        assert!(facts.name().chars().count() <= 700);
        let space = Space {
            width: 160,
            height: Some(200),
            scale: 1.0,
        };
        sample::sample(&font, "The quick brown fox", space)?;
        sample::thumbnail(&font, 48)?;
    }
    Ok(())
}

#[test]
fn a_font_is_told_by_its_first_bytes() {
    for (bytes, kind) in [
        (TTF, Kind::Single),
        (OTF, Kind::Single),
        (TTC, Kind::Collection),
        (WOFF, Kind::Woff),
        (WOFF2, Kind::Woff2),
    ] {
        assert_eq!(Kind::of(&bytes[..64]), Some(kind));
    }
    // An Access database begins like a TrueType font.
    assert_eq!(Kind::of(b"\0\x01\0\0Standard Jet DB\0"), None);
    assert_eq!(Kind::of(b"\0\x01\0\0"), None);
    assert_eq!(Kind::of(b""), None);
    assert_eq!(Kind::of(b"%PDF-1.7 and so on"), None);
}

#[test]
fn a_font_gives_the_same_sample_plain_and_packed() {
    let mut plain = open(TTF);
    let sample = pixels(plain.render(0, request(640, 640)));
    let thumbnail = pixels(plain.thumbnail(request(96, 96)));
    for (bytes, format) in [(WOFF, "WOFF"), (WOFF2, "WOFF2")] {
        let mut packed = open(bytes);
        assert_eq!(packed.format(), format);
        assert_eq!(packed.facts(), plain.facts());
        let packed_sample = pixels(packed.render(0, request(640, 640)));
        assert_eq!(packed_sample, sample, "{format}");
        let packed_thumbnail = pixels(packed.thumbnail(request(96, 96)));
        assert_eq!(packed_thumbnail, thumbnail, "{format}");
    }
}

#[test]
fn the_fonts_of_a_collection_are_pages() {
    let mut doc = open(TTC);
    assert_eq!(doc.pages(), Some(2));
    let first = pixels(doc.render(0, request(400, 400)));
    assert_eq!(doc.status()[1], "Rick Test Regular");
    assert_eq!(row(&doc, "Font").as_deref(), Some("1 of 2"));
    let second = pixels(doc.render(1, request(400, 400)));
    assert_ne!(first, second);
    assert_eq!(doc.status()[1], "Rick Greek Regular");
    assert_eq!(row(&doc, "Font").as_deref(), Some("2 of 2"));
    assert_eq!(second, pixels(open(GREEK).render(0, request(400, 400))));
    assert!(matches!(
        doc.render(2, request(400, 400)),
        Err(Error::NotFound)
    ));
    assert_eq!(open(TTF).pages(), None);
}

#[test]
fn file_info_says_what_the_font_says() {
    let doc = open(TTF);
    let rows: Vec<(String, String)> = doc.sections().remove(0).rows;
    let rows: Vec<(&str, &str)> = rows.iter().map(|(k, v)| (&**k, &**v)).collect();
    assert_eq!(
        rows,
        [
            ("Format", "TTF, TrueType outlines"),
            ("Family", "Rick Test"),
            ("Style", "Regular"),
            ("Version", "1.002"),
            ("Glyphs", "97"),
            ("Designer", "Nobody in particular"),
            ("Licence", "Free for any use."),
            ("Embedding", "Allowed for viewing and printing"),
            ("Size", "9.9 KiB"),
        ]
    );
    let doc = open(OTF);
    assert_eq!(
        doc.status(),
        ["OTF", "Rick Test Medium", "96 glyphs", "6.2 KiB"]
    );
    assert_eq!(row(&doc, "Embedding").as_deref(), Some("Allowed"));
    let doc = open(VARIABLE);
    assert_eq!(
        row(&doc, "Variable axes").as_deref(),
        Some("Weight 100 to 900")
    );
}

#[test]
fn a_font_without_outlines_says_so() {
    // The outlines under a name nobody looks for, as in a font of pictures.
    let mut bytes = TTF.to_vec();
    let table = bytes
        .windows(4)
        .position(|tag| tag == b"glyf")
        .unwrap_or_else(|| panic!("no glyf"));
    bytes[table..table + 4].copy_from_slice(b"glyz");
    let mut doc = open(&bytes);
    assert_eq!(row(&doc, "Format").as_deref(), Some("TTF"));
    for frame in [
        doc.render(0, request(400, 400)),
        doc.thumbnail(request(64, 64)),
    ] {
        let error = frame
            .err()
            .unwrap_or_else(|| panic!("a picture of nothing"));
        assert!(error.to_string().contains("has no outlines"), "{error}");
    }
}

#[test]
fn a_font_that_is_cut_off_says_so() {
    for bytes in [TTF, OTF, TTC, WOFF, WOFF2, SYMBOL] {
        for end in (0..bytes.len()).step_by(61) {
            // The tables that are missing may be ones nobody needs.
            if let Err(error) = survives(&bytes[..end]) {
                assert!(
                    matches!(error, FontError::Damaged(_) | FontError::NotAFont),
                    "{end}: {error}"
                );
            }
        }
        let half = survives(&bytes[..bytes.len() / 2]);
        assert!(matches!(half, Err(FontError::Damaged(_))), "{half:?}");
    }
}

#[test]
fn a_damaged_font_does_not_panic() {
    let mut state = 0x2545_f491_4f6c_dd1d_u64;
    let mut random = move |below: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        usize::try_from(state % below as u64).unwrap_or(0)
    };
    for bytes in [
        TTF, OTF, TTC, WOFF, WOFF2, SYMBOL, GREEK, VARIABLE, CALLS, PARTS, CFF, CFF2,
    ] {
        for _ in 0..5 {
            let mut bytes = bytes.to_vec();
            for _ in 0..=random(8) {
                let at = random(bytes.len());
                bytes[at] = [0, 1, 0x7f, 0x80, 0xff, 10, 29][random(7)];
            }
            let _ = survives(&bytes);
        }
    }
}

/// All have glyphs that would take longer than anybody waits, or more memory
/// than there is.
#[test]
fn a_glyph_that_never_ends_is_left_out() {
    let started = Instant::now();
    for bytes in [PARTS, CALLS, AXES, CONTOURS, MATRIX] {
        let result = survives(bytes);
        assert!(matches!(result, Err(FontError::NoOutlines)), "{result:?}");
    }
    // Read once, not for each glyph, it does no harm; and here only one
    // glyph does.
    for bytes in [DICTIONARY, NAMES] {
        let result = survives(bytes);
        assert!(result.is_ok(), "{result:?}");
    }
    assert!(started.elapsed() < Duration::from_secs(20));
}

#[test]
fn a_font_whose_characters_are_not_listed_in_a_way_that_is_read_says_so() {
    // The list of characters under the platform of old Macintosh fonts.
    let mut bytes = SYMBOL.to_vec();
    let font = FontFile::new(bytes.clone()).unwrap_or_else(|e| panic!("{e}"));
    let font = font.font(0).unwrap_or_else(|e| panic!("{e}"));
    let table = font.table_directory().table_records().iter();
    let table = table
        .filter(|record| record.tag() == skrifa::Tag::new(b"cmap"))
        .map(|record| record.offset() as usize)
        .sum::<usize>();
    assert_eq!(bytes[table + 4..table + 8], [0, 3, 0, 0]);
    bytes[table + 5] = 1;
    let result = survives(&bytes);
    assert!(matches!(result, Err(FontError::NoCharacters)), "{result:?}");
}

/// The fonts of a collection are listed beside what is packed.
#[test]
fn a_woff2_with_too_long_a_list_of_fonts_is_refused() {
    let mut bytes = WOFF2.to_vec();
    bytes.resize(bytes.len() + (1 << 20), 0);
    let length = u32::try_from(bytes.len()).unwrap_or(0);
    bytes[8..12].copy_from_slice(&length.to_be_bytes());
    let result = FontFile::new(bytes);
    assert!(matches!(result, Err(FontError::TooLarge(_))), "{result:?}");
}

/// Two hundred tables of a megabyte, all in the same place.
#[test]
fn a_woff_that_unpacks_to_too_much_is_refused_before_it_is() {
    let mut bytes = WOFF[..44].to_vec();
    bytes[12..14].copy_from_slice(&200_u16.to_be_bytes());
    let table = 44 + 200 * 20;
    for index in 0..200_u32 {
        bytes.extend_from_slice(&(0x6161_6161 + index).to_be_bytes());
        for number in [table, 1_u32 << 20, 1 << 20, 0] {
            bytes.extend_from_slice(&number.to_be_bytes());
        }
    }
    bytes.resize(bytes.len() + (1 << 20), 0);
    let length = u32::try_from(bytes.len()).unwrap_or(0);
    bytes[8..12].copy_from_slice(&length.to_be_bytes());
    let result = FontFile::new(bytes);
    assert!(matches!(result, Err(FontError::TooLarge(_))), "{result:?}");
}

/// The pane rounds what it asks for up to 64 pixels: the frame is not
/// larger than the pane was before, or its letters would be scaled.
#[test]
fn a_sample_is_not_larger_than_the_pane() {
    let mut doc = open(TTF);
    for pane in [257_u32, 300, 320] {
        let asked = pane.next_multiple_of(64);
        let Picture { width, height, .. } = pixels(doc.render(0, request(asked, asked)));
        assert!(
            width <= pane && height <= pane,
            "{pane}: {width} × {height}"
        );
        assert!(pane - width < 64);
    }
    // At actual size it is as high as it needs to be.
    let Picture { width, height, .. } = pixels(doc.render(0, request(ACTUAL_SIZE, ACTUAL_SIZE)));
    assert_eq!(width, 960);
    assert!((400..1500).contains(&height), "{height}");
    // And a pane of nothing is no reason to fail.
    pixels(doc.render(0, request(0, 0)));
    pixels(doc.thumbnail(request(0, 0)));
}

#[test]
fn a_sample_has_the_colour_of_the_scheme_and_a_thumbnail_its_own() {
    let mut doc = open(TTF);
    let mut asked = request(400, 400);
    for (dark, colour) in [(false, LIGHT), (true, DARK)] {
        asked.dark = dark;
        let Picture { data, .. } = pixels(doc.render(0, asked));
        assert!(data.chunks(4).all(|pixel| pixel[..3] == colour));
        assert!(data.chunks(4).any(|pixel| pixel[3] == 255));
        assert_eq!(data[3], 0, "the pane shows through");
    }
    let light = pixels(doc.thumbnail(request(64, 64)));
    asked = request(64, 64);
    asked.dark = true;
    assert_eq!(light, pixels(doc.thumbnail(asked)));
    assert_eq!((light.width, light.height), (64, 64));
    assert_eq!(light.data[..4], [0xfa, 0xfa, 0xfa, 0xff]);
}

#[test]
fn counts_and_sizes_are_written_for_people() {
    assert_eq!(grouped(97), "97");
    assert_eq!(grouped(2_548), "2,548");
    assert_eq!(format_size(63), "63 B");
    assert_eq!(format_size(6_372), "6.2 KiB");
    assert_eq!(format_size(624_640), "610 KiB");
    assert_eq!(format_size(16_791_251), "16 MiB");
}
