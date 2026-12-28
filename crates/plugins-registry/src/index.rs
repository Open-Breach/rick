//! The index: what the registry says exists, and which of it fits a Rick.
//!
//! The shape is `docs/spec.md` 7.2 in Open-Breach/trebuchet. A field this
//! reader does not know is ignored, and so is every application of the
//! index but Rick.

use serde::Deserialize;

use crate::Error;

/// The `schema` this client reads. The publisher raises it only for a
/// change an old reader cannot ignore, and an index above it is not used.
pub const SCHEMA: u32 = 1;

/// The registry's index, as far as Rick reads it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct Index {
    /// The schema the document was written to; at most [`SCHEMA`].
    pub schema: u32,
    /// When the publisher wrote the document, as it says it
    /// (`2026-11-19T02:00:00Z`).
    pub generated: String,
    apps: Apps,
}

/// The applications of the index: Rick's entry, the others unread.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
struct Apps {
    rick: App,
}

/// Rick's entry of the index.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
struct App {
    /// The newest release. An entry that is not one is none: the plugin
    /// list does not stand or fall with it.
    #[serde(deserialize_with = "latest_or_none")]
    latest: Option<Latest>,
    plugins: Vec<Plugin>,
}

/// The newest release of an application, as the index names it under
/// `apps.<app>.latest`: the publisher writes it on every release
/// (`docs/spec.md` 7.6 in Open-Breach/trebuchet).
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct Latest {
    /// Its version, `0.7.0`.
    pub version: String,
    /// The address of its release page.
    pub url: String,
}

impl Latest {
    /// The address of the release's page when it is one to open in a
    /// browser: `https://` with a host. Whatever else the entry may
    /// hold is not handed to the system to open.
    #[must_use]
    pub fn page(&self) -> Option<&str> {
        let url = reqwest::Url::parse(&self.url).ok()?;
        let named = url.host_str().is_some_and(|host| !host.is_empty());
        (url.scheme() == "https" && named).then_some(self.url.as_str())
    }
}

/// `latest` as far as it can be read: an object with a version, or none.
fn latest_or_none<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Latest>, D::Error> {
    let entry = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(entry
        .and_then(|entry| serde_json::from_value::<Latest>(entry).ok())
        .filter(|latest| !latest.version.is_empty()))
}

/// One plugin of the registry. Name, description and `meta` are those of
/// its newest build.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct Plugin {
    /// The extension id, `git`.
    pub id: String,
    /// The plugin's name, *Git*.
    pub name: String,
    /// What it does, in one line.
    pub description: String,
    /// Who publishes it.
    pub publisher: String,
    /// What Rick keeps about its own plugins: the extension points, the
    /// icon and the triggers.
    pub meta: Meta,
    /// Every file the registry has of the plugin.
    pub builds: Vec<Build>,
}

/// A plugin's `meta`, which the publisher copies without reading it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct Meta {
    /// The extension points the plugin fills, as `plugin.toml` names
    /// them: `provider`, `previewer`, `action`.
    pub points: Vec<String>,
    /// The name of the plugin's icon; empty when the entry names none, as
    /// one published before Rick wrote it does.
    pub icon: String,
    /// What the plugin is for (specs/plugin-distribution.md §5).
    pub triggers: Triggers,
}

/// What Rick can know about a plugin without having it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct Triggers {
    /// The file name extensions its previewers claim, lower case without
    /// the dot.
    pub previews: Vec<String>,
    /// The names of an entry that make a folder the plugin's business.
    pub markers: Vec<String>,
    /// The kinds of connection it adds to *Connect…* in the side panel.
    pub connections: Vec<Connection>,
}

/// One kind of connection a plugin adds.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct Connection {
    /// The side panel's section: `network` or `cloud`.
    pub section: String,
    /// The title of the kind of connection, *Amazon S3*.
    pub title: String,
}

/// One file of a plugin: a package for one platform.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct Build {
    /// The plugin's own version.
    pub version: String,
    /// The release of Rick the plugin came with. For a build without a
    /// `protocol` it is the only one that loads it.
    pub app_version: String,
    /// Rick's plugin interface version at that release. It decides
    /// nothing.
    pub api_version: u32,
    /// The protocol of the C interface the plugin was built with
    /// (specs/plugin-boundary.md §8). None for a build of a release before
    /// 0.7.0, which shares libraries with the Rick it was built with.
    pub protocol: Option<u32>,
    /// The oldest protocol it works with; `protocol` when the entry names
    /// none.
    pub protocol_min: Option<u32>,
    /// The platform, named as the release archives are: `linux-x64`.
    pub platform: String,
    /// Where the package is downloaded from.
    pub url: String,
    /// The package's size in bytes.
    pub size: u64,
    /// The SHA-256 of the package, in hexadecimal.
    pub sha256: String,
}

/// The Rick a build has to fit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Host<'a> {
    /// Its platform, named as a build names its own.
    pub platform: &'a str,
    /// Its version.
    pub rick: &'a str,
    /// The newest and the oldest protocol it speaks with a plugin; none
    /// for one that loads only what was built with it.
    pub protocols: Option<(u32, u32)>,
}

impl Host<'_> {
    /// Whether this Rick loads `build` (specs/plugin-boundary.md §8): on
    /// its platform, and with a protocol both speak. A build without one
    /// loads in the release it was made with, compared as whole strings.
    #[must_use]
    pub fn loads(&self, build: &Build) -> bool {
        build.platform == self.platform
            && match build.protocol {
                Some(protocol) => self.protocols.is_some_and(|(newest, oldest)| {
                    build.protocol_min.unwrap_or(protocol) <= newest && protocol >= oldest
                }),
                None => build.app_version == self.rick,
            }
    }
}

