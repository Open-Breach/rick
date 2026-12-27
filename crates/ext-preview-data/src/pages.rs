//! The pages of one column of a Parquet file, read and unpacked within
//! limits.
//!
//! The `parquet` crate decodes the values, but its own page reader unpacks
//! a page to whatever size comes out, and some of its decoders make room
//! for as many values as a page claims. So the pages are read here, and one
//! that claims too much never reaches the crate.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use bytes::Bytes;
use ext::t;
use parquet::basic::{CompressionCodec, Encoding, Type};
use parquet::column::page::{Page, PageMetadata, PageReader};
use parquet::errors::{ParquetError, Result as ParquetResult};
use parquet::file::metadata::ColumnChunkMetaData;
use types::CancelToken;

use crate::error::DataError;
use crate::thrift::{Broken, PageHeader, PageKind, page_header, varint};

/// The largest page that is read, in the file and unpacked. Writers aim at
/// one MiB.
const MAX_PAGE: usize = 64 * 1024 * 1024;

/// How much may be unpacked and held for one file, all pages together.
const MAX_UNPACKED: u64 = 1024 * 1024 * 1024;

/// The most values of a dictionary, of a page of texts stored by their
/// differences, and of the lists in one row.
pub(crate) const MAX_VALUES: u32 = 4 * 1024 * 1024;

/// What a value takes at most in the crate beside its bytes. It is counted
/// where the crate holds all values of a page at once.
const PER_VALUE: u64 = 32;

/// What reading a value counts, so that a small file does not take minutes.
const PER_READ: u64 = 8;

/// The most a header is looked for in: the statistics in it can be long.
const MAX_HEADER: usize = 16 * 1024 * 1024;

/// Where the bytes of the file come from.
pub(crate) enum Source {
    File(File),
    Bytes(Bytes),
}

impl Source {
    pub(crate) fn len(&self) -> std::io::Result<u64> {
        match self {
            Self::File(file) => file.metadata().map(|data| data.len()),
            Self::Bytes(bytes) => Ok(bytes.len() as u64),
        }
    }

    /// Up to `length` bytes from `at` on, less where the file ends.
    pub(crate) fn read(&self, at: u64, length: usize) -> std::io::Result<Bytes> {
        match self {
            Self::File(file) => {
                let mut file = file;
                file.seek(SeekFrom::Start(at))?;
                let mut bytes = Vec::new();
                file.take(length as u64).read_to_end(&mut bytes)?;
                Ok(bytes.into())
            }
            Self::Bytes(bytes) => {
                let start = usize::try_from(at).map_or(bytes.len(), |at| at.min(bytes.len()));
                let end = start.saturating_add(length).min(bytes.len());
                Ok(bytes.slice(start..end))
            }
        }
    }
}

/// What all columns of a file share, and `row` all leaves of a column.
#[derive(Clone)]
pub(crate) struct Shared {
    pub(crate) source: Arc<Source>,
    /// What may still be unpacked.
    pub(crate) left: Arc<AtomicU64>,
    /// The values in the pages that were read for the current row.
    pub(crate) row: Arc<AtomicU64>,
    pub(crate) cancel: CancelToken,
}

impl Shared {
    pub(crate) fn new(source: Source, cancel: &CancelToken) -> Self {
        Self {
            source: Arc::new(source),
            left: Arc::new(AtomicU64::new(MAX_UNPACKED)),
            row: Arc::default(),
            cancel: cancel.clone(),
        }
    }

    /// Counts `bytes` towards what the file may take.
    fn charge(&self, bytes: u64) -> Result<(), DataError> {
        self.left
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |left| {
                left.checked_sub(bytes)
            })
            .map(|_| ())
            .map_err(|_| DataError::TooLarge("preview-data-reason-unpacks"))
    }

    /// Counts the values that were read.
    pub(crate) fn charge_values(&self, values: usize) -> Result<(), DataError> {
        self.charge(values as u64 * PER_READ)
    }
}

