//! Copy, Cut, Paste and Duplicate.
//!
//! A paste into the folder the items are in already asks nothing: a copy
//! lands under the name Duplicate gives, a cut does nothing and stays on
//! the clipboard.

use ext::t;
use std::sync::Arc;

use ext::{
    Action, ActionCtx, ActionGroup, ActionId, ActionOutcome, Availability, Capabilities,
    CopyOptions, Key, Modifiers, RemoveMode, Shortcut, TransferMode, UiHost, UndoCommand as _,
};
use runtime::{JobCtx, JobRunner};
use types::{EntryKind, Error, Location, Progress};
use vfs::Mounts;

use crate::clipboard::{ClipMode, Clipboard};
use crate::conflict::{Conflicts, Landing, Policy};
use crate::moving::MoveCommand;
use crate::place::{Destination, overlapping, refusal, taken};
use crate::schedule::{self, Scheduler};
use crate::{State, describe, file_name, inside, location_of, needs_entries};

/// Puts the selection on the clipboard for copying.
pub(crate) struct Copy(pub(crate) Arc<State>);

impl Action for Copy {
    fn id(&self) -> ActionId {
        ActionId("core.copy")
    }
    fn label(&self) -> String {
        t!("action-copy")
    }
    fn group(&self) -> ActionGroup {
        ActionGroup::Core
    }
    fn default_shortcut(&self) -> Option<Shortcut> {
        Some(Shortcut {
            modifiers: Modifiers::MOD,
            key: Key::Char('c'),
        })
    }
    fn availability(&self, ctx: &ActionCtx) -> Availability {
        needs_entries(ctx)
    }
    fn run(
        &self,
        ctx: ActionCtx,
        _jobs: &JobRunner,
        _ui: &dyn UiHost,
    ) -> Result<ActionOutcome, Error> {
        *self.0.clipboard() = Some(Clipboard {
            items: ctx.selection,
            mode: ClipMode::Copy,
        });
        Ok(ActionOutcome::Done)
    }
}

/// Puts the selection on the clipboard for moving.
pub(crate) struct Cut(pub(crate) Arc<State>);

impl Action for Cut {
    fn id(&self) -> ActionId {
        ActionId("core.cut")
    }
    fn label(&self) -> String {
        t!("action-cut")
    }
    fn group(&self) -> ActionGroup {
        ActionGroup::Core
    }
    fn default_shortcut(&self) -> Option<Shortcut> {
        Some(Shortcut {
            modifiers: Modifiers::MOD,
            key: Key::Char('x'),
        })
    }
    fn availability(&self, ctx: &ActionCtx) -> Availability {
        needs_entries(ctx)
    }
    fn run(
        &self,
        ctx: ActionCtx,
        _jobs: &JobRunner,
        _ui: &dyn UiHost,
    ) -> Result<ActionOutcome, Error> {
        *self.0.clipboard() = Some(Clipboard {
            items: ctx.selection,
            mode: ClipMode::Cut,
        });
        Ok(ActionOutcome::Done)
    }
}

/// Copies or moves the clipboard's items into the current location.
pub(crate) struct Paste(pub(crate) Arc<State>);

