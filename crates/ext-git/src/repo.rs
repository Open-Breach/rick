//! Work trees and their status, read through gix and cached until the work
//! tree or its `.git` directory changes.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use ext::{Color, t};
use gix::bstr::ByteSlice as _;
use types::Error;

use crate::trees::{Listener, Trees, lock};

/// What Git says about one path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileStatus {
    /// Changed since HEAD, staged or not.
    Modified,
    /// New and staged.
    Added,
    /// Removed.
    Deleted,
    /// Renamed from somewhere else.
    Renamed,
    /// File became a link or the other way round.
    TypeChange,
    /// Not tracked and not ignored.
    Untracked,
    /// Unmerged.
    Conflict,
    /// A directory with changes somewhere inside.
    Contains,
}

impl FileStatus {
    /// The badge glyph.
    #[must_use]
    pub fn glyph(self) -> &'static str {
        match self {
            Self::Modified => "M",
            Self::Added => "A",
            Self::Deleted => "D",
            Self::Renamed => "R",
            Self::TypeChange => "T",
            Self::Untracked => "?",
            Self::Conflict => "!",
            Self::Contains => "•",
        }
    }

    /// The column text.
    #[must_use]
    pub fn label(self) -> String {
        match self {
            Self::Modified => t!("git-status-modified"),
            Self::Added => t!("git-status-added"),
            Self::Deleted => t!("git-status-deleted"),
            Self::Renamed => t!("git-status-renamed"),
            Self::TypeChange => t!("git-status-type-changed"),
            Self::Untracked => t!("git-status-untracked"),
            Self::Conflict => t!("git-status-conflict"),
            Self::Contains => t!("git-status-contains"),
        }
    }

    /// The badge colour.
    #[must_use]
    pub fn color(self) -> Color {
        match self {
            Self::Modified | Self::Contains | Self::TypeChange => Color::rgb(0xE6, 0x7E, 0x22),
            Self::Added | Self::Untracked => Color::rgb(0x2E, 0x9E, 0x4F),
            Self::Deleted | Self::Conflict => Color::rgb(0xD3, 0x2F, 0x2F),
            Self::Renamed => Color::rgb(0x1E, 0x6F, 0xD9),
        }
    }
}

/// The last commit of a work tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Commit {
    /// Short hash.
    pub id: String,
    /// First line of the message.
    pub summary: String,
    /// Author name.
    pub author: String,
    /// Author date, `YYYY-MM-DD`.
    pub date: String,
}

/// Everything the decorator shows for one work tree.
#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    /// The work tree.
    pub root: PathBuf,
    /// Branch name, or the short commit hash when detached.
    pub branch: Option<String>,
    /// HEAD points at a commit, not a branch.
    pub detached: bool,
    /// The remote tracking branch, short form.
    pub upstream: Option<String>,
    /// Commits on the branch the upstream lacks.
    pub ahead: usize,
    /// Commits on the upstream the branch lacks.
    pub behind: usize,
    /// HEAD's commit.
    pub last_commit: Option<Commit>,
    /// Status by path relative to the root, `/`-separated; directories with
    /// changes inside carry [`FileStatus::Contains`].
    pub files: HashMap<String, FileStatus>,
}

/// Why Git could not answer.
#[derive(Debug, thiserror::Error)]
pub enum GitError {
    /// The location is not inside a work tree.
    #[error("{}", t!("git-not-a-work-tree"))]
    NotARepository,
    /// gix refused.
    #[error("{0}")]
    Gix(String),
    /// The `git` command exited non-zero.
    #[error("{program}: {stderr}")]
    Command {
        /// What ran.
        program: String,
        /// What it said.
        stderr: String,
    },
    /// The `git` command could not be run.
    #[error("{}", t!("git-not-run", error = ext::said_io(.0)))]
    Io(#[from] std::io::Error),
}

/// Wraps a Git error as the kernel's extension error.
#[must_use]
pub fn to_error(error: GitError) -> Error {
    Error::Extension {
        ext: crate::ID,
        source: Box::new(error),
    }
}

fn gix_error(error: impl std::fmt::Display) -> GitError {
    GitError::Gix(error.to_string())
}

impl Snapshot {
    /// Reads branch, upstream counts, last commit and statuses of `root`.
    ///
    /// # Errors
    ///
    /// `GitError::Gix` when the repository cannot be opened or its status
    /// read.
    pub fn read(root: &Path) -> Result<Self, GitError> {
        let repo = gix::open(root).map_err(gix_error)?;
        let mut snapshot = Self {
            root: root.to_path_buf(),
            ..Self::default()
        };
        snapshot.read_head(&repo);
        snapshot.read_status(&repo)?;
        Ok(snapshot)
    }

