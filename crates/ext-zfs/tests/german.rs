//! What a user who chose German reads and types in *Edit ZFS properties…*.
//! The language belongs to the whole process, so this is a test program of
//! its own with one test.

use std::sync::Arc;

use ext::{Value, i18n};
use ext_zfs::edit::Current;
use ext_zfs::props::{Property, Source};

/// A quota can be typed as the dialogue writes it, with a comma, and with
/// the point as before; `zfs` gets whole bytes.
#[test]
fn a_quota_is_typed_as_it_is_shown() {
    i18n::add_bundled("en", include_str!("../locales/en.ftl"));
    i18n::add_bundled("en", "decimal-mark = .");
    i18n::add_bundled("de", include_str!("../locales/de.ftl"));
    i18n::add_bundled("de", "decimal-mark = ,");
    i18n::set_language(Some("de"));

    let property = |name: &str, value: &str| Property {
        name: name.to_owned(),
        value: value.to_owned(),
        source: Source::Default,
    };
    assert_eq!(property("compressratio", "1.14").shown(), "1,14x");
    let current = Arc::new(Current {
        dataset: "tank/home".to_owned(),
        properties: vec![property("quota", "0")],
        inherited: Vec::new(),
        used: 1024,
        referenced: 1024,
    });
    for typed in ["1,5G", "1,5 GiB", "1.5G"] {
        let mut values = current.form().defaults();
        values.set("quota", Value::Text(typed.to_owned()));
        assert_eq!(current.preview(&values)[0].to, "1,5 GiB", "{typed}");
        let commands = current
            .commands(&values)
            .unwrap_or_else(|e| panic!("{typed}: {e}"));
        assert!(
            commands[0].contains(&"quota=1610612736".to_owned()),
            "{commands:?}"
        );
    }
}
