//! Acceptance (issue 404): the e-book previewer. As a plugin it loads
//! through the host with the extension its manifest claims and takes an EPUB
//! ahead of the archive previewer, which has it as before when the plugin is
//! not there; the file list still enters it as an archive. In the window the
//! cover and every chapter can be picked, a picture of the book shows where
//! it stands, *Copy* puts the chapter's text on the clipboard, and the Icons
//! view shows the cover.

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use app::{App, Command, Config, Event};
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use ext::{Content, Extension, Frame, Previewer, Provider, Registry};
use model::SelectionChange;
use platform::{ConfigDir, Fake};
use plugins_native::{Host, Library, MANIFEST_FILE, Options, PluginStatus, PluginToml, Source};
use tests::local;
use types::{CancelToken, Entry, EntryId, Location, ProviderId};
use ui_egui::content::Drawn;
use ui_egui::{EguiHost, Intent, RickUi};
use zip::CompressionMethod;
use zip::write::SimpleFileOptions;

/// The plugin's library stem and extension id.
const STEM: &str = "ext_preview_ebook";
const ID: &str = "preview-ebook";

/// A picture of one colour.
fn png(width: u32, height: u32, colour: [u8; 3]) -> Vec<u8> {
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(width, height, image::Rgb(colour))
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap_or_else(|e| panic!("{e}"));
    bytes.into_inner()
}

