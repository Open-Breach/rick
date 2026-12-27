use std::sync::Once;

use types::{Attrs, EntryId, ProviderId};

use super::*;
use crate::fixtures::{RGB, Sample};

/// Registers the plugin's own texts, as the host does.
fn texts() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| ext::i18n::add_bundled("en", include_str!("../locales/en.ftl")));
}

fn open(bytes: Vec<u8>) -> PsdDoc {
    texts();
    PsdDoc::from_bytes(bytes, CancelToken::new()).unwrap_or_else(|e| panic!("{e}"))
}

fn req(width: u32, height: u32) -> RenderRequest {
    RenderRequest {
        width,
        height,
        scale: 1.0,
        dark: false,
    }
}

/// Width, height and pixels of a frame.
fn pixels(frame: Result<Frame, Error>) -> (u32, u32, Vec<[u8; 4]>) {
    match frame {
        Ok(Frame::Rgba {
            width,
            height,
            data,
        }) => {
            let pixels = data.as_chunks::<4>().0.to_vec();
            assert_eq!(pixels.len(), (width * height) as usize);
            (width, height, pixels)
        }
        other => panic!("no picture: {other:?}"),
    }
}

/// The pixels of a file at its own size.
fn shown(sample: &Sample) -> Vec<[u8; 4]> {
    let mut doc = open(sample.bytes());
    if let Some(document) = &doc.instead {
        panic!("{}", document.text());
    }
    let (width, height, pixels) = pixels(doc.render(0, req(8192, 8192)));
    assert_eq!((width, height), sample.size);
    pixels
}

/// The text shown where there is no picture.
fn told(bytes: Vec<u8>) -> String {
    match open(bytes).content() {
        Some(Content::Document(document)) => document.text(),
        other => panic!("no text: {other:?}"),
    }
}

/// The message for a file that does not open at all.
fn refused(bytes: Vec<u8>) -> String {
    texts();
    match PsdDoc::from_bytes(bytes, CancelToken::new()) {
        Ok(doc) => panic!("opened: {doc:?}"),
        Err(error) => error.to_string(),
    }
}

fn row(doc: &PsdDoc, key: &str) -> Option<String> {
    let key = t!(key);
    let rows = doc.sections().swap_remove(0).rows;
    rows.into_iter().find(|(k, _)| *k == key).map(|(_, v)| v)
}

/// The rows of the section with the layers.
fn listed(doc: &PsdDoc) -> Vec<(String, String)> {
    let mut sections = doc.sections();
    assert_eq!(sections.len(), 2);
    sections.remove(1).rows
}

/// Channels with 16 bits.
fn deep(channels: &[&[u16]]) -> Vec<Vec<u8>> {
    let channel = |values: &&[u16]| values.iter().flat_map(|v| v.to_be_bytes()).collect();
    channels.iter().map(channel).collect()
}

/// Channels with 32 bits.
fn light(channels: &[&[f32]]) -> Vec<Vec<u8>> {
    let channel = |values: &&[f32]| values.iter().flat_map(|v| v.to_be_bytes()).collect();
    channels.iter().map(channel).collect()
}

/// A picture with runs and noise, large enough for more than one window.
fn noise(width: u32, height: u32, channels: usize) -> Vec<Vec<u8>> {
    let mut random = Random(7);
    (0..channels)
        .map(|_| {
            (0..width * height)
                .map(|at| if at / 50 % 2 == 0 { 200 } else { random.byte() })
                .collect()
        })
        .collect()
}

/// Numbers that are the same in every run.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, end: usize) -> usize {
        usize::try_from(self.next() >> 16).unwrap_or(0) % end
    }

    fn byte(&mut self) -> u8 {
        self.next().to_be_bytes()[3]
    }
}

fn jpeg(width: u32, height: u32, colour: [u8; 3]) -> Vec<u8> {
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(width, height, image::Rgb(colour))
        .write_to(&mut bytes, image::ImageFormat::Jpeg)
        .unwrap_or_else(|e| panic!("{e}"));
    bytes.into_inner()
}

/// Two pixels, red and half blue.
fn two() -> Sample {
    Sample::new(RGB, 8, (2, 1), vec![vec![255, 0], vec![0, 0], vec![0, 128]])
}

#[test]
fn a_picture_shows_as_it_is_stored() {
    for large in [false, true] {
        for packed in [false, true] {
            let channels = noise(700, 500, 3);
            let sample = Sample {
                large,
                packed,
                ..Sample::new(RGB, 8, (700, 500), channels.clone())
            };
            let shown = shown(&sample);
            for (at, pixel) in shown.iter().enumerate() {
                let stored = [channels[0][at], channels[1][at], channels[2][at], 255];
                assert_eq!(*pixel, stored, "{large} {packed} {at}");
            }
        }
    }
}

