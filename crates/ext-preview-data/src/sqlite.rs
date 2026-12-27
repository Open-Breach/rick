//! `SQLite`: the list of tables and views, and the first rows of one.
//!
//! The database may come from anywhere and another program may be writing to
//! it. So it is opened read-only and `immutable`: `SQLite` then takes no
//! lock, makes no file beside it and does not look at a `-wal` file. The
//! rest follows what `SQLite` advises for files from strangers
//! (<https://www.sqlite.org/security.html>): the schema is not trusted,
//! lengths and memory are limited, and a query stops when it is cancelled.

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::config::DbConfig;
use rusqlite::limits::Limit;
use rusqlite::types::ValueRef;
use rusqlite::{Connection, ErrorCode, OpenFlags};
use types::CancelToken;

use crate::error::DataError;
use crate::functions;
use crate::table::{MAX_CELL, MAX_MEMORY, MAX_ROWS, Table, format_size};

/// What a database starts with.
pub(crate) const MAGIC: &[u8] = b"SQLite format 3\0";

/// How many tables and views are listed, and how long their names are at
/// most, together.
const MAX_TABLES: usize = 10_000;
const MAX_NAMES: usize = 4 * 1024 * 1024;

/// What `SQLite` may take for sorting, for its caches and for a database
/// held in memory, all previews together.
const MAX_HEAP: usize = 512 * 1024 * 1024;

/// The longest value and row a view may put together. It can carry a photo
/// along that only its size is shown of. Nothing longer than [`MAX_CELL`] is
/// needed for a table, which opens by itself.
const MAX_VIEW: usize = 16 * 1024 * 1024;

/// How many bytes one row may pass over in all, before the token is looked
/// at: the steps of the query that are not of reading its columns, each with
/// the longest value. What needs more steps may have shorter values.
const MAX_ROW: usize = 2 * 1024 * 1024 * 1024;

/// The steps of reading one column of a table, at most.
const COLUMN_STEPS: usize = 24;

/// How many steps of a query run between two looks at the token. A step can
/// be a pass over a long text, so there are few.
const STEPS: i32 = 100;

/// How often a database is read again that looks damaged, and how long
/// after: another program may have been writing just then.
const AGAIN: usize = 2;
const PAUSE: Duration = Duration::from_millis(40);

/// What a `-journal` file starts with once `SQLite` changes the database
/// itself. Before that, and in one that is kept for the next change, zeros
/// stand there.
pub(crate) const JOURNAL: &[u8] = &[0xd9, 0xd5, 0x05, 0xf9, 0x20, 0xa1, 0x63, 0xd7];

/// A table or a view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Part {
    pub(crate) name: String,
    pub(crate) view: bool,
    /// Whether the rows lie in the file as they are. A view and a virtual
    /// table run a query or a module of their own.
    pub(crate) stored: bool,
}

/// Where the database is.
enum Source {
    /// A local file, as a URI. It is opened anew for every table, so that a
    /// file that is only looked at can be deleted on Windows.
    File { uri: String, path: PathBuf },
    /// Its bytes, opened.
    Memory(Connection),
}

/// An opened database.
pub(crate) struct Database {
    source: Source,
    pub(crate) parts: Vec<Part>,
    /// How many tables and views there are, listed or not.
    pub(crate) tables: usize,
    pub(crate) views: usize,
    pub(crate) encoding: String,
    /// Whether another program had changes when it was last read that are
    /// not in the file, or not whole.
    pub(crate) changing: bool,
}

impl Database {
    /// The database in the local file at `path`. `DataError::Io` where
    /// `SQLite` cannot open it.
    pub(crate) fn file(path: &str, cancel: &CancelToken) -> Result<Self, DataError> {
        let source = Source::File {
            uri: uri(path),
            // The files beside it are where the file is, not a link to it.
            path: std::fs::canonicalize(path).unwrap_or_else(|_| path.into()),
        };
        Self::open(source, false, cancel)
    }

    /// The database in `bytes`. `changing` says what [`is_changing`] says of
    /// a file.
    pub(crate) fn memory(
        mut bytes: Vec<u8>,
        changing: bool,
        cancel: &CancelToken,
    ) -> Result<Self, DataError> {
        // One that uses a `-wal` file cannot be opened without; the header
        // says so in two bytes, and here there is none.
        for version in bytes.iter_mut().skip(18).take(2) {
            if *version == 2 {
                *version = 1;
            }
        }
        let mut connection = Connection::open_in_memory().map_err(failed)?;
        limit(&connection).map_err(failed)?;
        connection
            .deserialize_read_exact("main", &bytes[..], bytes.len(), true)
            .map_err(failed)?;
        Self::open(Source::Memory(connection), changing, cancel)
    }

