//! FLAC, Ogg, AAC and Matroska files built byte by byte, so what the
//! headers give is tested without GStreamer on every platform.

use super::*;
use crate::probe::{ogg, read};

/// Vorbis comments as a header holds them.
fn comments(items: &[&str]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut text = |s: &str| {
        out.extend_from_slice(&u32::try_from(s.len()).unwrap_or(0).to_le_bytes());
        out.extend_from_slice(s.as_bytes());
    };
    text("a vendor");
    for item in items {
        text(item);
    }
    let count = u32::try_from(items.len()).unwrap_or(0).to_le_bytes();
    out.splice(12..12, count);
    out
}

/// A STREAMINFO body: 44.1 kHz, stereo, 16 bits, three seconds.
fn stream_info() -> Vec<u8> {
    let mut out = vec![0; 10];
    let packed: u64 = 44_100 << 44 | 1 << 41 | 15 << 36 | (3 * 44_100);
    out.extend_from_slice(&packed.to_be_bytes());
    out.extend_from_slice(&[0; 16]);
    out
}

/// A FLAC picture block's body.
fn picture(kind: u32, mime: &str, data: &[u8]) -> Vec<u8> {
    let mut out = kind.to_be_bytes().to_vec();
    out.extend_from_slice(&u32::try_from(mime.len()).unwrap_or(0).to_be_bytes());
    out.extend_from_slice(mime.as_bytes());
    out.extend_from_slice(&[0; 20]);
    out.extend_from_slice(&u32::try_from(data.len()).unwrap_or(0).to_be_bytes());
    out.extend_from_slice(data);
    out
}

fn flac(blocks: &[(u8, Vec<u8>)]) -> Vec<u8> {
    let mut out = b"fLaC".to_vec();
    for (i, (kind, body)) in blocks.iter().enumerate() {
        let last = if i + 1 == blocks.len() { 0x80 } else { 0 };
        out.push(kind | last);
        out.extend_from_slice(&u32::try_from(body.len()).unwrap_or(0).to_be_bytes()[1..]);
        out.extend_from_slice(body);
    }
    out
}

fn sample_flac() -> Vec<u8> {
    flac(&[
        (0, stream_info()),
        (
            4,
            comments(&[
                "title=Test tone",
                "ARTIST=One",
                "Artist=Two",
                "TRACKTOTAL=12",
                "TRACKNUMBER=3",
                "no separator",
                "REPLAYGAIN_TRACK_GAIN=-6 dB",
            ]),
        ),
        (6, picture(4, "image/png", b"the back")),
        (6, picture(3, "image/png", b"the front")),
        (6, picture(4, "image/png", b"the back again")),
    ])
}

/// An `ID3v2` tag of `length` bytes behind its header.
fn id3(length: usize) -> Vec<u8> {
    let mut out = b"ID3\x04\x00\x00".to_vec();
    for shift in [21, 14, 7, 0] {
        out.push(u8::try_from((length >> shift) & 0x7F).unwrap_or(0));
    }
    out.resize(10 + length, 0);
    out
}

/// One Ogg page; a packet that ends does so with a lacing value below 255.
fn page(flags: u8, position: u64, serial: u32, packets: &[&[u8]], open_end: bool) -> Vec<u8> {
    let mut lacing = Vec::new();
    let mut body = Vec::new();
    for (i, packet) in packets.iter().enumerate() {
        lacing.extend(std::iter::repeat_n(255u8, packet.len() / 255));
        if !(open_end && i + 1 == packets.len()) {
            lacing.push(u8::try_from(packet.len() % 255).unwrap_or(0));
        }
        body.extend_from_slice(packet);
    }
    let mut out = b"OggS\0".to_vec();
    out.push(flags);
    out.extend_from_slice(&position.to_le_bytes());
    out.extend_from_slice(&serial.to_le_bytes());
    out.extend_from_slice(&[0; 8]);
    out.push(u8::try_from(lacing.len()).unwrap_or(0));
    out.extend_from_slice(&lacing);
    out.extend_from_slice(&body);
    out
}

