//! XLS: the binary workbooks of Excel 5 to 2003, through `calamine`.
//!
//! `calamine` reads all sheets of such a workbook at once, with their
//! formulas, and gives every cell its own copy of its text. A file of a few
//! KiB can be made that takes gigabytes that way, so [`Stream`] walks over
//! the records first: it adds up what the sheets will need and refuses what
//! is beyond reason, and it empties the formulas, which a preview does not
//! show. `calamine` then reads the workbook from a copy with those records.

use std::io::{Cursor, Read as _, Write as _};

use calamine::{Data, Reader as _, SheetVisible, Xls, XlsError, XlsOptions};
use types::CancelToken;

use crate::error::{SheetError, Watch};
use crate::table::{Builder, Table};
use crate::xlsx::has_cells;
use crate::{Facts, MAX_SHEETS, SheetName, value};

/// How many cells the sheets have at most, each from its first value to its
/// last one, the empty ones between them included.
const MAX_CELLS: usize = 12_000_000;

/// How long the texts of all cells are at most, in bytes, a text counted
/// for every cell that shows it.
const MAX_TEXT: usize = 256 * 1024 * 1024;

/// The document properties, copied beside the records.
const PROPERTIES: [&str; 2] = ["\u{5}SummaryInformation", "\u{5}DocumentSummaryInformation"];

/// The records looked at, by their number in \[MS-XLS\] 2.3.
mod record {
    pub const FORMULA: u16 = 0x0006;
    pub const EOF: u16 = 0x000A;
    pub const LBL: u16 = 0x0018;
    pub const FILE_PASS: u16 = 0x002F;
    pub const CONTINUE: u16 = 0x003C;
    pub const BOUND_SHEET: u16 = 0x0085;
    pub const SST: u16 = 0x00FC;
    pub const LABEL_SST: u16 = 0x00FD;
    pub const ARRAY: u16 = 0x0221;
    pub const BOF: u16 = 0x0809;
    pub const SHARED_FORMULA: u16 = 0x04BC;
    /// A record that says nothing: what takes the place of one left out.
    pub const NOTHING: u16 = 0xFFFF;
}

/// A workbook read whole: its sheets with cells and what it says of itself.
pub(crate) struct Workbook {
    pub names: Vec<SheetName>,
    pub tables: Vec<Table>,
    pub facts: Facts,
}

impl Workbook {
    pub fn open(bytes: &[u8], cancel: &CancelToken) -> Result<Self, SheetError> {
        let safe = rebuild(bytes, cancel)?;
        let mut options = XlsOptions::default();
        options.max_cells = MAX_CELLS;
        let mut reader = Xls::new_with_options(Cursor::new(safe), options).map_err(error)?;
        let facts = reader
            .workbook_properties()
            .map(Facts::from)
            .unwrap_or_default();
        let sheets: Vec<SheetName> = reader
            .sheets_metadata()
            .iter()
            .filter(|sheet| has_cells(sheet.typ))
            .map(|sheet| SheetName {
                name: sheet.name.clone(),
                hidden: sheet.visible != SheetVisible::Visible,
            })
            .collect();
        if sheets.is_empty() {
            return Err(SheetError::NoSheets);
        }
        let tables = sheets
            .iter()
            .map(|sheet| table(&mut reader, &sheet.name, cancel))
            .collect::<Result<_, _>>()?;
        Ok(Self {
            names: sheets,
            tables,
            facts,
        })
    }
}

fn table(
    reader: &mut Xls<Cursor<Vec<u8>>>,
    name: &str,
    cancel: &CancelToken,
) -> Result<Table, SheetError> {
    let mut watch = Watch::new(cancel);
    let mut builder = Builder::default();
    let range = reader.worksheet_range(name).map_err(error)?;
    let (first_row, first_column) = range.start().unwrap_or_default();
    for (row, column, value) in range.used_cells() {
        watch.step()?;
        let (Ok(row), Ok(column)) = (u32::try_from(row), u32::try_from(column)) else {
            break;
        };
        if !push(&mut builder, first_row + row, first_column + column, value) {
            break;
        }
    }
    Ok(builder.finish())
}

