//! The merged picture: read row by row and shrunk on the way, so a picture
//! costs the memory of what is shown and not of what is stored.
//!
//! It is stored one channel after the other, each from the top, either as it
//! is or with every row packed on its own (`PackBits`) and the lengths of all
//! rows before them. Every channel is read through a window of its own, so
//! the colours of a row are there together.
//!
//! Where the picture is transparent its colours are mixed with white in the
//! file, as they would look on white paper. That mixture can be averaged as
//! it is; the white is taken out of the average again. Some writers, Krita
//! one of them, store the colours as they are: such a file is known by a
//! colour that is darker than any with that much white in it, and its colours
//! are mixed with white here.

use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::error::PsdError;
use crate::file::Header;
use crate::source::Input;

/// The longest side of a picture given; the largest one a pane asks for.
const MAX_SIDE: u32 = 8192;

/// How much of a channel is read at a time.
const WINDOW: usize = 256 * 1024;

/// How the channels make a colour.
#[derive(Debug)]
pub(crate) enum Colours {
    /// One channel from black to white.
    Grey,
    /// One channel with places in a table: 256 reds, greens and blues, and
    /// the place that is transparent.
    Indexed(Box<[u8; 768]>, Option<u8>),
    /// Red, green, blue.
    Rgb,
    /// Cyan, magenta, yellow and black, each full at zero.
    Cmyk,
    /// Lightness and the two colour axes, their zero in the middle.
    Lab,
}

impl Colours {
    /// How many channels are stored.
    fn channels(&self) -> usize {
        match self {
            Self::Grey | Self::Indexed(..) => 1,
            Self::Rgb | Self::Lab => 3,
            Self::Cmyk => 4,
        }
    }
}

/// Where the rows of a channel are.
#[derive(Debug)]
enum Rows {
    /// As they are, all of one length.
    Plain,
    /// Packed; the length of every row, one channel after the other.
    Packed(Vec<u32>),
}

/// The merged picture of a file, not read yet.
#[derive(Debug)]
pub(crate) struct Merged {
    width: usize,
    height: usize,
    bits: u16,
    colours: Colours,
    /// A channel of transparency follows the colours.
    transparent: bool,
    /// Its colours turned out not to be mixed with white.
    unmixed: AtomicBool,
    rows: Rows,
    /// Where each channel starts, and behind them where the last one ends.
    starts: Vec<u64>,
}

/// Pixels, tightly packed RGBA8.
#[derive(Debug)]
pub(crate) struct Picture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Merged {
    /// Reads how the picture is stored; `input` stands at its first byte.
    /// An error for one whose end is missing.
    pub fn read(
        input: &mut Input,
        header: &Header,
        colours: Colours,
        transparent: bool,
    ) -> Result<Self, PsdError> {
        let (width, height) = (header.width as usize, header.height as usize);
        let stored = usize::from(header.channels);
        if stored < colours.channels() {
            return Err(PsdError::Damaged);
        }
        // An indexed picture has its transparency in the table.
        let transparent =
            transparent && stored > colours.channels() && !matches!(colours, Colours::Indexed(..));
        let channels = colours.channels() + usize::from(transparent);
        let row = (width * usize::from(header.bits)).div_ceil(8);
        let (rows, lengths) = match input.u16()? {
            0 => (Rows::Plain, vec![(row * height) as u64; channels]),
            1 => {
                let size = if header.large { 4 } else { 2 };
                let table = input.bytes(channels * height * size)?;
                input.seek(
                    input.end_of(((stored - channels) * height * size) as u64, input.len())?,
                )?;
                let table: Vec<u32> = table
                    .chunks_exact(size)
                    .map(|entry| entry.iter().fold(0, |n, byte| n << 8 | u32::from(*byte)))
                    .collect();
                // At its worst every byte of a row takes two.
                if table.iter().any(|len| *len as usize > row * 2 + 128) {
                    return Err(PsdError::Damaged);
                }
                let lengths = table
                    .chunks_exact(height)
                    .map(|rows| rows.iter().map(|len| u64::from(*len)).sum())
                    .collect();
                (Rows::Packed(table), lengths)
            }
            _ => return Err(PsdError::Packed),
        };
        let mut starts = vec![input.at()];
        for len in lengths {
            input.seek(input.end_of(len, input.len())?)?;
            starts.push(input.at());
        }
        Ok(Self {
            width,
            height,
            bits: header.bits,
            colours,
            transparent,
            unmixed: AtomicBool::new(false),
            rows,
            starts,
        })
    }

