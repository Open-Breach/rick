//! Acceptance (issue 406): the camera RAW previewer. As a plugin it loads
//! through the host with the extensions its manifest claims and takes a RAW
//! photo ahead of the image previewer, which has it as before when the
//! plugin is not there, and which keeps an ordinary TIFF. In the window the
//! largest embedded picture shows upright with *Fit* and *1:1*, the footer
//! says that it is a preview, File info has the camera and the date, and a
//! file without a picture or a damaged one says so; the Icons view shows the
//! photo.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use app::{App, Command, Config, Event};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use ext::{Extension, Frame, Previewer, Provider, Registry, RenderRequest};
use ext_preview_raw::fixtures::photo;
use model::SelectionChange;
use platform::{ConfigDir, Fake};
use plugins_native::{Host, Library, MANIFEST_FILE, Options, PluginStatus, PluginToml, Source};
use tests::local;
use types::{CancelToken, Entry, EntryId};
use ui_egui::{EguiHost, Intent, RickUi, icons};

/// The plugin's library stem and extension id.
const STEM: &str = "ext_preview_raw";
const ID: &str = "preview-raw";

/// The file names, one of each format.
const PHOTOS: [&str; 5] = ["a.cr2", "b.cr3", "c.nef", "d.arw", "e.dng"];

/// Writes one photo of each format, to be turned as `turn` says, and an
/// ordinary TIFF, `plain.tif`.
fn write_photos(dir: &Path, turn: u16) {
    for name in PHOTOS {
        fs::write(dir.join(name), photo(&name[2..], turn)).unwrap_or_else(|e| panic!("{e}"));
    }
    fs::write(dir.join("plain.tif"), tiff()).unwrap_or_else(|e| panic!("{e}"));
}

/// A TIFF that is no RAW photo.
fn tiff() -> Vec<u8> {
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(64, 48, image::Rgb([20, 90, 170]))
        .write_to(&mut bytes, image::ImageFormat::Tiff)
        .unwrap_or_else(|e| panic!("{e}"));
    bytes.into_inner()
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

/// The plugin loads through the host, its manifest claims the five formats,
/// and it opens each ahead of the image and the media previewer. Without it
/// the image previewer has those that start like a TIFF, as before, and an
/// ordinary TIFF is always its own.
#[test]
fn the_raw_plugin_loads_through_the_host_and_opens_every_format() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let plugins = dir.path().join("plugins");
    let toml = install(&plugins);
    assert_eq!(toml.id, ID);
    assert_eq!(toml.previews, ["cr2", "cr3", "nef", "arw", "dng"]);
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

    let mut without = Registry::new();
    let mut with = Registry::new();
    for registry in [&mut without, &mut with] {
        for extension in [
            &ext_preview_image::ImagePreview::new() as &dyn Extension,
            &ext_preview_media::MediaPreview::new(),
        ] {
            registry.load(extension).unwrap_or_else(|e| panic!("{e}"));
        }
    }
    for extension in host.extensions() {
        with.load(&*extension).unwrap_or_else(|e| panic!("{e}"));
    }
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let provider: Arc<dyn Provider> = Arc::new(vfs_local::LocalProvider::new(fake));
    write_photos(dir.path(), 6);
    for name in PHOTOS {
        let path = dir.path().join(name);
        let (entry, bytes) = sniff(&provider, &path);
        if !name.ends_with("cr3") {
            let before = picked(&without, &entry, &bytes).map(|p| p.id().0);
            assert_eq!(before, Some("preview-image"), "{name}");
        }
        let previewer = picked(&with, &entry, &bytes).unwrap_or_else(|| panic!("none"));
        assert_eq!(previewer.id().0, ID, "{name}");
        let path = local(&path);
        let doc = previewer.open(&path, Arc::clone(&provider), CancelToken::new());
        let mut doc = runtime::block_on(doc).unwrap_or_else(|e| panic!("{name}: {e}"));
        let request = RenderRequest {
            width: 1000,
            height: 1000,
            scale: 1.0,
            dark: false,
        };
        // The largest picture, a quarter to the right.
        match doc.render(0, request) {
            Ok(Frame::Rgba { width, height, .. }) => assert_eq!((width, height), (160, 240)),
            _ => panic!("{name}: no picture"),
        }
    }
    let (entry, bytes) = sniff(&provider, &dir.path().join("plain.tif"));
    let previewer = picked(&with, &entry, &bytes).map(|p| p.id().0);
    assert_eq!(previewer, Some("preview-image"));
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

fn raws() -> Vec<Arc<dyn Extension>> {
    vec![
        Arc::new(ext_preview_image::ImagePreview::new()),
        Arc::new(ext_preview_raw::RawPreview::new()),
    ]
}

/// Whether the pane's toolbar has this item, and whether it is on.
fn toolbar_item(harness: &Harness<'_, RickUi>, label: &str) -> Option<bool> {
    let items = harness.state().preview_toolbar();
    items.iter().find(|item| item.label == label)?.on
}

/// Every format in the pane: upright, the footer, File info, *Fit* and
/// *1:1*; and an ordinary TIFF previews as before.
#[test]
fn the_pane_shows_the_embedded_picture_and_says_so() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    write_photos(dir.path(), 6);
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = window(&fake, dir.path(), raws());
    let shown = |slot: &ui_egui::preview::Slot| slot.has_frame() && !slot.rendering();
    for (name, footer) in [
        ("a.cr2", "CR2 · 4000 × 6000 · preview 160 × 240"),
        ("b.cr3", "CR3 · 4000 × 6000 · preview 160 × 240"),
        ("c.nef", "NEF · 4040 × 6064 · preview 160 × 240"),
        ("d.arw", "ARW · 4000 × 6000 · preview 160 × 240"),
        ("e.dng", "DNG · 4000 × 6000 · preview 160 × 240"),
    ] {
        select(&mut harness, name, shown);
        assert_eq!(slot(&harness).previewer().map(|id| id.0), Some(ID));
        let status = harness.state().preview_status();
        assert!(status.starts_with(footer), "{name}: {status}");
        let (width, height) = slot(&harness)
            .frame_size(0)
            .unwrap_or_else(|| panic!("no frame"));
        assert!(height > width, "{name}: {width} × {height}");
        let sections = slot(&harness).sections();
        let value = |label: &str| {
            let mut rows = sections.iter().flat_map(|section| &section.rows);
            rows.find(|(known, _)| known == label)
                .map(|(_, value)| value.as_str())
        };
        assert!(value("Camera").is_some(), "{name}: {sections:?}");
        assert_eq!(value("Lens"), Some("Rick 24-70mm F2.8"), "{name}");
        assert_eq!(value("Exposure"), Some("1/250 s"), "{name}");
        assert_eq!(value("Taken"), Some("2026-11-06 12:34"), "{name}");
    }

    assert_eq!(toolbar_item(&harness, "Fit"), Some(true));
    assert_eq!(toolbar_item(&harness, "1:1"), Some(false));
    let pane = harness
        .state()
        .inspector_rect()
        .unwrap_or_else(|| panic!("pane"));
    harness
        .get_all_by_label(icons::ACTUAL_SIZE)
        .find(|node| pane.contains(node.rect().center()))
        .unwrap_or_else(|| panic!("no 1:1 in the pane"))
        .click();
    until(&mut harness, "shown one to one", |h| {
        slot(h).actual_size && shown(slot(h))
    });
    harness.step();
    assert_eq!(toolbar_item(&harness, "1:1"), Some(true));
    assert_eq!(slot(&harness).frame_size(0), Some((160, 240)));

    select(&mut harness, "plain.tif", shown);
    let previewer = slot(&harness).previewer().map(|id| id.0);
    assert_eq!(previewer, Some("preview-image"));
}

