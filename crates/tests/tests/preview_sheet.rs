//! Acceptance (issue 402): the spreadsheet previewer. As a plugin it loads
//! through the host with the four extensions its manifest claims and takes
//! the same workbook as XLSX, XLS and ODS ahead of the Office previewer,
//! with no LibreOffice; with it disabled an `.ods` is previewed as before,
//! or shows that a plugin is available. In the window every sheet can be
//! picked, *Copy* puts the shown one on the clipboard as tab-separated text,
//! and a sheet of 200,000 rows scrolls without a slow frame.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use app::{App, Command, Config};
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use ext::{Content, Extension, Previewer, Provider, Registry};
use model::SelectionChange;
use platform::{ConfigDir, Fake};
use plugins_native::{Host, Library, MANIFEST_FILE, Options, PluginStatus, PluginToml, Source};
use tests::local;
use types::{CancelToken, Entry};
use ui_egui::content::Drawn;
use ui_egui::{EguiHost, Intent, RickUi};

/// The plugin's library stem and extension id.
const STEM: &str = "ext_preview_sheet";
const ID: &str = "preview-sheet";

/// The fixtures of the plugin's own tests.
fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../ext-preview-sheet/tests/fixtures")
        .join(name)
}

/// The directory the test binary runs from, where cargo puts every
/// dependency's `cdylib` under its plain name.
fn deps_dir() -> PathBuf {
    let exe = std::env::current_exe().unwrap_or_else(|e| panic!("{e}"));
    exe.parent()
        .unwrap_or_else(|| panic!("no parent of {}", exe.display()))
        .to_owned()
}

fn library_of(stem: &str) -> PathBuf {
    let path = deps_dir().join(format!(
        "{}{stem}{}",
        std::env::consts::DLL_PREFIX,
        std::env::consts::DLL_SUFFIX
    ));
    assert!(path.is_file(), "not built: {}", path.display());
    path
}

/// The manifest the bundler would write for the plugin.
fn manifest() -> PluginToml {
    let mut toml = plugins_native::describe(&library_of(STEM)).unwrap_or_else(|e| panic!("{e}"));
    toml.library = Library::for_crate(STEM);
    toml
}

/// Installs the plugin into `plugins_dir` with its manifest.
fn install(plugins_dir: &Path) -> PluginToml {
    let toml = manifest();
    let dir = plugins_dir.join(&toml.id);
    toml.write(&dir.join(MANIFEST_FILE))
        .unwrap_or_else(|e| panic!("{e}"));
    let file = toml
        .library
        .for_os(std::env::consts::OS)
        .unwrap_or_else(|| panic!("no library name for this OS"));
    fs::copy(library_of(STEM), dir.join(file)).unwrap_or_else(|e| panic!("{e}"));
    toml
}

fn provider() -> Arc<dyn Provider> {
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    Arc::new(vfs_local::LocalProvider::new(fake))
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

/// The plugin loads through the host, its manifest claims the four
/// extensions, and the same workbook in three formats opens with the same
/// table, ahead of the Office previewer; without the plugin the Office
/// previewer has the XLSX and the ODS as before, and nothing the XLS.
#[test]
fn the_sheet_plugin_loads_through_the_host_and_opens_the_three_formats() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let plugins = dir.path().join("plugins");
    let toml = install(&plugins);
    assert_eq!(toml.id, ID);
    assert_eq!(toml.previews, ["xlsx", "xlsm", "xls", "ods"]);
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

    let office = ext_preview_office::OfficePreview::new();
    let mut without = Registry::new();
    let mut with = Registry::new();
    for registry in [&mut without, &mut with] {
        registry.load(&office).unwrap_or_else(|e| panic!("{e}"));
    }
    for extension in host.extensions() {
        with.load(&*extension).unwrap_or_else(|e| panic!("{e}"));
    }
    let provider = provider();
    let mut tables = Vec::new();
    for name in ["budget.xlsx", "budget.xls", "budget.ods"] {
        let path = fixture(name);
        let (entry, bytes) = sniff(&provider, &path);
        let previewer = picked(&with, &entry, &bytes).unwrap_or_else(|| panic!("{name}: none"));
        assert_eq!(previewer.id().0, ID, "{name}");
        let before = picked(&without, &entry, &bytes).map(|p| p.id().0);
        // The Office previewer never had the old format.
        let office = (name != "budget.xls").then_some("preview-office");
        assert_eq!(before, office, "{name}");
        let doc = runtime::block_on(previewer.open(
            &local(&path),
            Arc::clone(&provider),
            CancelToken::new(),
        ))
        .unwrap_or_else(|e| panic!("{name}: {e}"));
        let Some(Content::Grid(grid)) = doc.content() else {
            panic!("{name}: no table");
        };
        assert_eq!(grid.rows(), 5, "{name}");
        tables.push(grid.cells(0..5));
    }
    assert_eq!(tables[0][1][8], "2401", "the last result of a formula");
    assert_eq!(tables[0][1][3], "2026-12-25", "a date");
    assert_eq!(tables[0], tables[1]);
    assert_eq!(tables[0], tables[2]);
    // The libraries stay mapped (QUESTIONS.md 85).
    let _ = dir.keep();
    Box::leak(Box::new(host));
}

