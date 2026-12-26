//! XLS: the binary workbooks of Excel 5 to 2003 (\[MS-XLS\]).
//!
//! A workbook is one stream of records in a compound file: first what all
//! sheets share, the texts and the number formats among it, then the
//! records of each sheet. Opening one reads the shared part; the cells of a
//! sheet are read when it is shown.
//!
//! `calamine` reads this format too, but all sheets at once, every cell with
//! its own copy of its text and the empty cells between them included, so
//! that a file of a few KiB can fill the memory; and it does not say that a
//! cell shows a time only.

use std::collections::HashMap;
use std::io::{Cursor, Read as _};
use std::ops::Range;

use calamine::{CellErrorType, ExcelDateTime, ExcelDateTimeType};
use encoding_rs::{Encoding, WINDOWS_1252};
use types::CancelToken;

use crate::error::{SheetError, Watch};
use crate::table::{Builder, Table};
use crate::value::Kind;
use crate::{Facts, MAX_SHEETS, SheetName, value};

/// The records that are read, by their number in \[MS-XLS\] 2.3.
mod record {
    pub const FORMULA: u16 = 0x0006;
    pub const EOF: u16 = 0x000A;
    pub const DATE_1904: u16 = 0x0022;
    pub const FILE_PASS: u16 = 0x002F;
    pub const CONTINUE: u16 = 0x003C;
    pub const CODE_PAGE: u16 = 0x0042;
    pub const BOUND_SHEET: u16 = 0x0085;
    pub const MUL_RK: u16 = 0x00BD;
    pub const RSTRING: u16 = 0x00D6;
    pub const XF: u16 = 0x00E0;
    pub const SST: u16 = 0x00FC;
    pub const LABEL_SST: u16 = 0x00FD;
    pub const NUMBER: u16 = 0x0203;
    pub const LABEL: u16 = 0x0204;
    pub const BOOL_ERR: u16 = 0x0205;
    pub const STRING: u16 = 0x0207;
    pub const RK: u16 = 0x027E;
    pub const FORMAT: u16 = 0x041E;
    pub const BOF: u16 = 0x0809;
}

/// The version of Excel 97 to 2003; the one before it, of Excel 5 and 95,
/// has texts in the character set of the computer.
const BIFF8: u16 = 0x0600;

/// An opened workbook.
pub(crate) struct Workbook {
    records: Records,
    /// The sheets with cells, in the file's order.
    pub names: Vec<SheetName>,
    /// Where the records of each of them start.
    starts: Vec<usize>,
    /// The table of texts, one after the other.
    text: String,
    /// Where each of them is.
    texts: Vec<Range<usize>>,
    /// What each cell format makes of a number.
    kinds: Vec<Kind>,
    is_1904: bool,
    pub facts: Facts,
}

impl Workbook {
    pub fn open(bytes: &[u8], cancel: &CancelToken) -> Result<Self, SheetError> {
        let mut file = cfb::CompoundFile::open(Cursor::new(bytes)).map_err(SheetError::damaged)?;
        // An XLSX with a password.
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
        let records = Records {
            data: read(name).map_err(SheetError::damaged)?,
            encoding: WINDOWS_1252,
            is_wide: true,
        };
        let mut book = Self::shared(records, cancel)?;
        if book.names.is_empty() {
            return Err(SheetError::NoSheets);
        }
        let facts = read("\u{5}SummaryInformation");
        book.facts = facts
            .ok()
            .and_then(|data| summary(&data))
            .unwrap_or_default();
        Ok(book)
    }

    /// Reads what the sheets share, up to the first one.
    fn shared(mut records: Records, cancel: &CancelToken) -> Result<Self, SheetError> {
        let mut watch = Watch::new(cancel);
        let mut formats: HashMap<u16, Kind> = HashMap::new();
        let mut cell_formats: Vec<u16> = Vec::new();
        let (mut names, mut starts) = (Vec::new(), Vec::new());
        let (mut text, mut texts) = (String::new(), Vec::new());
        let mut is_1904 = false;
        let (mut at, version) = records.begin(0)?;
        records.is_wide = version >= BIFF8;
        loop {
            watch.step()?;
            let (number, end) = records.at(at)?;
            let mut body = records.text(at, end);
            match number {
                record::FILE_PASS => return Err(SheetError::Encrypted),
                record::CODE_PAGE => {
                    // Excel for Macintosh and for Windows had numbers of
                    // their own.
                    let page = match body.u16() {
                        Some(0x8000) => 10_000,
                        Some(0x8001) | None => 1252,
                        Some(page) => page,
                    };
                    records.encoding = codepage::to_encoding(page).unwrap_or(WINDOWS_1252);
                }
                record::DATE_1904 => is_1904 = body.u16() == Some(1),
                record::FORMAT => {
                    if let Some((id, format)) = body.format() {
                        formats.insert(id, Kind::of(&format));
                    }
                }
                record::XF => {
                    body.skip(2);
                    cell_formats.push(body.u16().unwrap_or(0));
                }
                record::BOUND_SHEET => {
                    let Some((start, has_cells, name)) = body.sheet() else {
                        return Err(SheetError::damaged("its list of sheets breaks off"));
                    };
                    if names.len() >= MAX_SHEETS {
                        return Err(SheetError::TooLarge("more than 10,000 sheets"));
                    }
                    if has_cells {
                        starts.push(start);
                        names.push(name);
                    }
                }
                record::SST => {
                    body.skip(8);
                    while let Some(next) = body.rich() {
                        watch.step()?;
                        let start = text.len();
                        text.push_str(&next);
                        texts.push(start..text.len());
                    }
                }
                record::EOF => break,
                _ => {}
            }
            at = end;
        }
        let kinds = cell_formats
            .iter()
            .map(|id| match formats.get(id) {
                Some(kind) => *kind,
                None => Kind::built_in(*id),
            })
            .collect();
        Ok(Self {
            records,
            names,
            starts,
            text,
            texts,
            kinds,
            is_1904,
            facts: Facts::default(),
        })
    }

