//! Texts looked up elsewhere. A test binary of its own, since the choice
//! holds for the whole process.

use std::sync::{Arc, Mutex};

use ext::i18n;

#[test]
fn a_copy_that_forwards_asks_elsewhere_and_hands_its_texts_on() {
    i18n::add_bundled("en", "here = Here\n");
    assert_eq!(ext::t!("here"), "Here");

    let added = Arc::new(Mutex::new(Vec::new()));
    let files = Arc::clone(&added);
    let add = move |language: &str, source: &str| {
        let mut files = files.lock().unwrap_or_else(|e| panic!("{e}"));
        files.push(format!("{language}: {source}"));
    };
    assert!(i18n::forward(
        Box::new(|key, args| format!("{key}/{}", args.len())),
        Box::new(add)
    ));
    let again = i18n::forward(Box::new(|_, _| String::new()), Box::new(|_, _| {}));
    assert!(!again, "once");
    i18n::add_bundled("en", "there = There\n");
    assert_eq!(ext::t!("here"), "here/0");
    assert_eq!(ext::t!("there", count = 2), "there/1");
    assert_eq!(ext::Text("there").get(), "there/0");
    let added = added.lock().unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(*added, ["en: there = There\n"]);
}
