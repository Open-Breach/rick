use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};

use parquet::data_type::{ByteArrayType, Int32Type};
use parquet::file::properties::WriterProperties;
use parquet::file::writer::SerializedFileWriter;
use parquet::schema::parser::parse_message_type;
use rusqlite::Connection;
use types::{Attrs, EntryId};

use super::*;

/// The types of columns Parquet has, each with a missing value; and lists,
/// maps and groups in each other. Written by Arrow's C++ library, packed
/// with Snappy, and with Zstandard in pages of version 2.
const TYPES: &[u8] = include_bytes!("../tests/fixtures/types.parquet");
const NESTED: &[u8] = include_bytes!("../tests/fixtures/nested.parquet");

fn entry(name: &str, size: usize) -> Entry {
    Entry {
        id: EntryId::new(ProviderId("t"), 1),
        name: name.to_owned(),
        path: format!("/{name}").into(),
        kind: EntryKind::File,
        size: Some(size as u64),
        created: None,
        modified: None,
        accessed: None,
        attrs: Attrs::empty(),
        mime: None,
    }
}

/// Puts the plugin's own texts in, as loading it does.
fn texts() {
    Registry::new()
        .load(&DataPreview::new())
        .unwrap_or_else(|e| panic!("{e}"));
}

/// A directory of its own, gone at the end of the test.
fn directory() -> tempfile::TempDir {
    tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"))
}

/// A database made of these statements.
fn database(path: &Path, sql: &str) -> Connection {
    let connection = Connection::open(path).unwrap_or_else(|e| panic!("{e}"));
    connection
        .execute_batch(sql)
        .unwrap_or_else(|e| panic!("{e}"));
    connection
}

/// The bytes of a database made of these statements.
fn bytes(sql: &str) -> Vec<u8> {
    let dir = directory();
    let path = dir.path().join("made.db");
    drop(database(&path, sql));
    std::fs::read(path).unwrap_or_else(|e| panic!("{e}"))
}

fn open_local(path: &Path, cancel: &CancelToken) -> Result<Box<dyn PreviewDoc>, Error> {
    texts();
    let fake = platform::Fake::new().unwrap_or_else(|e| panic!("{e}"));
    let provider: Arc<dyn Provider> = Arc::new(vfs_local::LocalProvider::new(Arc::new(fake)));
    let loc = Location::new(ProviderId::LOCAL, platform::paths::from_path(path));
    runtime::block_on(DataPreviewer.open(&loc, provider, cancel.clone()))
}

fn opened(path: &Path) -> Box<dyn PreviewDoc> {
    open_local(path, &CancelToken::new()).unwrap_or_else(|e| panic!("{e}"))
}

fn whole(bytes: &[u8]) -> DataDoc {
    texts();
    let is_parquet = bytes.starts_with(columnar::MAGIC);
    DataDoc::whole(bytes.to_vec(), is_parquet, false, &CancelToken::new())
        .unwrap_or_else(|e| panic!("{e}"))
}

/// Why a file made of these bytes is not shown.
fn refused(bytes: &[u8]) -> String {
    let dir = directory();
    let path = dir.path().join("file");
    std::fs::write(&path, bytes).unwrap_or_else(|e| panic!("{e}"));
    reason(open_local(&path, &CancelToken::new()).map(|_| ()))
}

fn reason(result: Result<(), Error>) -> String {
    match result {
        Err(Error::Extension { source, .. }) => source.to_string(),
        other => panic!("{other:?}"),
    }
}

fn grid(doc: &dyn PreviewDoc) -> Arc<dyn Grid> {
    match doc.content() {
        Some(Content::Grid(grid)) => grid,
        _ => panic!("no table"),
    }
}

/// The shown table: the header and the rows.
fn shown(doc: &dyn PreviewDoc) -> Vec<Vec<String>> {
    let grid = grid(doc);
    let mut rows = vec![grid.header().to_vec()];
    rows.extend(grid.cells(0..grid.rows()));
    rows
}

fn names(doc: &dyn PreviewDoc) -> Vec<String> {
    match doc.controls().as_slice() {
        [PreviewControl::Choice { names, .. }] => names.to_vec(),
        [] => Vec::new(),
        other => panic!("{other:?}"),
    }
}

fn pick(doc: &mut dyn PreviewDoc, index: usize, cancel: &CancelToken) -> Result<(), Error> {
    let cancel = cancel.clone();
    doc.set_control(TABLE, ControlValue::Choice { index, cancel })
}

fn info(doc: &dyn PreviewDoc) -> BTreeMap<String, String> {
    let sections = doc.sections().into_iter();
    sections.flat_map(|section| section.rows).collect()
}

/// The names, sizes and dates of the files in a directory.
fn listing(dir: &Path) -> Vec<(String, u64, SystemTime)> {
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("{e}"))
        .map(|file| {
            let file = file.unwrap_or_else(|e| panic!("{e}"));
            let data = file.metadata().unwrap_or_else(|e| panic!("{e}"));
            let modified = data.modified().unwrap_or_else(|e| panic!("{e}"));
            let name = file.file_name().to_string_lossy().into_owned();
            (name, data.len(), modified)
        })
        .collect();
    files.sort();
    files
}

/// Random numbers that are the same every time.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, end: usize) -> usize {
        usize::try_from(self.next() >> 1).unwrap_or(0) % end
    }

    fn byte(&mut self) -> u8 {
        self.next().to_le_bytes()[3]
    }
}