    /// Reads the cells of the sheet at `index`.
    pub fn sheet(&self, index: usize, cancel: &CancelToken) -> Result<Table, SheetError> {
        let start = *self.starts.get(index).ok_or(SheetError::NoSheets)?;
        let mut watch = Watch::new(cancel);
        let mut builder = Builder::default();
        let (mut at, _) = self.records.begin(start)?;
        // Charts in the sheet have a beginning and an end of their own.
        let mut depth = 1usize;
        // The cell whose formula gave a text, which comes after it.
        let mut formula = None;
        loop {
            watch.step()?;
            let (number, end) = self.records.at(at)?;
            match number {
                record::BOF => depth += 1,
                record::EOF if depth == 1 => return Ok(builder.finish()),
                record::EOF => depth -= 1,
                _ if depth == 1 => {
                    let body = self.records.text(at, end);
                    let room = self.cells(number, body, &mut formula, &mut builder);
                    if !room.ok_or_else(|| SheetError::damaged("a cell of it cannot be read"))? {
                        return Ok(builder.finish());
                    }
                }
                _ => {}
            }
            at = end;
        }
    }

    /// Takes the cells of one record, if it has any; `false` once the table
    /// is full, `None` for a record that breaks off.
    fn cells(
        &self,
        number: u16,
        mut record: Text<'_>,
        formula: &mut Option<(u32, u32)>,
        builder: &mut Builder,
    ) -> Option<bool> {
        if number == record::STRING {
            let Some((row, column)) = formula.take() else {
                return Some(true);
            };
            let count = record.u16()?;
            return Some(builder.push(row, column, &record.characters(count.into())?));
        }
        let is_cell = matches!(
            number,
            record::FORMULA
                | record::MUL_RK
                | record::RSTRING
                | record::LABEL_SST
                | record::NUMBER
                | record::LABEL
                | record::BOOL_ERR
                | record::RK
        );
        if !is_cell {
            return Some(true);
        }
        let row = u32::from(record.u16()?);
        let column = u32::from(record.u16()?);
        if number == record::MUL_RK {
            // Two bytes of the last column stand after the numbers.
            for column in column.. {
                if record.left() < 6 {
                    break;
                }
                let format = record.u16()?;
                let number = rk(record.u32()?);
                if !builder.push(row, column, &self.number(format, number)) {
                    return Some(false);
                }
            }
            return Some(true);
        }
        let format = record.u16()?;
        let text = match number {
            record::NUMBER => self.number(format, record.f64()?),
            record::RK => self.number(format, rk(record.u32()?)),
            record::LABEL_SST => {
                let at = usize::try_from(record.u32()?).ok()?;
                let text = &self.text[self.texts.get(at)?.clone()];
                return Some(builder.push(row, column, text));
            }
            record::BOOL_ERR => {
                let value = record.byte()?;
                plain(value, record.byte()? != 0)
            }
            record::FORMULA => {
                *formula = None;
                let result = record.f64()?.to_le_bytes();
                match result {
                    [kind, _, value, _, _, _, 0xFF, 0xFF] => match kind {
                        0 => {
                            *formula = Some((row, column));
                            return Some(true);
                        }
                        1 => plain(value, false),
                        2 => plain(value, true),
                        _ => return Some(true),
                    },
                    number => self.number(format, f64::from_le_bytes(number)),
                }
            }
            // A text in the cell itself.
            _ => {
                let count = record.u16()?;
                record.characters(count.into())?
            }
        };
        Some(builder.push(row, column, &text))
    }

