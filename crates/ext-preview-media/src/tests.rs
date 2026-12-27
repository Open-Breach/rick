use super::*;
use crate::fixtures::sample_wav;
use types::{Attrs, EntryId, ProviderId};

mod containers;

/// The English messages, for the tests that read a text.
fn english() {
    ext::i18n::add_bundled("en", include_str!("../locales/en.ftl"));
}

fn entry(name: &str) -> Entry {
    Entry {
        id: EntryId::new(ProviderId("t"), 1),
        name: name.to_owned(),
        path: format!("/{name}").into(),
        kind: EntryKind::File,
        size: Some(1),
        created: None,
        modified: None,
        accessed: None,
        attrs: Attrs::empty(),
        mime: None,
    }
}

fn req(width: u32, height: u32) -> RenderRequest {
    RenderRequest {
        width,
        height,
        scale: 1.0,
        dark: false,
    }
}

/// One MPEG-1 layer III frame header: 128 kb/s, 44.1 kHz, joint stereo.
const MP3_FRAME: [u8; 4] = [0xFF, 0xFB, 0x90, 0x64];

fn fake_mp3() -> Vec<u8> {
    let header = probe::mp3::header(&MP3_FRAME, 0).unwrap_or_else(|| panic!("header"));
    let mut out = Vec::new();
    for _ in 0..3 {
        out.extend_from_slice(&MP3_FRAME);
        out.extend(std::iter::repeat_n(0u8, header.length - 4));
    }
    out
}

#[test]
fn detects_mp3_wav_mp4_and_avi_by_signature_then_by_name() {
    assert_eq!(
        detect("x.bin", b"ID3\x04\x00\x00\x00\x00\x00\x00"),
        Some((Kind::Mp3, 200))
    );
    assert_eq!(detect("x.bin", &fake_mp3()), Some((Kind::Mp3, 150)));
    let wav = sample_wav(0.1, 8000, 440.0);
    assert_eq!(detect("x.bin", &wav[..64]), Some((Kind::Wav, 200)));
    assert_eq!(
        detect("x.bin", b"RIFF\x00\x00\x00\x00AVI LIST"),
        Some((Kind::Avi, 200))
    );
    assert_eq!(
        detect("x.bin", b"\x00\x00\x00\x18ftypisom\x00\x00\x02\x00"),
        Some((Kind::Mp4, 200))
    );
    assert_eq!(detect("song.mp3", b""), Some((Kind::Mp3, 120)));
    assert_eq!(detect("song.mp3", b"plain text"), Some((Kind::Mp3, 60)));
    assert_eq!(detect("clip.MOV", b"garbage"), Some((Kind::Mp4, 60)));
    assert_eq!(detect("notes.txt", b"hello"), None);
    assert_eq!(
        detect("photo.jpg", b"\xFF\xD8\xFF\xE0"),
        None,
        "a JPEG is not MPEG audio"
    );
    let p = MediaPreviewer;
    assert_eq!(p.score(&entry("a.wav"), &wav[..64]), 200);
    let mut dir = entry("a.wav");
    dir.kind = EntryKind::Dir;
    assert_eq!(p.score(&dir, &wav[..64]), 0);
}

/// HEIC and AVIF photos and Canon's CR3 use the container of an MP4 and
/// begin with the same `ftyp` box; its brand tells them apart.
#[test]
fn a_still_picture_in_an_mp4_container_is_not_a_video() {
    let file = |brand: &[u8; 4]| {
        let mut bytes = b"\x00\x00\x00\x18ftyp".to_vec();
        bytes.extend_from_slice(brand);
        bytes.extend_from_slice(b"\x00\x00\x00\x00mif1miaf");
        bytes
    };
    for brand in [
        b"avif", b"avis", b"heic", b"heix", b"heim", b"heis", b"hevc", b"hevx", b"mif1", b"msf1",
        b"crx ",
    ] {
        for name in ["photo.heic", "photo.bin", "photo.mp4"] {
            assert_eq!(
                detect(name, &file(brand)),
                None,
                "{name}, {}",
                brand.escape_ascii()
            );
        }
        assert_eq!(MediaPreviewer.score(&entry("photo.heic"), &file(brand)), 0);
    }
    for brand in [b"isom", b"mp42", b"qt  ", b"M4A ", b"new!"] {
        assert_eq!(
            detect("clip.bin", &file(brand)),
            Some((Kind::Mp4, 200)),
            "{}",
            brand.escape_ascii()
        );
    }
}

#[test]
fn mp3_headers_parse() {
    let h = probe::mp3::header(&MP3_FRAME, 0).unwrap_or_else(|| panic!("header"));
    assert_eq!(h.version, 1);
    assert_eq!(h.bitrate, 128);
    assert_eq!(h.sample_rate, 44_100);
    assert_eq!(h.channels, 2);
    assert_eq!(h.length, 417);
    assert_eq!(h.samples, 1152);
    assert!(
        probe::mp3::header(b"\xFF\xFB\xF0\x00", 0).is_none(),
        "bad bitrate index"
    );
    assert!(probe::mp3::header(b"\x00\x00\x00\x00", 0).is_none());
    assert_eq!(
        probe::mp3::id3v2_size(b"ID3\x04\x00\x00\x00\x00\x02\x01rest"),
        10 + 257
    );
    assert_eq!(probe::mp3::id3v2_size(b"RIFF"), 0);
    // Three frames of a constant 128 kb/s: the duration comes from the size.
    let bytes = fake_mp3();
    let p = probe::read(Kind::Mp3, &bytes, bytes.len() as u64);
    assert_eq!(p.audio_codec.as_deref(), Some("MPEG-1 Layer III"));
    assert_eq!(p.bit_rate, Some(128_000));
    assert_eq!(p.channels, Some(2));
    let seconds = p.duration.unwrap_or_default().as_secs_f64();
    assert!(
        (seconds - 3.0 * 1152.0 / 44_100.0).abs() < 0.01,
        "{seconds}"
    );
}

