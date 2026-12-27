//! The native plugin host: finds plugin libraries, checks their manifests,
//! loads them and hands their extensions to the application.
//!
//! A plugin of the first kind is one `cdylib` built from this workspace (QUESTIONS.md 81): it
//! shares the kernel crates `types`, `runtime` and `ext` with the binary as
//! Rust dylibs, so the extension traits cross the library boundary as
//! themselves and a job the plugin spawns runs on the one tokio runtime, its
//! tracing events reach the one subscriber, and its contributions land in
//! the one registry.
//!
//! At start [`Host::load`] scans `<binary dir>/plugins/` and
//! `<config dir>/plugins/` (per-user wins on an id clash), reads every
//! [`plugin.toml`](PluginToml), refuses a plugin whose `rick`,
//! `api_version`, `toolchain` or `platforms` do not fit this host, skips
//! the ids `rick.toml` disables and the per-user plugins the application
//! does not vouch for ([`Options::trusted`]), and loads the rest with [`load_library`]: the
//! library's entry point, named after its file
//! ([`ext::plugin::entry_point`]), is called with a registry of its own
//! and the result wrapped as a [`Loaded`] extension that the application
//! registers like a built-in. A plugin that fails or panics while
//! registering is reported in its row and left alone, its library kept
//! mapped (QUESTIONS.md 85); it never takes the host down. One tracing span
//! per plugin carries the outcome.
//!
//! A plugin of the other kind is built apart, with its own copy of the
//! kernel crates, and talks to Rick through the C interface of `plugin-abi`
//! (specs/plugin-boundary.md). Its manifest names the `protocol` it speaks,
//! which decides in place of the release, the API version and the
//! toolchain, and [`boundary`] turns it into a [`Loaded`] like the others.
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
pub use load::{LoadError, Loaded, crate_stem, load_library};
pub use manifest::{
    CommandToml, ConnectionToml, LOCALES_DIR, Library, MANIFEST_FILE, ManifestError, PluginToml,
    write_translations,
};

/// The toolchain this host was built with, as `rustc -V` prints it. A
/// plugin's manifest must name the same one.
pub const HOST_TOOLCHAIN: &str = env!("RICK_TOOLCHAIN");

/// The version of Rick this host is part of: the workspace's version, which
/// the binary carries too. The bundler writes it into a plugin's manifest as
/// its `rick`. A plugin of the kind before the C interface must name the same
/// one (specs/plugin-distribution.md §3).
pub const HOST_RICK: &str = env!("CARGO_PKG_VERSION");

/// The newest and the oldest protocol this host speaks with a plugin behind
/// the C interface (specs/plugin-boundary.md §8).
pub const HOST_PROTOCOLS: (u32, u32) = (
    plugin_abi::contract::PROTOCOL,
    plugin_abi::contract::PROTOCOL_MIN,
);

/// Loads the library at `path` once, with the platform the binary runs on,
/// reads the manifest its entry point registers and returns the
/// `plugin.toml` for it, with this build's version of Rick, its toolchain
/// and the library names cargo gives the crate; the library stays mapped.
/// For the bundler, not the running application.
///
/// # Errors
///
/// [`LoadError`] when the library is not a plugin of this build.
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
/// [`LoadError`] when the library is not a plugin of this build.
pub fn inspect(path: &Path) -> Result<Inspected, LoadError> {
    let native: Arc<dyn platform::Platform> = Arc::new(platform::Native::new());
    let services = boundary::Services {
        host: Some(platform::lend(Arc::clone(&native))),
        ..boundary::Services::default()
    };
    let loaded = match boundary::load(path, services) {
        Err(LoadError::NoEntryPoint(..)) => load_library(path, native, None, None),
        behind => behind,
    }?;
    let stem = crate_stem(path);
    Ok(Inspected {
        manifest: PluginToml::describe(
            loaded.manifest(),
            loaded.contributions(),
            &stem,
            HOST_RICK,
            HOST_TOOLCHAIN,
        )
        .speaking(loaded.protocols()),
        translations: loaded.contributions().translation_files().to_vec(),
    })
}
