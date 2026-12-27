//! The previewers that have moved behind the C interface
//! (specs/plugin-boundary.md, issue 393): each shows every file as it does
//! when it is asked directly, with its controls and what the pane lays out.

use std::io::Write as _;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use ext::{
    Content, ControlValue, Extension, Frame, Gesture, PreviewControl, PreviewDoc, Previewer,
    Registry, RenderRequest, SettingsStore, Value,
};
use ext_preview_3d::fixtures as meshes;
use ext_preview_archive::fixtures as archives;
use platform::Fake;
use plugins_native::{Host, Options, PluginStatus, Source};
use tests::local;
use types::{CancelToken, Error, ExtId};
use vfs_local::LocalProvider;

use crate::boundary::{
    REQUEST, install_library, install_moved, library, preview, registry, says_the_same,
};
use crate::plugins::install_shared;
use crate::preview_ebook::write_book;

/// Settings in memory.
#[derive(Default)]
struct Memory(Mutex<Vec<(String, Value)>>);

impl SettingsStore for Memory {
    fn get(&self, ext: ExtId, key: &str) -> Option<Value> {
        let key = format!("{}.{key}", ext.0);
        let values = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let found = values.iter().find(|(this, _)| *this == key);
        found.map(|(_, value)| value.clone())
    }

    fn set(&self, ext: ExtId, key: &str, value: Value) -> Result<(), Error> {
        let key = format!("{}.{key}", ext.0);
        let mut values = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        values.retain(|(this, _)| *this != key);
        values.push((key, value));
        Ok(())
    }
}

/// The plugin of the crate `stem` behind the interface, and `extension`,
/// the same one of this process, with the same services.
fn both(
    stem: &str,
    extension: &dyn Extension,
    settings: &Arc<Memory>,
) -> (tempfile::TempDir, Host, [Registry; 2]) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    install_library(dir.path(), library(stem));
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let settings = Arc::clone(settings) as Arc<dyn SettingsStore>;
    let host = Host::load(&Options {
        dirs: vec![(Source::BesideBinary, dir.path().to_owned())],
        platform: Some(Arc::clone(&fake) as _),
        settings: Some(Arc::clone(&settings)),
        ..Options::default()
    });
    let there = registry(&host, extension.manifest().id.0);
    let mut here = Registry::with_host(platform::lend(fake)).with_settings_store(settings);
    here.load(extension).unwrap_or_else(|e| panic!("{e}"));
    (dir, host, [there, here])
}

/// What the Icons view asks for.
const ICON: RenderRequest = RenderRequest {
    width: 96,
    height: 96,
    scale: 1.0,
    dark: false,
};

/// Shows `path` with the previewer of each that takes it, and compares what
/// they say, their pictures for the Icons view, and all of it again with
/// every toggle the other way, after every gesture and button, and with
/// every part. Returns the content.
fn compare(registries: &[Registry; 2], path: &Path) -> Option<Content> {
    let name = path.display().to_string();
    runtime::block_on(async {
        let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
        let files: Arc<dyn ext::Provider> = Arc::new(LocalProvider::new(fake));
        let entry = files.stat(&local(path)).await;
        let entry = entry.unwrap_or_else(|e| panic!("{e}"));
        let sniff = std::fs::read(path).unwrap_or_else(|e| panic!("{e}"));
        let sniff = &sniff[..sniff.len().min(4096)];
        let [there, here] = registries.each_ref().map(Registry::previewers);
        assert_eq!(there.len(), here.len());
        let scores = |of: &[Arc<dyn Previewer>]| -> Vec<_> {
            let score = |p: &Arc<dyn Previewer>| (p.id(), p.reads(), p.score(&entry, sniff));
            of.iter().map(score).collect()
        };
        assert_eq!(scores(there), scores(here), "{name}");
        let best = (0..here.len()).max_by_key(|n| here[*n].score(&entry, sniff));
        let best = best.unwrap_or_else(|| panic!("no previewer"));
        let (mut there, mut here) = match (
            preview(&*there[best], path).await,
            preview(&*here[best], path).await,
        ) {
            (Ok(there), Ok(here)) => (there, here),
            (Err(there), Err(here)) => {
                assert_eq!(there.to_string(), here.to_string(), "{name}");
                return None;
            }
            (there, here) => panic!("{name}: {:?} and {:?}", there.err(), here.err()),
        };
        says_the_same(&mut *there, &mut *here, &name);
        let [small, wanted] = [&mut there, &mut here].map(|doc| {
            let picture = doc.thumbnail(ICON);
            picture.map_err(|e| e.to_string())
        });
        assert!(small == wanted, "{name}: another picture");
        for control in here.controls() {
            let moved = ControlValue::Delta { x: 31.5, y: -12.25 };
            let (id, values) = match control {
                PreviewControl::Toggle { id, on, .. } => {
                    (id, vec![ControlValue::Bool(!on), ControlValue::Bool(on)])
                }
                PreviewControl::Pointer { id, gesture, .. } => match gesture {
                    Gesture::Drag | Gesture::Wheel => (id, vec![moved]),
                    Gesture::DoubleClick => (id, vec![ControlValue::Pressed]),
                },
                PreviewControl::Button { id, .. } => (id, vec![ControlValue::Pressed]),
                PreviewControl::Choice { id, names, .. } => {
                    let part = |index| ControlValue::Choice {
                        index,
                        cancel: CancelToken::new(),
                    };
                    // The first one last.
                    (id, (0..names.len()).rev().map(part).collect())
                }
                _ => panic!("{name}: a control that is not carried"),
            };
            for value in values {
                let set = [&mut there, &mut here].map(|doc| {
                    let set = doc.set_control(id, value.clone());
                    set.map_err(|e| e.to_string())
                });
                assert_eq!(set[0], set[1], "{name}");
                let part = matches!(value, ControlValue::Choice { .. });
                assert!(part || set[0].is_ok(), "{name}: {set:?}");
                says_the_same(&mut *there, &mut *here, &name);
            }
        }
        here.content()
    })
}