#[test]
fn wav_headers_and_info_tags_parse() {
    english();
    let wav = sample_wav(2.0, 8000, 440.0);
    let p = probe::read(Kind::Wav, &wav[..1024], wav.len() as u64);
    assert_eq!(p.audio_codec.as_deref(), Some("PCM 16-bit"));
    assert_eq!(p.sample_rate, Some(8000));
    assert_eq!(p.channels, Some(1));
    assert_eq!(p.bit_rate, Some(128_000));
    assert_eq!(p.duration, Some(Duration::from_secs(2)));
    assert_eq!(
        labelled(&p.tags),
        vec![
            ("Title".to_owned(), "Test tone".to_owned()),
            ("Artist".to_owned(), "Rick fixtures".to_owned())
        ]
    );
    assert_eq!(p.codec_line().as_deref(), Some("PCM 16-bit"));
    assert_eq!(format_duration(Duration::from_secs(125)), "2:05");
    assert_eq!(format_duration(Duration::from_secs(3725)), "1:02:05");
}

/// A minimal `moov`: `mvhd` with a 10 s duration, a video track of
/// 320 × 240 with an `avc1` sample entry, an `ilst` title.
fn fake_mp4() -> Vec<u8> {
    fn atom(kind: [u8; 4], body: &[u8]) -> Vec<u8> {
        let mut out = u32::try_from(body.len() + 8)
            .unwrap_or(0)
            .to_be_bytes()
            .to_vec();
        out.extend_from_slice(&kind);
        out.extend_from_slice(body);
        out
    }
    let mut mvhd = vec![0u8; 100];
    mvhd[12..16].copy_from_slice(&1000u32.to_be_bytes());
    mvhd[16..20].copy_from_slice(&10_000u32.to_be_bytes());
    let mut tkhd = vec![0u8; 84];
    tkhd[76..80].copy_from_slice(&(320u32 << 16).to_be_bytes());
    tkhd[80..84].copy_from_slice(&(240u32 << 16).to_be_bytes());
    let mut hdlr = vec![0u8; 24];
    hdlr[8..12].copy_from_slice(b"vide");
    let mut stsd = vec![0u8; 8];
    stsd[4..8].copy_from_slice(&1u32.to_be_bytes());
    stsd.extend(atom(*b"avc1", &[0u8; 78]));
    let stbl = atom(*b"stbl", &atom(*b"stsd", &stsd));
    let minf = atom(*b"minf", &stbl);
    let mut mdia = atom(*b"hdlr", &hdlr);
    mdia.extend(minf);
    let mut trak = atom(*b"tkhd", &tkhd);
    trak.extend(atom(*b"mdia", &mdia));
    let mut data = vec![0u8; 8];
    data.extend_from_slice(b"A title");
    let ilst = atom(*b"\xA9nam", &atom(*b"data", &data));
    let mut meta = vec![0u8; 4];
    meta.extend(atom(*b"ilst", &ilst));
    let udta = atom(*b"udta", &atom(*b"meta", &meta));
    let mut moov = atom(*b"mvhd", &mvhd);
    moov.extend(atom(*b"trak", &trak));
    moov.extend(udta);
    let mut file = atom(*b"ftyp", b"isom\x00\x00\x02\x00isomiso2");
    file.extend(atom(*b"moov", &moov));
    file.extend(atom(*b"mdat", &[0u8; 16]));
    file
}

#[test]
fn mp4_boxes_parse() {
    english();
    let bytes = fake_mp4();
    assert_eq!(detect("x.bin", &bytes), Some((Kind::Mp4, 200)));
    let p = probe::read(Kind::Mp4, &bytes, bytes.len() as u64);
    assert_eq!(p.duration, Some(Duration::from_secs(10)));
    assert_eq!(p.dimensions, Some((320, 240)));
    assert_eq!(p.video_codec.as_deref(), Some("H.264"));
    assert_eq!(
        labelled(&p.tags),
        vec![("Title".to_owned(), "A title".to_owned())]
    );
}

/// Issue 220, the size named for a turned video: the dimensions the
/// headers give are the size the picture is shown in. A track whose
/// display matrix turns it by a quarter, either way, is as wide as it is
/// stored high; a half turn and no turn leave the size as stored.
#[test]
fn a_turned_track_gives_the_size_it_is_shown_in() {
    const ONE: i32 = 1 << 16;
    // The first five terms of the track header's matrix: a, b, u, c, d.
    let with = |terms: [i32; 5]| {
        let mut bytes = fake_mp4();
        let header = bytes
            .windows(4)
            .position(|w| w == b"tkhd")
            .unwrap_or_else(|| panic!("no track header"));
        // After the type: 40 bytes of the header's body, then the matrix.
        let at = header + 4 + 40;
        for (i, term) in terms.into_iter().enumerate() {
            bytes[at + 4 * i..at + 4 * i + 4].copy_from_slice(&term.to_be_bytes());
        }
        probe::read(Kind::Mp4, &bytes, bytes.len() as u64).dimensions
    };
    assert_eq!(with([ONE, 0, 0, 0, ONE]), Some((320, 240)), "no turn");
    assert_eq!(with([0, ONE, 0, -ONE, 0]), Some((240, 320)), "a quarter");
    assert_eq!(with([-ONE, 0, 0, 0, -ONE]), Some((320, 240)), "a half");
    assert_eq!(
        with([0, -ONE, 0, ONE, 0]),
        Some((240, 320)),
        "three quarters"
    );
}

