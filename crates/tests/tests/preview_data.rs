//! Acceptance (issue 405): the database previewer. As a plugin it loads
//! through the host with the extensions its manifest claims and takes a
//! database and a Parquet file ahead of the hex view, which has them as
//! before when the plugin is not there. In the window every table and view
//! can be picked and copied, and nothing in the folder changes; a database
//! somebody writes to is shown and stays free; a view that never ends is
//! left when the selection moves on; an encrypted database and damaged files
//! say so.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use app::{App, Command, Config};
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use ext::{Content, Previewer, Provider, Registry};
use model::SelectionChange;
use platform::{ConfigDir, Fake};
use plugins_native::{Host, Library, MANIFEST_FILE, Options, PluginStatus, PluginToml, Source};
use rusqlite::Connection;
use tests::local;
use types::{CancelToken, Entry, EntryId};
use ui_egui::content::Drawn;
use ui_egui::{EguiHost, Intent, RickUi};

/// The plugin's library stem and extension id.
const STEM: &str = "ext_preview_data";
const ID: &str = "preview-data";

/// Three tables, a view, and a view that never ends.
const SHOP: &str = "
    CREATE TABLE customers(id INTEGER PRIMARY KEY, name TEXT, photo BLOB);
    INSERT INTO customers VALUES (1, 'Mara', x'00ff'), (2, '', NULL), (3, NULL, zeroblob(2048));
    CREATE TABLE orders(id INTEGER PRIMARY KEY, customer INTEGER, total REAL);
    INSERT INTO orders VALUES (7, 1, 12.5);
    CREATE TABLE \"odd \"\"name\"\"\"(code TEXT PRIMARY KEY) WITHOUT ROWID;
    INSERT INTO \"odd \"\"name\"\"\" VALUES ('b'), ('a');
    CREATE VIEW spent AS SELECT name, total FROM customers JOIN orders ON customer = customers.id;
    CREATE VIEW endless AS WITH RECURSIVE c(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM c)
        SELECT sum(n) FROM c;";

/// Makes a database and leaves it open.
fn database(path: &Path, sql: &str) -> Connection {
    let connection = Connection::open(path).unwrap_or_else(|e| panic!("{e}"));
    connection
        .execute_batch(sql)
        .unwrap_or_else(|e| panic!("{e}"));
    connection
}

/// The Parquet file with nested columns of the plugin's own tests.
fn nested() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../ext-preview-data/tests/fixtures")
        .join("nested.parquet")
}

/// The files of a folder with their sizes and dates.
fn listing(dir: &Path) -> Vec<(String, u64, SystemTime)> {
    let mut files: Vec<_> = fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("{e}"))
        .map(|entry| {
            let entry = entry.unwrap_or_else(|e| panic!("{e}"));
            let data = entry.metadata().unwrap_or_else(|e| panic!("{e}"));
            let changed = data.modified().unwrap_or_else(|e| panic!("{e}"));
            let name = entry.file_name().to_string_lossy().into_owned();
            (name, data.len(), changed)
        })
        .collect();
    files.sort();
    files
}

/// The directory the test binary runs from, where cargo puts every
/// dependency's `cdylib` under its plain name.
fn deps_dir() -> PathBuf {
    let exe = std::env::current_exe().unwrap_or_else(|e| panic!("{e}"));
    exe.parent()
        .unwrap_or_else(|| panic!("no parent of {}", exe.display()))
        .to_owned()
}

/// Installs the plugin into `plugins_dir` with the manifest the bundler
/// would write.
fn install(plugins_dir: &Path) -> PluginToml {
    let library = deps_dir().join(format!(
        "{}{STEM}{}",
        std::env::consts::DLL_PREFIX,
        std::env::consts::DLL_SUFFIX
    ));
    assert!(library.is_file(), "not built: {}", library.display());
    let mut toml = plugins_native::describe(&library).unwrap_or_else(|e| panic!("{e}"));
    toml.library = Library::for_crate(STEM);
    let dir = plugins_dir.join(&toml.id);
    toml.write(&dir.join(MANIFEST_FILE))
        .unwrap_or_else(|e| panic!("{e}"));
    let file = toml
        .library
        .for_os(std::env::consts::OS)
        .unwrap_or_else(|| panic!("no library name for this OS"));
    fs::copy(library, dir.join(file)).unwrap_or_else(|e| panic!("{e}"));
    toml
}

