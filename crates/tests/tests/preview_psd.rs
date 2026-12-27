//! Acceptance (issue 407): the Photoshop previewer. As a plugin it loads
//! through the host with the extensions its manifest claims and takes a file
//! by its content, which the hex previewer has when the plugin is not there.
//! In the window the merged picture shows fitted and at its own size, over
//! the checkerboard where it is transparent; a file without that picture and
//! one that is cut off say so; the Icons view shows the picture.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use app::{App, Command, Config, Event};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use ext::{Extension, Frame, Previewer, Provider, Registry, RenderRequest};
use ext_preview_psd::fixtures::{RGB, Sample};
use model::SelectionChange;
use platform::{ConfigDir, Fake};
use plugins_native::{Host, Library, MANIFEST_FILE, Options, PluginStatus, PluginToml, Source};
use tests::local;
use types::{CancelToken, Entry, EntryId};
use ui_egui::content::Drawn;
use ui_egui::{EguiHost, Intent, RickUi, icons};

/// The plugin's library stem and extension id.
const STEM: &str = "ext_preview_psd";
const ID: &str = "preview-psd";

/// A picture of one colour with a layer, transparent where `alpha` is given.
fn picture(size: (u32, u32), colour: [u8; 3], alpha: Option<u8>) -> Sample {
    let len = size.0 as usize * size.1 as usize;
    let channels = colour.into_iter().chain(alpha);
    let channels = channels.map(|value| vec![value; len]).collect();
    let mut sample = Sample::new(RGB, 8, size, channels).layers(&["Backdrop"]);
    sample.transparent = alpha.is_some();
    sample.packed = true;
    sample
}