#[test]
fn the_waveform_buckets_and_draws() {
    let samples: Vec<f32> = (0..10_000)
        .map(|i| if i < 5000 { 0.5 } else { -0.25 })
        .collect();
    let waveform = Waveform::from_samples_in(&samples, 10);
    assert_eq!(waveform.peaks.len(), 10);
    assert_eq!(waveform.peaks[0], (0.5, 0.5));
    assert_eq!(waveform.peaks[9], (-0.25, -0.25));
    let empty = Waveform::from_samples(&[]);
    assert_eq!(empty.peaks.len(), waveform::BUCKETS);
    let pixels = waveform.draw(100, 40, Some(0.5), false);
    assert_eq!(pixels.len(), 100 * 40 * 4);
    // The first half is drawn in the played colour, the marker at x = 50,
    // and the top-left corner stays transparent.
    assert_eq!(pixels[3], 0);
    let at = |x: usize, y: usize| &pixels[(y * 100 + x) * 4..(y * 100 + x) * 4 + 4];
    assert_eq!(at(10, 15), &[0x2F, 0x6F, 0xC9, 0xFF], "played bar");
    assert_eq!(at(50, 0), &[0xE0, 0x5A, 0x1C, 0xFF], "marker");
    assert_eq!(
        at(80, 20),
        &[0xB8, 0xBE, 0xC8, 0xFF],
        "axis in the quiet part"
    );
    let mut builder = Waveform::builder();
    builder.push(&[0.2, 0.4, -0.2, -0.4], 2);
    assert_eq!(builder.len(), 2);
    assert!(!builder.is_empty());
    let built = builder.finish();
    assert!((built.peaks[0].1 - 0.3).abs() < 1e-6);
    let Frame::Rgba {
        width,
        height,
        data,
    } = waveform::picture(
        Some(&waveform),
        None,
        64,
        32,
        Some((Duration::from_secs(1), Duration::from_secs(2))),
        true,
    )
    else {
        panic!("not pixels");
    };
    assert_eq!((width, height, data.len()), (64, 32, 64 * 32 * 4));
}

#[test]
fn cover_art_decodes_and_fits() {
    let image = image::RgbaImage::from_pixel(40, 20, image::Rgba([200, 10, 10, 255]));
    let mut png = std::io::Cursor::new(Vec::new());
    image
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap_or_else(|e| panic!("{e}"));
    let cover = Cover::decode(&png.into_inner()).unwrap_or_else(|| panic!("cover"));
    assert_eq!(cover.size(), (40, 20));
    let pixels = cover.draw(20, 20);
    assert_eq!(pixels.len(), 20 * 20 * 4);
    // Fitted to 20 × 10, centred: rows 0..5 transparent, row 10 red.
    assert_eq!(pixels[3], 0);
    assert_eq!(
        &pixels[(10 * 20 + 10) * 4..(10 * 20 + 10) * 4 + 3],
        &[200, 10, 10]
    );
    assert!(Cover::decode(b"not an image").is_none());
    let waveform = Waveform::from_samples(&[0.5, -0.5]);
    let Frame::Rgba { height, .. } =
        waveform::picture(Some(&waveform), Some(&cover), 100, 200, None, false)
    else {
        panic!("not pixels");
    };
    assert_eq!(height, 200);
}

#[test]
fn without_playback_the_document_shows_the_facts_and_the_reason() {
    english();
    let wav = sample_wav(1.5, 8000, 440.0);
    let probe = probe::read(Kind::Wav, &wav, wav.len() as u64);
    let mut doc =
        MediaDoc::without_playback(Kind::Wav, probe, Some(wav.len() as u64), NOT_BUILT.get());
    assert_eq!(doc.pages(), None);
    assert!(doc.transport().is_none());
    assert!(doc.text_layer().is_none());
    assert_eq!(doc.controls(), []);
    assert!(
        doc.set_control(ControlId("x"), ControlValue::Pressed)
            .is_err()
    );
    let Frame::Text(block) = doc
        .render(0, req(100, 100))
        .unwrap_or_else(|e| panic!("{e}"))
    else {
        panic!("not text");
    };
    assert!(
        block
            .text
            .starts_with("WAV audio\n\nPlayback is not available"),
        "{}",
        block.text
    );
    assert!(block.text.contains("Duration: 0:01"));
    assert!(block.text.contains("Title: Test tone"));
    assert!(doc.render(1, req(1, 1)).is_err());
    let status = doc.status();
    assert_eq!(status[0], "WAV audio");
    assert_eq!(status[1], "0:01");
    assert_eq!(status[2], "PCM 16-bit");
    assert!(
        status
            .last()
            .is_some_and(|s| s.starts_with("Playback is not available"))
    );
    let sections = doc.sections();
    assert_eq!(sections.len(), 2);
    assert_eq!(sections[0].title.key(), "preview-media-file-info");
    assert!(
        sections[0]
            .rows
            .iter()
            .any(|(k, v)| k == "Sample rate" && v == "8000 Hz")
    );
    assert!(
        sections[0]
            .rows
            .iter()
            .any(|(k, v)| k == "Channels" && v == "mono")
    );
    assert!(
        sections[0]
            .rows
            .iter()
            .any(|(k, v)| k == "Playback" && v.starts_with("Playback is not available"))
    );
    assert_eq!(sections[1].title.key(), "preview-media-tags");
    assert_eq!(sections[1].icon, Icon::Tag);
    assert_eq!(doc.kind(), Kind::Wav);
    assert_eq!(doc.probe().channels, Some(1));
    assert!(matches!(doc.playback(), Playback::Unavailable(_)));
    assert!(doc.waveform().is_none());
}