/// A window on `start` with the preview pane open and these extensions.
fn window(
    fake: &Arc<Fake>,
    start: &Path,
    extensions: Vec<Arc<dyn Extension>>,
) -> Harness<'static, RickUi> {
    let host = Arc::new(EguiHost::new());
    let app = App::new(Config {
        platform: fake.clone(),
        ui: host.clone(),
        extensions,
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

/// Selects `name` and steps until `done`.
fn select(
    harness: &mut Harness<'_, RickUi>,
    name: &str,
    done: impl Fn(&ui_egui::preview::Slot) -> bool,
) {
    let model = harness.state().app().model();
    let pane = model.focused;
    let id = model
        .active_tab(pane)
        .and_then(|(_, t)| t.listing.rows().find(|e| e.name == name).map(|e| e.id))
        .unwrap_or_else(|| panic!("no entry {name}"));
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

/// The rows of the grid the pane drew in the last frame.
fn drawn_rows(slot: &ui_egui::preview::Slot) -> Option<usize> {
    match slot.content_drawn() {
        Drawn::Grid { rows, .. } => Some(*rows),
        _ => None,
    }
}

fn sheets() -> Vec<Arc<dyn Extension>> {
    vec![
        Arc::new(ext_preview_text::TextPreview::new()),
        Arc::new(ext_preview_office::OfficePreview::new()),
        Arc::new(ext_preview_sheet::SheetPreview::new()),
    ]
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

#[test]
fn every_sheet_can_be_picked_and_copied() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    for name in ["budget.xlsx", "budget.xls", "budget.ods"] {
        fs::copy(fixture(name), dir.path().join(name)).unwrap_or_else(|e| panic!("{e}"));
    }
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = window(&fake, dir.path(), sheets());
    for name in ["budget.xlsx", "budget.xls", "budget.ods"] {
        select(&mut harness, name, |slot| drawn_rows(slot) == Some(5));
        assert_eq!(slot(&harness).previewer().map(|id| id.0), Some(ID));
        // Titled as a spreadsheet does, the first row below.
        for text in ["A", "B", "Item", "Rent & heat", "2026-12-25"] {
            assert!(harness.query_by_label(text).is_some(), "{name}: {text}");
        }
        let button = |h: &Harness<'_, RickUi>| {
            h.get_by_role_and_label(Role::ComboBox, "Sheet")
                .accesskit_node()
                .value()
        };
        assert_eq!(button(&harness).as_deref(), Some("Budget"), "{name}");
        let text = copied(&mut harness, &fake);
        assert!(text.starts_with("Item\tAmount\tShare\t"), "{name}: {text}");
        assert!(text.contains("\n\n\"two\nlines\"\t12345678901\t\t2000-02-29\n"));

        for (sheet, rows, copy) in [
            ("Notes", 5, "\n\n\t\tfar from the corner\n\n\t\t7\n"),
            ("Secret (hidden)", 1, "hidden value\n"),
        ] {
            harness
                .get_by_role_and_label(Role::ComboBox, "Sheet")
                .click();
            for _ in 0..3 {
                harness.step();
            }
            harness.get_by_role_and_label(Role::CheckBox, sheet).click();
            until(&mut harness, sheet, |h| {
                !slot(h).choosing()
                    && button(h).as_deref() == Some(sheet)
                    && drawn_rows(slot(h)) == Some(rows)
            });
            harness.step();
            assert_eq!(copied(&mut harness, &fake), copy, "{name}: {sheet}");
        }
    }
}

/// A sheet of 200,000 rows: it opens whole, and no frame
/// waits for it, at the top, at the end or on the way.
#[test]
fn a_sheet_of_200_000_rows_scrolls_without_a_slow_frame() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let path = dir.path().join("big.ods");
    write_big(&path);
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = window(&fake, dir.path(), sheets());
    select(&mut harness, "big.ods", |slot| {
        drawn_rows(slot) == Some(200_000)
    });
    assert!(slot(&harness).status().contains(&"200,000 × 10".to_owned()));
    let content = harness
        .state()
        .preview_rects()
        .content
        .unwrap_or_else(|| panic!("content"));
    harness.hover_at(content.center());
    let mut slowest = Duration::ZERO;
    for points in [600.0, 30_000.0, 1_000_000.0, 1e9] {
        harness.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -points),
            phase: egui::TouchPhase::Move,
            modifiers: egui::Modifiers::NONE,
        });
        for _ in 0..20 {
            let frame = Instant::now();
            harness.step();
            slowest = slowest.max(frame.elapsed());
        }
    }
    assert!(
        harness.query_by_label("row 200000").is_some(),
        "the last row is in view"
    );
    // A debug build on a shared machine: far from what a frame may take,
    // and far below what reading the sheet again would.
    assert!(slowest < Duration::from_millis(500), "{slowest:?}");
}

