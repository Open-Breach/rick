//! Discovery of the plugins directories, the manifest checks and the loading
//! of every plugin at start, and of one that is installed later.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ext::{Extension, Platforms, Points};
use platform::{Platform, loader};
use tracing::{debug, info, info_span, warn};

use crate::boundary;
use crate::load::{LoadError, Loaded};
use crate::manifest::{self, ConnectionToml, Head, MANIFEST_FILE, ManifestError, PluginToml};

/// The directory, beside the binary and in the config directory, whose
/// subdirectories are plugins.
pub const PLUGINS_DIR: &str = "plugins";

/// Which of the two plugins directories a plugin was found in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Source {
    /// `<binary dir>/plugins/`.
    BesideBinary,
    /// `<config dir>/plugins/`; wins over the other on an id clash.
    PerUser,
}

impl Source {
    /// A short description for the table.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::BesideBinary => "beside the binary",
            Self::PerUser => "per-user",
        }
    }
}

/// What became of a plugin that was found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PluginStatus {
    /// Loaded; its contributions are registered.
    Loaded,
    /// Listed in `rick.toml` as disabled: on disk, not loaded.
    Disabled,
    /// Of the per-user folder, and the user has not allowed it as it is
    /// ([`Options::trusted`]): on disk, not loaded.
    Untrusted,
    /// Not loaded, for the reason given.
    Refused(String),
}

/// One row of the plugins table: a plugin directory that was found, what
/// its manifest says and what became of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plugin {
    /// The extension id; the directory's name when the manifest could not
    /// be read.
    pub id: String,
    /// The name the manifest gives.
    pub name: String,
    /// What the manifest says the plugin does; empty when it says nothing.
    pub description: String,
    /// The name of its icon, as the manifest gives it; empty when it gives
    /// none.
    pub icon: String,
    /// The version the manifest gives.
    pub version: String,
    /// The points the manifest lists.
    pub points: Points,
    /// The file name extensions its previewers claim, as the manifest
    /// lists them.
    pub previews: Vec<String>,
    /// The names of an entry that make a folder the plugin's business, as
    /// the manifest lists them.
    pub markers: Vec<String>,
    /// The kinds of connection it adds to *Connect…* in the side panel, as
    /// the manifest lists them.
    pub connections: Vec<ConnectionToml>,
    /// The kinds of contribution its manifest lists that this Rick does not
    /// know.
    pub unknown_kinds: Vec<String>,
    /// What the manifest says it uses, by the names of `ext::permission` or
    /// its own.
    pub permissions: Vec<String>,
    /// The plugin's directory.
    pub dir: PathBuf,
    /// Which plugins directory it was found in.
    pub source: Source,
    /// Loaded, disabled or refused.
    pub status: PluginStatus,
}

/// Whether the plugin `id` in the folder given may be loaded: what the
/// application asks the user (specs/system-integration.md §9).
pub type Trusted = Arc<dyn Fn(&str, &Path) -> bool + Send + Sync>;

/// What the host is told at start.
#[derive(Clone, Default)]
pub struct Options {
    /// The plugins directories to scan, in order; see [`Options::dirs`].
    pub dirs: Vec<(Source, PathBuf)>,
    /// Ids the user disabled (`[plugins] disabled` in `rick.toml`): listed,
    /// not loaded.
    pub disabled: Vec<String>,
    /// Ids of the extensions compiled into the binary, which a plugin of the
    /// same id cannot replace.
    pub compiled_in: Vec<String>,
    /// The platform whose services every plugin is lent while it registers
    /// (`ext::Registry::host`); the one the binary runs on when `None`.
    pub platform: Option<Arc<dyn Platform>>,
    /// The question queue lent to every plugin while it registers
    /// (`ext::Registry::prompts`); none when `None`, so a plugin that must
    /// ask refuses instead.
    pub prompts: Option<Arc<ext::Prompts>>,
    /// The settings values lent to every plugin while it registers
    /// (`ext::Registry::settings_store`); none when `None`, so a plugin
    /// works with its defaults and remembers nothing.
    pub settings: Option<Arc<dyn ext::SettingsStore>>,
    /// Which plugins of the per-user folder may be loaded; none when
    /// `None`. One beside the binary came with it and is not asked about.
    pub trusted: Option<Trusted>,
}