    fn number(&self, format: u16, number: f64) -> String {
        let kind = self.kinds.get(usize::from(format));
        kind.copied().unwrap_or_default().text(number, self.is_1904)
    }
}

/// `TRUE`, `FALSE` or the name of an error.
fn plain(value: u8, is_error: bool) -> String {
    if !is_error {
        return value::boolean(value != 0).to_owned();
    }
    let error = match value {
        0x00 => CellErrorType::Null,
        0x07 => CellErrorType::Div0,
        0x0F => CellErrorType::Value,
        0x17 => CellErrorType::Ref,
        0x1D => CellErrorType::Name,
        0x24 => CellErrorType::Num,
        0x2A => CellErrorType::NA,
        _ => CellErrorType::GettingData,
    };
    error.to_string()
}

/// A number in four bytes (\[MS-XLS\] 2.5.217): a whole one or the upper half
/// of a floating one, either of them as it is or a hundredth of it.
fn rk(value: u32) -> f64 {
    let number = if value & 0x02 != 0 {
        f64::from(value.cast_signed() >> 2)
    } else {
        f64::from_bits(u64::from(value & !0x03) << 32)
    };
    if value & 0x01 != 0 {
        number / 100.0
    } else {
        number
    }
}

/// The records of a workbook, one after the other: a number, a length and
/// that many bytes. One too long goes on in `CONTINUE` records.
struct Records {
    data: Vec<u8>,
    /// The character set of the texts where they are not Unicode.
    encoding: &'static Encoding,
    /// The texts are Unicode, as from Excel 97 on.
    is_wide: bool,
}

impl Records {
    /// The number of the record at `at` and where it ends.
    fn at(&self, at: usize) -> Result<(u16, usize), SheetError> {
        let header = u16_at(&self.data, at).zip(u16_at(&self.data, at + 2));
        header
            .map(|(number, length)| (number, at + 4 + usize::from(length)))
            .filter(|(_, end)| *end <= self.data.len())
            .ok_or_else(|| SheetError::damaged("it ends too early"))
    }

    /// The end of the record at `at`, which begins a part of the workbook,
    /// and the version it names.
    fn begin(&self, at: usize) -> Result<(usize, u16), SheetError> {
        let (number, end) = self.at(at)?;
        let version = u16_at(&self.data, at + 4);
        version
            .filter(|_| number == record::BOF)
            .map(|version| (end, version))
            .ok_or_else(|| SheetError::damaged("a part of it does not begin where it should"))
    }

    /// The content of the record from `at` to `end`.
    fn text(&self, at: usize, end: usize) -> Text<'_> {
        Text {
            records: self,
            at: at + 4,
            end,
        }
    }
}

fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    let bytes = data.get(at..at.checked_add(2)?)?;
    Some(u16::from_le_bytes([bytes[0], bytes[1]]))
}

fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    let bytes = data.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

/// Reads the content of a record and of those it goes on in.
struct Text<'a> {
    records: &'a Records,
    at: usize,
    end: usize,
}