#[test]
fn every_depth_and_colour_mode_shows() {
    // 16 bits, and 32, which are amounts of light.
    let sample = Sample::new(
        RGB,
        16,
        (2, 1),
        deep(&[&[0xffff, 0x8080], &[0, 0x4040], &[0x0101, 0]]),
    );
    assert_eq!(shown(&sample), [[255, 0, 1, 255], [128, 64, 0, 255]]);
    let values: [&[f32]; 3] = [&[1.0, 0.215_86], &[0.0, f32::NAN], &[7.5, -3.0]];
    let sample = Sample::new(RGB, 32, (2, 1), light(&values));
    assert_eq!(shown(&sample), [[255, 0, 255, 255], [128, 0, 0, 255]]);

    let sample = Sample::new(1, 8, (3, 1), vec![vec![0, 77, 255]]);
    let greys = [0, 77, 255].map(|v| [v, v, v, 255]);
    assert_eq!(shown(&sample), greys);
    let sample = Sample::new(1, 32, (2, 1), light(&[&[0.215_86, 1.0]]));
    assert_eq!(shown(&sample), [[128, 128, 128, 255], [255; 4]]);

    // A bit that is set is black; a row ends at a whole byte.
    let sample = Sample::new(0, 1, (9, 2), vec![vec![0b0111_1111, 0x80, 0xff, 0]]);
    let black: Vec<bool> = shown(&sample).iter().map(|p| p[0] == 0).collect();
    let mut expected = [true; 18];
    expected[0] = false;
    expected[17] = false;
    assert_eq!(black, expected);

    // Every ink is full at zero.
    let inks = vec![
        vec![255, 0, 255, 128],
        vec![255, 255, 255, 255],
        vec![255, 255, 255, 255],
        vec![255, 255, 0, 128],
    ];
    let sample = Sample::new(4, 8, (4, 1), inks);
    assert_eq!(
        shown(&sample),
        [
            [255, 255, 255, 255],
            [0, 255, 255, 255],
            [0, 0, 0, 255],
            [64, 128, 128, 255],
        ]
    );
    assert!(
        open(sample.bytes())
            .status()
            .contains(&"colours converted simply".to_owned())
    );

    // White, black, and the red of sRGB, which is 54.3, 80.8, 69.9.
    let sample = Sample::new(
        9,
        8,
        (3, 1),
        vec![vec![255, 0, 138], vec![128, 128, 209], vec![128, 128, 198]],
    );
    let shown_lab = shown(&sample);
    assert_eq!(shown_lab[..2], [[255; 4], [0, 0, 0, 255]]);
    let [r, g, b, _] = shown_lab[2];
    assert!(r >= 253 && g <= 12 && b <= 12, "{:?}", shown_lab[2]);

    let sample = Sample::new(8, 8, (1, 1), vec![vec![90]]);
    assert_eq!(shown(&sample), [[90, 90, 90, 255]]);
    let doc = open(sample.bytes());
    assert_eq!(
        doc.status()[2..],
        ["Duotone 8-bit", "41 B", "shown in greys"]
    );
}

#[test]
fn an_indexed_picture_has_its_colours_and_its_transparent_one() {
    let mut table = vec![0; 768];
    (table[1], table[256 + 1], table[512 + 1]) = (10, 20, 30);
    let mut sample = Sample::new(2, 8, (3, 1), vec![vec![0, 1, 2]]);
    sample.table = table;
    let (black, own) = ([0, 0, 0, 255], [10, 20, 30, 255]);
    assert_eq!(shown(&sample), [black, own, black]);
    sample.resources.push((1047, vec![0, 2]));
    assert_eq!(shown(&sample), [black, own, [0; 4]]);
    // Shrunk to a pixel it is two thirds there, of the two colours alone.
    let (_, _, one) = pixels(open(sample.bytes()).render(0, req(1, 1)));
    assert_eq!(one, [[5, 10, 15, 170]]);
    // Without a table there is nothing to look the places up in.
    sample.table.clear();
    assert!(told(sample.bytes()).contains("damaged"));
}

#[test]
fn transparency_shows_what_is_behind_it() {
    // Red at a half, mixed with white; nothing; blue as it is.
    let channels = vec![
        vec![255, 255, 0],
        vec![127, 255, 0],
        vec![127, 255, 255],
        vec![128, 0, 255],
    ];
    let mut sample = Sample::new(RGB, 8, (3, 1), channels).layers(&["one"]);
    sample.transparent = true;
    assert_eq!(shown(&sample), [[255, 0, 0, 128], [0; 4], [0, 0, 255, 255]]);
    // The same channel is a saved selection where the file does not say
    // that it is the transparency.
    sample.transparent = false;
    assert_eq!(
        shown(&sample),
        [[255, 127, 127, 255], [255; 4], [0, 0, 255, 255]]
    );

    // With 16 bits a block of its own says it.
    let half: [&[u16]; 4] = [&[0xffff], &[0x7fff], &[0x7fff], &[0x8000]];
    for large in [false, true] {
        let mut sample = Sample::new(RGB, 16, (1, 1), deep(&half)).layers(&["one"]);
        sample.large = large;
        assert_eq!(shown(&sample), [[255, 127, 127, 255]]);
        sample.transparent = true;
        assert_eq!(shown(&sample), [[255, 0, 0, 128]]);
    }

    // The mark without a channel for it is no transparency.
    let mut sample = two().layers(&["one"]);
    sample.transparent = true;
    assert_eq!(shown(&sample), [[255, 0, 0, 255], [0, 0, 128, 255]]);
}

