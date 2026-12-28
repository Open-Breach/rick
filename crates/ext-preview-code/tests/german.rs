//! What a user who chose German reads of JSON that does not parse. The
//! language belongs to the whole process, so this is a test program of its
//! own with one test.

use ext::i18n;
use ext_preview_code::{Formatter, TRANSLATIONS, pretty_print};

#[test]
fn the_error_in_a_json_file_is_worded_in_german() {
    for (language, source) in TRANSLATIONS {
        i18n::add_bundled(language, source);
    }
    i18n::set_language(Some("de"));
    for (text, wanted) in [
        (
            "{\n  \"a\": 1,\n  oops\n}",
            "Syntaxfehler in Zeile 3, Spalte 3",
        ),
        ("{\n  \"a\": 1", "das JSON bricht in Zeile 2 ab"),
    ] {
        let error = pretty_print(text, Formatter::Json).error;
        assert_eq!(error.map(|(reason, _)| reason).as_deref(), Some(wanted));
    }
}
