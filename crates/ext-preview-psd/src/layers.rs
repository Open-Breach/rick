//! The names of the layers, and whether the merged picture is transparent.

use crate::error::PsdError;
use crate::source::Input;

/// The blocks looked at in one part of the file; Photoshop writes a few
/// dozen for a layer.
const MAX_BLOCKS: usize = 10_000;

/// A name longer than this is cut.
const MAX_NAME: usize = 255;

/// The blocks whose length takes 8 bytes in a PSB, whatever they start with.
const LONG: [&[u8; 4]; 13] = [
    b"LMsk", b"Lr16", b"Lr32", b"Layr", b"Mt16", b"Mt32", b"Mtrn", b"Alph", b"FMsk", b"lnk2",
    b"FEid", b"FXid", b"PxSD",
];

/// One line of the layers panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layer {
    /// The name.
    pub name: String,
    /// A group of layers.
    pub group: bool,
}

/// What the layer section says.
#[derive(Debug, Default)]
pub(crate) struct Layers {
    /// The layers and groups, the topmost first.
    pub list: Vec<Layer>,
    /// The list could not be read to its end.
    pub damaged: bool,
    /// The first channel after the colours is the transparency of the
    /// merged picture, not a selection that was saved.
    pub transparent: bool,
}

impl Layers {
    /// The layers without the groups.
    pub fn count(&self) -> usize {
        self.list.iter().filter(|layer| !layer.group).count()
    }
}

/// Reads the layer section up to `end`. A damage in it is noted and does no
/// harm to the picture after it.
pub(crate) fn read(
    input: &mut Input,
    end: u64,
    large: bool,
    into: &mut Layers,
) -> Result<(), PsdError> {
    match section(input, end, large, into) {
        Err(PsdError::Damaged) => {
            into.damaged = true;
            Ok(())
        }
        result => result,
    }
}

fn section(input: &mut Input, end: u64, large: bool, into: &mut Layers) -> Result<(), PsdError> {
    if input.at() == end {
        return Ok(());
    }
    let size = input.length(large)?;
    let info_end = input.end_of(size, end)?;
    if size >= 2 {
        // A count below zero: the merged picture is transparent.
        into.transparent = records(input, info_end, large, into)?;
    }
    input.seek(info_end)?;
    if input.at() + 4 > end {
        return Ok(());
    }
    // The mask over all layers.
    let mask = u64::from(input.u32()?);
    input.seek(input.end_of(mask, end)?)?;
    // A file with 16 or 32 bits has its layers in a block of its own, and a
    // block that is only there where the merged picture is transparent.
    blocks(input, end, large, 4, |input, key, block_end| {
        match key {
            b"Lr16" | b"Lr32" | b"Layr" if block_end - input.at() >= 2 => {
                into.transparent |= records(input, block_end, large, into)?;
            }
            b"Mt16" | b"Mt32" | b"Mtrn" => into.transparent = true,
            _ => {}
        }
        Ok(())
    })
}

/// Reads the count of the layers and what is said of each. Gives whether
/// the count is below zero.
fn records(input: &mut Input, end: u64, large: bool, into: &mut Layers) -> Result<bool, PsdError> {
    let count = i16::from_be_bytes(input.array()?);
    let mut list = Vec::new();
    let read = (0..count.unsigned_abs()).try_for_each(|_| {
        input.wanted()?;
        list.extend(record(input, end, large)?);
        Ok(())
    });
    // The file has the lowest one first.
    list.reverse();
    into.list = list;
    match read {
        // What the count says of the picture holds all the same.
        Err(PsdError::Damaged) => into.damaged = true,
        read => read?,
    }
    Ok(count < 0)
}

/// Reads one layer; `None` for the mark at the end of a group.
fn record(input: &mut Input, end: u64, large: bool) -> Result<Option<Layer>, PsdError> {
    input.array::<16>()?;
    let channels = u64::from(input.u16()?);
    let each = if large { 10 } else { 6 };
    input.seek(input.end_of(channels * each, end)?)?;
    if &input.array::<4>()? != b"8BIM" {
        return Err(PsdError::Damaged);
    }
    // The blend mode, the opacity and the flags.
    input.array::<8>()?;
    let size = u64::from(input.u32()?);
    let end = input.end_of(size, end)?;
    // The mask and the blending ranges.
    for _ in 0..2 {
        let size = u64::from(input.u32()?);
        input.seek(input.end_of(size, end)?)?;
    }
    // The name in the writer's own encoding, which the file does not say:
    // the one that counts comes later, and only files from before 1998 have
    // none.
    let len = input.u8()?;
    let name = input.bytes(len.into())?;
    let mut name = String::from_utf8_lossy(&name).into_owned();
    input.seek(input.end_of(3 - u64::from(len) % 4, end)?)?;

    let mut kind = 0;
    blocks(input, end, large, 1, |input, key, block_end| {
        match key {
            b"luni" => {
                let units = u64::from(input.u32()?);
                input.end_of(units * 2, block_end)?;
                let units: Vec<u16> = (0..units.min(MAX_NAME as u64 + 1))
                    .map(|_| input.u16())
                    .collect::<Result<_, _>>()?;
                name = String::from_utf16_lossy(&units);
            }
            b"lsct" | b"lsdk" => kind = input.u32()?,
            _ => {}
        }
        Ok(())
    })?;
    input.seek(end)?;
    // 1 and 2 are an open and a closed group, 3 the mark at its end.
    Ok((kind != 3).then(|| Layer {
        name: shown(&name),
        group: matches!(kind, 1 | 2),
    }))
}

/// The name on one line, without the zero at its end that some writers
/// leave.
fn shown(name: &str) -> String {
    let name = name.trim_end_matches('\0');
    let mut shown: String = name
        .chars()
        .take(MAX_NAME)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    if name.chars().nth(MAX_NAME).is_some() {
        shown.push('…');
    }
    shown
}

/// Calls `each` with the key and the end of every block up to `end`: a
/// signature, a key, a length and the data, padded to a multiple of `pad`.
fn blocks(
    input: &mut Input,
    end: u64,
    large: bool,
    pad: u64,
    mut each: impl FnMut(&mut Input, &[u8; 4], u64) -> Result<(), PsdError>,
) -> Result<(), PsdError> {
    for _ in 0..MAX_BLOCKS {
        if input.at() + 12 > end {
            break;
        }
        input.wanted()?;
        let signature = input.array::<4>()?;
        let key = input.array::<4>()?;
        let long = match &signature {
            b"8BIM" => large && LONG.contains(&&key),
            b"8B64" => large,
            // Something no writer known to us leaves; the end is known.
            _ => break,
        };
        let size = input.length(long)?;
        let block_end = input.end_of(size, end)?;
        each(input, &key, block_end)?;
        input.seek((block_end + size.next_multiple_of(pad) - size).min(end))?;
    }
    Ok(())
}