#[test]
fn colours_that_are_not_mixed_with_white_stay_as_they_are() {
    // What is not there says nothing of how the rest is stored, and the
    // light one alone could be either.
    let colours = [
        [0, 0, 0, 0],
        [250, 251, 252, 200],
        [128, 128, 128, 128],
        [128, 128, 128, 64],
        [90, 20, 20, 191],
        [200, 180, 160, 100],
        [10, 20, 30, 255],
    ];
    let channel = |at: usize| colours.map(|colour| colour[at]).to_vec();
    let channels: Vec<_> = (0..4).map(channel).collect();
    let mut sample = Sample::new(RGB, 8, (7, 1), channels.clone()).layers(&["one"]);
    sample.transparent = true;
    assert_eq!(shown(&sample), colours);
    // Neither does the size it is shown at make a difference to that.
    let mut doc = open(sample.bytes());
    let (_, _, first) = pixels(doc.render(0, req(1, 1)));
    let weighted = |at: usize| {
        let sum: u32 = colours
            .iter()
            .map(|c| u32::from(c[at]) * u32::from(c[3]))
            .sum();
        sum / colours.iter().map(|c| u32::from(c[3])).sum::<u32>()
    };
    for (at, value) in first[0][..3].iter().enumerate() {
        assert!(weighted(at).abs_diff((*value).into()) <= 1, "{first:?}");
    }
    assert_eq!(pixels(doc.render(0, req(9, 9))).2, colours);

    // The same with 16 bits.
    sample.bits = 16;
    let wide = |channel: &Vec<u8>| channel.iter().flat_map(|v| [*v, *v]).collect();
    sample.channels = channels.iter().map(wide).collect();
    assert_eq!(shown(&sample), colours);

    // A grey in the Lab of the format, whose axes have their zero in the
    // middle.
    let lab = vec![vec![137], vec![128], vec![128], vec![64]];
    let mut lab = Sample::new(9, 8, (1, 1), lab).layers(&["one"]);
    let solid = shown(&lab)[0];
    lab.transparent = true;
    assert_eq!(shown(&lab), [[solid[0], solid[1], solid[2], 64]]);
}

#[test]
fn what_is_not_there_does_not_darken_what_is_beside_it() {
    // Red at a half, mixed with white, and nothing, stored as black.
    let channels = vec![vec![255, 0], vec![127, 0], vec![127, 0], vec![128, 0]];
    let mut sample = Sample::new(RGB, 8, (2, 1), channels).layers(&["one"]);
    sample.transparent = true;
    assert_eq!(shown(&sample), [[255, 0, 0, 128], [0; 4]]);
    let (_, _, one) = pixels(open(sample.bytes()).render(0, req(1, 1)));
    assert_eq!(one, [[255, 0, 0, 64]]);
}

#[test]
fn a_shrunk_picture_is_the_average_of_what_it_covers() {
    let channels = noise(97, 61, 3);
    let sample = Sample::new(RGB, 8, (97, 61), channels.clone());
    let (width, height, small) = pixels(open(sample.bytes()).render(0, req(10, 40)));
    assert_eq!((width, height), (10, 6));
    // Each pixel again, by counting on a grid that both sizes divide.
    for (at, pixel) in small.iter().enumerate() {
        let (left, top) = (at % 10 * 97, at / 10 * 61);
        for (channel, value) in channels.iter().zip(pixel) {
            let mut sum = 0_u64;
            for y in top..top + 61 {
                for x in left..left + 97 {
                    sum += u64::from(channel[y / 6 * 97 + x / 10]);
                }
            }
            let expected = (sum * 2 + 97 * 61) / (2 * 97 * 61);
            assert!(expected.abs_diff(u64::from(*value)) <= 1, "{at}");
        }
    }
    // Never enlarged, and never without a side.
    let (width, height, _) = pixels(open(two().bytes()).render(0, req(500, 500)));
    assert_eq!((width, height), (2, 1));
    let thin = Sample::new(1, 8, (4000, 1), vec![vec![9; 4000]]);
    let (width, height, thin) = pixels(open(thin.bytes()).render(0, req(20, 20)));
    assert_eq!((width, height), (20, 1));
    assert!(thin.iter().all(|pixel| *pixel == [9, 9, 9, 255]));
}