impl std::fmt::Debug for Options {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Options")
            .field("dirs", &self.dirs)
            .field("disabled", &self.disabled)
            .field("compiled_in", &self.compiled_in)
            .field("platform", &self.platform.is_some())
            .field("prompts", &self.prompts.is_some())
            .field("settings", &self.settings.is_some())
            .field("trusted", &self.trusted.is_some())
            .finish()
    }
}

impl Options {
    /// The platform the plugins register with: the one given, else the
    /// binary's own.
    #[must_use]
    pub fn platform(&self) -> Arc<dyn Platform> {
        self.platform
            .clone()
            .unwrap_or_else(|| Arc::new(platform::Native::new()))
    }

    /// The two plugins directories: beside the binary `exe` and in the
    /// per-user `config_dir`.
    #[must_use]
    pub fn dirs(exe: &Path, config_dir: &Path) -> Vec<(Source, PathBuf)> {
        let mut dirs = Vec::new();
        if let Some(bin_dir) = exe.parent() {
            dirs.push((Source::BesideBinary, bin_dir.join(PLUGINS_DIR)));
        }
        dirs.push((Source::PerUser, config_dir.join(PLUGINS_DIR)));
        dirs
    }
}

/// The plugins the host found and loaded. Keeps every loaded library
/// mapped; the binary keeps the host for the process lifetime.
#[derive(Debug)]
pub struct Host {
    plugins: Vec<Plugin>,
    loaded: Vec<Arc<Loaded>>,
    claims: Claims,
}

/// What the plugins of this run hold.
#[derive(Debug, Default)]
struct Claims {
    /// The folder of the plugin that has each id, loaded or disabled.
    taken: BTreeMap<String, PathBuf>,
    /// The library of each id that was opened. It stays mapped, whatever
    /// became of the plugin, and the system gives the mapped one back when
    /// a file is opened at the same path.
    opened: BTreeMap<String, PathBuf>,
}

/// A plugin directory before its checks.
struct Candidate {
    source: Source,
    dir: PathBuf,
    /// What its manifest file holds, or why there is none to read.
    text: Result<String, ManifestError>,
}

impl Candidate {
    fn of(source: Source, dir: PathBuf) -> Self {
        Self {
            source,
            text: manifest::text(&dir.join(MANIFEST_FILE)),
            dir,
        }
    }
}

impl Host {
    /// Scans the directories, checks every manifest, loads what passes and
    /// is not disabled, and records the outcome per plugin, each under one
    /// tracing span. Never fails: a plugin that cannot be loaded is a row
    /// with a reason.
    #[must_use]
    pub fn load(options: &Options) -> Self {
        // Before the first library: on Windows the process looks for
        // libraries beside the binary, in the folders named to the loader
        // and in the system's folder from here on, and no longer in the
        // current directory or on the `PATH`. For every start alike,
        // whatever the plugins bring; nothing happens on Linux and macOS.
        if let Err(error) = loader::restrict_search() {
            warn!(%error, "the search for libraries is not restricted");
        }
        let mut candidates: Vec<Candidate> = options
            .dirs
            .iter()
            .flat_map(|(source, dir)| scan(*source, dir))
            .collect();
        // Per-user plugins claim their ids first, so one beside the binary
        // with the same id is shadowed.
        candidates.sort_by_key(|c| std::cmp::Reverse(c.source));
        let mut claims = Claims::default();
        let mut plugins = Vec::new();
        let mut loaded = Vec::new();
        for candidate in candidates {
            let (plugin, library) = process(candidate, options, &mut claims);
            plugins.push(plugin);
            loaded.extend(library);
        }
        // One that is not allowed claims no id, so one after it in the same
        // folder may have it: then there is nothing to ask about.
        let theirs = |plugin: &&Plugin| plugin.source == Source::PerUser;
        let dirs: BTreeSet<PathBuf> = plugins
            .iter()
            .filter(theirs)
            .map(|plugin| plugin.dir.clone())
            .collect();
        for plugin in &mut plugins {
            if plugin.status == PluginStatus::Untrusted
                && let Some(winner) = claims
                    .taken
                    .get(&plugin.id)
                    .filter(|dir| dirs.contains(*dir))
            {
                plugin.status = PluginStatus::Refused(shadowed(winner));
            }
        }
        plugins.sort_by(|a, b| a.source.cmp(&b.source).then_with(|| a.dir.cmp(&b.dir)));
        loaded.sort_by(|a, b| a.manifest().id.0.cmp(b.manifest().id.0));
        Self {
            plugins,
            loaded,
            claims,
        }
    }

