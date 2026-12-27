//! Trust on first use (specs/system-integration.md §9): what a plugin of
//! the per-user plugins folder needs before its code runs.
//!
//! A plugin is trusted when its folder still holds what was unpacked from
//! the registry, or what the user allowed: `[plugins.allowed]` of
//! `rick.toml` pins the hash of the folder under the plugin's id. Anything
//! else — a package from a file or an address, a folder put there by hand,
//! one that changed — is not loaded, and Rick asks. The host gets
//! [`Trust::allows`] and knows nothing of the reasons.
//!
//! The hash of a folder ([`folder_sha256`]) is the SHA-256 of a list with
//! one line per file, `<sha256 of the file>  <path>` and a line feed, the
//! paths relative to the folder, with `/` and in byte order. That is what
//! `sha256sum` prints, so the hash can be had without Rick. Every start
//! needs it, and the runtime some plugins bring is a hundred megabytes and
//! more, so it is kept in the cache directory for as long as no file's
//! size, times or identity change.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::{fs, io};

use ext::t;
use sha2::{Digest as _, Sha256};
use tracing::{debug, warn};

use crate::plugins::{Origin, PluginError, Record, described, sha256_of};

/// The folder of the cache directory with the hashes of the plugin folders.
const HASHES_DIR: &str = "plugin-folders";

/// What a file manager leaves in a folder it shows. It is no part of the
/// plugin.
const LEFT_BEHIND: [&str; 3] = [".DS_Store", "Thumbs.db", "desktop.ini"];

/// How deep a plugin's folder may go.
const DEEPEST: usize = 32;

/// Which plugins of the per-user plugins folder may be loaded.
#[derive(Debug, Clone)]
pub struct Trust {
    record: Record,
    allowed: BTreeMap<String, String>,
    hashes: PathBuf,
}

impl Trust {
    /// What the record in the plugins folder `plugins` and the user's
    /// answers, `[plugins.allowed]`, say, with the hashes kept in
    /// `cache_dir`.
    #[must_use]
    pub fn new(plugins: &Path, allowed: BTreeMap<String, String>, cache_dir: &Path) -> Self {
        Self {
            record: Record::read(plugins),
            allowed,
            hashes: cache_dir.join(HASHES_DIR),
        }
    }

    /// The hashes the folder of the plugin `id` may have.
    fn pinned(&self, id: &str, folder: &Path) -> impl Iterator<Item = &str> {
        let noted = self
            .record
            .get(folder)
            .filter(|noted| noted.source == Origin::Registry)
            .map(|noted| noted.folder_sha256.as_str());
        let allowed = self.allowed.get(id).map(String::as_str);
        noted
            .into_iter()
            .chain(allowed)
            .filter(|hash| !hash.is_empty())
    }

    /// Whether the plugin `id` in `folder` may be loaded without a
    /// question. A folder that cannot be read may not.
    #[must_use]
    pub fn allows(&self, id: &str, folder: &Path) -> bool {
        // Nobody vouches for it: there is nothing to compare with.
        if self.pinned(id, folder).next().is_none() {
            return false;
        }
        match kept_sha256(folder, &self.hashes) {
            Ok(hash) => self.pinned(id, folder).any(|pinned| pinned == hash),
            Err(error) => {
                warn!(id, folder = %folder.display(), %error, "plugin folder not hashed");
                false
            }
        }
    }

    /// What the user is asked about the plugin in `folder`; `None` when it
    /// needs no question.
    ///
    /// # Errors
    ///
    /// A folder that cannot be read.
    pub(crate) fn question(&self, folder: &Path) -> Result<Option<Asked>, PluginError> {
        let said = described(folder);
        let id = said.id_in(folder);
        if self.allows(&id, folder) {
            return Ok(None);
        }
        let folder_sha256 =
            folder_sha256(folder).map_err(|error| PluginError::Io(folder.to_owned(), error))?;
        // The file whose code runs, and of a folder without one the
        // manifest: then the host will say what is wrong with it.
        let file = folder.join(said.library().unwrap_or(crate::plugins::MANIFEST_FILE));
        let changed = self.pinned(&id, folder).next().is_some();
        Ok(Some(Asked {
            changed,
            name: if said.name.is_empty() {
                id.clone()
            } else {
                said.name
            },
            version: said.version,
            permissions: said.permissions,
            sha256: sha256_of(&file)?,
            file,
            id,
            folder_sha256,
        }))
    }
}

