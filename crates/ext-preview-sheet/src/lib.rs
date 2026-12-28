//! Spreadsheets: XLSX, XLSM, XLS and ODS workbooks as a table, one sheet at
//! a time, without LibreOffice (SPEC.md, *Preview support*).
//!
//! The table is the one CSV files have ([`ext::Grid`]), with the columns
//! named A, B, C as a spreadsheet names them. Cells show their values as
//! the file holds them: a formula its last result, a date as a date
//! ([`value`]). A workbook of several sheets has the pane's switcher, a
//! [`PreviewControl::Choice`]: the sheets in the file's order, a hidden one
//! marked. It opens on the first sheet that is not hidden.
//!
//! Every format is told from its content, not its name, so an XLSX saved as
//! `.xls` opens too. Files from anywhere are looked at by selecting them,
//! so the readers read a sheet at a time and have limits: a sheet shows at
//! most [`table::MAX_ROWS`] rows and [`table::MAX_MEMORY`] of cells and says
//! when there is more, and a file made to unpack to gigabytes is refused.
//!
//! The table has no text layer, since the file has no text of its own to
//! show; the pane's *Copy* puts the shown sheet on the clipboard as
//! tab-separated text.
//!
//! This crate is a plugin: it builds as a `cdylib` the host loads from
//! `plugins/preview-sheet/` through the entry point [`ext::plugin!`]
//! declares, and as an `rlib` for the binary's opt-in `preview-sheet`
//! feature and the tests.

// `deny`, not `forbid`: the entry point's export carries its own
// allowance (QUESTIONS.md 82).
#![deny(unsafe_code)]

mod compound;
mod error;
mod ods;
pub mod table;
pub mod value;
mod xls;
mod xlsx;
mod xml;

use std::panic::AssertUnwindSafe;
use std::sync::Arc;

use ext::i18n::number;
use ext::{
    API_VERSION, Capabilities, Content, ControlId, ControlValue, Extension, Frame, Grid, Icon,
    InfoSection, Manifest, Platforms, Points, PreviewControl, PreviewDoc, Previewer, Provider,
    Registry, RenderRequest, Text, TextBlock, TextLayer, Version, async_trait, t,
};
use types::{CancelToken, Entry, EntryKind, Error, ExtId, Location};

pub use error::SheetError;
use table::Table;

/// The extension id.
pub const ID: ExtId = ExtId("preview-sheet");

/// The control that picks the sheet.
pub const SHEET: ControlId = ControlId("sheet.sheet");

/// Files above this are not opened: a workbook is a zip or is held in
/// memory as it is, and one of that size has tens of millions of cells.
pub const MAX_BYTES: usize = 128 * 1024 * 1024;

/// A workbook with more sheets is refused.
const MAX_SHEETS: usize = 10_000;

/// How long the names of all sheets of a workbook are at most, together.
const MAX_NAMES: usize = 4 * 1024 * 1024;

/// How many characters File info shows of a title or a name.
const FACT_CHARS: usize = 1000;

/// How many rows the textual fallback gives.
const FALLBACK_ROWS: usize = 1000;

/// How many names of sheets File info lists.
const LISTED_SHEETS: usize = 8;

/// The file name extensions the previewer claims.
const PREVIEWS: &[&str] = &["xlsx", "xlsm", "xls", "ods"];

/// The score for a workbook known by its content, and for one known by its
/// name with content that fits: both above the Office previewer's 190.
const SCORE: u8 = 200;

/// The extension: registers [`SheetPreviewer`].
#[derive(Debug)]
pub struct SheetPreview {
    manifest: Manifest,
}

impl Default for SheetPreview {
    fn default() -> Self {
        Self::new()
    }
}

impl SheetPreview {
    /// The extension with its manifest.
    #[must_use]
    pub fn new() -> Self {
        Self {
            manifest: Manifest {
                id: ID,
                name: "Spreadsheet preview",
                description: "Previews spreadsheets, XLSX, XLSM, XLS and ODS, as a table, one sheet at a time, without LibreOffice.",
                icon: "FILE_XLS",
                version: Version::parse(env!("CARGO_PKG_VERSION"))
                    .unwrap_or_else(|_| Version::new(0, 0, 0)),
                api_version: API_VERSION,
                requires: Capabilities::empty(),
                points: Points::PREVIEWER,
                platforms: Platforms::ALL,
                previews: PREVIEWS,
                markers: &[],
                permissions: &[],
                connections: &[],
                commands: &[],
            },
        }
    }
}

