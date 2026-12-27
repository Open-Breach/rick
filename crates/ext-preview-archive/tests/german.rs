//! What a user who chose German reads of a damaged archive. The language
//! belongs to the whole process, so this is a test program of its own with
//! one test.

use ext::i18n;
use ext_preview_archive::{Compression, Format, Limit, Resolver, list};
use types::CancelToken;

#[test]
fn a_damaged_archive_is_refused_in_german() {
    i18n::add_bundled("en", include_str!("../locales/en.ftl"));
    i18n::add_bundled("de", include_str!("../locales/de.ftl"));
    i18n::set_language(Some("de"));
    let file = tempfile::NamedTempFile::new().unwrap_or_else(|e| panic!("{e}"));
    std::fs::write(file.path(), [b'x'; 700]).unwrap_or_else(|e| panic!("{e}"));
    for format in [
        Format::Zip,
        Format::Tar(Compression::Gzip),
        Format::SevenZ,
        Format::Rar,
        Format::Iso,
    ] {
        let limit = Limit::standard(CancelToken::new());
        let error = match list(&Resolver::shared(), file.path(), format, &limit) {
            Err(error) => ext::said(&error),
            Ok(_) => panic!("{format:?} opened"),
        };
        assert_eq!(
            error, "das Archiv ist beschädigt, unvollständig oder von unbekannter Art",
            "{format:?}"
        );
    }
}