#[cfg(feature = "gstreamer")]
mod with_gstreamer {
    use std::path::Path;
    use std::time::Instant;

    use super::*;
    use crate::fixtures::encode;
    use crate::gst::{GstError, Player, Runtime};

    fn gstreamer_or_skip() -> bool {
        english();
        match Runtime::get() {
            Ok(runtime) => {
                eprintln!("GStreamer {}", runtime.version);
                true
            }
            Err(error) => {
                eprintln!("GStreamer not available ({error}); skipping");
                assert!(
                    std::env::var_os("RICK_REQUIRE_GSTREAMER").is_none(),
                    "GStreamer required but not initialised: {error}"
                );
                false
            }
        }
    }

    fn encoder_or_skip(outcome: Result<(), GstError>, what: &str) -> bool {
        match outcome {
            Ok(()) => true,
            Err(GstError::MissingPlugin(element)) => {
                eprintln!("{what}: no {element}; skipping");
                assert!(
                    std::env::var_os("RICK_REQUIRE_GSTREAMER").is_none(),
                    "{what}: GStreamer required but {element} is missing"
                );
                false
            }
            Err(error) => panic!("{what}: {error}"),
        }
    }

    fn open(path: &Path) -> Box<dyn PreviewDoc> {
        let fake = Arc::new(platform::Fake::new().unwrap_or_else(|e| panic!("{e}")));
        let provider: Arc<dyn Provider> = Arc::new(vfs_local::LocalProvider::new(fake));
        let loc = Location::new(vfs_local::PROVIDER_ID, sys::paths::from_path(path));
        runtime::block_on(MediaPreviewer.open(&loc, provider, CancelToken::new()))
            .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
    }