fn push(builder: &mut Builder, row: u32, column: u32, value: &Data) -> bool {
    match value {
        Data::Empty => true,
        Data::String(text) => builder.push(row, column, text),
        Data::Float(number) => builder.push(row, column, &value::number(*number)),
        Data::Int(number) => builder.push(row, column, &number.to_string()),
        Data::Bool(value) => builder.push(row, column, value::boolean(*value)),
        Data::DateTime(date) => builder.push(row, column, &value::excel_date(date)),
        Data::DateTimeIso(date) => builder.push(row, column, &value::iso_date(date)),
        Data::DurationIso(time) => builder.push(row, column, &value::iso_duration(time)),
        Data::Error(name) => builder.push(row, column, &name.to_string()),
    }
}

fn error(error: XlsError) -> SheetError {
    match error {
        XlsError::Password => SheetError::Encrypted,
        XlsError::CellLimitExceeded { .. } => {
            SheetError::TooLarge("its sheets have over 12 million cells")
        }
        other => SheetError::damaged(other),
    }
}

/// The workbook as a compound file with its records checked, its formulas
/// empty and nothing in it but the records and the properties.
fn rebuild(bytes: &[u8], cancel: &CancelToken) -> Result<Vec<u8>, SheetError> {
    let mut file = cfb::CompoundFile::open(Cursor::new(bytes)).map_err(SheetError::damaged)?;
    // An XLSX with a password, under the wrong name.
    if file.exists("EncryptedPackage") {
        return Err(SheetError::Encrypted);
    }
    // Excel 5 and 95 call it Book.
    let name = ["Workbook", "Book"]
        .into_iter()
        .find(|name| file.is_stream(name))
        .ok_or_else(|| SheetError::damaged("it holds no workbook"))?;
    let mut read = |name: &str| -> std::io::Result<Vec<u8>> {
        let mut data = Vec::new();
        // A stream is part of the file, so it is no longer than the file.
        file.open_stream(name)?
            .take(bytes.len() as u64)
            .read_to_end(&mut data)?;
        Ok(data)
    };
    let mut stream = Stream {
        data: read(name).map_err(SheetError::damaged)?,
        watch: Watch::new(cancel),
    };
    stream.check()?;

    let write = |file: &mut cfb::CompoundFile<Cursor<Vec<u8>>>, name: &str, data: &[u8]| {
        file.create_stream(name)?.write_all(data)
    };
    let mut safe =
        cfb::CompoundFile::create(Cursor::new(Vec::new())).map_err(SheetError::damaged)?;
    write(&mut safe, "Workbook", &stream.data).map_err(SheetError::damaged)?;
    for name in PROPERTIES {
        if let Ok(data) = read(name) {
            write(&mut safe, name, &data).map_err(SheetError::damaged)?;
        }
    }
    safe.flush().map_err(SheetError::damaged)?;
    Ok(safe.into_inner().into_inner())
}

/// The records of a workbook, one after the other: a number, a length and
/// that many bytes.
struct Stream<'a> {
    data: Vec<u8>,
    watch: Watch<'a>,
}