const SHOP: &str = r#"
CREATE TABLE customers(id INTEGER PRIMARY KEY, name TEXT, credit REAL, photo BLOB);
INSERT INTO customers VALUES (1,'Mara',1.5,x'00ff'),(2,'',NULL,zeroblob(2048)),(3,NULL,-0.1,x'');
CREATE TABLE "order ""s"" [x]"("the ""no""" INTEGER, "select" TEXT) ;
INSERT INTO "order ""s"" [x]" VALUES (7,'grün'),(8,'two
lines');
CREATE TABLE codes(code TEXT PRIMARY KEY, n) WITHOUT ROWID;
INSERT INTO codes VALUES ('b',2),('a',x'01');
CREATE VIEW rich AS SELECT name, credit FROM customers WHERE credit > 1;
"#;

#[test]
fn a_database_shows_each_table_and_view_and_leaves_the_folder_alone() {
    let dir = directory();
    let path = dir.path().join("shop.db");
    drop(database(&path, SHOP));
    let before = listing(dir.path());
    let mut doc = opened(&path);
    assert_eq!(
        names(&*doc),
        ["customers", "order \"s\" [x]", "codes", "rich (view)"]
    );
    assert_eq!(
        shown(&*doc),
        [
            vec!["id", "name", "credit", "photo"],
            vec!["1", "Mara", "1.5", "2 B"],
            vec!["2", "", "NULL", "2.0 KiB"],
            vec!["3", "NULL", "-0.1", "0 B"],
        ]
    );
    let size = format_size(before[0].1);
    assert_eq!(
        doc.status(),
        ["SQLite", "3 tables", "customers", "3 rows", &size]
    );
    let cancel = CancelToken::new();
    for (index, rows) in [
        (
            1,
            vec![
                vec!["the \"no\"", "select"],
                vec!["7", "grün"],
                vec!["8", "two\nlines"],
            ],
        ),
        (2, vec![vec!["code", "n"], vec!["a", "1 B"], vec!["b", "2"]]),
        (3, vec![vec!["name", "credit"], vec!["Mara", "1.5"]]),
    ] {
        pick(&mut *doc, index, &cancel).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(shown(&*doc), rows);
    }
    assert_eq!(doc.status()[2], "rich (view)");
    let info = info(&*doc);
    assert_eq!((&*info["Tables"], &*info["Views"]), ("3", "1"));
    assert_eq!(info["Text encoding"], "UTF-8");
    assert!(pick(&mut *doc, 4, &cancel).is_err());
    assert_eq!(listing(dir.path()), before);
}

#[test]
fn a_long_table_shows_its_first_rows() {
    let count = |n: usize| {
        format!(
            "CREATE TABLE t(n); WITH RECURSIVE c(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM c \
             WHERE n<{n}) INSERT INTO t SELECT n FROM c;"
        )
    };
    let doc = whole(&bytes(&count(10_000)));
    assert_eq!(doc.status()[3], "10,000 rows");
    let doc = whole(&bytes(&count(10_001)));
    assert_eq!(doc.status()[3], "first 10,000 rows");
    assert_eq!(shown(&doc).last(), Some(&vec!["10000".to_owned()]));
}

#[test]
fn odd_names_of_files_open_in_place() {
    let dir = directory();
    let mut odd = vec![
        "50%25 a?b#c&d=e;.db",
        "file:x?mode=rwc.db",
        "ü 'q' \"z\".sqlite",
    ];
    // Not allowed on Windows.
    if std::path::MAIN_SEPARATOR == '\\' {
        odd = vec!["50%25 a#c&d=e;.db", "ü 'q'.sqlite"];
    }
    for name in odd {
        let path = dir.path().join(name);
        std::fs::write(&path, bytes(SHOP)).unwrap_or_else(|e| panic!("{e}"));
        texts();
        let doc = DataDoc::local(path.clone(), false, &CancelToken::new())
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(doc.is_some(), "{name}");
        assert_eq!(names(&*opened(&path)).len(), 4, "{name}");
    }
}

#[test]
fn a_path_sqlite_cannot_open_is_read_through_the_provider() {
    let dir = directory();
    let mut path = dir.path().to_path_buf();
    for _ in 0..8 {
        path.push("a".repeat(100));
    }
    // Windows may not make paths that long.
    if std::fs::create_dir_all(&path).is_err() {
        return;
    }
    path.push("deep.db");
    if std::fs::write(&path, bytes(SHOP)).is_ok() {
        assert_eq!(names(&*opened(&path)).len(), 4);
    }
}

#[test]
fn a_database_that_is_written_to_is_read_and_not_locked() {
    let dir = directory();
    let path = dir.path().join("busy.db");
    let writer = database(&path, SHOP);
    let run = |sql: &str| {
        writer
            .execute_batch(sql)
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
    };
    // The strongest lock there is.
    run("BEGIN EXCLUSIVE; INSERT INTO customers VALUES (4,'Jon',2,NULL);");
    let doc = opened(&path);
    assert_eq!(grid(&*doc).rows(), 3);
    run("COMMIT;");
    let doc = opened(&path);
    assert_eq!(grid(&*doc).rows(), 4);
    run("INSERT INTO customers VALUES (5,'Ada',2,NULL);");
    drop(doc);

    // Changes in a log of their own.
    run("PRAGMA journal_mode = WAL; INSERT INTO customers VALUES (6,'Eve',2,NULL);");
    let before = listing(dir.path());
    assert_eq!(before.len(), 3, "{before:?}");
    let doc = opened(&path);
    assert_eq!(grid(&*doc).rows(), 5);
    assert_eq!(
        doc.status().last().map(String::as_str),
        Some("recent changes may be missing")
    );
    run("INSERT INTO customers VALUES (7,'Kim',2,NULL); PRAGMA wal_checkpoint(TRUNCATE);");
    let doc = opened(&path);
    assert_eq!(grid(&*doc).rows(), 7);
    assert_ne!(
        doc.status().last().map(String::as_str),
        Some("recent changes may be missing")
    );
    let files = |list: Vec<(String, u64, SystemTime)>| -> Vec<String> {
        list.into_iter().map(|(name, ..)| name).collect()
    };
    assert_eq!(files(listing(dir.path())), files(before));
    // The same from its bytes alone, as from an archive.
    let doc = whole(&std::fs::read(&path).unwrap_or_else(|e| panic!("{e}")));
    assert_eq!(grid(&doc).rows(), 7);
}

#[test]
fn a_database_in_the_middle_of_a_large_change_says_so() {
    let dir = directory();
    let path = dir.path().join("spill.db");
    let writer = database(
        &path,
        "CREATE TABLE t(a); WITH RECURSIVE c(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM c \
         WHERE n<2000) INSERT INTO t SELECT printf('%d%.*c', n, 300, 'x') FROM c;
         CREATE TABLE last(a);",
    );
    let run = |sql: &str| {
        writer
            .execute_batch(sql)
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
    };
    let mut before = opened(&path);
    // A journal is begun before the file itself is touched.
    run("PRAGMA cache_size = 5; BEGIN; INSERT INTO last VALUES (1);");
    assert_eq!(opened(&path).status().len(), 5);
    // Half of the change is in the file, since it does not fit in memory.
    run("DELETE FROM t WHERE rowid % 20;");
    let message = "another program is changing this database, or was stopped while it did; \
                   try again later";
    let cancel = CancelToken::new();
    assert_eq!(reason(pick(&mut *before, 0, &cancel)), message);
    // The other table is whole, and may still not be what it will be.
    let last = |doc: &dyn PreviewDoc| doc.status().last().cloned();
    let missing = Some("recent changes may be missing".to_owned());
    pick(&mut *before, 1, &cancel).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(last(&*before), missing);
    let doc = opened(&path);
    assert_eq!(
        (doc.status()[2].as_str(), last(&*doc)),
        ("last", missing.clone())
    );
    // From its bytes with a journal beside them, and without one.
    let read = std::fs::read(&path).unwrap_or_else(|e| panic!("{e}"));
    let result = |changing| {
        let mut doc = DataDoc::whole(read.clone(), false, changing, &cancel)
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(last(&doc) == missing, changing);
        reason(pick(&mut doc, 0, &cancel))
    };
    assert_eq!(result(true), message);
    assert!(result(false).starts_with("the file is damaged"));
    // One that is kept for the next change says nothing.
    run("ROLLBACK; PRAGMA journal_mode = PERSIST; INSERT INTO last VALUES (2);");
    assert_eq!(listing(dir.path()).len(), 2);
    let doc = opened(&path);
    assert_eq!(grid(&*doc).rows(), 2000);
    assert_ne!(last(&*doc), missing);
}

#[test]
fn a_database_can_be_read_while_another_thread_writes() {
    let dir = directory();
    let path = dir.path().join("busy.db");
    let writer = database(&path, SHOP);
    let stop = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let stop = &stop;
        scope.spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                writer
                    .execute_batch(
                        "INSERT INTO customers(name, photo) VALUES ('x', randomblob(3000));
                         DELETE FROM customers WHERE id > 40;",
                    )
                    .unwrap_or_else(|e| panic!("{e}"));
            }
        });
        for _ in 0..20 {
            // Pages of two states can lie side by side: then it may be
            // refused, but in words.
            match open_local(&path, &CancelToken::new()) {
                Ok(doc) => assert_eq!(names(&*doc).len(), 4),
                Err(Error::Extension { .. }) => {}
                Err(other) => panic!("{other}"),
            }
        }
        stop.store(true, Ordering::Relaxed);
    });
}