/// A stereo Opus file of five seconds whose comments go over two pages.
fn sample_opus() -> Vec<u8> {
    let mut head = b"OpusHead\x01\x02".to_vec();
    head.extend_from_slice(&312u16.to_le_bytes());
    head.extend_from_slice(&44_100u32.to_le_bytes());
    head.extend_from_slice(&[0; 3]);
    let long = format!("COMMENT={}", "x".repeat(600));
    let mut tags = b"OpusTags".to_vec();
    tags.extend_from_slice(&comments(&[&long, "TITLE=After the page break"]));
    let (first, second) = tags.split_at(510);
    let mut out = page(0x02, 0, 7, &[&head], false);
    out.extend(page(0, u64::MAX, 7, &[first], true));
    out.extend(page(0x01, 0, 7, &[second], false));
    out.extend(page(0, 48_000, 7, &[&[1; 40]], false));
    out.extend(page(0x04, 5 * 48_000 + 312, 7, &[&[2; 40]], false));
    out
}

fn vorbis_head() -> Vec<u8> {
    let mut out = b"\x01vorbis\0\0\0\0\x01".to_vec();
    out.extend_from_slice(&22_050u32.to_le_bytes());
    out.extend_from_slice(&(-1i32).to_le_bytes());
    out.extend_from_slice(&96_000u32.to_le_bytes());
    out.extend_from_slice(&[0; 6]);
    out
}

fn vorbis_tags(items: &[&str]) -> Vec<u8> {
    let mut out = b"\x03vorbis".to_vec();
    out.extend_from_slice(&comments(items));
    out
}

fn sample_vorbis() -> Vec<u8> {
    let mut out = page(0x02, 0, 1, &[&vorbis_head()], false);
    out.extend(page(
        0,
        0,
        1,
        &[&vorbis_tags(&["TITLE=Tone", "DATE=2024"]), b"\x05vorbis"],
        false,
    ));
    out.extend(page(0x04, 2 * 22_050, 1, &[&[0; 60]], false));
    out
}

/// Theora at 25 fps with Vorbis beside it, four seconds.
fn sample_ogg_video() -> Vec<u8> {
    let mut theora = b"\x80theora\x03\x02\x01\0\x14\0\x0F".to_vec();
    theora.extend_from_slice(&[0, 1, 0x3C]); // 316 wide
    theora.extend_from_slice(&[0, 0, 0xEC]); // 236 high
    theora.extend_from_slice(&[0, 0]);
    theora.extend_from_slice(&25u32.to_be_bytes());
    theora.extend_from_slice(&1u32.to_be_bytes());
    theora.extend_from_slice(&[0; 10]);
    theora.extend_from_slice(&(6u16 << 5).to_be_bytes());
    let mut out = page(0x02, 0, 1, &[&theora], false);
    out.extend(page(0x02, 0, 2, &[&vorbis_head()], false));
    out.extend(page(0, 0, 1, &[b"\x81theora"], false));
    out.extend(page(0, 0, 2, &[&vorbis_tags(&["TITLE=Clip"])], false));
    // Key frame 64, then 36 frames: frame 100.
    out.extend(page(0x04, (64 << 6) + 36, 1, &[&[0; 60]], false));
    out.extend(page(0x04, 3 * 22_050, 2, &[&[0; 60]], false));
    out
}

/// ADTS frames of `length` bytes: 44.1 kHz, stereo.
fn sample_aac(frames: usize, length: usize) -> Vec<u8> {
    let mut frame = vec![0xFF, 0xF1, 0x50, 0x80, 0, 0x1F, 0xFC];
    frame[3] |= u8::try_from(length >> 11).unwrap_or(0);
    frame[4] = u8::try_from((length >> 3) & 0xFF).unwrap_or(0);
    frame[5] |= u8::try_from((length & 7) << 5).unwrap_or(0);
    frame.resize(length, 0);
    frame.repeat(frames)
}

/// An EBML element with its size in four bytes.
fn element(id: u32, body: &[u8]) -> Vec<u8> {
    let mut out: Vec<u8> = id
        .to_be_bytes()
        .into_iter()
        .skip_while(|&b| b == 0)
        .collect();
    let size = u32::try_from(body.len()).unwrap_or(0) | 0x1000_0000;
    out.extend_from_slice(&size.to_be_bytes());
    out.extend_from_slice(body);
    out
}