fn write(dir: &Path, name: &str, bytes: &[u8]) {
    fs::write(dir.join(name), bytes).unwrap_or_else(|e| panic!("{e}"));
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

/// The plugin loads through the host, its manifest claims both extensions,
/// and it takes a file by its content; without it the file shows in hex as
/// before.
#[test]
fn the_photoshop_plugin_loads_through_the_host_and_opens_a_file() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let plugins = dir.path().join("plugins");
    let toml = install(&plugins);
    assert_eq!(toml.id, ID);
    assert_eq!(toml.previews, ["psd", "psb"]);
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

    let others: Vec<Arc<dyn Extension>> = vec![
        Arc::new(ext_preview_text::TextPreview::new()),
        Arc::new(ext_preview_image::ImagePreview::new()),
        Arc::new(ext_preview_hex::HexPreview::new()),
    ];
    let mut without = Registry::new();
    let mut with = Registry::new();
    for registry in [&mut without, &mut with] {
        for extension in &others {
            registry
                .load(&**extension)
                .unwrap_or_else(|e| panic!("{e}"));
        }
    }
    for extension in host.extensions() {
        with.load(&*extension).unwrap_or_else(|e| panic!("{e}"));
    }
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let provider: Arc<dyn Provider> = Arc::new(vfs_local::LocalProvider::new(fake));
    write(
        dir.path(),
        "red",
        &picture((40, 30), [200, 20, 10], None).bytes(),
    );
    let path = dir.path().join("red");
    let (entry, bytes) = sniff(&provider, &path);
    let before = picked(&without, &entry, &bytes).map(|p| p.id().0);
    assert_eq!(before, Some("preview-hex"));
    let previewer = picked(&with, &entry, &bytes).unwrap_or_else(|| panic!("none"));
    assert_eq!(previewer.id().0, ID);
    let mut doc =
        runtime::block_on(previewer.open(&local(&path), Arc::clone(&provider), CancelToken::new()))
            .unwrap_or_else(|e| panic!("{e}"));
    let request = RenderRequest {
        width: 20,
        height: 20,
        scale: 1.0,
        dark: false,
    };
    match doc.render(0, request) {
        Ok(Frame::Rgba {
            width: 20,
            height: 15,
            data,
        }) => assert_eq!(data[..4], [200, 20, 10, 255]),
        other => panic!("no picture: {other:?}"),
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

fn previewers() -> Vec<Arc<dyn Extension>> {
    vec![
        Arc::new(ext_preview_hex::HexPreview::new()),
        Arc::new(ext_preview_psd::PsdPreview::new()),
    ]
}

/// The squares of the checkerboard's darker colour.
fn squares(harness: &Harness<'_, RickUi>) -> usize {
    let dark = ui_egui::theme::scheme_of(&harness.ctx).bg_track;
    let shapes = &harness.output().shapes;
    let meshes = shapes.iter().filter_map(|s| match &s.shape {
        egui::Shape::Mesh(mesh) => Some(mesh),
        _ => None,
    });
    meshes
        .filter(|m| m.vertices.iter().all(|v| v.color == dark))
        .count()
}

/// The merged picture shows fitted and one to one, over the checkerboard
/// only where it is transparent, with its facts in the footer.
#[test]
fn the_merged_picture_shows_in_the_pane() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let large = picture((1600, 1200), [10, 120, 60], None).merged(true);
    write(dir.path(), "large.psd", &large.bytes());
    // Red at a half, mixed with white as Photoshop stores it.
    let mut half = picture((48, 32), [255, 127, 127], Some(128));
    half.large = true;
    write(dir.path(), "clear.psb", &half.bytes());
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = window(&fake, dir.path(), previewers());

    let framed = |slot: &ui_egui::preview::Slot| slot.has_frame();
    select(&mut harness, "large.psd", framed);
    assert_eq!(slot(&harness).previewer().map(|id| id.0), Some(ID));
    let (width, height) = slot(&harness)
        .frame_size(0)
        .unwrap_or_else(|| panic!("no frame"));
    // Shrunk, and the shape kept up to the rounding of a side.
    assert!(width < 1600, "{width}");
    assert!((width * 3).abs_diff(height * 4) <= 2, "{width} {height}");
    assert_eq!(squares(&harness), 0);
    let status = slot(&harness).status().to_vec();
    assert_eq!(
        status[..4],
        ["PSD", "1600 × 1200", "RGB 8-bit", "1 layer"],
        "{status:?}"
    );
    let layers = slot(&harness).sections().iter().find(|s| s.id == "layers");
    let names = layers.map(|section| section.rows.clone());
    assert_eq!(
        names,
        Some(vec![("Layer".to_owned(), "Backdrop".to_owned())])
    );

    let content = harness
        .state()
        .inspector_rect()
        .unwrap_or_else(|| panic!("pane"));
    harness
        .query_all_by_label(icons::for_icon(ext::Icon::ActualSize))
        .find(|node| content.contains(node.rect().center()))
        .unwrap_or_else(|| panic!("no 1:1 in the pane"))
        .click();
    until(&mut harness, "at its own size", |h| {
        slot(h).frame_size(0) == Some((1600, 1200))
    });

    select(&mut harness, "clear.psb", framed);
    assert_eq!(slot(&harness).frame_size(0), Some((48, 32)));
    assert!(squares(&harness) > 0);
}

/// A file without the merged picture says so and shows its thumbnail; one
/// that is cut off says that it is damaged.
#[test]
fn a_file_without_a_picture_says_so() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let mut thumbnail = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(160, 120, image::Rgb([20, 90, 170]))
        .write_to(&mut thumbnail, image::ImageFormat::Jpeg)
        .unwrap_or_else(|e| panic!("{e}"));
    let without = picture((400, 300), [255; 3], None)
        .merged(false)
        .thumbnail(thumbnail.get_ref());
    write(dir.path(), "without.psd", &without.bytes());
    let whole = picture((400, 300), [1, 2, 3], None).bytes();
    write(dir.path(), "half.psd", &whole[..whole.len() - 100]);
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = window(&fake, dir.path(), previewers());
    // The reason, the line before the thumbnail, and the thumbnail.
    select(&mut harness, "without.psd", |slot| {
        slot.content_drawn() == &Drawn::Document { blocks: 3 }
    });
    harness.get_by_label(
        "This file has no merged picture: it was saved in Photoshop without Maximize Compatibility.",
    );
    select(&mut harness, "half.psd", |slot| {
        slot.content_drawn() == &Drawn::Document { blocks: 1 }
    });
    harness.get_by_label("This file is damaged or incomplete.");
}

/// The Icons view gets the picture; without the plugin the file keeps the
/// icon of its type.
#[test]
fn the_icons_view_shows_the_picture() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let bytes = picture((400, 300), [20, 90, 170], None).bytes();
    write(dir.path(), "tide.psd", &bytes);
    let thumbnail = |extensions: Vec<Arc<dyn Extension>>| {
        let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
        let mut harness = window(&fake, dir.path(), extensions);
        let id = id_of(&harness, "tide.psd");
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
    match thumbnail(previewers()) {
        Some(Frame::Rgba {
            width: 96,
            height: 72,
            data,
        }) => assert_eq!(data[..4], [20, 90, 170, 255]),
        other => panic!("no thumbnail: {other:?}"),
    }
    let mut extensions = previewers();
    extensions.remove(1);
    assert!(thumbnail(extensions).is_none());
}