#[test]
fn a_view_that_never_ends_stops_when_it_is_cancelled() {
    let endless = "CREATE TABLE t(a); INSERT INTO t VALUES (1);
        CREATE VIEW slow AS WITH RECURSIVE c(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM c)
            SELECT sum(n) FROM c;
        CREATE VIEW wide AS WITH RECURSIVE c(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM c)
            SELECT n FROM c ORDER BY -n;";
    // Opening the database runs neither.
    let mut doc = whole(&bytes(endless));
    assert_eq!(names(&doc), ["t", "slow (view)", "wide (view)"]);
    let cancel = CancelToken::new();
    let started = Instant::now();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(Duration::from_millis(200));
            cancel.cancel();
        });
        let result = pick(&mut doc, 1, &cancel);
        assert!(matches!(result, Err(Error::Cancelled)), "{result:?}");
    });
    assert!(started.elapsed() < Duration::from_secs(5));
    // Still on the table, and still working.
    assert_eq!(doc.status()[2], "t");
    let cancel = CancelToken::new();
    pick(&mut doc, 0, &cancel).unwrap_or_else(|e| panic!("{e}"));
}

#[test]
fn columns_worked_out_from_long_texts_stop_when_it_is_cancelled() {
    let columns = |count: usize, column: &dyn Fn(usize) -> String| {
        let columns: Vec<_> = (0..count)
            .map(|index| format!("c{index} AS ({})", column(index)))
            .collect();
        columns.join(", ")
    };
    for (long, columns) in [
        // Each letter of one text is looked for in all of the other.
        (
            13_000,
            columns(40, &|index| format!("trim(a, substr(b, {index}))")),
        ),
        (
            300_000,
            columns(40, &|index| format!("instr(a, substr(b, {index}))")),
        ),
        // Many, of which each passes over the text once.
        (1_000_000, columns(1900, &|_| "length(upper(a))".to_owned())),
    ] {
        // Added by hand, since making the row works them out as well.
        let made = bytes(&format!(
            "CREATE TABLE t(a, b);
             INSERT INTO t VALUES (printf('%.*c', {long}, 'x'), printf('%.*c', {long}, 'y') || 'x');
             PRAGMA writable_schema = ON;
             UPDATE sqlite_schema SET sql = 'CREATE TABLE t(a, b, {columns})';"
        ));
        let cancel = CancelToken::new();
        let started = Instant::now();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(100));
                cancel.cancel();
            });
            let _ = DataDoc::whole(made, false, false, &cancel);
        });
        let taken = started.elapsed();
        assert!(taken < Duration::from_secs(5), "{long}: {taken:?}");
    }
}

#[test]
fn a_table_may_have_any_name() {
    for name in ["shown", "SHOWN", "json_each", "pragma_table_info", "main"] {
        let mut doc = whole(&bytes(&format!(
            "CREATE TABLE {name}(a); INSERT INTO {name} VALUES (1);
             CREATE VIEW v AS SELECT a + 1 AS b FROM main.{name};"
        )));
        assert_eq!(shown(&doc), [["a"], ["1"]], "{name}");
        pick(&mut doc, 1, &CancelToken::new()).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(shown(&doc), [["b"], ["2"]], "{name}");
    }
}