impl Extension for SheetPreview {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn register(&self, reg: &mut Registry) -> Result<(), Error> {
        reg.translations(&[
            ("en", include_str!("../locales/en.ftl")),
            ("de", include_str!("../locales/de.ftl")),
        ]);
        reg.previewer(Arc::new(SheetPreviewer));
        Ok(())
    }
}

#[cfg(not(feature = "boundary"))]
ext::plugin!(|| Arc::new(SheetPreview::new()) as Arc<dyn Extension>);
#[cfg(feature = "boundary")]
plugin_sdk::plugin!(
    || Arc::new(SheetPreview::new()) as Arc<dyn Extension>,
    protocol_min = 2
);

/// What a workbook is held in, told from the first bytes of the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Container {
    /// A zip that says it is an OpenDocument spreadsheet.
    Ods,
    /// A zip of Office Open XML, or of anything else.
    Zip,
    /// A compound file: XLS, or an encrypted XLSX.
    Compound,
}

impl Container {
    fn of(bytes: &[u8]) -> Option<Self> {
        if bytes.starts_with(compound::MAGIC) {
            Some(Self::Compound)
        } else if bytes.starts_with(b"PK\x03\x04") {
            // OpenDocument stores its type as the first entry, unpacked: the
            // name `mimetype` in the entry's header, then the type.
            let is_ods = bytes.get(30..38) == Some(b"mimetype")
                && bytes[38..bytes.len().min(140)]
                    .windows(ods::MIME.len())
                    .any(|part| part == ods::MIME.as_bytes());
            Some(if is_ods { Self::Ods } else { Self::Zip })
        } else {
            None
        }
    }
}

/// Previews workbooks as tables.
#[derive(Debug, Default)]
pub struct SheetPreviewer;

#[async_trait]
impl Previewer for SheetPreviewer {
    fn id(&self) -> ExtId {
        ID
    }

    /// By content and name: an OpenDocument spreadsheet says what it is; a
    /// zip and a compound file can be many things, so there the name has to
    /// be a workbook's too. A file with such a name and other content — a
    /// table in HTML saved as `.xls` — is not claimed.
    fn score(&self, entry: &Entry, sniff: &[u8]) -> u8 {
        if entry.kind != EntryKind::File {
            return 0;
        }
        let named = entry
            .name
            .rsplit_once('.')
            .is_some_and(|(_, ext)| PREVIEWS.iter().any(|known| ext.eq_ignore_ascii_case(known)));
        let claimed = match Container::of(sniff) {
            Some(Container::Ods) => true,
            Some(Container::Zip | Container::Compound) => named,
            // Asked by the name alone.
            None => named && sniff.is_empty(),
        };
        if claimed { SCORE } else { 0 }
    }

    async fn open(
        &self,
        loc: &Location,
        provider: Arc<dyn Provider>,
        cancel: CancelToken,
    ) -> Result<Box<dyn PreviewDoc>, Error> {
        let bytes = ext::read_bytes(&*provider, loc, Some(MAX_BYTES + 1), &cancel).await?;
        if bytes.len() > MAX_BYTES {
            return Err(Error::Unsupported(ext::i18n::label(t!(
                "preview-sheet-file-too-large"
            ))));
        }
        let mut doc = ext::blocking(move || SheetDoc::open(bytes, &cancel)).await?;
        // The same format; the name says that it may have macros.
        let name = loc.path.to_string_lossy();
        if doc.format == "XLSX" && name.to_ascii_lowercase().ends_with(".xlsm") {
            doc.format = "XLSM";
        }
        tracing::debug!(
            path = %loc.path.to_string_lossy(),
            format = doc.format,
            sheets = doc.sheets.len(),
            "sheet: opened"
        );
        Ok(Box::new(doc))
    }
}

/// A sheet's name and whether the workbook hides it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct SheetName {
    name: String,
    hidden: bool,
}

/// What a workbook says of itself, for File info.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct Facts {
    title: Option<String>,
    subject: Option<String>,
    author: Option<String>,
    last_author: Option<String>,
    created: Option<String>,
    modified: Option<String>,
    application: Option<String>,
}

impl Facts {
    /// The rows of File info, without what the workbook does not say.
    fn rows(&self) -> Vec<(String, String)> {
        let created = self.created.as_deref().map(short_date);
        let modified = self.modified.as_deref().map(short_date);
        [
            ("preview-sheet-title", self.title.clone()),
            ("preview-sheet-subject", self.subject.clone()),
            ("preview-sheet-author", self.author.clone()),
            ("preview-sheet-last-modified-by", self.last_author.clone()),
            ("preview-sheet-created", created),
            ("preview-sheet-modified", modified),
            ("preview-sheet-application", self.application.clone()),
        ]
        .into_iter()
        .filter_map(|(key, value)| {
            let value: String = value?.trim().chars().take(FACT_CHARS).collect();
            (!value.is_empty()).then(|| (t!(key), value))
        })
        .collect()
    }
}

