use std::path::{Path, PathBuf};
use std::sync::Mutex;

use ext::{SettingsStore, Value};
use types::{Attrs, EntryId, ProviderId};

use super::*;

const TURNED: &[u8] = include_bytes!("../tests/fixtures/turned.heic");
const ALPHA: &[u8] = include_bytes!("../tests/fixtures/alpha.heic");
const THUMBNAIL: &[u8] = include_bytes!("../tests/fixtures/thumbnail.heic");

/// Settings in memory.
#[derive(Default)]
struct Memory(Mutex<Vec<(String, Value)>>);

impl Memory {
    fn holding(path: &Path) -> Arc<Self> {
        let value = Value::Text(path.display().to_string());
        Arc::new(Self(Mutex::new(vec![(LIBRARY_SETTING.to_owned(), value)])))
    }

    fn library(&self) -> Option<PathBuf> {
        match self.get(ID, LIBRARY_SETTING)? {
            Value::Text(text) => Some(text.into()),
            _ => None,
        }
    }
}

impl SettingsStore for Memory {
    fn get(&self, _ext: ExtId, key: &str) -> Option<Value> {
        let values = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let found = values.iter().rfind(|(known, _)| known == key);
        found.map(|(_, value)| value.clone())
    }

    fn set(&self, _ext: ExtId, key: &str, value: Value) -> Result<(), Error> {
        let mut values = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        values.push((key.to_owned(), value));
        Ok(())
    }
}

/// Installs the English translations, as the kernel does.
fn english() {
    ext::i18n::add_bundled("en", include_str!("../locales/en.ftl"));
}

/// The library of this machine; `None`, said on the standard error, without
/// it or its decoder. CI sets `RICK_REQUIRE_LIBHEIF` where it has installed
/// both.
fn library() -> Option<Arc<Heif>> {
    english();
    match Library::default().bind() {
        Ok(heif) => Some(heif),
        Err(missing) => {
            assert!(
                std::env::var_os("RICK_REQUIRE_LIBHEIF").is_none(),
                "{}",
                missing.detail
            );
            eprintln!("libheif not installed; skipping: {}", missing.detail);
            None
        }
    }
}

fn open(heif: &Arc<Heif>, bytes: &[u8]) -> HeicDoc {
    HeicDoc::open(heif, bytes.into(), CancelToken::new()).unwrap_or_else(|e| panic!("{e}"))
}

fn square(side: u32) -> RenderRequest {
    RenderRequest {
        width: side,
        height: side,
        scale: 1.0,
        dark: false,
    }
}

fn rgba(frame: Result<Frame, Error>) -> RgbaImage {
    match frame.unwrap_or_else(|e| panic!("{e}")) {
        Frame::Rgba {
            width,
            height,
            data,
        } => RgbaImage::from_raw(width, height, data.to_vec()).unwrap_or_else(|| panic!("size")),
        _ => panic!("not a picture"),
    }
}

fn entry(name: &str, kind: EntryKind) -> Entry {
    Entry {
        id: EntryId::new(ProviderId("t"), 1),
        name: name.to_owned(),
        path: format!("/{name}").into(),
        kind,
        size: Some(1000),
        created: None,
        modified: None,
        accessed: None,
        attrs: Attrs::empty(),
        mime: None,
    }
}

fn file(name: &str) -> Entry {
    entry(name, EntryKind::File)
}

/// A file of this major brand with these compatible ones.
fn brands(major: [u8; 4], compatible: &[&[u8; 4]]) -> Vec<u8> {
    let len = u32::try_from(16 + compatible.len() * 4).unwrap_or(0);
    let mut out = len.to_be_bytes().to_vec();
    out.extend(b"ftyp");
    out.extend(major);
    out.extend([0; 4]);
    out.extend(compatible.iter().copied().flatten());
    out.extend(b"\0\0\0\x08heic");
    out
}