/// Writes a book of two chapters with a cover: the first has a picture of
/// the book and one from the web, the second a table with a picture in it.
fn write_book(path: &Path, encryption: Option<&str>) {
    let container =
        br#"<container><rootfiles><rootfile full-path="book.opf"/></rootfiles></container>"#;
    let opf = br#"<package version="3.0"><metadata><dc:title>The Tide</dc:title><dc:creator>Mara Lind</dc:creator><dc:language>en</dc:language></metadata>
<manifest><item id="nav" href="nav.xhtml" properties="nav"/><item id="one" href="text/one.xhtml"/><item id="two" href="text/two.xhtml"/><item id="cover" href="cover.png" media-type="image/png" properties="cover-image"/></manifest>
<spine><itemref idref="one"/><itemref idref="two"/></spine></package>"#;
    let nav = br#"<html><body><nav epub:type="toc"><ol><li><a href="text/one.xhtml">First light</a></li><li><a href="text/two.xhtml">Low water</a></li></ol></nav></body></html>"#;
    let one = br#"<html><body><h1>First light</h1><p>The boats <b>came in</b>.</p><p>A line with <img src="../map.png" alt="the map"/> in it.</p><p><img src="https://example.org/spy.png" alt="from the web"/></p></body></html>"#;
    let two = br#"<html><body><h1>Low water</h1><table><tr><td>Port</td><td><img src="../map.png" alt="a small map"/></td></tr></table></body></html>"#;
    let cover = png(240, 320, [20, 90, 170]);
    let map = png(40, 20, [200, 60, 20]);
    let mut files: Vec<(&str, &[u8])> = vec![
        ("mimetype", b"application/epub+zip"),
        ("META-INF/container.xml", container),
        ("book.opf", opf),
        ("nav.xhtml", nav),
        ("text/one.xhtml", one),
        ("text/two.xhtml", two),
        ("cover.png", &cover),
        ("map.png", &map),
    ];
    files.extend(encryption.map(|text| ("META-INF/encryption.xml", text.as_bytes())));
    let file = fs::File::create(path).unwrap_or_else(|e| panic!("{e}"));
    let mut zip = zip::ZipWriter::new(file);
    for (name, bytes) in files {
        let method = match name {
            "mimetype" => CompressionMethod::Stored,
            _ => CompressionMethod::Deflated,
        };
        zip.start_file(
            name,
            SimpleFileOptions::default().compression_method(method),
        )
        .unwrap_or_else(|e| panic!("{e}"));
        zip.write_all(bytes).unwrap_or_else(|e| panic!("{e}"));
    }
    zip.finish().unwrap_or_else(|e| panic!("{e}"));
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

/// The plugin loads through the host, its manifest claims EPUB, and it opens
/// one ahead of the archive previewer, which has it without the plugin.
#[test]
fn the_ebook_plugin_loads_through_the_host_and_opens_an_epub() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let plugins = dir.path().join("plugins");
    let toml = install(&plugins);
    assert_eq!(toml.id, ID);
    assert_eq!(toml.previews, ["epub"]);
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

    let archive = ext_preview_archive::ArchivePreview::new();
    let mut without = Registry::new();
    let mut with = Registry::new();
    for registry in [&mut without, &mut with] {
        registry.load(&archive).unwrap_or_else(|e| panic!("{e}"));
    }
    for extension in host.extensions() {
        with.load(&*extension).unwrap_or_else(|e| panic!("{e}"));
    }
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let provider: Arc<dyn Provider> = Arc::new(vfs_local::LocalProvider::new(fake));
    let path = dir.path().join("tide.epub");
    write_book(&path, None);
    let (entry, bytes) = sniff(&provider, &path);
    let before = picked(&without, &entry, &bytes).map(|p| p.id().0);
    assert_eq!(before, Some("preview-archive"));
    let previewer = picked(&with, &entry, &bytes).unwrap_or_else(|| panic!("none"));
    assert_eq!(previewer.id().0, ID);
    let doc =
        runtime::block_on(previewer.open(&local(&path), Arc::clone(&provider), CancelToken::new()))
            .unwrap_or_else(|e| panic!("{e}"));
    let Some(Content::Document(document)) = doc.content() else {
        panic!("no document");
    };
    assert_eq!(document.text(), "The Tide\n\nMara Lind");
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

fn books() -> Vec<Arc<dyn Extension>> {
    vec![
        Arc::new(ext_preview_archive::ArchivePreview::new()),
        Arc::new(ext_preview_ebook::EbookPreview::new()),
        Arc::new(ext_vfs_archive::ArchiveExtension::new()),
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

/// Picks a part of the book through the switcher.
fn pick(harness: &mut Harness<'_, RickUi>, part: &str) {
    harness
        .get_by_role_and_label(Role::ComboBox, "Chapter")
        .click();
    for _ in 0..3 {
        harness.step();
    }
    harness.get_by_role_and_label(Role::CheckBox, part).click();
    until(harness, part, |h| {
        !slot(h).choosing()
            && h.get_by_role_and_label(Role::ComboBox, "Chapter")
                .accesskit_node()
                .value()
                .as_deref()
                == Some(part)
    });
    harness.step();
    harness.step();
}

#[test]
fn every_chapter_can_be_picked_and_copied() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    write_book(&dir.path().join("tide.epub"), None);
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = window(&fake, dir.path(), books());
    let shown = |slot: &ui_egui::preview::Slot| slot.content_drawn() != &Drawn::None;
    select(&mut harness, "tide.epub", shown);
    assert_eq!(slot(&harness).previewer().map(|id| id.0), Some(ID));
    // The title, the author and the cover.
    assert_eq!(
        slot(&harness).content_drawn(),
        &Drawn::Document { blocks: 3 }
    );
    let cover = |h: &Harness<'_, RickUi>| {
        h.query_all_by_role(Role::Image)
            .map(|node| node.rect().size())
            .any(|size| size == egui::vec2(240.0, 320.0))
    };
    assert!(cover(&harness));
    for text in ["The Tide", "EPUB 3", "2 chapters"] {
        assert!(
            harness.query_all_by_label_contains(text).next().is_some(),
            "{text}"
        );
    }
    // A document has no size to fit or to show one to one.
    assert!(harness.query_by_label("Fit").is_none());
    assert!(harness.query_by_label("1:1").is_none());
    assert_eq!(copied(&mut harness, &fake), "The Tide\n\nMara Lind");

    pick(&mut harness, "First light");
    assert!(!cover(&harness));
    // The book's picture stands in its line at its size; the one from the
    // web is its alt text.
    let map = harness.get_by_role_and_label(Role::Image, "the map").rect();
    assert_eq!(map.size(), egui::vec2(40.0, 20.0));
    let before = harness.get_by_label("A line with ").rect();
    assert!(before.right() <= map.left() + 1.0 && before.y_range().intersects(map.y_range()));
    assert!(
        harness
            .query_by_role_and_label(Role::Image, "from the web")
            .is_none()
    );
    assert!(
        harness
            .query_all_by_label_contains("from the web")
            .next()
            .is_some()
    );
    assert_eq!(
        copied(&mut harness, &fake),
        "First light\n\nThe boats came in.\n\nA line with the map in it.\n\nfrom the web"
    );

    pick(&mut harness, "Low water");
    harness.get_by_role_and_label(Role::Image, "a small map");
    assert_eq!(
        copied(&mut harness, &fake),
        "Low water\n\nPort\ta small map"
    );
}

/// A book whose text is encrypted shows its cover and says so; one cut off
/// or damaged says that it is damaged.
#[test]
fn a_protected_and_a_damaged_book_say_so() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let locked = ["text/one.xhtml", "text/two.xhtml"]
        .iter()
        .map(|file| {
            format!(
                r#"<EncryptedData><EncryptionMethod Algorithm="http://www.w3.org/2001/04/xmlenc#aes256-cbc"/><CipherData><CipherReference URI="{file}"/></CipherData></EncryptedData>"#
            )
        })
        .collect::<Vec<_>>().concat();
    let locked = format!("<encryption>{locked}</encryption>");
    let path = dir.path().join("locked.epub");
    write_book(&path, Some(&locked));
    let whole = fs::read(&path).unwrap_or_else(|e| panic!("{e}"));
    fs::write(dir.path().join("half.epub"), &whole[..whole.len() / 2])
        .unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = window(&fake, dir.path(), books());
    select(&mut harness, "locked.epub", |slot| {
        slot.content_drawn() == &Drawn::Document { blocks: 4 }
    });
    harness.get_by_label("The text of this book is protected (DRM), so it cannot be shown.");
    assert!(
        harness
            .query_by_role_and_label(Role::ComboBox, "Chapter")
            .is_none()
    );
    select(&mut harness, "half.epub", |slot| slot.error().is_some());
    let error = slot(&harness).error().unwrap_or_default().to_owned();
    assert!(error.contains("damaged or incomplete"), "{error}");
}