#[test]
fn a_file_without_a_merged_picture_says_so_and_shows_its_thumbnail() {
    let plain = two().layers(&["one"]).merged(false);
    assert_eq!(
        told(plain.bytes()),
        "This file has no merged picture: it was saved in Photoshop without Maximize Compatibility."
    );
    let mut doc = open(plain.bytes());
    assert!(matches!(doc.render(0, req(10, 10)), Ok(Frame::Text(_))));
    assert!(doc.thumbnail(req(10, 10)).is_err());

    let mut doc = open(plain.thumbnail(&jpeg(160, 80, [250, 0, 0])).bytes());
    let Some(Content::Document(document)) = doc.content() else {
        panic!("no document");
    };
    let picture = document.blocks.iter().find_map(|block| match block {
        Block::Image(image) => image.data.clone(),
        _ => None,
    });
    assert!(picture.is_some_and(|jpeg| jpeg.starts_with(&[0xff, 0xd8])));
    let (width, height, small) = pixels(doc.thumbnail(req(96, 96)));
    assert_eq!((width, height), (96, 48));
    assert!(small[0][0] > 240 && small[0][1] < 10);

    // A thumbnail that is none is left out.
    let broken = two()
        .layers(&["one"])
        .merged(false)
        .thumbnail(b"not a jpeg");
    assert!(!told(broken.bytes()).contains("thumbnail"));

    // A file that says it has the picture shows it, and so does one of
    // another program that only says it has not, with a word on it.
    assert_eq!(shown(&two().merged(true)).len(), 2);
    let mut other = two().layers(&["one"]).merged(false);
    for byte in &mut other.resources[0].1[9..40] {
        *byte = if *byte == 0 { 0 } else { b'x' };
    }
    assert_eq!(shown(&other).len(), 2);
    assert!(blank(&other));

    // Krita keeps the mark of a file it saves again and writes a picture.
    // Photoshop has no transparency in the place of the one it leaves out,
    // and leaves none out where there are no layers.
    let mut again = two().layers(&["one"]).merged(false);
    again.channels.push(vec![255; 2]);
    again.transparent = true;
    assert_eq!(shown(&again).len(), 2);
    assert!(blank(&again));
    let flat = two().merged(false);
    assert_eq!(shown(&flat).len(), 2);
    assert!(blank(&flat));
}

/// The footer warns that the picture may not be one.
fn blank(sample: &Sample) -> bool {
    let status = open(sample.bytes()).status();
    status.iter().any(|part| part.contains("may be blank"))
}

#[test]
fn the_thumbnail_of_the_file_is_used_where_it_is_large_enough() {
    let sample = Sample::new(RGB, 8, (400, 300), noise(400, 300, 3));
    let sample = sample.thumbnail(&jpeg(160, 120, [0, 0, 250]));
    let mut doc = open(sample.bytes());
    let blue = |pixel: [u8; 4]| pixel[2] > 240 && pixel[0] < 10;
    let (width, height, small) = pixels(doc.thumbnail(req(96, 96)));
    assert_eq!((width, height), (96, 72));
    assert!(blue(small[0]));
    let (width, height, large) = pixels(doc.thumbnail(req(256, 256)));
    assert_eq!((width, height), (256, 192));
    assert!(!blue(large[0]));
}

#[test]
fn what_cannot_be_shown_says_why() {
    let sample = Sample::new(7, 8, (1, 1), vec![vec![1], vec![2]]);
    assert_eq!(
        told(sample.bytes()),
        "Pictures of the colour mode Multichannel with 8 bits per channel cannot be shown."
    );
    // Packed with zip, which the format knows and nothing writes here.
    let sample = two();
    let mut bytes = sample.bytes();
    let at = bytes.len() - 6 - 1;
    bytes[at] = 2;
    assert!(told(bytes).contains("packed in a way"));
    // A side longer than any, and more pixels than are read.
    let mut bytes = sample.bytes();
    bytes[18..22].copy_from_slice(&300_001_u32.to_be_bytes());
    assert!(refused(bytes.clone()).contains("damaged"));
    bytes[14..18].copy_from_slice(&300_000_u32.to_be_bytes());
    bytes[18..22].copy_from_slice(&300_000_u32.to_be_bytes());
    assert!(told(bytes).contains("300000 × 300000 pixels"));
    // Other files.
    for bytes in [b"8BPS\0\x03".to_vec(), b"GIF89a".to_vec()] {
        assert!(refused(bytes).contains("not a Photoshop file"));
    }
}

#[test]
fn the_facts_and_the_names_of_the_layers_are_there() {
    let mut sample = two();
    let mut resolution = (300_u32 << 16).to_be_bytes().to_vec();
    resolution.extend([0, 1, 0, 1]);
    resolution.extend((300_u32 << 16).to_be_bytes());
    resolution.extend([0, 1, 0, 1]);
    sample.resources.push((1005, resolution));
    sample.layers = [
        ("ground", 0),
        ("end", 3),
        ("Überschrift 雪", 0),
        ("texts", 1),
    ]
    .map(|(name, kind)| (name.to_owned(), kind))
    .into();
    for (large, bits) in [(false, 8), (true, 8), (false, 16), (true, 16), (true, 32)] {
        let mut sample = sample.clone();
        sample.large = large;
        sample.bits = bits;
        sample.channels = vec![vec![0; usize::from(bits / 8) * 2]; 3];
        let bytes = sample.bytes();
        let size = format!("{} B", bytes.len());
        let doc = open(bytes);
        let format = if large { "PSB" } else { "PSD" };
        let mode = format!("RGB {bits}-bit");
        assert_eq!(
            doc.status(),
            [format, "2 × 1", &mode, "2 layers", &size],
            "{large} {bits}"
        );
        assert_eq!(row(&doc, "preview-psd-colour-mode").as_deref(), Some("RGB"));
        assert_eq!(
            row(&doc, "preview-psd-resolution").as_deref(),
            Some("300 ppi")
        );
        assert_eq!(
            row(&doc, "preview-psd-depth"),
            Some(format!("{bits} bits per channel"))
        );
        // The topmost first, and no mark of a group's end.
        let expected = [
            ("Group", "texts"),
            ("Layer", "Überschrift 雪"),
            ("Layer", "ground"),
        ];
        let expected = expected.map(|(kind, name)| (kind.to_owned(), name.to_owned()));
        assert_eq!(listed(&doc), expected);
    }
    // A whole number where the point is in the middle says nothing.
    sample.resources = vec![(1005, [0, 0, 0, 72, 0, 1, 0, 1].repeat(2))];
    assert_eq!(row(&open(sample.bytes()), "preview-psd-resolution"), None);
    assert_eq!(format_resolution((72.0, 118.110_2)), "72 × 118.11 ppi");
    assert_eq!(format_size(96 << 20), "96.0 MiB");
}

