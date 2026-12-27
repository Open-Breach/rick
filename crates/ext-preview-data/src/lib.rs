//! Databases: the tables of an `SQLite` database and the rows of a Parquet
//! file as a table (SPEC.md, *Preview support*).
//!
//! The table is the one spreadsheets and CSV files have ([`ext::Grid`]). A
//! database has the pane's switcher, a [`PreviewControl::Choice`]: its
//! tables and views as they were made. It opens on the first table. A view
//! and a virtual table run code of the file's own, so they run only when
//! they are picked.
//!
//! At most [`table::MAX_ROWS`] rows are read, and a table of more says so.
//! A missing value shows as `NULL`, which tells it from an empty text, and a
//! blob as its size. A list, a map or a group in Parquet is written much
//! like JSON. The pane's *Copy* puts the shown rows on the clipboard as
//! tab-separated text.
//!
//! Files from anywhere are looked at by selecting them, and a database may
//! be in use. So nothing is locked or written, nothing in a database can
//! load code or reach another file, and rows, memory and the depth of
//! nested columns have limits; a query stops when the selection moves on.
//! See the modules `sqlite` and `pages`.
//!
//! This crate is a plugin: it builds as a `cdylib` the host loads from
//! `plugins/preview-data/` through the entry point [`ext::plugin!`]
//! declares, and as an `rlib` for the binary's opt-in `preview-data`
//! feature and the tests.

// `deny`, not `forbid`: the entry point's export carries its own
// allowance (QUESTIONS.md 82).
#![deny(unsafe_code)]

mod columnar;
mod error;
mod functions;
mod pages;
mod records;
mod sqlite;
pub mod table;
mod thrift;
mod values;

use std::fs::File;
use std::panic::AssertUnwindSafe;
use std::path::PathBuf;
use std::sync::Arc;

use ext::{
    API_VERSION, Capabilities, Content, ControlId, ControlValue, Extension, Frame, Grid, Icon,
    InfoSection, Manifest, Platforms, Points, PreviewControl, PreviewDoc, Previewer, Provider,
    Registry, RenderRequest, Text, TextBlock, TextLayer, Version, async_trait, t,
};
use types::{CancelToken, Entry, EntryKind, Error, ExtId, Location, ProviderId, VPath};

use columnar::Parquet;
pub use error::DataError;
use pages::Source;
use sqlite::Database;
use table::{Table, format_size};

/// The extension id.
pub const ID: ExtId = ExtId("preview-data");

/// The control that picks the table.
pub const TABLE: ControlId = ControlId("data.table");

/// The largest file that is read whole, because it is in an archive or on
/// another machine. A file on this one is read in parts, whatever its size.
pub const MAX_BYTES: usize = 128 * 1024 * 1024;

/// The extensions the previewer handles.
const PREVIEWS: &[&str] = &["sqlite", "sqlite3", "db", "db3", "parquet"];

/// Above the hex view, which shows any file.
const SCORE: u8 = 200;

/// How many rows the text form of the table has, for surfaces without a
/// table of their own.
const FALLBACK_ROWS: usize = 1000;

/// How many tables are tried for the first one that can be shown.
const TRIED: usize = 10;

/// The longest name of a table in the status line.
const NAME_LENGTH: usize = 80;

/// The extension; holds only its manifest.
#[derive(Debug)]
pub struct DataPreview {
    manifest: Manifest,
}

impl DataPreview {
    /// Builds the extension.
    #[must_use]
    pub fn new() -> Self {
        Self {
            manifest: Manifest {
                id: ID,
                name: "Database preview",
                description: "Previews SQLite databases and Parquet files as a table, one table at a time, without changing or locking them.",
                icon: "HARD_DRIVES",
                version: Version::parse(env!("CARGO_PKG_VERSION"))
                    .unwrap_or_else(|_| Version::new(0, 0, 0)),
                api_version: API_VERSION,
                requires: Capabilities::empty(),
                points: Points::PREVIEWER,
                platforms: Platforms::ALL,
                previews: PREVIEWS,
                markers: &[],
                permissions: &[ext::permission::FILESYSTEM],
                connections: &[],
                commands: &[],
            },
        }
    }
}

