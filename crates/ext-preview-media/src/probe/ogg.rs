//! Ogg: the streams a file begins with, their comments, and the playing
//! time its last pages give.

use std::time::Duration;

use super::{Kind, Probe, be32, flac, le16, le32, seconds, vorbis};

/// The signature of every page.
pub const MAGIC: &[u8] = b"OggS";

/// How much of the end of a file [`duration`] needs: the longest page is
/// 65 307 bytes, and a video's last pages alternate with its sound's.
pub const TAIL_BYTES: usize = 256 * 1024;

/// The rate every Opus stream counts its position in.
const OPUS_RATE: u32 = 48_000;

/// One page, its body cut where the bytes end.
struct Page<'a> {
    first: bool,
    position: u64,
    serial: u32,
    /// The lengths of the pieces packets are laid in.
    lacing: &'a [u8],
    body: &'a [u8],
    end: usize,
}

/// Reads the page at `at`.
fn page(bytes: &[u8], at: usize) -> Option<Page<'_>> {
    let header = bytes.get(at..at.checked_add(27)?)?;
    if !header.starts_with(MAGIC) || header[4] != 0 {
        return None;
    }
    let start = at + 27 + usize::from(header[26]);
    let lacing = bytes.get(at + 27..start)?;
    let end = start + lacing.iter().map(|&n| usize::from(n)).sum::<usize>();
    Some(Page {
        first: header[5] & 0x02 != 0,
        position: (u64::from(le32(header, 10)?) << 32) | u64::from(le32(header, 6)?),
        serial: le32(header, 14)?,
        lacing,
        body: &bytes[start..end.min(bytes.len())],
        end,
    })
}

/// What a stream's first packet says it is, with what turns a page's
/// position into time.
enum Codec {
    Opus { skipped: u16 },
    Vorbis { rate: u32 },
    Flac { rate: u32 },
    Theora { rate: u32, scale: u32, shift: u32 },
    Other,
}

impl Codec {
    /// Reads a stream's first packet, adding what it says to `probe`.
    fn read(packet: &[u8], probe: &mut Probe) -> Self {
        Self::known(packet, probe).unwrap_or(Self::Other)
    }

    fn known(packet: &[u8], probe: &mut Probe) -> Option<Self> {
        if packet.starts_with(b"OpusHead") {
            let channels = u16::from(*packet.get(9)?);
            let skipped = le16(packet, 10)?;
            probe.audio_codec = Some("Opus".to_owned());
            probe.channels = Some(channels);
            probe.sample_rate = Some(OPUS_RATE);
            return Some(Self::Opus { skipped });
        }
        if packet.starts_with(b"\x01vorbis") {
            let channels = u16::from(*packet.get(11)?);
            let rate = le32(packet, 12)?;
            // Signed in the header, and zero or less when not given.
            let nominal = le32(packet, 20).filter(|&b| b > 0 && b <= i32::MAX.unsigned_abs());
            probe.audio_codec = Some("Vorbis".to_owned());
            probe.channels = Some(channels);
            probe.sample_rate = Some(rate);
            probe.bit_rate = nominal;
            return Some(Self::Vorbis { rate });
        }
        if packet.starts_with(b"\x7FFLAC") {
            // The mapping's version and count, the FLAC signature, then
            // the STREAMINFO block behind its own header.
            flac::stream_info(packet.get(17..)?, probe);
            let rate = probe.sample_rate?;
            return Some(Self::Flac { rate });
        }
        if packet.starts_with(b"\x80theora") {
            let size = |at: usize| be32(packet, at).map(|v| v >> 8);
            let (width, height) = (size(14)?, size(17)?);
            let (rate, scale) = (be32(packet, 22)?, be32(packet, 26)?);
            let shift = (u32::from(*packet.get(40)?) << 8 | u32::from(*packet.get(41)?)) >> 5;
            probe.video_codec = Some("Theora".to_owned());
            if width > 0 && height > 0 {
                probe.dimensions = Some((width, height));
            }
            if rate > 0 && scale > 0 {
                probe.frame_rate = Some(f64::from(rate) / f64::from(scale));
            }
            return Some(Self::Theora {
                rate,
                scale,
                shift: shift & 0x1F,
            });
        }
        None
    }