    /// Whether some of it shows what is behind it.
    pub fn transparent(&self) -> bool {
        self.transparent || matches!(self.colours, Colours::Indexed(_, Some(_)))
    }

    /// The picture, shrunk to fit `width` by `height` and never enlarged.
    pub fn render(&self, input: &mut Input, width: u32, height: u32) -> Result<Picture, PsdError> {
        let size = fit(self.width, self.height, width, height);
        loop {
            let unmixed = self.unmixed.load(Ordering::Relaxed);
            if let Some(picture) = self.draw(input, size, unmixed)? {
                return Ok(picture);
            }
            self.unmixed.store(true, Ordering::Relaxed);
        }
    }

    /// Draws the picture at this size. `None` where the colours are not
    /// mixed with white and `unmixed` does not say so.
    fn draw(
        &self,
        input: &mut Input,
        (wide, high): (usize, usize),
        unmixed: bool,
    ) -> Result<Option<Picture>, PsdError> {
        let mut planes: Vec<Plane> = self.starts.windows(2).map(Plane::new).collect();
        let row_len = (self.width * usize::from(self.bits)).div_ceil(8);
        let mut row = vec![0; row_len];
        let mut samples = vec![vec![0; self.width]; planes.len()];
        // What the channels are once the table was looked up.
        let shown = match &self.colours {
            Colours::Indexed(..) => 4,
            _ => planes.len(),
        };
        let mut lines = vec![vec![0_u64; wide]; shown];
        let mut sums = lines.clone();
        let mut out = Vec::with_capacity(wide * high * 4);
        for y in 0..self.height {
            input.wanted()?;
            for (channel, plane) in planes.iter_mut().enumerate() {
                match &self.rows {
                    Rows::Plain => row.copy_from_slice(plane.take(input, row_len)?),
                    Rows::Packed(lengths) => {
                        let len = lengths[channel * self.height + y] as usize;
                        if !unpack(plane.take(input, len)?, &mut row) {
                            return Err(PsdError::Damaged);
                        }
                    }
                }
                if let Colours::Indexed(table, clear) = &self.colours {
                    for (channel, line) in lines.iter_mut().enumerate() {
                        look_up(&row, table, *clear, channel, &mut samples[0]);
                        across(&samples[0], line);
                    }
                } else {
                    sample(&row, self.bits, &mut samples[channel]);
                }
            }
            if !matches!(self.colours, Colours::Indexed(..)) {
                if self.transparent {
                    // An amount of light can be below zero, with white too.
                    if !unmixed && self.bits < 32 && without_white(&samples, self.white()) {
                        return Ok(None);
                    }
                    whiten(&mut samples, self.white(), unmixed);
                }
                for (samples, line) in samples.iter().zip(&mut lines) {
                    across(samples, line);
                }
            }
            // The row covers the part of one row of the result that ends at
            // `border`, and the rest of it a part of the next.
            let (from, to) = (y * high, (y + 1) * high);
            let border = (from / self.height + 1) * self.height;
            add(&mut sums, &lines, to.min(border) - from);
            if to >= border {
                self.emit(&sums, &mut out);
                for sum in &mut sums {
                    sum.fill(0);
                }
                add(&mut sums, &lines, to - border);
            }
        }
        #[allow(clippy::cast_possible_truncation)] // at most `MAX_SIDE`
        Ok(Some(Picture {
            width: wide as u32,
            height: high as u32,
            rgba: out,
        }))
    }