impl Action for Paste {
    fn id(&self) -> ActionId {
        ActionId("core.paste")
    }
    fn label(&self) -> String {
        t!("action-paste")
    }
    fn group(&self) -> ActionGroup {
        ActionGroup::Core
    }
    fn default_shortcut(&self) -> Option<Shortcut> {
        Some(Shortcut {
            modifiers: Modifiers::MOD,
            key: Key::Char('v'),
        })
    }
    fn availability(&self, ctx: &ActionCtx) -> Availability {
        match self.0.needs(&ctx.location, Capabilities::WRITE) {
            Availability::Enabled => {}
            hidden => return hidden,
        }
        if self
            .0
            .clipboard()
            .as_ref()
            .is_some_and(|c| !c.items.is_empty())
        {
            Availability::Enabled
        } else {
            Availability::Disabled(t!("reason-nothing-to-paste"))
        }
    }
    fn run(
        &self,
        ctx: ActionCtx,
        jobs: &JobRunner,
        _ui: &dyn UiHost,
    ) -> Result<ActionOutcome, Error> {
        let Some(clipboard) = self.0.clipboard().clone() else {
            return Ok(ActionOutcome::Done);
        };
        let mut destination = Destination::new(&self.0.mounts, &ctx.location);
        if let Some(folder) = clipboard.items.iter().find(|e| destination.is_in_entry(e)) {
            return Err(refusal(t!("ops-into-itself", name = folder.name.as_str())));
        }
        let mut items = clipboard.items;
        let mut pairs = Vec::with_capacity(items.len());
        items.retain(|item| {
            let from = location_of(item);
            let to = match (destination.holds(&from), clipboard.mode) {
                (false, _) => inside(&ctx.location, &file_name(item)),
                // Its own target: spawn_copies finds it a name.
                (true, ClipMode::Copy) => from.clone(),
                (true, ClipMode::Cut) => return false,
            };
            pairs.push((from, to));
            true
        });
        if pairs.is_empty() {
            return Ok(ActionOutcome::Done);
        }
        let what = describe(&items);
        match clipboard.mode {
            ClipMode::Copy => {
                let handle = spawn_copies(
                    jobs,
                    Arc::clone(&self.0.mounts),
                    Arc::clone(&self.0.conflicts),
                    Arc::clone(&self.0.scheduler),
                    format!("Copy {what}"),
                    pairs,
                );
                Ok(ActionOutcome::Started(handle.id))
            }
            ClipMode::Cut => {
                *self.0.clipboard() = None;
                let command = MoveCommand::new(
                    Arc::clone(&self.0.mounts),
                    Arc::clone(&self.0.conflicts),
                    Arc::clone(&self.0.scheduler),
                    pairs,
                    format!("Move {what}"),
                );
                command.redo(jobs)?;
                Ok(ActionOutcome::Undoable(Box::new(command)))
            }
        }
    }
}

/// The first free name of [`derived_name`]'s beside `from`.
async fn free_copy_name(mounts: &Mounts, from: &Location) -> Result<Location, Error> {
    let provider = mounts.resolve(from)?;
    let dir = Location::new(from.provider, parent(&from.path));
    let name = from.path.file_name().unwrap_or_default();
    for attempt in 1..=99 {
        let to = inside(&dir, &derived_name(name, attempt));
        if provider.stat(&to).await.is_err() {
            return Ok(to);
        }
    }
    Err(Error::Unsupported("too many copies with that name"))
}

/// Copies `from` to `to`; with `overwrite`, a target of another kind (a
/// file where a folder goes, or the reverse) is removed first, a folder
/// over a folder merges and a file over a file is replaced.
async fn copy_one(
    mounts: &Mounts,
    job: &JobCtx,
    from: &Location,
    to: &Location,
    overwrite: bool,
) -> Result<(), Error> {
    if overwrite {
        let source = mounts.resolve(from)?.stat(from).await?;
        if let Some(overlap) = vfs::overlap(mounts, from, &source, to, true).await? {
            return Err(overlapping(overlap.into(), from));
        }
        clear_mismatched_target(mounts, from, to).await?;
    }
    vfs::copy(
        mounts,
        from,
        to,
        CopyOptions { overwrite },
        job.progress.clone(),
        job.cancel.clone(),
        &job.pause,
    )
    .await
}

/// Removes `to` when it is of another kind than `from`, so a folder can
/// take a file's place and the reverse.
async fn clear_mismatched_target(
    mounts: &Mounts,
    from: &Location,
    to: &Location,
) -> Result<(), Error> {
    let src = mounts.resolve(from)?;
    let dst = mounts.resolve(to)?;
    let (Ok(source), Ok(target)) = (src.stat(from).await, dst.stat(to).await) else {
        return Ok(());
    };
    if (source.kind == EntryKind::Dir) != (target.kind == EntryKind::Dir) {
        dst.remove(to, RemoveMode::Permanent).await?;
    }
    Ok(())
}