/// A Matroska file of `doc_type`: 12.5 seconds of VP9 with Opus, a second
/// sound track, and a cluster.
fn sample_matroska(doc_type: &str) -> Vec<u8> {
    let info = [
        element(0x2A_D7B1, &[0x0F, 0x42, 0x40]),
        element(0x4489, &12_500f64.to_be_bytes()),
        element(0x7BA9, b"A title"),
    ]
    .concat();
    let video = [element(0xB0, &[0x07, 0x80]), element(0xBA, &[0x04, 0x38])].concat();
    let audio = [element(0xB5, &48_000f32.to_be_bytes()), element(0x9F, &[6])].concat();
    let tracks = [
        [
            element(0x83, &[1]),
            element(0x86, b"V_VP9"),
            element(0x23_E383, &41_708_333u32.to_be_bytes()),
            element(0xE0, &video),
        ]
        .concat(),
        [
            element(0x83, &[2]),
            element(0x86, b"A_OPUS\0"),
            element(0xE1, &audio),
        ]
        .concat(),
        [element(0x83, &[2]), element(0x86, b"A_AC3")].concat(),
    ]
    .map(|track| element(0xAE, &track))
    .concat();
    let mut out = element(0x1A45_DFA3, &element(0x4282, doc_type.as_bytes()));
    // A segment of unknown size, as a live recording has.
    out.extend_from_slice(&[0x18, 0x53, 0x80, 0x67, 0x01]);
    out.extend_from_slice(&[0xFF; 7]);
    out.extend(element(0x1549_A966, &info));
    out.extend(element(0x1654_AE6B, &tracks));
    out.extend(element(0x1F43_B675, &[0; 50]));
    out
}

fn samples() -> Vec<(Kind, Vec<u8>)> {
    vec![
        (Kind::Flac, sample_flac()),
        (Kind::Opus, sample_opus()),
        (Kind::Ogg, sample_vorbis()),
        (Kind::OggVideo, sample_ogg_video()),
        (Kind::Aac, sample_aac(50, 300)),
        (Kind::Mkv, sample_matroska("matroska")),
        (Kind::WebM, sample_matroska("webm")),
    ]
}

fn whole(kind: Kind, bytes: &[u8]) -> Probe {
    read(kind, bytes, bytes.len() as u64)
}

fn rows(probe: &Probe) -> Vec<(String, String)> {
    english();
    labelled(&probe.tags)
}

