//! *Restore*: put entries from a snapshot back at their live location.
//!
//! The plugin cannot use `ops` (it sits above the plugins), so Restore is
//! its own job: for each selected entry it computes the live path (mount
//! point plus the path below the snapshot), asks once, naming the snapshot
//! and the live items it replaces, creates missing parents and copies the
//! entry back: regular files, folders and symbolic links, with their
//! permissions and modification times. The copy goes to a hidden staging
//! name beside the live item first; only when it is complete is the live
//! item moved to the trash through the host ([`Host::trash`]) and the copy
//! renamed into its place, so a copy that fails or is cancelled halfway
//! leaves the live item as it was and removes what it had copied. The
//! cancel token is checked between files. An item whose live version
//! cannot be trashed is skipped and reported. Not undoable: the replaced
//! version is in the trash, the restored one still in the snapshot.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ext::Host;
use ext::{
    Action, ActionCtx, ActionGroup, ActionId, ActionOutcome, Availability, JobRunner, Shortcut,
    Text, UiHost, t,
};
use sys::fs as pfs;
use types::{CancelToken, Error, Location, Progress};

use crate::actions::{GROUP, Shared, live_path};
use crate::provider::{PROVIDER_ID, Target, target};

/// *Restore*.
pub const RESTORE: ActionId = ActionId("zfs.restore");

/// One entry to put back: where it is in the snapshot and where it goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    /// The entry's OS path under `.zfs/snapshot/`.
    pub from: PathBuf,
    /// The live path it is restored to.
    pub to: PathBuf,
    /// The snapshot it comes from, `dataset@name`.
    pub snapshot: String,
}

/// Why some items were not restored.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct NotRestored(pub String);

/// The items for the entries at `locations`, which must lie inside a
/// snapshot below its root.
///
/// # Errors
///
/// `Error::Unsupported` for a location that is not inside a snapshot or is
/// a snapshot's root; `Error::NotFound` when its dataset is not mounted.
pub fn items(shared: &Shared, locations: &[Location]) -> Result<Vec<Item>, Error> {
    locations
        .iter()
        .map(|loc| {
            let Ok(Target::Snapshot {
                dataset,
                snapshot,
                rel,
            }) = target(loc)
            else {
                return Err(Error::Unsupported("only entries inside a snapshot restore"));
            };
            if rel.as_os_str().is_empty() {
                return Err(Error::Unsupported(
                    "a whole snapshot is not restored over its dataset",
                ));
            }
            let datasets = shared.datasets.known().ok_or(Error::NotFound)?;
            let fs = datasets.named(&dataset).ok_or(Error::NotFound)?;
            let from = crate::datasets::Datasets::snapshot_dir(fs, &snapshot).join(&rel);
            let to = live_path(&shared.datasets, loc).ok_or(Error::NotFound)?;
            Ok(Item {
                from,
                to,
                snapshot: format!("{dataset}@{snapshot}"),
            })
        })
        .collect()
}

/// Restores `items`: trashes each live item in the way, then copies.
///
/// # Errors
///
/// `Error::Cancelled` when the token fired; an extension error naming the
/// items that were skipped because their live version could not be
/// trashed or the copy failed.
pub fn restore(
    items: &[Item],
    trash: &dyn Host,
    cancel: &CancelToken,
    progress: &mut dyn FnMut(usize),
) -> Result<(), Error> {
    let mut skipped = String::new();
    for (done, item) in items.iter().enumerate() {
        progress(done);
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        if let Err(error) = put_back(&item.from, &item.to, trash, cancel) {
            if matches!(error, Error::Cancelled) {
                return Err(error);
            }
            let _ = writeln!(skipped, "{}: {error}", item.to.display());
        }
    }
    progress(items.len());
    if skipped.is_empty() {
        Ok(())
    } else {
        Err(Error::Extension {
            ext: crate::ID,
            source: Box::new(NotRestored(t!(
                "zfs-not-restored",
                items = skipped.trim_end().to_owned()
            ))),
        })
    }
}

/// Creates the missing parents of `to`, copies `from` to a staging name
/// beside it, then trashes the live item at `to`, if any, and renames the
/// copy into its place. A failed or cancelled copy, or a live item that
/// cannot be trashed, removes the staging copy and leaves `to` alone.
fn put_back(from: &Path, to: &Path, trash: &dyn Host, cancel: &CancelToken) -> Result<(), Error> {
    let parent = to
        .parent()
        .ok_or(Error::Unsupported("nothing to restore over the root"))?;
    std::fs::create_dir_all(parent).map_err(Error::from_io)?;
    let staging = staging_path(to);
    if let Err(error) = copy_tree(from, &staging, cancel) {
        remove(&staging);
        return Err(error);
    }
    if to.symlink_metadata().is_ok()
        && let Err(error) = trash.trash(to)
    {
        tracing::warn!(path = %to.display(), %error, "live item not trashed; not restored");
        remove(&staging);
        return Err(error);
    }
    std::fs::rename(&staging, to).map_err(|error| {
        // The live item is in the trash; the restored copy stays at its
        // staging name, and the message says where.
        tracing::warn!(from = %staging.display(), to = %to.display(), %error, "restored copy not moved into place");
        Error::from_io(std::io::Error::new(
            error.kind(),
            t!(
                "zfs-restored-copy-at",
                error = error.to_string(),
                path = staging.display().to_string()
            ),
        ))
    })
}

/// The bytes of an item's name that its staging name takes at most: a name
/// may be 255 bytes long, and the staging name has to fit as well.
const STAGING_NAME: usize = 200;