fn write(dir: &Path, name: &str, bytes: &[u8]) -> std::path::PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap_or_else(|e| panic!("{e}"));
    path
}

#[test]
fn icons_show_what_they_show_without_the_interface() {
    let icons = ext_preview_icons::IconsPreview::new();
    let (_dir, _host, both) = both("ext_preview_icons", &icons, &Arc::default());
    let fixtures =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../ext-preview-icons/tests/fixtures");
    let mut shown = 0;
    for file in std::fs::read_dir(fixtures).unwrap_or_else(|e| panic!("{e}")) {
        let path = file.unwrap_or_else(|e| panic!("{e}")).path();
        if path.extension().is_some_and(|e| e != "md") {
            assert!(compare(&both, &path).is_none());
            shown += 1;
        }
    }
    assert!(shown >= 7, "{shown}");
}

#[test]
fn documents_and_tables_show_what_they_show_without_the_interface() {
    let markup = ext_preview_markup::MarkupPreview::new();
    let (_dir, _host, both) = both("ext_preview_markup", &markup, &Arc::default());
    let files = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let dir = files.path();
    let mut picture = std::io::Cursor::new(Vec::new());
    let pixels = image::RgbaImage::from_fn(9, 5, |x, y| {
        image::Rgba([
            if x > 4 { 200 } else { 0 },
            if y > 2 { 90 } else { 9 },
            7,
            200,
        ])
    });
    pixels
        .write_to(&mut picture, image::ImageFormat::Png)
        .unwrap_or_else(|e| panic!("{e}"));
    write(dir, "picture.png", picture.get_ref());
    let markdown = write(dir, "all.md", crate::previewers::ALL_MARKDOWN.as_bytes());
    let Some(Content::Document(document)) = compare(&both, &markdown) else {
        panic!("no document");
    };
    // The picture has been read, so it has crossed.
    assert!(
        format!("{document:?}").contains("data: Some"),
        "{document:?}"
    );
    let html = "<h1>Hi &amp; there</h1><p>Text <b>bold</b><br><a href=\"https://a.example\">a \
                link</a> <img src=\"picture.png\" alt=\"Alt\"></p><ol start=3><li>a<ul><li>b\
                </ul></ol><table><tr><th>A<tr><td>1</table>";
    let html = write(dir, "page.html", html.as_bytes());
    assert!(matches!(compare(&both, &html), Some(Content::Document(_))));

    // Some rows are shorter, some longer, some have the odd cell.
    let row = |row: u32| match row % 4 {
        0 => format!("n{row}\n\n"),
        1 => format!("n{row},{row},\"a, \"\"b\"\"\nc\",more\n"),
        2 => format!("n{row},,ü\n"),
        _ => format!("n{row},{row},x\n"),
    };
    let rows = "name,age,note\n".to_owned() + &(0..5000).map(row).collect::<String>();
    for (name, text) in [
        ("a.csv", rows.as_str()),
        ("empty.csv", ""),
        ("a.tsv", "a\tb\n1\t2\n"),
    ] {
        compare(&both, &write(dir, name, text.as_bytes()));
    }
    let large = compare(&both, &dir.join("a.csv"));
    assert!(matches!(large, Some(Content::Grid(grid)) if grid.rows() == 6250));
}

/// What is clicked while a frame is drawn is set when it is there, also a
/// toggle that the one before it took away.
#[test]
fn a_toggle_that_is_hidden_again_can_still_be_set() {
    let markup = ext_preview_markup::MarkupPreview::new();
    let (_dir, _host, both) = both("ext_preview_markup", &markup, &Arc::default());
    let files = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let path = write(files.path(), "page.html", b"<p>one</p><p>two</p>");
    for registry in &both {
        let mut previewers = registry.previewers().iter();
        let html = previewers.find(|p| p.id() == ext_preview_markup::HtmlPreviewer.id());
        let html = html.unwrap_or_else(|| panic!("no previewer"));
        let mut doc = runtime::block_on(preview(&**html, &path)).unwrap_or_else(|e| panic!("{e}"));
        let mut set = |id, on| {
            doc.set_control(id, ControlValue::Bool(on))
                .unwrap_or_else(|e| panic!("{e}"));
            let toggle = |control| match control {
                PreviewControl::Toggle { id, on, .. } => (id, on),
                other => panic!("{other:?}"),
            };
            doc.controls().into_iter().map(toggle).collect::<Vec<_>>()
        };
        let rendered = ext_preview_markup::RENDERED;
        let source = set(rendered, false);
        let [_, (pretty, false)] = source[..] else {
            panic!("{source:?}");
        };
        assert_eq!(set(rendered, true), [(rendered, true)]);
        set(pretty, true);
        assert_eq!(set(rendered, false), [(rendered, false), (pretty, true)]);
    }
}