    /// Loads the plugin in the per-user folder `dir` while Rick runs: the
    /// checks of the start, by what `options` say now, and the plugin's row
    /// with the plugin when it is loaded (specs/plugin-boundary.md §9).
    ///
    /// `None` when that is for the next start: a plugin of this id was
    /// loaded in this run, or a library opened in the folder, which stays; or
    /// another folder has the id, and the start says which of the two wins.
    pub fn add(&mut self, dir: &Path, options: &Options) -> Option<(Plugin, Option<Arc<Loaded>>)> {
        let mut opened = self.claims.opened.values();
        if opened.any(|library| library.starts_with(dir)) {
            return None;
        }
        let candidate = Candidate::of(Source::PerUser, dir.to_owned());
        let toml = candidate.text.as_deref().ok().map(PluginToml::parse);
        if let Some(Ok(toml)) = toml {
            let Claims { taken, opened } = &self.claims;
            let elsewhere = taken
                .get(&toml.id)
                .is_some_and(|other| other != dir && other.is_dir());
            if elsewhere || opened.contains_key(&toml.id) {
                return None;
            }
            // Of a folder that is gone.
            self.claims.taken.remove(&toml.id);
        }
        // What the folder held before is not there any more.
        self.claims.taken.retain(|_, folder| folder != dir);
        self.plugins.retain(|plugin| plugin.dir != dir);
        let (plugin, loaded) = process(candidate, options, &mut self.claims);
        self.plugins.push(plugin.clone());
        self.loaded.extend(loaded.clone());
        Some((plugin, loaded))
    }

    /// The table: every plugin found, in directory order, beside the binary
    /// first.
    #[must_use]
    pub fn plugins(&self) -> &[Plugin] {
        &self.plugins
    }

    /// The loaded plugins, by id.
    #[must_use]
    pub fn loaded(&self) -> &[Arc<Loaded>] {
        &self.loaded
    }

    /// The loaded plugins as extensions the application registers like its
    /// built-ins, by id.
    #[must_use]
    pub fn extensions(&self) -> Vec<Arc<dyn Extension>> {
        self.loaded
            .iter()
            .map(|plugin| Arc::clone(plugin) as Arc<dyn Extension>)
            .collect()
    }
}

/// The subdirectories of `dir`, each with its manifest's text or the reason
/// it has none, in name order. A missing `dir` is nothing found.
fn scan(source: Source, dir: &Path) -> Vec<Candidate> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) => {
            debug!(dir = %dir.display(), %error, "no plugins directory");
            return Vec::new();
        }
    };
    let mut dirs: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    dirs.sort();
    dirs.into_iter()
        .map(|dir| Candidate::of(source, dir))
        .collect()
}

/// The row of a plugin whose manifest this host could not read as a whole:
/// what `head` says of it, the directory's name for its id when the file
/// names none, and the reason.
fn unread(candidate: Candidate, head: Head, reason: String) -> Plugin {
    warn!(dir = %candidate.dir.display(), %reason, "plugin refused");
    let dir_name = candidate
        .dir
        .file_name()
        .map_or_default(|n| n.to_string_lossy().into_owned());
    Plugin {
        id: head.id.unwrap_or(dir_name),
        name: head.name,
        description: head.description,
        icon: head.icon,
        version: head.version,
        points: Points::empty(),
        previews: Vec::new(),
        markers: Vec::new(),
        connections: Vec::new(),
        unknown_kinds: Vec::new(),
        permissions: Vec::new(),
        dir: candidate.dir,
        source: candidate.source,
        status: PluginStatus::Refused(reason),
    }
}