/// A plugin the user is asked about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Asked {
    pub(crate) id: String,
    name: String,
    version: String,
    /// The plugin's library, and its SHA-256.
    file: PathBuf,
    sha256: String,
    /// What it says it uses.
    permissions: Vec<String>,
    /// What an *Allow* pins.
    pub(crate) folder_sha256: String,
    /// It was allowed or installed from the registry as another.
    changed: bool,
}

impl Asked {
    /// The question's title.
    pub(crate) fn title(&self) -> String {
        t!("plugin-trust-title", name = self.name.as_str())
    }

    /// The question's text.
    pub(crate) fn text(&self) -> String {
        let mut text = String::new();
        if self.changed {
            text = t!("plugin-trust-changed") + "\n\n";
        }
        let _ = write!(
            text,
            "{}\n\n{}\n{}\n{}\n{}\n{}",
            t!("plugin-trust-text"),
            t!("plugin-trust-version", version = self.version.as_str()),
            t!("plugin-trust-file", file = self.file.display().to_string()),
            t!("plugin-trust-hash", hash = self.sha256.as_str()),
            t!(
                "plugin-trust-uses",
                uses = permission_names(&self.permissions)
            ),
            t!("plugin-permissions-note"),
        );
        text
    }
}

/// What a plugin declares it uses, as the user reads it: the names Rick
/// knows in the user's language, any other as the plugin wrote it.
#[must_use]
pub fn permission_names(permissions: &[String]) -> String {
    let name = |permission: &String| match permission.as_str() {
        ext::permission::NETWORK => t!("plugin-permission-network"),
        ext::permission::FILESYSTEM => t!("plugin-permission-filesystem"),
        ext::permission::CREDENTIALS => t!("plugin-permission-credentials"),
        ext::permission::PROGRAMS => t!("plugin-permission-programs"),
        _ => permission.clone(),
    };
    if permissions.is_empty() {
        t!("plugin-permission-none")
    } else {
        let names: Vec<String> = permissions.iter().map(name).collect();
        names.join(", ")
    }
}

/// The files of `folder`, by their paths in it. A link to a file is the
/// file, and one to a folder is an error: the loader would follow it out of
/// what was hashed.
fn files(folder: &Path) -> io::Result<BTreeMap<String, PathBuf>> {
    let mut found = BTreeMap::new();
    let mut open = vec![(folder.to_owned(), String::new(), 0)];
    while let Some((dir, prefix, depth)) = open.pop() {
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            let refused =
                |why: &str| io::Error::other(format!("{}: {why}", entry.path().display()));
            let name = entry
                .file_name()
                .into_string()
                .map_err(|_| refused("a name that is no text"))?;
            if LEFT_BEHIND.contains(&name.as_str()) {
                continue;
            }
            let path = format!("{prefix}{name}");
            if entry.file_type()?.is_dir() {
                if depth == DEEPEST {
                    return Err(refused("too deep"));
                }
                open.push((entry.path(), format!("{path}/"), depth + 1));
            } else if fs::metadata(entry.path())?.is_file() {
                found.insert(path, entry.path());
            } else {
                return Err(refused("neither a file nor a folder"));
            }
        }
    }
    Ok(found)
}

/// The hash of a plugin's folder: every file of it, by content and place.
///
/// # Errors
///
/// The I/O error of the first file that cannot be read, and a folder that
/// holds something else than files and folders.
pub fn folder_sha256(folder: &Path) -> io::Result<String> {
    let mut list = String::new();
    for (name, path) in files(folder)? {
        let hash = sha256_of(&path).map_err(io::Error::other)?;
        let _ = writeln!(list, "{hash}  {name}");
    }
    Ok(sha256(&list))
}