    fn open(source: Source, changing: bool, cancel: &CancelToken) -> Result<Self, DataError> {
        let mut database = Self {
            source,
            parts: Vec::new(),
            tables: 0,
            views: 0,
            encoding: String::new(),
            changing,
        };
        let (parts, tables, views, encoding) = database.run(cancel, list)?;
        database.parts = parts;
        database.tables = tables;
        database.views = views;
        database.encoding = encoding;
        Ok(database)
    }

    /// The first rows of the table or view at `index`.
    pub(crate) fn rows(&mut self, index: usize, cancel: &CancelToken) -> Result<Table, DataError> {
        let Some(part) = self.parts.get(index).cloned() else {
            return Ok(Table::default());
        };
        self.run(cancel, |connection| rows(connection, &part, cancel))
    }

    /// Runs `work` on a connection that stops when `cancel` fires.
    fn run<T>(
        &mut self,
        cancel: &CancelToken,
        work: impl Fn(&Connection) -> Result<T, DataError>,
    ) -> Result<T, DataError> {
        let (uri, path) = match &mut self.source {
            Source::Memory(connection) => {
                watch(connection, cancel).map_err(failed)?;
                return match work(connection) {
                    Err(DataError::Damaged(_)) if self.changing => Err(DataError::Changing),
                    result => result,
                };
            }
            Source::File { uri, path } => (uri, path),
        };
        let mut tries = 0;
        loop {
            let before = is_changing(path);
            let mut connection = connect(uri)?;
            watch(&mut connection, cancel).map_err(failed)?;
            let result = work(&connection);
            let changing = before || is_changing(path);
            match result {
                Err(DataError::Damaged(_) | DataError::NoDatabase)
                    if tries < AGAIN && !cancel.is_cancelled() =>
                {
                    tries += 1;
                    std::thread::sleep(PAUSE);
                }
                Err(DataError::Damaged(_)) if changing => return Err(DataError::Changing),
                Err(error) => return Err(error),
                Ok(result) => {
                    self.changing = changing;
                    return Ok(result);
                }
            }
        }
    }
}

/// Whether a file beside the database at `path` holds changes: those that
/// are not in it yet, or what was there before a change that is not whole.
fn is_changing(path: &Path) -> bool {
    let beside = |ending: &str| {
        let mut beside = path.as_os_str().to_owned();
        beside.push(ending);
        let size = std::fs::metadata(&beside)
            .ok()
            .filter(std::fs::Metadata::is_file)
            .map_or(0, |data| data.len());
        (beside, size)
    };
    let (_, log) = beside("-wal");
    let (journal, size) = beside("-journal");
    let mut start = [0; JOURNAL.len()];
    log > 0
        || size > 0
            && File::open(journal).is_ok_and(|mut file| file.read_exact(&mut start).is_ok())
            && start == JOURNAL
}

/// The path as the URI that opens it read-only and without a lock. Whatever
/// could mean something in a URI is escaped: a `?` or `#`, a `%`, and the
/// backslashes of Windows.
fn uri(path: &str) -> String {
    // After `file:`, two slashes would begin a host name.
    let mut uri = String::from(if path.starts_with('/') {
        "file://"
    } else {
        "file:"
    });
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || b"/:._-~".contains(&byte) {
            uri.push(char::from(byte));
        } else {
            uri.push('%');
            for half in [byte >> 4, byte & 15] {
                uri.push(char::from(b"0123456789ABCDEF"[usize::from(half)]));
            }
        }
    }
    uri.push_str("?mode=ro&immutable=1");
    uri
}

fn connect(uri: &str) -> Result<Connection, DataError> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY
        | OpenFlags::SQLITE_OPEN_URI
        | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let connection = Connection::open_with_flags(uri, flags)
        .map_err(|error| DataError::Io(std::io::Error::other(error)))?;
    limit(&connection).map_err(failed)?;
    Ok(connection)
}

/// Lets nothing on `connection` go on for long once `cancel` fires, and sets
/// its limit of lengths back, which [`rows`] changes.
fn watch(connection: &mut Connection, cancel: &CancelToken) -> rusqlite::Result<()> {
    let token = cancel.clone();
    connection.progress_handler(STEPS, Some(move || token.is_cancelled()))?;
    set_length(connection, MAX_CELL)?;
    let helper = Connection::open_in_memory()?;
    limit(&helper)?;
    set_length(&helper, MAX_VIEW)?;
    functions::replace(connection, helper, cancel)
}