#[test]
fn archives_show_what_they_show_without_the_interface() {
    let archive = ext_preview_archive::ArchivePreview::new();
    let settings = Arc::<Memory>::default();
    let (_dir, _host, both) = both("ext_preview_archive", &archive, &settings);
    let files = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let dir = files.path();
    let tar = archives::sample_tar(4096);
    for (name, bytes) in [
        ("a.zip", archives::sample_zip()),
        ("large.zip", archives::big_zip(10_000)),
        ("a.tar", tar.clone()),
        ("a.tar.gz", archives::gzip(&tar)),
        ("a.7z", archives::sample_7z(false, false)),
        ("secret.7z", archives::sample_7z(true, true)),
        ("a.rar", archives::sample_rar()),
        ("a.iso", archives::sample_iso(true)),
        ("cut.zip", archives::sample_zip()[..60].to_vec()),
    ] {
        compare(&both, &write(dir, name, &bytes));
    }
    // A disk image is read with the 7-Zip library, which the setting of
    // the other plugin names. This is none, so the search goes on, and what
    // it finds is stored.
    let image = ext_vfs_archive::fixtures::vhdx(&ext_vfs_archive::fixtures::fat12_image());
    let image = write(dir, "disk.vhdx", &image);
    let named = dir.join("no-library").display().to_string();
    let setting = (ext_vfs_archive::ID, ext_vfs_archive::LIBRARY_SETTING);
    let set = || settings.set(setting.0, setting.1, Value::Text(named.clone()));
    // The plugin alone first, so that what is stored comes from it.
    set().unwrap_or_else(|e| panic!("{e}"));
    let there = runtime::block_on(preview(&*both[0].previewers()[0], &image));
    let there = there.unwrap_or_else(|e| panic!("{e}")).content();
    let stored = settings.get(setting.0, setting.1);
    let found = !matches!(there, Some(Content::MissingLibrary(_)));
    assert_eq!(stored != Some(Value::Text(named.clone())), found);
    set().unwrap_or_else(|e| panic!("{e}"));
    match compare(&both, &image) {
        Some(Content::MissingLibrary(missing)) => {
            assert!(missing.detail.contains("no-library"), "{missing:?}");
            assert_eq!(missing.setting, setting);
        }
        Some(Content::Listing(listing)) => {
            assert_eq!(listing.entries.len(), 3);
        }
        _ => panic!("neither a list nor the message"),
    }
    // With the library named, both list the image.
    let Some(library) = crate::providers::sevenzip_library() else {
        return;
    };
    let library = Value::Text(library.display().to_string());
    settings
        .set(setting.0, setting.1, library)
        .unwrap_or_else(|e| panic!("{e}"));
    match compare(&both, &image) {
        Some(Content::Listing(listing)) => assert_eq!(listing.entries.len(), 3),
        _ => panic!("the named library lists the image"),
    }
}

/// The first frame of `doc`, or why there is none.
fn frame(doc: &mut dyn PreviewDoc) -> Frame {
    let request = RenderRequest {
        width: 160,
        height: 120,
        scale: 1.0,
        dark: true,
    };
    doc.render(0, request).unwrap_or_else(|e| panic!("{e}"))
}

#[test]
fn models_show_what_they_show_without_the_interface() {
    let models = ext_preview_3d::Preview3d::new();
    let settings = Arc::<Memory>::default();
    let (_dir, _host, both) = both("ext_preview_3d", &models, &settings);
    let files = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let dir = files.path();
    let [there, here] = both.each_ref().map(|r| r.settings_schemas().to_vec());
    assert_eq!(there, here);
    assert_eq!(there.len(), 1);
    let cube = write(dir, "cube.stl", &meshes::cube_stl_ascii(10.0));
    // Which adapter draws is said once it has drawn: here another test may
    // have done so already. And a drag turns the model: what is compared
    // below is not twice the same picture.
    for registry in &both {
        let mut doc = runtime::block_on(preview(&*registry.previewers()[0], &cube))
            .unwrap_or_else(|e| panic!("{e}"));
        let before = frame(&mut *doc);
        doc.set_control(
            ext_preview_3d::ORBIT,
            ControlValue::Delta { x: 90.0, y: 20.0 },
        )
        .unwrap_or_else(|e| panic!("{e}"));
        let turned = frame(&mut *doc);
        match before {
            Frame::Rgba { .. } => assert_ne!(before, turned),
            _ => assert_eq!(before, turned),
        }
    }
    let (cubes, materials) = meshes::three_cubes_obj();
    write(dir, meshes::OBJ_MATERIALS, &materials);
    let assembly = meshes::step::assembly();
    for (name, bytes) in [
        ("cube.stl", meshes::cube_stl_ascii(10.0)),
        ("cubes.obj", cubes),
        ("cube.3mf", meshes::cube_3mf(2.0, "centimeter")),
        ("notes.stl", b"nothing like a model".to_vec()),
        ("assembly.stp", assembly.clone()),
        ("cut.stp", assembly[..assembly.len() / 2].to_vec()),
    ] {
        assert!(compare(&both, &write(dir, name, &bytes)).is_none());
    }
    // The budget is asked for at every open.
    let torus = write(dir, "torus.stl", &meshes::torus_stl(3_000));
    for (budget, cut) in [(1_000, true), (5_000, false)] {
        settings
            .set(
                ext_preview_3d::ID,
                "triangle_budget",
                Value::Integer(budget),
            )
            .unwrap_or_else(|e| panic!("{e}"));
        compare(&both, &torus);
        let doc = runtime::block_on(preview(&*both[0].previewers()[0], &torus));
        let status = doc.unwrap_or_else(|e| panic!("{e}")).status();
        let says = status.iter().any(|fact| fact.starts_with("decimated to"));
        assert_eq!(says, cut, "{status:?}");
    }
}

