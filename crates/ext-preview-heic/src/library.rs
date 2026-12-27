//! Finds libheif on the user's machine, and says what is missing.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ext::{DialogFilter, Field, MissingLibrary, SettingsSchema, SettingsStore, Text, Value, t};
use sys::heif::{Heif, HeifError, LIBRARY_FILES, usual_locations};

use crate::ID;

/// The key of the setting with the path of the library, a file or its
/// folder.
pub const LIBRARY_SETTING: &str = "library";

/// Where the library and its packages are described.
const ADDRESS: &str = "https://github.com/strukturag/libheif";

/// The library's settings: its path.
#[must_use]
pub fn settings_schema() -> SettingsSchema {
    SettingsSchema {
        ext: ID,
        fields: vec![Field::text(
            LIBRARY_SETTING,
            Text("preview-heic-library"),
            "",
            "",
        )],
    }
}

/// Where the library may be looked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Search {
    /// The setting, beside the binary, the plugins directories, the
    /// platform's usual installations and the system loader.
    #[default]
    Everywhere,
    /// The setting alone: how the tests stand on a machine without the
    /// library whatever the machine has.
    SettingOnly,
}

/// The library: where it is looked for and, once found, itself, shared by
/// every photo.
pub struct Library {
    settings: Option<Arc<dyn SettingsStore>>,
    config_dir: Option<PathBuf>,
    search: Search,
    bound: Mutex<Option<Arc<Heif>>>,
}

impl std::fmt::Debug for Library {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Library")
            .field("search", &self.search)
            .field("bound", &*self.lock())
            .finish_non_exhaustive()
    }
}

impl Default for Library {
    fn default() -> Self {
        Self::new(None, None)
    }
}

/// The library files a path names: itself, or those inside it when it is a
/// directory.
fn files_at(path: &Path) -> Vec<PathBuf> {
    if path.is_dir() {
        LIBRARY_FILES.iter().map(|file| path.join(file)).collect()
    } else {
        vec![path.to_path_buf()]
    }
}

/// The command that installs the library with its decoder on this system,
/// and where none is known the address.
fn install_hint() -> &'static str {
    match std::env::consts::OS {
        "linux" => linux_hint(&std::fs::read_to_string("/etc/os-release").unwrap_or_default()),
        "macos" => "brew install libheif",
        // In a PowerShell. No package manager of Windows itself has it.
        "windows" => {
            r"winget install MSYS2.MSYS2; C:\msys64\usr\bin\bash -lc 'pacman -Sy mingw-w64-ucrt-x86_64-libheif'"
        }
        _ => ADDRESS,
    }
}

/// The command for a Linux that calls itself what `os_release` says, or is
/// like it. Fedora and RHEL have no HEVC decoder, RPM Fusion has.
fn linux_hint(os_release: &str) -> &'static str {
    let is = |name: &str| {
        os_release
            .lines()
            .filter_map(|line| line.strip_prefix("ID=").or(line.strip_prefix("ID_LIKE=")))
            .flat_map(|value| value.trim().trim_matches('"').split(' '))
            .any(|word| word == name)
    };
    if is("arch") {
        "sudo pacman -S libheif"
    } else if is("rhel") || is("centos") {
        // RPM Fusion builds on EPEL there, which has libheif itself.
        "sudo dnf install https://dl.fedoraproject.org/pub/epel/epel-release-latest-$(rpm -E %rhel).noarch.rpm https://mirrors.rpmfusion.org/free/el/rpmfusion-free-release-$(rpm -E %rhel).noarch.rpm && sudo dnf install libheif-freeworld"
    } else if is("fedora") {
        "sudo dnf install https://mirrors.rpmfusion.org/free/fedora/rpmfusion-free-release-$(rpm -E %fedora).noarch.rpm && sudo dnf install libheif-freeworld"
    } else if os_release
        .lines()
        .any(|line| line.trim_end().ends_with("CODENAME=bookworm"))
    {
        // Debian 12 and what is made from it: the decoder is in the library.
        "sudo apt install libheif1"
    } else {
        "sudo apt install libheif-plugin-libde265"
    }
}

impl Library {
    /// A library looked for in every place, writing the hit back into
    /// `settings` when the host lent them; `config_dir` holds the per-user
    /// plugins directory.
    #[must_use]
    pub fn new(settings: Option<Arc<dyn SettingsStore>>, config_dir: Option<PathBuf>) -> Self {
        Self {
            settings,
            config_dir,
            search: Search::Everywhere,
            bound: Mutex::new(None),
        }
    }

    /// The same library, looked for by `search` only.
    #[must_use]
    pub fn with_search(mut self, search: Search) -> Self {
        self.search = search;
        self
    }

    fn lock(&self) -> MutexGuard<'_, Option<Arc<Heif>>> {
        self.bound.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The setting as a path, when it is set.
    fn setting(&self) -> Option<PathBuf> {
        match self.settings.as_ref()?.get(ID, LIBRARY_SETTING)? {
            Value::Text(text) if !text.trim().is_empty() => Some(PathBuf::from(text.trim())),
            _ => None,
        }
    }

    /// The files tried, in order: the setting, beside the binary, the
    /// plugins directories, the platform's usual installations.
    #[must_use]
    pub fn candidates(&self) -> Vec<PathBuf> {
        let mut out = self.setting().map_or_default(|setting| files_at(&setting));
        if self.search == Search::SettingOnly {
            return out;
        }
        let mut dirs = Vec::new();
        if let Ok(exe) = std::env::current_exe()
            && let Some(dir) = exe.parent()
        {
            dirs.push(dir.to_path_buf());
            dirs.push(dir.join("plugins").join(ID.0));
        }
        if let Some(config) = &self.config_dir {
            dirs.push(config.join("plugins").join(ID.0));
        }
        let beside = dirs
            .iter()
            .flat_map(|dir| LIBRARY_FILES.iter().map(|file| dir.join(file)));
        for file in beside.chain(usual_locations()) {
            if !out.contains(&file) {
                out.push(file);
            }
        }
        out
    }

