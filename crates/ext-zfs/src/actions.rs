//! The "ZFS" action group: into the snapshots of the current folder and
//! back, a file's versions, Restore, and the snapshot management actions.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use ext::Host;
use ext::i18n::label;
use ext::{
    Action, ActionCtx, ActionGroup, ActionId, ActionOutcome, Availability, JobRunner, Shortcut,
    Text, UiHost, t,
};
use sys::paths;
use types::{Entry, EntryKind, Error, Location, ProviderId};

use crate::datasets::Datasets;
use crate::parse::FileSystem;
use crate::provider::{PROVIDER_ID, Target, snapshot_location, target, versions_location};

/// The group every action belongs to.
pub const GROUP: ActionGroup = ActionGroup::Extension {
    label: Text("zfs-menu"),
    icon: "",
};

/// *Browse snapshots*.
pub const BROWSE: ActionId = ActionId("zfs.browse");
/// *Back to live folder*.
pub const LIVE: ActionId = ActionId("zfs.live");
/// *Versions*.
pub const VERSIONS: ActionId = ActionId("zfs.versions");

/// The local provider's id, whose locations are the live ones.
const LOCAL: ProviderId = ProviderId("local");

/// What every ZFS action shares.
pub struct Shared {
    /// The datasets and their snapshots.
    pub datasets: Arc<Datasets>,
    /// The services the host lent: its trash for Restore, its elevation
    /// prompt for management; without one those actions are hidden.
    pub host: Option<Arc<dyn Host>>,
    /// The host again, for its elevation prompt, when there is one here (`pkexec` is
    /// installed); without it a refused command is not offered elevated.
    pub elevate: Option<Arc<dyn Host>>,
    /// The privileged helper `rick-zfs` that runs a refused change under
    /// the prompt; without it a refused command is not offered elevated.
    pub helper: Option<PathBuf>,
}

impl std::fmt::Debug for Shared {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Shared")
            .field("datasets", &self.datasets)
            .field("host", &self.host.is_some())
            .field("elevate", &self.elevate.is_some())
            .field("helper", &self.helper)
            .finish()
    }
}

/// The OS path of a live (local) location; `None` for other providers.
#[must_use]
pub fn local_path(loc: &Location) -> Option<PathBuf> {
    (loc.provider == LOCAL)
        .then(|| paths::to_path(&loc.path).ok())
        .flatten()
}

/// The live location of an OS path.
#[must_use]
pub fn local(path: &Path) -> Location {
    Location::new(LOCAL, paths::from_path(path))
}

/// The location an entry of the pane at `at` stands for.
fn entry_location(at: &Location, entry: &Entry) -> Location {
    Location::new(at.provider, entry.path.clone())
}

/// The live path a location of the `zfs` provider corresponds to: the
/// mount point plus the path below the snapshot, or the file of a versions
/// view.
#[must_use]
pub fn live_path(datasets: &Arc<Datasets>, loc: &Location) -> Option<PathBuf> {
    match target(loc).ok()? {
        Target::Snapshot { dataset, rel, .. } => {
            let fs = datasets.known()?.named(&dataset)?;
            Some(if rel.as_os_str().is_empty() {
                fs.mountpoint.clone()
            } else {
                fs.mountpoint.join(rel)
            })
        }
        Target::Versions(live) => Some(live),
        Target::Root | Target::Dataset(_) => None,
    }
}

/// The live folder of the pane and the dataset it lies in.
fn live_folder<'a>(
    datasets: &'a Arc<Datasets>,
    ctx: &ActionCtx,
) -> Option<(PathBuf, &'a FileSystem)> {
    let dir = local_path(&ctx.location)?;
    let fs = datasets.known()?.dataset_of(&dir)?;
    Some((dir, fs))
}

/// The nearest existing folder at or above `path`.
fn nearest_existing(path: &Path) -> PathBuf {
    let mut at = path;
    loop {
        if at.is_dir() {
            return at.to_path_buf();
        }
        match at.parent() {
            Some(parent) => at = parent,
            None => return at.to_path_buf(),
        }
    }
}

/// Takes the pane from a live folder in a dataset into the newest snapshot
/// that holds it.
///
/// Both the menu's question and the run happen on the app thread, so
/// neither reads: the decorator's job finds the snapshot while the folder
/// is shown ([`Datasets::newest_holding`]), and until it has, the action is
/// disabled with the reason that the snapshots are being read.
#[derive(Debug)]
pub struct Browse(pub Arc<Shared>);

impl Browse {
    fn destination(&self, ctx: &ActionCtx) -> Result<Location, Availability> {
        let Some((dir, fs)) = live_folder(&self.0.datasets, ctx) else {
            return Err(Availability::Hidden);
        };
        let rel = dir.strip_prefix(&fs.mountpoint).unwrap_or(Path::new(""));
        match self.0.datasets.cached_holding(&fs.name, rel) {
            Some(Some(snapshot)) => Ok(snapshot_location(&fs.name, &snapshot, rel)),
            Some(None) => Err(Availability::Disabled(t!("zfs-no-snapshot-holds-folder"))),
            None => Err(Availability::Disabled(t!("zfs-reading-snapshots"))),
        }
    }
}