/// The file list still enters the book as an archive, and without the plugin
/// the pane lists its files.
#[test]
fn an_epub_is_still_an_archive() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let path = dir.path().join("tide.epub");
    write_book(&path, None);
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = window(&fake, dir.path(), books());
    let pane = harness.state().app().model().focused;
    harness.state_mut().app_mut().handle(
        Command::Navigate {
            pane,
            to: Location::new(ProviderId::ARCHIVE, platform::paths::from_path(&path)),
        },
        &mut Vec::new(),
    );
    until(&mut harness, "inside the book", |h| {
        let model = h.state().app().model();
        model
            .active_tab(pane)
            .is_some_and(|(_, t)| t.listing.rows().any(|e| e.name == "book.opf"))
    });

    let mut extensions = books();
    extensions.remove(1);
    let mut harness = window(&fake, dir.path(), extensions);
    select(&mut harness, "tide.epub", |slot| {
        matches!(slot.content_drawn(), Drawn::Listing { .. })
    });
}

/// The Icons view gets the cover; without the plugin it keeps the type's
/// icon.
#[test]
fn the_icons_view_shows_the_cover() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    write_book(&dir.path().join("tide.epub"), None);
    let thumbnail = |extensions: Vec<Arc<dyn Extension>>| {
        let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
        let mut harness = window(&fake, dir.path(), extensions);
        let id = id_of(&harness, "tide.epub");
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
    match thumbnail(books()) {
        Some(Frame::Rgba {
            width: 72,
            height: 96,
            data,
        }) => assert_eq!(data[..4], [20, 90, 170, 255]),
        other => panic!("no thumbnail: {other:?}"),
    }
    let mut extensions = books();
    extensions.remove(1);
    assert!(thumbnail(extensions).is_none());
}