    /// The library with an HEVC decoder, loading it on the first call: the
    /// candidates in order, then the system loader; the first hit goes into
    /// the setting.
    ///
    /// # Errors
    ///
    /// What the pane shows when there is none; the next call looks again.
    pub fn bind(&self) -> Result<Arc<Heif>, Box<MissingLibrary>> {
        // Held while looking, so that photos opened together load it once.
        let mut bound = self.lock();
        if let Some(heif) = bound.as_ref() {
            return Ok(Arc::clone(heif));
        }
        let mut tried = Vec::new();
        let mut without_decoder = false;
        let mut decodes = |heif: &Heif, tried: &mut Vec<String>| {
            let decodes = heif.decodes_hevc();
            if !decodes {
                without_decoder = true;
                tried.push(t!(
                    "preview-heic-without-decoder",
                    path = heif.path().display().to_string(),
                    version = heif.version()
                ));
            }
            decodes
        };
        for path in self.candidates() {
            if !path.is_file() {
                tried.push(t!(
                    "preview-heic-not-there",
                    path = path.display().to_string()
                ));
                continue;
            }
            match Heif::load(&path) {
                Ok(heif) if decodes(&heif, &mut tried) => {
                    self.remember(&path);
                    tracing::info!(path = %path.display(), version = heif.version(), "libheif loaded");
                    *bound = Some(Arc::clone(&heif));
                    return Ok(heif);
                }
                Ok(heif) => heif.unload(),
                Err(HeifError::Second { path }) => tried.push(t!(
                    "preview-heic-after-restart",
                    path = path.display().to_string()
                )),
                Err(error) => tried.push(error.to_string()),
            }
        }
        if self.search == Search::Everywhere {
            match Heif::load(Path::new(LIBRARY_FILES[0])) {
                Ok(heif) if decodes(&heif, &mut tried) => {
                    tracing::info!(version = heif.version(), "libheif from the system loader");
                    *bound = Some(Arc::clone(&heif));
                    return Ok(heif);
                }
                Ok(heif) => heif.unload(),
                Err(error) => {
                    tried.push(t!("preview-heic-system-loader", error = error.to_string()));
                }
            }
        }
        Err(Box::new(missing(without_decoder, &tried.join("\n"))))
    }

    /// Writes the hit into the setting, unless it is what the setting led
    /// to.
    fn remember(&self, path: &Path) {
        if self.setting().as_deref() != Some(path)
            && let Some(settings) = &self.settings
            && let Err(error) =
                settings.set(ID, LIBRARY_SETTING, Value::Text(path.display().to_string()))
        {
            tracing::warn!(%error, "the libheif path was not written to the setting");
        }
    }
}

/// The message for a library that is not there, or one without its decoder:
/// the command that installs both, the setting *Browse…* fills, and `tried`
/// on where it was looked for.
fn missing(without_decoder: bool, tried: &str) -> MissingLibrary {
    MissingLibrary {
        name: if without_decoder {
            t!("preview-heic-decoder")
        } else {
            "libheif".to_owned()
        },
        install: install_hint().to_owned(),
        setting: (ID, LIBRARY_SETTING),
        filters: vec![DialogFilter {
            name: "libheif library",
            extensions: &["so", "so.1", "dylib", "dll"],
        }],
        detail: format!(
            "{}\n{}\n{tried}",
            t!("preview-heic-what-libheif-does", address = ADDRESS),
            t!("preview-heic-looked-in")
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_is_the_one_of_the_distribution() {
        for (os_release, start) in [
            ("NAME=\"Arch Linux\"\nID=arch\n", "sudo pacman"),
            ("ID=cachyos\nID_LIKE=arch\n", "sudo pacman"),
            ("ID=fedora\nVERSION_ID=44\n", "sudo dnf"),
            (
                "ID=\"almalinux\"\nID_LIKE=\"rhel centos fedora\"\n",
                "sudo dnf install https://dl.fedoraproject.org/pub/epel",
            ),
            (
                "ID=ubuntu\nID_LIKE=debian\nVERSION_CODENAME=noble\n",
                "sudo apt install libheif-plugin-libde265",
            ),
            (
                "VERSION_CODENAME=bookworm\nID=debian\n",
                "sudo apt install libheif1",
            ),
            (
                "ID=linuxmint\nID_LIKE=debian\nDEBIAN_CODENAME=bookworm\n",
                "sudo apt install libheif1",
            ),
            (
                "ID=debian\nHOME_URL=\"https://archlinux.org\"\n",
                "sudo apt",
            ),
            ("", "sudo apt"),
        ] {
            assert!(linux_hint(os_release).starts_with(start), "{os_release}");
        }
    }

    #[test]
    fn a_library_without_its_decoder_is_told_from_no_library() {
        ext::i18n::add_bundled("en", include_str!("../locales/en.ftl"));
        assert_eq!(missing(false, "").name, "libheif");
        let missing = missing(true, "/usr/lib/libheif.so.1: libheif 1.17.6");
        assert_eq!(missing.name, "the HEVC decoder of libheif");
        assert!(missing.detail.ends_with("libheif 1.17.6"));
        assert_ne!(missing.install, ADDRESS);
    }
}
