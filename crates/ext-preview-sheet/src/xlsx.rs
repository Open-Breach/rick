//! XLSX and XLSM: Office Open XML workbooks, through `calamine`.
//!
//! Opening one reads the list of its sheets, the table of its texts and the
//! number formats; the cells of a sheet are read as a stream when the sheet
//! is shown. `calamine` reads the small parts whole, whatever their size,
//! so [`check`] refuses first what would unpack beyond reason.

use std::io::Cursor;

use calamine::{DataRef, Reader as _, SheetType, SheetVisible, Xlsx, XlsxError};
use types::CancelToken;

use crate::error::{SheetError, Watch};
use crate::table::{Builder, Table};
use crate::{Facts, MAX_SHEETS, SheetName, value};

/// How large a part of the workbook may unpack to.
const MAX_PART: u64 = 256 * 1024 * 1024;

/// A sheet may be larger than [`MAX_PART`], since it is read as a stream
/// that stops when the table is full. It is packed about ten to thirty
/// times then; one packed more than this is one endless value.
const MAX_RATIO: u64 = 100;

/// An opened workbook.
pub(crate) struct Workbook {
    reader: Xlsx<Cursor<Vec<u8>>>,
    /// The sheets with cells, in the file's order.
    pub names: Vec<SheetName>,
}

impl Workbook {
    pub fn open(bytes: Vec<u8>) -> Result<Self, SheetError> {
        // The content of an encrypted workbook is no zip, but a compound
        // file, which `calamine` knows.
        if bytes.starts_with(b"PK") {
            check(&bytes)?;
        }
        let reader = Xlsx::new(Cursor::new(bytes)).map_err(error)?;
        let names: Vec<SheetName> = reader
            .sheets_metadata()
            .iter()
            .filter(|sheet| has_cells(sheet.typ))
            .map(|sheet| SheetName {
                name: sheet.name.clone(),
                hidden: sheet.visible != SheetVisible::Visible,
            })
            .collect();
        if names.is_empty() {
            return Err(SheetError::NoSheets);
        }
        if names.len() > MAX_SHEETS {
            return Err(SheetError::TooLarge("more than 10,000 sheets"));
        }
        Ok(Self { reader, names })
    }

    /// Reads the cells of the sheet at `index`.
    pub fn sheet(&mut self, index: usize, cancel: &CancelToken) -> Result<Table, SheetError> {
        let Some(sheet) = self.names.get(index) else {
            return Err(SheetError::NoSheets);
        };
        let mut watch = Watch::new(cancel);
        let mut builder = Builder::default();
        let mut cells = self
            .reader
            .worksheet_cells_reader(&sheet.name)
            .map_err(error)?;
        while let Some(cell) = cells.next_cell().map_err(error)? {
            watch.step()?;
            let (row, column) = cell.get_position();
            if !push(&mut builder, row, column, cell.get_value()) {
                break;
            }
        }
        Ok(builder.finish())
    }

    /// What the document properties say.
    pub fn facts(&mut self) -> Facts {
        self.reader
            .workbook_properties()
            .map(Facts::from)
            .unwrap_or_default()
    }
}

/// Whether a sheet of this kind has cells: a chart sheet is one picture, a
/// dialogue a form.
pub(crate) fn has_cells(kind: SheetType) -> bool {
    matches!(kind, SheetType::WorkSheet | SheetType::MacroSheet)
}

fn push(builder: &mut Builder, row: u32, column: u32, value: &DataRef<'_>) -> bool {
    match value {
        DataRef::Empty => true,
        DataRef::String(text) => builder.push(row, column, text),
        DataRef::SharedString(text) => builder.push(row, column, text),
        DataRef::Float(number) => builder.push(row, column, &value::number(*number)),
        DataRef::Int(number) => builder.push(row, column, &number.to_string()),
        DataRef::Bool(value) => builder.push(row, column, value::boolean(*value)),
        DataRef::DateTime(date) => builder.push(row, column, &value::excel_date(date)),
        DataRef::DateTimeIso(date) => builder.push(row, column, &value::iso_date(date)),
        DataRef::DurationIso(time) => builder.push(row, column, &value::iso_duration(time)),
        DataRef::Error(name) => builder.push(row, column, &name.to_string()),
    }
}

/// Refuses a file with a part that unpacks to more than a preview may take.
/// The sizes the zip declares can be relied on: `zip` stops at them.
fn check(bytes: &[u8]) -> Result<(), SheetError> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(SheetError::damaged)?;
    for index in 0..archive.len() {
        let part = archive.by_index_raw(index).map_err(SheetError::damaged)?;
        let is_sheet = part
            .name()
            .is_ok_and(|name| name.to_ascii_lowercase().contains("worksheets/"));
        let endless = part.size() / part.compressed_size().max(1) > MAX_RATIO;
        if part.size() > MAX_PART && (!is_sheet || endless) {
            return Err(SheetError::TooLarge("a part of it unpacks to over 256 MiB"));
        }
    }
    Ok(())
}

fn error(error: XlsxError) -> SheetError {
    match error {
        XlsxError::Password => SheetError::Encrypted,
        other => SheetError::damaged(other),
    }
}