/// Checks one candidate and loads it when everything fits.
fn process(
    candidate: Candidate,
    options: &Options,
    claims: &mut Claims,
) -> (Plugin, Option<Arc<Loaded>>) {
    let text = match &candidate.text {
        Ok(text) => text,
        Err(error) => {
            let reason = error.to_string();
            return (unread(candidate, Head::default(), reason), None);
        }
    };
    let toml = match PluginToml::parse(text) {
        Ok(toml) => toml,
        Err(error) => {
            // The file of another release may spell a key this host needs
            // in another way. It is refused for its release or its
            // protocol, which the user can act on, not for its spelling.
            let head = Head::parse(text);
            let misfit = head
                .as_ref()
                .and_then(|head| manifest::misfit(&head.rick, head.protocols()));
            let reason = misfit.unwrap_or_else(|| error.to_string());
            return (unread(candidate, head.unwrap_or_default(), reason), None);
        }
    };
    let span = info_span!("plugin", id = %toml.id, dir = %candidate.dir.display());
    let _enter = span.enter();
    let (status, loaded) = match check_and_load(&toml, &candidate, options, claims) {
        Ok(Checked::Loaded(plugin)) => {
            info!("loaded");
            (PluginStatus::Loaded, Some(plugin))
        }
        Ok(Checked::Disabled) => {
            info!("disabled");
            (PluginStatus::Disabled, None)
        }
        Ok(Checked::Untrusted) => {
            info!("not allowed yet");
            (PluginStatus::Untrusted, None)
        }
        Err(reason) => {
            warn!(%reason, "refused");
            (PluginStatus::Refused(reason), None)
        }
    };
    (
        Plugin {
            points: toml.known_points(),
            unknown_kinds: toml.unknown_kinds(),
            id: toml.id,
            name: toml.name,
            description: toml.description,
            icon: toml.icon,
            version: toml.version,
            previews: toml.previews,
            markers: toml.markers,
            connections: toml.connections,
            permissions: toml.permissions,
            dir: candidate.dir,
            source: candidate.source,
            status,
        },
        loaded,
    )
}

/// Whether the plugin folder `dir` holds a library besides the plugin's
/// own, `library`: one the plugin's library may link, as the media
/// previewer links the GStreamer runtime that travels in its folder.
fn brings_libraries(dir: &Path, library: &str) -> bool {
    let suffix = std::env::consts::DLL_SUFFIX;
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .any(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            !name.eq_ignore_ascii_case(library)
                && name.to_ascii_lowercase().ends_with(suffix)
                && entry.path().is_file()
        })
}

/// Loads the plugin's library a second time, with the plugin's folder
/// `dir` named to the loader, after the load failed with `first`: Windows
/// only, and only for a folder that brings libraries.
///
/// Windows looks for the libraries a library links beside the binary and
/// in the system's folder, never in the folder of the library that asks. A
/// plugin whose library links what its folder brings does not load until
/// the folder is named to the loader, and it stays named for the rest of
/// the process, since later loads count as well: GStreamer opens its
/// elements by full path when they are first needed, and what an element
/// links lies in the plugin's folder too. Rick's environment is not
/// touched for it; a folder on the `PATH` would reach every program Rick
/// starts.
///
/// A folder is named only after its plugin failed to load without it. A
/// plugin that opens the library beside it by itself, as the archive
/// provider opens the 7-Zip library by its full path, loads the first
/// time and its folder is never named.
fn load_with_folder_named(
    dir: &Path,
    first: LoadError,
    load: impl FnOnce() -> Result<Loaded, LoadError>,
) -> Result<Loaded, LoadError> {
    let named = match loader::name_dir(dir) {
        Ok(named) => named,
        Err(error) => {
            warn!(dir = %dir.display(), %error, "plugin folder not named to the loader");
            return Err(first);
        }
    };
    debug!(dir = %dir.display(), reason = %first, "plugin folder named to the loader");
    match load() {
        // The loader refused the library again: nothing of the plugin is
        // mapped, and its folder has no business in the search.
        Err(LoadError::Open(error)) => {
            if let Err(error) = named.remove() {
                warn!(dir = %dir.display(), %error, "plugin folder still named to the loader");
            }
            Err(LoadError::Open(error))
        }
        // Loaded, or mapped and refused for what its entry point did: the
        // library stays, and the folder with it.
        outcome => outcome,
    }
}

/// The name of the plugin's library in its folder `dir`, or why there is
/// none.
fn library<'a>(toml: &'a PluginToml, dir: &Path) -> Result<&'a str, String> {
    let os = std::env::consts::OS;
    let file = toml
        .library
        .for_os(os)
        .ok_or_else(|| format!("no library named for {os}"))?;
    // In the folder itself: what is allowed is the folder, and a path that
    // leads out of it would have code run that nobody was asked about.
    if Path::new(file).file_name() != Some(file.as_ref()) {
        return Err(format!("library outside the plugin's folder: {file}"));
    }
    if !dir.join(file).is_file() {
        return Err(format!("library missing: {file}"));
    }
    Ok(file)
}

/// Why a plugin is refused whose id the one in `winner` has.
fn shadowed(winner: &Path) -> String {
    format!(
        "shadowed by the plugin with the same id at {}",
        winner.display()
    )
}