/// `2026-11-07T18:09:12Z` as `2026-11-07 18:09`; anything else as it is.
fn short_date(text: &str) -> String {
    match (text.get(..10), text.get(10..11), text.get(11..16)) {
        (Some(date), Some("T"), Some(time)) => format!("{date} {time}"),
        _ => text.to_owned(),
    }
}

/// The opened workbook, for reading another sheet.
enum Book {
    Xlsx(Box<xlsx::Workbook>),
    Xls(Box<xls::Workbook>),
    /// The file.
    Ods(Vec<u8>),
}

/// An opened workbook and the sheet it shows.
pub struct SheetDoc {
    book: Book,
    format: &'static str,
    sheets: Vec<SheetName>,
    /// The names as the switcher lists them.
    names: Arc<[String]>,
    current: usize,
    table: Arc<Table>,
    facts: Facts,
    file_size: usize,
}

impl std::fmt::Debug for SheetDoc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SheetDoc")
            .field("format", &self.format)
            .field("sheets", &self.sheets.len())
            .field("current", &self.current)
            .field("rows", &self.table.rows())
            .field("columns", &self.table.columns())
            .finish_non_exhaustive()
    }
}

impl SheetDoc {
    /// Opens the workbook in `bytes` on its first sheet that is not hidden.
    /// Reads for as long as that takes, so it belongs on a worker thread.
    ///
    /// # Errors
    ///
    /// `Error::Cancelled` once `cancel` fires, and otherwise a
    /// [`SheetError`] in an `Error::Extension`.
    pub fn open(bytes: Vec<u8>, cancel: &CancelToken) -> Result<Self, Error> {
        guarded(|| Self::read(bytes, cancel))
    }

    fn read(bytes: Vec<u8>, cancel: &CancelToken) -> Result<Self, SheetError> {
        let file_size = bytes.len();
        let container = match Container::of(&bytes) {
            Some(Container::Zip) if ods::is_ods(&bytes) => Some(Container::Ods),
            container => container,
        };
        let (book, format, sheets, current, table, facts) = match container {
            Some(Container::Ods) => {
                let found = ods::open(&bytes, cancel)?;
                let (current, table) = found.table.ok_or(SheetError::NoSheets)?;
                let facts = ods::facts(&bytes);
                let table = Arc::new(table);
                (Book::Ods(bytes), "ODS", found.names, current, table, facts)
            }
            Some(Container::Compound) => {
                let mut book = xls::Workbook::open(&bytes, cancel)?;
                let current = first_shown(&book.names);
                let table = Arc::new(book.sheet(current, cancel)?);
                let facts = std::mem::take(&mut book.facts);
                let names = book.names.clone();
                (
                    Book::Xls(Box::new(book)),
                    "XLS",
                    names,
                    current,
                    table,
                    facts,
                )
            }
            Some(Container::Zip) => {
                let mut book = xlsx::Workbook::open(bytes, cancel)?;
                let current = first_shown(&book.names);
                let table = Arc::new(book.sheet(current, cancel)?);
                let facts = std::mem::take(&mut book.facts);
                let names = book.names.clone();
                (
                    Book::Xlsx(Box::new(book)),
                    "XLSX",
                    names,
                    current,
                    table,
                    facts,
                )
            }
            None => {
                return Err(SheetError::damaged(t!(
                    "preview-sheet-reason-no-spreadsheet"
                )));
            }
        };
        let names = sheets
            .iter()
            .map(|sheet| {
                if sheet.hidden {
                    t!("preview-sheet-hidden", name = sheet.name.as_str())
                } else {
                    sheet.name.clone()
                }
            })
            .collect();
        Ok(Self {
            book,
            format,
            sheets,
            names,
            current,
            table,
            facts,
            file_size,
        })
    }

    /// Reads the sheet at `index`.
    fn sheet(&mut self, index: usize, cancel: &CancelToken) -> Result<Arc<Table>, SheetError> {
        match &mut self.book {
            Book::Xlsx(book) => book.sheet(index, cancel).map(Arc::new),
            Book::Xls(book) => book.sheet(index, cancel).map(Arc::new),
            Book::Ods(bytes) => ods::read(bytes, ods::Wanted::At(index), cancel)?
                .table
                .map(|(_, table)| Arc::new(table))
                .ok_or(SheetError::NoSheets),
        }
    }

    /// The sheet shown.
    #[must_use]
    pub fn table(&self) -> &Table {
        &self.table
    }