    /// The samples of white.
    fn white(&self) -> [u16; 4] {
        match self.colours {
            Colours::Lab => [u16::MAX, MIDDLE, MIDDLE, u16::MAX],
            _ => [u16::MAX; 4],
        }
    }

    /// Appends one row of the result, from the sums of its samples.
    fn emit(&self, sums: &[Vec<u64>], out: &mut Vec<u8>) {
        // The weights of a pixel's samples add up to the size of the
        // picture.
        #[allow(clippy::cast_precision_loss)]
        let share = 1.0 / (self.width as f64 * self.height as f64 * f64::from(u16::MAX));
        #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
        let value = |channel: usize, x: usize| (sums[channel][x] as f64 * share) as f32;
        let white = self.white().map(part);
        let alpha = self.transparent().then_some(sums.len() - 1);
        let colours = sums.len() - usize::from(alpha.is_some());
        for x in 0..sums[0].len() {
            let opacity = alpha.map_or(1.0, |channel| value(channel, x));
            if opacity <= 0.0 {
                out.extend_from_slice(&[0; 4]);
                continue;
            }
            let mut colour = [0.0; 4];
            for (channel, colour) in colour.iter_mut().enumerate().take(colours) {
                let mixed = value(channel, x);
                *colour = if opacity < 1.0 {
                    ((mixed - white[channel] * (1.0 - opacity)) / opacity).clamp(0.0, 1.0)
                } else {
                    mixed
                };
            }
            out.extend_from_slice(&self.rgb(colour));
            out.push(byte(opacity));
        }
    }

    /// The colour on the screen. A file's own colour profile is not looked
    /// at, as in the image previewer.
    fn rgb(&self, [a, b, c, d]: [f32; 4]) -> [u8; 3] {
        match self.colours {
            // 32 bits are amounts of light, not steps to the eye.
            Colours::Grey if self.bits == 32 => [encoded(a); 3],
            Colours::Grey => [byte(a); 3],
            Colours::Rgb if self.bits == 32 => [a, b, c].map(encoded),
            Colours::Rgb | Colours::Indexed(..) => [a, b, c].map(byte),
            Colours::Cmyk => [a, b, c].map(|ink| byte(ink * d)),
            Colours::Lab => lab(a, b, c).map(encoded),
        }
    }
}

/// The size of a picture that fits `width` by `height`.
fn fit(own_width: usize, own_height: usize, width: u32, height: u32) -> (usize, usize) {
    let width = width.clamp(1, MAX_SIDE) as usize;
    let height = height.clamp(1, MAX_SIDE) as usize;
    if own_width <= width && own_height <= height {
        return (own_width, own_height);
    }
    // The side that is too long by more takes all of its room, the other is
    // rounded.
    let part = |own: usize, room: usize, long: usize| ((own * room + long / 2) / long).max(1);
    if own_width * height >= own_height * width {
        (width, part(own_height, width, own_width))
    } else {
        (part(own_width, height, own_height), height)
    }
}

/// One channel, read a window at a time.
struct Plane {
    /// What of the file comes after the window.
    next: u64,
    end: u64,
    window: Vec<u8>,
    used: usize,
}

impl Plane {
    fn new(range: &[u64]) -> Self {
        Self {
            next: range[0],
            end: range[1],
            window: Vec::new(),
            used: 0,
        }
    }

    /// The next `len` bytes.
    fn take(&mut self, input: &mut Input, len: usize) -> Result<&[u8], PsdError> {
        if self.window.len() - self.used < len {
            self.window.drain(..self.used);
            self.used = 0;
            let had = self.window.len();
            let left = usize::try_from(self.end - self.next).unwrap_or(usize::MAX);
            self.window
                .resize(len.max(WINDOW).min(had.saturating_add(left)), 0);
            input.seek(self.next)?;
            input.read(&mut self.window[had..])?;
            self.next = input.at();
            if self.window.len() < len {
                return Err(PsdError::Damaged);
            }
        }
        let bytes = &self.window[self.used..self.used + len];
        self.used += len;
        Ok(bytes)
    }
}