    fn read_head(&mut self, repo: &gix::Repository) {
        match repo.head_ref() {
            Ok(Some(reference)) => {
                self.branch = Some(reference.name().shorten().to_string());
                if let Some(Ok(upstream)) =
                    reference.remote_tracking_ref_name(gix::remote::Direction::Fetch)
                {
                    self.upstream = Some(upstream.shorten().to_string());
                    if let Ok(mut remote) = repo.find_reference(upstream.as_ref())
                        && let Ok(remote_id) = remote.peel_to_id()
                        && let Ok(local_id) = repo.head_id()
                    {
                        let (remote_id, local_id) = (remote_id.detach(), local_id.detach());
                        self.ahead = count_only(repo, local_id, remote_id);
                        self.behind = count_only(repo, remote_id, local_id);
                    }
                }
            }
            Ok(None) => {
                self.detached = true;
                self.branch = repo.head_id().ok().map(|id| {
                    id.shorten()
                        .map_or_else(|_| id.to_string(), |prefix| prefix.to_string())
                });
            }
            Err(_) => {}
        }
        if let Ok(commit) = repo.head_commit() {
            let summary = commit.message().map_or_default(|m| m.summary().to_string());
            let author = commit.author().map_or_default(|a| a.name.to_string());
            let date = commit
                .time()
                .map_or_default(|t| t.format_or_unix(gix::date::time::format::SHORT));
            let id = commit
                .id()
                .shorten()
                .map_or_else(|_| commit.id().to_string(), |p| p.to_string());
            self.last_commit = Some(Commit {
                id,
                summary,
                author,
                date,
            });
        }
    }