/// Spawns a job that copies every pair in order, after waiting its turn on
/// the volumes it touches, and returns its handle. A pair whose target is
/// the source itself is a duplicate: it lands beside the source under a
/// derived name. Every other one lands through the conflict policy, which
/// asks about existing names. Pairs whose source and target share one
/// provider instance with `NATIVE_TRANSFER`, and that land under their own
/// name without overwriting, are handed to the provider's `transfer` in one
/// batch per target folder, so a copy inside an object-storage account
/// never streams through the machine; a provider that answers `Unsupported`
/// (an SFTP server copies nothing by itself) gets the kernel's path for
/// those items. Everything else goes through [`copy_one`]. Moves are
/// [`MoveCommand`]'s.
pub(crate) fn spawn_copies(
    jobs: &JobRunner,
    mounts: Arc<Mounts>,
    conflicts: Arc<Conflicts>,
    scheduler: Arc<Scheduler>,
    name: String,
    pairs: Vec<(Location, Location)>,
) -> runtime::JobHandle<()> {
    let mode = TransferMode::Copy;
    jobs.spawn_pausable(name.clone(), move |job| async move {
        let keys = schedule::volume_keys(&mounts, &pairs).await;
        let _lease = scheduler.acquire(&job, &name, keys).await;
        let total = pairs.len() as u64;
        // The names are compared with the destination before anything is
        // brought, so the first question knows how many conflicts there are.
        let mut policy = Policy::counted(crate::conflict::count(&mounts, &pairs).await);
        let mut batch = Batch::default();
        for (done, (from, to)) in pairs.iter().enumerate() {
            job.pause.wait().await;
            job.progress.report(Progress::Items {
                done: done as u64,
                total: Some(total),
            });
            if from == to {
                batch.flush(&mounts, &job, mode).await?;
                let to = free_copy_name(&mounts, from).await?;
                copy_one(&mounts, &job, from, &to, false).await?;
                continue;
            }
            let Landing::At { to, overwrite } =
                policy.land(&conflicts, &job, &mounts, from, to).await?
            else {
                continue;
            };
            if !overwrite && let Some((provider, dir)) = native_target(&mounts, from, &to) {
                if !batch.takes(&dir) {
                    batch.flush(&mounts, &job, mode).await?;
                }
                batch.push(provider, dir, from.clone());
                continue;
            }
            batch.flush(&mounts, &job, mode).await?;
            copy_one(&mounts, &job, from, &to, overwrite).await?;
        }
        batch.flush(&mounts, &job, mode).await?;
        job.progress.report(Progress::Items {
            done: total,
            total: Some(total),
        });
        Ok(())
    })
}

/// Copies or moves one pair to a free place through the kernel's path.
async fn one(
    mounts: &Mounts,
    job: &JobCtx,
    from: &Location,
    to: &Location,
    mode: TransferMode,
) -> Result<(), Error> {
    match mode {
        TransferMode::Copy => copy_one(mounts, job, from, to, false).await,
        TransferMode::Move => move_one(mounts, job, from, to).await,
    }
}

/// Moves `from` to `to`, a free place.
pub(crate) async fn move_one(
    mounts: &Mounts,
    job: &JobCtx,
    from: &Location,
    to: &Location,
) -> Result<(), Error> {
    vfs::move_entry(
        mounts,
        from,
        to,
        CopyOptions::default(),
        job.progress.clone(),
        job.cancel.clone(),
        &job.pause,
    )
    .await
    .map_err(|e| taken(overlapping(e, from), to))
}

/// The provider and the target folder of a pair the provider can transfer
/// itself: `from` and `to` resolve to the same provider instance, the
/// provider has `NATIVE_TRANSFER` at both ends, and `to` keeps the
/// source's name, since `transfer` puts every item under its own name.
pub(crate) fn native_target(
    mounts: &Mounts,
    from: &Location,
    to: &Location,
) -> Option<(Arc<dyn ext::Provider>, Location)> {
    let (Ok(src), Ok(dst)) = (mounts.resolve(from), mounts.resolve(to)) else {
        return None;
    };
    if !Arc::ptr_eq(&src, &dst) || from.path.file_name() != to.path.file_name() {
        return None;
    }
    let dir = Location::new(to.provider, parent(&to.path));
    let native = Capabilities::NATIVE_TRANSFER;
    if !src.capabilities(from).contains(native) || !src.capabilities(&dir).contains(native) {
        return None;
    }
    Some((src, dir))
}

/// The items waiting for one `transfer` call: all for one provider
/// instance and one target folder.
#[derive(Default)]
pub(crate) struct Batch {
    target: Option<(Arc<dyn ext::Provider>, Location)>,
    items: Vec<Location>,
}

impl Batch {
    /// Whether an item for `dir` can join the batch as it is.
    pub(crate) fn takes(&self, dir: &Location) -> bool {
        self.target.as_ref().is_none_or(|(_, d)| d == dir)
    }

    pub(crate) fn push(&mut self, provider: Arc<dyn ext::Provider>, dir: Location, item: Location) {
        if self.target.is_none() {
            self.target = Some((provider, dir));
        }
        self.items.push(item);
    }

    /// What waits, in order.
    pub(crate) fn items(&self) -> &[Location] {
        &self.items
    }