impl Stream<'_> {
    /// Checks what the sheets need and empties the formulas.
    fn check(&mut self) -> Result<(), SheetError> {
        let mut sheets = Vec::new();
        let mut texts = Vec::new();
        let mut at = 0;
        while let Some((number, body)) = self.record(at)? {
            match number {
                record::FILE_PASS => return Err(SheetError::Encrypted),
                record::BOUND_SHEET => sheets.extend(self.u32_at(body.start)),
                record::SST => texts = self.texts(at),
                // The names of cells, which only formulas use.
                record::LBL => self.leave_out(at),
                record::EOF => break,
                _ => {}
            }
            at = body.end;
        }
        if sheets.len() > MAX_SHEETS {
            return Err(SheetError::TooLarge("more than 10,000 sheets"));
        }
        // A sheet is read from where it starts to its end, and nothing keeps
        // two of them from starting at the same place.
        let mut length = 0usize;
        let mut walked = 0usize;
        for start in sheets {
            let mut at = start as usize;
            // Charts in the sheet have a beginning and an end of their own.
            let mut depth = 0usize;
            while let Some((number, body)) = self.record(at)? {
                match number {
                    record::BOF => depth += 1,
                    record::EOF if depth <= 1 => break,
                    record::EOF => depth -= 1,
                    record::LABEL_SST => {
                        let text = self.u32_at(body.start + 6).unwrap_or(u32::MAX);
                        length += texts.get(text as usize).copied().unwrap_or(0);
                    }
                    record::FORMULA if body.len() >= 22 => {
                        // The number of bytes of the formula.
                        self.data[body.start + 20..body.start + 22].fill(0);
                    }
                    record::SHARED_FORMULA | record::ARRAY => self.leave_out(at),
                    _ => length += body.len(),
                }
                walked += body.end - at;
                at = body.end;
            }
            if length > MAX_TEXT {
                return Err(SheetError::TooLarge("its texts take over 256 MiB"));
            }
            if walked > self.data.len().saturating_mul(2) {
                return Err(SheetError::damaged("its sheets overlap"));
            }
        }
        Ok(())
    }

    /// The number of the record at `at` and where its body is; `None` at the
    /// end of the stream.
    fn record(&mut self, at: usize) -> Result<Option<(u16, std::ops::Range<usize>)>, SheetError> {
        self.watch.step()?;
        let (Some(number), Some(length)) = (self.u16_at(at), self.u16_at(at + 2)) else {
            return Ok(None);
        };
        let body = at + 4..at + 4 + usize::from(length);
        if body.end > self.data.len() {
            return Err(SheetError::damaged("it ends too early"));
        }
        Ok(Some((number, body)))
    }

    fn u16_at(&self, at: usize) -> Option<u16> {
        let bytes = self.data.get(at..at.checked_add(2)?)?;
        Some(u16::from_le_bytes([bytes[0], bytes[1]]))
    }

    fn u32_at(&self, at: usize) -> Option<u32> {
        let bytes = self.data.get(at..at.checked_add(4)?)?;
        Some(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    /// Has the record at `at` say nothing.
    fn leave_out(&mut self, at: usize) {
        self.data[at..at + 2].copy_from_slice(&record::NOTHING.to_le_bytes());
    }

    /// How many bytes each text of the table of texts at `at` takes at most.
    /// A table that breaks off gives those before it: `calamine` finds the
    /// fault.
    fn texts(&self, at: usize) -> Vec<usize> {
        let mut records = Vec::new();
        let mut next = at;
        while let Some(length) = self.u16_at(next + 2) {
            let body = next + 4..next + 4 + usize::from(length);
            let Some(bytes) = self.data.get(body.clone()) else {
                break;
            };
            records.push(bytes);
            next = body.end;
            if self.u16_at(next) != Some(record::CONTINUE) {
                break;
            }
        }
        let mut lengths = Vec::new();
        let mut table = Segments {
            records,
            current: 0,
            at: 8,
        };
        while let Some(length) = table.text() {
            lengths.push(length);
        }
        lengths
    }
}

/// The table of texts, which goes over several records.
struct Segments<'a> {
    records: Vec<&'a [u8]>,
    current: usize,
    at: usize,
}

impl Segments<'_> {
    /// Passes one text (\[MS-XLS\] 2.5.293): the bytes it takes at most.
    fn text(&mut self) -> Option<usize> {
        let characters = usize::from(self.byte()?) | usize::from(self.byte()?) << 8;
        let flags = self.byte()?;
        let runs = if flags & 0x08 == 0 {
            0
        } else {
            usize::from(self.byte()?) | usize::from(self.byte()?) << 8
        };
        let mut extra = 0usize;
        if flags & 0x04 != 0 {
            for shift in [0, 8, 16, 24] {
                extra |= usize::from(self.byte()?) << shift;
            }
        }
        let mut wide = flags & 0x01 != 0;
        let mut left = characters;
        while left > 0 {
            let here = self
                .records
                .get(self.current)?
                .len()
                .saturating_sub(self.at);
            let width = 1 + usize::from(wide);
            let taken = left.min(here / width);
            self.at += taken * width;
            left -= taken;
            if left > 0 {
                // Goes on in the next record, which says anew how wide its
                // characters are.
                self.current += 1;
                self.at = 1;
                wide = self.records.get(self.current)?.first()? & 0x01 != 0;
            }
        }
        self.skip(runs * 4 + extra)?;
        Some(characters * 3)
    }

    fn byte(&mut self) -> Option<u8> {
        while self.at >= self.records.get(self.current)?.len() {
            self.current += 1;
            self.at = 0;
        }
        let byte = self.records[self.current][self.at];
        self.at += 1;
        Some(byte)
    }

    fn skip(&mut self, mut count: usize) -> Option<()> {
        while count > 0 {
            let here = self
                .records
                .get(self.current)?
                .len()
                .saturating_sub(self.at);
            let taken = count.min(here);
            self.at += taken;
            count -= taken;
            if count > 0 {
                self.current += 1;
                self.at = 0;
            }
        }
        Some(())
    }
}
