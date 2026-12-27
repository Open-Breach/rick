//! Acceptance (issue 399): the HEIC previewer. As a plugin it loads through
//! the host with the extension its manifest claims and takes a photo by its
//! content, which the hex view has without it; an AVIF and a renamed JPEG
//! stay with the image previewer. In the window a portrait photo stands
//! upright with *Fit* and *1:1* and lists its camera and date, a damaged one
//! says so, and the Icons view shows the photo. On a machine without libheif
//! the pane says that it is missing and with which command it comes, and
//! *Browse…* to it shows the photo.
//!
//! Where libheif is not installed the tests that need it are skipped with a
//! note; CI sets `RICK_REQUIRE_LIBHEIF`.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use app::{App, Command, Config, Event};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use ext::{Extension, Frame, Previewer, Provider, Registry, RenderRequest};
use ext_preview_heic::{HeicPreview, Library as Heif, Search};
use model::SelectionChange;
use platform::{ConfigDir, Fake};
use plugins_native::{Host, Library, MANIFEST_FILE, Options, PluginStatus, PluginToml, Source};
use tests::local;
use types::{CancelToken, Entry, EntryId};
use ui_egui::{EguiHost, Intent, RickUi, icons};

use crate::boundary::{library, shipped};

/// The plugin's library stem and extension id.
const STEM: &str = "ext_preview_heic";
const ID: &str = "preview-heic";

/// A portrait photo as an iPhone stores it, lying on its side with a turn.
const PORTRAIT: &[u8] = include_bytes!("../../ext-preview-heic/tests/fixtures/turned.heic");
/// A photo with a small picture of 256 by 192.
const LARGE: &[u8] = include_bytes!("../../ext-preview-heic/tests/fixtures/thumbnail.heic");
const AVIF: &[u8] = include_bytes!("../../ext-preview-image/tests/fixtures/plain.avif");

fn write(dir: &Path, name: &str, bytes: &[u8]) {
    fs::write(dir.join(name), bytes).unwrap_or_else(|e| panic!("{e}"));
}

/// The file of this machine's libheif, if it has one with its decoder.
fn libheif() -> Option<PathBuf> {
    match Heif::default().bind() {
        Ok(heif) => Some(heif.path().to_owned()),
        Err(missing) => {
            let required = std::env::var_os("RICK_REQUIRE_LIBHEIF").is_some();
            assert!(!required, "{}", missing.detail);
            eprintln!("libheif not installed; skipping: {}", missing.detail);
            None
        }
    }
}

fn jpeg() -> Vec<u8> {
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(64, 48, image::Rgb([20, 90, 170]))
        .write_to(&mut bytes, image::ImageFormat::Jpeg)
        .unwrap_or_else(|e| panic!("{e}"));
    bytes.into_inner()
}

/// The plugin as it ships, behind the C interface.
fn plugin() -> Arc<dyn Extension> {
    static PLUGIN: OnceLock<Arc<dyn Extension>> = OnceLock::new();
    let load = || shipped(STEM).unwrap_or_else(|| panic!("not for this platform"));
    Arc::clone(PLUGIN.get_or_init(load))
}