#[test]
fn long_lists_and_names_are_cut() {
    let long = "n\n".repeat(400);
    let mut names = vec!["layer"; 599];
    names.push(&long);
    let doc = open(two().layers(&names).bytes());
    let rows = listed(&doc);
    assert_eq!(rows.len(), 501);
    assert_eq!(rows[0].1.chars().count(), 256);
    assert!(rows[0].1.ends_with('…') && !rows[0].1.contains('\n'));
    assert_eq!(rows[500].1, "100 not listed");
    assert_eq!(doc.status()[3], "600 layers");
}

#[test]
fn a_damaged_list_of_layers_does_not_hide_the_picture() {
    let sample = two().layers(&["lowest", "highest"]);
    let mut bytes = sample.bytes();
    let at = bytes
        .windows(8)
        .rposition(|w| w == b"8BIMnorm")
        .unwrap_or_else(|| panic!("no layer"));
    bytes[at] = b'x';
    let mut doc = open(bytes);
    assert_eq!(pixels(doc.render(0, req(9, 9))).2.len(), 2);
    let rows = listed(&doc);
    assert_eq!(rows[0].1, "lowest");
    assert_eq!(rows[1].1, "The rest of the list is damaged.");
    // How many there are is not known.
    assert!(!doc.status().iter().any(|part| part.contains("layer")));
}

#[test]
fn a_damaged_resource_does_not_hide_the_picture() {
    let sample = two().thumbnail(&jpeg(16, 8, [9, 90, 200]));
    let part = "partly damaged".to_owned();
    assert!(!open(sample.bytes()).status().contains(&part));
    // One that is too short is passed over, and what comes after it read.
    for data in [vec![], vec![0; 2]] {
        for number in [1007, 1077] {
            let mut sample = sample.clone();
            sample.resources.insert(0, (number, data.clone()));
            assert_eq!(shown(&sample).len(), 2, "{number} {data:?}");
            assert!(open(sample.bytes()).psd.resources.thumbnail.is_some());
        }
    }
    // One that goes on after the end of them all, and one that starts like
    // none: what else there was is not known, which is said.
    let mut sample = sample;
    sample.resources.push((4000, vec![1; 8]));
    let whole = sample.bytes();
    let at = whole
        .windows(6)
        .rposition(|w| w == b"8BIM\x0f\xa0")
        .unwrap_or_else(|| panic!("no resource"));
    for at in [at, at + 9] {
        let mut bytes = whole.clone();
        bytes[at] = 0xff;
        let mut doc = open(bytes);
        assert_eq!(pixels(doc.render(0, req(9, 9))).2.len(), 2);
        assert!(doc.psd.resources.thumbnail.is_some());
        assert!(doc.status().contains(&part));
    }
}

/// The curve of a colour profile that is a power, times 256.
fn power(gamma: u16) -> Vec<u8> {
    let mut curve = b"curv\0\0\0\0\0\0\0\x01".to_vec();
    curve.extend(gamma.to_be_bytes());
    curve
}

/// A colour profile with these primaries, each times 10,000, and the curve
/// for every colour and for grey.
fn profile(primaries: [[i32; 3]; 3], curve: &[u8]) -> Vec<u8> {
    let xyz = primaries.map(|colour| {
        let mut data = b"XYZ \0\0\0\0".to_vec();
        data.extend(colour.map(|v| (v * 65536 / 10_000).to_be_bytes()).concat());
        data
    });
    let names = [
        b"rXYZ", b"gXYZ", b"bXYZ", b"rTRC", b"gTRC", b"bTRC", b"kTRC",
    ];
    let data = xyz
        .into_iter()
        .chain(std::iter::repeat_n(curve.to_vec(), 4));
    let tags: Vec<_> = names.into_iter().zip(data).collect();
    let mut list = vec![0; 128];
    let mut all = Vec::new();
    let count = u32::try_from(tags.len()).unwrap_or(0);
    list.extend(count.to_be_bytes());
    for (name, data) in tags {
        list.extend(name);
        for number in [132 + 12 * count as usize + all.len(), data.len()] {
            list.extend(u32::try_from(number).unwrap_or(0).to_be_bytes());
        }
        all.extend(data);
    }
    list.extend(all);
    list
}