    /// The comments in the stream's second packet.
    fn comments<'a>(&self, packet: &'a [u8]) -> Option<&'a [u8]> {
        match self {
            Self::Opus { .. } => packet.strip_prefix(b"OpusTags"),
            Self::Vorbis { .. } => packet.strip_prefix(b"\x03vorbis"),
            Self::Theora { .. } => packet.strip_prefix(b"\x81theora"),
            // A metadata block behind its header; 4 is the comments.
            Self::Flac { .. } if packet.first()? & 0x7F == 4 => packet.get(4..),
            Self::Flac { .. } | Self::Other => None,
        }
    }

    /// The playing time up to a page's position.
    fn time(&self, position: u64) -> Option<Duration> {
        match *self {
            Self::Opus { skipped } => {
                seconds(position.saturating_sub(u64::from(skipped)), OPUS_RATE)
            }
            Self::Vorbis { rate } | Self::Flac { rate } => seconds(position, rate),
            Self::Theora { rate, scale, shift } => {
                // The number of the last key frame, then the frames since.
                let frames = (position >> shift) + (position & ((1 << shift) - 1));
                seconds(frames.checked_mul(u64::from(scale))?, rate)
            }
            Self::Other => None,
        }
    }
}

/// One stream while its headers are read.
struct Stream {
    serial: u32,
    codec: Codec,
    /// Packets that ended so far.
    packets: usize,
    /// The packet being put together.
    packet: Vec<u8>,
}

/// The first packet of a page that begins a stream.
fn first_packet<'a>(page: &Page<'a>) -> &'a [u8] {
    let mut length = 0;
    for &piece in page.lacing {
        length += usize::from(piece);
        if piece < 255 {
            break;
        }
    }
    &page.body[..length.min(page.body.len())]
}

/// The pages from the start, one after the other.
fn pages(bytes: &[u8]) -> impl Iterator<Item = Page<'_>> {
    let mut at = 0;
    std::iter::from_fn(move || {
        let page = page(bytes, at)?;
        at = page.end;
        Some(page)
    })
}

/// The streams the file begins with, what they say added to `probe`. All
/// of them begin before any goes on.
fn streams(bytes: &[u8], probe: &mut Probe) -> Vec<Stream> {
    pages(bytes)
        .take_while(|page| page.first)
        .map(|page| Stream {
            serial: page.serial,
            codec: Codec::read(first_packet(&page), probe),
            packets: 0,
            packet: Vec::new(),
        })
        .collect()
}

/// What the file is by its first pages: a video when one of its streams
/// is, Opus when that is its only sound, else Ogg audio.
#[must_use]
pub fn kind(sniff: &[u8]) -> Kind {
    let streams = streams(sniff, &mut Probe::default());
    let any = |is: fn(&Codec) -> bool| streams.iter().any(|s| is(&s.codec));
    if any(|c| matches!(c, Codec::Theora { .. })) {
        Kind::OggVideo
    } else if any(|c| matches!(c, Codec::Opus { .. })) {
        Kind::Opus
    } else {
        Kind::Ogg
    }
}

/// Reads the streams' headers and comments from the start of a file; the
/// playing time only where the bytes are the whole file.
#[must_use]
pub fn probe(bytes: &[u8], file_size: u64) -> Probe {
    let mut probe = Probe::default();
    let mut streams = streams(bytes, &mut probe);
    for page in pages(bytes) {
        if streams.iter().all(|s| s.packets >= 2) {
            break;
        }
        let Some(stream) = streams.iter_mut().find(|s| s.serial == page.serial) else {
            continue;
        };
        let mut at = 0;
        for &piece in page.lacing {
            if stream.packets >= 2 {
                break;
            }
            let end = at + usize::from(piece);
            let cut = page.body.len();
            stream
                .packet
                .extend_from_slice(&page.body[at.min(cut)..end.min(cut)]);
            at = end;
            if piece < 255 {
                stream.packets += 1;
                if stream.packets < 2 {
                    stream.packet.clear();
                }
            }
        }
    }
    for stream in &streams {
        if let Some(comments) = stream.codec.comments(&stream.packet) {
            vorbis::comments(comments, &mut probe.tags);
        }
    }
    if bytes.len() as u64 >= file_size {
        probe.duration = duration(bytes, bytes);
    }
    probe
}

/// The playing time: the last position in `tail`, the end of the file, of
/// the streams that begin in `head`, its start.
#[must_use]
pub fn duration(head: &[u8], tail: &[u8]) -> Option<Duration> {
    let streams = streams(head, &mut Probe::default());
    let mut last = None;
    let mut at = 0;
    while let Some(found) = tail
        .get(at..)
        .and_then(|rest| rest.windows(MAGIC.len()).position(|w| w == MAGIC))
    {
        at += found;
        if let Some(page) = page(tail, at)
            // All ones on a page no packet ends on.
            && page.position != u64::MAX
            && let Some(stream) = streams.iter().find(|s| s.serial == page.serial)
        {
            last = last.max(stream.codec.time(page.position));
        }
        at += MAGIC.len();
    }
    last.filter(|d| !d.is_zero())
}