/// Limits the length of a value, and of a row put together.
fn set_length(connection: &Connection, most: usize) -> rusqlite::Result<()> {
    let most = i32::try_from(most).unwrap_or(i32::MAX);
    connection.set_limit(Limit::SQLITE_LIMIT_LENGTH, most)?;
    Ok(())
}

/// What a database from anywhere may do and take.
fn limit(connection: &Connection) -> rusqlite::Result<()> {
    connection.set_db_config(DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA, false)?;
    connection.set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true)?;
    for (what, most) in [
        (Limit::SQLITE_LIMIT_LIKE_PATTERN_LENGTH, 1000),
        (Limit::SQLITE_LIMIT_VDBE_OP, 1_000_000),
        (Limit::SQLITE_LIMIT_ATTACHED, 0),
        (Limit::SQLITE_LIMIT_WORKER_THREADS, 0),
    ] {
        connection.set_limit(what, most)?;
    }
    // Sorts in memory, where the limit counts, and not in a file.
    connection.execute_batch(&format!(
        "PRAGMA hard_heap_limit = {MAX_HEAP}; PRAGMA temp_store = MEMORY; PRAGMA cell_size_check = ON;"
    ))
}

/// The tables and views as they were made, without those `SQLite` keeps for
/// itself, how many there are of each, and the encoding of the texts.
fn list(connection: &Connection) -> Result<(Vec<Part>, usize, usize, String), DataError> {
    let mut statement = connection
        .prepare(
            r"SELECT type = 'view', name, rootpage FROM sqlite_schema
            WHERE type IN ('table', 'view') AND name NOT LIKE 'sqlite\_%' ESCAPE '\'",
        )
        .map_err(failed)?;
    let mut rows = statement.query([]).map_err(failed)?;
    let (mut parts, mut names) = (Vec::new(), 0);
    let mut counts = [0; 2];
    while let Some(row) = rows.next().map_err(failed)? {
        let view: bool = row.get(0).map_err(failed)?;
        let name = match row.get_ref(1).map_err(failed)? {
            ValueRef::Text(name) => String::from_utf8_lossy(name).into_owned(),
            _ => continue,
        };
        // A virtual table has no page of its own.
        let stored = !view && row.get(2).is_ok_and(|page: i64| page > 0);
        counts[usize::from(view)] += 1;
        names += name.len();
        if parts.len() < MAX_TABLES && names <= MAX_NAMES {
            parts.push(Part { name, view, stored });
        }
    }
    let encoding = connection
        .query_row("PRAGMA encoding", [], |row| row.get(0))
        .map_err(failed)?;
    let [tables, views] = counts;
    Ok((parts, tables, views, encoding))
}

/// The names of the `count` columns of a table or view.
fn header(connection: &Connection, name: &str, count: usize) -> Result<Vec<String>, DataError> {
    let mut statement = connection
        .prepare("SELECT name FROM pragma_table_xinfo(?1) WHERE hidden <> 1")
        .map_err(failed)?;
    let mut names = statement.query([name]).map_err(failed)?;
    let mut header = Vec::with_capacity(count);
    while let Some(row) = names.next().map_err(failed)? {
        header.push(match row.get_ref(0).map_err(failed)? {
            ValueRef::Text(name) => String::from_utf8_lossy(name).into_owned(),
            _ => String::new(),
        });
    }
    header.resize(count, String::new());
    Ok(header)
}

/// How many steps `query` consists of.
fn steps(connection: &Connection, query: &str) -> rusqlite::Result<usize> {
    let mut statement = connection.prepare(&format!("EXPLAIN {query}"))?;
    let mut rows = statement.query([])?;
    let mut steps = 0;
    while rows.next()?.is_some() {
        steps += 1;
    }
    Ok(steps)
}