    /// The names of the sheets as the switcher lists them.
    #[must_use]
    pub fn names(&self) -> &[String] {
        &self.names
    }

    /// The position of the sheet shown.
    #[must_use]
    pub fn current(&self) -> usize {
        self.current
    }
}

/// The first sheet that is not hidden, or the first of all.
fn first_shown(sheets: &[SheetName]) -> usize {
    sheets.iter().position(|sheet| !sheet.hidden).unwrap_or(0)
}

/// Runs a reader over a file from anywhere: should it panic on one, the file
/// is as unreadable as a damaged one, and the plugin stays.
fn guarded<T>(work: impl FnOnce() -> Result<T, SheetError>) -> Result<T, Error> {
    std::panic::catch_unwind(AssertUnwindSafe(work))
        .unwrap_or_else(|_| Err(SheetError::damaged(t!("preview-sheet-reason-unread"))))
        .map_err(|error| match error {
            SheetError::Cancelled => Error::Cancelled,
            other => Error::Extension {
                ext: ID,
                source: other.into(),
            },
        })
}

/// A count in groups of three digits: `1,204`.
fn grouped(count: usize) -> String {
    let digits = count.to_string();
    let mut text = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

/// A byte count as `n B`, `n.n KiB` or `n.n MiB`.
fn format_size(bytes: usize) -> String {
    const KIB: f64 = 1024.0;
    // Sizes shown to one decimal; the precision loss is immaterial.
    #[allow(clippy::cast_precision_loss)]
    let value = bytes as f64;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if value < KIB * KIB {
        format!("{} KiB", number(value / KIB, 1))
    } else {
        format!("{} MiB", number(value / (KIB * KIB), 1))
    }
}

/// `1 sheet`, `4 sheets`.
fn sheet_count(count: usize) -> String {
    t!("preview-sheet-count", count = count, shown = grouped(count))
}

impl PreviewDoc for SheetDoc {
    fn pages(&self) -> Option<usize> {
        None
    }

    fn render(&mut self, page: usize, _req: RenderRequest) -> Result<Frame, Error> {
        if page != 0 {
            return Err(Error::NotFound);
        }
        let rows: Vec<String> = self
            .table
            .cells(0..FALLBACK_ROWS)
            .iter()
            .map(|row| row.join("\t"))
            .collect();
        Ok(Frame::Text(TextBlock {
            text: rows.join("\n"),
            language: None,
            spans: Vec::new(),
        }))
    }

    fn text_layer(&self) -> Option<&TextLayer> {
        None
    }

    fn content(&self) -> Option<Content> {
        Some(Content::Grid(Arc::clone(&self.table) as Arc<dyn Grid>))
    }

    fn sections(&self) -> Vec<InfoSection> {
        let mut rows = vec![(
            t!("preview-sheet-kind"),
            t!("preview-sheet-workbook", format = self.format),
        )];
        rows.extend(self.facts.rows());
        let mut names = self.names[..self.names.len().min(LISTED_SHEETS)].join(", ");
        if self.names.len() > LISTED_SHEETS {
            names.push_str(", …");
        }
        rows.push((t!("preview-sheet-sheets"), names));
        rows.push((t!("preview-sheet-size"), format_size(self.file_size)));
        vec![InfoSection {
            id: "file",
            title: Text("preview-sheet-file-info"),
            icon: Icon::Info,
            rows,
        }]
    }

    fn status(&self) -> Vec<String> {
        let (rows, columns) = (self.table.rows(), self.table.columns());
        let mut status = vec![
            self.format.to_owned(),
            sheet_count(self.sheets.len()),
            if rows == 0 {
                t!("preview-sheet-empty")
            } else {
                format!("{} × {}", grouped(rows), grouped(columns))
            },
        ];
        if self.table.is_cut() {
            status.push(t!("preview-sheet-cut"));
        }
        status.push(format_size(self.file_size));
        status
    }

    fn controls(&self) -> Vec<PreviewControl> {
        if self.names.len() < 2 {
            return Vec::new();
        }
        vec![PreviewControl::Choice {
            id: SHEET,
            label: Text("preview-sheet-sheet"),
            names: Arc::clone(&self.names),
            current: self.current,
        }]
    }

    fn set_control(&mut self, id: ControlId, value: ControlValue) -> Result<(), Error> {
        match (id, value) {
            (SHEET, ControlValue::Choice { index, cancel }) if index < self.sheets.len() => {
                self.table = guarded(|| self.sheet(index, &cancel))?;
                self.current = index;
                Ok(())
            }
            (SHEET, _) => Err(Error::Unsupported("no such sheet")),
            _ => Err(Error::Unsupported("no such control")),
        }
    }
}

#[cfg(test)]
mod tests;
