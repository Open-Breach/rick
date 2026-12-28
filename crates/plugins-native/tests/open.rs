//! A file that is no plugin is an error with the reason. The plugins that
//! load, and the one that panics while it registers, are in the crate
//! `tests`, which builds their libraries.

use plugins_native::{LoadError, describe};

#[test]
fn a_missing_or_foreign_library_is_an_open_error() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let foreign = dir.path().join("foreign.so");
    std::fs::write(&foreign, "no library").unwrap_or_else(|e| panic!("{e}"));
    for path in [dir.path().join("no-such-plugin.so"), foreign] {
        let error = describe(&path).err();
        assert!(matches!(error, Some(LoadError::Open(_))), "{error:?}");
    }
}

/// Any library of the system will do.
#[test]
fn a_library_that_is_no_plugin_has_no_entry_point() {
    let library = match std::env::consts::OS {
        "macos" => "/usr/lib/libSystem.B.dylib",
        "windows" => "kernel32.dll",
        _ => "libc.so.6",
    };
    let error = describe(library.as_ref()).err();
    assert!(
        matches!(error, Some(LoadError::NoEntryPoint(..))),
        "{error:?}"
    );
}