#[test]
fn a_view_can_carry_long_values_along() {
    let mut doc = whole(&bytes(
        "CREATE TABLE photos(id INTEGER PRIMARY KEY, title, photo);
         INSERT INTO photos VALUES (1, 'b', zeroblob(3000000)), (2, 'a', x'00');
         CREATE VIEW sorted AS SELECT * FROM photos ORDER BY title;
         CREATE VIEW first AS SELECT * FROM photos ORDER BY title DESC LIMIT 1;
         CREATE VIEW each AS SELECT DISTINCT * FROM photos;
         CREATE VIEW huge AS SELECT zeroblob(3000000) || zeroblob(17000000) AS z;",
    ));
    let big = ["1", "b", "2.9 MiB"];
    for (index, rows) in [(1, [["2", "a", "1 B"], big].to_vec()), (2, [big].to_vec())] {
        pick(&mut doc, index, &CancelToken::new()).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(shown(&doc)[1..], rows);
    }
    pick(&mut doc, 3, &CancelToken::new()).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(doc.table.rows(), 2);
    assert_eq!(
        reason(pick(&mut doc, 4, &CancelToken::new())),
        "this is too large to preview (one of its values is too long)"
    );
}

#[test]
fn a_hostile_schema_costs_no_more_than_an_error() {
    let nested: String = (1..40)
        .map(|level| {
            let before = level - 1;
            format!("CREATE VIEW v{level} AS SELECT x.a FROM v{before} x, v{before} y;")
        })
        .collect::<Vec<_>>()
        .concat();
    let sql = format!(
        "CREATE TABLE t(a); INSERT INTO t VALUES (1);
        CREATE VIEW big AS SELECT zeroblob(1000000000) AS z;
        CREATE VIEW text AS SELECT printf('%.*c', 900000000, 'x') AS z;
        CREATE VIEW grows AS WITH RECURSIVE c(n, s) AS (SELECT 1, 'x' UNION ALL
            SELECT n+1, s||s FROM c) SELECT s FROM c;
        CREATE VIEW loads AS SELECT load_extension('/tmp/evil.so');
        CREATE VIEW deep AS SELECT {open}1{close} AS a, {long} AS b;
        CREATE VIEW gone AS SELECT * FROM nowhere;
        CREATE VIEW itself AS SELECT * FROM itself;
        CREATE VIEW reads AS SELECT readfile('/etc/passwd');
        CREATE VIEW v0 AS SELECT a FROM t; {nested}",
        open = "(".repeat(90),
        close = ")".repeat(90),
        long = "1+".repeat(900) + "1",
    );
    let dir = directory();
    let path = dir.path().join("hostile.db");
    drop(database(&path, &sql));
    let mut doc = opened(&path);
    let list = names(&*doc);
    for (index, name) in list.iter().enumerate().skip(1) {
        // Two views deep in the others: the rest is the same but longer.
        if name.starts_with('v') && name != "v3 (view)" && name != "v39 (view)" {
            continue;
        }
        let cancel = CancelToken::new();
        let started = Instant::now();
        let result = std::thread::scope(|scope| {
            scope.spawn(|| {
                while started.elapsed() < Duration::from_secs(2) && !cancel.is_cancelled() {
                    std::thread::sleep(Duration::from_millis(10));
                }
                cancel.cancel();
            });
            let result = pick(&mut *doc, index, &cancel);
            cancel.cancel();
            result
        });
        let fine = ["v3 (view)", "deep (view)"].contains(&name.as_str());
        assert_eq!(result.is_ok(), fine, "{name}: {result:?}");
        assert!(started.elapsed() < Duration::from_secs(10), "{name}");
    }
}

#[test]
fn a_table_as_wide_as_they_get_is_shown() {
    let names: Vec<_> = (0..2000).map(|column| format!("column{column}")).collect();
    let doc = whole(&bytes(&format!(
        "CREATE TABLE t({}); INSERT INTO t(column1999) VALUES ('last');",
        names.join(", ")
    )));
    let rows = shown(&doc);
    assert_eq!(rows[0], names);
    assert_eq!(rows[1][1998..], ["NULL", "last"]);
}

#[test]
fn a_value_too_long_shows_its_size() {
    let doc = whole(&bytes(
        "CREATE TABLE t(a, b); INSERT INTO t VALUES (printf('%.*c', 3000000, 'x'), zeroblob(5000000)),
         (printf('%.*c', 1048576, 'y'), 1);",
    ));
    let rows = shown(&doc);
    assert_eq!(rows[1], ["2.9 MiB", "4.8 MiB"]);
    assert_eq!(rows[2][0].len(), 1_048_576);
}

#[test]
fn a_table_of_long_texts_shows_the_rows_that_fit() {
    let doc = whole(&bytes(
        "PRAGMA page_size = 65536; CREATE TABLE t(a); WITH RECURSIVE c(n) AS (SELECT 1 UNION ALL
         SELECT n+1 FROM c WHERE n<120) INSERT INTO t SELECT printf('%.*c', 1000000, 'x') FROM c;",
    ));
    assert_eq!(doc.status()[3], "120 rows");
    // Three times over it is more than there may be.
    let mut doc = whole(&bytes(
        "PRAGMA page_size = 65536; CREATE TABLE t(a); WITH RECURSIVE c(n) AS (SELECT 1 UNION ALL
         SELECT n+1 FROM c WHERE n<100) INSERT INTO t SELECT printf('%.*c', 1000000, 'x') FROM c;
         CREATE VIEW v AS SELECT x.a, y.a AS b, z.a AS c FROM t x, (SELECT a FROM t LIMIT 1) y,
         (SELECT a FROM t LIMIT 1) z;",
    ));
    pick(&mut doc, 1, &CancelToken::new()).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(doc.status()[3], "first 89 rows");
    assert!(doc.table.memory() <= table::MAX_MEMORY);
}

#[test]
fn a_database_without_tables_lists_its_views_and_runs_none() {
    let mut doc = whole(&bytes(
        "CREATE VIEW slow AS WITH RECURSIVE c(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM c)
            SELECT sum(n) FROM c;
         CREATE VIEW one AS SELECT 1 AS a;",
    ));
    assert_eq!(names(&doc), ["Overview", "slow (view)", "one (view)"]);
    let overview = [["Name"], ["slow (view)"], ["one (view)"]];
    assert_eq!(shown(&doc), overview);
    let cancel = CancelToken::new();
    pick(&mut doc, 2, &cancel).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(shown(&doc), [["a"], ["1"]]);
    pick(&mut doc, 0, &cancel).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(shown(&doc), overview);

    let doc = whole(&bytes("CREATE TABLE t(a); DROP TABLE t;"));
    assert_eq!(names(&doc), Vec::<String>::new());
    assert_eq!(doc.status()[..2], ["SQLite", "0 tables"]);
    assert_eq!(doc.status().len(), 3);
    assert_eq!(grid(&doc).rows(), 0);
}