#[test]
fn a_colour_profile_that_would_change_the_picture_is_named() {
    let srgb = [[4361, 2225, 139], [3851, 7169, 971], [1431, 606, 7141]];
    let wide = [[5151, 2412, -11], [2920, 6922, 419], [1571, 666, 7841]];
    let mut formula = b"para\0\0\0\0\0\x03\0\0".to_vec();
    for number in [2.4, 1.0 / 1.055, 0.055 / 1.055, 1.0 / 12.92, 0.04045] {
        #[allow(clippy::cast_possible_truncation)]
        let number = (number * 65536.0_f64).round() as i32;
        formula.extend(number.to_be_bytes());
    }
    let mut table = b"curv\0\0\0\0\0\0\0\x05".to_vec();
    table.extend(
        [0, 3341, 14027, 34308, 65535_u16]
            .map(u16::to_be_bytes)
            .concat(),
    );
    let gamma = power(563);
    let noted = |mode: u16, bits: u16, profile: &[u8]| {
        let channels = [1, 0, 1, 3, 4, 0, 0, 0, 0, 3][usize::from(mode)];
        let channels = vec![vec![0; usize::from(bits / 8)]; channels];
        let mut sample = Sample::new(mode, bits, (1, 1), channels);
        if mode == 1 {
            sample.channels = vec![vec![0; usize::from(bits / 8)]];
        }
        if mode == 2 {
            sample.table = vec![0; 768];
        }
        sample.resources.push((1039, profile.to_vec()));
        let note = "colour profile not applied".to_owned();
        open(sample.bytes()).status().contains(&note)
    };
    for bits in [8, 16] {
        for curve in [&formula, &table, &gamma] {
            assert!(!noted(RGB, bits, &profile(srgb, curve)));
            assert!(noted(RGB, bits, &profile(wide, curve)));
            assert!(!noted(1, bits, &profile(wide, curve)));
        }
        // Darker steps, as of dots that spread in print, and none.
        for curve in [power(1 << 8), power(460), b"curv\0\0\0\0\0\0\0\0".to_vec()] {
            assert!(noted(RGB, bits, &profile(srgb, &curve)));
            assert!(noted(1, bits, &profile(srgb, &curve)));
        }
    }
    assert!(noted(2, 8, &profile(wide, &gamma)));
    // 32 bits are amounts of light.
    assert!(!noted(RGB, 32, &profile(srgb, &power(1 << 8))));
    assert!(noted(RGB, 32, &profile(srgb, &gamma)));
    // The colours of these are converted simply in any case, or their own.
    assert!(!noted(4, 8, &profile(wide, &gamma)));
    assert!(!noted(9, 8, &profile(wide, &gamma)));
    // One that is cut off anywhere is not known to change nothing.
    let whole = profile(srgb, &formula);
    for len in 0..whole.len() - formula.len() {
        assert!(noted(RGB, 8, &whole[..len]), "{len}");
    }
}

/// Opens and draws a file that may be anything. It gives a picture of the
/// size it says or an error, and does not panic: `guarded` would hide that
/// behind the message for a damaged file, so the parts are called without
/// it.
fn survives(bytes: Vec<u8>) -> bool {
    texts();
    let source = Source::Memory(bytes.into());
    let Ok(doc) = PsdDoc::read(source, CancelToken::new()) else {
        return false;
    };
    let _ = (doc.status(), doc.sections(), doc.content());
    let Ok(merged) = &doc.psd.picture else {
        return false;
    };
    let picture = doc
        .source
        .open(&doc.cancel)
        .and_then(|mut input| merged.render(&mut input, 30, 30));
    match picture {
        Ok(picture) => {
            let len = picture.width as usize * picture.height as usize * 4;
            assert_eq!(picture.rgba.len(), len);
            assert!(picture.width.max(picture.height) <= 30);
            true
        }
        Err(PsdError::Damaged) => false,
        Err(error) => panic!("{error}"),
    }
}

/// Files with a bit of everything.
fn rich() -> Vec<Vec<u8>> {
    let mut files = Vec::new();
    for (large, bits, packed) in [(false, 8, true), (true, 8, false), (true, 16, true)] {
        let wide = usize::from(bits / 8);
        let mut sample = Sample::new(RGB, bits, (40, 30), noise(40, 30 * u32::from(bits / 8), 4))
            .layers(&["one", "two ü"])
            .merged(true)
            .thumbnail(&jpeg(16, 12, [9, 90, 200]));
        assert_eq!(sample.channels[0].len(), 40 * 30 * wide);
        sample.resources.push((1005, vec![1; 16]));
        sample.resources.push((1077, vec![2; 30]));
        sample.large = large;
        sample.packed = packed;
        sample.transparent = true;
        files.push(sample.bytes());
    }
    let mut indexed = Sample::new(2, 8, (40, 30), noise(40, 30, 1));
    indexed.table = vec![7; 768];
    indexed.packed = true;
    indexed.resources.push((1047, vec![0, 200]));
    files.push(indexed.bytes());
    files
}