/// Office files, converted where LibreOffice and pdfium are and with the
/// hint what is missing where they are not. The conversions of two copies of
/// the plugin would be in each other's way (`previewers.rs` has another).
#[test]
#[serial_test::serial(libreoffice)]
fn office_files_show_what_they_show_without_the_interface() {
    use ext_preview_office::{ID, Kind, OfficePreview, fixtures};
    let settings = Arc::<Memory>::default();
    let (_dir, _host, both) = both("ext_preview_office", &OfficePreview::new(), &settings);
    let files = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let [there, here] = both.each_ref().map(|r| r.settings_schemas().to_vec());
    assert_eq!(there, here);
    assert_eq!(there.len(), 1);
    let mut all: Vec<_> = Kind::ALL
        .into_iter()
        .map(|kind| {
            let name = format!("report.{}", kind.extension());
            (name, fixtures::sample(kind, "Report", "Ada", 3))
        })
        .collect();
    let cut = all[0].1.len() / 2;
    all.push(("cut.docx".to_owned(), all[0].1[..cut].to_vec()));
    all.push(("notes.docx".to_owned(), b"nothing like a document".to_vec()));
    for (name, bytes) in &all {
        let path = write(files.path(), name, bytes);
        // The first look converts and says so, those after it are from the
        // cache, which both share.
        let first = runtime::block_on(preview(&*both[0].previewers()[0], &path));
        drop(first.unwrap_or_else(|e| panic!("{name}: {e}")));
        compare(&both, &path);
    }
    // The program that was found is written into the setting.
    let found = settings.get(ID, "soffice");
    assert_eq!(found.is_some(), ext_preview_office::available());
}

/// Music and films: their facts everywhere, and what they show and play
/// where GStreamer is built in.
#[test]
fn media_files_show_what_they_show_without_the_interface() {
    use ext_preview_media::{MediaPreview, fixtures};
    let settings = Arc::<Memory>::default();
    let (_dir, _host, both) = both("ext_preview_media", &MediaPreview::new(), &settings);
    let files = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let dir = files.path();
    let tone = fixtures::sample_wav(1.0, 8000, 440.0);
    for (name, bytes) in [
        ("tone.wav", tone.as_slice()),
        ("cut.wav", &tone[..tone.len() / 2]),
    ] {
        assert!(compare(&both, &write(dir, name, bytes)).is_none());
    }
    // What is no film. Which of its reasons GStreamer gives for it is a
    // matter of time, so they are not compared.
    let noise: Vec<u8> = (0..4000_u32).map(|i| ((i * 37 + 11) % 251) as u8).collect();
    let noise = write(dir, "noise.mp4", &noise);
    let [there, here] = both.each_ref().map(|registry| {
        let doc = runtime::block_on(preview(&*registry.previewers()[0], &noise));
        let mut doc = doc.unwrap_or_else(|e| panic!("{e}"));
        assert!(doc.transport().is_none());
        assert!(matches!(doc.render(0, REQUEST), Ok(Frame::Text(_))));
        let mut rows = doc.sections().remove(0).rows;
        assert_eq!(
            rows.pop().map(|(name, _)| name).as_deref(),
            Some("Playback")
        );
        (doc.status(), rows)
    });
    assert_eq!(there, here);
    #[cfg(feature = "gstreamer")]
    plays_what_it_plays_without(&both, dir);
}