/// Installs the plugin into `plugins_dir` with the manifest the bundler
/// would write.
fn install(plugins_dir: &Path) -> PluginToml {
    let library = library(STEM);
    let mut toml = plugins_native::describe(library).unwrap_or_else(|e| panic!("{e}"));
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

/// The plugin loads through the host and takes a photo by its content,
/// whatever its name. An AVIF, a renamed JPEG and a film are not its own.
#[test]
fn the_heic_plugin_loads_through_the_host_and_takes_photos_only() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let plugins = dir.path().join("plugins");
    let toml = install(&plugins);
    assert_eq!(toml.id, ID);
    assert_eq!(toml.previews, ["heic"]);
    let host = Host::load(&Options {
        dirs: vec![(Source::BesideBinary, plugins)],
        disabled: Vec::new(),
        compiled_in: Vec::new(),
        trusted: None,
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

    let mut without = Registry::new();
    let mut with = Registry::new();
    for registry in [&mut without, &mut with] {
        for extension in [
            &ext_preview_image::ImagePreview::new() as &dyn Extension,
            &ext_preview_media::MediaPreview::new(),
            &ext_preview_hex::HexPreview::new(),
        ] {
            registry.load(extension).unwrap_or_else(|e| panic!("{e}"));
        }
    }
    for extension in host.extensions() {
        with.load(&*extension).unwrap_or_else(|e| panic!("{e}"));
    }
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let provider: Arc<dyn Provider> = Arc::new(vfs_local::LocalProvider::new(fake));
    let film = b"\0\0\0\x18ftypisom\0\0\0\0isommp42\0\0\0\x08mdat";
    for (name, bytes, before, after) in [
        ("photo.heic", PORTRAIT, "preview-hex", ID),
        ("photo.bin", LARGE, "preview-hex", ID),
        ("other.heic", AVIF, "preview-image", "preview-image"),
        ("jpeg.heic", &jpeg(), "preview-image", "preview-image"),
        ("film.heic", film, "preview-media", "preview-media"),
    ] {
        write(dir.path(), name, bytes);
        let (entry, bytes) = sniff(&provider, &dir.path().join(name));
        let id = |registry| picked(registry, &entry, &bytes).map(|p| p.id().0);
        assert_eq!(id(&without), Some(before), "{name}");
        assert_eq!(id(&with), Some(after), "{name}");
    }

    if libheif().is_some() {
        let path = dir.path().join("photo.heic");
        let (entry, bytes) = sniff(&provider, &path);
        let previewer = picked(&with, &entry, &bytes).unwrap_or_else(|| panic!("none"));
        let path = local(&path);
        let doc = previewer.open(&path, Arc::clone(&provider), CancelToken::new());
        let mut doc = runtime::block_on(doc).unwrap_or_else(|e| panic!("{e}"));
        let request = RenderRequest {
            width: 1000,
            height: 1000,
            scale: 1.0,
            dark: false,
        };
        match doc.render(0, request) {
            Ok(Frame::Rgba { width, height, .. }) => assert_eq!((width, height), (128, 192)),
            _ => panic!("no picture"),
        }
    }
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

/// Whether the pane's toolbar has this item, and whether it is on.
fn toolbar_item(harness: &Harness<'_, RickUi>, label: &str) -> Option<bool> {
    let items = harness.state().preview_toolbar();
    items.iter().find(|item| item.label == label)?.on
}

fn click_in_pane(harness: &mut Harness<'_, RickUi>, label: &str) {
    let pane = harness
        .state()
        .inspector_rect()
        .unwrap_or_else(|| panic!("no pane"));
    harness
        .get_all_by_label(label)
        .find(|node| pane.contains(node.rect().center()))
        .unwrap_or_else(|| panic!("no {label} in the pane"))
        .click();
    harness.step();
}

/// A portrait photo in the pane: upright, the footer, File info, *Fit* and
/// *1:1*; and a damaged one says so.
#[test]
fn a_portrait_photo_stands_upright_and_lists_its_camera_and_date() {
    if libheif().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    write(dir.path(), "IMG_0001.HEIC", PORTRAIT);
    write(dir.path(), "half.heic", &PORTRAIT[..PORTRAIT.len() / 4]);
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = window(&fake, dir.path(), vec![plugin()]);
    let shown = |slot: &ui_egui::preview::Slot| slot.has_frame() && !slot.rendering();
    select(&mut harness, "IMG_0001.HEIC", shown);
    assert_eq!(slot(&harness).previewer().map(|id| id.0), Some(ID));
    assert_eq!(slot(&harness).frame_size(0), Some((128, 192)));
    let status = harness.state().preview_status();
    assert!(status.starts_with("128 × 192 · HEIC · 1023 B"), "{status}");
    let sections = slot(&harness).sections();
    let value = |label: &str| {
        let mut rows = sections.iter().flat_map(|section| &section.rows);
        rows.find(|(known, _)| known == label)
            .map(|(_, value)| value.as_str())
    };
    assert_eq!(value("Dimensions"), Some("128 × 192"), "{sections:?}");
    assert_eq!(value("Camera"), Some("Apple"));
    assert_eq!(value("Model"), Some("iPhone 15"));
    assert_eq!(value("Taken"), Some("2025-06-01 14:30"));

    assert_eq!(toolbar_item(&harness, "Fit"), Some(true));
    assert_eq!(toolbar_item(&harness, "1:1"), Some(false));
    click_in_pane(&mut harness, icons::ACTUAL_SIZE);
    until(&mut harness, "shown one to one", |h| {
        slot(h).actual_size && shown(slot(h))
    });
    harness.step();
    assert_eq!(toolbar_item(&harness, "1:1"), Some(true));
    assert_eq!(slot(&harness).frame_size(0), Some((128, 192)));

    select(&mut harness, "half.heic", |slot| slot.error().is_some());
    let error = slot(&harness).error().unwrap_or_default();
    assert!(
        error.contains("this photo is damaged or incomplete"),
        "{error}"
    );
}

/// Without libheif the pane names it and the command that installs it, and
/// *Browse…* to the library shows the photo.
#[test]
fn without_libheif_the_pane_says_so_and_browsing_to_it_shows_the_photo() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    write(dir.path(), "photo.heic", PORTRAIT);
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    // The previewer looks in its setting alone: a machine without libheif.
    let alone = HeicPreview::with_search(Search::SettingOnly);
    let mut harness = window(&fake, dir.path(), vec![Arc::new(alone)]);
    select(&mut harness, "photo.heic", |slot| slot.content().is_some());
    let Some(ext::Content::MissingLibrary(missing)) = slot(&harness).content() else {
        panic!("the message, not a preview");
    };
    assert_eq!(missing.name, "libheif");
    for label in ["Needs libheif, which was not found", "Install", "Retry"] {
        assert!(
            harness.query_all_by_label(label).next().is_some(),
            "{label}"
        );
    }
    let download = harness.query_all_by_label("Download libheif").next();
    assert!(download.is_none(), "it is installed with a command");
    let status = harness.state().preview_status();
    assert!(status.contains("libheif not found"), "{status}");
    let setting = fake.config_dir().join("preview-heic.toml");
    assert!(!setting.exists(), "nothing written for a miss");

    // The system's loader gives a name and no file to browse to.
    let Some(library) = libheif().filter(|path| path.is_file()) else {
        return;
    };
    fake.answer_files(vec![library.clone()]);
    click_in_pane(&mut harness, "Browse…");
    until(&mut harness, "the photo shows", |h| {
        slot(h).frame_size(0).is_some()
    });
    assert_eq!(slot(&harness).frame_size(0), Some((128, 192)));
    let written = fs::read_to_string(&setting).unwrap_or_else(|e| panic!("{e}"));
    let name = library.file_name().unwrap_or_default().to_string_lossy();
    assert!(written.contains(&*name), "{written}");
}

/// The Icons view gets the photos: one from its small picture, one from
/// itself. The window asks for thumbnails too, and its answers may come
/// first.
#[test]
fn the_icons_view_shows_the_photos() {
    if libheif().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    write(dir.path(), "large.heic", LARGE);
    write(dir.path(), "portrait.heic", PORTRAIT);
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = window(&fake, dir.path(), vec![plugin()]);
    for (name, size) in [("large.heic", (96, 72)), ("portrait.heic", (64, 96))] {
        let id = id_of(&harness, name);
        let app = harness.state_mut().app_mut();
        let pane = app.model().focused;
        let mut events = Vec::new();
        app.handle(Command::Thumbnail { pane, id, size: 96 }, &mut events);
        let started = Instant::now();
        let frame = loop {
            app.poll(&mut events);
            let answer = events.drain(..).find_map(|event| match event {
                Event::Thumbnail {
                    id: of,
                    size: 96,
                    frame,
                } if of == id => Some(frame),
                _ => None,
            });
            if let Some(frame) = answer {
                break frame;
            }
            assert!(started.elapsed() < Duration::from_secs(60), "no answer");
            std::thread::sleep(Duration::from_millis(2));
        };
        match frame {
            Some(Frame::Rgba { width, height, .. }) => assert_eq!((width, height), size, "{name}"),
            other => panic!("{name}: no thumbnail: {other:?}"),
        }
    }
}
