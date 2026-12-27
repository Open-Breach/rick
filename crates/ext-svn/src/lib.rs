//! The Subversion extension: one manifest, two contributions, the shape of
//! `ext-git`. A [`Decorator`] puts status badges on entries, an SVN column
//! next to them, a roll-up mark on folders with changes inside, and the
//! working copy's revision, URL and last commit into the info panel; the
//! "SVN" action group runs Update, Commit, Revert, Log and Add through the
//! `svn` command line; both only inside a working copy.
//!
//! Status is read through `svn status --xml` and `svn info --xml` once per
//! working copy and cached in [`WorkingCopies`] until the kernel reports a
//! change in the working copy or its `.svn` directory. A batch whose
//! working copy has no cached status gets [`CellValue::Pending`] at once
//! and its decorations through [`DecorateCtx::publish`] when the job that
//! reads the status is done.
//!
//! The crate builds as a `cdylib` that the plugin host loads from
//! `plugins/svn/`, shipped behind the C interface (the feature
//! `boundary`), and as an `rlib` for the binary's opt-in `svn` feature and
//! the tests.

// `deny`, not `forbid`: the entry point's `#[no_mangle]` carries its own
// allowance (QUESTIONS.md 82).
#![deny(unsafe_code)]

pub mod actions;
mod copies;
pub mod wc;

use ext::t;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use ext::Text;
use ext::{
    API_VERSION, Badge, Capabilities, CellValue, ColumnDef, ColumnId, DecorateCtx, Decoration,
    Decorator, Extension, Manifest, PanelSection, Platforms, Points, Registry, Version,
};
use types::{Entry, EntryId, Error, ExtId, Location};

use copies::lock;

pub use wc::{Commit, FileStatus, Snapshot, SvnError, WorkingCopies};

/// The extension id.
pub const ID: ExtId = ExtId("svn");

/// The decorator's column.
pub const STATUS_COLUMN: ColumnId = ColumnId("svn.status");

const COLUMNS: [ColumnDef; 1] = [ColumnDef {
    id: STATUS_COLUMN,
    label: Text("svn-svn"),
}];

/// The OS path of a local location; `None` for other providers.
#[must_use]
pub fn local_path(loc: &Location) -> Option<PathBuf> {
    (loc.provider.0 == "local").then(|| {
        let text = loc.path.to_string_lossy().into_owned();
        PathBuf::from(text)
    })
}

/// The extension: registers the decorator and the action group.
#[derive(Debug)]
pub struct SvnExtension {
    manifest: Manifest,
    copies: Arc<WorkingCopies>,
}

impl Default for SvnExtension {
    fn default() -> Self {
        Self::new()
    }
}

impl SvnExtension {
    /// The extension with an empty cache.
    #[must_use]
    pub fn new() -> Self {
        Self {
            manifest: Manifest {
                id: ID,
                name: "SVN",
                description: "Shows Subversion status badges and the revision, and adds the SVN actions: update, commit, revert, log and add.",
                icon: "GIT_BRANCH",
                version: Version::parse(env!("CARGO_PKG_VERSION"))
                    .unwrap_or_else(|_| Version::new(0, 0, 0)),
                api_version: API_VERSION,
                requires: Capabilities::empty(),
                points: Points::DECORATOR | Points::ACTION,
                platforms: Platforms::ALL,
                previews: &[],
                markers: &[".svn"],
                permissions: &[ext::permission::NETWORK, ext::permission::PROGRAMS],
                connections: &[],
                commands: &[],
            },
            copies: Arc::new(WorkingCopies::default()),
        }
    }

    /// The working-copy cache the contributions share.
    #[must_use]
    pub fn copies(&self) -> &Arc<WorkingCopies> {
        &self.copies
    }
}

impl Extension for SvnExtension {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn register(&self, reg: &mut Registry) -> Result<(), Error> {
        reg.translations(&[
            ("en", include_str!("../locales/en.ftl")),
            ("de", include_str!("../locales/de.ftl")),
        ]);
        reg.decorator(Arc::new(SvnDecorator::new(Arc::clone(&self.copies))));
        let shared = Arc::new(actions::Shared {
            copies: Arc::clone(&self.copies),
        });
        for action in actions::all(&shared) {
            reg.action(action);
        }
        Ok(())
    }
}

#[cfg(not(feature = "boundary"))]
ext::plugin!(|| Arc::new(SvnExtension::new()) as Arc<dyn Extension>);
#[cfg(feature = "boundary")]
plugin_sdk::plugin!(
    || Arc::new(SvnExtension::new()) as Arc<dyn Extension>,
    protocol_min = 2
);

