//! A plugin that is loaded, and why one is not.

use std::fmt;
use std::mem::ManuallyDrop;
use std::path::{Path, PathBuf};

use ext::{Extension, Manifest, Registry};
use types::Error;

/// Why a library could not be loaded as a plugin.
#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    /// The dynamic loader refused the file: missing, not a library, or
    /// linked to one that is not found.
    #[error("the library could not be loaded: {0}")]
    Open(#[source] libloading::Error),
    /// The library is not a Rick plugin: it exports no entry point.
    #[error("the library exports no `{0}`: {1}")]
    NoEntryPoint(String, #[source] libloading::Error),
    /// The two do not understand each other, the registry refused the
    /// manifest, or the extension's `register` failed.
    #[error("{0}")]
    Failed(String),
    /// The plugin panicked while registering; caught, the library kept
    /// mapped and left alone.
    #[error("{0}")]
    Panicked(String),
}

/// A plugin library with its extension registered: what the application
/// loads like a built-in extension.
///
/// The library stays mapped for the rest of the process, whatever happens
/// to this value: every contribution points into its code, and code that
/// ran may have registered itself with the runtime (tracing callsites,
/// thread-local destructors), so unmapping it is never safe (QUESTIONS.md
/// 85).
pub struct Loaded {
    manifest: Manifest,
    /// The plugin's contributions, as it registered them.
    /// Declared before `library` so they drop first, while the code their
    /// `Drop` implementations live in is still mapped.
    contributions: Registry,
    path: PathBuf,
    /// The protocol it speaks and the oldest it works with.
    protocols: (u32, u32),
    /// Never dropped: see the type's documentation.
    _library: ManuallyDrop<libloading::Library>,
}

impl Loaded {
    pub(crate) fn new(
        manifest: Manifest,
        contributions: Registry,
        path: &Path,
        protocols: (u32, u32),
        library: ManuallyDrop<libloading::Library>,
    ) -> Self {
        Self {
            manifest,
            contributions,
            path: path.to_owned(),
            protocols,
            _library: library,
        }
    }

    /// The protocol the plugin was built with and the oldest it works with.
    #[must_use]
    pub fn protocols(&self) -> (u32, u32) {
        self.protocols
    }

    /// The plugin's manifest.
    #[must_use]
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// The contributions the plugin registered.
    #[must_use]
    pub fn contributions(&self) -> &Registry {
        &self.contributions
    }

    /// The library file.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Extension for Loaded {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn register(&self, reg: &mut Registry) -> Result<(), Error> {
        reg.absorb(&self.contributions);
        Ok(())
    }
}

impl fmt::Debug for Loaded {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Loaded")
            .field("manifest", &self.manifest)
            .field("contributions", &self.contributions)
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

/// The crate name a library file stands for: `libext_git.so` and
/// `ext_git.dll` give `ext_git`.
#[must_use]
pub fn crate_stem(path: &Path) -> String {
    let name = path
        .file_name()
        .map_or_default(|n| n.to_string_lossy().into_owned());
    name.strip_prefix(std::env::consts::DLL_PREFIX)
        .unwrap_or(&name)
        .strip_suffix(std::env::consts::DLL_SUFFIX)
        .unwrap_or(&name)
        .to_owned()
}