/// A file without an embedded picture says so, and one cut short says that
/// it is damaged.
#[test]
fn a_file_without_a_picture_and_a_damaged_one_say_so() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    fs::write(dir.path().join("none.dng"), tiff()).unwrap_or_else(|e| panic!("{e}"));
    let whole = photo("nef", 1);
    fs::write(dir.path().join("half.nef"), &whole[..whole.len() / 2])
        .unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = window(&fake, dir.path(), raws());
    for (name, message) in [
        (
            "none.dng",
            "this DNG file has no embedded picture that could be shown",
        ),
        ("half.nef", "this NEF file is damaged or incomplete"),
    ] {
        select(&mut harness, name, |slot| slot.error().is_some());
        let error = slot(&harness).error().unwrap_or_default().to_owned();
        assert!(error.contains(message), "{error}");
    }
}

/// The Icons view gets the photo, from the embedded picture that is large
/// enough.
#[test]
fn the_icons_view_shows_the_photo() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    write_photos(dir.path(), 1);
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = window(&fake, dir.path(), raws());
    for name in PHOTOS {
        let id = id_of(&harness, name);
        let app = harness.state_mut().app_mut();
        let pane = app.model().focused;
        let mut events = Vec::new();
        app.handle(Command::Thumbnail { pane, id, size: 96 }, &mut events);
        let started = Instant::now();
        let frame = loop {
            app.poll(&mut events);
            let answer = events.drain(..).find_map(|event| match event {
                Event::Thumbnail { frame, .. } => Some(frame),
                _ => None,
            });
            if let Some(frame) = answer {
                break frame;
            }
            assert!(started.elapsed() < Duration::from_secs(60), "no answer");
            std::thread::sleep(Duration::from_millis(2));
        };
        match frame {
            Some(Frame::Rgba {
                width: 96,
                height: 64,
                data,
            }) => {
                // The first quarter is red.
                assert!(
                    data[0] > 200 && data[1] < 60 && data[2] < 60,
                    "{name}: {:?}",
                    &data[..4]
                );
            }
            other => panic!("{name}: no thumbnail: {other:?}"),
        }
    }
}