/// Batches waiting for a working copy's status to be read, with the
/// context to publish them through.
type Waiting = Vec<(Vec<Entry>, DecorateCtx)>;

/// The same by the folder that is read for them.
type Reading = Mutex<HashMap<PathBuf, Waiting>>;

/// The column's texts for one batch, each looked up once: the entries of a
/// large folder share a handful of them.
#[derive(Debug, Default)]
struct Labels(Vec<(FileStatus, String)>);

impl Labels {
    fn of(&mut self, status: FileStatus) -> String {
        if let Some((_, label)) = self.0.iter().find(|(known, _)| *known == status) {
            return label.clone();
        }
        let label = status.label();
        self.0.push((status, label.clone()));
        label
    }
}

/// Status badges, the SVN column and the panel section.
#[derive(Debug)]
pub struct SvnDecorator {
    copies: Arc<WorkingCopies>,
    /// Working copies whose status a job is reading right now, with the
    /// batches that arrived meanwhile; one read serves them all.
    reading: Arc<Reading>,
}

impl SvnDecorator {
    /// A decorator over its own cache, for tests.
    #[must_use]
    pub fn new(copies: Arc<WorkingCopies>) -> Self {
        Self {
            copies,
            reading: Arc::default(),
        }
    }

    /// The decoration of one entry under `root` from `snapshot`.
    fn decoration(
        root: &Path,
        snapshot: &Snapshot,
        entry: &Entry,
        labels: &mut Labels,
    ) -> Decoration {
        let path = local_path(&Location::new(
            types::ProviderId("local"),
            entry.path.clone(),
        ));
        let status = path
            .as_deref()
            .and_then(|p| p.strip_prefix(root).ok())
            .map(|rela| rela.to_string_lossy().into_owned())
            .and_then(|rela| snapshot.status_of(&rela));
        let mut decoration = Decoration::default();
        match status {
            Some(status) => {
                decoration.badge = Some(Badge {
                    glyph: status.glyph(),
                    color: status.color(),
                });
                if status != FileStatus::Contains {
                    decoration.tint = Some(status.color());
                }
                decoration
                    .cells
                    .push((STATUS_COLUMN, CellValue::Text(labels.of(status))));
            }
            None => decoration
                .cells
                .push((STATUS_COLUMN, CellValue::Text(String::new()))),
        }
        decoration
    }

    fn decorate_with(
        root: &Path,
        snapshot: &Snapshot,
        entries: &[Entry],
    ) -> Vec<(EntryId, Decoration)> {
        let mut labels = Labels::default();
        entries
            .iter()
            .map(|entry| {
                let decoration = Self::decoration(root, snapshot, entry, &mut labels);
                (entry.id, decoration)
            })
            .collect()
    }

    /// Reads the status for the batches that wait at `place` and publishes
    /// their decorations. It is a working copy, or a folder of which it is not
    /// known yet which working copy holds it.
    async fn read(
        copies: Arc<WorkingCopies>,
        reading: Arc<Reading>,
        place: PathBuf,
    ) -> Result<(), Error> {
        let looked = {
            let (copies, place) = (Arc::clone(&copies), place.clone());
            ext::blocking(move || Ok(copies.look(&place))).await
        };
        let (root, result) = match looked {
            Ok(Some(root)) => {
                if root != place && !hand_on(&reading, &place, &root) {
                    return Ok(());
                }
                let result = if let Some(snapshot) = copies.snapshot(&root) {
                    Ok(snapshot)
                } else {
                    let root = root.clone();
                    ext::blocking(move || copies.refresh(&root).map_err(wc::to_error)).await
                };
                (root, result)
            }
            // It is in none any more: nothing is said of the entries.
            Ok(None) => (place, Ok(Arc::default())),
            Err(error) => (place, Err(error)),
        };
        let waiting = lock(&reading).remove(&root).unwrap_or_default();
        let (snapshot, result) = match result {
            Ok(snapshot) => (snapshot, Ok(())),
            Err(error) => {
                tracing::warn!(root = %root.display(), %error, "svn status not read");
                // Clear the pending marks; the badges stay empty.
                (Arc::default(), Err(error))
            }
        };
        for (entries, ctx) in waiting {
            if !ctx.cancel.is_cancelled() {
                ctx.publish(Self::decorate_with(&root, &snapshot, &entries));
            }
        }
        result
    }
}