/// The pages of a column within a row group.
pub(crate) struct Pages {
    shared: Shared,
    codec: CompressionCodec,
    /// Where the next page begins.
    at: u64,
    /// The values still to come.
    values: u64,
    kind: Type,
    /// The width of a value of fixed length.
    width: usize,
    /// The deepest levels of definition and repetition.
    levels: [i16; 2],
    /// The header at `at`, once it was looked at.
    next: Option<PageHeader>,
}

fn structure() -> DataError {
    Broken::Wrong.into()
}

impl Pages {
    pub(crate) fn new(shared: Shared, chunk: &ColumnChunkMetaData) -> Result<Self, DataError> {
        if chunk.file_path().is_some() {
            return Err(DataError::NotShown(t!("preview-data-reason-elsewhere")));
        }
        // Some writers give 0 where there is no dictionary.
        let start = chunk
            .dictionary_page_offset()
            .filter(|at| (1..chunk.data_page_offset()).contains(at))
            .unwrap_or(chunk.data_page_offset());
        let column = chunk.column_descr();
        let kind = column.physical_type();
        Ok(Self {
            shared,
            codec: chunk.compression_codec(),
            at: u64::try_from(start).map_err(|_| structure())?,
            values: u64::try_from(chunk.num_values()).map_err(|_| structure())?,
            kind,
            width: match kind {
                Type::FIXED_LEN_BYTE_ARRAY => usize::try_from(column.type_length()).unwrap_or(0),
                _ => 1,
            },
            levels: [column.max_def_level(), column.max_rep_level()],
            next: None,
        })
    }

    /// The header of the next page with values or a dictionary; none after
    /// the last value.
    fn header(&mut self) -> Result<Option<PageHeader>, DataError> {
        while self.values > 0 && self.next.is_none() {
            if self.shared.cancel.is_cancelled() {
                return Err(DataError::Cancelled);
            }
            let mut length = 4096;
            let header = loop {
                let bytes = self.shared.source.read(self.at, length)?;
                match page_header(&bytes) {
                    Ok(header) => break header,
                    Err(Broken::Short) if bytes.len() == length && length < MAX_HEADER => {
                        length *= 8;
                    }
                    Err(broken) => return Err(broken.into()),
                }
            };
            // The crate takes a page without values for the end.
            let empty = header.values == 0 && header.kind != PageKind::Dictionary;
            if empty || header.kind == PageKind::Other {
                self.at += (header.length + header.packed) as u64;
            } else {
                self.next = Some(header);
            }
        }
        Ok(self.next)
    }

    fn page(&mut self) -> Result<Option<Page>, DataError> {
        let Some(header) = self.header()? else {
            return Ok(None);
        };
        self.next = None;
        let buf = self.unpacked(&header)?;
        self.check(&header, &buf)?;
        self.at += (header.length + header.packed) as u64;
        let (num_values, encoding) = (header.values, header.encoding);
        if header.kind != PageKind::Dictionary {
            self.values = self.values.saturating_sub(u64::from(num_values));
        }
        Ok(Some(match header.kind {
            PageKind::Data {
                definition,
                repetition,
            } => Page::DataPage {
                buf,
                num_values,
                encoding,
                def_level_encoding: definition,
                rep_level_encoding: repetition,
                statistics: None,
            },
            PageKind::DataV2 {
                nulls,
                rows,
                definition,
                repetition,
                ..
            } => Page::DataPageV2 {
                buf,
                num_values,
                encoding,
                num_nulls: nulls,
                num_rows: rows,
                def_levels_byte_len: definition,
                rep_levels_byte_len: repetition,
                is_compressed: false,
                statistics: None,
            },
            PageKind::Dictionary | PageKind::Other => Page::DictionaryPage {
                buf,
                num_values,
                encoding,
                is_sorted: false,
            },
        }))
    }

