//! Working copies and their status, read through `svn status --xml` and
//! `svn info --xml` and cached until the working copy or its `.svn`
//! directory changes.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

use ext::Color;
use ext::t;
use sys::process::no_window;
use types::Error;

use crate::copies::{Copies, Listener, lock};

/// What Subversion says about one path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileStatus {
    /// Content or properties changed.
    Modified,
    /// Scheduled for addition.
    Added,
    /// Scheduled for removal.
    Deleted,
    /// Removed and added again in one go.
    Replaced,
    /// In conflict, or in the way of the working copy (obstructed,
    /// incomplete).
    Conflict,
    /// Versioned but gone from the disk.
    Missing,
    /// Not under version control and not ignored.
    Unversioned,
    /// A directory with changes somewhere inside.
    Contains,
}

impl FileStatus {
    /// The badge glyph: Subversion's own status letters.
    #[must_use]
    pub fn glyph(self) -> &'static str {
        match self {
            Self::Modified => "M",
            Self::Added => "A",
            Self::Deleted => "D",
            Self::Replaced => "R",
            Self::Conflict => "C",
            Self::Missing => "!",
            Self::Unversioned => "?",
            Self::Contains => "•",
        }
    }

    /// The column text.
    #[must_use]
    pub fn label(self) -> String {
        match self {
            Self::Modified => t!("svn-status-modified"),
            Self::Added => t!("svn-status-added"),
            Self::Deleted => t!("svn-status-deleted"),
            Self::Replaced => t!("svn-status-replaced"),
            Self::Conflict => t!("svn-status-conflict"),
            Self::Missing => t!("svn-status-missing"),
            Self::Unversioned => t!("svn-status-unversioned"),
            Self::Contains => t!("svn-status-contains"),
        }
    }

    /// The badge colour.
    #[must_use]
    pub fn color(self) -> Color {
        match self {
            Self::Modified | Self::Contains => Color::rgb(0xE6, 0x7E, 0x22),
            Self::Added | Self::Unversioned => Color::rgb(0x2E, 0x9E, 0x4F),
            Self::Deleted | Self::Conflict | Self::Missing => Color::rgb(0xD3, 0x2F, 0x2F),
            Self::Replaced => Color::rgb(0x1E, 0x6F, 0xD9),
        }
    }

    /// The status for `svn status --xml`'s `item` attribute, with `props`
    /// deciding for an item whose content is unchanged; `None` for what
    /// shows no badge (normal, ignored, external, none).
    #[must_use]
    pub fn from_xml(item: &str, props: &str) -> Option<Self> {
        match item {
            "modified" => Some(Self::Modified),
            "added" => Some(Self::Added),
            "deleted" => Some(Self::Deleted),
            "replaced" => Some(Self::Replaced),
            "conflicted" | "obstructed" | "incomplete" => Some(Self::Conflict),
            "missing" => Some(Self::Missing),
            "unversioned" => Some(Self::Unversioned),
            _ => match props {
                "modified" => Some(Self::Modified),
                "conflicted" => Some(Self::Conflict),
                _ => None,
            },
        }
    }
}

/// The last commit of a working copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Commit {
    /// The revision.
    pub revision: u64,
    /// Author name.
    pub author: String,
    /// Commit date, `YYYY-MM-DD`.
    pub date: String,
}

/// Everything the decorator shows for one working copy.
#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    /// The working copy root.
    pub root: PathBuf,
    /// The revision of the working copy root, as `svn info` reports it.
    pub revision: Option<u64>,
    /// The URL the root is checked out from.
    pub url: Option<String>,
    /// The repository root URL.
    pub repository: Option<String>,
    /// The last commit the root knows of.
    pub last_commit: Option<Commit>,
    /// Status by path relative to the root, `/`-separated; directories
    /// with changes inside carry [`FileStatus::Contains`].
    pub files: HashMap<String, FileStatus>,
}