/// Has the batches that wait at `place` wait for the working copy `root` it
/// turned out to be in. `false` when that is being read already: they are
/// served by that read then.
fn hand_on(reading: &Reading, place: &Path, root: &Path) -> bool {
    let mut reading = lock(reading);
    let waiting = reading.remove(place).unwrap_or_default();
    if let Some(others) = reading.get_mut(root) {
        others.extend(waiting);
        return false;
    }
    reading.insert(root.to_path_buf(), waiting);
    true
}

impl Decorator for SvnDecorator {
    fn id(&self) -> ExtId {
        ID
    }

    fn applies_to(&self, loc: &Location) -> bool {
        local_path(loc).is_some_and(|dir| self.copies.working_copy(&dir).is_some())
    }

    fn on_change(&self, tell: Arc<dyn Fn() + Send + Sync>) {
        self.copies.on_change(tell);
    }

    fn columns(&self) -> &[ColumnDef] {
        &COLUMNS
    }

    fn decorate(&self, entries: &[Entry], ctx: &DecorateCtx) -> Vec<(EntryId, Decoration)> {
        let Some(dir) = local_path(&ctx.location) else {
            return Vec::new();
        };
        let place = match self.copies.settled(&dir) {
            Some(None) => return Vec::new(),
            Some(Some(root)) => {
                if let Some(snapshot) = self.copies.snapshot(&root) {
                    return Self::decorate_with(&root, &snapshot, entries);
                }
                root
            }
            // The job looks for the working copy first.
            None => dir,
        };
        // Nothing cached: answer Pending now and publish when the job that
        // reads the status is done. Batches that arrive while it runs wait
        // for the same read.
        let pending: Vec<(EntryId, Decoration)> = entries
            .iter()
            .map(|entry| {
                let mut decoration = Decoration::default();
                decoration.cells.push((STATUS_COLUMN, CellValue::Pending));
                (entry.id, decoration)
            })
            .collect();
        let waiter = (entries.to_vec(), ctx.clone());
        {
            let mut reading = lock(&self.reading);
            if let Some(waiting) = reading.get_mut(&place) {
                waiting.push(waiter);
                return pending;
            }
            reading.insert(place.clone(), vec![waiter]);
        }
        let copies = Arc::clone(&self.copies);
        let reading = Arc::clone(&self.reading);
        ctx.jobs.spawn_named(
            t!("svn-job-status", path = place.display().to_string()),
            move |_job| Self::read(copies, reading, place),
        );
        pending
    }

    fn panel(&self, entry: &Entry) -> Option<PanelSection> {
        let path = local_path(&Location::new(
            types::ProviderId("local"),
            entry.path.clone(),
        ))?;
        let dir = if entry.kind == types::EntryKind::Dir {
            path.clone()
        } else {
            path.parent()?.to_path_buf()
        };
        let root = self.copies.working_copy(&dir)?;
        let snapshot = self.copies.snapshot(&root)?;
        let mut rows = vec![(t!("svn-revision"), snapshot.revision_text())];
        if let Some(url) = &snapshot.url {
            rows.push((t!("svn-url"), url.clone()));
        }
        if let Some(repository) = &snapshot.repository {
            rows.push((t!("svn-repository"), repository.clone()));
        }
        if let Some(commit) = &snapshot.last_commit {
            rows.push((
                t!("svn-last-commit"),
                t!(
                    "svn-commit-by",
                    revision = commit.revision,
                    author = commit.author.as_str(),
                    date = commit.date.as_str()
                ),
            ));
        }
        let rela = path
            .strip_prefix(&root)
            .ok()
            .map(|r| r.to_string_lossy().into_owned());
        let status = rela
            .as_deref()
            .and_then(|r| snapshot.status_of(r))
            .map_or_else(|| t!("svn-status-unchanged"), FileStatus::label);
        rows.push((t!("svn-status"), status));
        Some(PanelSection {
            title: t!("svn-svn"),
            rows,
        })
    }

    fn invalidates_on(&self, loc: &Location) -> Vec<Location> {
        let Some(root) = local_path(loc).and_then(|dir| self.copies.working_copy(&dir)) else {
            return Vec::new();
        };
        let svn_dir = root.join(".svn");
        let path = svn_dir.to_string_lossy().into_owned();
        vec![Location::new(loc.provider, path.as_str())]
    }

    fn invalidate(&self, loc: &Location) {
        if let Some(path) = local_path(loc) {
            self.copies.invalidate(&path);
        }
    }
}

#[cfg(test)]
mod tests;