impl Action for Browse {
    fn id(&self) -> ActionId {
        BROWSE
    }

    fn label(&self) -> Text {
        Text("zfs-browse-snapshots")
    }

    fn group(&self) -> ActionGroup {
        GROUP
    }

    fn default_shortcut(&self) -> Option<Shortcut> {
        None
    }

    fn availability(&self, ctx: &ActionCtx) -> Availability {
        self.destination(ctx)
            .map_or_else(|why| why, |_| Availability::Enabled)
    }

    fn run(
        &self,
        ctx: ActionCtx,
        _jobs: &JobRunner,
        _ui: &dyn UiHost,
    ) -> Result<ActionOutcome, Error> {
        self.destination(&ctx)
            .map(ActionOutcome::Navigate)
            .map_err(|_| Error::Unsupported(label(t!("zfs-no-snapshot-of-folder"))))
    }
}

/// Takes the pane from a snapshot or a versions view back to the live
/// folder, or its nearest existing parent.
#[derive(Debug)]
pub struct Live(pub Arc<Shared>);

impl Live {
    /// The live folder, whether it is still there or not: a menu does not
    /// look.
    fn folder(&self, ctx: &ActionCtx) -> Option<PathBuf> {
        if ctx.location.provider != PROVIDER_ID {
            return None;
        }
        let live = live_path(&self.0.datasets, &ctx.location)?;
        match target(&ctx.location).ok()? {
            Target::Versions(_) => live.parent().map(Path::to_path_buf),
            _ => Some(live),
        }
    }
}

impl Action for Live {
    fn id(&self) -> ActionId {
        LIVE
    }

    fn label(&self) -> Text {
        Text("zfs-back-to-live-folder")
    }

    fn group(&self) -> ActionGroup {
        GROUP
    }

    fn default_shortcut(&self) -> Option<Shortcut> {
        None
    }

    fn availability(&self, ctx: &ActionCtx) -> Availability {
        if self.folder(ctx).is_some() {
            Availability::Enabled
        } else {
            Availability::Hidden
        }
    }

    fn run(
        &self,
        ctx: ActionCtx,
        _jobs: &JobRunner,
        _ui: &dyn UiHost,
    ) -> Result<ActionOutcome, Error> {
        self.folder(&ctx)
            .map(|dir| ActionOutcome::Navigate(local(&nearest_existing(&dir))))
            .ok_or_else(|| Error::Unsupported(label(t!("zfs-not-in-snapshot"))))
    }
}

/// Opens the versions of one selected file, live or in a snapshot.
#[derive(Debug)]
pub struct Versions(pub Arc<Shared>);

impl Versions {
    /// Whether the pane is somewhere versions make sense: a live folder in
    /// a dataset or a folder inside a snapshot.
    fn applies(&self, ctx: &ActionCtx) -> bool {
        if ctx.location.provider == PROVIDER_ID {
            matches!(target(&ctx.location), Ok(Target::Snapshot { .. }))
        } else {
            live_folder(&self.0.datasets, ctx).is_some()
        }
    }

    /// The live path of the one selected file.
    fn file(&self, ctx: &ActionCtx) -> Option<PathBuf> {
        let [entry] = ctx.selection.as_slice() else {
            return None;
        };
        if entry.kind != EntryKind::File {
            return None;
        }
        let at = entry_location(&ctx.location, entry);
        if at.provider == PROVIDER_ID {
            live_path(&self.0.datasets, &at)
        } else {
            local_path(&at)
        }
    }
}

impl Action for Versions {
    fn id(&self) -> ActionId {
        VERSIONS
    }

    fn label(&self) -> Text {
        Text("zfs-versions")
    }

    fn group(&self) -> ActionGroup {
        GROUP
    }

    fn default_shortcut(&self) -> Option<Shortcut> {
        None
    }

    fn availability(&self, ctx: &ActionCtx) -> Availability {
        if !self.applies(ctx) {
            Availability::Hidden
        } else if self.file(ctx).is_some() {
            Availability::Enabled
        } else {
            Availability::Disabled(t!("zfs-select-one-file"))
        }
    }

    fn run(
        &self,
        ctx: ActionCtx,
        _jobs: &JobRunner,
        _ui: &dyn UiHost,
    ) -> Result<ActionOutcome, Error> {
        self.file(&ctx)
            .map(|live| ActionOutcome::Navigate(versions_location(&live)))
            .ok_or_else(|| Error::Unsupported(label(t!("zfs-one-file"))))
    }
}

/// Every action of the group, in menu order.
#[must_use]
pub fn all(shared: &Arc<Shared>) -> Vec<Arc<dyn Action>> {
    vec![
        Arc::new(Browse(Arc::clone(shared))),
        Arc::new(Live(Arc::clone(shared))),
        Arc::new(Versions(Arc::clone(shared))),
        Arc::new(crate::restore::Restore(Arc::clone(shared))),
        Arc::new(crate::manage::Create(Arc::clone(shared))),
        Arc::new(crate::manage::Rename(Arc::clone(shared))),
        Arc::new(crate::manage::Destroy(Arc::clone(shared))),
        Arc::new(crate::edit::EditProperties(Arc::clone(shared))),
    ]
}