impl Default for DataPreview {
    fn default() -> Self {
        Self::new()
    }
}

impl Extension for DataPreview {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn register(&self, reg: &mut Registry) -> Result<(), Error> {
        reg.translations(&[
            ("en", include_str!("../locales/en.ftl")),
            ("de", include_str!("../locales/de.ftl")),
        ]);
        reg.previewer(Arc::new(DataPreviewer));
        Ok(())
    }
}

#[cfg(not(feature = "boundary"))]
ext::plugin!(|| Arc::new(DataPreview::new()) as Arc<dyn Extension>);
#[cfg(feature = "boundary")]
plugin_sdk::plugin!(
    || Arc::new(DataPreview::new()) as Arc<dyn Extension>,
    protocol_min = 2
);

/// Whether `bytes`, the beginning of a file of `size`, can be that of an
/// encrypted `SQLite` database: whole pages of noise. Of 256 values each
/// comes about as often then; the sum of the squared differences is around
/// 255, and far above 400 for anything with a structure.
fn is_noise(bytes: &[u8], size: Option<u64>) -> bool {
    if bytes.len() < 1024 || size.is_none_or(|size| !size.is_multiple_of(512)) {
        return false;
    }
    let mut counts = [0u32; 256];
    for byte in bytes {
        counts[usize::from(*byte)] += 1;
    }
    let expected = f64::from(u32::try_from(bytes.len()).unwrap_or(u32::MAX)) / 256.0;
    let difference: f64 = counts
        .iter()
        .map(|count| (f64::from(*count) - expected).powi(2) / expected)
        .sum();
    difference < 400.0
}

/// Previews databases as tables.
#[derive(Debug, Default)]
pub struct DataPreviewer;

#[async_trait]
impl Previewer for DataPreviewer {
    fn id(&self) -> ExtId {
        ID
    }

    /// By content. The name decides only where the content says little: a
    /// text can begin with the four letters of Parquet, and an encrypted
    /// database is known by its name alone. Any other `.db`, and there are
    /// many kinds, is not claimed.
    fn score(&self, entry: &Entry, sniff: &[u8]) -> u8 {
        if entry.kind != EntryKind::File {
            return 0;
        }
        let ending = entry.name.rsplit_once('.').map(|(_, ending)| ending);
        let named = |known: &str| ending.is_some_and(|ending| ending.eq_ignore_ascii_case(known));
        let claimed = if sniff.is_empty() {
            // Asked by the name alone.
            PREVIEWS.iter().any(|known| named(known))
        } else if sniff.starts_with(sqlite::MAGIC) {
            true
        } else if sniff.starts_with(columnar::MAGIC) || sniff.starts_with(columnar::ENCRYPTED) {
            // The first page follows at once: its header begins with a
            // number as field 1.
            named("parquet") || sniff.get(4) == Some(&0x15)
        } else {
            !named("parquet")
                && PREVIEWS.iter().any(|known| named(known))
                && is_noise(sniff, entry.size)
        };
        if claimed { SCORE } else { 0 }
    }

