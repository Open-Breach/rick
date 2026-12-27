//! Installing and removing plugins in the per-user plugins folder
//! (SPEC.md *Extensions dialogue*).
//!
//! A plugin package, an `.rkp` file, is a zip archive of a plugin's
//! folder. [`install`] unpacks it into the plugins folder as it is: it
//! checks nothing and asks nothing, a plugin already there under the same
//! name is replaced, and whether the result is a plugin is found out by
//! the loader at the next start, as for a folder put there by hand. One
//! thing holds whatever the archive says: nothing is written outside the
//! plugins folder. [`remove`] deletes a plugin's folder. [`describe`]
//! reads what a folder's `plugin.toml` says, for the row a plugin
//! installed in this session gets before the host has seen it.
//!
//! [`Record`] is `installed.toml` in the plugins folder
//! (specs/plugin-distribution.md §7, *The record*): per plugin folder,
//! where the plugin came from, its version and the SHA-256 of its
//! package. A plugin put into the folder by hand has no entry.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use ext::{Points, t};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use crate::{ConnectionKind, Plugin, PluginStatus};

/// The folder in the config directory whose subfolders are the user's
/// plugins.
pub const PLUGINS_DIR: &str = "plugins";

/// The file name extension of a plugin package.
pub const PACKAGE_EXTENSION: &str = "rkp";

/// What the file dialogue of *Install from file…* looks for.
pub const PACKAGE_FILTER: platform::DialogFilter = platform::DialogFilter {
    name: "Rick plugin package",
    extensions: &[PACKAGE_EXTENSION],
};

/// The manifest file in a plugin's folder.
pub(crate) const MANIFEST_FILE: &str = "plugin.toml";

/// Why a package was not installed or a plugin not removed.
#[derive(Debug, thiserror::Error)]
pub enum PluginError {
    /// The package could not be read as a zip archive.
    #[error("{}", t!("plugins-not-a-package", path = .0.display().to_string(), error = .1.as_str()))]
    Package(PathBuf, String),
    /// Neither the archive nor the file's name gives the folder a name.
    #[error("{}", t!("plugins-no-folder-name", path = .0.display().to_string()))]
    Unnamed(PathBuf),
    /// The folder is not one of the per-user plugins folder.
    #[error("{}", t!("plugins-not-in-the-folder", path = .0.display().to_string()))]
    Outside(PathBuf),
    /// Reading or writing failed.
    #[error("{0}: {1}")]
    Io(PathBuf, #[source] io::Error),
}

/// The file beside the binary by which a Rick that a package manager
/// installed says so: the deb and the rpm install it, holding `deb` or
/// `rpm`, and the archives have none (specs/plugin-distribution.md §7,
/// *A packaged Rick*).
pub const PACKAGE_FILE: &str = "package";

/// The package manager a packaged Rick takes its separate plugins from,
/// as `rick-plugin-<id>` packages. Such a Rick shows the command and
/// downloads nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Packaging {
    /// A deb: `apt`.
    Deb,
    /// An rpm: `dnf`.
    Rpm,
}

impl Packaging {
    /// What the file [`PACKAGE_FILE`] beside the binary `exe` says;
    /// `None` without the file — an archive, a development build — and
    /// for a file that names neither kind, which is logged.
    #[must_use]
    pub fn beside(exe: &Path) -> Option<Self> {
        let file = exe.parent()?.join(PACKAGE_FILE);
        let text = fs::read_to_string(&file).ok()?;
        match text.trim() {
            "deb" => Some(Self::Deb),
            "rpm" => Some(Self::Rpm),
            other => {
                tracing::warn!(file = %file.display(), says = other, "not a kind of package");
                None
            }
        }
    }

    /// The command that installs the plugin `id`: `sudo apt install
    /// rick-plugin-git`, `sudo dnf install rick-plugin-git`.
    #[must_use]
    pub fn command(self, id: &str) -> String {
        match self {
            Self::Deb => format!("sudo apt install rick-plugin-{id}"),
            Self::Rpm => format!("sudo dnf install rick-plugin-{id}"),
        }
    }
}