    /// Hands the batch to the provider and empties it; items the provider
    /// has no native path for go through the kernel's path one by one.
    pub(crate) async fn flush(
        &mut self,
        mounts: &Mounts,
        job: &JobCtx,
        mode: TransferMode,
    ) -> Result<(), Error> {
        let Some((provider, dir)) = self.target.take() else {
            return Ok(());
        };
        let items = std::mem::take(&mut self.items);
        match provider
            .transfer(&items, &dir, mode, job.progress.clone(), job.cancel.clone())
            .await
        {
            Ok(()) => Ok(()),
            Err(Error::Unsupported(reason)) => {
                tracing::debug!(reason, ?mode, "no native transfer; the kernel's path");
                for from in &items {
                    job.pause.wait().await;
                    let name = from.path.file_name().unwrap_or_default();
                    let to = crate::inside(&dir, name);
                    one(mounts, job, from, &to, mode).await?;
                }
                Ok(())
            }
            Err(error) => Err(error),
        }
    }
}

/// Copies the selection next to itself with a derived name.
pub(crate) struct Duplicate(pub(crate) Arc<State>);

/// `name (copy).ext`, then `name (copy 2).ext`, and so on.
fn derived_name(name: &[u8], attempt: u32) -> Vec<u8> {
    let (stem, ext) = match name.iter().rposition(|&b| b == b'.') {
        Some(dot) if dot > 0 => (&name[..dot], &name[dot..]),
        _ => (name, &name[name.len()..]),
    };
    let mut out = stem.to_vec();
    if attempt <= 1 {
        out.extend_from_slice(b" (copy)");
    } else {
        out.extend_from_slice(format!(" (copy {attempt})").as_bytes());
    }
    out.extend_from_slice(ext);
    out
}

impl Action for Duplicate {
    fn id(&self) -> ActionId {
        ActionId("core.duplicate")
    }
    fn label(&self) -> String {
        t!("action-duplicate")
    }
    fn group(&self) -> ActionGroup {
        ActionGroup::Core
    }
    fn default_shortcut(&self) -> Option<Shortcut> {
        Some(Shortcut {
            modifiers: Modifiers::MOD,
            key: Key::Char('d'),
        })
    }
    fn availability(&self, ctx: &ActionCtx) -> Availability {
        match self.0.needs(&ctx.location, Capabilities::WRITE) {
            Availability::Enabled => needs_entries(ctx),
            hidden => hidden,
        }
    }
    fn run(
        &self,
        ctx: ActionCtx,
        jobs: &JobRunner,
        _ui: &dyn UiHost,
    ) -> Result<ActionOutcome, Error> {
        let sources = ctx.selection.iter().map(location_of);
        let handle = spawn_copies(
            jobs,
            Arc::clone(&self.0.mounts),
            Arc::clone(&self.0.conflicts),
            Arc::clone(&self.0.scheduler),
            format!("Duplicate {}", describe(&ctx.selection)),
            sources.map(|from| (from.clone(), from)).collect(),
        );
        Ok(ActionOutcome::Started(handle.id))
    }
}

/// The path without its last component.
pub(crate) fn parent(path: &types::VPath) -> types::VPath {
    let bytes = path.as_bytes();
    let trimmed = match bytes.split_last() {
        Some((b'/' | b'\\', rest)) => rest,
        _ => bytes,
    };
    match trimmed.iter().rposition(|b| matches!(b, b'/' | b'\\')) {
        Some(0) => types::VPath::from_bytes(trimmed[..1].to_vec()),
        Some(i) => types::VPath::from_bytes(trimmed[..i].to_vec()),
        None => types::VPath::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derived_names_keep_the_extension() {
        assert_eq!(derived_name(b"a.txt", 1), b"a (copy).txt");
        assert_eq!(derived_name(b"a.txt", 2), b"a (copy 2).txt");
        assert_eq!(derived_name(b"Makefile", 1), b"Makefile (copy)");
        assert_eq!(derived_name(b".hidden", 1), b".hidden (copy)");
        assert_eq!(derived_name(b"x.tar.gz", 3), b"x.tar (copy 3).gz");
    }

    #[test]
    fn parent_strips_the_last_component() {
        assert_eq!(parent(&"/a/b/c".into()).to_string(), "/a/b");
        assert_eq!(parent(&"/a".into()).to_string(), "/");
        assert_eq!(parent(&"C:\\x\\y".into()).to_string(), "C:\\x");
        assert_eq!(parent(&"name".into()).to_string(), "");
    }
}