/// A plugin of the registry with its build that fits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Offered<'a> {
    /// The plugin.
    pub plugin: &'a Plugin,
    /// Its build for the Rick that was asked for.
    pub build: &'a Build,
}

/// What the registry has for one Rick on one platform
/// (specs/plugin-distribution.md §3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Offer<'a> {
    /// The Rick's version has a pre-release part (`0.6.0-dev`): nothing
    /// fits it.
    PreRelease,
    /// Nothing fits, and the Rick is older than the registry's oldest
    /// release: its plugins are no longer published.
    TooOld,
    /// The plugins with a build that fits, in the index's order. Empty
    /// when the registry has none for this Rick, which is not said to be
    /// anybody's fault.
    Plugins(Vec<Offered<'a>>),
}

/// Whether `version` has a pre-release part, as `0.6.0-dev` has.
#[must_use]
pub fn is_pre_release(version: &str) -> bool {
    semver::Version::parse(version).map_or_else(
        // Not a version as Cargo writes one: its release part ends at
        // the first hyphen all the same.
        |_| version.contains('-'),
        |version| !version.pre.is_empty(),
    )
}

/// The release's name for the platform a build of `os` and `arch` (as
/// `std::env::consts` spell them) is for: `linux-x64`, `linux-arm64`,
/// `macos-arm64`, `windows-x64`. These are the names of the release
/// archives, and of a build's `platform`.
#[must_use]
pub fn platform_name(os: &str, arch: &str) -> String {
    let arch = match arch {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        other => other,
    };
    format!("{os}-{arch}")
}

/// The name of the platform this Rick was built for.
#[must_use]
pub fn platform() -> String {
    platform_name(std::env::consts::OS, std::env::consts::ARCH)
}

/// `version` as a version to compare, when it is one.
fn parsed(version: &str) -> Option<semver::Version> {
    semver::Version::parse(version).ok()
}

impl Plugin {
    /// The build for `host`: of those it loads, the one with the highest
    /// plugin version.
    #[must_use]
    pub fn fitting(&self, host: Host<'_>) -> Option<&Build> {
        self.builds
            .iter()
            .filter(|build| host.loads(build))
            .max_by(|a, b| match (parsed(&a.version), parsed(&b.version)) {
                (Some(a), Some(b)) => a.cmp(&b),
                _ => a.version.cmp(&b.version),
            })
    }
}

impl Index {
    /// Reads an index from the bytes of `index.json`. The caller has
    /// verified their signature; nothing here does.
    ///
    /// # Errors
    ///
    /// [`Error::NewerSchema`] for a `schema` above [`SCHEMA`], and
    /// [`Error::Unreadable`] for bytes that are no index.
    pub fn parse(bytes: &[u8]) -> Result<Self, Error> {
        let unreadable = |error: serde_json::Error| Error::Unreadable(error.to_string());
        let document: serde_json::Value = serde_json::from_slice(bytes).map_err(unreadable)?;
        if !document.is_object() {
            return Err(Error::Unreadable("not a JSON object".to_owned()));
        }
        // The one key every schema has, read before the rest: a newer
        // document may hold what this reader cannot take.
        let schema = match document.get("schema") {
            None => 0,
            Some(schema) => schema
                .as_u64()
                .and_then(|schema| u32::try_from(schema).ok())
                .ok_or_else(|| Error::Unreadable("schema is not a number".to_owned()))?,
        };
        if schema > SCHEMA {
            return Err(Error::NewerSchema(schema));
        }
        serde_json::from_value(document).map_err(unreadable)
    }

    /// Rick's plugins, in the index's order.
    #[must_use]
    pub fn plugins(&self) -> &[Plugin] {
        &self.apps.rick.plugins
    }

    /// The plugin `id`.
    #[must_use]
    pub fn plugin(&self, id: &str) -> Option<&Plugin> {
        self.plugins().iter().find(|plugin| plugin.id == id)
    }

    /// The newest release of Rick, when the index names one.
    #[must_use]
    pub fn latest(&self) -> Option<&Latest> {
        self.apps.rick.latest.as_ref()
    }

    /// The release of Rick that is newer than a Rick of version `rick`,
    /// when the index names one: `latest` with a version above `rick`,
    /// both read as versions. None when either is no version, and none
    /// where a pre-release is on either side: a pre-release Rick is told
    /// of nothing, and a pre-release is never announced as the newest.
    #[must_use]
    pub fn newer_than(&self, rick: &str) -> Option<&Latest> {
        let latest = self.latest()?;
        if is_pre_release(rick) || is_pre_release(&latest.version) {
            return None;
        }
        (parsed(&latest.version)? > parsed(rick)?).then_some(latest)
    }

    /// The release of Rick the registry's oldest build was made with.
    fn oldest_release(&self) -> Option<semver::Version> {
        self.plugins()
            .iter()
            .flat_map(|plugin| &plugin.builds)
            .filter_map(|build| parsed(&build.app_version))
            .min()
    }

    /// What the registry has for `host`.
    #[must_use]
    pub fn offer(&self, host: Host<'_>) -> Offer<'_> {
        if is_pre_release(host.rick) {
            return Offer::PreRelease;
        }
        let plugins: Vec<_> = self
            .plugins()
            .iter()
            .filter_map(|plugin| {
                let build = plugin.fitting(host)?;
                Some(Offered { plugin, build })
            })
            .collect();
        if plugins.is_empty()
            && let (Some(rick), Some(oldest)) = (parsed(host.rick), self.oldest_release())
            && rick < oldest
        {
            return Offer::TooOld;
        }
        Offer::Plugins(plugins)
    }
}
