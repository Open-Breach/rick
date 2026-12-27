//! FLAC: the metadata blocks before the audio.

use ext::t;

use super::{Probe, be32, mp3, seconds, vorbis};

/// The signature before the metadata blocks.
pub const MAGIC: &[u8] = b"fLaC";

/// Reads a STREAMINFO block: rate, channels, depth and length.
pub(super) fn stream_info(body: &[u8], probe: &mut Probe) {
    let (Some(high), Some(low)) = (be32(body, 10), be32(body, 14)) else {
        return;
    };
    // 20 bits of rate, 3 of channels, 5 of depth, 36 of sample count.
    let rate = high >> 12;
    if rate == 0 {
        return;
    }
    let depth = ((high >> 4) & 0x1F) + 1;
    let samples = (u64::from(high & 0xF) << 32) | u64::from(low);
    probe.sample_rate = Some(rate);
    probe.channels = u16::try_from(((high >> 9) & 0x7) + 1).ok();
    probe.audio_codec = Some(t!("preview-media-flac-depth", bits = depth));
    if samples > 0 {
        probe.duration = seconds(samples, rate);
    }
}

/// The type and the image of a PICTURE block; `None` when it is cut short
/// or only links to its image.
fn picture(body: &[u8]) -> Option<(u32, &[u8])> {
    let field = |at: usize| -> Option<(&[u8], usize)> {
        let start = at + 4;
        let end = start.checked_add(usize::try_from(be32(body, at)?).ok()?)?;
        Some((body.get(start..end)?, end))
    };
    let kind = be32(body, 0)?;
    let (mime, at) = field(4)?;
    let (_description, at) = field(at)?;
    // Width, height, depth and palette size stand before the data.
    let (data, _) = field(at + 16)?;
    (mime != b"-->").then_some((kind, data))
}

/// Reads the metadata blocks: STREAMINFO, the Vorbis comments and the
/// cover, the front one where there are several.
#[must_use]
pub fn probe(bytes: &[u8]) -> Probe {
    /// The picture type of a front cover.
    const FRONT: u32 = 3;

    let mut probe = Probe::default();
    let mut at = mp3::id3v2_size(bytes);
    if !bytes.get(at..).is_some_and(|b| b.starts_with(MAGIC)) {
        return probe;
    }
    at += MAGIC.len();
    let mut front = false;
    while let Some(header) = be32(bytes, at) {
        let start = at + 4;
        let length = usize::try_from(header & 0x00FF_FFFF).unwrap_or(usize::MAX);
        let end = start.saturating_add(length);
        let body = &bytes[start..end.min(bytes.len())];
        match (header >> 24) & 0x7F {
            0 => stream_info(body, &mut probe),
            4 => vorbis::comments(body, &mut probe.tags),
            6 if !front => {
                if let Some((kind, image)) = picture(body)
                    && (kind == FRONT || probe.cover.is_none())
                {
                    front = kind == FRONT;
                    probe.cover = Some(image.to_vec());
                }
            }
            _ => {}
        }
        if header >> 31 == 1 {
            break;
        }
        at = end;
    }
    probe
}