#[test]
fn a_table_of_another_program_does_not_hide_the_others() {
    // A module this SQLite does not have, and a table that names a function
    // it does not know: the schema is written by hand, as no SQL makes it.
    let mut made = bytes(
        "CREATE TABLE a(x); CREATE TABLE plain(x); INSERT INTO plain VALUES (1);
         PRAGMA writable_schema = ON;
         INSERT INTO sqlite_schema VALUES ('table','far','far',0,'CREATE VIRTUAL TABLE far USING spatialite(x)');
         UPDATE sqlite_schema SET sql = 'CREATE TABLE a(x, y AS (nofunc(x)))' WHERE name = 'a';",
    );
    let mut doc = whole(&made);
    assert_eq!(names(&doc), ["a", "plain", "far"]);
    assert_eq!(doc.status()[2], "plain");
    for (index, word) in [(0, "nofunc"), (2, "spatialite")] {
        let error = reason(pick(&mut doc, index, &CancelToken::new()));
        assert!(error.starts_with("this table cannot be shown"), "{error}");
        assert!(error.contains(word), "{error}");
    }
    // A schema that is no SQL.
    let at = made
        .windows(18)
        .position(|part| part == b"CREATE TABLE plain")
        .unwrap_or_else(|| panic!("no table"));
    made[at] = b'X';
    let error = refused(&made);
    assert!(error.starts_with("the file is damaged"), "{error}");
}

#[test]
fn names_in_an_old_encoding_are_shown_as_far_as_they_can_be() {
    let mut made = bytes("CREATE TABLE t(gr_ne, b, B2); INSERT INTO t VALUES (1, 2, 3);");
    let at = made.windows(5).position(|part| part == b"gr_ne");
    made[at.unwrap_or_else(|| panic!("no column")) + 2] = 0xfc;
    assert_eq!(
        shown(&whole(&made)),
        [["gr\u{fffd}ne", "b", "B2"], ["1", "2", "3"]]
    );
    // Columns of the same name.
    let mut doc = whole(&bytes(
        "CREATE TABLE t(a); INSERT INTO t VALUES (1); CREATE VIEW v AS SELECT a, a, a+1 FROM t;",
    ));
    pick(&mut doc, 1, &CancelToken::new()).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(shown(&doc)[1], ["1", "1", "2"]);
}

#[test]
fn generated_columns_and_searchable_texts_are_shown() {
    let mut doc = whole(&bytes(
        "CREATE TABLE t(a, b AS (a * 2), c AS (a || '!') STORED); INSERT INTO t(a) VALUES (4);
         CREATE VIRTUAL TABLE notes USING fts5(body); INSERT INTO notes VALUES ('hello');",
    ));
    assert_eq!(shown(&doc), [["a", "b", "c"], ["4", "8", "4!"]]);
    // Its own tables beside it are ordinary ones.
    assert_eq!(names(&doc)[..2], ["t", "notes"]);
    pick(&mut doc, 1, &CancelToken::new()).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(shown(&doc), [["body"], ["hello"]]);
}

#[test]
fn a_database_in_utf_16_reads_the_same() {
    for encoding in ["UTF-16le", "UTF-16be"] {
        let doc = whole(&bytes(&format!("PRAGMA encoding = '{encoding}'; {SHOP}")));
        assert_eq!(names(&doc)[1], "order \"s\" [x]");
        assert_eq!(shown(&doc)[2], ["2", "", "NULL", "2.0 KiB"]);
        assert_eq!(info(&doc)["Text encoding"], encoding);
    }
}

#[test]
fn an_encrypted_database_is_known_by_its_name_and_says_so() {
    let mut random = Random(405);
    let noise: Vec<u8> = (0..8192).map(|_| random.byte()).collect();
    let message = "the file is encrypted or not a database, so it cannot be read";
    assert_eq!(refused(&noise), message);
    // SQLCipher can leave the first bytes as they are.
    let mut half = noise.clone();
    half[..sqlite::MAGIC.len()].copy_from_slice(sqlite::MAGIC);
    assert_eq!(refused(&half), message);

    let score = |name: &str, bytes: &[u8]| DataPreviewer.score(&entry(name, 8192), bytes);
    let sniff = &noise[..4096];
    for name in ["a.db", "a.SQLite", "a.sqlite3", "a.db3"] {
        assert_eq!(score(name, sniff), SCORE);
    }
    assert_eq!(score("a.bin", sniff), 0);
    assert_eq!(score("a.parquet", sniff), 0);
    assert_eq!(DataPreviewer.score(&entry("a.db", 8193), sniff), 0);
    // Other files of that name: text, a program's own records, zeros.
    let text: Vec<u8> = b"key=value; ".iter().copied().cycle().take(4096).collect();
    let mut records = noise[..4096].to_vec();
    records.iter_mut().step_by(4).for_each(|byte| *byte = 0);
    for bytes in [&text, &records, &vec![0; 4096]] {
        assert_eq!(score("a.db", bytes), 0);
    }
}

#[test]
fn files_are_told_by_their_content() {
    let score = |name: &str, bytes: &[u8]| DataPreviewer.score(&entry(name, 4096), bytes);
    let base = bytes(SHOP);
    for name in ["places", "a.db", "a.txt", "a.parquet"] {
        assert_eq!(score(name, &base[..4096]), SCORE);
    }
    assert_eq!(score("part-0001", TYPES), SCORE);
    assert_eq!(score("x.parquet", b"PAR1"), SCORE);
    assert_eq!(score("x.parquet", b"PAREabc"), SCORE);
    assert_eq!(score("note.txt", b"PAR1 is the magic"), 0);
    // By the name alone.
    assert_eq!(score("x.PARQUET", b""), SCORE);
    assert_eq!(score("x.txt", b""), 0);
    let mut folder = entry("x.db", 0);
    folder.kind = EntryKind::Dir;
    assert_eq!(DataPreviewer.score(&folder, b""), 0);
}

