//! The installer of tarballs and AppImages: *Install as application…* on
//! a tar or zip archive, a versioned layout under `~/.local/opt/<app-id>/`
//! with a `current` symlink, desktop entry, icon and commands on the PATH,
//! update with one previous version kept, revert, uninstall, repair, and
//! the Installed Apps view `rick://apps` (specs/ext-installer.md).
//!
//! `rick install <file>` is the installer's subcommand of the command
//! line (specs/system-integration.md §4): it opens the same install form
//! in the running Rick, on an archive or an AppImage. `rick install-rick
//! <folder> <version>` installs the Rick unpacked in a folder to the
//! standard location: Rick's own files, named by [`own_files`], copied
//! from the folder as they are ([`archive::Format::Folder`]) and nothing
//! else of it, with no form and nothing written outside
//! the app folder: what the integration dialog's *Install to the standard
//! location* runs (specs/system-integration.md §6.1).
//!
//! An AppImage has *Run* in its menu, which starts it as it is: the file's
//! machine type is checked, the execute bit is set for the owner, and the
//! file is started detached in its folder ([`appimage`]). Enter and a
//! double-click on an AppImage run the same action. *Install as
//! application…* takes an AppImage too, on the same model: the version
//! folder holds the one file as `<app-id>.AppImage`, so the path through
//! `current` never changes, and the name, the icon, the desktop entry and
//! the version are read out of the file's SquashFS image without running
//! it. An AppImage on the older runtime needs `libfuse.so.2`: whether it
//! does is read from its runtime, and where the machine lacks the library
//! *Run* stops with a warning that names the package to install, and an
//! install carries the same warning in its summary.
//!
//! Linux only in this version: the plugin loads everywhere, its actions
//! are hidden, its command refuses and its view answers "unsupported on
//! this platform" on macOS and Windows. System-wide installs through the privileged helper are the
//! spec's own later milestone; the form shows the scope as unavailable.
//!
//! The crate builds as a `cdylib` the plugin host loads from
//! `plugins/installer/` and as an `rlib` for the binary's opt-in
//! `installer` feature and the tests.

// `deny`, not `forbid`: the entry point's `#[export_name]` carries its own
// allowance (QUESTIONS.md 82).
#![deny(unsafe_code)]

pub mod actions;
pub mod appimage;
pub mod archive;
pub mod desktop;
pub mod detect;
pub mod elf;
pub mod error;
#[cfg(any(test, feature = "fixtures"))]
pub mod fixtures;
pub mod install;
pub mod own_files;
pub mod provider;
pub mod record;

use std::sync::Arc;

use ext::{
    API_VERSION, Capabilities, Decorator, Extension, Manifest, Platforms, Points, Provider,
    Registry, Version,
};
use types::{Error, ExtId, Location, ProviderId};

pub use actions::Installer;
pub use provider::{AppsDecorator, AppsProvider};

/// The extension id.
pub const ID: ExtId = ExtId("installer");

/// The view's name: `rick://apps`.
pub const VIEW: &str = "apps";

/// The location of the view, `rick://apps`, the path being the bare view
/// name as the `rick` provider writes its locations.
#[must_use]
pub fn location() -> Location {
    Location::new(ProviderId::RICK, VIEW)
}

/// Whether `loc` is the view itself (a leading slash, as a hand-edited
/// file might carry, is tolerated).
#[must_use]
pub fn is_view(loc: &Location) -> bool {
    loc.provider == ProviderId::RICK && view_path(loc) == Some(&[][..])
}

/// The path below the view, with its separators: empty for the view
/// itself, `None` for a location outside it.
pub(crate) fn view_path(loc: &Location) -> Option<&[u8]> {
    let bytes = loc.path.as_bytes();
    let start = bytes
        .iter()
        .take_while(|b| matches!(b, b'/' | b'\\'))
        .count();
    let rest = bytes[start..].strip_prefix(VIEW.as_bytes())?;
    if rest.first().is_some_and(|b| !matches!(b, b'/' | b'\\')) {
        return None;
    }
    Some(rest)
}

/// Whether the installer works on this platform: Linux only in this
/// version.
#[must_use]
pub fn supported() -> bool {
    Platforms::current() == Platforms::LINUX
}

/// The extension: the view, its columns and the installer's actions.
#[derive(Debug)]
pub struct InstallerExtension {
    manifest: Manifest,
    /// The libraries a test puts in the place of the machine's.
    #[cfg(any(test, feature = "fixtures"))]
    libraries: Option<install::Libraries>,
}

impl Default for InstallerExtension {
    fn default() -> Self {
        Self::new()
    }
}

impl InstallerExtension {
    /// The extension, with the crate's version in its manifest.
    #[must_use]
    pub fn new() -> Self {
        Self {
            manifest: Manifest {
                id: ID,
                name: "Installer",
                description: "Installs a tar or zip archive or an AppImage as an application under ~/.local/opt, with its desktop entry, icon and commands, and updates, reverts, repairs and uninstalls it; runs an AppImage as it is. Linux only.",
                icon: "DOWNLOAD_SIMPLE",
                version: Version::parse(env!("CARGO_PKG_VERSION"))
                    .unwrap_or_else(|_| Version::new(0, 0, 0)),
                api_version: API_VERSION,
                requires: Capabilities::empty(),
                points: Points::PROVIDER | Points::DECORATOR | Points::ACTION,
                platforms: Platforms::ALL,
                previews: &[],
                markers: &[],
                permissions: &[ext::permission::FILESYSTEM, ext::permission::PROGRAMS],
                connections: &[],
                commands: actions::COMMANDS,
            },
            #[cfg(any(test, feature = "fixtures"))]
            libraries: None,
        }
    }

    /// The extension on a machine that has exactly `libraries`, in place
    /// of the system's loader cache and library folders: how a test says
    /// whether FUSE 2 is installed.
    #[cfg(any(test, feature = "fixtures"))]
    #[must_use]
    pub fn with_libraries(libraries: install::Libraries) -> Self {
        Self {
            libraries: Some(libraries),
            ..Self::new()
        }
    }
}

impl Extension for InstallerExtension {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn register(&self, reg: &mut Registry) -> Result<(), Error> {
        reg.translations(&[
            ("en", include_str!("../locales/en.ftl")),
            ("de", include_str!("../locales/de.ftl")),
        ]);
        let host = reg
            .host()
            .ok_or(Error::Unsupported(
                "the installer needs the services the host lends",
            ))?
            .clone();
        let provider = Arc::new(AppsProvider::new(host)?);
        reg.view(VIEW, Arc::clone(&provider) as Arc<dyn Provider>);
        reg.decorator(Arc::new(AppsDecorator::new(Arc::clone(&provider))) as Arc<dyn Decorator>);
        #[cfg(any(test, feature = "fixtures"))]
        let installer = Arc::new(match &self.libraries {
            Some(libraries) => Installer::with_libraries(provider, libraries.clone()),
            None => Installer::new(provider),
        });
        #[cfg(not(any(test, feature = "fixtures")))]
        let installer = Arc::new(Installer::new(provider));
        for action in actions::all(&installer) {
            reg.action(action);
        }
        for command in actions::commands(&installer) {
            reg.command(command);
        }
        Ok(())
    }
}

#[cfg(not(feature = "boundary"))]
ext::plugin!(|| Arc::new(InstallerExtension::new()) as Arc<dyn Extension>);
#[cfg(feature = "boundary")]
plugin_sdk::plugin!(
    || Arc::new(InstallerExtension::new()) as Arc<dyn Extension>,
    protocol_min = 2
);

#[cfg(test)]
mod tests;