#[test]
fn a_photo_is_known_by_its_brand_and_an_avif_is_none() {
    for major in [*b"heic", *b"heix", *b"heim", *b"heis", *b"hevc", *b"hevx"] {
        assert!(is_heic(&brands(major, &[])));
    }
    assert!(is_heic(&brands(*b"mif1", &[b"mif1", b"heic"])));
    assert!(is_heic(&brands(*b"msf1", &[b"hevc"])));
    // `heic` behind the end of the brands is something else.
    for other in [
        brands(*b"mif1", &[b"mif1", b"avif"]),
        brands(*b"avif", &[b"heic"]),
        brands(*b"isom", &[b"mp42"]),
        brands(*b"crx ", &[]),
    ] {
        assert!(!is_heic(&other), "{other:?}");
    }
    for cut in 0..12 {
        assert!(!is_heic(&TURNED[..cut]));
    }
    assert!(is_heic(TURNED));

    let previewer = HeicPreviewer::default();
    assert_eq!(previewer.score(&file("IMG_0001.HEIC"), &[]), SCORE);
    assert_eq!(previewer.score(&file("photo"), TURNED), SCORE);
    assert_eq!(previewer.score(&file("photo.jpg"), &[]), 0);
    // A JPEG that was only renamed.
    assert_eq!(previewer.score(&file("a.heic"), b"\xff\xd8\xff\xe0"), 0);
    let folder = entry("a.heic", EntryKind::Dir);
    assert_eq!(previewer.score(&folder, &[]), 0);
}

#[test]
fn a_portrait_photo_stands_upright_with_its_camera_and_date() {
    let Some(heif) = library() else { return };
    let mut doc = open(&heif, TURNED);
    // Stored 192 by 128 with a quarter turn, and an EXIF orientation that
    // says the same: it is turned once.
    let picture = rgba(doc.render(0, square(8192)));
    assert_eq!(picture.dimensions(), (128, 192));
    let [r, g, b, _] = picture.get_pixel(64, 186).0;
    assert!(b > 150 && r < 90 && g < 90, "{r} {g} {b}");
    assert_eq!(doc.status(), ["128 × 192", "HEIC", "1023 B"]);
    let sections = doc.sections();
    let rows: Vec<(&str, &str)> = sections[0]
        .rows
        .iter()
        .map(|(label, value)| (label.as_str(), value.as_str()))
        .collect();
    assert_eq!(
        rows,
        [
            ("Format", "HEIC"),
            ("Dimensions", "128 × 192"),
            ("Size", "1023 B"),
            ("Camera", "Apple"),
            ("Model", "iPhone 15"),
            ("Lens", "iPhone 15 back dual wide camera 5.96mm f/1.6"),
            ("Taken", "2025-06-01 14:30"),
            ("Exposure", "1/120 s"),
            ("Aperture", "f/1.8"),
            ("ISO", "64"),
            ("Focal length", "6 mm"),
        ]
    );
    let exif = &sections[1].rows;
    assert!(exif.iter().any(|(name, _)| name == "Model"), "{exif:?}");
    assert!(!exif.iter().any(|(name, _)| name == "Orientation"));

    // Fitted, never made larger.
    let picture = rgba(doc.render(0, square(96)));
    assert_eq!(picture.dimensions(), (64, 96));
    assert!(matches!(doc.render(1, square(96)), Err(Error::NotFound)));
}

#[test]
fn a_photo_without_exif_has_no_rows_for_it_and_keeps_its_opacity() {
    let Some(heif) = library() else { return };
    let mut doc = open(&heif, ALPHA);
    assert_eq!(doc.sections().len(), 1);
    assert_eq!(doc.sections()[0].rows.len(), 3);
    let picture = rgba(doc.render(0, square(8192)));
    let (width, height) = picture.dimensions();
    assert_eq!(picture.get_pixel(width / 2, 4).0[3], 255);
    assert_eq!(picture.get_pixel(width / 2, height - 4).0[3], 0);
}

#[test]
fn a_thumbnail_comes_from_the_small_picture_that_is_large_enough() {
    let Some(heif) = library() else { return };
    let mut doc = open(&heif, THUMBNAIL);
    assert_eq!(doc.small.len(), 1);
    assert_eq!(
        rgba(doc.thumbnail(square(128))).dimensions(),
        (128, 96),
        "from 256 by 192"
    );
    assert!(doc.decoded.is_none(), "the photo itself was not needed");
    assert_eq!(rgba(doc.thumbnail(square(512))).dimensions(), (512, 384));
    assert!(doc.decoded.is_some());

    // The small picture may lack the turn its photo has.
    assert!(same_shape((4032, 3024), (320, 240)));
    assert!(same_shape((4032, 2268), (320, 180)));
    assert!(same_shape((3000, 2001), (320, 213)));
    assert!(same_shape((1280, 854), (320, 212)));
    assert!(!same_shape((3024, 4032), (320, 240)));
    assert!(!same_shape((3024, 4032), (0, 0)));
}