/// Why Subversion could not answer.
#[derive(Debug, thiserror::Error)]
pub enum SvnError {
    /// The location is not inside a working copy.
    #[error("{}", t!("svn-not-a-working-copy"))]
    NotAWorkingCopy,
    /// The `svn` command exited non-zero.
    #[error("{program}: {stderr}")]
    Command {
        /// What ran.
        program: String,
        /// What it said.
        stderr: String,
    },
    /// The `svn` command could not be run.
    #[error("{}", t!("svn-not-run", error = ext::said_io(.0)))]
    Io(#[from] std::io::Error),
    /// `svn` printed XML that could not be read.
    #[error("{}", t!("svn-output-not-understood", error = .0.as_str()))]
    Parse(String),
}

/// Wraps a Subversion error as the kernel's extension error.
#[must_use]
pub fn to_error(error: SvnError) -> Error {
    Error::Extension {
        ext: crate::ID,
        source: Box::new(error),
    }
}

/// Runs `svn args` in `dir` and returns its stdout.
///
/// # Errors
///
/// `SvnError::Command` with svn's stderr when it exits non-zero, `Io` when
/// it cannot start.
pub fn svn(dir: &Path, args: &[String]) -> Result<String, SvnError> {
    let output = no_window(&mut Command::new("svn"))
        .arg("--non-interactive")
        .args(args)
        .current_dir(dir)
        .output()?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        Err(SvnError::Command {
            program: format!("svn {}", args.first().map_or("", String::as_str)),
            stderr: if stderr.is_empty() { stdout } else { stderr },
        })
    }
}

fn strings(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|p| (*p).to_owned()).collect()
}

impl Snapshot {
    /// Reads the revision, URLs, last commit and statuses of `root`.
    ///
    /// # Errors
    ///
    /// `SvnError::Command` when `svn` refuses, `Parse` when its XML does
    /// not read.
    pub fn read(root: &Path) -> Result<Self, SvnError> {
        let mut snapshot = Self {
            root: root.to_path_buf(),
            ..Self::default()
        };
        let info = svn(root, &strings(&["info", "--xml"]))?;
        snapshot.read_info(&info)?;
        let status = svn(root, &strings(&["status", "--xml"]))?;
        snapshot.read_status(&status)?;
        Ok(snapshot)
    }

    /// Fills the revision, URLs and last commit from `svn info --xml`.
    ///
    /// # Errors
    ///
    /// `SvnError::Parse` when the XML does not read.
    pub fn read_info(&mut self, xml: &str) -> Result<(), SvnError> {
        let doc = roxmltree::Document::parse(xml).map_err(|e| SvnError::Parse(e.to_string()))?;
        let Some(entry) = doc.descendants().find(|n| n.has_tag_name("entry")) else {
            return Ok(());
        };
        self.revision = entry.attribute("revision").and_then(|r| r.parse().ok());
        self.url = entry
            .children()
            .find(|n| n.has_tag_name("relative-url"))
            .or_else(|| entry.children().find(|n| n.has_tag_name("url")))
            .and_then(|n| n.text())
            .map(str::to_owned);
        self.repository = entry
            .children()
            .find(|n| n.has_tag_name("repository"))
            .and_then(|r| r.children().find(|n| n.has_tag_name("root")))
            .and_then(|n| n.text())
            .map(str::to_owned);
        if let Some(commit) = entry.children().find(|n| n.has_tag_name("commit")) {
            let text = |tag: &str| {
                commit
                    .children()
                    .find(|n| n.has_tag_name(tag))
                    .and_then(|n| n.text())
                    .map_or_default(str::to_owned)
            };
            self.last_commit = commit
                .attribute("revision")
                .and_then(|r| r.parse().ok())
                .map(|revision| Commit {
                    revision,
                    author: text("author"),
                    date: text("date").chars().take(10).collect(),
                });
        }
        Ok(())
    }

    /// Fills the statuses from `svn status --xml`.
    ///
    /// # Errors
    ///
    /// `SvnError::Parse` when the XML does not read.
    pub fn read_status(&mut self, xml: &str) -> Result<(), SvnError> {
        let doc = roxmltree::Document::parse(xml).map_err(|e| SvnError::Parse(e.to_string()))?;
        let mut files: HashMap<String, FileStatus> = HashMap::new();
        for entry in doc.descendants().filter(|n| n.has_tag_name("entry")) {
            let Some(path) = entry.attribute("path") else {
                continue;
            };
            let Some(status) = entry.children().find(|n| n.has_tag_name("wc-status")) else {
                continue;
            };
            let item = status.attribute("item").unwrap_or("none");
            let props = status.attribute("props").unwrap_or("none");
            if let Some(status) = FileStatus::from_xml(item, props) {
                files.insert(path.replace('\\', "/"), status);
            }
        }
        // Directories carry a mark when something inside changed.
        let dirs: Vec<String> = files
            .keys()
            .flat_map(|path| {
                let mut out = Vec::new();
                let mut end = path.len();
                while let Some(slash) = path[..end].rfind('/') {
                    out.push(path[..slash].to_owned());
                    end = slash;
                }
                out
            })
            .collect();
        for dir in dirs {
            files.entry(dir).or_insert(FileStatus::Contains);
        }
        self.files = files;
        Ok(())
    }