    fn read_status(&mut self, repo: &gix::Repository) -> Result<(), GitError> {
        use gix::status::index_worktree::Item as Worktree;
        use gix::status::plumbing::index_as_worktree::{Change, EntryStatus};

        let platform = repo
            .status(gix::progress::Discard)
            .map_err(gix_error)?
            .untracked_files(gix::status::UntrackedFiles::Files)
            .dirwalk_options(|options| {
                options.emit_untracked(gix::dir::walk::EmissionMode::Matching)
            });
        let items = platform
            .into_iter(Vec::<gix::bstr::BString>::new())
            .map_err(gix_error)?;
        let mut staged: HashMap<String, FileStatus> = HashMap::new();
        let mut worktree: HashMap<String, FileStatus> = HashMap::new();
        for item in items {
            let item = item.map_err(gix_error)?;
            match item {
                gix::status::Item::TreeIndex(change) => {
                    let status = match &change {
                        gix::diff::index::ChangeRef::Addition { .. } => FileStatus::Added,
                        gix::diff::index::ChangeRef::Deletion { .. } => FileStatus::Deleted,
                        gix::diff::index::ChangeRef::Modification { .. } => FileStatus::Modified,
                        gix::diff::index::ChangeRef::Rewrite { .. } => FileStatus::Renamed,
                    };
                    staged.insert(change.location().to_str_lossy().into_owned(), status);
                }
                gix::status::Item::IndexWorktree(Worktree::Modification {
                    rela_path,
                    status,
                    ..
                }) => {
                    let status = match status {
                        EntryStatus::Conflict { .. } => Some(FileStatus::Conflict),
                        EntryStatus::Change(Change::Removed) => Some(FileStatus::Deleted),
                        EntryStatus::Change(Change::Type { .. }) => Some(FileStatus::TypeChange),
                        EntryStatus::Change(
                            Change::Modification { .. } | Change::SubmoduleModification(_),
                        ) => Some(FileStatus::Modified),
                        EntryStatus::IntentToAdd => Some(FileStatus::Added),
                        EntryStatus::NeedsUpdate(_) => None,
                    };
                    if let Some(status) = status {
                        worktree.insert(rela_path.to_str_lossy().into_owned(), status);
                    }
                }
                gix::status::Item::IndexWorktree(Worktree::DirectoryContents { entry, .. }) => {
                    if entry.status == gix::dir::entry::Status::Untracked {
                        worktree.insert(
                            entry.rela_path.to_str_lossy().into_owned(),
                            FileStatus::Untracked,
                        );
                    }
                }
                gix::status::Item::IndexWorktree(Worktree::Rewrite { dirwalk_entry, .. }) => {
                    worktree.insert(
                        dirwalk_entry.rela_path.to_str_lossy().into_owned(),
                        FileStatus::Renamed,
                    );
                }
            }
        }
        // What the work tree says wins over what is merely staged.
        let mut files = staged;
        files.extend(worktree);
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

    /// "2 ahead, 1 behind", "up to date", or "no upstream".
    #[must_use]
    pub fn upstream_text(&self) -> String {
        match (&self.upstream, self.ahead, self.behind) {
            (None, _, _) => t!("git-no-upstream"),
            (Some(_), 0, 0) => t!("git-up-to-date"),
            (Some(_), ahead, 0) => t!("git-ahead", count = ahead),
            (Some(_), 0, behind) => t!("git-behind", count = behind),
            (Some(_), ahead, behind) => format!(
                "{}, {}",
                t!("git-ahead", count = ahead),
                t!("git-behind", count = behind)
            ),
        }
    }
}

/// Commits reachable from `tip` but not from `hidden`.
fn count_only(repo: &gix::Repository, tip: gix::ObjectId, hidden: gix::ObjectId) -> usize {
    repo.rev_walk([tip])
        .with_hidden([hidden])
        .all()
        .map_or(0, Iterator::count)
}

/// Work trees under the directories seen so far, and their snapshots.
pub struct Repos {
    trees: Trees,
    snapshots: Mutex<HashMap<PathBuf, Arc<Snapshot>>>,
    listener: Arc<Listener>,
}

impl Default for Repos {
    fn default() -> Self {
        let listener = Arc::<Listener>::default();
        Self {
            trees: Trees::new(find_work_tree, Arc::clone(&listener)),
            snapshots: Mutex::default(),
            listener,
        }
    }
}

impl std::fmt::Debug for Repos {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Repos")
            .field("roots", &self.trees.len())
            .field("snapshots", &lock(&self.snapshots).len())
            .finish_non_exhaustive()
    }
}

/// The work tree holding `dir`: the nearest ancestor with a `.git` entry.
#[must_use]
pub fn find_work_tree(dir: &Path) -> Option<PathBuf> {
    let mut current = Some(dir);
    while let Some(candidate) = current {
        if candidate.join(".git").exists() {
            return Some(candidate.to_path_buf());
        }
        current = candidate.parent();
    }
    None
}

impl Repos {
    /// Has `tell` called when a work tree other than the one said was
    /// found, and when a status was read or dropped.
    pub fn on_change(&self, tell: Arc<dyn Fn() + Send + Sync>) {
        self.listener.listens(tell);
    }

    /// The work tree holding `dir`, as far as it is known: a folder not asked
    /// about before is looked up in the background, and `on_change` tells
    /// when that finds another one than is said here.
    #[must_use]
    pub fn work_tree(&self, dir: &Path) -> Option<PathBuf> {
        self.trees.of(dir)
    }

    /// The work tree holding `dir` once a look has settled that.
    #[allow(clippy::option_option)]
    pub(crate) fn settled(&self, dir: &Path) -> Option<Option<PathBuf>> {
        self.trees.settled(dir)
    }

    /// The work tree holding `dir`, looked up now unless it is known.
    pub(crate) fn look(&self, dir: &Path) -> Option<PathBuf> {
        self.trees.look(dir)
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
    pub fn refresh(&self, root: &Path) -> Result<Arc<Snapshot>, GitError> {
        let snapshot = Arc::new(Snapshot::read(root)?);
        lock(&self.snapshots).insert(root.to_path_buf(), Arc::clone(&snapshot));
        self.listener.changed();
        Ok(snapshot)
    }

    /// Forgets what is known about `path`: the snapshot of the work tree
    /// holding it, and which work tree directories at or below it belong to.
    pub fn invalidate(&self, path: &Path) {
        self.trees.forget(path);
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
