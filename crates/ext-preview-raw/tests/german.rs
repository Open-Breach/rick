//! What a user who chose German reads in the EXIF section of a RAW photo.
//! The language belongs to the whole process, so this is a test program of
//! its own with one test.

use std::sync::Arc;

use ext::{Previewer as _, Provider, i18n};
use ext_preview_raw::{RawPreviewer, fixtures};
use types::{CancelToken, Location};

#[test]
fn the_exif_section_speaks_german() {
    i18n::add_bundled("en", include_str!("../locales/en.ftl"));
    i18n::add_bundled("de", include_str!("../locales/de.ftl"));
    i18n::set_language(Some("de"));
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let path = dir.path().join("photo.nef");
    std::fs::write(&path, fixtures::photo("nef", 6)).unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(platform::Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let provider: Arc<dyn Provider> = Arc::new(vfs_local::LocalProvider::new(fake));
    let loc = Location::new(vfs_local::PROVIDER_ID, platform::paths::from_path(&path));
    let doc = runtime::block_on(RawPreviewer.open(&loc, provider, CancelToken::new()))
        .unwrap_or_else(|e| panic!("{e}"));
    let sections = doc.sections();
    let exif = sections.iter().find(|section| section.id == "exif");
    let rows = &exif.unwrap_or_else(|| panic!("no EXIF section")).rows;
    let row = |name: &str| rows.iter().find(|(label, _)| label == name);
    assert_eq!(
        row("Orientation").map(|(_, value)| value.as_str()),
        Some("Zeile 0 rechts, Spalte 0 oben"),
        "{rows:?}"
    );
}