    fn wait_until(what: &str, mut check: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !check() {
            assert!(Instant::now() < deadline, "{what} did not happen in 10 s");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn a_wav_opens_with_a_waveform_and_a_transport() {
        if !gstreamer_or_skip() {
            return;
        }
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let path = dir.path().join("tone.wav");
        std::fs::write(&path, sample_wav(3.0, 22_050, 440.0)).unwrap_or_else(|e| panic!("{e}"));
        let mut doc = open(&path);
        let sections = doc.sections();
        assert!(
            sections[0]
                .rows
                .iter()
                .any(|(k, v)| k == "Playback" && v.starts_with("GStreamer")),
            "{sections:?}"
        );
        assert!(
            sections
                .iter()
                .any(|s| s.title.key() == "preview-media-stream-details"),
            "{sections:?}"
        );
        let Frame::Rgba {
            width,
            height,
            data,
        } = doc
            .render(0, req(300, 100))
            .unwrap_or_else(|e| panic!("{e}"))
        else {
            panic!("not the waveform");
        };
        assert_eq!((width, height, data.len()), (300, 100, 300 * 100 * 4));
        assert!(
            data.iter().skip(3).step_by(4).any(|&a| a > 0),
            "some bars drawn"
        );
        let transport = doc.transport().unwrap_or_else(|| panic!("transport"));
        assert!(!transport.playing());
        let duration = transport.duration().unwrap_or_else(|| panic!("duration"));
        assert!((duration.as_secs_f64() - 3.0).abs() < 0.1, "{duration:?}");
        transport.set_volume(0.5);
        assert!((transport.volume() - 0.5).abs() < 0.01);
        transport.set_looping(true);
        assert!(transport.looping());
        transport.seek(Duration::from_secs(1));
        transport.play();
        let started = Instant::now();
        wait_until("position past 1 s", || {
            doc.transport()
                .is_some_and(|t| t.position() > Duration::from_millis(1050))
        });
        let position = doc.transport().map_or_default(|t| t.position());
        assert!(
            position < Duration::from_secs(1) + started.elapsed() + Duration::from_millis(500),
            "{position:?}"
        );
        doc.transport()
            .unwrap_or_else(|| panic!("transport"))
            .pause();
        let paused_at = doc.transport().map_or_default(|t| t.position());
        std::thread::sleep(Duration::from_millis(200));
        let later = doc.transport().map_or_default(|t| t.position());
        assert!(
            later.abs_diff(paused_at) < Duration::from_millis(100),
            "paused: {paused_at:?} vs {later:?}"
        );
        assert_eq!(doc.status()[0], "WAV audio");
        assert_eq!(doc.status()[1], "0:03");
    }

    /// The pane draws a song over and over as long as it says that it plays.
    #[test]
    fn a_song_that_is_drawn_to_its_end_has_stopped() {
        if !gstreamer_or_skip() {
            return;
        }
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let path = dir.path().join("short.wav");
        std::fs::write(&path, sample_wav(0.4, 22_050, 440.0)).unwrap_or_else(|e| panic!("{e}"));
        let mut doc = open(&path);
        let transport = doc.transport().unwrap_or_else(|| panic!("transport"));
        for _ in 0..2 {
            transport.play();
            wait_until("playing", || transport.playing());
            wait_until("the end", || {
                doc.render(0, req(50, 50)).unwrap_or_else(|e| panic!("{e}"));
                !transport.playing()
            });
        }
    }

    #[test]
    fn an_mp4_plays_seeks_and_steps() {
        if !gstreamer_or_skip() {
            return;
        }
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let path = dir.path().join("clip.mp4");
        if !encoder_or_skip(encode::mp4(&path, 90, 320, 240), "mp4 fixture") {
            return;
        }
        let mut doc = open(&path);
        let status = doc.status();
        assert_eq!(status[0], "MP4 video", "{status:?}");
        assert_eq!(status[1], "0:03", "{status:?}");
        assert!(status.iter().any(|s| s == "320 × 240"), "{status:?}");
        let Frame::Rgba {
            width,
            height,
            data,
        } = doc
            .render(0, req(100, 100))
            .unwrap_or_else(|e| panic!("{e}"))
        else {
            panic!("not a frame");
        };
        assert_eq!(
            (width, height),
            (320, 240),
            "the first frame at native size"
        );
        assert_eq!(data.len(), 320 * 240 * 4);
        assert!(
            data.as_chunks::<4>()
                .0
                .iter()
                .any(|p| p[0] > 100 || p[1] > 100 || p[2] > 100),
            "a test pattern has colour"
        );
        let transport = doc.transport().unwrap_or_else(|| panic!("transport"));
        assert!(!transport.playing());
        transport.play();
        wait_until("playing", || doc.transport().is_some_and(|t| t.playing()));
        wait_until("position advances", || {
            doc.transport()
                .is_some_and(|t| t.position() > Duration::from_millis(300))
        });
        let transport = doc.transport().unwrap_or_else(|| panic!("transport"));
        transport.pause();
        transport.seek(Duration::from_secs(2));
        wait_until("seek lands", || {
            doc.transport().is_some_and(|t| {
                t.position().abs_diff(Duration::from_secs(2)) < Duration::from_millis(150)
            })
        });
        let before = doc.transport().map_or_default(|t| t.position());
        doc.transport()
            .unwrap_or_else(|| panic!("transport"))
            .step();
        wait_until("a frame step", || {
            doc.transport().is_some_and(|t| t.position() > before)
        });
        let after = doc.transport().map_or_default(|t| t.position());
        assert!(
            after.saturating_sub(before) < Duration::from_millis(100),
            "one frame: {before:?} -> {after:?}"
        );
        let transport = doc.transport().unwrap_or_else(|| panic!("transport"));
        transport.set_speed(2.0);
        assert!((transport.speed() - 2.0).abs() < 0.01);
        assert!(!transport.playing());
        let sections = doc.sections();
        let streams = sections
            .iter()
            .find(|s| s.title.key() == "preview-media-stream-details")
            .unwrap_or_else(|| panic!("{sections:?}"));
        assert!(
            streams
                .rows
                .iter()
                .any(|(k, v)| k == "Video" && v.contains("320×240")),
            "{streams:?}"
        );
    }

    /// The first frame of the clip at `path`, from the player.
    fn first_frame(path: &Path) -> crate::gst::VideoFrame {
        let player = Player::open(path, true, &CancelToken::new())
            .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        player
            .frame()
            .unwrap_or_else(|| panic!("{}: no first frame", path.display()))
    }

    /// The red, green and blue of the pixel at (`x`, `y`).
    fn pixel(frame: &crate::gst::VideoFrame, x: u32, y: u32) -> [i32; 3] {
        let at = (y as usize * frame.width as usize + x as usize) * 4;
        [
            i32::from(frame.data[at]),
            i32::from(frame.data[at + 1]),
            i32::from(frame.data[at + 2]),
        ]
    }

    /// Whether two pixels are the same colour, within what a lossy
    /// encoder moves a flat area.
    fn same(a: [i32; 3], b: [i32; 3]) -> bool {
        a.iter().zip(b).all(|(a, b)| (a - b).abs() < 24)
    }

    /// Issue 220 (SPEC.md *Audio and video*): a clip whose container says
    /// it was filmed upright — frames stored 320 × 240, to be turned by a
    /// quarter — gives frames taller than wide from the player, and its
    /// first frame in the pane is upright: the picture is turned, not
    /// only its size. A half turn is followed the same way, and a clip
    /// without an orientation gives the frames it always gave.
    #[test]
    fn a_video_plays_in_the_orientation_its_container_gives() {
        if !gstreamer_or_skip() {
            return;
        }
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let stored = dir.path().join("stored.mp4");
        let quarter = dir.path().join("quarter.mp4");
        let half = dir.path().join("half.mp4");
        if !encoder_or_skip(encode::mp4(&stored, 30, 320, 240), "mp4 fixture")
            || !encoder_or_skip(
                encode::mp4_turned(&quarter, 30, 320, 240, 90),
                "mp4 fixture with a quarter turn",
            )
            || !encoder_or_skip(
                encode::mp4_turned(&half, 30, 320, 240, 180),
                "mp4 fixture with a half turn",
            )
        {
            return;
        }

        // No orientation: as stored, the first colour bar at the left and
        // the last at the right.
        let plain = first_frame(&stored);
        assert_eq!((plain.width, plain.height), (320, 240));
        let (first_bar, last_bar) = (pixel(&plain, 10, 20), pixel(&plain, 309, 20));
        assert!(!same(first_bar, last_bar), "the test pattern has bars");

        // A quarter turn: taller than wide, and the bars run down the
        // frame — the stored left edge is the turned frame's top.
        let upright = first_frame(&quarter);
        assert_eq!(
            (upright.width, upright.height),
            (240, 320),
            "frames taller than wide"
        );
        assert!(
            same(pixel(&upright, 219, 10), first_bar),
            "the first bar is at the top: {:?} against {first_bar:?}",
            pixel(&upright, 219, 10)
        );
        assert!(
            same(pixel(&upright, 219, 309), last_bar),
            "the last bar is at the bottom: {:?} against {last_bar:?}",
            pixel(&upright, 219, 309)
        );

        // The pane's first frame, before anything plays, is that frame.
        let mut doc = open(&quarter);
        let Frame::Rgba { width, height, .. } = doc
            .render(0, req(100, 100))
            .unwrap_or_else(|e| panic!("{e}"))
        else {
            panic!("not a frame");
        };
        assert_eq!((width, height), (240, 320), "the first frame is upright");

        // A half turn: the same size, the picture upside down.
        let turned = first_frame(&half);
        assert_eq!((turned.width, turned.height), (320, 240));
        assert!(
            same(pixel(&turned, 309, 219), first_bar),
            "the first bar is at the right: {:?} against {first_bar:?}",
            pixel(&turned, 309, 219)
        );
        assert!(same(pixel(&turned, 10, 219), last_bar));
    }

    /// Players that open side by side all come to their first frame.
    /// On `playbin3` of GStreamer 1.24 about one in a hundred did not
    /// ([`crate::gst::PLAYER`]): its pipeline never prerolled, the open
    /// gave up after ten seconds and the pane showed the video without
    /// playback — on the arm64 runner in
    /// `preview_pane::an_upright_video_is_letterboxed_and_the_pane_and_its_transport_stay`.
    /// The first open that fails ends the test.
    #[test]
    fn players_opened_side_by_side_all_come_to_their_first_frame() {
        use std::sync::atomic::{AtomicBool, Ordering};

        const THREADS: usize = 8;
        const OPENS: usize = 40;
        if !gstreamer_or_skip() {
            return;
        }
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let clip = dir.path().join("clip.mp4");
        if !encoder_or_skip(encode::mp4(&clip, 15, 160, 120), "mp4 fixture") {
            return;
        }
        let failed = AtomicBool::new(false);
        let problems: Vec<String> = std::thread::scope(|scope| {
            let threads: Vec<_> = (0..THREADS)
                .map(|_| {
                    scope.spawn(|| {
                        for _ in 0..OPENS {
                            if failed.load(Ordering::Relaxed) {
                                break;
                            }
                            let at = Instant::now();
                            let frame = Player::open(&clip, true, &CancelToken::new())
                                .map(|player| player.frame().is_some());
                            let problem = match frame {
                                Ok(true) => continue,
                                Ok(false) => "no first frame".to_owned(),
                                Err(error) => error.to_string(),
                            };
                            failed.store(true, Ordering::Relaxed);
                            return Some(format!("{problem}, after {:?}", at.elapsed()));
                        }
                        None
                    })
                })
                .collect();
            threads
                .into_iter()
                .filter_map(|thread| {
                    thread
                        .join()
                        .unwrap_or_else(|_| Some("panicked".to_owned()))
                })
                .collect()
        });
        assert!(
            problems.is_empty(),
            "of {THREADS} threads with up to {OPENS} opens each: {problems:?}"
        );
    }

    /// Issue 220, the size named for a turned video: *Dimensions* in File
    /// info and the status bar give the size the video is shown in — the
    /// size of the frames — and so does the Discoverer, which stands in
    /// where the headers were not read.
    #[test]
    fn a_turned_video_names_the_size_it_is_shown_in() {
        if !gstreamer_or_skip() {
            return;
        }
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let stored = dir.path().join("stored.mp4");
        let quarter = dir.path().join("quarter.mp4");
        let half = dir.path().join("half.mp4");
        if !encoder_or_skip(encode::mp4(&stored, 30, 320, 240), "mp4 fixture")
            || !encoder_or_skip(
                encode::mp4_turned(&quarter, 30, 320, 240, 90),
                "mp4 fixture with a quarter turn",
            )
            || !encoder_or_skip(
                encode::mp4_turned(&half, 30, 320, 240, 180),
                "mp4 fixture with a half turn",
            )
        {
            return;
        }
        for (path, shown) in [
            (&stored, (320, 240)),
            (&quarter, (240, 320)),
            (&half, (320, 240)),
        ] {
            let name = path.display();
            let frame = first_frame(path);
            assert_eq!((frame.width, frame.height), shown, "{name}: the frames");
            let doc = open(path);
            assert_eq!(probe_dims(&*doc), Some(shown), "{name}: Dimensions");
            let text = format!("{} × {}", shown.0, shown.1);
            assert!(
                doc.status().contains(&text),
                "{name}: the status bar: {:?}",
                doc.status()
            );
            let found = crate::gst::discover(path).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(found.dimensions, Some(shown), "{name}: the Discoverer");
        }
    }

    /// Issue 220: without the element that turns the frames a video plays
    /// as it is stored, and plays; nothing fails for want of it.
    #[test]
    fn without_the_turning_element_there_is_no_filter() {
        if !gstreamer_or_skip() {
            return;
        }
        assert!(crate::gst::upright("rick-no-such-element").is_none());
        assert!(
            crate::gst::upright("videoflip").is_some() || !crate::gst::has_element("videoflip")
        );
    }

    #[test]
    fn an_avi_and_an_mp3_open_with_their_facts() {
        if !gstreamer_or_skip() {
            return;
        }
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let avi = dir.path().join("clip.avi");
        if encoder_or_skip(encode::avi(&avi, 30, 160, 120), "avi fixture") {
            let mut doc = open(&avi);
            assert_eq!(doc.status()[0], "AVI video");
            assert!(
                doc.status().iter().any(|s| s == "160 × 120"),
                "{:?}",
                doc.status()
            );
            assert_eq!(probe_dims(&*doc), Some((160, 120)));
            let Frame::Rgba { width, .. } =
                doc.render(0, req(50, 50)).unwrap_or_else(|e| panic!("{e}"))
            else {
                panic!("not a frame");
            };
            assert_eq!(width, 160);
        }
        let mp3 = dir.path().join("tone.mp3");
        if encoder_or_skip(encode::mp3(&mp3, 4), "mp3 fixture") {
            let started = Instant::now();
            let mut doc = open(&mp3);
            eprintln!(
                "4 s MP3 opened with its waveform in {:?}",
                started.elapsed()
            );
            assert_eq!(doc.status()[0], "MP3 audio");
            assert_eq!(doc.status()[1], "0:04", "{:?}", doc.status());
            let sections = doc.sections();
            let tags = sections
                .iter()
                .find(|s| s.title.key() == "preview-media-tags")
                .unwrap_or_else(|| panic!("{sections:?}"));
            assert!(
                tags.rows
                    .iter()
                    .any(|(k, v)| k == "Title" && v == "Test tone"),
                "{tags:?}"
            );
            assert!(
                tags.rows
                    .iter()
                    .any(|(k, v)| k == "Artist" && v == "Rick fixtures"),
                "{tags:?}"
            );
            let Frame::Rgba { .. } = doc
                .render(0, req(200, 60))
                .unwrap_or_else(|e| panic!("{e}"))
            else {
                panic!("not the waveform");
            };
            assert!(doc.transport().is_some());
        }
    }

    /// The row `key` of a document's File info.
    fn fact(doc: &dyn PreviewDoc, key: &str) -> Option<String> {
        let sections = doc.sections();
        let row = sections.first()?.rows.iter().find(|(k, _)| k == key)?;
        Some(row.1.clone())
    }

    /// A file as `probe` sees it when it is given all of it.
    fn probed(path: &Path) -> (Kind, Probe) {
        let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{e}"));
        let (kind, _) =
            detect("x.bin", &bytes).unwrap_or_else(|| panic!("{} unknown", path.display()));
        (kind, probe::read(kind, &bytes, bytes.len() as u64))
    }

    /// A document whose file was cut in half: it opened, and either plays
    /// what is there or says why not.
    fn assert_cut_is_told(kind: Kind, path: &Path) {
        let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{e}"));
        for keep in [bytes.len() / 2, 200] {
            std::fs::write(path, &bytes[..keep]).unwrap_or_else(|e| panic!("{e}"));
            let mut doc = open(path);
            doc.render(0, req(100, 60))
                .unwrap_or_else(|e| panic!("{kind:?} cut to {keep}: {e}"));
            let playback = fact(&*doc, "Playback").unwrap_or_default();
            eprintln!("{kind:?} cut to {keep}: {playback}");
            assert!(playback.contains("GStreamer"), "{kind:?}: {playback}");
            assert_eq!(
                doc.transport().is_some(),
                playback.starts_with("GStreamer 1"),
                "{kind:?} cut to {keep}: {playback}"
            );
        }
    }

    #[test]
    fn flac_ogg_opus_and_aac_open_with_their_facts_and_a_waveform() {
        if !gstreamer_or_skip() {
            return;
        }
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        for (kind, codec) in [
            (Kind::Flac, "FLAC 16-bit"),
            (Kind::Ogg, "Vorbis"),
            (Kind::Opus, "Opus"),
            (Kind::Aac, "AAC"),
        ] {
            // Under a wrong name: the content says what it is.
            let path = dir.path().join(format!("{kind:?}.bin"));
            if !encoder_or_skip(encode::tone(kind, &path, 2), kind.name()) {
                continue;
            }
            let (found, probe) = probed(&path);
            assert_eq!(found, kind);
            assert_eq!(probe.audio_codec.as_deref(), Some(codec));
            assert_eq!(probe.sample_rate, Some(48_000), "{kind:?}");
            assert_eq!(probe.channels, Some(2), "{kind:?}");
            let headers = probe.duration.map_or(0.0, |d| d.as_secs_f64());
            assert!((headers - 2.0).abs() < 0.1, "{kind:?}: {headers}");

            let mut doc = open(&path);
            assert_eq!(doc.status()[..2], [kind.name(), "0:02"], "{kind:?}");
            assert!(doc.transport().is_some(), "{kind:?}: {:?}", doc.status());
            assert!(
                matches!(doc.render(0, req(200, 60)), Ok(Frame::Rgba { .. })),
                "{kind:?}: no waveform"
            );
            if kind != Kind::Aac {
                for row in [("Title", "Test tone"), ("Artist", "Rick fixtures")] {
                    let row = (row.0.to_owned(), row.1.to_owned());
                    let tags = labelled(&probe.tags);
                    assert!(tags.contains(&row), "{kind:?}: {tags:?}");
                }
            }
            let (waveform, played) = crate::gst::waveform(&path, &CancelToken::new())
                .unwrap_or_else(|e| panic!("{kind:?}: {e}"));
            assert!(
                (played.as_secs_f64() - headers).abs() < 0.1,
                "{kind:?}: {headers} in the headers, {played:?} decoded"
            );
            assert!(waveform.peaks.iter().any(|&(lo, hi)| hi > 0.1 && lo < -0.1));
            drop(doc);
            assert_cut_is_told(kind, &path);
        }
    }

    #[test]
    fn mkv_webm_and_ogg_videos_show_a_frame_and_play() {
        if !gstreamer_or_skip() {
            return;
        }
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        for (kind, codecs) in [
            (Kind::Mkv, "VP8 + Opus"),
            (Kind::WebM, "VP8 + Opus"),
            (Kind::OggVideo, "Theora + Vorbis"),
        ] {
            let path = dir.path().join(format!("{kind:?}.bin"));
            if !encoder_or_skip(encode::clip(kind, &path, 60, 160, 120), kind.name()) {
                continue;
            }
            let (found, probe) = probed(&path);
            assert_eq!(found, kind);
            assert_eq!(probe.codec_line().as_deref(), Some(codecs));
            assert_eq!(probe.dimensions, Some((160, 120)), "{kind:?}");
            assert_eq!(probe.sample_rate, Some(48_000), "{kind:?}");
            assert_eq!(probe.channels, Some(2), "{kind:?}");
            let headers = probe.duration.map_or(0.0, |d| d.as_secs_f64());
            assert!((headers - 2.0).abs() < 0.1, "{kind:?}: {headers}");

            let mut doc = open(&path);
            assert_eq!(doc.status()[..2], [kind.name(), "0:02"], "{kind:?}");
            assert_eq!(fact(&*doc, "Frame rate").as_deref(), Some("30 fps"));
            let Ok(Frame::Rgba { width, height, .. }) = doc.render(0, req(50, 50)) else {
                panic!("{kind:?}: no frame");
            };
            assert_eq!((width, height), (160, 120), "{kind:?}");
            let transport = doc
                .transport()
                .unwrap_or_else(|| panic!("{kind:?}: no transport"));
            transport.play();
            wait_until("the clip to play", || {
                transport.position() > Duration::from_millis(200)
            });
            drop(doc);
            assert_cut_is_told(kind, &path);
        }
    }

    #[test]
    fn a_three_minute_mp3_gets_its_waveform_quickly() {
        if !gstreamer_or_skip() {
            return;
        }
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let mp3 = dir.path().join("long.mp3");
        if !encoder_or_skip(encode::mp3(&mp3, 180), "mp3 fixture") {
            return;
        }
        let started = Instant::now();
        let (waveform, duration) =
            crate::gst::waveform(&mp3, &CancelToken::new()).unwrap_or_else(|e| panic!("{e}"));
        let took = started.elapsed();
        eprintln!("3-minute MP3 waveform in {took:?}");
        assert!((duration.as_secs_f64() - 180.0).abs() < 1.0, "{duration:?}");
        assert_eq!(waveform.peaks.len(), waveform::BUCKETS);
        assert!(waveform.peaks.iter().any(|&(lo, hi)| hi > 0.1 && lo < -0.1));
        let cancelled = CancelToken::new();
        cancelled.cancel();
        assert!(matches!(
            crate::gst::waveform(&mp3, &cancelled),
            Err(GstError::Cancelled)
        ));
        assert!(matches!(
            Player::open(&mp3, false, &cancelled),
            Err(GstError::Cancelled)
        ));
    }

    #[test]
    fn a_file_that_is_no_media_reports_an_error() {
        if !gstreamer_or_skip() {
            return;
        }
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let path = dir.path().join("bogus.mp4");
        std::fs::write(
            &path,
            b"\x00\x00\x00\x18ftypisom and then nothing useful at all",
        )
        .unwrap_or_else(|e| panic!("{e}"));
        let mut doc = open(&path);
        let playback = doc.sections()[0]
            .rows
            .iter()
            .find(|(k, _)| k == "Playback")
            .map_or_default(|(_, v)| v.clone());
        assert!(playback.contains("GStreamer"), "{playback}");
        assert!(
            !playback.starts_with("GStreamer 1"),
            "not ready: {playback}"
        );
        assert!(doc.transport().is_none());
        let Frame::Text(block) = doc.render(0, req(10, 10)).unwrap_or_else(|e| panic!("{e}"))
        else {
            panic!("not text");
        };
        assert!(block.text.contains("GStreamer"), "{}", block.text);
    }

    /// The pipeline can have failed before its error is on the bus, which
    /// many at once bring about.
    #[test]
    fn a_file_that_cannot_be_played_always_says_why() {
        if !gstreamer_or_skip() {
            return;
        }
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let path = dir.path().join("noise.mp4");
        let noise: Vec<u8> = (0..=250).cycle().step_by(37).take(4000).collect();
        std::fs::write(&path, noise).unwrap_or_else(|e| panic!("{e}"));
        let reasons = || -> Vec<String> {
            (0..40)
                .map(|_| match Player::open(&path, true, &CancelToken::new()) {
                    Ok(_) => panic!("noise plays"),
                    Err(error) => error.to_string(),
                })
                .collect()
        };
        std::thread::scope(|scope| {
            let threads: Vec<_> = (0..24).map(|_| scope.spawn(reasons)).collect();
            for thread in threads {
                for reason in thread.join().unwrap_or_else(|_| panic!("a thread failed")) {
                    assert!(!reason.contains("failed to preroll"), "{reason}");
                }
            }
        });
    }
}

/// The probed dimensions of a document, from its File info rows.
#[cfg(feature = "gstreamer")]
fn probe_dims(doc: &dyn PreviewDoc) -> Option<(u32, u32)> {
    doc.sections()
        .first()?
        .rows
        .iter()
        .find(|(k, _)| k == "Dimensions")
        .and_then(|(_, v)| {
            let (w, h) = v.split_once(" × ")?;
            Some((w.parse().ok()?, h.parse().ok()?))
        })
}