/// The SHA-256 of `text`, in lower-case hexadecimal.
fn sha256(text: &str) -> String {
    let mut hex = String::with_capacity(64);
    for byte in Sha256::digest(text) {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

/// [`folder_sha256`], from the file in `hashes` when nothing in the folder
/// changed since it was written there.
fn kept_sha256(folder: &Path, hashes: &Path) -> io::Result<String> {
    let mut list = folder.display().to_string();
    for (name, path) in files(folder)? {
        // Of what a link leads to, as the loader opens it.
        let stat = platform::fs::stat(&fs::canonicalize(path)?)?;
        let _ = write!(
            list,
            "\n{name} {} {:?} {:?} {:?}",
            stat.id, stat.size, stat.created, stat.modified
        );
    }
    let stamp = sha256(&list);
    let kept = hashes.join(folder.file_name().unwrap_or_default());
    if let Ok(text) = fs::read_to_string(&kept)
        && let Some((of, hash)) = text.trim_end().split_once(' ')
        && of == stamp
    {
        return Ok(hash.to_owned());
    }
    let hash = folder_sha256(folder)?;
    let written =
        fs::create_dir_all(hashes).and_then(|()| fs::write(&kept, format!("{stamp} {hash}\n")));
    if let Err(error) = written {
        debug!(%error, "the hash of a plugin folder is not kept");
    }
    Ok(hash)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugins::Installed;

    fn ok<T, E: std::fmt::Display>(result: Result<T, E>) -> T {
        result.unwrap_or_else(|e| panic!("{e}"))
    }

    /// A plugins folder with one plugin, `probe`, and a cache.
    fn plugin(root: &Path) -> (PathBuf, PathBuf) {
        let plugins = root.join("plugins");
        let folder = plugins.join("probe");
        ok(fs::create_dir_all(folder.join("lib")));
        ok(fs::write(
            folder.join("plugin.toml"),
            format!(
                "id = \"probe\"\nname = \"Probe\"\nversion = \"1.2.3\"\n\
                 permissions = [\"network\", \"camera\"]\n\n[library]\n{} = \"probe.lib\"\n",
                std::env::consts::OS
            ),
        ));
        ok(fs::write(folder.join("probe.lib"), "abc"));
        ok(fs::write(folder.join("lib").join("more"), "more"));
        (plugins, folder)
    }

    fn trust(plugins: &Path, allowed: &[(&str, &str)]) -> Trust {
        let allowed = allowed
            .iter()
            .map(|(id, hash)| ((*id).to_owned(), (*hash).to_owned()))
            .collect();
        Trust::new(plugins, allowed, &plugins.with_file_name("cache"))
    }

    /// The hash is the one `sha256sum` gives of its own list, and what a
    /// file manager leaves behind does not count.
    #[test]
    fn a_folder_has_the_hash_of_the_list_of_its_files() {
        let dir = ok(tempfile::tempdir());
        let folder = dir.path().join("probe");
        ok(fs::create_dir_all(folder.join("b")));
        ok(fs::write(folder.join("b").join("c"), ""));
        ok(fs::write(folder.join("a"), "abc"));
        let list = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad  a\n\
                    e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855  b/c\n";
        let hash = ok(folder_sha256(&folder));
        assert_eq!(hash, sha256(list));
        ok(fs::write(folder.join(".DS_Store"), "Finder was here"));
        assert_eq!(ok(folder_sha256(&folder)), hash);
        // Content and place count, each by itself.
        ok(fs::rename(folder.join("a"), folder.join("d")));
        let moved = ok(folder_sha256(&folder));
        assert_ne!(moved, hash);
        ok(fs::write(folder.join("d"), "abd"));
        assert_ne!(ok(folder_sha256(&folder)), moved);
    }

    /// Nobody vouches for a plugin put into the folder; the hash the user
    /// allowed does, until anything in the folder changes.
    #[test]
    fn a_plugin_is_loaded_as_it_was_allowed_and_not_otherwise() {
        let dir = ok(tempfile::tempdir());
        let (plugins, folder) = plugin(dir.path());
        assert!(!trust(&plugins, &[]).allows("probe", &folder));
        let hash = ok(folder_sha256(&folder));
        let allowed = trust(&plugins, &[("probe", &hash)]);
        // Twice: hashed, and then from the cache.
        assert!(allowed.allows("probe", &folder));
        assert!(allowed.allows("probe", &folder));
        assert!(!allowed.allows("other", &folder), "under its own id only");
        // A file beside the library, of the same size.
        ok(fs::write(folder.join("lib").join("more"), "m0re"));
        assert!(!allowed.allows("probe", &folder));
        ok(fs::write(folder.join("lib").join("more"), "more"));
        assert!(allowed.allows("probe", &folder));
        ok(fs::write(folder.join("lib").join("new"), ""));
        assert!(!allowed.allows("probe", &folder));
        assert!(!allowed.allows("probe", &plugins.join("gone")));
    }

    /// What came from the registry is as good as allowed while the folder
    /// is what was unpacked; a file's or an address's package is not.
    #[test]
    fn a_plugin_of_the_registry_needs_no_question_until_its_folder_changes() {
        let dir = ok(tempfile::tempdir());
        let (plugins, folder) = plugin(dir.path());
        for (source, loads) in [
            (Origin::Registry, true),
            (Origin::File, false),
            (Origin::Url, false),
        ] {
            let noted = Installed {
                source,
                version: "1.2.3".to_owned(),
                sha256: String::new(),
                folder_sha256: ok(folder_sha256(&folder)),
                url: None,
            };
            ok(Record::note(&plugins, &folder, noted.clone()));
            assert_eq!(trust(&plugins, &[]).allows("probe", &folder), loads);
            // As Rick 0.6 wrote the record: it has no hash of the folder.
            let folder_sha256 = String::new();
            ok(Record::note(
                &plugins,
                &folder,
                Installed {
                    folder_sha256,
                    ..noted
                },
            ));
            assert!(!trust(&plugins, &[]).allows("probe", &folder));
        }
        let folder_sha256 = ok(folder_sha256(&folder));
        let noted = Installed {
            source: Origin::Registry,
            version: String::new(),
            sha256: String::new(),
            folder_sha256,
            url: None,
        };
        ok(Record::note(&plugins, &folder, noted));
        ok(fs::write(folder.join("probe.lib"), "abd"));
        let trust = trust(&plugins, &[]);
        assert!(!trust.allows("probe", &folder));
        let asked = ok(trust.question(&folder));
        assert!(asked.is_some_and(|asked| asked.changed));
    }

    /// The question names the file, its SHA-256 and what the plugin
    /// declares, and none is asked about what is allowed.
    #[test]
    fn the_question_names_the_file_its_hash_and_the_permissions() {
        let dir = ok(tempfile::tempdir());
        let (plugins, folder) = plugin(dir.path());
        let asked = ok(trust(&plugins, &[]).question(&folder))
            .unwrap_or_else(|| panic!("nothing is asked"));
        assert!(!asked.changed);
        assert!(asked.title().contains("Probe"), "{}", asked.title());
        let text = asked.text();
        for part in [
            folder.join("probe.lib").display().to_string().as_str(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            "1.2.3",
            "network, camera",
            "Rick cannot enforce this",
        ] {
            assert!(text.contains(part), "no {part} in: {text}");
        }
        assert_eq!(asked.folder_sha256, ok(folder_sha256(&folder)));
        let allowed = trust(&plugins, &[("probe", &asked.folder_sha256)]);
        assert_eq!(ok(allowed.question(&folder)), None);
    }
}