    async fn open(
        &self,
        loc: &Location,
        provider: Arc<dyn Provider>,
        cancel: CancelToken,
    ) -> Result<Box<dyn PreviewDoc>, Error> {
        let size = provider.stat(loc).await?.size;
        let head = ext::read_bytes(&*provider, loc, Some(16), &cancel).await?;
        let is_parquet = head.starts_with(columnar::MAGIC) || head.starts_with(columnar::ENCRYPTED);
        if head.is_empty() {
            return guarded(|| Err(DataError::Damaged(t!("preview-data-reason-empty"))));
        } else if !is_parquet && head != sqlite::MAGIC {
            return guarded(|| Err(DataError::NoDatabase));
        }
        let mut doc = None;
        if let Some(path) = local(loc, &*provider) {
            let cancel = cancel.clone();
            let opened = ext::blocking(move || {
                guarded(|| match DataDoc::local(path, is_parquet, &cancel) {
                    // Read through the provider then: a path too long for
                    // SQLite, or a reason in words.
                    Err(DataError::Io(error)) => {
                        tracing::debug!(%error, "data: not opened in place");
                        Ok(None)
                    }
                    result => result,
                })
            });
            doc = opened.await?;
        }
        let mut doc = if let Some(doc) = doc {
            doc
        } else {
            let changing = !is_parquet && is_changing(loc, &*provider, &cancel).await;
            let bytes = ext::read_bytes(&*provider, loc, Some(MAX_BYTES + 1), &cancel).await?;
            ext::blocking(move || guarded(|| DataDoc::whole(bytes, is_parquet, changing, &cancel)))
                .await?
        };
        if let Some(size) = size {
            doc.file_size = size;
        }
        tracing::debug!(
            path = %loc.path.to_string_lossy(),
            tables = doc.names.len(),
            "data: opened"
        );
        Ok(Box::new(doc))
    }
}

/// Whether a file beside the database at `loc` holds changes, as the module
/// `sqlite` finds out itself for a file on this machine. A file system that
/// cannot say whether there is one says nothing.
async fn is_changing(loc: &Location, provider: &dyn Provider, cancel: &CancelToken) -> bool {
    let beside = |ending: &[u8]| {
        let path = [loc.path.as_bytes(), ending].concat();
        Location::new(loc.provider, VPath::from_bytes(path))
    };
    let log = provider.stat(&beside(b"-wal")).await;
    if log.is_ok_and(|log| log.kind == EntryKind::File && log.size.unwrap_or(0) > 0) {
        return true;
    }
    let journal = beside(b"-journal");
    let is_file = provider.stat(&journal).await;
    is_file.is_ok_and(|journal| journal.kind == EntryKind::File)
        && ext::read_bytes(provider, &journal, Some(sqlite::JOURNAL.len()), cancel)
            .await
            .is_ok_and(|start| start == sqlite::JOURNAL)
}

/// The path of a file on this machine.
fn local(loc: &Location, provider: &dyn Provider) -> Option<PathBuf> {
    if loc.provider == ProviderId::LOCAL {
        sys::paths::to_path(&loc.path).ok()
    } else {
        provider.local_path(loc)
    }
}

/// What is open.
enum Kind {
    Sqlite {
        database: Database,
        /// Whether the first entry of the switcher is the list of the
        /// others, because running the first of them was not asked for.
        listed: bool,
    },
    Parquet(Box<Parquet>),
}

/// An opened database.
struct DataDoc {
    kind: Kind,
    /// The entries of the switcher; none in a Parquet file.
    names: Arc<[String]>,
    current: usize,
    table: Arc<Table>,
    file_size: u64,
}

impl DataDoc {
    /// Opens a file on this machine. None where its path is nothing `SQLite`
    /// takes.
    fn local(
        path: PathBuf,
        is_parquet: bool,
        cancel: &CancelToken,
    ) -> Result<Option<Self>, DataError> {
        if is_parquet {
            Self::parquet(Source::File(File::open(path)?), cancel).map(Some)
        } else if let Ok(path) = path.into_os_string().into_string() {
            Self::sqlite(Database::file(&path, cancel)?, cancel).map(Some)
        } else {
            Ok(None)
        }
    }

    /// Opens a file from its bytes. `changing` says that changes of another
    /// program lie beside it.
    fn whole(
        bytes: Vec<u8>,
        is_parquet: bool,
        changing: bool,
        cancel: &CancelToken,
    ) -> Result<Self, DataError> {
        if bytes.len() > MAX_BYTES {
            return Err(DataError::TooLarge("preview-data-reason-remote"));
        }
        let size = bytes.len() as u64;
        let mut doc = if is_parquet {
            Self::parquet(Source::Bytes(bytes.into()), cancel)?
        } else {
            Self::sqlite(Database::memory(bytes, changing, cancel)?, cancel)?
        };
        doc.file_size = size;
        Ok(doc)
    }