#[test]
fn the_rows_of_a_parquet_file_are_shown_by_their_types() {
    let doc = whole(TYPES);
    let rows = shown(&doc);
    let columns: Vec<_> = (0..rows[0].len())
        .map(|column| rows.iter().map(|row| row[column].as_str()).collect())
        .collect::<Vec<Vec<_>>>();
    let far = "-12345678901234567890123456.123456789012";
    let expected = [
        ["b", "true", "NULL", "false"],
        ["i8", "-1", "2", "NULL"],
        ["u8", "255", "0", "NULL"],
        ["u32", "4294967295", "0", "NULL"],
        ["u64", "18446744073709551615", "0", "NULL"],
        ["f", "1.5", "NaN", "NULL"],
        ["g", "0.1", "-inf", "1e300"],
        ["h", "-2.0", "0.5", "NULL"],
        ["s", "grün", "", "NULL"],
        ["bin", "3 B", "0 B", "NULL"],
        ["fix", "4 B", "NULL", "4 B"],
        ["date", "2026-11-07", "1969-12-31", "NULL"],
        ["t", "18:09:12.500000", "00:00:00", "NULL"],
        ["tm", "18:09:12.500", "00:00:00", "NULL"],
        [
            "ms",
            "2026-11-07 18:09:12",
            "1969-12-31 23:59:59.999",
            "NULL",
        ],
        [
            "ns",
            "2023-11-14 22:13:20.123456789",
            "1970-01-01 00:00:00",
            "NULL",
        ],
        ["utc", "2026-11-07 18:09:12Z", "NULL", "NULL"],
        ["d9", "-0.05", "1234567.89", "NULL"],
        ["d38", far, "0.000000000000", "NULL"],
        ["dic", "x", "y", "x"],
        ["nul", "NULL", "NULL", "NULL"],
    ];
    for (column, expected) in columns.iter().zip(&expected) {
        assert_eq!(column, expected);
    }
    assert_eq!(columns.len(), expected.len());
    assert_eq!(doc.status(), ["Parquet", "21 columns", "3 rows", "5.4 KiB"]);
    let info = info(&doc);
    assert_eq!(info["Rows"], "3");
    assert_eq!(info["Row groups"], "1");
    assert_eq!(info["Compression"], "Snappy");
    assert!(info["Written by"].starts_with("parquet-cpp-arrow"));
    for (column, kind) in [
        ("u8", "uint32"),
        ("s", "string"),
        ("fix", "binary"),
        ("tm", "time(ms)"),
        ("utc", "timestamp(us, UTC)"),
        ("d38", "decimal(38, 12)"),
    ] {
        assert_eq!(info[column], kind);
    }
}

