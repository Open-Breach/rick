//! Parquet: what the footer says of the file, and its first rows.

use std::collections::BTreeSet;

use ext::t;
use parquet::basic::CompressionCodec;
use parquet::file::metadata::{ParquetMetaData, ParquetMetaDataReader, RowGroupMetaData};
use types::CancelToken;

use crate::error::DataError;
use crate::pages::{Shared, Source};
use crate::records::{Node, Records, type_name};
use crate::table::{Column, MAX_COLUMNS, MAX_MEMORY, MAX_ROWS, Table};
use crate::thrift::{Broken, check_footer};

/// What a Parquet file starts and ends with, and one with an encrypted
/// footer.
pub(crate) const MAGIC: &[u8] = b"PAR1";
pub(crate) const ENCRYPTED: &[u8] = b"PARE";

/// The largest footer that is read.
const MAX_FOOTER: usize = 16 * 1024 * 1024;

/// How many columns File info lists, and how long a type is there.
const LISTED: usize = 200;
const TYPE_LENGTH: usize = 200;

/// A Parquet file: its first rows, and what File info says of it.
pub(crate) struct Parquet {
    pub(crate) table: Table,
    pub(crate) rows: u64,
    pub(crate) row_groups: usize,
    pub(crate) columns: usize,
    pub(crate) compression: Vec<String>,
    pub(crate) writer: Option<String>,
    /// The names of the first columns and their types.
    pub(crate) schema: Vec<(String, String)>,
    pub(crate) hidden: Hidden,
}

/// The columns that could not be read, in one row group at least.
#[derive(Default)]
pub(crate) struct Hidden {
    pub(crate) columns: BTreeSet<usize>,
    /// Why, for the first of them.
    pub(crate) reason: Option<String>,
}

impl Hidden {
    fn add(&mut self, column: usize, error: &DataError) {
        self.columns.insert(column);
        self.reason.get_or_insert_with(|| error.reason());
    }
}

impl Parquet {
    pub(crate) fn open(source: Source, cancel: &CancelToken) -> Result<Self, DataError> {
        Self::read(&Shared::new(source, cancel)?)
    }

    pub(crate) fn read(shared: &Shared) -> Result<Self, DataError> {
        let metadata = footer(&shared.source)?;
        let file = metadata.file_metadata();
        let fields = file.schema().get_fields();
        let rows = metadata
            .row_groups()
            .iter()
            .filter_map(|group| u64::try_from(group.num_rows()).ok())
            .fold(0, u64::saturating_add);
        let mut compression: Vec<String> = Vec::new();
        for chunk in metadata
            .row_groups()
            .iter()
            .flat_map(RowGroupMetaData::columns)
        {
            let name = codec(chunk.compression_codec());
            if !compression.contains(&name) {
                compression.push(name);
            }
        }
        let mut hidden = Hidden::default();
        Ok(Self {
            table: table(&metadata, rows, shared, &mut hidden)?,
            hidden,
            rows,
            row_groups: metadata.num_row_groups(),
            columns: fields.len(),
            compression,
            writer: file
                .created_by()
                .map(|writer| writer.chars().take(TYPE_LENGTH).collect())
                .filter(|writer: &String| !writer.trim().is_empty()),
            schema: fields
                .iter()
                .take(LISTED)
                .map(|field| (field.name().to_owned(), type_name(field, TYPE_LENGTH)))
                .collect(),
        })
    }
}

/// The name of a codec as its makers write it.
fn codec(codec: CompressionCodec) -> String {
    match codec {
        CompressionCodec::UNCOMPRESSED => return t!("preview-data-uncompressed"),
        CompressionCodec::SNAPPY => "Snappy",
        CompressionCodec::GZIP => "gzip",
        CompressionCodec::LZO => "LZO",
        CompressionCodec::BROTLI => "Brotli",
        CompressionCodec::LZ4 | CompressionCodec::LZ4_RAW => "LZ4",
        CompressionCodec::ZSTD => "Zstandard",
    }
    .to_owned()
}