#[test]
fn a_file_cut_short_says_so() {
    for whole in rich() {
        assert!(survives(whole.clone()));
        // Every length up to the picture, and some in it.
        let step = |len: usize| if len < 2000 { 1 } else { 37 };
        let mut len = 0;
        while len < whole.len() {
            assert!(!survives(whole[..len].to_vec()), "{len}");
            len += step(len);
        }
        assert!(!survives(whole[..whole.len() - 1].to_vec()));
        assert!(told(whole[..whole.len() - 1].to_vec()).contains("damaged or incomplete"));
    }
}

#[test]
fn a_damaged_file_does_no_harm() {
    let mut random = Random(407);
    let started = std::time::Instant::now();
    for whole in rich() {
        for round in 0..400 {
            let mut bytes = whole.clone();
            // Half of the damage goes where the structure is.
            let end = if round % 2 == 0 { 700 } else { bytes.len() };
            for _ in 0..=random.below(6) {
                let at = random.below(end);
                match random.below(4) {
                    0 => bytes[at] = random.byte(),
                    1 => bytes[at] ^= 1 << random.below(8),
                    2 => {
                        let to = (at + 4).min(bytes.len());
                        bytes[at..to].fill(if random.below(2) == 0 { 0xff } else { 0 });
                    }
                    _ => {
                        let len = random.below(40).min(bytes.len() - at);
                        bytes.drain(at..at + len);
                    }
                }
                bytes.resize(bytes.len().max(end), 0);
            }
            survives(bytes);
        }
    }
    let took = started.elapsed();
    assert!(took < std::time::Duration::from_secs(60), "{took:?}");
}

#[test]
fn rows_that_do_not_fit_are_damage() {
    let mut row = [0; 6];
    // A head of 128 stands for nothing.
    assert!(unpacked(&[128, 1, 5, 6, 253, 9], &mut row));
    assert_eq!(row, [5, 6, 9, 9, 9, 9]);
    for packed in [
        &[5, 1, 2, 3][..],
        &[251],
        &[250, 1],
        &[252, 1],
        &[251, 1, 0, 1],
        &[],
    ] {
        assert!(!unpacked(packed, &mut row), "{packed:?}");
    }
    // A length no row can have is not even looked for.
    let sample = Sample {
        packed: true,
        ..two()
    };
    let mut bytes = sample.bytes();
    let table = sample.bytes().len() - 3 * 3 - 3 * 2;
    bytes[table] = 0xff;
    assert!(told(bytes).contains("damaged"));
}

fn unpacked(packed: &[u8], row: &mut [u8]) -> bool {
    picture::unpack(packed, row)
}

#[test]
fn a_cancelled_preview_stops() {
    texts();
    let cancel = CancelToken::new();
    let sample = Sample::new(RGB, 8, (300, 300), noise(300, 300, 3)).layers(&["one"]);
    let mut doc =
        PsdDoc::from_bytes(sample.bytes(), cancel.clone()).unwrap_or_else(|e| panic!("{e}"));
    cancel.cancel();
    assert!(matches!(doc.render(0, req(10, 10)), Err(Error::Cancelled)));
    assert!(matches!(
        PsdDoc::from_bytes(sample.bytes(), cancel),
        Err(Error::Cancelled)
    ));
}

