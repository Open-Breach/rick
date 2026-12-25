//! Texts looked up elsewhere. A test binary of its own, since the choice
//! holds for the whole process.

use ext::i18n;

#[test]
fn a_copy_that_forwards_asks_elsewhere_and_keeps_no_texts() {
    i18n::add_bundled("en", "here = Here\n");
    assert_eq!(ext::t!("here"), "Here");

    assert!(i18n::forward(Box::new(|key, args| format!(
        "{key}/{}",
        args.len()
    ))));
    assert!(!i18n::forward(Box::new(|_, _| String::new())), "once");
    i18n::add_bundled("en", "there = There\n");
    assert_eq!(ext::t!("here"), "here/0");
    assert_eq!(ext::t!("there", count = 2), "there/1");
    assert_eq!(ext::Text("there").get(), "there/0");
}