impl Text<'_> {
    /// The bytes left in this record.
    fn left(&self) -> usize {
        self.end - self.at
    }

    /// Goes on in the next record, if it is more of this one.
    fn go_on(&mut self) -> Option<()> {
        let (number, end) = self.records.at(self.end).ok()?;
        if number != record::CONTINUE {
            return None;
        }
        (self.at, self.end) = (self.end + 4, end);
        Some(())
    }

    fn byte(&mut self) -> Option<u8> {
        while self.left() == 0 {
            self.go_on()?;
        }
        self.at += 1;
        self.records.data.get(self.at - 1).copied()
    }

    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes([self.byte()?, self.byte()?]))
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from(self.u16()?) | u32::from(self.u16()?) << 16)
    }

    fn f64(&mut self) -> Option<f64> {
        let low = u64::from(self.u32()?);
        Some(f64::from_bits(low | u64::from(self.u32()?) << 32))
    }

    fn skip(&mut self, mut count: usize) -> Option<()> {
        while count > self.left() {
            count -= self.left();
            self.go_on()?;
        }
        self.at += count;
        Some(())
    }

    /// The text of `count` characters that comes next (\[MS-XLS\] 2.5.294).
    fn characters(&mut self, count: usize) -> Option<String> {
        if count == 0 {
            // Some programs leave the rest out then.
            return Some(String::new());
        }
        if self.records.is_wide {
            let flags = self.byte()?;
            return self.units(count, flags & 0x01 != 0);
        }
        let mut bytes = Vec::with_capacity(count.min(self.left()));
        while bytes.len() < count {
            bytes.push(self.byte()?);
        }
        let (text, _) = self.records.encoding.decode_without_bom_handling(&bytes);
        Some(text.into_owned())
    }

    /// `count` UTF-16 units: whole ones, or without their upper halves where
    /// these are all zero.
    fn units(&mut self, count: usize, mut is_whole: bool) -> Option<String> {
        let mut units: Vec<u16> = Vec::with_capacity(count.min(self.left()));
        while units.len() < count {
            let size = 1 + usize::from(is_whole);
            if self.left() < size {
                // Goes on in the next record, which says anew whether its
                // units are whole.
                self.go_on()?;
                if self.left() > 0 {
                    is_whole = self.byte()? & 0x01 != 0;
                }
                continue;
            }
            let here = (self.left() / size).min(count - units.len());
            let bytes = &self.records.data[self.at..self.at + here * size];
            if is_whole {
                let (pairs, _) = bytes.as_chunks::<2>();
                units.extend(pairs.iter().map(|pair| u16::from_le_bytes(*pair)));
            } else {
                units.extend(bytes.iter().map(|byte| u16::from(*byte)));
            }
            self.at += here * size;
        }
        Some(String::from_utf16_lossy(&units))
    }

    /// One text of the table of texts (\[MS-XLS\] 2.5.293), without what
    /// it says of the fonts and the reading of its characters.
    fn rich(&mut self) -> Option<String> {
        let count = self.u16()?;
        let flags = self.byte()?;
        let mut extra = 0usize;
        if flags & 0x08 != 0 {
            extra += usize::from(self.u16()?) * 4;
        }
        if flags & 0x04 != 0 {
            extra = extra.saturating_add(usize::try_from(self.u32()?).ok()?);
        }
        let text = self.units(count.into(), flags & 0x01 != 0)?;
        self.skip(extra);
        Some(text)
    }

    /// A number format and its number.
    fn format(&mut self) -> Option<(u16, String)> {
        let id = self.u16()?;
        let count = if self.records.is_wide {
            self.u16()?
        } else {
            self.byte()?.into()
        };
        Some((id, self.characters(count.into())?))
    }

    /// An entry of the list of sheets: where the sheet starts, whether it
    /// has cells, as a chart and a program have not, and its name.
    fn sheet(&mut self) -> Option<(usize, bool, SheetName)> {
        let start = usize::try_from(self.u32()?).ok()?;
        let hidden = self.byte()? & 0x03 != 0;
        let has_cells = matches!(self.byte()?, 0 | 1);
        let count = self.byte()?;
        let name = self.characters(count.into())?;
        Some((start, has_cells, SheetName { name, hidden }))
    }
}

/// What the document properties say (\[MS-OLEPS\] 2.21, a list of values by
/// number).
fn summary(data: &[u8]) -> Option<Facts> {
    // One section, after a header of 48 bytes that says where it is.
    let section = data.get(usize::try_from(u32_at(data, 44)?).ok()?..)?;
    let count = u32_at(section, 4)?.min(64) as usize;
    let mut values = HashMap::new();
    for entry in 0..count {
        let id = u32_at(section, 8 + entry * 8)?;
        let at = usize::try_from(u32_at(section, 12 + entry * 8)?).ok()?;
        values.insert(id, section.get(at..)?);
    }
    let page = values.get(&1).and_then(|value| u16_at(value, 4));
    let text = |id: u32| {
        let value = values.get(&id)?;
        let length = usize::try_from(u32_at(value, 4)?).ok()?;
        let (encoding, length) = match (u16_at(value, 0)?, page) {
            (0x1F, _) => (encoding_rs::UTF_16LE, length.checked_mul(2)?),
            (0x1E, Some(1200)) => (encoding_rs::UTF_16LE, length),
            (0x1E, page) => {
                let encoding = page.and_then(codepage::to_encoding);
                (encoding.unwrap_or(WINDOWS_1252), length)
            }
            _ => return None,
        };
        let bytes = value.get(8..8usize.checked_add(length)?)?;
        let (text, _) = encoding.decode_without_bom_handling(bytes);
        let text = text.split('\0').next().unwrap_or_default();
        Some(text.to_owned())
    };
    // In tenths of a millionth of a second since 1601.
    let time = |id: u32| {
        let value = values.get(&id)?;
        let ticks = u64::from(u32_at(value, 4)?) | u64::from(u32_at(value, 8)?) << 32;
        if u16_at(value, 0)? != 0x40 || ticks == 0 {
            return None;
        }
        // 1601 is 109,205 days before the first one a workbook knows.
        #[allow(clippy::cast_precision_loss)]
        let days = ticks as f64 / 864e9 - 109_205.0;
        let moment = ExcelDateTime::new(days, ExcelDateTimeType::DateTime, false);
        let text = value::excel_date(&moment);
        Some(text.get(..16).unwrap_or(&text).to_owned())
    };
    Some(Facts {
        title: text(2),
        subject: text(3),
        author: text(4),
        last_author: text(8),
        created: time(12),
        modified: time(13),
        application: text(18),
    })
}
