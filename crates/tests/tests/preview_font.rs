//! Acceptance (issue 403): the font previewer as a plugin. It loads through
//! the host with the six extensions its manifest claims and takes every
//! format by its content, ahead of the hex view; the fonts of a collection
//! are pages of the pager; the Icons view shows *Aa*; and with the plugin
//! disabled a font is what it was before, bytes.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use app::{App, Command, Config, Event};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use ext::{Extension, Frame, Previewer, Provider, Registry, RenderRequest};
use model::{SelectionChange, SettingsChange};
use platform::{ConfigDir, Fake};
use plugins_native::{Host, Library, MANIFEST_FILE, Options, PluginStatus, PluginToml, Source};
use tests::local;
use types::{CancelToken, Entry};
use ui_egui::{EguiHost, Intent, RickUi};

/// The plugin's library stem and extension id.
const STEM: &str = "ext_preview_font";
const ID: &str = "preview-font";

/// The fixtures of the plugin's own tests.
fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../ext-preview-font/tests/fixtures")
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

/// The previewer the kernel picks: the highest score.
fn picked(registry: &Registry, entry: &Entry, sniff: &[u8]) -> Option<Arc<dyn Previewer>> {
    registry
        .previewers()
        .iter()
        .map(|previewer| (previewer.score(entry, sniff), previewer))
        .filter(|(score, _)| *score > 0)
        .max_by_key(|(score, _)| *score)
        .map(|(_, previewer)| Arc::clone(previewer))
}

/// The plugin loads through the host, its manifest claims the six
/// extensions, and it opens every format, where only the hex view did.
#[test]
fn the_font_plugin_loads_through_the_host_and_opens_every_format() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let plugins = dir.path().join("plugins");
    let toml = install(&plugins);
    assert_eq!(toml.id, ID);
    assert_eq!(toml.previews, ["otc", "otf", "ttc", "ttf", "woff", "woff2"]);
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
    let provider = provider();
    let asked = RenderRequest {
        width: 640,
        height: 640,
        scale: 1.0,
        dark: true,
    };
    let mut samples = Vec::new();
    for (name, pages) in [
        ("latin.ttf", None),
        ("latin.woff", None),
        ("latin.woff2", None),
        ("latin.otf", None),
        ("symbol.ttf", None),
        ("greek.ttf", None),
        ("two.ttc", Some(2)),
    ] {
        let path = fixture(name);
        let (entry, bytes) = sniff(&provider, &path);
        let previewer = picked(&with, &entry, &bytes).unwrap_or_else(|| panic!("{name}: none"));
        assert_eq!(previewer.id().0, ID, "{name}");
        let before = picked(&without, &entry, &bytes).map(|p| p.id().0);
        assert_eq!(before, Some("preview-hex"), "{name}");
        let mut doc = runtime::block_on(previewer.open(
            &local(&path),
            Arc::clone(&provider),
            CancelToken::new(),
        ))
        .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(doc.pages(), pages, "{name}");
        match doc.render(0, asked) {
            Ok(Frame::Rgba { data, .. }) => samples.push(data.to_vec()),
            other => panic!("{name}: {other:?}"),
        }
    }
    let same = |other: usize| samples[0] == samples[other];
    assert!(same(1), "TTF and WOFF");
    assert!(same(2), "TTF and WOFF2");
    assert!(!same(3), "the other font looks different");
    // The libraries stay mapped (QUESTIONS.md 85).
    let _ = dir.keep();
    Box::leak(Box::new(host));
}

/// A window on `start` with the Preview tab open.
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

fn id_of(harness: &Harness<'_, RickUi>, name: &str) -> types::EntryId {
    let model = harness.state().app().model();
    model
        .active_tab(model.focused)
        .and_then(|(_, t)| t.listing.rows().find(|e| e.name == name).map(|e| e.id))
        .unwrap_or_else(|| panic!("no entry {name}"))
}

