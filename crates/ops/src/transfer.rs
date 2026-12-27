//! Move or copy a set of entries into a folder: what a drag and drop runs,
//! and later Move to and Copy to.
//!
//! One job per transfer. A move goes through [`vfs::move_entry`], which is
//! the provider's `rename` within one provider and a copy followed by a
//! permanent removal across providers or devices; a copy goes through
//! [`vfs::copy`], the provider's fast path. A move is undoable, a copy is
//! not, as for Cut and Copy with Paste. Items that are in the folder
//! already, and a folder that holds it, are left out first ([`to_bring`]).

use ext::t;
use std::sync::Arc;

use ext::ActionOutcome;
use runtime::{JobKind, JobRunner};
use types::{Error, Location};
use vfs::Mounts;

use crate::conflict::Conflicts;
use crate::edit::spawn_copies;
use crate::inside;
use crate::moving::MoveCommand;
use crate::place::{Destination, Place, local, outermost, unsupported};
use crate::schedule::Scheduler;

/// Move or copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferKind {
    /// Rename within a provider, copy and remove across providers.
    Move,
    /// The provider's copy.
    Copy,
}

/// "3 items" or the one location's name.
fn describe(items: &[Location]) -> String {
    match items {
        [one] => one.path.file_name().map_or_else(
            || one.path.to_string(),
            |n| String::from_utf8_lossy(n).into_owned(),
        ),
        many => t!("job-items", count = many.len()),
    }
}

/// The last component of a folder's path, or the whole path at a root.
fn folder_name(folder: &Location) -> String {
    folder.path.file_name().map_or_else(
        || folder.path.to_string(),
        |n| String::from_utf8_lossy(n).into_owned(),
    )
}

/// Whether only the file system tells which of `sources` a drop into `to`
/// brings ([`to_bring`]): one may be on the same disk under another path.
/// Elsewhere the paths say it all.
#[must_use]
pub fn needs_look(mounts: &Mounts, sources: &[Location], to: &Location) -> bool {
    sources.iter().any(|source| source.provider == to.provider) && local(mounts, to).is_some()
}

/// Those of `sources` that a drop into `to` brings: a source that is in `to`
/// already, or that holds it, is left out (*No-ops and cancel*), and so is
/// one that lies in another. Looks at the file system for each and blocks as
/// long as that takes, so it is not for the application's thread.
#[must_use]
pub fn to_bring(mounts: &Mounts, sources: Vec<Location>, to: &Location) -> Vec<Location> {
    let mut sources = outermost(sources, Location::clone);
    let mut destination = Destination::new(mounts, to);
    sources.retain(|source| destination.place_of(source) == Place::Elsewhere);
    sources
}

/// Starts the job that moves or copies `sources` into `to`, each under its
/// own name and one that lies in another as a part of that one, asking about
/// existing names through `conflicts` and waiting its turn on its volumes
/// through `scheduler`. A move returns the undoable command, already
/// running; a copy returns the job it started. The sources are those
/// [`to_bring`] left; nothing here waits for a file system.
///
/// # Errors
///
/// `Error::Unsupported` for an empty set of sources, or a source without a
/// name.
pub fn transfer(
    jobs: &JobRunner,
    mounts: Arc<Mounts>,
    conflicts: Arc<Conflicts>,
    scheduler: Arc<Scheduler>,
    sources: &[Location],
    to: &Location,
    kind: TransferKind,
) -> Result<ActionOutcome, Error> {
    if sources.is_empty() {
        return Err(unsupported(t!("ops-nothing-to-transfer")));
    }
    let sources = &*outermost(sources.to_vec(), Location::clone);
    let mut pairs = Vec::with_capacity(sources.len());
    for source in sources {
        let name = source
            .path
            .file_name()
            .ok_or_else(|| unsupported(t!("ops-root-not-transferred")))?;
        pairs.push((source.clone(), inside(to, name)));
    }
    let what = describe(sources);
    let folder = folder_name(to);
    match kind {
        TransferKind::Move => {
            let command = MoveCommand::new(
                mounts,
                conflicts,
                scheduler,
                pairs,
                t!("job-move-to", what = what, folder = folder),
            );
            ext::UndoCommand::redo(&command, jobs)?;
            Ok(ActionOutcome::Undoable(Box::new(command)))
        }
        TransferKind::Copy => {
            let handle = spawn_copies(
                jobs,
                mounts,
                conflicts,
                scheduler,
                t!("job-copy-to", what = what, folder = folder),
                JobKind::Copy,
                pairs,
            );
            Ok(ActionOutcome::Started(handle.id))
        }
    }
}