/// Unpacks a row; `false` where it does not fill `row` exactly. A byte `n`
/// below 128 stands before `n + 1` bytes as they are, one above it before a
/// byte that is repeated `257 - n` times.
pub(crate) fn unpack(mut packed: &[u8], row: &mut [u8]) -> bool {
    let mut at = 0;
    while let [head, rest @ ..] = packed {
        let head = usize::from(*head);
        packed = rest;
        if head < 128 {
            let len = head + 1;
            let (Some(from), Some(to)) = (packed.get(..len), row.get_mut(at..at + len)) else {
                return false;
            };
            to.copy_from_slice(from);
            packed = &packed[len..];
            at += len;
        } else if head > 128 {
            let len = 257 - head;
            let ([byte, rest @ ..], Some(to)) = (packed, row.get_mut(at..at + len)) else {
                return false;
            };
            to.fill(*byte);
            packed = rest;
            at += len;
        }
    }
    at == row.len()
}

/// The samples of a row, each from 0 to 65,535.
fn sample(row: &[u8], bits: u16, samples: &mut [u16]) {
    match bits {
        1 => {
            // A bit that is set is black.
            for (x, sample) in samples.iter_mut().enumerate() {
                let black = row[x / 8] >> (7 - x % 8) & 1 == 1;
                *sample = if black { 0 } else { u16::MAX };
            }
        }
        8 => {
            for (sample, byte) in samples.iter_mut().zip(row) {
                *sample = u16::from(*byte) * 257;
            }
        }
        16 => {
            for (sample, bytes) in samples.iter_mut().zip(row.as_chunks::<2>().0) {
                *sample = u16::from_be_bytes(*bytes);
            }
        }
        _ => {
            for (sample, bytes) in samples.iter_mut().zip(row.as_chunks::<4>().0) {
                // What is brighter than white is white. No number is black.
                let value = f32::from_be_bytes(*bytes).clamp(0.0, 1.0);
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let value = (value * f32::from(u16::MAX) + 0.5) as u16;
                *sample = value;
            }
        }
    }
}

/// The samples of a row of places in a colour table: of one colour, or of
/// the opacity as the channel after them. What is transparent is white, as
/// where it is stored.
fn look_up(row: &[u8], table: &[u8; 768], clear: Option<u8>, channel: usize, samples: &mut [u16]) {
    for (sample, place) in samples.iter_mut().zip(row) {
        let transparent = clear == Some(*place);
        *sample = match table[..].get(channel * 256 + usize::from(*place)) {
            Some(value) if !transparent => u16::from(*value) * 257,
            None if transparent => 0,
            _ => u16::MAX,
        };
    }
}

/// Whether a colour of the row is darker than any with the white in it that
/// its opacity, the last channel, asks for. What is not there at all says
/// nothing: some writers have black in its place and mix the rest.
fn without_white(samples: &[Vec<u16>], white: [u16; 4]) -> bool {
    /// More than rounding does.
    const SLACK: u32 = 2 * 257;
    let Some((opacity, colours)) = samples.split_last() else {
        return false;
    };
    colours.iter().zip(white).any(|(colour, white)| {
        colour.iter().zip(opacity).any(|(value, opacity)| {
            *opacity > 0 && u32::from(*value) + SLACK < share(white, u16::MAX - opacity)
        })
    })
}

/// Mixes the colours of a row with white by their opacity, the last channel;
/// where that is done already, only what is not there at all is made white.
fn whiten(samples: &mut [Vec<u16>], white: [u16; 4], unmixed: bool) {
    let Some((opacity, colours)) = samples.split_last_mut() else {
        return;
    };
    for (colour, white) in colours.iter_mut().zip(white) {
        for (value, opacity) in colour.iter_mut().zip(&*opacity) {
            if *opacity == 0 {
                *value = white;
            } else if unmixed {
                let mixed = share(*value, *opacity) + share(white, u16::MAX - opacity);
                *value = u16::try_from(mixed).unwrap_or(u16::MAX);
            }
        }
    }
}