/// Whether `url` is an address *Install from URL…* takes: `https://` with
/// a host, or plain `http://` to this machine — a loopback address or the
/// name `localhost` — so that no plain-HTTP request for a plugin leaves
/// it.
#[must_use]
pub fn is_package_address(url: &str) -> bool {
    plugins_registry::is_package_address(url)
}

/// The error of an install job that fails with `text`, the user's words
/// for what went wrong.
pub(crate) fn failure(text: impl Into<String>) -> types::Error {
    types::Error::Io(io::Error::other(text.into()))
}

/// What the error of an install job says: the words [`failure`] was
/// given, without the kind of error before them.
pub(crate) fn said(error: &types::Error) -> String {
    match error {
        types::Error::Io(inner) => inner.to_string(),
        other => other.to_string(),
    }
}

/// Unpacks `package` into `plugins` as [`install`] does, notes in the
/// record that it came from `origin` — with the package's SHA-256, the
/// version its manifest gives and, for a download, the `url` — and
/// returns the plugin's row with the record as it is now.
///
/// # Errors
///
/// What [`install`] returns, and the I/O error of hashing the package. A
/// record that cannot be written is logged: the plugin is installed all
/// the same, as one put there by hand.
pub fn unpack(
    package: &Path,
    plugins: &Path,
    origin: Origin,
    url: Option<String>,
) -> Result<(Plugin, Record), PluginError> {
    let sha256 = sha256_of(package)?;
    let folder = install(package, plugins)?;
    let plugin = describe(&folder);
    let folder_sha256 = crate::trust::folder_sha256(&folder).unwrap_or_else(|error| {
        tracing::warn!(%error, "the plugin's folder is not hashed");
        String::new()
    });
    let entry = Installed {
        source: origin,
        version: plugin.version.clone(),
        sha256,
        folder_sha256,
        url,
    };
    let record = Record::note(plugins, &folder, entry).unwrap_or_else(|error| {
        tracing::warn!(%error, "the plugin record is not written");
        Record::read(plugins)
    });
    Ok((plugin, record))
}

/// The file in the per-user plugins folder that notes where each plugin
/// came from.
pub const RECORD_FILE: &str = "installed.toml";

/// Where an installed plugin came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Origin {
    /// *Install* in the *Available* view: the package was checked against
    /// the signed plugin list.
    Registry,
    /// *Install from file…*: nothing was checked.
    File,
    /// *Install from URL…*: nothing was checked.
    Url,
}

/// One entry of [`Record`]: what is known of how a plugin got into the
/// per-user plugins folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Installed {
    /// Where it came from.
    pub source: Origin,
    /// The plugin's version, as its manifest gave it when it was
    /// installed.
    #[serde(default)]
    pub version: String,
    /// The SHA-256 of the package it was unpacked from, in hexadecimal.
    #[serde(default)]
    pub sha256: String,
    /// The SHA-256 of the folder as it was unpacked
    /// ([`crate::trust::folder_sha256`]): a plugin of the registry whose
    /// folder still has it is loaded without a question. Empty where Rick
    /// 0.6 wrote the entry.
    #[serde(default)]
    pub folder_sha256: String,
    /// The address the package was downloaded from, for [`Origin::Url`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

/// `installed.toml`: one table per plugin folder of the per-user plugins
/// folder that Rick unpacked itself, under the folder's name — which is
/// the plugin's id for every package a release publishes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Record(BTreeMap<String, Installed>);

/// One writer of the record at a time: an install and a remove that end
/// together each read the file, change it and write it back.
static RECORD: Mutex<()> = Mutex::new(());

impl Record {
    /// The entry of the plugin folder `dir`.
    #[must_use]
    pub fn get(&self, dir: &Path) -> Option<&Installed> {
        self.0.get(dir.file_name()?.to_str()?)
    }

    /// The folders with an entry, in name order.
    pub fn folders(&self) -> impl Iterator<Item = &str> {
        self.0.keys().map(String::as_str)
    }

