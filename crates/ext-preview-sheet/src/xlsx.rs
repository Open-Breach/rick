//! XLSX and XLSM: Office Open XML workbooks, through `calamine`.
//!
//! Opening one reads the list of its sheets, the table of its texts and the
//! number formats; the cells of a sheet are read as a stream when the sheet
//! is shown. `calamine` takes whatever these parts hold, and a file of a few
//! KiB can be made that fills the memory that way, so [`check`] looks at
//! them first and refuses what no program writes.

use std::io::{BufRead, BufReader, Cursor, Read, Seek, SeekFrom};
use std::sync::{Arc, Mutex, PoisonError};

use calamine::{DataRef, Reader as _, SheetType, SheetVisible, Xlsx, XlsxError};
use quick_xml::events::Event;
use types::CancelToken;

use crate::error::{SheetError, Watch};
use crate::table::{Builder, Table};
use crate::value::Kind;
use crate::xml::{MAX_PIECE, Metered, Piece, Xml};
use crate::{Facts, MAX_SHEETS, SheetName, value};

/// How large a part of the workbook may unpack to.
const MAX_PART: u64 = 256 * 1024 * 1024;

/// The same for the parts that list things: the sheets and the styles.
const MAX_LIST: u64 = 64 * 1024 * 1024;

/// A sheet may be larger than [`MAX_PART`], since it is read as a stream
/// that stops when the table is full. It is packed about ten to thirty
/// times then; one packed more than this holds nothing.
const MAX_RATIO: u64 = 100;

/// How many cell formats a workbook has at most: Excel allows 65,490.
const MAX_FORMATS: usize = 65_536;

/// How long the tag of a format, a font or a link between the parts is at
/// most. Excel allows formats of 255 characters.
const MAX_TAG: usize = 2048;

/// How much memory the table of texts takes at most.
const MAX_TEXTS: usize = 512 * 1024 * 1024;

/// An opened workbook.
pub(crate) struct Workbook {
    reader: Xlsx<Cancellable>,
    cancel: Shared,
    /// The sheets with cells, in the file's order.
    pub names: Vec<SheetName>,
}

impl Workbook {
    pub fn open(bytes: Vec<u8>, cancel: &CancelToken) -> Result<Self, SheetError> {
        check(&bytes, cancel)?;
        let shared: Shared = Arc::new(Mutex::new(cancel.clone()));
        let file = Cancellable {
            bytes: Cursor::new(bytes),
            cancel: Arc::clone(&shared),
        };
        let reader = Xlsx::new(file).map_err(|e| error(e, cancel))?;
        let names: Vec<SheetName> = reader
            .sheets_metadata()
            .iter()
            .filter(|sheet| matches!(sheet.typ, SheetType::WorkSheet | SheetType::MacroSheet))
            .map(|sheet| SheetName {
                name: sheet.name.clone(),
                hidden: sheet.visible != SheetVisible::Visible,
            })
            .collect();
        if names.is_empty() {
            return Err(SheetError::NoSheets);
        }
        Ok(Self {
            reader,
            cancel: shared,
            names,
        })
    }