    fn parquet(source: Source, cancel: &CancelToken) -> Result<Self, DataError> {
        let mut parquet = Parquet::open(source, cancel)?;
        Ok(Self {
            table: Arc::new(std::mem::take(&mut parquet.table)),
            kind: Kind::Parquet(Box::new(parquet)),
            names: Arc::default(),
            current: 0,
            file_size: 0,
        })
    }

    fn sqlite(mut database: Database, cancel: &CancelToken) -> Result<Self, DataError> {
        // The first table, or where that cannot be shown the next.
        let mut shown = None;
        let mut failed = None;
        for index in 0..database.parts.len() {
            if !database.parts[index].stored {
                continue;
            }
            match database.rows(index, cancel) {
                Ok(table) => {
                    shown = Some((index, table));
                    break;
                }
                Err(DataError::Cancelled) => return Err(DataError::Cancelled),
                Err(error) => {
                    let tried = failed.take().map_or(1, |(tried, _)| tried + 1);
                    failed = Some((tried, error));
                    if tried >= TRIED {
                        break;
                    }
                }
            }
        }
        if let (None, Some((_, error))) = (&shown, failed) {
            return Err(error);
        }
        let mut names: Vec<String> = database
            .parts
            .iter()
            .map(|part| {
                if part.view {
                    t!("preview-data-view", name = part.name.clone())
                } else {
                    part.name.clone()
                }
            })
            .collect();
        let listed = shown.is_none() && !names.is_empty();
        let (current, table) = shown.unwrap_or_else(|| (0, overview(&names)));
        if listed {
            names.insert(0, t!("preview-data-overview"));
        }
        Ok(Self {
            kind: Kind::Sqlite { database, listed },
            names: names.into(),
            current,
            table: Arc::new(table),
            file_size: 0,
        })
    }

    /// Shows another entry of the switcher.
    fn pick(&mut self, index: usize, cancel: &CancelToken) -> Result<(), DataError> {
        if let Kind::Sqlite { database, listed } = &mut self.kind {
            let table = match index.checked_sub(usize::from(*listed)) {
                Some(part) => database.rows(part, cancel)?,
                None => overview(&self.names[1..]),
            };
            self.table = Arc::new(table);
            self.current = index;
        }
        Ok(())
    }

    /// The rows that are shown, in words.
    fn shown_rows(&self) -> String {
        let rows = self.table.rows();
        if self.table.is_cut() {
            t!(
                "preview-data-first-rows",
                count = rows,
                shown = grouped(rows as u64)
            )
        } else {
            count("preview-data-rows", rows as u64)
        }
    }
}

/// The names of views and virtual tables as a table of their own.
fn overview(names: &[String]) -> Table {
    if names.is_empty() {
        return Table::default();
    }
    let mut table = Table::new(vec![t!("preview-data-name")]);
    for name in names {
        table.columns[0].push(name);
    }
    table.rows = names.len();
    table
}

/// Runs `work` on a file from anywhere: a mistake of a reader that ends in a
/// panic counts as damage of the file.
fn guarded<T>(work: impl FnOnce() -> Result<T, DataError>) -> Result<T, Error> {
    std::panic::catch_unwind(AssertUnwindSafe(work))
        .unwrap_or_else(|_| Err(DataError::Damaged(t!("preview-data-reason-structure"))))
        .map_err(|error| match error {
            DataError::Cancelled => Error::Cancelled,
            other => Error::Extension {
                ext: ID,
                source: other.into(),
            },
        })
}