#[test]
fn a_file_on_the_disk_opens_and_is_noticed_when_it_changes() {
    texts();
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let path = dir.path().join("two.psd");
    std::fs::write(&path, two().bytes()).unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(platform::Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let provider: Arc<dyn Provider> = Arc::new(vfs_local::LocalProvider::new(fake));
    let loc = Location::new(ProviderId::LOCAL, platform::paths::from_path(&path));
    assert!(provider.local_path(&loc).is_some());
    let open = || {
        runtime::block_on(PsdPreviewer.open(&loc, Arc::clone(&provider), CancelToken::new()))
            .unwrap_or_else(|e| panic!("{e}"))
    };
    let mut doc = open();
    assert_eq!(pixels(doc.render(0, req(9, 9))).2[0], [255, 0, 0, 255]);
    assert!(doc.content().is_none());
    assert!(doc.render(1, req(9, 9)).is_err());
    std::fs::write(&path, two().merged(true).bytes()).unwrap_or_else(|e| panic!("{e}"));
    match doc.render(0, req(9, 9)) {
        Err(error) => assert!(error.to_string().contains("changed"), "{error}"),
        Ok(_) => panic!("drawn from another file"),
    }
    assert!(open().render(0, req(9, 9)).is_ok());
}

/// A file that is not on this machine.
struct Remote {
    size: Option<u64>,
    bytes: Option<Vec<u8>>,
}

#[async_trait]
impl Provider for Remote {
    fn id(&self) -> ProviderId {
        ProviderId("remote")
    }

    fn capabilities(&self, _: &Location) -> Capabilities {
        Capabilities::empty()
    }

    fn list(&self, _: &Location, _: ext::ListOptions, _: CancelToken) -> ext::EntryStream {
        unreachable!("not a folder")
    }

    async fn stat(&self, _: &Location) -> Result<Entry, Error> {
        Ok(Entry {
            size: self.size,
            ..entry("two.psd", EntryKind::File)
        })
    }

    async fn open_read(&self, _: &Location) -> Result<ext::ReadHandle, Error> {
        let bytes = self.bytes.clone().unwrap_or_else(|| panic!("read"));
        Ok(Box::new(std::io::Cursor::new(bytes)))
    }

    async fn open_write(
        &self,
        _: &Location,
        _: ext::WriteOptions,
    ) -> Result<ext::WriteHandle, Error> {
        Err(Error::Unsupported("read only"))
    }

    async fn create_dir(&self, _: &Location) -> Result<Entry, Error> {
        Err(Error::Unsupported("read only"))
    }

    async fn rename(&self, _: &Location, _: &Location) -> Result<Entry, Error> {
        Err(Error::Unsupported("read only"))
    }

    async fn remove(&self, _: &Location, _: ext::RemoveMode) -> Result<(), Error> {
        Err(Error::Unsupported("read only"))
    }

    async fn link(&self, _: &Location, _: &Location, _: ext::LinkKind) -> Result<Entry, Error> {
        Err(Error::Unsupported("read only"))
    }

    async fn copy(
        &self,
        _: &Location,
        _: &Location,
        _: ext::CopyOptions,
        _: runtime::ProgressSink,
        _: CancelToken,
    ) -> Result<(), Error> {
        Err(Error::Unsupported("read only"))
    }

    fn watch(&self, _: &Location) -> Result<ext::ChangeStream, Error> {
        Err(Error::Unsupported("not watched"))
    }
}

#[test]
fn a_file_elsewhere_is_held_once_and_not_read_where_it_is_too_large() {
    texts();
    let bytes = two().bytes();
    let open = |size, bytes| {
        let loc = Location::new(ProviderId("remote"), "/two.psd");
        let provider = Arc::new(Remote { size, bytes });
        runtime::block_on(PsdPreviewer.open(&loc, provider, CancelToken::new()))
    };
    for size in [None, Some(bytes.len() as u64)] {
        let mut doc = open(size, Some(bytes.clone())).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(pixels(doc.render(0, req(9, 9))).2[0], [255, 0, 0, 255]);
    }
    match open(Some(MAX_BYTES as u64 + 1), None) {
        Err(error) => assert!(error.to_string().contains("512 MiB"), "{error}"),
        Ok(_) => panic!("opened"),
    }

    let place = bytes.as_ptr();
    let doc = PsdDoc::from_bytes(bytes, CancelToken::new()).unwrap_or_else(|e| panic!("{e}"));
    match &doc.source {
        Source::Memory(held) => assert_eq!(held.as_ref().as_ptr(), place),
        Source::Disk { .. } => panic!("not from the bytes"),
    }
}

fn entry(name: &str, kind: EntryKind) -> Entry {
    Entry {
        id: EntryId::new(ProviderId("t"), 1),
        name: name.to_owned(),
        path: format!("/{name}").into(),
        kind,
        size: Some(1),
        created: None,
        modified: None,
        accessed: None,
        attrs: Attrs::empty(),
        mime: None,
    }
}

#[test]
fn a_file_is_known_by_its_content() {
    let score = |name, sniff: &[u8]| PsdPreviewer.score(&entry(name, EntryKind::File), sniff);
    assert_eq!(score("a.psd", b"8BPS\0\x01"), 200);
    assert_eq!(score("a.bin", b"8BPS\0\x02"), 200);
    assert_eq!(score("a.PSB", b""), 200);
    assert_eq!(score("a.psd", b"GIF89a"), 0);
    assert_eq!(score("a.png", b""), 0);
    // A text on these files, and a format there is not yet.
    assert_eq!(
        score("notes.txt", b"8BPS is the signature of a PSD file."),
        0
    );
    assert_eq!(score("a.psd", b"8BPS\0\x03"), 0);
    assert_eq!(score("a.psd", b"8BPS"), 0);
    let folder = entry("a.psd", EntryKind::Dir);
    assert_eq!(PsdPreviewer.score(&folder, b""), 0);
}

#[test]
fn both_languages_have_every_text() {
    let keys = |text: &str| -> Vec<(String, Vec<String>)> {
        let mut keys: Vec<(String, Vec<String>)> = Vec::new();
        for line in text.lines().filter(|line| !line.starts_with('#')) {
            if let Some((key, _)) = line.split_once(" = ")
                && !line.starts_with(' ')
            {
                keys.push((key.to_owned(), Vec::new()));
            }
            let Some((_, args)) = keys.last_mut() else {
                continue;
            };
            let found = line.split('$').skip(1);
            args.extend(found.map(|rest| rest.split(' ').next().unwrap_or("").to_owned()));
            args.sort();
        }
        keys
    };
    let (en, de) = (
        include_str!("../locales/en.ftl"),
        include_str!("../locales/de.ftl"),
    );
    assert_eq!(keys(en), keys(de));
    let extension = PsdPreview::new();
    let manifest = extension.manifest();
    for (key, text) in [
        ("name", manifest.name),
        ("description", manifest.description),
    ] {
        assert!(en.contains(&format!("plugin-preview-psd-{key} = {text}\n")));
    }
}
