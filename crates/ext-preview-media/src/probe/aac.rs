//! AAC in ADTS frames, the form of an `.aac` file.

use std::time::Duration;

use super::{Probe, mp3};

const RATES: [u32; 13] = [
    96_000, 88_200, 64_000, 48_000, 44_100, 32_000, 24_000, 22_050, 16_000, 12_000, 11_025, 8_000,
    7_350,
];

/// One ADTS frame header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    /// Sample rate in Hz.
    pub sample_rate: u32,
    /// Channels; `None` when the stream itself says how many.
    pub channels: Option<u16>,
    /// Frame length in bytes, header included.
    pub length: usize,
    /// Samples per channel in the frame.
    pub samples: u32,
}

/// Parses the frame header at `at`.
#[must_use]
pub fn header(bytes: &[u8], at: usize) -> Option<Header> {
    let b = bytes.get(at..at.checked_add(7)?)?;
    // Twelve bits of sync, then a layer that is always zero: MPEG audio
    // layers I to III never have it.
    if b[0] != 0xFF || b[1] & 0xF6 != 0xF0 {
        return None;
    }
    let sample_rate = *RATES.get(usize::from((b[2] >> 2) & 0xF))?;
    let channels = match (u16::from(b[2] & 1) << 2) | u16::from(b[3] >> 6) {
        0 => None,
        7 => Some(8),
        n => Some(n),
    };
    let length =
        (usize::from(b[3] & 0x3) << 11) | (usize::from(b[4]) << 3) | usize::from(b[5] >> 5);
    (length > 7).then_some(Header {
        sample_rate,
        channels,
        length,
        samples: (u32::from(b[6] & 0x3) + 1) * 1024,
    })
}

/// Three frame headers in a row starting at `at`, as far as the bytes
/// reach, which is what tells AAC from noise.
#[must_use]
pub fn frames_at(bytes: &[u8], at: usize) -> Option<Header> {
    let first = header(bytes, at)?;
    let mut next = at + first.length;
    for _ in 0..2 {
        if next + 7 > bytes.len() {
            break;
        }
        let following = header(bytes, next)?;
        if following.sample_rate != first.sample_rate {
            return None;
        }
        next += following.length;
    }
    Some(first)
}

/// Reads the first frame and counts on from it: exact for a file read
/// whole, else the playing time is what the rate so far gives for the
/// file's size.
#[must_use]
pub fn probe(bytes: &[u8], file_size: u64) -> Probe {
    let mut probe = Probe::default();
    let tag = mp3::id3v2_size(bytes);
    let end = bytes.len().min(tag.saturating_add(64 * 1024));
    let Some((start, first)) = (tag..end).find_map(|at| frames_at(bytes, at).map(|h| (at, h)))
    else {
        return probe;
    };
    probe.audio_codec = Some("AAC".to_owned());
    probe.sample_rate = Some(first.sample_rate);
    probe.channels = first.channels;
    let mut at = start;
    let mut samples = 0u64;
    while let Some(frame) = header(bytes, at) {
        samples += u64::from(frame.samples);
        at += frame.length;
    }
    // Byte and sample counts to a duration; the loss is immaterial.
    #[allow(clippy::cast_precision_loss)]
    let (read, audio, played) = (
        (at - start) as f64,
        file_size.saturating_sub(start as u64) as f64,
        samples as f64 / f64::from(first.sample_rate),
    );
    let whole = bytes.len() as u64 >= file_size;
    let playing = if whole { played } else { played * audio / read };
    probe.duration = Duration::try_from_secs_f64(playing).ok();
    // A bit rate fits 32 bits; what does not is no bit rate.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let rate = (read * 8.0 / played) as u32;
    probe.bit_rate = Some(rate);
    probe
}