/// Rows as the tests write them.
fn expected(rows: &[(&str, &str)]) -> Vec<(String, String)> {
    rows.iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

#[test]
fn each_format_is_known_by_its_content_under_a_wrong_name() {
    for (kind, bytes) in samples() {
        let score = if kind == Kind::Aac { 150 } else { 200 };
        let sniff = &bytes[..bytes.len().min(4096)];
        for name in ["x.bin", "song.mp3", "none"] {
            assert_eq!(detect(name, sniff), Some((kind, score)), "{name}");
        }
    }
    let other = element(0x1A45_DFA3, &element(0x4282, b"something"));
    assert_eq!(detect("x.bin", &other), None, "another EBML document");
    assert_eq!(
        detect("x.txt", b"\xFF\xFEt\0e\0x\0t\0 \0"),
        None,
        "UTF-16 text"
    );
}

#[test]
fn a_name_alone_gives_the_format() {
    for (name, kind) in [
        ("a.mkv", Kind::Mkv),
        ("a.webm", Kind::WebM),
        ("a.FLAC", Kind::Flac),
        ("a.ogg", Kind::Ogg),
        ("a.oga", Kind::Ogg),
        ("a.opus", Kind::Opus),
        ("a.aac", Kind::Aac),
    ] {
        assert_eq!(detect(name, b""), Some((kind, 120)), "{name}");
    }
    let claimed: std::collections::BTreeSet<_> =
        Kind::ALL.iter().flat_map(|k| k.extensions()).collect();
    assert_eq!(claimed, PREVIEWS.iter().collect(), "the manifest's list");
}

#[test]
fn an_id3_tag_in_front_does_not_make_flac_or_aac_an_mp3() {
    let mut tagged = id3(100);
    tagged.extend(sample_flac());
    assert_eq!(detect("x.mp3", &tagged), Some((Kind::Flac, 200)));
    assert_eq!(
        whole(Kind::Flac, &tagged).duration,
        Some(Duration::from_secs(3))
    );
    let mut tagged = id3(100);
    tagged.extend(sample_aac(5, 300));
    assert_eq!(detect("x.mp3", &tagged), Some((Kind::Aac, 200)));
    let mut tagged = id3(100);
    tagged.extend(fake_mp3());
    assert_eq!(detect("x.flac", &tagged), Some((Kind::Mp3, 200)));
    // A cover makes the tag longer than the sniff: the name decides.
    let cut = &id3(100_000)[..4096];
    assert_eq!(detect("a.flac", cut), Some((Kind::Flac, 200)));
    assert_eq!(detect("a.aac", cut), Some((Kind::Aac, 200)));
    assert_eq!(detect("a.mp3", cut), Some((Kind::Mp3, 200)));
    assert_eq!(detect("a.bin", cut), Some((Kind::Mp3, 200)));
}

#[test]
fn flac_blocks_parse() {
    english();
    let probe = whole(Kind::Flac, &sample_flac());
    assert_eq!(probe.duration, Some(Duration::from_secs(3)));
    assert_eq!(probe.audio_codec.as_deref(), Some("FLAC 16-bit"));
    assert_eq!(probe.sample_rate, Some(44_100));
    assert_eq!(probe.channels, Some(2));
    assert_eq!(
        rows(&probe),
        expected(&[
            ("Title", "Test tone"),
            ("Artist", "One, Two"),
            ("Track", "3 of 12"),
        ])
    );
    assert_eq!(probe.cover.as_deref(), Some(&b"the front"[..]));
    let linked = flac(&[(0, stream_info()), (6, picture(3, "-->", b"http://x"))]);
    assert_eq!(whole(Kind::Flac, &linked).cover, None, "only a link");
}

#[test]
fn ogg_streams_parse() {
    let opus = whole(Kind::Opus, &sample_opus());
    assert_eq!(opus.duration, Some(Duration::from_secs(5)));
    assert_eq!(opus.audio_codec.as_deref(), Some("Opus"));
    assert_eq!((opus.sample_rate, opus.channels), (Some(48_000), Some(2)));
    assert_eq!(
        rows(&opus).last(),
        expected(&[("Title", "After the page break")]).last(),
        "a packet goes on over a page"
    );

    let vorbis = whole(Kind::Ogg, &sample_vorbis());
    assert_eq!(vorbis.duration, Some(Duration::from_secs(2)));
    assert_eq!(vorbis.audio_codec.as_deref(), Some("Vorbis"));
    assert_eq!(
        (vorbis.sample_rate, vorbis.channels, vorbis.bit_rate),
        (Some(22_050), Some(1), Some(96_000))
    );
    assert_eq!(
        rows(&vorbis),
        expected(&[("Title", "Tone"), ("Date", "2024")])
    );

    let video = whole(Kind::OggVideo, &sample_ogg_video());
    assert_eq!(video.duration, Some(Duration::from_secs(4)));
    assert_eq!(video.codec_line().as_deref(), Some("Theora + Vorbis"));
    assert_eq!(video.dimensions, Some((316, 236)));
    assert_eq!(video.frame_rate, Some(25.0));

    // FLAC inside Ogg.
    let mut head = b"\x7FFLAC\x01\0\0\x01fLaC\0\0\0\x22".to_vec();
    head.extend_from_slice(&stream_info());
    let mut tags = b"\x84\0\0\0".to_vec();
    tags.extend_from_slice(&comments(&["TITLE=Tone"]));
    let mut file = page(0x02, 0, 1, &[&head], false);
    file.extend(page(0, 0, 1, &[&tags], false));
    file.extend(page(0x04, 44_100, 1, &[&[0; 9]], false));
    assert_eq!(detect("x.bin", &file), Some((Kind::Ogg, 200)));
    let probe = whole(Kind::Ogg, &file);
    assert_eq!(probe.audio_codec.as_deref(), Some("FLAC 16-bit"));
    assert_eq!(probe.duration, Some(Duration::from_secs(1)));
    assert_eq!(rows(&probe), expected(&[("Title", "Tone")]));
}

#[test]
fn a_long_ogg_file_gets_its_time_from_its_end() {
    let file = sample_opus();
    // Only its start is at hand: no time rather than a wrong one.
    let head = &file[..file.len() - 80];
    assert_eq!(read(Kind::Opus, head, file.len() as u64).duration, None);
    // The end alone, from the middle of a page on.
    let tail = &file[file.len() - 90..];
    assert_eq!(ogg::duration(head, tail), Some(Duration::from_secs(5)));

    // The same through a file longer than what is read of its start.
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let path = dir.path().join("long.opus");
    let middle = page(0, 48_000, 7, &[&[1; 40]], false);
    let last = page(0x04, 90 * 48_000 + 312, 7, &[&[2; 40]], false);
    let mut long = file[..file.len() - last.len()].to_vec();
    long.extend(middle.repeat(PROBE_BYTES / middle.len() + 1));
    long.extend(last);
    std::fs::write(&path, &long).unwrap_or_else(|e| panic!("{e}"));
    let probe = probe_local(Kind::Opus, &path, &long[..PROBE_BYTES], long.len() as u64);
    assert_eq!(probe.duration, Some(Duration::from_secs(90)));
}

#[test]
fn aac_frames_parse_and_the_rest_is_estimated() {
    let file = sample_aac(50, 300);
    let probe = whole(Kind::Aac, &file);
    assert_eq!(probe.audio_codec.as_deref(), Some("AAC"));
    assert_eq!((probe.sample_rate, probe.channels), (Some(44_100), Some(2)));
    let exact = 50.0 * 1024.0 / 44_100.0;
    let seconds = |probe: &Probe| probe.duration.map_or(0.0, |d| d.as_secs_f64());
    assert!((seconds(&probe) - exact).abs() < 1e-6, "{probe:?}");
    // A tenth of the file at hand gives the time of all of it.
    let tenth = read(Kind::Aac, &file[..file.len() / 10], file.len() as u64);
    assert!((seconds(&tenth) - exact).abs() < 1e-6, "{tenth:?}");
}

#[test]
fn matroska_elements_parse() {
    for (kind, doc_type) in [(Kind::Mkv, "matroska"), (Kind::WebM, "webm")] {
        let probe = whole(kind, &sample_matroska(doc_type));
        assert_eq!(probe.duration, Some(Duration::from_millis(12_500)));
        assert_eq!(probe.codec_line().as_deref(), Some("VP9 + Opus"));
        assert_eq!(probe.dimensions, Some((1920, 1080)));
        assert_eq!(probe.frame_rate, Some(23.976));
        assert_eq!((probe.sample_rate, probe.channels), (Some(48_000), Some(6)));
        assert_eq!(rows(&probe), expected(&[("Title", "A title")]));
    }
}

#[test]
fn a_file_cut_or_damaged_anywhere_is_read_as_far_as_it_goes() {
    english();
    let mut noise = 0x9E37_79B9_7F4A_7C15u64;
    for (kind, bytes) in samples() {
        let size = bytes.len() as u64;
        let look = |bytes: &[u8]| {
            let _ = detect("x.bin", bytes);
            for size in [bytes.len() as u64, size, u64::MAX] {
                let probe = read(kind, bytes, size);
                let doc = MediaDoc::without_playback(kind, probe, Some(size), NOT_BUILT.get());
                assert!(doc.status().contains(&NOT_BUILT.get()));
            }
            let _ = ogg::duration(bytes, bytes);
        };
        for cut in 0..bytes.len().min(1500) {
            look(&bytes[..cut]);
        }
        for _ in 0..3000 {
            let mut damaged = bytes.clone();
            for _ in 0..3 {
                // xorshift: the same damage on every run.
                noise ^= noise << 13;
                noise ^= noise >> 7;
                noise ^= noise << 17;
                let at = usize::try_from(noise >> 16).unwrap_or(0) % damaged.len().min(1500);
                damaged[at] = if noise & 0x100 == 0 {
                    0xFF
                } else {
                    noise.to_le_bytes()[0]
                };
            }
            look(&damaged);
        }
    }
}