/// What became of a plugin nothing is wrong with.
enum Checked {
    Loaded(Arc<Loaded>),
    Disabled,
    Untrusted,
}

/// The checks, in order, then the load; an error is the reason the plugin
/// is refused for.
fn check_and_load(
    toml: &PluginToml,
    candidate: &Candidate,
    options: &Options,
    claims: &mut Claims,
) -> Result<Checked, String> {
    let dir = candidate.dir.as_path();
    // The protocols first, and from the manifest alone: the library of a
    // plugin that speaks none of this Rick's is never opened
    // (specs/plugin-boundary.md §8). Its id stays free for a plugin that
    // fits.
    if let Some(misfit) = manifest::misfit(&toml.rick, toml.protocols()) {
        return Err(misfit);
    }
    // Those of a newer Rick are none of this one's.
    let (points, platforms) = (toml.known_points(), toml.known_platforms());
    if let Some(winner) = claims.taken.get(&toml.id) {
        return Err(shadowed(winner));
    }
    if options.compiled_in.contains(&toml.id) {
        return Err("compiled into this binary".to_owned());
    }
    let current = Platforms::current();
    if !platforms.contains(current) {
        return Err(format!("built for {platforms}, not {current}"));
    }
    let file = library(toml, dir)?;
    let path = dir.join(file);
    let disabled = options.disabled.contains(&toml.id);
    // Until it is allowed it does not stand for its id: the plugin beside
    // the binary that it would replace goes on working.
    if candidate.source == Source::PerUser && !disabled {
        let trusted = options.trusted.as_ref();
        if !trusted.is_some_and(|trusted| trusted(&toml.id, dir)) {
            return Ok(Checked::Untrusted);
        }
    }
    // The id is claimed from here on, disabled or not: a disabled per-user
    // plugin still stands for its id.
    claims.taken.insert(toml.id.clone(), dir.to_owned());
    if disabled {
        return Ok(Checked::Disabled);
    }
    let load = || {
        boundary::load(
            &path,
            boundary::Services {
                host: Some(platform::lend(options.platform())),
                settings: options.settings.clone(),
                prompts: options.prompts.clone(),
            },
        )
    };
    let loaded = match load() {
        Err(LoadError::Open(error))
            if std::env::consts::OS == "windows" && brings_libraries(dir, file) =>
        {
            load_with_folder_named(dir, LoadError::Open(error), load)
        }
        outcome => outcome,
    };
    // Where the loader refused the file, nothing of it is mapped.
    if !matches!(loaded, Err(LoadError::Open(_))) {
        claims.opened.insert(toml.id.clone(), path.clone());
    }
    let loaded = loaded.map_err(|e| e.to_string())?;
    let manifest = loaded.manifest();
    if manifest.id.0 != toml.id {
        return Err(format!(
            "the library is plugin `{}`, not `{}`",
            manifest.id.0, toml.id
        ));
    }
    if manifest.version.to_string() != toml.version {
        return Err(format!(
            "{MANIFEST_FILE} says version {}, the library {}",
            toml.version, manifest.version
        ));
    }
    if manifest.points != points {
        return Err(format!(
            "{MANIFEST_FILE} lists points {points}; the library declares {}",
            manifest.points
        ));
    }
    Ok(Checked::Loaded(Arc::new(loaded)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A plugin's folder counts as bringing libraries when a library other
    /// than the plugin's own lies in it: the folders the host names to
    /// the Windows loader when their plugin does not load without (issues
    /// 250, item 5, and 264).
    #[test]
    fn a_folder_brings_libraries_when_one_lies_beside_the_plugin_s_own() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let suffix = std::env::consts::DLL_SUFFIX;
        let own = format!("ext_preview_media{suffix}");
        std::fs::write(dir.path().join(&own), "").unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(dir.path().join(MANIFEST_FILE), "").unwrap_or_else(|e| panic!("{e}"));
        // Elements in a folder below are GStreamer's to find, not the
        // loader's.
        let below = dir.path().join("lib").join("gstreamer-1.0");
        std::fs::create_dir_all(&below).unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(below.join(format!("gstcoreelements{suffix}")), "")
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(!brings_libraries(dir.path(), &own));
        assert!(!brings_libraries(dir.path(), &own.to_uppercase()));

        std::fs::write(dir.path().join(format!("gstreamer-1.0-0{suffix}")), "")
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(brings_libraries(dir.path(), &own));
        assert!(!brings_libraries(&dir.path().join("missing"), &own));
    }
}