/// Reads the footer: the schema and where every column lies.
fn footer(source: &Source) -> Result<ParquetMetaData, DataError> {
    let length = source.len()?;
    // The magic at both ends and the length of the footer.
    if length < 12 {
        return Err(Broken::Short.into());
    }
    let tail = source.read(length - 8, 8)?;
    let Some((size, magic)) = tail.split_first_chunk::<4>() else {
        return Err(Broken::Short.into());
    };
    if magic == ENCRYPTED {
        return Err(DataError::Encrypted);
    }
    if magic != MAGIC {
        // What ends the file is not its end.
        return Err(DataError::Damaged(t!("preview-data-reason-ends-early")));
    }
    let size = u32::from_le_bytes(*size);
    if u64::from(size) > length - 12 {
        return Err(Broken::Wrong.into());
    }
    if size as usize > MAX_FOOTER {
        return Err(DataError::TooLarge("preview-data-reason-lists"));
    }
    let footer = source.read(length - 8 - u64::from(size), size as usize)?;
    if check_footer(&footer)? {
        return Err(DataError::Encrypted);
    }
    Ok(ParquetMetaDataReader::decode_metadata(&footer)?)
}

/// The first rows, row group by row group and in it column by column.
fn table(
    metadata: &ParquetMetaData,
    rows: u64,
    shared: &Shared,
    hidden: &mut Hidden,
) -> Result<Table, DataError> {
    let fields = metadata.file_metadata().schema().get_fields();
    let fields = &fields[..fields.len().min(MAX_COLUMNS)];
    let mut leaf = 0;
    let nodes: Vec<_> = fields
        .iter()
        .map(|field| {
            let first = leaf;
            let node = Node::new(field, &mut leaf);
            (node, first..leaf)
        })
        .collect();
    let mut table = Table::new(fields.iter().map(|field| field.name().to_owned()).collect());
    // How many rows are wanted. Where they need too much memory, it is
    // fewer.
    let mut wanted = usize::try_from(rows).map_or(MAX_ROWS, |rows| rows.min(MAX_ROWS));
    let mut start = 0;
    let mut cell = String::new();
    for group in metadata.row_groups() {
        if start >= wanted {
            break;
        }
        let count = usize::try_from(group.num_rows()).map_err(|_| Broken::Wrong)?;
        let end = start.saturating_add(count);
        for (index, (node, leaves)) in nodes.iter().enumerate() {
            let mut memory = table.memory();
            let mut records = match Records::new(node, leaves.clone(), group, shared) {
                Ok(records) => Some(records),
                Err(error) if !one_column(&error) => return Err(error),
                Err(error) => {
                    hidden.add(index, &error);
                    None
                }
            };
            while table.columns[index].len() < end.min(wanted) {
                if shared.cancel.is_cancelled() {
                    return Err(DataError::Cancelled);
                }
                cell.clear();
                match records.as_mut().map(|records| records.next(&mut cell)) {
                    Some(Err(error)) if !one_column(&error) => return Err(error),
                    // Every other column can still be shown.
                    Some(Err(error)) => {
                        hidden.add(index, &error);
                        records = None;
                    }
                    Some(Ok(())) | None => {}
                }
                if records.is_none() {
                    cell.clear();
                    cell.push_str(&t!("preview-data-cell-not-shown"));
                }
                let column = &mut table.columns[index];
                let before = column.memory();
                column.push(&cell);
                memory += column.memory() - before;
                if memory > MAX_MEMORY {
                    wanted /= 2;
                    for column in &mut table.columns {
                        Column::truncate(column, wanted);
                    }
                    memory = table.memory();
                }
            }
        }
        start = end;
    }
    // The groups may hold fewer than they said together.
    table.rows = start.min(wanted);
    table.cut = rows > table.rows as u64;
    Ok(table)
}

/// Whether an error is of one column alone: a codec or an encoding nobody
/// here reads, or a page that is too large. Damage is of the whole file.
fn one_column(error: &DataError) -> bool {
    matches!(error, DataError::NotShown(_) | DataError::TooLarge(_))
}