    /// The status of a path relative to the root, with either separator.
    #[must_use]
    pub fn status_of(&self, rela: &str) -> Option<FileStatus> {
        let key = rela.replace('\\', "/");
        self.files.get(key.trim_end_matches('/')).copied()
    }

    /// "r12", or "unknown" before `svn info` answered.
    #[must_use]
    pub fn revision_text(&self) -> String {
        self.revision
            .map_or_else(|| t!("svn-revision-unknown"), |r| format!("r{r}"))
    }
}

/// Working copies under the directories seen so far, and their snapshots.
pub struct WorkingCopies {
    folders: Copies,
    snapshots: Mutex<HashMap<PathBuf, Arc<Snapshot>>>,
    listener: Arc<Listener>,
}

impl Default for WorkingCopies {
    fn default() -> Self {
        let listener = Arc::<Listener>::default();
        Self {
            folders: Copies::new(find_working_copy, Arc::clone(&listener)),
            snapshots: Mutex::default(),
            listener,
        }
    }
}

impl std::fmt::Debug for WorkingCopies {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorkingCopies")
            .field("roots", &self.folders.len())
            .field("snapshots", &lock(&self.snapshots).len())
            .finish_non_exhaustive()
    }
}

/// The working copy holding `dir`: the nearest ancestor with a `.svn`
/// directory (one per working copy since Subversion 1.7).
#[must_use]
pub fn find_working_copy(dir: &Path) -> Option<PathBuf> {
    let mut current = Some(dir);
    while let Some(candidate) = current {
        if candidate.join(".svn").is_dir() {
            return Some(candidate.to_path_buf());
        }
        current = candidate.parent();
    }
    None
}

impl WorkingCopies {
    /// Has `tell` called when a working copy other than the one said was
    /// found, and when a status was read or dropped.
    pub fn on_change(&self, tell: Arc<dyn Fn() + Send + Sync>) {
        self.listener.listens(tell);
    }

    /// The working copy holding `dir`, as far as it is known: a folder not
    /// asked about before is looked up in the background, and `on_change`
    /// tells when that finds another one than is said here.
    #[must_use]
    pub fn working_copy(&self, dir: &Path) -> Option<PathBuf> {
        self.folders.of(dir)
    }

    /// The working copy holding `dir` once a look has settled that.
    #[allow(clippy::option_option)]
    pub(crate) fn settled(&self, dir: &Path) -> Option<Option<PathBuf>> {
        self.folders.settled(dir)
    }

    /// The working copy holding `dir`, looked up now unless it is known.
    pub(crate) fn look(&self, dir: &Path) -> Option<PathBuf> {
        self.folders.look(dir)
    }

    /// The cached snapshot of `root`, if any.
    #[must_use]
    pub fn snapshot(&self, root: &Path) -> Option<Arc<Snapshot>> {
        lock(&self.snapshots).get(root).cloned()
    }

    /// Reads `root` again and caches the result.
    ///
    /// # Errors
    ///
    /// See [`Snapshot::read`].
    pub fn refresh(&self, root: &Path) -> Result<Arc<Snapshot>, SvnError> {
        let snapshot = Arc::new(Snapshot::read(root)?);
        lock(&self.snapshots).insert(root.to_path_buf(), Arc::clone(&snapshot));
        self.listener.changed();
        Ok(snapshot)
    }

    /// Forgets what is known about `path`: the snapshot of the working copy
    /// holding it, and which working copy directories at or below it
    /// belong to.
    pub fn invalidate(&self, path: &Path) {
        self.folders.forget(path);
        let mut snapshots = lock(&self.snapshots);
        let before = snapshots.len();
        snapshots.retain(|root, _| !(path.starts_with(root) || root.starts_with(path)));
        let dropped = snapshots.len() < before;
        drop(snapshots);
        if dropped {
            self.listener.changed();
        }
    }
}