    /// Reads the record of the plugins folder `plugins`. A missing file
    /// is an empty record, and so is one that cannot be read, which is
    /// logged: the record says where plugins came from, and a plugin
    /// without an entry is one nobody vouches for.
    #[must_use]
    pub fn read(plugins: &Path) -> Self {
        let path = plugins.join(RECORD_FILE);
        match fs::read_to_string(&path) {
            Ok(text) => toml::from_str(&text).unwrap_or_else(|error| {
                tracing::warn!(%error, path = %path.display(), "the plugin record is not read");
                Self::default()
            }),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Self::default(),
            Err(error) => {
                tracing::warn!(%error, path = %path.display(), "the plugin record is not read");
                Self::default()
            }
        }
    }

    /// Writes the record through a temporary file renamed over the old
    /// one.
    fn write(&self, plugins: &Path) -> Result<(), PluginError> {
        let path = plugins.join(RECORD_FILE);
        let text = toml::to_string(self)
            .map_err(|error| PluginError::Io(path.clone(), io::Error::other(error)))?;
        fs::create_dir_all(plugins).map_err(|error| PluginError::Io(plugins.to_owned(), error))?;
        let part = plugins.join(format!("{RECORD_FILE}.part"));
        fs::write(&part, text).map_err(|error| PluginError::Io(part.clone(), error))?;
        fs::rename(&part, &path).map_err(|error| {
            let _ = fs::remove_file(&part);
            PluginError::Io(path, error)
        })
    }

    /// Reads the record, changes it and writes it back when it changed;
    /// returns it as it is on the disk afterwards.
    fn change(plugins: &Path, change: impl FnOnce(&mut Self)) -> Result<Self, PluginError> {
        let _one = RECORD.lock().unwrap_or_else(PoisonError::into_inner);
        let before = Self::read(plugins);
        let mut record = before.clone();
        change(&mut record);
        if record != before {
            record.write(plugins)?;
        }
        Ok(record)
    }

    /// Notes that the plugin folder `dir` of `plugins` was unpacked from
    /// a package, in place of what the record said of it before.
    ///
    /// # Errors
    ///
    /// The I/O error of the write.
    pub fn note(plugins: &Path, dir: &Path, entry: Installed) -> Result<Self, PluginError> {
        let name = folder_name(dir)?;
        Self::change(plugins, |record| {
            record.0.insert(name, entry);
        })
    }

    /// Drops the entry of the plugin folder `dir`, which was removed.
    ///
    /// # Errors
    ///
    /// The I/O error of the write.
    pub fn forget(plugins: &Path, dir: &Path) -> Result<Self, PluginError> {
        let name = folder_name(dir)?;
        Self::change(plugins, |record| {
            record.0.remove(&name);
        })
    }

    /// The record at a start: every entry whose folder is gone is
    /// dropped, in the file as well. A file that cannot be written is
    /// logged, and the record is right for this session all the same.
    #[must_use]
    pub fn prune(plugins: &Path) -> Self {
        let _one = RECORD.lock().unwrap_or_else(PoisonError::into_inner);
        let before = Self::read(plugins);
        let mut record = before.clone();
        record.0.retain(|name, _| plugins.join(name).is_dir());
        if record != before
            && let Err(error) = record.write(plugins)
        {
            tracing::warn!(%error, "the plugin record is not written");
        }
        record
    }
}

/// The name of the plugin folder `dir`, which a record's entry is under.
fn folder_name(dir: &Path) -> Result<String, PluginError> {
    dir.file_name()
        .and_then(|name| name.to_str())
        .filter(|name| is_folder_name(name))
        .map(str::to_owned)
        .ok_or_else(|| PluginError::Outside(dir.to_owned()))
}

/// The SHA-256 of the file `path`, in lower-case hexadecimal: what the
/// record keeps of a package.
///
/// # Errors
///
/// The I/O error of the read.
pub fn sha256_of(path: &Path) -> Result<String, PluginError> {
    let at = |error| PluginError::Io(path.to_owned(), error);
    let mut file = fs::File::open(path).map_err(at)?;
    let mut hash = Sha256::new();
    io::copy(&mut file, &mut hash).map_err(at)?;
    Ok(hash
        .finalize()
        .iter()
        .fold(String::with_capacity(64), |mut text, byte| {
            use std::fmt::Write as _;
            // Writing into a String cannot fail.
            let _ = write!(text, "{byte:02x}");
            text
        }))
}