/// A song with tags and a film, compared, and the film played by the plugin
/// behind the interface.
#[cfg(feature = "gstreamer")]
fn plays_what_it_plays_without(both: &[Registry; 2], dir: &Path) {
    use std::time::{Duration, Instant};

    use ext_preview_media::fixtures::encode;

    let (song, film) = (dir.join("song.mp3"), dir.join("film.mp4"));
    let encoded = encode::mp3(&song, 2).and_then(|()| encode::mp4(&film, 90, 320, 240));
    if let Err(error) = encoded {
        eprintln!("not encoded: {error}; not compared here");
        assert!(
            std::env::var_os("RICK_REQUIRE_GSTREAMER").is_none(),
            "GStreamer required but {error}"
        );
        return;
    }
    compare(both, &song);
    compare(both, &film);

    let mut doc = runtime::block_on(preview(&*both[0].previewers()[0], &film))
        .unwrap_or_else(|e| panic!("{e}"));
    let playback = doc.transport().unwrap_or_else(|| panic!("no playback"));
    let first = frame(&mut *doc);
    let until = |what: &str, done: &mut dyn FnMut() -> bool| {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !done() {
            assert!(Instant::now() < deadline, "{what} did not happen");
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    playback.play();
    until("a later frame", &mut || frame(&mut *doc) != first);
    assert!(playback.playing());
    playback.pause();
    until("a pause", &mut || !playback.playing());
    let there = Duration::from_secs(2);
    playback.seek(there);
    until("a jump", &mut || {
        playback.position().abs_diff(there) < Duration::from_millis(150)
    });
    // It ends with its document, though it is still held.
    playback.play();
    until("to play again", &mut || playback.playing());
    drop(doc);
    playback.play();
    assert!(!playback.playing());
}

/// The files of the plugin's own tests.
fn fixtures(name: &str) -> Vec<std::path::PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../{name}/tests/fixtures"));
    let files = std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{e}"));
    let path = |file: std::io::Result<std::fs::DirEntry>| match file {
        Ok(file) => file.path(),
        Err(e) => panic!("{e}"),
    };
    let mut files: Vec<_> = files.map(path).collect();
    files.retain(|path| path.extension().is_some_and(|e| e != "py"));
    files.sort();
    files
}

/// Why the plugin behind the interface shows nothing of `path`.
fn refused(registries: &[Registry; 2], path: &Path) -> String {
    let doc = runtime::block_on(preview(&*registries[0].previewers()[0], path));
    let error = doc
        .err()
        .unwrap_or_else(|| panic!("{} is shown", path.display()));
    error.to_string()
}

/// Every sheet of every format, and a workbook that is cut off or has a
/// password.
#[test]
fn workbooks_show_what_they_show_without_the_interface() {
    let sheets = ext_preview_sheet::SheetPreview::new();
    let (_dir, _host, both) = both("ext_preview_sheet", &sheets, &Arc::default());
    let files = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let books = fixtures("ext-preview-sheet");
    assert_eq!(books.len(), 3);
    for path in &books {
        let Some(Content::Grid(first)) = compare(&both, path) else {
            panic!("no table");
        };
        assert_eq!(first.rows(), 5);
        let whole = std::fs::read(path).unwrap_or_else(|e| panic!("{e}"));
        let name = path.file_name().unwrap_or_default().display().to_string();
        let cut = write(files.path(), &name, &whole[..whole.len() / 2]);
        assert!(compare(&both, &cut).is_none());
        assert!(refused(&both, &cut).contains("damaged"), "{name}");
    }
    let mut locked = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let stored =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, text) in [
        ("mimetype", "application/vnd.oasis.opendocument.spreadsheet"),
        ("content.xml", "?"),
        ("META-INF/manifest.xml", "<manifest:encryption-data/>"),
    ] {
        locked
            .start_file(name, stored)
            .unwrap_or_else(|e| panic!("{e}"));
        locked
            .write_all(text.as_bytes())
            .unwrap_or_else(|e| panic!("{e}"));
    }
    let locked = locked.finish().unwrap_or_else(|e| panic!("{e}"));
    let locked = write(files.path(), "locked.ods", locked.get_ref());
    assert!(compare(&both, &locked).is_none());
    let said = refused(&both, &locked);
    let why = ext_preview_sheet::SheetError::Encrypted.to_string();
    assert!(said.contains(&why), "{said}");
}

/// Every font, each page of a collection, and *Aa* for the Icons view.
#[test]
fn fonts_show_what_they_show_without_the_interface() {
    let fonts = ext_preview_font::FontPreview::new();
    let (_dir, _host, both) = both("ext_preview_font", &fonts, &Arc::default());
    let files = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let all = fixtures("ext-preview-font");
    assert!(all.len() >= 18, "{all:?}");
    for path in &all {
        assert!(compare(&both, path).is_none());
    }
    let latin = all.iter().find(|path| path.ends_with("latin.ttf"));
    let latin = latin.unwrap_or_else(|| panic!("no latin.ttf"));
    let whole = std::fs::read(latin).unwrap_or_else(|e| panic!("{e}"));
    let cut = write(files.path(), "cut.ttf", &whole[..whole.len() / 2]);
    assert!(compare(&both, &cut).is_none());
    assert!(refused(&both, &cut).contains("damaged"));
    // The picture for the Icons view is another one than the sample.
    let doc = runtime::block_on(preview(&*both[0].previewers()[0], latin));
    let mut doc = doc.unwrap_or_else(|e| panic!("{e}"));
    let [letters, sample] = [doc.thumbnail(ICON), doc.render(0, ICON)];
    assert!(letters.is_ok_and(|letters| sample.is_ok_and(|sample| letters != sample)));
}