/// Clicks the arrow after or before the pager's `label`: the arrows are
/// pictures without a label of their own.
fn turn(harness: &mut Harness<'_, RickUi>, label: &str, forward: bool) {
    let pager = harness.get_by_label(label).rect();
    let at = if forward {
        pager.right_center() + egui::vec2(18.0, 0.0)
    } else {
        pager.left_center() - egui::vec2(18.0, 0.0)
    };
    harness.hover_at(at);
    harness.step();
    for pressed in [true, false] {
        harness.event(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        harness.step();
    }
    harness.step();
}

/// The pager steps through the fonts of a collection, and the footer names
/// the one that shows; a damaged file says that it is damaged.
#[test]
fn the_pager_steps_through_a_collection() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    fs::copy(fixture("two.ttc"), dir.path().join("two.ttc")).unwrap_or_else(|e| panic!("{e}"));
    // The second of two fonts is the one at the end of the file.
    let whole = fs::read(fixture("two.ttc")).unwrap_or_else(|e| panic!("{e}"));
    fs::write(dir.path().join("one.ttc"), &whole[..whole.len() - 2000])
        .unwrap_or_else(|e| panic!("{e}"));
    let half = fs::read(fixture("latin.ttf")).unwrap_or_else(|e| panic!("{e}"));
    fs::write(dir.path().join("half.ttf"), &half[..half.len() / 2])
        .unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let extensions: Vec<Arc<dyn Extension>> = vec![
        Arc::new(ext_preview_hex::HexPreview::new()),
        Arc::new(ext_preview_font::FontPreview::new()),
    ];
    let mut harness = window(&fake, dir.path(), extensions);
    select(&mut harness, "two.ttc", ui_egui::preview::Slot::has_frame);
    assert_eq!(slot(&harness).pages(), Some(2));
    let shows = |harness: &Harness<'_, RickUi>, text: &str| {
        harness.query_all_by_label_contains(text).next().is_some()
    };
    assert!(shows(&harness, "Rick Test Regular"));
    turn(&mut harness, "1 / 2", true);
    until(&mut harness, "the second font", |h| {
        shows(h, "Rick Greek Regular")
    });
    assert!(!shows(&harness, "Rick Test Regular"));
    // Its picture is still there, so nothing is drawn; the footer follows.
    turn(&mut harness, "2 / 2", false);
    until(&mut harness, "the first font again", |h| {
        shows(h, "Rick Test Regular")
    });
    assert!(!shows(&harness, "Rick Greek Regular"));

    // A font that cannot be shown is no reason not to show the others.
    select(&mut harness, "one.ttc", ui_egui::preview::Slot::has_frame);
    turn(&mut harness, "1 / 2", true);
    until(&mut harness, "the damaged font", |h| {
        slot(h).error().is_some()
    });
    assert!(!shows(&harness, "Rick Test Regular"));
    turn(&mut harness, "2 / 2", false);
    assert_eq!(slot(&harness).error(), None);
    assert!(shows(&harness, "Rick Test Regular"));

    select(&mut harness, "half.ttf", |slot| slot.error().is_some());
    let error = slot(&harness).error().unwrap_or_default().to_owned();
    assert!(error.contains("damaged"), "{error}");
}

/// The Icons view gets the picture the previewer has for it, not the sample
/// at the size of an icon; without the plugin it keeps the type's icon.
#[test]
fn the_icons_view_shows_two_letters_of_the_font() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    fs::copy(fixture("latin.otf"), dir.path().join("latin.otf")).unwrap_or_else(|e| panic!("{e}"));
    let thumbnail = |extensions: Vec<Arc<dyn Extension>>| {
        let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
        let mut harness = window(&fake, dir.path(), extensions);
        let id = id_of(&harness, "latin.otf");
        let app = harness.state_mut().app_mut();
        let pane = app.model().focused;
        let mut events = Vec::new();
        app.handle(Command::Thumbnail { pane, id, size: 96 }, &mut events);
        let started = Instant::now();
        loop {
            app.poll(&mut events);
            for event in events.drain(..) {
                if let Event::Thumbnail { frame, .. } = event {
                    return frame;
                }
            }
            assert!(started.elapsed() < Duration::from_secs(60), "no answer");
            std::thread::sleep(Duration::from_millis(2));
        }
    };
    let bytes = fs::read(fixture("latin.otf")).unwrap_or_else(|e| panic!("{e}"));
    let mut doc = ext_preview_font::FontDoc::new(bytes).unwrap_or_else(|e| panic!("{e}"));
    let expected = ext::PreviewDoc::thumbnail(
        &mut doc,
        RenderRequest {
            width: 96,
            height: 96,
            scale: 1.0,
            dark: false,
        },
    );
    let Ok(Frame::Rgba { data: expected, .. }) = expected else {
        panic!("no picture");
    };
    let hex: Arc<dyn Extension> = Arc::new(ext_preview_hex::HexPreview::new());
    match thumbnail(vec![
        Arc::clone(&hex),
        Arc::new(ext_preview_font::FontPreview::new()),
    ]) {
        Some(Frame::Rgba {
            width: 96,
            height: 96,
            data,
        }) => assert!(data == expected, "another picture"),
        other => panic!("no thumbnail: {other:?}"),
    }
    assert!(thumbnail(vec![hex]).is_none());
}

/// The sentence of a sample is in the language of the interface, and
/// follows it.
#[test]
fn the_sample_follows_the_language() {
    if !tests::alone("preview_font::the_sample_follows_the_language") {
        return;
    }
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    fs::copy(fixture("latin.ttf"), dir.path().join("latin.ttf")).unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let extensions: Vec<Arc<dyn Extension>> = vec![Arc::new(ext_preview_font::FontPreview::new())];
    let mut harness = window(&fake, dir.path(), extensions);
    let speak = |harness: &mut Harness<'_, RickUi>, language: &str| {
        harness.state_mut().app_mut().handle(
            Command::Settings(SettingsChange::Language(Some(language.to_owned()))),
            &mut Vec::new(),
        );
    };
    speak(&mut harness, "en");
    select(&mut harness, "latin.ttf", ui_egui::preview::Slot::has_frame);
    until(&mut harness, "the sample", |h| !slot(h).rendering());
    harness.run_steps(5);
    assert!(!slot(&harness).rendering());
    speak(&mut harness, "de");
    until(&mut harness, "drawn again", |h| slot(h).rendering());
    until(&mut harness, "in German", |h| !slot(h).rendering());
    // Once is enough.
    harness.run_steps(5);
    assert!(!slot(&harness).rendering());
}