/// A path of an archive entry as the list of its plain names; `None` for
/// one that is absolute, climbs with `..` or is empty, which is never
/// written.
fn plain(path: &Path) -> Option<Vec<String>> {
    let mut names = Vec::new();
    for component in path.components() {
        match component {
            Component::Normal(name) => names.push(name.to_str()?.to_owned()),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    (!names.is_empty()).then_some(names)
}

/// Whether `name` can be a plugin folder's name: one plain name that does
/// not start with a dot.
fn is_folder_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && Path::new(name).components().count() == 1
        && matches!(
            Path::new(name).components().next(),
            Some(Component::Normal(_))
        )
}

/// Where a folder stands on its way in or out: beside the plugins folder,
/// on the same file system, so that nothing half done is ever taken for a
/// plugin and a folder changes hands with one rename.
fn staging(plugins: &Path) -> PathBuf {
    plugins.with_file_name(".plugins-staging")
}

/// One install or remove at a time: they share the staging folder, and
/// the second of two that ran together would empty it under the first.
static STAGING: Mutex<()> = Mutex::new(());

/// An empty staging folder; what an earlier run left behind goes first.
fn fresh_staging(plugins: &Path) -> Result<PathBuf, PluginError> {
    let dir = staging(plugins);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).map_err(|error| PluginError::Io(dir.clone(), error))?;
    Ok(dir)
}

/// Unpacks the package into `plugins`, the per-user plugins folder, and
/// returns the plugin folder it made.
///
/// The folder is the one the archive holds when everything in it sits in
/// one top-level folder, and is otherwise named after the package file,
/// whose entries are then the folder's contents. A plugin folder of that
/// name is replaced. The archive is unpacked beside the plugins folder
/// first and moved in when it is whole, so a package that cannot be read
/// leaves the plugin that was there as it was. Symbolic links in the
/// archive are not written.
///
/// # Errors
///
/// [`PluginError::Package`] when the file is no zip archive,
/// [`PluginError::Unnamed`] when no folder name can be had, and the I/O
/// error of the first write that failed.
pub fn install(package: &Path, plugins: &Path) -> Result<PathBuf, PluginError> {
    let bad =
        |error: zip::result::ZipError| PluginError::Package(package.to_owned(), error.to_string());
    let file =
        fs::File::open(package).map_err(|error| PluginError::Io(package.to_owned(), error))?;
    let mut archive = zip::ZipArchive::new(io::BufReader::new(file)).map_err(bad)?;

    // What the archive holds, and whether one folder holds all of it.
    let mut entries = Vec::new();
    for index in 0..archive.len() {
        let entry = archive.by_index(index).map_err(bad)?;
        let Some(names) = entry.enclosed_name().as_deref().and_then(plain) else {
            tracing::warn!(entry = ?entry.name_raw(), "entry outside the plugin folder skipped");
            continue;
        };
        if entry.is_symlink() {
            tracing::warn!(entry = ?names, "symbolic link skipped");
            continue;
        }
        entries.push((index, names, entry.is_dir()));
    }
    let top = entries.first().map(|(_, names, _)| names[0].clone());
    let wrapped = top.as_ref().is_some_and(|top| {
        entries
            .iter()
            .all(|(_, names, dir)| names[0] == *top && (names.len() > 1 || *dir))
    });
    let name = if wrapped {
        top.unwrap_or_default()
    } else {
        package
            .file_stem()
            .map_or_default(|stem| stem.to_string_lossy().into_owned())
    };
    if !is_folder_name(&name) {
        return Err(PluginError::Unnamed(package.to_owned()));
    }

    let at = |path: &Path| {
        let path = path.to_owned();
        move |error| PluginError::Io(path, error)
    };
    let _one = STAGING.lock().unwrap_or_else(PoisonError::into_inner);
    let staging = fresh_staging(plugins)?;
    let part = staging.join(&name);
    let old = staging.join(format!("{name}.old"));
    let target = plugins.join(&name);
    let unpacked = (|| {
        fs::create_dir_all(&part).map_err(at(&part))?;
        for (index, names, dir) in &entries {
            let inside = &names[usize::from(wrapped)..];
            let path = inside
                .iter()
                .fold(part.clone(), |path, name| path.join(name));
            if *dir {
                fs::create_dir_all(&path).map_err(at(&path))?;
                continue;
            }
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).map_err(at(parent))?;
            }
            let mut entry = archive.by_index(*index).map_err(bad)?;
            let mut out = fs::File::create(&path).map_err(at(&path))?;
            io::copy(&mut entry, &mut out).map_err(at(&path))?;
        }
        fs::create_dir_all(plugins).map_err(at(plugins))?;
        // The plugin that was there steps aside, whole, and comes back if
        // the new one cannot take its place.
        let replaced = target.exists();
        if replaced {
            fs::rename(&target, &old).map_err(at(&target))?;
        }
        fs::rename(&part, &target).map_err(|error| {
            if replaced {
                let _ = fs::rename(&old, &target);
            }
            PluginError::Io(target.clone(), error)
        })
    })();
    let _ = fs::remove_dir_all(&staging);
    unpacked.map(|()| target)
}