    /// The bytes of a page, unpacked.
    fn unpacked(&self, header: &PageHeader) -> Result<Bytes, DataError> {
        if header.packed.max(header.unpacked) > MAX_PAGE {
            return Err(DataError::TooLarge("preview-data-reason-page"));
        }
        self.shared.charge(header.unpacked as u64)?;
        let bytes = self
            .shared
            .source
            .read(self.at + header.length as u64, header.packed)?;
        if bytes.len() < header.packed {
            return Err(Broken::Short.into());
        }
        // The levels of a page of version 2 lie before the packed values.
        let (levels, compressed) = match header.kind {
            PageKind::DataV2 {
                definition,
                repetition,
                compressed,
                ..
            } => (definition as usize + repetition as usize, compressed),
            _ => (0, true),
        };
        if !compressed || self.codec == CompressionCodec::UNCOMPRESSED {
            return Ok(bytes);
        }
        let rest = header
            .unpacked
            .checked_sub(levels)
            .filter(|_| levels <= bytes.len())
            .ok_or_else(structure)?;
        let values = unpack(self.codec, &bytes[levels..], rest)?;
        if levels == 0 {
            return Ok(values.into());
        }
        Ok([&bytes[..levels], &values].concat().into())
    }

    /// Whether what the page claims about its values can be true, as far as
    /// the crate would make room for it.
    fn check(&self, header: &PageHeader, bytes: &[u8]) -> Result<(), DataError> {
        let [definition, repetition] = self.levels;
        let dictionary = header.kind == PageKind::Dictionary;
        let by_difference = matches!(
            header.encoding,
            Encoding::DELTA_LENGTH_BYTE_ARRAY | Encoding::DELTA_BYTE_ARRAY
        );
        if !dictionary && repetition > 0 {
            // The crate reads a row as a whole, however long its lists are.
            let values = u64::from(header.values);
            let before = self.shared.row.fetch_add(values, Ordering::Relaxed);
            if before + values > u64::from(MAX_VALUES) {
                return Err(DataError::TooLarge("preview-data-reason-values"));
            }
        }
        if !dictionary && !by_difference {
            return Ok(());
        }
        if header.values > MAX_VALUES {
            return Err(DataError::TooLarge("preview-data-reason-values"));
        }
        self.shared.charge(u64::from(header.values) * PER_VALUE)?;
        if dictionary {
            // A value takes a byte at least.
            return if header.values as usize > bytes.len() {
                Err(structure())
            } else {
                Ok(())
            };
        }
        if self.kind == Type::FIXED_LEN_BYTE_ARRAY {
            self.shared
                .charge(self.width as u64 * u64::from(header.values))?;
        }
        let mut at = match header.kind {
            PageKind::Data {
                definition: definitions,
                repetition: repetitions,
            } => {
                let start = pass_levels(bytes, 0, repetition, repetitions, header.values)?;
                pass_levels(bytes, start, definition, definitions, header.values)?
            }
            PageKind::DataV2 {
                definition,
                repetition,
                ..
            } => definition as usize + repetition as usize,
            _ => 0,
        };
        // The lengths come first: those of what a text shares with the one
        // before it, then those of the rest.
        if header.encoding == Encoding::DELTA_BYTE_ARRAY {
            let shared = differences(bytes, &mut at, header.values)?;
            self.shared.charge(shared)?;
        }
        differences(bytes, &mut at, header.values)?;
        Ok(())
    }
}

impl Iterator for Pages {
    type Item = ParquetResult<Page>;

    fn next(&mut self) -> Option<Self::Item> {
        self.get_next_page().transpose()
    }
}

impl PageReader for Pages {
    fn get_next_page(&mut self) -> ParquetResult<Option<Page>> {
        Ok(self.page()?)
    }

    fn peek_next_page(&mut self) -> ParquetResult<Option<PageMetadata>> {
        Ok(self.header()?.map(|header| PageMetadata {
            num_rows: match header.kind {
                PageKind::DataV2 { rows, .. } => Some(rows as usize),
                _ => None,
            },
            num_levels: Some(header.values as usize),
            is_dict: header.kind == PageKind::Dictionary,
        }))
    }

    fn skip_next_page(&mut self) -> ParquetResult<()> {
        // Only for skipping rows, which a preview of the first ones never does.
        Err(ParquetError::NYI("skipping a page".to_owned()))
    }
}