/// The entry and the first 4 KiB of a file, as the kernel sees them.
fn sniff(provider: &Arc<dyn Provider>, path: &Path) -> (Entry, Vec<u8>) {
    let loc = local(path);
    runtime::block_on(async {
        let entry = provider.stat(&loc).await.unwrap_or_else(|e| panic!("{e}"));
        let bytes = ext::read_bytes(&**provider, &loc, Some(4096), &CancelToken::new())
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        (entry, bytes)
    })
}

/// The previewer a registry of these extensions picks for a file, by the
/// highest score.
fn picked(registry: &Registry, entry: &Entry, sniff: &[u8]) -> Option<Arc<dyn Previewer>> {
    registry
        .previewers()
        .iter()
        .map(|previewer| (previewer.score(entry, sniff), previewer))
        .filter(|(score, _)| *score > 0)
        .max_by_key(|(score, _)| *score)
        .map(|(_, previewer)| Arc::clone(previewer))
}

/// The plugin loads through the host, its manifest claims the extensions,
/// and it opens a database whatever its name and a Parquet file with nested
/// columns as text. Without it both are the hex view's, as is a `.db` that
/// is no database with it too.
#[test]
fn the_database_plugin_loads_through_the_host_and_opens_its_files() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let plugins = dir.path().join("plugins");
    let toml = install(&plugins);
    assert_eq!(toml.id, ID);
    assert_eq!(toml.previews, ["sqlite", "sqlite3", "db", "db3", "parquet"]);
    let host = Host::load(&Options {
        dirs: vec![(Source::BesideBinary, plugins)],
        disabled: Vec::new(),
        compiled_in: Vec::new(),
        platform: None,
        prompts: None,
        settings: None,
    });
    let row = host
        .plugins()
        .iter()
        .find(|p| p.id == ID)
        .unwrap_or_else(|| panic!("no plugin {ID}: {:?}", host.plugins()));
    assert_eq!(row.status, PluginStatus::Loaded, "{:?}", row.status);

    let hex = ext_preview_hex::HexPreview::new();
    let mut without = Registry::new();
    let mut with = Registry::new();
    for registry in [&mut without, &mut with] {
        registry.load(&hex).unwrap_or_else(|e| panic!("{e}"));
    }
    for extension in host.extensions() {
        with.load(&*extension).unwrap_or_else(|e| panic!("{e}"));
    }
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let provider: Arc<dyn Provider> = Arc::new(vfs_local::LocalProvider::new(fake));

    let other = dir.path().join("Thumbs.db");
    fs::write(&other, [0u8, 1, 2, 3].repeat(1024)).unwrap_or_else(|e| panic!("{e}"));
    let (entry, bytes) = sniff(&provider, &other);
    let taken = picked(&with, &entry, &bytes).map(|p| p.id().0);
    assert_eq!(taken, Some("preview-hex"));

    let shop = dir.path().join("history");
    drop(database(&shop, SHOP));
    for (path, columns, rows) in [(shop, 3, 3), (nested(), 5, 4)] {
        let (entry, bytes) = sniff(&provider, &path);
        let before = picked(&without, &entry, &bytes).map(|p| p.id().0);
        assert_eq!(before, Some("preview-hex"));
        let previewer = picked(&with, &entry, &bytes).unwrap_or_else(|| panic!("none"));
        assert_eq!(previewer.id().0, ID);
        let doc = runtime::block_on(previewer.open(
            &local(&path),
            Arc::clone(&provider),
            CancelToken::new(),
        ))
        .unwrap_or_else(|e| panic!("{e}"));
        let Some(Content::Grid(grid)) = doc.content() else {
            panic!("no grid");
        };
        assert_eq!((grid.header().len(), grid.rows()), (columns, rows));
    }
    // The libraries stay mapped (QUESTIONS.md 85).
    let _ = dir.keep();
    Box::leak(Box::new(host));
}