/// As much of `value` as `of` is of the whole.
fn share(value: u16, of: u16) -> u32 {
    (u32::from(value) * u32::from(of) + u32::from(u16::MAX) / 2) / u32::from(u16::MAX)
}

/// Adds up the samples of a row to `line`, which is as long or shorter. A
/// sample counts `line.len()` times in all and is split between two sums
/// where a border goes through it, so every sum has `samples.len()` shares.
fn across(samples: &[u16], line: &mut [u64]) {
    let (own, wide) = (samples.len(), line.len());
    for (x, sum) in line.iter_mut().enumerate() {
        let (from, to) = (x * own, (x + 1) * own);
        let (first, last) = (from / wide, (to - 1) / wide);
        let share = |at: usize, shares: usize| u64::from(samples[at]) * shares as u64;
        *sum = if first == last {
            share(first, own)
        } else {
            let whole: u64 = samples[first + 1..last].iter().map(|s| u64::from(*s)).sum();
            share(first, (first + 1) * wide - from)
                + whole * wide as u64
                + share(last, to - last * wide)
        };
    }
}

/// Adds `lines` to `sums`, each `shares` times.
fn add(sums: &mut [Vec<u64>], lines: &[Vec<u64>], shares: usize) {
    if shares == 0 {
        return;
    }
    for (sum, line) in sums.iter_mut().zip(lines) {
        for (sum, value) in sum.iter_mut().zip(line) {
            *sum += *value * shares as u64;
        }
    }
}

/// The middle of the colour axes of Lab.
const MIDDLE: u16 = 128 * 257;

/// A sample as a part of the whole, 0 to 1.
fn part(sample: u16) -> f32 {
    f32::from(sample) / f32::from(u16::MAX)
}

/// A share of the light, 0 to 1, as a byte.
fn byte(value: f32) -> u8 {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // 0 to 255
    let byte = (value.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    byte
}

/// An amount of light, 0 to 1, as the byte of sRGB that stands for it.
fn encoded(value: f32) -> u8 {
    static TABLE: LazyLock<Vec<u8>> = LazyLock::new(|| {
        (0..=u16::MAX)
            .map(|step| {
                let light = f32::from(step) / f32::from(u16::MAX);
                byte(if light <= 0.003_130_8 {
                    light * 12.92
                } else {
                    1.055 * light.powf(1.0 / 2.4) - 0.055
                })
            })
            .collect()
    });
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // 0 to 65,535
    let step = (value.clamp(0.0, 1.0) * f32::from(u16::MAX) + 0.5) as usize;
    TABLE[step]
}

/// The amounts of red, green and blue light of a Lab colour, which is
/// measured against the white D50; sRGB's own white is D65.
#[allow(clippy::many_single_char_names)] // the names the colours have
fn lab(lightness: f32, a: f32, b: f32) -> [f32; 3] {
    let y = (lightness * 100.0 + 16.0) / 116.0;
    let x = y + (a - part(MIDDLE)) * 255.0 / 500.0;
    let z = y - (b - part(MIDDLE)) * 255.0 / 200.0;
    let light = |t: f32| {
        if t > 6.0 / 29.0 {
            t * t * t
        } else {
            (t - 16.0 / 116.0) * 3.0 * (6.0 / 29.0) * (6.0 / 29.0)
        }
    };
    let (x, y, z) = (light(x) * 0.964_22, light(y), light(z) * 0.825_21);
    [
        3.133_856 * x - 1.616_866_7 * y - 0.490_614_6 * z,
        -0.978_768_4 * x + 1.916_141_5 * y + 0.033_454 * z,
        0.071_945_3 * x - 0.228_991_4 * y + 1.405_242_7 * z,
    ]
}