#[test]
fn a_damaged_photo_says_so_and_a_cancelled_one_is_not_decoded() {
    let Some(heif) = library() else { return };
    let half = Arc::from(&TURNED[..TURNED.len() / 2]);
    let error = match HeicDoc::open(&heif, half, CancelToken::new()) {
        Err(error) => error,
        Ok(mut doc) => match doc.render(0, square(100)) {
            Err(error) => error,
            Ok(_) => panic!("half a photo"),
        },
    };
    let message = "this photo is damaged or incomplete";
    assert!(error.to_string().contains(message), "{error}");

    let cancel = CancelToken::new();
    let mut doc =
        HeicDoc::open(&heif, TURNED.into(), cancel.clone()).unwrap_or_else(|e| panic!("{e}"));
    cancel.cancel();
    for frame in [doc.render(0, square(100)), doc.thumbnail(square(100))] {
        assert!(matches!(frame, Err(Error::Cancelled)));
    }
}

#[test]
fn what_libheif_says_becomes_a_message() {
    english();
    let too_large = PhotoError::TooLarge((40_000, 30_000)).to_string();
    assert_eq!(
        too_large,
        "this photo is too large to show (40000 × 30000 pixels)"
    );
    assert_eq!(
        PhotoError::FileTooLarge.to_string(),
        "this photo is larger than 512.0 MiB"
    );
    let codec = sys::heif::HeifError::NoDecoder("Unsupported codec".to_owned());
    assert_eq!(
        PhotoError::from(codec).to_string(),
        "libheif cannot decode this photo: Unsupported codec"
    );
}

#[test]
fn the_library_is_found_remembered_and_taken_from_a_folder() {
    if library().is_none() {
        return;
    }
    let settings = Arc::new(Memory::default());
    let found = Library::new(Some(settings.clone()), None);
    let heif = found.bind().unwrap_or_else(|e| panic!("{}", e.detail));
    let path = settings.library();
    assert_eq!(path.as_deref(), Some(heif.path()));

    // A folder in the setting is searched, and the file replaces it.
    let folder = heif.path().parent().unwrap_or_else(|| panic!("no folder"));
    let settings = Memory::holding(folder);
    let found = Library::new(Some(settings.clone()), None).with_search(Search::SettingOnly);
    let again = found.bind().unwrap_or_else(|e| panic!("{}", e.detail));
    assert_eq!(settings.library().as_deref(), Some(again.path()));
}

#[test]
fn without_the_library_the_document_says_how_to_install_it() {
    english();
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let broken = dir.path().join("libheif.so.1");
    std::fs::write(&broken, "no library").unwrap_or_else(|e| panic!("{e}"));
    let settings = Memory::holding(&broken);
    let library = Library::new(Some(settings.clone()), None).with_search(Search::SettingOnly);
    let missing = match library.bind() {
        Err(missing) => *missing,
        Ok(heif) => panic!("{heif:?}"),
    };
    // A miss changes no setting.
    assert_eq!(settings.library(), Some(broken));
    assert_eq!(missing.name, "libheif");
    assert_eq!(missing.setting, (ID, LIBRARY_SETTING));
    assert!(!missing.install.starts_with("http"), "{}", missing.install);
    assert!(
        missing.detail.contains("libheif.so.1"),
        "{}",
        missing.detail
    );

    let provider = platform::Fake::new().unwrap_or_else(|e| panic!("{e}"));
    let provider: Arc<dyn Provider> = Arc::new(vfs_local::LocalProvider::new(Arc::new(provider)));
    let path = dir.path().join("photo.heic");
    std::fs::write(&path, TURNED).unwrap_or_else(|e| panic!("{e}"));
    let loc = Location::new(vfs_local::PROVIDER_ID, sys::paths::from_path(&path));
    let previewer = HeicPreviewer::new(Arc::new(library));
    let mut doc = runtime::block_on(previewer.open(&loc, provider, CancelToken::new()))
        .unwrap_or_else(|e| panic!("{e}"));
    let Some(Content::MissingLibrary(shown)) = doc.content() else {
        panic!("no missing library");
    };
    // The file is tried again, and why it does not load can be another reason
    // by then: other tests load the library of this machine in between.
    let mut shown = MissingLibrary::clone(&shown);
    assert!(shown.detail.contains("libheif.so.1"), "{}", shown.detail);
    shown.detail.clone_from(&missing.detail);
    assert_eq!(shown, missing);
    assert_eq!(doc.status(), ["HEIC", "1023 B", "libheif not found"]);
    let rows = &doc.sections()[0].rows;
    assert!(rows.contains(&("Name".to_owned(), "photo.heic".to_owned())));
    match doc.render(0, square(100)) {
        Ok(Frame::Text(block)) => {
            let needed = "libheif is needed to show this file and was not found.";
            assert!(block.text.starts_with(needed), "{}", block.text);
            assert!(block.text.contains(&missing.install));
        }
        _ => panic!("no text"),
    }
}