    /// Reads the cells of the sheet at `index`.
    pub fn sheet(&mut self, index: usize, cancel: &CancelToken) -> Result<Table, SheetError> {
        let Some(sheet) = self.names.get(index) else {
            return Err(SheetError::NoSheets);
        };
        cancel.clone_into(&mut self.cancel.lock().unwrap_or_else(PoisonError::into_inner));
        let mut watch = Watch::new(cancel);
        let mut builder = Builder::default();
        let mut cells = self
            .reader
            .worksheet_cells_reader(&sheet.name)
            .map_err(|e| error(e, cancel))?;
        // `calamine` does not tell a time from a date.
        let kinds: Vec<Kind> = cells
            .styles()
            .iter()
            .map(|style| {
                let format = style.number_format.as_ref();
                format.map_or_else(Kind::default, |format| Kind::of(&format.format_code))
            })
            .collect();
        while let Some((cell, style)) = cells
            .next_cell_with_style_id()
            .map_err(|e| error(e, cancel))?
        {
            watch.step()?;
            let (row, column) = cell.get_position();
            let kind = kinds.get(style).copied().unwrap_or_default();
            if !push(&mut builder, row, column, cell.get_value(), kind) {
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

fn push(builder: &mut Builder, row: u32, column: u32, value: &DataRef<'_>, kind: Kind) -> bool {
    match value {
        DataRef::Empty => true,
        DataRef::String(text) => builder.push(row, column, text),
        DataRef::SharedString(text) => builder.push(row, column, text),
        DataRef::Float(number) => builder.push(row, column, &value::number(*number)),
        DataRef::Int(number) => builder.push(row, column, &number.to_string()),
        DataRef::Bool(value) => builder.push(row, column, value::boolean(*value)),
        DataRef::DateTime(date) if kind == Kind::Time || date.is_duration() => {
            builder.push(row, column, &value::excel_time(date))
        }
        DataRef::DateTime(date) => builder.push(row, column, &value::excel_date(date)),
        DataRef::DateTimeIso(date) => builder.push(row, column, &value::iso_date(date)),
        DataRef::DurationIso(time) => builder.push(row, column, &value::iso_duration(time)),
        DataRef::Error(name) => builder.push(row, column, &name.to_string()),
    }
}

fn error(error: XlsxError, cancel: &CancelToken) -> SheetError {
    match error {
        _ if cancel.is_cancelled() => SheetError::Cancelled,
        XlsxError::Password => SheetError::Encrypted,
        other => SheetError::damaged(other),
    }
}

/// The token of the read that goes on.
type Shared = Arc<Mutex<CancelToken>>;

/// The file, which cannot be read any more once the read is cancelled:
/// `calamine` goes on by itself for as long as it finds no cell.
struct Cancellable {
    bytes: Cursor<Vec<u8>>,
    cancel: Shared,
}

impl Read for Cancellable {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let cancel = self.cancel.lock().unwrap_or_else(PoisonError::into_inner);
        if cancel.is_cancelled() {
            return Err(std::io::Error::other("cancelled"));
        }
        drop(cancel);
        self.bytes.read(buffer)
    }
}

impl Seek for Cancellable {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        self.bytes.seek(to)
    }
}

type Archive<'a> = zip::ZipArchive<Cursor<&'a [u8]>>;

/// Refuses a file that would take more memory than a preview may. The sizes
/// the zip declares can be relied on: `zip` stops at them.
fn check(bytes: &[u8], cancel: &CancelToken) -> Result<(), SheetError> {
    let mut archive = Archive::new(Cursor::new(bytes)).map_err(SheetError::damaged)?;
    let workbooks = main_parts(&mut archive, cancel)?;
    let links: Vec<String> = workbooks.iter().map(|name| links_of(name)).collect();
    for index in 0..archive.len() {
        let part = archive.by_index(index).map_err(SheetError::damaged)?;
        let name = normal(&String::from_utf8_lossy(part.name_raw()));
        // What `calamine` reads whole, it finds by these names.
        let list = if workbooks.contains(&name) {
            Some(List::Sheets)
        } else if links.contains(&name) {
            Some(List::Links)
        } else if name.ends_with("styles.xml") {
            Some(List::Formats)
        } else if name.ends_with("sharedstrings.xml") {
            Some(List::Texts)
        } else {
            None
        };
        let size = part.size();
        let limit = match list {
            Some(List::Texts) => MAX_PART,
            Some(_) => MAX_LIST,
            None if size / part.compressed_size().max(1) > MAX_RATIO => MAX_PART,
            None => u64::MAX,
        };
        if size > limit {
            return Err(SheetError::TooLarge("a part of it unpacks to over 256 MiB"));
        }
        let part = BufReader::new(part);
        match list {
            Some(list) => weigh(part, list, cancel)?,
            // The pieces of a smaller one are no trouble.
            None if size > MAX_LIST => pieces(part, cancel)?,
            None => {}
        }
    }
    Ok(())
}

/// The name of a part as `calamine` compares it.
fn normal(name: &str) -> String {
    name.trim_start_matches(['/', '\\'])
        .replace('\\', "/")
        .to_ascii_lowercase()
}

/// The part with the list of the sheets, which the first part a reader opens
/// names: whatever that one names at all.
fn main_parts(archive: &mut Archive<'_>, cancel: &CancelToken) -> Result<Vec<String>, SheetError> {
    let mut found = vec!["xl/workbook.xml".to_owned()];
    let Some(index) = (0..archive.len()).rev().find(|&index| {
        let part = archive.by_index_raw(index);
        part.is_ok_and(|part| normal(&String::from_utf8_lossy(part.name_raw())) == "_rels/.rels")
    }) else {
        return Ok(found);
    };
    let part = archive.by_index(index).map_err(SheetError::damaged)?;
    if part.size() > MAX_PIECE as u64 {
        return Err(SheetError::TooLarge("the list of its parts is endless"));
    }
    let mut xml = Xml::new(BufReader::new(part), cancel);
    loop {
        match xml.next()? {
            Piece::Start(tag) => {
                found.extend(tag.attributes.iter().map(|(_, value)| normal(value)));
            }
            Piece::Eof => return Ok(found),
            Piece::End | Piece::Text(_) => {}
        }
    }
}

/// The part with the links of the part `name`.
fn links_of(name: &str) -> String {
    let (folder, file) = name.rsplit_once('/').unwrap_or(("", name));
    normal(&format!("{folder}/_rels/{file}.rels"))
}

/// A part that lists things, each of which `calamine` keeps.
#[derive(Clone, Copy, PartialEq, Eq)]
enum List {
    Sheets,
    Links,
    Formats,
    Texts,
}

/// Refuses a list that is too long or has an endless entry.
fn weigh(part: impl BufRead, list: List, cancel: &CancelToken) -> Result<(), SheetError> {
    let mut watch = Watch::new(cancel);
    let mut xml = quick_xml::Reader::from_reader(Metered::new(part));
    xml.config_mut().check_end_names = false;
    let mut buffer = Vec::new();
    let mut counts = [0usize; 4];
    let mut texts = 0usize;
    loop {
        watch.step()?;
        buffer.clear();
        xml.get_mut().next_piece();
        match xml
            .read_event_into(&mut buffer)
            .map_err(SheetError::damaged)?
        {
            Event::Start(tag) | Event::Empty(tag) => {
                let kind = match tag.local_name().as_ref() {
                    "numFmt" | "name" | "Relationship" if tag.len() > MAX_TAG => {
                        return Err(SheetError::TooLarge("the text of one tag is endless"));
                    }
                    "xf" => 0,
                    "font" => 1,
                    "fill" => 2,
                    "border" => 3,
                    "sheet" if list == List::Sheets => {
                        counts[0] += 1;
                        if counts[0] > MAX_SHEETS {
                            return Err(SheetError::TooLarge("more than 10,000 sheets"));
                        }
                        continue;
                    }
                    "si" => {
                        // What an empty text takes, with room to grow.
                        texts += 64;
                        continue;
                    }
                    _ => continue,
                };
                counts[kind] += 1;
                if counts[kind] > MAX_FORMATS {
                    return Err(SheetError::TooLarge("more than 65,536 cell formats"));
                }
            }
            Event::Text(text) => texts += text.len(),
            Event::CData(text) => texts += text.len(),
            Event::Eof => return Ok(()),
            _ => {}
        }
        if texts > MAX_TEXTS {
            return Err(SheetError::TooLarge("its texts take over 512 MiB"));
        }
    }
}

/// Refuses a part with one endless tag or text, which would be read into
/// memory whole.
fn pieces(mut part: impl BufRead, cancel: &CancelToken) -> Result<(), SheetError> {
    let mut watch = Watch::new(cancel);
    let mut length = 0usize;
    loop {
        watch.step()?;
        let bytes = part.fill_buf().map_err(SheetError::damaged)?;
        if bytes.is_empty() {
            return Ok(());
        }
        length = match bytes.iter().rposition(|byte| *byte == b'<') {
            Some(at) => bytes.len() - at,
            None => length + bytes.len(),
        };
        if length > MAX_PIECE {
            return Err(SheetError::TooLarge("the text of one cell is endless"));
        }
        let count = bytes.len();
        part.consume(count);
    }
}
