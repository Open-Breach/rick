//! Matroska and `WebM`: the EBML elements before the first cluster.

use std::time::Duration;

use ext::Text;

use super::{Kind, Probe};

/// The signature: the id of the EBML header.
pub const MAGIC: &[u8] = &[0x1A, 0x45, 0xDF, 0xA3];

const EBML: u32 = 0x1A45_DFA3;
const DOC_TYPE: u32 = 0x4282;
const SEGMENT: u32 = 0x1853_8067;
const INFO: u32 = 0x1549_A966;
const TIMESTAMP_SCALE: u32 = 0x002A_D7B1;
const DURATION: u32 = 0x4489;
const TITLE: u32 = 0x7BA9;
const TRACKS: u32 = 0x1654_AE6B;
const TRACK_ENTRY: u32 = 0xAE;
const TRACK_TYPE: u32 = 0x83;
const CODEC_ID: u32 = 0x86;
const DEFAULT_DURATION: u32 = 0x0023_E383;
const VIDEO: u32 = 0xE0;
const PIXEL_WIDTH: u32 = 0xB0;
const PIXEL_HEIGHT: u32 = 0xBA;
const AUDIO: u32 = 0xE1;
const SAMPLING_FREQUENCY: u32 = 0xB5;
const CHANNELS: u32 = 0x9F;

/// Walks the elements in `body`, calling `f` with each one's id and body.
/// One of unknown size, as a live recording has, reaches to the end.
fn elements<'a>(body: &'a [u8], mut f: impl FnMut(u32, &'a [u8])) {
    let mut at = 0;
    while let Some(&first) = body.get(at) {
        let id_length = first.leading_zeros() as usize + 1;
        let Some(id) = body.get(at..at + id_length).filter(|_| id_length <= 4) else {
            break;
        };
        at += id_length;
        let Some(&first) = body.get(at) else {
            break;
        };
        let size_length = first.leading_zeros() as usize + 1;
        let Some(size) = body.get(at..at + size_length).filter(|_| size_length <= 8) else {
            break;
        };
        at += size_length;
        // The marker bit is not part of the number.
        let bits = 7 * size_length;
        let size = unsigned(size) & ((1 << bits) - 1);
        let end = if size == (1 << bits) - 1 {
            body.len()
        } else {
            at.saturating_add(usize::try_from(size).unwrap_or(usize::MAX))
        };
        f(
            u32::try_from(unsigned(id)).unwrap_or(0),
            &body[at..end.min(body.len())],
        );
        at = end;
    }
}

/// A big-endian number of up to eight bytes.
fn unsigned(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0, |n, &b| (n << 8) | u64::from(b))
}

/// A float of four or eight bytes.
fn float(bytes: &[u8]) -> Option<f64> {
    if let Ok(bytes) = <[u8; 4]>::try_from(bytes) {
        return Some(f64::from(f32::from_be_bytes(bytes)));
    }
    Some(f64::from_be_bytes(bytes.try_into().ok()?))
}

/// Text, which may be padded with zero bytes.
fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .trim_end_matches('\0')
        .trim()
        .to_owned()
}

/// Which of the two the EBML header says the file is; `None` when it is
/// another kind of document. A header without a type is Matroska.
#[must_use]
pub fn kind(sniff: &[u8]) -> Option<Kind> {
    let mut kind = None;
    elements(sniff, |id, body| {
        if id == EBML && kind.is_none() {
            kind = Some(Kind::Mkv);
            elements(body, |id, body| {
                if id == DOC_TYPE {
                    kind = match text(body).as_str() {
                        "webm" => Some(Kind::WebM),
                        "matroska" => Some(Kind::Mkv),
                        _ => None,
                    };
                }
            });
        }
    });
    kind
}