/// Where the values begin behind the levels of a page of version 1.
fn pass_levels(
    bytes: &[u8],
    at: usize,
    most: i16,
    encoding: Encoding,
    values: u32,
) -> Result<usize, DataError> {
    if most == 0 {
        return Ok(at);
    }
    let length = if encoding == Encoding::RLE {
        let length = bytes
            .get(at..)
            .and_then(|bytes| bytes.first_chunk())
            .ok_or_else(structure)?;
        4 + u32::from_le_bytes(*length) as usize
    } else {
        let bits = (16 - most.leading_zeros()) as usize;
        (values as usize * bits).div_ceil(8)
    };
    Ok(at + length)
}

/// Passes over whole numbers stored by their differences and gives their
/// sum. There may be `most` of them, and none below zero.
fn differences(bytes: &[u8], at: &mut usize, most: u32) -> Result<u64, DataError> {
    let zigzag = |value: u64| (value >> 1).cast_signed() ^ -((value & 1).cast_signed());
    let block = varint(bytes, at)?;
    let parts = varint(bytes, at)?;
    let count = varint(bytes, at)?;
    let mut value = zigzag(varint(bytes, at)?);
    let whole = (128..=1 << 20).contains(&block) && (1..=block / 32).contains(&parts);
    if !whole || !block.is_multiple_of(parts) || count > u64::from(most) {
        return Err(structure());
    }
    let length = usize::try_from(block / parts).map_err(|_| structure())?;
    let mut left = usize::try_from(count).map_err(|_| structure())?;
    if left == 0 {
        return Ok(0);
    }
    left -= 1;
    let mut sum = u64::try_from(value).map_err(|_| structure())?;
    while left > 0 {
        let least = zigzag(varint(bytes, at)?);
        let widths = *at..*at + usize::try_from(parts).map_err(|_| structure())?;
        let widths = bytes.get(widths).ok_or_else(structure)?;
        *at += widths.len();
        for width in widths.iter().map(|width| usize::from(*width)) {
            if left == 0 {
                break;
            }
            let end = *at + length * width / 8;
            if width > 32 || end > bytes.len() {
                return Err(structure());
            }
            for index in 0..left.min(length) {
                let bit = index * width;
                let mut word = [0; 8];
                let rest = &bytes[*at + bit / 8..];
                let taken = rest.len().min(8);
                word[..taken].copy_from_slice(&rest[..taken]);
                let more = u64::from_le_bytes(word) >> (bit % 8) & ((1 << width) - 1);
                value = value
                    .checked_add(least)
                    .and_then(|value| value.checked_add(more.cast_signed()))
                    // As the crate does it, in 32 bits.
                    .map(|value| i64::from(low(value)))
                    .ok_or_else(structure)?;
                sum += u64::try_from(value).map_err(|_| structure())?;
            }
            left -= left.min(length);
            *at = end;
        }
    }
    Ok(sum)
}

/// The low 32 bits.
fn low(value: i64) -> i32 {
    let [a, b, c, d, ..] = value.to_le_bytes();
    i32::from_le_bytes([a, b, c, d])
}

/// Unpacks `bytes`, which must come out at `size` bytes.
fn unpack(codec: CompressionCodec, bytes: &[u8], size: usize) -> Result<Vec<u8>, DataError> {
    if size == 0 {
        return Ok(Vec::new());
    }
    let unpacked = match codec {
        CompressionCodec::UNCOMPRESSED => bytes.to_vec(),
        CompressionCodec::SNAPPY => {
            if snap::raw::decompress_len(bytes).map_err(DataError::damaged)? != size {
                return Err(structure());
            }
            snap::raw::Decoder::new()
                .decompress_vec(bytes)
                .map_err(DataError::damaged)?
        }
        CompressionCodec::GZIP => all(flate2::read::MultiGzDecoder::new(bytes), size)?,
        CompressionCodec::BROTLI => all(brotli::Decompressor::new(bytes, 4096), size)?,
        CompressionCodec::ZSTD => {
            zstd::bulk::decompress(bytes, size).map_err(DataError::damaged)?
        }
        CompressionCodec::LZ4_RAW => {
            lz4_flex::block::decompress(bytes, size).map_err(DataError::damaged)?
        }
        // Three things have been written under this name.
        CompressionCodec::LZ4 => match hadoop(bytes, size) {
            Some(unpacked) => unpacked,
            None => match all(lz4_flex::frame::FrameDecoder::new(bytes), size) {
                Ok(unpacked) => unpacked,
                Err(_) => lz4_flex::block::decompress(bytes, size).map_err(DataError::damaged)?,
            },
        },
        CompressionCodec::LZO => {
            return Err(DataError::NotShown(t!(
                "preview-data-reason-codec",
                name = "LZO"
            )));
        }
    };
    if unpacked.len() == size {
        Ok(unpacked)
    } else {
        Err(structure())
    }
}