/// A window on `start` with the preview pane open.
fn window(fake: &Arc<Fake>, start: &Path) -> Harness<'static, RickUi> {
    let host = Arc::new(EguiHost::new());
    let app = App::new(Config {
        platform: fake.clone(),
        ui: host.clone(),
        extensions: vec![
            Arc::new(ext_preview_text::TextPreview::new()),
            Arc::new(ext_preview_hex::HexPreview::new()),
            Arc::new(ext_preview_data::DataPreview::new()),
        ],
        config_dir: Some(fake.config_dir()),
        start: Some(local(start)),
    });
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1200.0, 700.0))
        .with_pixels_per_point(1.0)
        .with_step_dt(1.0 / 60.0)
        .build_eframe(move |cc| {
            let mut ui = RickUi::new(app, host, &cc.egui_ctx);
            ui.set_inspector_width(560.0);
            ui
        });
    until(&mut harness, "the folder is listed", |h| {
        let model = h.state().app().model();
        let tab = model.active_tab(model.focused);
        !h.state().app().is_busy() && tab.is_some_and(|(_, t)| t.listing.rows().next().is_some())
    });
    if !harness.state().inspector_open() {
        let pane = harness.state().app().model().focused;
        harness.state_mut().queue(Intent::ToggleInspector, pane);
        harness.step();
    }
    harness
}