/// A codec's name for its Matroska id.
fn codec_name(id: &str) -> String {
    match id {
        "V_VP8" => "VP8",
        "V_VP9" => "VP9",
        "V_AV1" => "AV1",
        "V_MPEG4/ISO/AVC" => "H.264",
        "V_MPEGH/ISO/HEVC" => "H.265",
        "V_MPEG4/ISO/SP" | "V_MPEG4/ISO/ASP" | "V_MPEG4/ISO/AP" => "MPEG-4 Part 2",
        "V_MPEG4/MS/V3" => "MPEG-4 v3",
        "V_MPEG1" => "MPEG-1",
        "V_MPEG2" => "MPEG-2",
        "V_THEORA" => "Theora",
        "V_MJPEG" => "Motion JPEG",
        "A_OPUS" => "Opus",
        "A_VORBIS" => "Vorbis",
        "A_FLAC" => "FLAC",
        "A_AC3" => "AC-3",
        "A_EAC3" => "E-AC-3",
        "A_TRUEHD" => "Dolby TrueHD",
        "A_MPEG/L3" => "MP3",
        "A_MPEG/L2" => "MP2",
        id if id.starts_with("A_AAC") => "AAC",
        id if id.starts_with("A_DTS") => "DTS",
        id if id.starts_with("A_PCM") => "PCM",
        // What is not in the list is shown by its id, without the letter
        // for its kind.
        id => id.get(2..).unwrap_or(id),
    }
    .to_owned()
}

/// Reads one track; the first video and the first audio track count.
fn track(body: &[u8], probe: &mut Probe) {
    let mut kind = 0;
    let mut codec = None;
    let mut frame_nanos = 0;
    let (mut width, mut height) = (0, 0);
    // The values an audio track has when it does not say.
    let (mut rate, mut channels) = (8000.0, 1);
    elements(body, |id, body| match id {
        TRACK_TYPE => kind = unsigned(body),
        CODEC_ID => codec = Some(codec_name(&text(body))),
        DEFAULT_DURATION => frame_nanos = unsigned(body),
        VIDEO => elements(body, |id, body| match id {
            PIXEL_WIDTH => width = u32::try_from(unsigned(body)).unwrap_or(0),
            PIXEL_HEIGHT => height = u32::try_from(unsigned(body)).unwrap_or(0),
            _ => {}
        }),
        AUDIO => elements(body, |id, body| match id {
            SAMPLING_FREQUENCY => rate = float(body).unwrap_or(rate),
            CHANNELS => channels = u16::try_from(unsigned(body)).unwrap_or(0),
            _ => {}
        }),
        _ => {}
    });
    if kind == 1 && probe.video_codec.is_none() {
        probe.video_codec = codec;
        if width > 0 && height > 0 {
            probe.dimensions = Some((width, height));
        }
        if frame_nanos > 0 {
            // Nanoseconds to a rate, to a thousandth: a frame's length is
            // rounded to whole ones, so 30 fps would not come out even.
            #[allow(clippy::cast_precision_loss)]
            let fps = 1e9 / frame_nanos as f64;
            probe.frame_rate = Some((fps * 1000.0).round() / 1000.0);
        }
    } else if kind == 2 && probe.audio_codec.is_none() {
        probe.audio_codec = codec;
        if (1.0..=f64::from(u32::MAX)).contains(&rate) {
            // In range as checked, and a whole number of Hz.
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let rate = rate.round() as u32;
            probe.sample_rate = Some(rate);
        }
        probe.channels = (channels > 0).then_some(channels);
    }
}

/// Reads the segment's title and duration and its tracks.
#[must_use]
pub fn probe(bytes: &[u8]) -> Probe {
    let mut probe = Probe::default();
    elements(bytes, |id, body| {
        if id != SEGMENT {
            return;
        }
        elements(body, |id, body| match id {
            INFO => {
                // Nanoseconds in a tick, unless the file says another.
                let mut scale = 1_000_000;
                let mut ticks = None;
                elements(body, |id, body| match id {
                    TIMESTAMP_SCALE => scale = unsigned(body),
                    DURATION => ticks = float(body),
                    TITLE => {
                        let title = text(body);
                        if !title.is_empty() {
                            probe.tags.push((Text("preview-media-tag-title"), title));
                        }
                    }
                    _ => {}
                });
                // Ticks to seconds; the loss is immaterial.
                #[allow(clippy::cast_precision_loss)]
                let playing = ticks.map(|t| t * scale as f64 / 1e9);
                probe.duration = playing
                    .and_then(|s| Duration::try_from_secs_f64(s).ok())
                    .filter(|d| !d.is_zero());
            }
            TRACKS => elements(body, |id, body| {
                if id == TRACK_ENTRY {
                    track(body, &mut probe);
                }
            }),
            _ => {}
        });
    });
    probe
}