/// The first rows of the table or view `part`.
fn rows(connection: &Connection, part: &Part, cancel: &CancelToken) -> Result<Table, DataError> {
    let name = &part.name;
    // With `main` before it, it is not taken for `shown` below, whatever
    // its name.
    let table = format!("main.\"{}\"", name.replace('"', "\"\""));
    let count = connection
        .prepare(&format!("SELECT * FROM {table}"))
        .map_err(failed)?
        .column_count();
    let header = header(connection, name, count)?;
    // Only the length is read of a blob, and of a text too long to show, so
    // a table of photos costs no more than one of numbers. The length comes
    // as a blob, which no other value does. The columns get names of their
    // own, since those of the file may be no Unicode.
    let list = |column: &dyn Fn(usize) -> String| -> String {
        (0..count).map(column).collect::<Vec<_>>().join(", ")
    };
    let names = list(&|index| format!("c{index}"));
    let cells = list(&|index| {
        format!(
            "CASE typeof(c{index}) WHEN 'blob' THEN CAST(octet_length(c{index}) AS BLOB) \
             WHEN 'text' THEN CASE WHEN octet_length(c{index}) > {MAX_CELL} \
             THEN CAST(octet_length(c{index}) AS BLOB) ELSE c{index} END ELSE c{index} END"
        )
    });
    let query = format!(
        "WITH shown({names}) AS (SELECT * FROM {table}) SELECT {cells} FROM shown LIMIT {}",
        MAX_ROWS + 1
    );
    let steps = steps(connection, &query).map_err(failed)?;
    let long = MAX_ROW / steps.saturating_sub(count * COLUMN_STEPS).max(1);
    let most = if part.stored { MAX_CELL } else { MAX_VIEW };
    let mut statement = connection.prepare(&query).map_err(failed)?;
    set_length(connection, long.min(most)).map_err(failed)?;
    let mut table = Table::new(header);
    let mut rows = statement.query([]).map_err(failed)?;
    let mut memory = 0;
    'rows: while let Some(row) = rows.next().map_err(failed)? {
        if cancel.is_cancelled() {
            return Err(DataError::Cancelled);
        }
        if table.rows == MAX_ROWS {
            table.cut = true;
            break;
        }
        for (index, column) in table.columns.iter_mut().enumerate() {
            let before = column.memory();
            match row.get_ref(index).map_err(failed)? {
                ValueRef::Null => column.push("NULL"),
                ValueRef::Integer(value) => column.push(&value.to_string()),
                ValueRef::Real(value) => column.push(&format!("{value:?}")),
                ValueRef::Text(text) => column.push(&String::from_utf8_lossy(text)),
                ValueRef::Blob(size) => column.push(&format_size(length(size))),
            }
            memory += column.memory() - before;
            if memory > MAX_MEMORY {
                table.cut = true;
                break 'rows;
            }
        }
        table.rows += 1;
    }
    for column in &mut table.columns {
        column.truncate(table.rows);
    }
    Ok(table)
}

/// The number in digits in `text`, in the encoding of the database.
fn length(text: &[u8]) -> u64 {
    text.iter()
        .filter(|byte| byte.is_ascii_digit())
        .fold(0, |length: u64, digit| {
            length
                .saturating_mul(10)
                .saturating_add(u64::from(digit - b'0'))
        })
}

/// What an error of `SQLite` means for the preview.
fn failed(error: rusqlite::Error) -> DataError {
    let (code, message) = match error {
        rusqlite::Error::SqliteFailure(error, message) => {
            let message = message.unwrap_or_else(|| error.to_string());
            (error.code, message)
        }
        rusqlite::Error::SqlInputError { error, msg, .. } => (error.code, msg),
        other => return DataError::damaged(other),
    };
    match code {
        // Only the token interrupts.
        ErrorCode::OperationInterrupted => DataError::Cancelled,
        ErrorCode::NotADatabase => DataError::NoDatabase,
        ErrorCode::DatabaseCorrupt | ErrorCode::SystemIoFailure => DataError::damaged(message),
        ErrorCode::OutOfMemory => DataError::TooLarge("preview-data-reason-memory"),
        ErrorCode::TooBig => DataError::TooLarge("preview-data-reason-value"),
        _ => DataError::NotShown(message),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_is_escaped_in_the_uri() {
        for (path, wanted) in [
            ("/a/b.db", "file:///a/b.db"),
            ("/a b/50%?#&=.db", "file:///a%20b/50%25%3F%23%26%3D.db"),
            ("//twice/ü.db", "file:////twice/%C3%BC.db"),
            (r"C:\x\y.db", "file:C:%5Cx%5Cy.db"),
            (r"\\host\share\y.db", "file:%5C%5Chost%5Cshare%5Cy.db"),
        ] {
            assert_eq!(uri(path), format!("{wanted}?mode=ro&immutable=1"));
        }
    }

    #[test]
    fn a_length_is_read_in_every_encoding() {
        assert_eq!(length(b"1204"), 1204);
        assert_eq!(length(b"1\x002\x000\x004\x00"), 1204);
    }
}