/// Every chapter of a book, with its pictures, and one that is protected or
/// cut off.
#[test]
fn books_show_what_they_show_without_the_interface() {
    let ebooks = ext_preview_ebook::EbookPreview::new();
    let (_dir, _host, both) = both("ext_preview_ebook", &ebooks, &Arc::default());
    let files = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let tide = files.path().join("tide.epub");
    write_book(&tide, None);
    let Some(Content::Document(cover)) = compare(&both, &tide) else {
        panic!("no document");
    };
    assert!(format!("{cover:?}").contains("data: Some"), "{cover:?}");
    let locked = files.path().join("locked.epub");
    let protected = "<encryption><EncryptedData><EncryptionMethod Algorithm=\"\
                     http://www.w3.org/2001/04/xmlenc#aes256-cbc\"/><CipherData>\
                     <CipherReference URI=\"text/two.xhtml\"/></CipherData>\
                     </EncryptedData></encryption>";
    write_book(&locked, Some(protected));
    assert!(matches!(
        compare(&both, &locked),
        Some(Content::Document(_))
    ));
    let whole = std::fs::read(&tide).unwrap_or_else(|e| panic!("{e}"));
    let cut = write(files.path(), "cut.epub", &whole[..whole.len() / 2]);
    assert!(compare(&both, &cut).is_none());
    assert!(refused(&both, &cut).contains("damaged"));
}

/// A picture, one that is transparent, one that is not in the file and has a
/// thumbnail in its place, and a file that is cut off.
#[test]
fn photoshop_files_show_what_they_show_without_the_interface() {
    use ext_preview_psd::fixtures::{RGB, Sample};

    let psd = ext_preview_psd::PsdPreview::new();
    let (_dir, _host, both) = both("ext_preview_psd", &psd, &Arc::default());
    let files = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let flat = |colour: &[u8]| {
        let channels = colour.iter().map(|value| vec![*value; 40 * 30]).collect();
        Sample::new(RGB, 8, (40, 30), channels).layers(&["Backdrop", "Title"])
    };
    let red = flat(&[200, 20, 10]).merged(true).bytes();
    assert!(compare(&both, &write(files.path(), "red.psd", &red)).is_none());
    let mut clear = flat(&[255, 127, 127, 128]);
    (clear.transparent, clear.large) = (true, true);
    compare(&both, &write(files.path(), "clear.psb", &clear.bytes()));
    let mut jpeg = Vec::new();
    image::RgbImage::from_pixel(16, 12, image::Rgb([250, 0, 0]))
        .write_to(
            &mut std::io::Cursor::new(&mut jpeg),
            image::ImageFormat::Jpeg,
        )
        .unwrap_or_else(|e| panic!("{e}"));
    let without = flat(&[0, 0, 0]).merged(false).thumbnail(&jpeg).bytes();
    let without = compare(&both, &write(files.path(), "without.psd", &without));
    let Some(Content::Document(said)) = without else {
        panic!("no message");
    };
    assert!(format!("{said:?}").contains("data: Some"), "{said:?}");
    let cut = write(files.path(), "cut.psd", &red[..20]);
    assert!(compare(&both, &cut).is_none());
    assert_ne!(refused(&both, &cut), "");
}

/// Every table and view of a database and of Parquet files, a file that is
/// no database after all, and one with a password.
#[test]
fn databases_show_what_they_show_without_the_interface() {
    let data = ext_preview_data::DataPreview::new();
    let (_dir, _host, both) = both("ext_preview_data", &data, &Arc::default());
    let files = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let shop = files.path().join("shop.db");
    let made = rusqlite::Connection::open(&shop).and_then(|shop| {
        shop.execute_batch(
            "CREATE TABLE customers(id INTEGER PRIMARY KEY, name TEXT, photo BLOB);
             INSERT INTO customers VALUES (1, 'Mara', x'00ff'), (2, '', NULL), (3, NULL, x'');
             CREATE TABLE orders(id INTEGER PRIMARY KEY, total REAL);
             INSERT INTO orders VALUES (7, 12.5);
             CREATE VIEW names AS SELECT name FROM customers;
             CREATE VIEW broken AS SELECT gone FROM customers;",
        )
    });
    made.unwrap_or_else(|e| panic!("{e}"));
    assert!(matches!(compare(&both, &shop), Some(Content::Grid(_))));
    let tables = fixtures("ext-preview-data");
    assert_eq!(tables.len(), 2);
    for path in &tables {
        assert!(matches!(compare(&both, path), Some(Content::Grid(_))));
        let whole = std::fs::read(path).unwrap_or_else(|e| panic!("{e}"));
        let cut = write(files.path(), "cut.parquet", &whole[..whole.len() / 2]);
        assert!(compare(&both, &cut).is_none());
        assert_ne!(refused(&both, &cut), "");
    }
    let mut noise: Vec<u8> = b"SQLite format 3\0".to_vec();
    noise.extend((0..4080_u32).map(|n| (n.wrapping_mul(2_654_435_761) >> 24) as u8));
    let noise = write(files.path(), "noise.db", &noise);
    assert!(compare(&both, &noise).is_none());
}

/// A photo of each format, upright and turned, and one that is cut off.
#[test]
fn raw_photos_show_what_they_show_without_the_interface() {
    let raw = ext_preview_raw::RawPreview::new();
    let (_dir, _host, both) = both("ext_preview_raw", &raw, &Arc::default());
    let files = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    for format in ["cr2", "cr3", "nef", "arw", "dng"] {
        for turn in [1, 6] {
            let photo = ext_preview_raw::fixtures::photo(format, turn);
            let photo = write(files.path(), &format!("{turn}.{format}"), &photo);
            assert!(compare(&both, &photo).is_none());
        }
    }
    let photo = ext_preview_raw::fixtures::photo("nef", 1);
    let cut = write(files.path(), "cut.nef", &photo[..photo.len() / 8]);
    assert!(compare(&both, &cut).is_none());
    assert_ne!(refused(&both, &cut), "");
}