/// A name beside `to` that is not taken: `.<name>.rick-restore`, with a
/// number added when needed, and of a long name only its beginning
/// ([`STAGING_NAME`]).
fn staging_path(to: &Path) -> PathBuf {
    let mut name = to
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    name.truncate(name.floor_char_boundary(STAGING_NAME));
    let mut n = 0u32;
    loop {
        let candidate = to.with_file_name(if n == 0 {
            format!(".{name}.rick-restore")
        } else {
            format!(".{name}.rick-restore-{n}")
        });
        if candidate.symlink_metadata().is_err() {
            return candidate;
        }
        n += 1;
    }
}

/// Removes a partial copy, whatever it is; a failure is only logged.
fn remove(path: &Path) {
    let Ok(meta) = path.symlink_metadata() else {
        return;
    };
    let removed = if meta.is_dir() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    };
    if let Err(error) = removed {
        tracing::warn!(path = %path.display(), %error, "partial restore not removed");
    }
}

/// Copies a file, a folder with everything in it, or a symbolic link as a
/// link, keeping permissions and modification times.
fn copy_tree(from: &Path, to: &Path, cancel: &CancelToken) -> Result<(), Error> {
    if cancel.is_cancelled() {
        return Err(Error::Cancelled);
    }
    let meta = from.symlink_metadata().map_err(Error::from_io)?;
    if meta.file_type().is_symlink() {
        let target = std::fs::read_link(from).map_err(Error::from_io)?;
        return pfs::symlink(&target, to).map_err(Error::from_io);
    }
    if meta.is_dir() {
        std::fs::create_dir(to).map_err(Error::from_io)?;
        for child in std::fs::read_dir(from).map_err(Error::from_io)? {
            let child = child.map_err(Error::from_io)?;
            copy_tree(&child.path(), &to.join(child.file_name()), cancel)?;
        }
        keep_mode(from, to);
        if let Ok(modified) = meta.modified()
            && let Err(error) = std::fs::File::open(to).and_then(|dir| dir.set_modified(modified))
        {
            tracing::debug!(path = %to.display(), %error, "folder date not kept");
        }
        return Ok(());
    }
    pfs::copy_file(from, to, false, &mut |_, _| !cancel.is_cancelled()).map_err(|e| {
        if e.kind() == std::io::ErrorKind::Interrupted {
            Error::Cancelled
        } else {
            Error::from_io(e)
        }
    })?;
    keep_mode(from, to);
    Ok(())
}

/// Gives `to` the Unix permission bits of `from`, where there are any.
fn keep_mode(from: &Path, to: &Path) {
    if let Ok(Some(mode)) = pfs::unix_mode(from)
        && let Err(error) = pfs::set_unix_mode(to, mode)
    {
        tracing::debug!(path = %to.display(), %error, "permissions not kept");
    }
}

/// The confirmation's text: the snapshots the items come from, the live
/// paths they go to and, apart, the live items that go to the trash.
fn question(items: &[Item]) -> String {
    let mut snapshots: Vec<&str> = Vec::new();
    for item in items {
        if !snapshots.contains(&item.snapshot.as_str()) {
            snapshots.push(&item.snapshot);
        }
    }
    let targets: Vec<String> = items.iter().map(|i| i.to.display().to_string()).collect();
    let mut text = t!(
        "zfs-restore-confirm",
        snapshots = snapshots.join(", "),
        items = targets.join("\n")
    );
    let replaced: Vec<String> = items
        .iter()
        .filter(|i| i.to.symlink_metadata().is_ok())
        .map(|i| i.to.display().to_string())
        .collect();
    if !replaced.is_empty() {
        text.push_str("\n\n");
        text.push_str(&t!("zfs-restore-replaces", items = replaced.join("\n")));
    }
    text
}

/// Puts the selected entries of a snapshot or a versions view back.
#[derive(Debug)]
pub struct Restore(pub Arc<Shared>);

impl Restore {
    fn applies(ctx: &ActionCtx) -> bool {
        ctx.location.provider == PROVIDER_ID
            && matches!(
                target(&ctx.location),
                Ok(Target::Snapshot { .. } | Target::Versions(_))
            )
    }
}

impl Action for Restore {
    fn id(&self) -> ActionId {
        RESTORE
    }

    fn label(&self) -> Text {
        Text("zfs-restore")
    }

    fn group(&self) -> ActionGroup {
        GROUP
    }

    fn default_shortcut(&self) -> Option<Shortcut> {
        None
    }

    fn availability(&self, ctx: &ActionCtx) -> Availability {
        if !Self::applies(ctx) || self.0.host.is_none() {
            Availability::Hidden
        } else if ctx.selection.is_empty() {
            Availability::Disabled(t!("zfs-select-items-to-restore"))
        } else {
            Availability::Enabled
        }
    }

    fn run(
        &self,
        ctx: ActionCtx,
        jobs: &JobRunner,
        ui: &dyn UiHost,
    ) -> Result<ActionOutcome, Error> {
        let host = self
            .0
            .host
            .clone()
            .ok_or(Error::Unsupported("restoring needs the host's trash"))?;
        let locations: Vec<Location> = ctx
            .selection
            .iter()
            .map(|e| Location::new(ctx.location.provider, e.path.clone()))
            .collect();
        let items = items(&self.0, &locations)?;
        if !ui.confirm(&t!("zfs-restore"), &question(&items)) {
            return Ok(ActionOutcome::Done);
        }
        let name = t!("zfs-restoring", count = items.len());
        let handle = jobs.spawn_named(name, move |job| async move {
            let total = items.len() as u64;
            let progress = job.progress.clone();
            let cancel = job.cancel.clone();
            ext::blocking(move || {
                restore(&items, &*host, &cancel, &mut |done| {
                    progress.report(Progress::Items {
                        done: done as u64,
                        total: Some(total),
                    });
                })
            })
            .await
        });
        Ok(ActionOutcome::Started(handle.id))
    }
}