/// A count in groups of three digits: `1,204`.
fn grouped(count: u64) -> String {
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

/// A count with its noun: the message `key` picks the form of it.
fn count(key: &'static str, count: u64) -> String {
    t!(key, count = count, shown = grouped(count))
}

impl PreviewDoc for DataDoc {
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
        let mut rows = Vec::new();
        let mut schema = Vec::new();
        match &self.kind {
            Kind::Sqlite { database, .. } => {
                rows.push((t!("preview-data-kind"), t!("preview-data-sqlite")));
                rows.push((t!("preview-data-tables"), grouped(database.tables as u64)));
                rows.push((t!("preview-data-views"), grouped(database.views as u64)));
                rows.push((t!("preview-data-encoding"), database.encoding.clone()));
            }
            Kind::Parquet(parquet) => {
                rows.push((t!("preview-data-kind"), t!("preview-data-parquet")));
                rows.push((t!("preview-data-columns"), grouped(parquet.columns as u64)));
                rows.push((t!("preview-data-row-count"), grouped(parquet.rows)));
                rows.push((
                    t!("preview-data-row-groups"),
                    grouped(parquet.row_groups as u64),
                ));
                if !parquet.compression.is_empty() {
                    rows.push((
                        t!("preview-data-compression"),
                        parquet.compression.join(", "),
                    ));
                }
                if let Some(reason) = &parquet.hidden.reason {
                    rows.push((
                        t!("preview-data-hidden"),
                        t!(
                            "preview-data-hidden-reason",
                            shown = grouped(parquet.hidden.columns.len() as u64),
                            reason = reason.clone()
                        ),
                    ));
                }
                if let Some(writer) = &parquet.writer {
                    rows.push((t!("preview-data-writer"), writer.clone()));
                }
                schema.clone_from(&parquet.schema);
                let more = parquet.columns - schema.len();
                if more > 0 {
                    schema.push(("…".to_owned(), count("preview-data-more", more as u64)));
                }
            }
        }
        rows.push((t!("preview-data-size"), format_size(self.file_size)));
        let mut sections = vec![InfoSection {
            id: "file",
            title: Text("preview-data-file-info"),
            icon: Icon::Info,
            rows,
        }];
        if !schema.is_empty() {
            sections.push(InfoSection {
                id: "schema",
                title: Text("preview-data-schema"),
                icon: Icon::Info,
                rows: schema,
            });
        }
        sections
    }

    fn status(&self) -> Vec<String> {
        let mut status = match &self.kind {
            Kind::Sqlite { database, .. } => {
                let mut status = vec![
                    "SQLite".to_owned(),
                    count("preview-data-table-count", database.tables as u64),
                ];
                if let Some(name) = self.names.get(self.current) {
                    let mut short: String = name.chars().take(NAME_LENGTH).collect();
                    if short.len() < name.len() {
                        short.push('…');
                    }
                    status.push(short);
                }
                status
            }
            Kind::Parquet(parquet) => vec![
                "Parquet".to_owned(),
                if parquet.columns > table::MAX_COLUMNS {
                    t!(
                        "preview-data-first-columns",
                        shown = grouped(table::MAX_COLUMNS as u64),
                        total = grouped(parquet.columns as u64)
                    )
                } else {
                    count("preview-data-column-count", parquet.columns as u64)
                },
            ],
        };
        // An empty database has no table that could have rows.
        if matches!(self.kind, Kind::Parquet(_)) || !self.names.is_empty() {
            status.push(self.shown_rows());
        }
        status.push(format_size(self.file_size));
        if matches!(&self.kind, Kind::Sqlite { database, .. } if database.changing) {
            status.push(t!("preview-data-pending"));
        }
        status
    }

    fn controls(&self) -> Vec<PreviewControl> {
        if self.names.len() < 2 {
            return Vec::new();
        }
        vec![PreviewControl::Choice {
            id: TABLE,
            label: Text("preview-data-table"),
            names: Arc::clone(&self.names),
            current: self.current,
        }]
    }

    fn set_control(&mut self, id: ControlId, value: ControlValue) -> Result<(), Error> {
        match (id, value) {
            (TABLE, ControlValue::Choice { index, cancel }) if index < self.names.len() => {
                guarded(|| self.pick(index, &cancel))
            }
            (TABLE, _) => Err(Error::Unsupported("no such table")),
            _ => Err(Error::Unsupported("no such control")),
        }
    }
}

#[cfg(test)]
mod tests;