/// Photos turned, with transparency and with a small picture, and one that is
/// cut off. On a machine without libheif each says that it is missing.
#[test]
fn heic_photos_show_what_they_show_without_the_interface() {
    let settings = Arc::<Memory>::default();
    let heic = ext_preview_heic::HeicPreview::new();
    let (_dir, _host, both) = both("ext_preview_heic", &heic, &settings);
    let [there, here] = both.each_ref().map(|r| r.settings_schemas().to_vec());
    assert_eq!(there, here);
    assert_eq!(there.len(), 1);
    let there = ext_preview_heic::Library::default().bind().is_ok();
    assert!(there || std::env::var_os("RICK_REQUIRE_LIBHEIF").is_none());
    let photos: Vec<_> = fixtures("ext-preview-heic")
        .into_iter()
        .filter(|path| path.extension().is_some_and(|e| e == "heic"))
        .collect();
    assert_eq!(photos.len(), 7);
    for photo in &photos {
        let content = compare(&both, photo);
        assert_eq!(content.is_none(), there, "{content:?}");
    }
    if there {
        let files = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let whole = std::fs::read(&photos[0]).unwrap_or_else(|e| panic!("{e}"));
        let cut = write(files.path(), "cut.heic", &whole[..whole.len() / 4]);
        assert_ne!(refused(&both, &cut), "");
    }
}

/// A photo on a server that goes silent once it is open: whoever moves on is
/// not kept waiting, and nothing more is read for them.
#[test]
fn a_photo_that_is_left_is_no_longer_read() {
    use ext_preview_raw::fixtures::{Tiff, Value, jpeg};

    const AT: u32 = 1 << 20;
    // More of it than is read to see what the file has.
    let mut picture = jpeg((640, 480), 8);
    picture.resize(4 << 20, 0);
    let mut file = Tiff::new(false, false);
    let len = u32::try_from(picture.len()).unwrap_or(0);
    let entries = [
        (0x0201, Value::Long(vec![AT])),
        (0x0202, Value::Long(vec![len])),
    ];
    let first = file.dir(&entries, 0);
    let mut photo = file.finish(first);
    photo.resize(AT as usize, 0);
    photo.extend(picture);
    let raw = ext_preview_raw::RawPreview::new();
    let (_dir, _host, both) = both("ext_preview_raw", &raw, &Arc::default());
    for registry in &both {
        let cancel = CancelToken::new();
        let server = tests::mem::MemProvider::new(types::ProviderId("mem"), Duration::ZERO);
        server.file("/a.nef", &photo);
        let server = Arc::new(server);
        let at = types::Location::new(types::ProviderId("mem"), "/a.nef");
        let open = registry.previewers()[0].open(&at, Arc::clone(&server) as _, cancel.clone());
        let mut doc = runtime::block_on(open).unwrap_or_else(|e| panic!("{e}"));
        server.hold_reads_at(0);
        let drawing = std::thread::spawn(move || {
            let first = doc.render(0, REQUEST).err();
            (first, doc.render(0, REQUEST).err())
        });
        std::thread::sleep(Duration::from_millis(200));
        assert!(!drawing.is_finished(), "{:?}", drawing.join());
        cancel.cancel();
        let until = Instant::now() + Duration::from_secs(20);
        while !drawing.is_finished() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
        let stopped = drawing.is_finished();
        server.release_reads();
        let drawn = drawing.join().unwrap_or_else(|_| panic!("a panic"));
        assert!(stopped, "{drawn:?}");
        assert!(
            matches!(drawn, (Some(Error::Cancelled), Some(Error::Cancelled))),
            "{drawn:?}"
        );
    }
}

/// A message with a picture, a link, a table and an attachment, and one that
/// is cut off.
#[test]
fn messages_show_what_they_show_without_the_interface() {
    let mail = ext_preview_mail::MailPreview::new();
    let (_dir, _host, both) = both("ext_preview_mail", &mail, &Arc::default());
    let files = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let message = format!(
        "From: =?utf-8?Q?J=C3=BCrgen?= <juergen@example.org>\r\n\
         To: Ann <ann@example.org>\r\nSubject: Rates\r\n\
         Date: Sat, 20 Nov 2021 14:22:01 -0800\r\nMIME-Version: 1.0\r\n\
         Content-Type: multipart/mixed; boundary=m\r\n\r\n\
         --m\r\nContent-Type: multipart/related; boundary=r\r\n\r\n\
         --r\r\nContent-Type: text/html; charset=utf-8\r\n\r\n\
         <p>See <a href=\"https://example.org/a\">the list</a>.</p>\
         <table><tr><th>port</th></tr><tr><td>Oban</td></tr></table>\
         <img src=\"cid:map@x\" alt=\"the map\">\r\n\
         --r\r\nContent-Type: image/png\r\nContent-ID: <map@x>\r\n\
         Content-Transfer-Encoding: base64\r\n\r\n{PIXEL}\r\n--r--\r\n\
         --m\r\nContent-Type: text/csv\r\n\
         Content-Disposition: attachment; filename=rates.csv\r\n\r\na,b\r\n--m--\r\n"
    );
    for (name, bytes) in [
        ("whole.eml", message.as_str()),
        ("cut.eml", &message[..message.len() / 2]),
        ("plain.eml", "Subject: Hello\r\n\r\nOnly text.\r\n"),
    ] {
        let shown = compare(&both, &write(files.path(), name, bytes.as_bytes()));
        let Some(Content::Document(shown)) = shown else {
            panic!("{name} is no document");
        };
        let shown = format!("{shown:?}");
        assert_eq!(shown.contains("data: Some"), name == "whole.eml", "{shown}");
    }
}