#[test]
fn nested_columns_are_text() {
    let doc = whole(NESTED);
    assert_eq!(
        shown(&doc),
        [
            ["tags", "point", "attrs", "people", "deep"],
            [
                r#"["a", "b\"q\""]"#,
                r#"{"x": 1, "y": null}"#,
                r#"{"k": 1, "l": null}"#,
                r#"[{"name": "Mara", "langs": ["en", "de"]}, {"name": null, "langs": []}]"#,
                "[[1, 2], [], null, [3]]",
            ],
            ["[]", "NULL", "{}", "[]", "[]"],
            ["NULL", r#"{"x": null, "y": "z"}"#, "NULL", "NULL", "NULL"],
            [
                r#"[null, "c"]"#,
                r#"{"x": 3, "y": ""}"#,
                r#"{"m": 3}"#,
                r#"[{"name": "Jon", "langs": null}]"#,
                "[[null]]",
            ],
        ]
    );
    let info = info(&doc);
    assert_eq!(info["tags"], "list<string>");
    assert_eq!(info["attrs"], "map<string, int64>");
    assert_eq!(
        info["people"],
        "list<struct<name: string, langs: list<string>>>"
    );
}

/// A file of one column of texts, and one that is repeated without being a
/// list by its name.
fn columns(rows: usize, groups: usize, text: &str) -> Vec<u8> {
    let schema = "message m { required binary s (STRING); repeated int32 r; }";
    let schema = parse_message_type(schema).unwrap_or_else(|e| panic!("{e}"));
    let properties = WriterProperties::builder()
        .set_dictionary_page_size_limit(16 * 1024 * 1024)
        .build();
    let mut writer = SerializedFileWriter::new(Vec::new(), Arc::new(schema), Arc::new(properties))
        .unwrap_or_else(|e| panic!("{e}"));
    let texts = vec![text.into(); rows];
    let numbers: Vec<i32> = (0..rows).flat_map(|_| [1, 2]).collect();
    let levels: Vec<i16> = (0..rows).flat_map(|_| [0, 1]).collect();
    let write = || -> Result<Vec<u8>, parquet::errors::ParquetError> {
        for _ in 0..groups {
            let mut group = writer.next_row_group()?;
            if let Some(mut column) = group.next_column()? {
                column
                    .typed::<ByteArrayType>()
                    .write_batch(&texts, None, None)?;
                column.close()?;
            }
            if let Some(mut column) = group.next_column()? {
                let deep = vec![1; numbers.len()];
                column
                    .typed::<Int32Type>()
                    .write_batch(&numbers, Some(&deep), Some(&levels))?;
                column.close()?;
            }
            group.close()?;
        }
        writer.into_inner()
    };
    write().unwrap_or_else(|e| panic!("{e}"))
}

#[test]
fn the_rows_of_all_row_groups_follow_each_other() {
    let doc = whole(&columns(4000, 3, "x"));
    assert_eq!(doc.status()[2], "first 10,000 rows");
    assert_eq!(shown(&doc)[10_000], ["x", "[1, 2]"]);
    let info = info(&doc);
    assert_eq!(info["Rows"], "12,000");
    assert_eq!(info["Row groups"], "3");
    assert_eq!(info["Compression"], "none");
    assert_eq!(info["r"], "list<int32>");
    assert_eq!(whole(&columns(10, 2, "x")).status()[2], "20 rows");
    // Texts of a megabyte: as many rows as fit, of every column.
    let doc = whole(&columns(100, 3, &"x".repeat(1_000_000)));
    assert_eq!(doc.status()[2], "first 150 rows");
    assert_eq!(shown(&doc)[150][1], "[1, 2]");
}

/// A Parquet file with the footer `edit` leaves.
fn with_footer(file: &[u8], edit: impl FnOnce(&mut Vec<u8>)) -> Vec<u8> {
    let end = file.len() - 8;
    let size = usize::try_from(u32::from_le_bytes(
        file[end..end + 4].try_into().unwrap_or_default(),
    ))
    .unwrap_or(0);
    let mut footer = file[end - size..end].to_vec();
    edit(&mut footer);
    let mut out = file[..end - size].to_vec();
    out.extend(&footer);
    out.extend(u32::try_from(footer.len()).unwrap_or(0).to_le_bytes());
    out.extend(columnar::MAGIC);
    out
}

#[test]
fn a_column_nobody_reads_leaves_the_others() {
    // The codec of the first column is said to be LZO.
    let made = with_footer(&columns(3, 1, "x"), |footer| {
        // Field 3, the path of the column, "s"; field 4, the codec, 0.
        let path = [0x19, 0x18, 1, b's', 0x15, 0];
        let at = footer
            .windows(path.len())
            .position(|part| part == path)
            .unwrap_or_else(|| panic!("{footer:?}"));
        footer[at + 5] = 6;
    });
    let doc = whole(&made);
    assert_eq!(shown(&doc)[1], ["(not shown)", "[1, 2]"]);
    let info = info(&doc);
    assert_eq!(info["Compression"], "LZO, none");
    assert_eq!(info["Columns not shown"], "1 (it is packed with LZO)");
}

/// A file of `count` columns of numbers, by default each with a dictionary.
fn numbers(count: usize, rows: i32, properties: WriterProperties) -> Vec<u8> {
    let fields: Vec<_> = (0..count)
        .map(|index| format!("required int32 c{index};"))
        .collect();
    let schema = parse_message_type(&format!("message m {{ {} }}", fields.concat()));
    let schema = Arc::new(schema.unwrap_or_else(|e| panic!("{e}")));
    let values: Vec<_> = (0..rows).collect();
    let write = || -> Result<Vec<u8>, parquet::errors::ParquetError> {
        let mut writer = SerializedFileWriter::new(Vec::new(), schema, Arc::new(properties))?;
        let mut group = writer.next_row_group()?;
        while let Some(mut column) = group.next_column()? {
            column
                .typed::<Int32Type>()
                .write_batch(&values, None, None)?;
            column.close()?;
        }
        group.close()?;
        writer.into_inner()
    };
    write().unwrap_or_else(|e| panic!("{e}"))
}

#[test]
fn a_column_gives_back_what_it_held() {
    texts();
    let made = numbers(300, 1000, WriterProperties::default());
    let read = |work, most| {
        let source = Source::Bytes(made.clone().into());
        let shared = pages::Shared::within(source, work, most, &CancelToken::new());
        Parquet::read(&shared).unwrap_or_else(|e| panic!("{e}"))
    };
    // A column holds about 20 KB, and all of them hold 6 MB.
    let enough = read(u64::MAX, 30_000);
    assert!(enough.hidden.columns.is_empty());
    assert_eq!(enough.table.cells(999..1000), [vec!["999"; 300]]);
    // One that needs more is not shown, and File info says why.
    let few = read(u64::MAX, 10_000);
    assert_eq!(few.hidden.columns.len(), 300);
    assert_eq!(few.table.cells(0..1), [vec!["(not shown)"; 300]]);
    let mut doc = whole(&made);
    assert!(!info(&doc).contains_key("Columns not shown"));
    doc.kind = Kind::Parquet(Box::new(few));
    assert_eq!(
        info(&doc)["Columns not shown"],
        "300 (a column of it needs over 1 GiB of memory)"
    );
    // The work is counted for all of them.
    let short = read(4_000_000, 30_000);
    assert!((1..300).contains(&short.hidden.columns.len()));
    assert_eq!(
        short.hidden.reason.as_deref(),
        Some("reading all of it would take too long")
    );
}

#[test]
fn columns_that_are_left_out_are_announced() {
    let doc = whole(&numbers(2001, 1, WriterProperties::default()));
    assert_eq!(doc.status()[1], "first 2,000 of 2,001 columns");
    assert_eq!(grid(&doc).header().len(), 2000);
    assert_eq!(info(&doc)["Columns"], "2,001");
}

/// Pages of one row each, with their values as they are.
fn small_pages() -> WriterProperties {
    WriterProperties::builder()
        .set_dictionary_enabled(false)
        .set_data_page_row_count_limit(1)
        .set_write_batch_size(1)
        .build()
}

#[test]
fn a_column_gives_back_the_pages_of_rows_before() {
    // A page takes 4 or 400 bytes, and its levels.
    for (made, most, last) in [
        (numbers(1, 1000, small_pages()), 10, "999".to_owned()),
        (
            lists(50, 100, small_pages()),
            1000,
            format!("[{}]", ["0"; 100].join(", ")),
        ),
    ] {
        let read = |most| {
            let source = Source::Bytes(made.clone().into());
            let shared = pages::Shared::within(source, u64::MAX, most, &CancelToken::new());
            Parquet::read(&shared).unwrap_or_else(|e| panic!("{e}"))
        };
        let enough = read(most);
        assert_eq!(enough.hidden.reason, None);
        let rows = enough.table.rows();
        assert_eq!(enough.table.cells(rows - 1..rows), [[last]]);
        assert_eq!(read(most / 4).hidden.columns.len(), 1);
    }
}

/// A file whose only column is a list, with `rows` lists of `length` zeros.
fn lists(rows: usize, length: usize, properties: WriterProperties) -> Vec<u8> {
    let schema = parse_message_type("message m { repeated int32 r; }");
    let mut writer = SerializedFileWriter::new(
        Vec::new(),
        Arc::new(schema.unwrap_or_else(|e| panic!("{e}"))),
        Arc::new(properties),
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let numbers = vec![0; length];
    let deep = vec![1; length];
    let mut levels = vec![1; length];
    levels[0] = 0;
    let write = || -> Result<Vec<u8>, parquet::errors::ParquetError> {
        let mut group = writer.next_row_group()?;
        if let Some(mut column) = group.next_column()? {
            for _ in 0..rows {
                column
                    .typed::<Int32Type>()
                    .write_batch(&numbers, Some(&deep), Some(&levels))?;
            }
            column.close()?;
        }
        group.close()?;
        writer.into_inner()
    };
    write().unwrap_or_else(|e| panic!("{e}"))
}

#[test]
fn lists_without_end_in_a_small_file_are_not_read() {
    let doc = whole(&lists(3, 1_000_000, WriterProperties::default()));
    let cell = &shown(&doc)[3][0];
    assert!(cell.starts_with("[0, 0, ") && cell.ends_with('…'));
    assert!(cell.len() < 5000);
    let small = lists(1, 5_000_000, WriterProperties::default());
    assert!(small.len() < 100_000, "{}", small.len());
    assert_eq!(shown(&whole(&small)), [["r"], ["(not shown)"]]);
}

#[test]
fn what_is_no_whole_parquet_file_says_so() {
    let message = "the file is damaged or incomplete (it ends too early)";
    assert_eq!(refused(&TYPES[..TYPES.len() - 1]), message);
    assert_eq!(refused(&TYPES[..2000]), message);
    assert!(refused(b"PAR1PAR1").starts_with("the file is damaged"));
    assert!(refused(b"").contains("it is empty"));
    let mut sealed = TYPES.to_vec();
    let end = sealed.len() - 1;
    sealed[end] = b'E';
    let encrypted = "the file is encrypted, so it cannot be read";
    assert_eq!(refused(&sealed), encrypted);
    // The columns are encrypted, the footer is not: a struct as field 8.
    let sealed = with_footer(TYPES, |footer| {
        footer.pop();
        footer.extend([0x0c, 16, 0, 0]);
    });
    assert_eq!(refused(&sealed), encrypted);
}

#[test]
fn a_truncated_database_says_so() {
    let whole = bytes(SHOP);
    for length in [16, 60, 100, 4096, whole.len() - 4096] {
        let error = refused(&whole[..length]);
        assert!(error.starts_with("the file is "), "{length}: {error}");
        // In words that are translated, not in those of SQLite.
        assert!(!error.contains("malformed"), "{length}: {error}");
    }
}

/// Opens a file and every table of it. A panic is a failure here, not in the
/// words the user would see.
fn read_all(bytes: &[u8], is_parquet: bool) {
    let cancel = CancelToken::new();
    if let Ok(mut doc) = DataDoc::whole(bytes.to_vec(), is_parquet, false, &cancel) {
        for index in 0..doc.names.len().min(20) {
            let _ = doc.pick(index, &cancel);
        }
        let _ = (doc.status(), doc.sections(), shown(&doc));
    }
}

/// A copy of `whole` with some bytes changed, a part gone or a part doubled.
fn damaged(whole: &[u8], random: &mut Random) -> Vec<u8> {
    let mut bytes = whole.to_vec();
    match random.below(8) {
        0 => bytes.truncate(random.below(whole.len())),
        1 => {
            let start = random.below(whole.len());
            let end = (start + random.below(64)).min(whole.len());
            bytes.drain(start..end);
        }
        2 => {
            let start = random.below(whole.len());
            let end = (start + random.below(64)).min(whole.len());
            let part = whole[start..end].to_vec();
            bytes.splice(start..start, part);
        }
        _ => {
            for _ in 0..=random.below(6) {
                let at = random.below(bytes.len());
                bytes[at] = match random.below(4) {
                    0 => 0,
                    1 => 0xff,
                    2 => bytes[at] ^ (1 << random.below(8)),
                    _ => random.byte(),
                };
            }
        }
    }
    bytes
}

#[test]
fn random_damage_ends_in_words() {
    texts();
    let mut random = Random(0x1234_5678_9abc_def1);
    let sqlite = [
        bytes(SHOP),
        bytes(&format!(
            "PRAGMA page_size = 512; PRAGMA encoding = 'UTF-16'; {SHOP}"
        )),
        bytes("CREATE VIRTUAL TABLE notes USING fts5(body); INSERT INTO notes VALUES ('hello');"),
    ];
    for whole in &sqlite {
        for _ in 0..200 {
            read_all(&damaged(whole, &mut random), false);
        }
    }
    // The crate may end in a panic of its own, which `guarded` turns into
    // words; what may not happen is an abort or no end.
    let quiet = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let started = Instant::now();
    for whole in [TYPES, NESTED, &columns(50, 2, "text")] {
        for round in 0..300 {
            let bytes = if round % 2 == 0 {
                damaged(whole, &mut random)
            } else {
                with_footer(whole, |footer| *footer = damaged(footer, &mut random))
            };
            let result = guarded(|| {
                read_all(&bytes, true);
                Ok(())
            });
            assert!(result.is_ok() || reason(result).starts_with("the file is damaged"));
        }
    }
    std::panic::set_hook(quiet);
    assert!(started.elapsed() < Duration::from_secs(120));
}

#[test]
fn a_file_that_is_cancelled_is_not_read() {
    texts();
    let cancel = CancelToken::new();
    cancel.cancel();
    for (bytes, is_parquet) in [(bytes(SHOP), false), (TYPES.to_vec(), true)] {
        let result = DataDoc::whole(bytes, is_parquet, false, &cancel);
        assert!(matches!(result, Err(DataError::Cancelled)));
    }
}

#[test]
fn a_parquet_file_opens_in_place_and_keeps_its_date() {
    let dir = directory();
    let path = dir.path().join("a b%.parquet");
    std::fs::write(&path, NESTED).unwrap_or_else(|e| panic!("{e}"));
    let before = listing(dir.path());
    let mut doc = opened(&path);
    assert_eq!(shown(&*doc), shown(&whole(NESTED)));
    assert_eq!(doc.controls().len(), 0);
    match doc.render(
        0,
        RenderRequest {
            width: 100,
            height: 100,
            scale: 1.0,
            dark: false,
        },
    ) {
        Ok(Frame::Text(block)) => assert!(block.text.starts_with("[\"a\"")),
        _ => panic!("no text"),
    }
    assert_eq!(listing(dir.path()), before);
}

#[test]
fn the_manifest_and_the_texts_agree() {
    texts();
    let extension = DataPreview::new();
    let manifest = extension.manifest();
    assert_eq!(manifest.name, t!("plugin-preview-data-name"));
    assert_eq!(manifest.description, t!("plugin-preview-data-description"));
}