/// Reads to the end, but no more than one byte over `size`.
fn all(reader: impl Read, size: usize) -> Result<Vec<u8>, DataError> {
    let mut unpacked = Vec::new();
    reader
        .take(size as u64 + 1)
        .read_to_end(&mut unpacked)
        .map_err(DataError::damaged)?;
    Ok(unpacked)
}

/// LZ4 as Hadoop frames it: blocks, each behind its two lengths.
fn hadoop(mut bytes: &[u8], size: usize) -> Option<Vec<u8>> {
    let mut unpacked = Vec::new();
    while !bytes.is_empty() {
        let (lengths, rest) = bytes.split_first_chunk::<8>()?;
        let length = |at: usize| {
            let four: [u8; 4] = lengths.get(at..at + 4)?.try_into().ok()?;
            usize::try_from(u32::from_be_bytes(four)).ok()
        };
        let (long, short) = (length(0)?, length(4)?);
        if long == 0 || long > size - unpacked.len() || short > rest.len() {
            return None;
        }
        let block = lz4_flex::block::decompress(&rest[..short], long).ok()?;
        unpacked.extend(block);
        bytes = &rest[short..];
    }
    (unpacked.len() == size).then_some(unpacked)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_unpacks_to_its_size_and_no_further() {
        let long = vec![7; 1 << 20];
        let gzip = {
            let mut writer = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
            std::io::Write::write_all(&mut writer, &long).unwrap_or_else(|e| panic!("{e}"));
            writer.finish().unwrap_or_else(|e| panic!("{e}"))
        };
        let zstd = zstd::bulk::compress(&long, 1).unwrap_or_else(|e| panic!("{e}"));
        let lz4 = lz4_flex::block::compress(&long);
        let hadoop = [
            &(1u32 << 20).to_be_bytes()[..],
            &u32::try_from(lz4.len()).unwrap_or(0).to_be_bytes(),
            &lz4,
        ]
        .concat();
        for (codec, packed) in [
            (CompressionCodec::GZIP, &gzip),
            (CompressionCodec::ZSTD, &zstd),
            (CompressionCodec::LZ4_RAW, &lz4),
            (CompressionCodec::LZ4, &lz4),
            (CompressionCodec::LZ4, &hadoop),
        ] {
            let unpacked = unpack(codec, packed, long.len()).unwrap_or_else(|e| panic!("{e}"));
            assert_eq!(unpacked, long, "{codec:?}");
            for size in [100, long.len() - 1, long.len() + 1] {
                assert!(unpack(codec, packed, size).is_err(), "{codec:?} {size}");
            }
        }
    }

    #[test]
    fn numbers_by_difference_are_passed_over_and_counted() {
        // Blocks of 128 in 4 parts, 5 numbers from 7 on, one more each time.
        let bytes = [128, 1, 4, 5, 14, 2, 0, 0, 0, 0, 99];
        let mut at = 0;
        let sum = differences(&bytes, &mut at, 5).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!((sum, at), (7 + 8 + 9 + 10 + 11, 10));
        // More of them than the page has values.
        assert!(differences(&bytes, &mut 0, 4).is_err());
        // Four billion of them.
        let bytes = [128, 1, 4, 0xff, 0xff, 0xff, 0xff, 0x0f, 14];
        assert!(differences(&bytes, &mut 0, MAX_VALUES).is_err());
    }
}
