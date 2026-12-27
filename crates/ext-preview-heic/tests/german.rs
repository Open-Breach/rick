//! What a user who chose German reads in the EXIF section of a HEIC photo.
//! The language belongs to the whole process, so this is a test program of
//! its own with one test.

use std::sync::Arc;

use ext::{Previewer as _, Provider, i18n};
use ext_preview_heic::{HeicPreviewer, Library};
use types::{CancelToken, Location};

/// The fixture with its ISO as an exposure mode: `manual exposure`.
fn photo() -> Vec<u8> {
    const ISO: &[u8] = &[0x88, 0x27, 0, 3, 0, 0, 0, 1, 0, 64];
    const MODE: &[u8] = &[0xA4, 0x02, 0, 3, 0, 0, 0, 1, 0, 1];
    let mut bytes = include_bytes!("fixtures/turned.heic").to_vec();
    let at = bytes.windows(ISO.len()).position(|part| part == ISO);
    let at = at.unwrap_or_else(|| panic!("no ISO in the fixture"));
    bytes[at..at + MODE.len()].copy_from_slice(MODE);
    bytes
}

#[test]
fn the_exif_section_speaks_german() {
    i18n::add_bundled("en", include_str!("../locales/en.ftl"));
    i18n::add_bundled("de", include_str!("../locales/de.ftl"));
    i18n::set_language(Some("de"));
    let library = Arc::new(Library::default());
    if let Err(missing) = library.bind() {
        assert!(
            std::env::var_os("RICK_REQUIRE_LIBHEIF").is_none(),
            "{}",
            missing.detail
        );
        eprintln!("libheif not installed; skipping: {}", missing.detail);
        return;
    }
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let path = dir.path().join("photo.heic");
    std::fs::write(&path, photo()).unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(platform::Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let provider: Arc<dyn Provider> = Arc::new(vfs_local::LocalProvider::new(fake));
    let loc = Location::new(vfs_local::PROVIDER_ID, platform::paths::from_path(&path));
    let previewer = HeicPreviewer::new(library);
    let doc = runtime::block_on(previewer.open(&loc, provider, CancelToken::new()))
        .unwrap_or_else(|e| panic!("{e}"));
    let sections = doc.sections();
    let exif = sections.iter().find(|section| section.id == "exif");
    let rows = &exif.unwrap_or_else(|| panic!("no EXIF section")).rows;
    let row = |name: &str| {
        let found = rows.iter().find(|(label, _)| label == name);
        found.map(|(_, value)| value.as_str())
    };
    assert_eq!(row("ExposureMode"), Some("manuelle Belichtung"), "{rows:?}");
    // What the camera wrote stays.
    assert_eq!(row("Model"), Some("iPhone 15"), "{rows:?}");
}