/// Deletes the plugin folder `dir`, which must be a folder directly in
/// `plugins`, the per-user plugins folder. The folder leaves the plugins
/// folder whole, with one rename, before it is deleted: a folder that
/// cannot go stays as it was.
///
/// # Errors
///
/// [`PluginError::Outside`] for any other path, otherwise the I/O error.
pub fn remove(dir: &Path, plugins: &Path) -> Result<(), PluginError> {
    let name = dir
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| is_folder_name(name));
    let (Some(name), true) = (name, dir.parent() == Some(plugins)) else {
        return Err(PluginError::Outside(dir.to_owned()));
    };
    let _one = STAGING.lock().unwrap_or_else(PoisonError::into_inner);
    let staging = fresh_staging(plugins)?;
    let moved =
        fs::rename(dir, staging.join(name)).map_err(|error| PluginError::Io(dir.to_owned(), error));
    let _ = fs::remove_dir_all(&staging);
    moved
}

/// What the row of a plugin folder needs from its `plugin.toml`; every
/// key may be missing, since nothing was checked.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct Described {
    id: Option<String>,
    #[serde(default)]
    pub(crate) name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    icon: String,
    #[serde(default)]
    pub(crate) version: String,
    #[serde(default)]
    points: Vec<String>,
    #[serde(default)]
    previews: Vec<String>,
    #[serde(default)]
    markers: Vec<String>,
    #[serde(default)]
    connections: Vec<DescribedConnection>,
    #[serde(default)]
    contributions: Vec<DescribedContribution>,
    #[serde(default)]
    pub(crate) permissions: Vec<String>,
    #[serde(default)]
    library: BTreeMap<String, String>,
}

impl Described {
    /// The plugin's id: the folder's name where the manifest gives none.
    pub(crate) fn id_in(&self, dir: &Path) -> String {
        self.id.clone().unwrap_or_else(|| {
            dir.file_name()
                .map_or_default(|name| name.to_string_lossy().into_owned())
        })
    }

    /// The file name of its library on this system.
    pub(crate) fn library(&self) -> Option<&str> {
        self.library
            .get(std::env::consts::OS)
            .map(String::as_str)
            .filter(|name| Path::new(name).file_name() == Some(name.as_ref()))
    }
}

/// What the `plugin.toml` of the plugin folder `dir` says; nothing when
/// there is none that can be read.
pub(crate) fn described(dir: &Path) -> Described {
    fs::read_to_string(dir.join(MANIFEST_FILE))
        .ok()
        .and_then(|text| toml::from_str(&text).ok())
        .unwrap_or_default()
}

/// A `[[contributions]]` table of a `plugin.toml`, as far as a row needs
/// it.
#[derive(Debug, Default, Deserialize)]
struct DescribedContribution {
    #[serde(default)]
    kind: String,
}

/// A `[[connections]]` table of a `plugin.toml`, as far as a row needs
/// it.
#[derive(Debug, Default, Deserialize)]
struct DescribedConnection {
    #[serde(default)]
    section: String,
    #[serde(default)]
    title: String,
}

