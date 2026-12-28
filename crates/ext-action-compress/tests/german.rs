//! What an archive refuses is said in German when German is chosen, also
//! where the archive plugin, whose texts these are, is not registered. A
//! binary of its own: the language is process-wide.

use ext::{Extension as _, Registry, i18n, said};
use ext_action_compress::CompressExtension;
use ext_vfs_archive::{Codec, Format, create};

#[test]
fn a_refused_archive_says_why_in_german() {
    let mut registry = Registry::new();
    CompressExtension::new()
        .register(&mut registry)
        .unwrap_or_else(|e| panic!("{e}"));
    i18n::set_language(Some("de"));

    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let files = ["one.txt", "two.txt"].map(|name| dir.path().join(name));
    for file in &files {
        std::fs::write(file, "text").unwrap_or_else(|e| panic!("{e}"));
    }
    let sources = create::collect(&files).unwrap_or_else(|e| panic!("{e}"));
    let out = dir.path().join("out");
    for (format, wanted) in [
        (
            Format::Single(Codec::Gzip),
            "eine komprimierte Datei enthält genau eine Datei; nimm für mehrere ein Archiv",
        ),
        (
            Format::Rar,
            "Archive in diesem Format lassen sich nicht erstellen",
        ),
    ] {
        let refused = create::create(format, &out, &sources, &mut |_, _| Ok(())).err();
        assert_eq!(refused.as_ref().map(said).as_deref(), Some(wanted));
    }
    assert!(!out.exists());
}