/// Steps until `done`, at most a minute.
fn until(
    harness: &mut Harness<'_, RickUi>,
    what: &str,
    done: impl Fn(&Harness<'_, RickUi>) -> bool,
) {
    let started = Instant::now();
    loop {
        harness.step();
        if done(harness) {
            return;
        }
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "not so: {what}"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn slot<'a>(harness: &'a Harness<'_, RickUi>) -> &'a ui_egui::preview::Slot {
    let pane = harness.state().app().model().focused;
    harness
        .state()
        .previews()
        .get(pane)
        .unwrap_or_else(|| panic!("no slot"))
}

fn id_of(harness: &Harness<'_, RickUi>, name: &str) -> EntryId {
    let model = harness.state().app().model();
    model
        .active_tab(model.focused)
        .and_then(|(_, t)| t.listing.rows().find(|e| e.name == name).map(|e| e.id))
        .unwrap_or_else(|| panic!("no entry {name}"))
}

/// Selects `name` and steps until `done`.
fn select(
    harness: &mut Harness<'_, RickUi>,
    name: &str,
    done: impl Fn(&ui_egui::preview::Slot) -> bool,
) {
    let id = id_of(harness, name);
    let pane = harness.state().app().model().focused;
    harness.state_mut().app_mut().handle(
        Command::Select {
            pane,
            change: SelectionChange::Set(vec![id]),
        },
        &mut Vec::new(),
    );
    until(harness, name, |h| {
        slot(h).entry() == Some(id) && done(slot(h))
    });
    harness.step();
    harness.step();
}

/// Whether a table of `rows` rows is drawn.
fn table(slot: &ui_egui::preview::Slot, rows: usize) -> bool {
    matches!(slot.content_drawn(), Drawn::Grid { rows: drawn, .. } if *drawn == rows)
}

/// The pane's *Copy*, and what it put on the clipboard.
fn copied(harness: &mut Harness<'_, RickUi>, fake: &Fake) -> String {
    let before = fake.clipboard_text();
    let content = harness
        .state()
        .inspector_rect()
        .unwrap_or_else(|| panic!("pane"));
    harness
        .query_all_by_label("Copy")
        .chain(harness.query_all_by_label("Copied"))
        .find(|node| content.contains(node.rect().center()))
        .unwrap_or_else(|| panic!("no Copy in the pane"))
        .click();
    until(harness, "something is copied", |_| {
        fake.clipboard_text() != before
    });
    fake.clipboard_text().unwrap_or_default()
}

/// Asks for a table through the switcher.
fn ask(harness: &mut Harness<'_, RickUi>, part: &str) {
    harness
        .get_by_role_and_label(Role::ComboBox, "Table")
        .click();
    for _ in 0..3 {
        harness.step();
    }
    harness.get_by_role_and_label(Role::CheckBox, part).click();
}

/// Picks a table through the switcher.
fn pick(harness: &mut Harness<'_, RickUi>, part: &str) {
    ask(harness, part);
    until(harness, part, |h| {
        !slot(h).choosing()
            && h.get_by_role_and_label(Role::ComboBox, "Table")
                .accesskit_node()
                .value()
                .as_deref()
                == Some(part)
    });
    harness.step();
    harness.step();
}

/// Each table and the view shows and can be copied, a missing value apart
/// from an empty one; the folder has the same files with the same dates.
#[test]
fn every_table_can_be_picked_and_copied() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    drop(database(&dir.path().join("shop.db"), SHOP));
    let before = listing(dir.path());
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = window(&fake, dir.path());
    select(&mut harness, "shop.db", |slot| table(slot, 3));
    assert_eq!(slot(&harness).previewer().map(|id| id.0), Some(ID));
    for text in ["SQLite", "3 tables", "3 rows"] {
        assert!(
            harness.query_all_by_label_contains(text).next().is_some(),
            "{text}"
        );
    }
    assert_eq!(
        copied(&mut harness, &fake),
        "1\tMara\t2 B\n2\t\tNULL\n3\tNULL\t2.0 KiB\n"
    );
    for (part, text) in [
        ("orders", "7\t1\t12.5\n"),
        ("odd \"name\"", "a\nb\n"),
        ("spent (view)", "Mara\t12.5\n"),
    ] {
        pick(&mut harness, part);
        assert_eq!(copied(&mut harness, &fake), text, "{part}");
    }
    assert_eq!(listing(dir.path()), before);
}

/// A database with an open transaction, and one whose newest changes are in
/// a `-wal` file, are shown; the one who writes is not kept from it.
#[test]
fn a_database_in_use_is_shown_and_not_locked() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let writer = database(&dir.path().join("busy.db"), SHOP);
    let run = |sql: &str| {
        writer
            .execute_batch(sql)
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
    };
    let logged = database(&dir.path().join("logged.db"), SHOP);
    logged
        .execute_batch("PRAGMA journal_mode = WAL; INSERT INTO customers(name) VALUES ('Eve');")
        .unwrap_or_else(|e| panic!("{e}"));
    run("BEGIN EXCLUSIVE; INSERT INTO customers(name) VALUES ('Jon');");
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = window(&fake, dir.path());
    let pending = "recent changes may be missing";
    select(&mut harness, "busy.db", |slot| table(slot, 3));
    assert!(slot(&harness).status().iter().all(|part| part != pending));
    run("COMMIT; INSERT INTO customers(name) VALUES ('Ada');");
    select(&mut harness, "logged.db", |slot| table(slot, 3));
    assert!(slot(&harness).status().iter().any(|part| part == pending));
    logged
        .execute_batch("INSERT INTO customers(name) VALUES ('Kim');")
        .unwrap_or_else(|e| panic!("{e}"));
    drop(logged);
}

/// A view that never ends runs only when it is picked, and is left as soon
/// as something else is selected.
#[test]
fn a_view_that_never_ends_does_not_hold_the_pane() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    drop(database(&dir.path().join("shop.db"), SHOP));
    fs::copy(nested(), dir.path().join("nested.parquet")).unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = window(&fake, dir.path());
    select(&mut harness, "shop.db", |slot| table(slot, 3));
    ask(&mut harness, "endless (view)");
    until(&mut harness, "the view runs", |h| slot(h).choosing());
    for _ in 0..20 {
        harness.step();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(slot(&harness).choosing());
    let started = Instant::now();
    select(&mut harness, "nested.parquet", |slot| table(slot, 4));
    assert!(started.elapsed() < Duration::from_secs(20));
    select(&mut harness, "shop.db", |slot| table(slot, 3));
}

/// An encrypted database, and files that are cut off, say what they are.
#[test]
fn an_encrypted_and_a_damaged_file_say_so() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let path = dir.path().join("whole.db");
    drop(database(&path, SHOP));
    let whole = fs::read(&path).unwrap_or_else(|e| panic!("{e}"));
    fs::write(dir.path().join("half.db"), &whole[..whole.len() / 2])
        .unwrap_or_else(|e| panic!("{e}"));
    let whole = fs::read(nested()).unwrap_or_else(|e| panic!("{e}"));
    fs::write(dir.path().join("half.parquet"), &whole[..whole.len() / 2])
        .unwrap_or_else(|e| panic!("{e}"));
    // What encryption leaves is noise, from the first byte on.
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let noise: Vec<u8> = std::iter::repeat_with(|| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state.to_le_bytes()
    })
    .take(1024)
    .flatten()
    .collect();
    fs::write(dir.path().join("locked.db"), noise).unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = window(&fake, dir.path());
    for (name, wanted) in [
        ("half.db", "damaged or incomplete"),
        ("half.parquet", "damaged or incomplete"),
        ("locked.db", "encrypted"),
    ] {
        select(&mut harness, name, |slot| slot.error().is_some());
        let error = slot(&harness).error().unwrap_or_default().to_owned();
        assert!(error.contains(wanted), "{name}: {error}");
    }
}