/// The row of the plugin folder `dir`, unpacked in this session: what its
/// `plugin.toml` says about it, or the folder's name alone when it has
/// none that can be read. The next start decides whether it loads.
#[must_use]
pub fn describe(dir: &Path) -> Plugin {
    let said = described(dir);
    let id = said.id_in(dir);
    let mut unknown_kinds: Vec<String> = Vec::new();
    for DescribedContribution { kind } in said.contributions {
        if !ext::CONTRIBUTION_KINDS.contains(&kind.as_str()) && !unknown_kinds.contains(&kind) {
            unknown_kinds.push(kind);
        }
    }
    Plugin {
        id,
        name: said.name,
        description: said.description,
        icon: said.icon,
        version: said.version,
        points: said
            .points
            .iter()
            .filter_map(|name| Points::named(name))
            .fold(Points::empty(), |all, point| all | point),
        previews: said.previews,
        markers: said.markers,
        connections: said
            .connections
            .into_iter()
            .filter_map(|kind| {
                Some(ConnectionKind {
                    section: ext::ConnectionSection::named(&kind.section)?,
                    title: kind.title,
                })
            })
            .collect(),
        unknown_kinds,
        permissions: said.permissions,
        status: PluginStatus::Installed,
        path: dir.to_owned(),
        built_in: false,
        removed: false,
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use super::*;

    /// Writes a zip archive of `files` (name, content; a name ending in
    /// `/` is a folder) to `path`.
    fn package(path: &Path, files: &[(&str, &str)]) {
        let file = fs::File::create(path).unwrap_or_else(|e| panic!("{e}"));
        let mut zip = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default();
        for (name, content) in files {
            if name.ends_with('/') {
                zip.add_directory(*name, options)
                    .unwrap_or_else(|e| panic!("{e}"));
            } else {
                zip.start_file(*name, options)
                    .unwrap_or_else(|e| panic!("{e}"));
                zip.write_all(content.as_bytes())
                    .unwrap_or_else(|e| panic!("{e}"));
            }
        }
        zip.finish().unwrap_or_else(|e| panic!("{e}"));
    }

    const MANIFEST: &str = "id = \"hello\"\nname = \"Hello\"\ndescription = \"Says hello.\"\n\
                            version = \"1.2.0\"\npoints = [\"action\", \"previewer\"]\n\
                            previews = [\"hi\"]\n\
                            [[contributions]]\nkind = \"action\"\nid = \"hello.say\"\nshortcut = [\"F5\"]\n\
                            [[contributions]]\nkind = \"widget\"\nedge = \"left\"\n";

    #[test]
    fn a_package_of_a_folder_is_unpacked_under_the_folder_s_name() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let plugins = dir.path().join("plugins");
        let rkp = dir.path().join("download.rkp");
        package(
            &rkp,
            &[
                ("hello/", ""),
                ("hello/plugin.toml", MANIFEST),
                ("hello/lib/libhello.so", "library"),
            ],
        );
        let made = install(&rkp, &plugins).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(made, plugins.join("hello"));
        assert_eq!(
            fs::read_to_string(made.join("lib/libhello.so")).unwrap_or_default(),
            "library"
        );
        let row = describe(&made);
        assert_eq!(
            (row.id.as_str(), row.name.as_str(), row.version.as_str()),
            ("hello", "Hello", "1.2.0")
        );
        assert_eq!(row.description, "Says hello.");
        assert_eq!(row.points, Points::ACTION | Points::PREVIEWER);
        assert_eq!(row.previews, ["hi"]);
        assert_eq!(row.unknown_kinds, ["widget"]);
        assert_eq!(row.status, PluginStatus::Installed);
        assert!(!row.built_in && !row.removed);
        assert_eq!(fs::read_dir(&plugins).map(Iterator::count).ok(), Some(1));
    }

    #[test]
    fn a_package_of_a_folder_s_contents_is_unpacked_under_the_package_s_name() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let plugins = dir.path().join("plugins");
        let rkp = dir.path().join("hello.rkp");
        package(&rkp, &[("plugin.toml", MANIFEST), ("libhello.so", "new")]);
        // A plugin already there under that name is replaced, whole.
        fs::create_dir_all(plugins.join("hello")).unwrap_or_else(|e| panic!("{e}"));
        fs::write(plugins.join("hello/old.txt"), "old").unwrap_or_else(|e| panic!("{e}"));
        let made = install(&rkp, &plugins).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(made, plugins.join("hello"));
        assert!(made.join("plugin.toml").is_file());
        assert!(!made.join("old.txt").exists(), "the old plugin is gone");
    }

    #[test]
    fn nothing_is_written_outside_the_plugins_folder() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let plugins = dir.path().join("config/plugins");
        let rkp = dir.path().join("sly.rkp");
        package(
            &rkp,
            &[
                ("plugin.toml", MANIFEST),
                ("../escaped.txt", "out"),
                ("../../escaped.txt", "out"),
                ("/tmp/rick-escaped.txt", "out"),
            ],
        );
        let made = install(&rkp, &plugins).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(made, plugins.join("sly"));
        assert!(made.join("plugin.toml").is_file());
        assert!(!plugins.join("escaped.txt").exists());
        assert!(!dir.path().join("config/escaped.txt").exists());
        assert!(!dir.path().join("escaped.txt").exists());
        // Only the plugin's folder is in the plugins folder.
        assert_eq!(fs::read_dir(&plugins).map(Iterator::count).ok(), Some(1));
    }

    #[test]
    fn a_file_that_is_no_archive_leaves_the_plugin_that_was_there() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let plugins = dir.path().join("plugins");
        fs::create_dir_all(plugins.join("hello")).unwrap_or_else(|e| panic!("{e}"));
        fs::write(plugins.join("hello/plugin.toml"), MANIFEST).unwrap_or_else(|e| panic!("{e}"));
        let rkp = dir.path().join("hello.rkp");
        fs::write(&rkp, "not a zip").unwrap_or_else(|e| panic!("{e}"));
        assert!(matches!(
            install(&rkp, &plugins),
            Err(PluginError::Package(..))
        ));
        assert!(plugins.join("hello/plugin.toml").is_file());
        assert_eq!(fs::read_dir(&plugins).map(Iterator::count).ok(), Some(1));
    }

    #[test]
    fn remove_deletes_a_plugin_folder_and_nothing_else() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let plugins = dir.path().join("plugins");
        let hello = plugins.join("hello");
        fs::create_dir_all(&hello).unwrap_or_else(|e| panic!("{e}"));
        fs::write(hello.join("plugin.toml"), MANIFEST).unwrap_or_else(|e| panic!("{e}"));
        let elsewhere = dir.path().join("elsewhere");
        fs::create_dir_all(&elsewhere).unwrap_or_else(|e| panic!("{e}"));
        assert!(matches!(
            remove(&elsewhere, &plugins),
            Err(PluginError::Outside(_))
        ));
        assert!(matches!(
            remove(&plugins, &plugins),
            Err(PluginError::Outside(_))
        ));
        assert!(elsewhere.is_dir() && plugins.is_dir());
        remove(&hello, &plugins).unwrap_or_else(|e| panic!("{e}"));
        assert!(!hello.exists() && plugins.is_dir());
    }

    /// A packaged Rick says so in the file `package` beside its binary
    /// (specs/plugin-distribution.md §7): `deb` or `rpm`, and the command
    /// that installs a plugin follows from it.
    #[test]
    fn the_package_file_beside_the_binary_names_the_package_manager() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let exe = dir.path().join("rick");
        // An archive has no such file.
        assert_eq!(Packaging::beside(&exe), None);
        for (says, kind, command) in [
            ("deb\n", Packaging::Deb, "sudo apt install rick-plugin-git"),
            ("rpm", Packaging::Rpm, "sudo dnf install rick-plugin-git"),
        ] {
            fs::write(dir.path().join(PACKAGE_FILE), says).unwrap_or_else(|e| panic!("{e}"));
            assert_eq!(Packaging::beside(&exe), Some(kind));
            assert_eq!(kind.command("git"), command);
        }
        // A file that names no kind of package is none.
        fs::write(dir.path().join(PACKAGE_FILE), "flatpak").unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(Packaging::beside(&exe), None);
    }

    #[test]
    fn a_folder_without_a_manifest_is_a_row_under_its_name() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let folder = dir.path().join("mystery");
        fs::create_dir_all(&folder).unwrap_or_else(|e| panic!("{e}"));
        let row = describe(&folder);
        assert_eq!(row.id, "mystery");
        assert!(row.name.is_empty() && row.points.is_empty());
    }
}