/// Writes an ODS with 200,000 rows: a text with the row's number, then a
/// number in 9 cells.
fn write_big(path: &Path) {
    let file = fs::File::create(path).unwrap_or_else(|e| panic!("{e}"));
    let mut zip = zip::ZipWriter::new(std::io::BufWriter::new(file));
    let options = zip::write::SimpleFileOptions::default();
    let stored = options.compression_method(zip::CompressionMethod::Stored);
    let mut part = |name: &str, options, write: &dyn Fn(&mut dyn std::io::Write)| {
        zip.start_file(name, options)
            .unwrap_or_else(|e| panic!("{e}"));
        write(&mut zip);
    };
    part("mimetype", stored, &|out| {
        write!(out, "application/vnd.oasis.opendocument.spreadsheet")
            .unwrap_or_else(|e| panic!("{e}"));
    });
    part("content.xml", options, &|out| {
        let mut rows = String::new();
        for row in 1..=200_000 {
            use std::fmt::Write as _;
            let _ = write!(
                rows,
                "<table:table-row><table:table-cell><text:p>row {row}</text:p>\
                 </table:table-cell><table:table-cell table:number-columns-repeated=\"9\" \
                 office:value=\"{row}\"/></table:table-row>"
            );
        }
        write!(
            out,
            "<office:document-content><office:body><office:spreadsheet>\
             <table:table table:name=\"Big\">{rows}</table:table></office:spreadsheet>\
             </office:body></office:document-content>"
        )
        .unwrap_or_else(|e| panic!("{e}"));
    });
    zip.finish().unwrap_or_else(|e| panic!("{e}"));
}

/// With the plugin disabled in Extensions, and no other that knows the
/// format, an `.ods` shows the card that says *plugin available*: the host
/// answers from the plugin's manifest, without loading it.
#[test]
fn with_the_plugin_disabled_an_ods_shows_the_card_that_says_plugin_available() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    fs::copy(fixture("budget.ods"), dir.path().join("budget.ods"))
        .unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let extensions: Vec<Arc<dyn Extension>> = vec![Arc::new(ext_preview_text::TextPreview::new())];
    let mut harness = window(&fake, dir.path(), extensions);
    let toml = manifest();
    harness.state_mut().app_mut().handle(
        Command::Settings(model::SettingsChange::Plugin {
            id: toml.id.clone(),
            enabled: false,
        }),
        &mut Vec::new(),
    );
    harness.state_mut().app_mut().set_plugins(vec![app::Plugin {
        id: toml.id.clone(),
        name: toml.name.clone(),
        icon: toml.icon.clone(),
        version: toml.version.clone(),
        points: ext::Points::PREVIEWER,
        previews: toml.previews.clone(),
        markers: Vec::new(),
        connections: Vec::new(),
        unknown_kinds: Vec::new(),
        status: app::PluginStatus::Disabled,
        path: dir.path().join("plugins").join(&toml.id),
        description: String::new(),
        built_in: false,
        removed: false,
    }]);
    let pane = harness.state().app().model().focused;
    select(&mut harness, "budget.ods", |slot| {
        slot.placeholder().is_some()
    });
    assert_eq!(
        harness
            .state()
            .app()
            .preview_suggestion(pane)
            .map(|s| (s.id, s.remedy)),
        Some((ID.to_owned(), app::Remedy::Enable)),
        "the disabled plugin claims .ods"
    );
    harness.get_by_label(&format!("Enable {}", toml.name));
}
