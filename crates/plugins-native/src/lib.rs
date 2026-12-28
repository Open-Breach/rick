//! The native plugin host: finds plugin libraries, checks their manifests,
//! loads them and hands their extensions to the application.
//!
//! A plugin is a library built apart, with its own copy of the kernel
//! crates `types`, `runtime` and `ext`, and talks to Rick through the C
//! interface of `plugin-abi` (specs/plugin-boundary.md). One that was built
//! once keeps working in later releases of Rick.
//!
//! At start [`Host::load`] scans `<binary dir>/plugins/` and
//! `<config dir>/plugins/` (per-user wins on an id clash), reads every
//! [`plugin.toml`](PluginToml), refuses a plugin that speaks no protocol of
//! this host ([`HOST_PROTOCOLS`]) or is for other platforms, skips
//! the ids `rick.toml` disables and the per-user plugins the application
//! does not vouch for ([`Options::trusted`]), and loads the rest with
//! [`boundary::load`]: the plugin registers, and what comes out is a
//! [`Loaded`] extension that the application registers like a built-in. A
//! plugin that fails or panics while registering is reported in its row and
//! left alone, its library kept mapped (QUESTIONS.md 85); it never takes the
//! host down. One tracing span per plugin carries the outcome.
//!
//! [`inspect`] is the other direction: `cargo xtask bundle` loads a freshly
//! built library through it to write the plugin's manifest file
//! (QUESTIONS.md 83), with the list of what it contributes, and its
//! translation files.

// Loading a native library and calling into it is unsafe by nature, and
// this crate is where Rick does it; every block carries a `// SAFETY:`
// comment (QUESTIONS.md 82).
#![allow(unsafe_code)]

pub mod boundary;
pub mod contributions;
mod host;
mod load;
mod manifest;

use std::path::Path;
use std::sync::Arc;

pub use host::{Host, Options, PLUGINS_DIR, Plugin, PluginStatus, Source, Trusted};
pub use load::{LoadError, Loaded, crate_stem};
pub use manifest::{
    CommandToml, ConnectionToml, LOCALES_DIR, Library, MANIFEST_FILE, ManifestError, PluginToml,
    write_translations,
};

/// The toolchain this host was built with, as `rustc -V` prints it: what the
/// About page names, and the bundler as information in a plugin's manifest.
pub const HOST_TOOLCHAIN: &str = env!("RICK_TOOLCHAIN");

/// The version of Rick this host is part of: the workspace's version, which
/// the binary carries too. The bundler writes it into a plugin's manifest as
/// its `rick`, as information.
pub const HOST_RICK: &str = env!("CARGO_PKG_VERSION");

/// The newest and the oldest protocol this host speaks with a plugin
/// (specs/plugin-boundary.md §8).
pub const HOST_PROTOCOLS: (u32, u32) = (
    plugin_abi::contract::PROTOCOL,
    plugin_abi::contract::PROTOCOL_MIN,
);

/// Loads the library at `path` once, with the platform the binary runs on,
/// reads the manifest the plugin registers and returns the
/// `plugin.toml` for it, with this build's version of Rick, its toolchain
/// and the library names cargo gives the crate; the library stays mapped.
/// For the bundler, not the running application.
///
/// # Errors
///
/// [`LoadError`] when the library is not a plugin this host speaks with.
pub fn describe(path: &Path) -> Result<PluginToml, LoadError> {
    inspect(path).map(|inspected| inspected.manifest)
}

/// What the bundler places beside a plugin's library, as [`inspect`] reads
/// it from the library.
#[derive(Debug, Clone)]
pub struct Inspected {
    /// The `plugin.toml`.
    pub manifest: PluginToml,
    /// The translation files, `(language tag, Fluent source)`, for
    /// [`write_translations`].
    pub translations: Vec<(&'static str, &'static str)>,
}

/// [`describe`], with the plugin's translation files.
///
/// # Errors
///
/// [`LoadError`] when the library is not a plugin this host speaks with.
pub fn inspect(path: &Path) -> Result<Inspected, LoadError> {
    let services = boundary::Services {
        host: Some(platform::lend(Arc::new(platform::Native::new()))),
        ..boundary::Services::default()
    };
    let loaded = boundary::load(path, services)?;
    let stem = crate_stem(path);
    Ok(Inspected {
        manifest: PluginToml::describe(
            loaded.manifest(),
            loaded.contributions(),
            loaded.protocols(),
            &stem,
            HOST_RICK,
            HOST_TOOLCHAIN,
        ),
        translations: loaded.contributions().translation_files().to_vec(),
    })
}