/// A notebook with every kind of result, and one that is cut off.
#[test]
fn notebooks_show_what_they_show_without_the_interface() {
    let notebook = ext_preview_notebook::NotebookPreview::new();
    let (_dir, _host, both) = both("ext_preview_notebook", &notebook, &Arc::default());
    let files = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let whole = serde_json::json!({
        "nbformat": 4, "nbformat_minor": 5,
        "metadata": {"language_info": {"name": "python"}},
        "cells": [
            {"cell_type": "markdown", "metadata": {}, "source": "# Tide\n\nWhere $a_1$ holds."},
            {"cell_type": "code", "execution_count": 3, "metadata": {}, "source": "print(1)", "outputs": [
                {"output_type": "stream", "name": "stdout", "text": ["printed\n"]},
                {"output_type": "display_data", "metadata": {}, "data": {"image/png": PIXEL}},
                {"output_type": "execute_result", "execution_count": 3, "metadata": {}, "data": {
                    "text/html": "<table><tr><th>port</th></tr><tr><td>Oban</td></tr></table>"}},
                {"output_type": "error", "ename": "E", "evalue": "no", "traceback": ["\u{1b}[31mE\u{1b}[0m: no"]}
            ]}
        ]
    })
    .to_string();
    let shown = compare(&both, &write(files.path(), "whole.ipynb", whole.as_bytes()));
    let Some(Content::Document(shown)) = shown else {
        panic!("no document");
    };
    assert!(format!("{shown:?}").contains("data: Some"), "{shown:?}");
    let cut = write(files.path(), "cut.ipynb", &whole.as_bytes()[..200]);
    compare(&both, &cut);
}

/// A PNG of one pixel, in base64.
const PIXEL: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

/// Every plugin that ships, and in the same folder one for the loader there
/// was before the interface.
#[test]
fn moved_and_unmoved_previewers_load_from_one_folder() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    install_shared(dir.path(), "plugin_probe");
    let moved = install_moved(dir.path());
    let host = Host::load(&Options {
        dirs: vec![(Source::BesideBinary, dir.path().to_owned())],
        ..Options::default()
    });
    assert_eq!(host.plugins().len(), 1 + moved);
    for plugin in host.plugins() {
        assert_eq!(plugin.status, PluginStatus::Loaded, "{plugin:?}");
    }
    let behind = host.loaded().iter().filter(|p| p.protocols().is_some());
    assert_eq!(behind.count(), moved);
}

/// A plugin that brings its own copy of the lookup says its texts in the
/// language Rick is in, from the next one on after a change: its own, a
/// switch's label, and those of a crate linked into it, which a plugin of
/// its own brings elsewhere.
#[test]
fn a_plugin_speaks_the_language_rick_is_in() {
    // The language is one for the whole process, and the plugins of this
    // process must not bring the texts.
    if !tests::alone("boundary_previews::a_plugin_speaks_the_language_rick_is_in") {
        return;
    }
    let files = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let empty = write(files.path(), "empty.bin", b"");
    let table = write(files.path(), "table.md", b"# One\n");
    let disk = ext_vfs_archive::fixtures::vhdx(&ext_vfs_archive::fixtures::fat12_image());
    let disk = write(files.path(), "disk.vhdx", &disk);

    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    for stem in [
        "ext_preview_hex",
        "ext_preview_markup",
        "ext_preview_archive",
    ] {
        install_library(dir.path(), library(stem));
    }
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let host = Host::load(&Options {
        dirs: vec![(Source::BesideBinary, dir.path().to_owned())],
        platform: Some(fake as _),
        ..Options::default()
    });
    let open = |id: &str, path: &Path| {
        let registry = registry(&host, id);
        runtime::block_on(preview(&*registry.previewers()[0], path))
            .unwrap_or_else(|e| panic!("{e}"))
    };
    for (language, size, rendered, name) in [
        ("en", "Size", "Rendered", "7-Zip library"),
        ("de", "Größe", "Gerendert", "7-Zip-Bibliothek"),
        ("en", "Size", "Rendered", "7-Zip library"),
    ] {
        ext::i18n::set_language(Some(language));
        let rows = &open("preview-hex", &empty).sections()[0].rows;
        assert_eq!(rows[0].0, size, "{language}");
        let controls = open("preview-markup", &table).controls();
        assert!(
            controls
                .iter()
                .any(|c| matches!(c, PreviewControl::Toggle { label, .. } if *label == rendered)),
            "{language}: {controls:?}"
        );
        // Where the machine has the library, the disk is listed instead.
        if let Some(Content::MissingLibrary(missing)) = open("preview-archive", &disk).content() {
            assert_eq!(missing.name, name, "{language}");
            assert!(missing.install.contains("7-zip.org"), "{}", missing.install);
        }
    }
}
