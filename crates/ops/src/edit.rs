//! Copy, Cut, Paste and Duplicate.
//!
//! A paste into the folder the items are in already asks nothing: a copy
//! lands under the name Duplicate gives, a cut does nothing and stays on
//! the clipboard.

use ext::t;
use std::collections::HashSet;
use std::sync::Arc;

use ext::{
    Action, ActionCtx, ActionGroup, ActionId, ActionOutcome, Availability, Capabilities,
    CopyOptions, Key, Modifiers, Shortcut, Text, TransferMode, UiHost, UndoCommand as _,
};
use runtime::{JobCtx, JobKind, JobRunner, JobTitle};
use types::{EntryKind, Error, FailedStep, Location, Progress, VPath};
use vfs::{Failures, Mounts, Moved, Transfer, Verdict};

use crate::clipboard::{self, ClipMode};
use crate::conflict::{Conflicts, Landing, Policy};
use crate::failed::{Failed, attempt};
use crate::moving::MoveCommand;
use crate::place::{Place, is_taken, overlapping, refusal, taken, unsupported};
use crate::schedule::{self, Scheduler};
use crate::track::whole;
use crate::{State, describe, file_name, inside, location_of, needs_entries};

/// Puts the selection on the clipboard for copying.
pub(crate) struct Copy(pub(crate) Arc<State>);

impl Action for Copy {
    fn id(&self) -> ActionId {
        ActionId("core.copy")
    }
    fn label(&self) -> Text {
        Text("action-copy")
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
        self.0.write_clipboard(&ctx.selection, ClipMode::Copy)?;
        Ok(ActionOutcome::Done)
    }
}

/// Puts the selection on the clipboard for moving.
pub(crate) struct Cut(pub(crate) Arc<State>);

impl Action for Cut {
    fn id(&self) -> ActionId {
        ActionId("core.cut")
    }
    fn label(&self) -> Text {
        Text("action-cut")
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
        self.0.write_clipboard(&ctx.selection, ClipMode::Cut)?;
        Ok(ActionOutcome::Done)
    }
}

/// Copies or moves the clipboard's items into the current location.
pub(crate) struct Paste(pub(crate) Arc<State>);

impl Action for Paste {
    fn id(&self) -> ActionId {
        clipboard::PASTE
    }
    fn label(&self) -> Text {
        Text("action-paste")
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
        if self.0.platform.holds_files() {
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
        let Some(clipboard) = self.0.take_clipboard(self.id(), &ctx.location)? else {
            return Ok(ActionOutcome::Done);
        };
        let mut items = Vec::with_capacity(clipboard.items.len());
        let mut pairs = Vec::with_capacity(clipboard.items.len());
        for (item, place) in clipboard.items.into_iter().zip(clipboard.places) {
            let from = location_of(&item);
            let to = match (place, clipboard.mode) {
                (Place::Around, _) => {
                    return Err(refusal(t!("ops-into-itself", name = item.name.as_str())));
                }
                (Place::Elsewhere, _) => inside(&ctx.location, &file_name(&item)),
                // Its own target: spawn_copies finds it a name.
                (Place::Here, ClipMode::Copy) => from.clone(),
                (Place::Here, ClipMode::Cut) => continue,
            };
            pairs.push((from, to));
            items.push(item);
        }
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
                    t!("job-copy", what = what),
                    JobKind::Copy,
                    pairs,
                );
                Ok(ActionOutcome::Started(handle.id))
            }
            ClipMode::Cut => {
                let command = MoveCommand::new(
                    Arc::clone(&self.0.mounts),
                    Arc::clone(&self.0.conflicts),
                    Arc::clone(&self.0.scheduler),
                    pairs,
                    t!("job-move", what = what),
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
    Err(unsupported(t!("ops-copy-too-many")))
}

/// How `job` brings an entry, asking `failures` about what fails in it.
pub(crate) fn transfer<'a>(
    mounts: &'a Mounts,
    job: &'a JobCtx,
    overwrite: bool,
    failures: &'a dyn Failures,
) -> Transfer<'a> {
    Transfer {
        mounts,
        opts: CopyOptions { overwrite },
        progress: job.progress.clone(),
        cancel: job.cancel.clone(),
        pause: &job.pause,
        failures,
    }
}

/// Copies `from` to `to`; with `overwrite`, two folders merge and anything
/// else is replaced. An item that is left out is `failures`' to remember.
async fn copy_one(
    mounts: &Mounts,
    job: &JobCtx,
    from: &Location,
    to: &Location,
    overwrite: bool,
    failures: &dyn Failures,
) -> Result<(), Error> {
    let transfer = transfer(mounts, job, overwrite, failures);
    let copy = || async {
        transfer
            .copy(from, to)
            .await
            .map_err(|e| overlapping(e, from))
    };
    attempt(failures, from, copy).await.map(drop)
}

/// All of one item that has moved.
pub(crate) fn moved_whole(from: &Location, to: Location) -> Moved {
    Moved {
        parts: vec![(from.clone(), to)],
        ended: None,
    }
}

/// Moves `from` to `to`, a free place or, with `overwrite`, one whose entry
/// is replaced, and returns what was moved.
pub(crate) async fn move_one(
    mounts: &Mounts,
    job: &JobCtx,
    from: &Location,
    to: &Location,
    overwrite: bool,
    failures: &dyn Failures,
) -> Result<Moved, Error> {
    let transfer = transfer(mounts, job, overwrite, failures);
    let moving = || async {
        let moved = transfer.move_entry(from, to).await;
        moved.map_err(|e| taken(overlapping(e, from), to))
    };
    attempt(failures, from, moving)
        .await
        .map(Option::unwrap_or_default)
}

/// Spawns a job that copies every pair in order, after waiting its turn on
/// the volumes it touches, and returns its handle. A pair whose target is
/// the source itself is a duplicate: it lands beside the source under a
/// derived name. Every other one lands through the conflict policy, which
/// asks about existing names. Pairs whose source and target share one
/// provider instance with `NATIVE_TRANSFER`, and that land under their own
/// name without overwriting, are handed to the provider's `transfer` in one
/// batch per target folder, no name twice, so a copy inside an
/// object-storage account never streams through the machine; a provider that
/// answers `Unsupported` (an SFTP server copies nothing by itself) gets the
/// kernel's path for those items. Everything else goes through
/// [`copy_one`]. An item that fails is asked about, and what is left out is
/// named at the end. Moves are [`MoveCommand`]'s.
pub(crate) fn spawn_copies(
    jobs: &JobRunner,
    mounts: Arc<Mounts>,
    conflicts: Arc<Conflicts>,
    scheduler: Arc<Scheduler>,
    name: String,
    kind: JobKind,
    pairs: Vec<(Location, Location)>,
) -> runtime::JobHandle<()> {
    jobs.spawn_pausable(JobTitle::new(name.clone(), kind), move |job| async move {
        let keys = schedule::volume_keys(&mounts, &pairs).await;
        let _lease = scheduler.acquire(&job, &name, keys).await;
        let total = pairs.len() as u64;
        // The names are compared with the destination before anything is
        // brought, so the first question knows how many conflicts there are.
        let mut policy = Policy::counted(crate::conflict::count(&mounts, &pairs).await);
        let mut batch = Batch::default();
        let failed = Failed::new(&conflicts, &job, FailedStep::Copy);
        for (done, (from, to)) in pairs.iter().enumerate() {
            job.pause.wait().await;
            job.progress.report(Progress::Items {
                done: done as u64,
                total: Some(total),
            });
            if batch.has_name(to) {
                bring(&mut batch, &mounts, &job, &failed).await?;
            }
            let landing = if from == to {
                beside(&mounts, from, &failed).await?
            } else {
                policy
                    .land_or_ask(&conflicts, &job, &mounts, from, to, &failed)
                    .await?
            };
            let Landing::At { to, overwrite } = landing else {
                continue;
            };
            if !overwrite && let Some((provider, dir)) = native_target(&mounts, from, &to) {
                if !batch.takes(&dir) {
                    bring(&mut batch, &mounts, &job, &failed).await?;
                }
                batch.push(provider, dir, from.clone());
                continue;
            }
            bring(&mut batch, &mounts, &job, &failed).await?;
            let (mounts, job, failed) = (Arc::clone(&mounts), job.clone(), failed.clone());
            let from = from.clone();
            // Also when it is cancelled: what is half made is taken away.
            whole(async move { copy_one(&mounts, &job, &from, &to, overwrite, &failed).await })
                .await?;
        }
        bring(&mut batch, &mounts, &job, &failed).await?;
        job.progress.report(Progress::Items {
            done: total,
            total: Some(total),
        });
        failed.finish()
    })
}

/// Copies the items that wait in `batch`.
async fn bring(
    batch: &mut Batch,
    mounts: &Arc<Mounts>,
    job: &JobCtx,
    failed: &Failed,
) -> Result<(), Error> {
    let mut batch = std::mem::take(batch);
    let (mounts, job, failed) = (Arc::clone(mounts), job.clone(), failed.clone());
    whole(async move {
        batch
            .flush(&mounts, &job, TransferMode::Copy, &failed, &mut Vec::new())
            .await
    })
    .await
}

/// Where a duplicate of `from` goes.
async fn beside(
    mounts: &Mounts,
    from: &Location,
    failures: &dyn Failures,
) -> Result<Landing, Error> {
    let name = attempt(failures, from, || free_copy_name(mounts, from)).await?;
    Ok(name.map_or(Landing::Skip, |to| Landing::At {
        to,
        overwrite: false,
    }))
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
    let (dir, name) = split(to);
    if !Arc::ptr_eq(&src, &dst) || split(from).1 != name {
        return None;
    }
    let native = Capabilities::NATIVE_TRANSFER;
    if !src.capabilities(from).contains(native) || !src.capabilities(&dir).contains(native) {
        return None;
    }
    Some((src, dir))
}

/// The folder and the name of an entry that a provider transfers itself. To
/// it only `/` separates, and a `\` is a part of the name.
fn split(loc: &Location) -> (Location, &[u8]) {
    let path = loc.path.as_bytes();
    let path = path.strip_suffix(b"/").unwrap_or(path);
    let (dir, name) = match path.iter().rposition(|b| *b == b'/') {
        Some(at) => (&path[..at.max(1)], &path[at + 1..]),
        None => (&path[..0], path),
    };
    (Location::new(loc.provider, VPath::from_bytes(dir)), name)
}

/// The items waiting for one `transfer` call: all for one provider
/// instance and one target folder.
#[derive(Default)]
pub(crate) struct Batch {
    target: Option<(Arc<dyn ext::Provider>, Location)>,
    items: Vec<Location>,
    /// The [`folded_name`] of each.
    names: HashSet<String>,
}

fn folded_name(loc: &Location) -> String {
    String::from_utf8_lossy(split(loc).1).to_lowercase()
}

impl Batch {
    /// Whether an item for `dir` can join the batch as it is.
    pub(crate) fn takes(&self, dir: &Location) -> bool {
        self.target.as_ref().is_none_or(|(_, d)| d == dir)
    }

    /// Whether an item that waits is going to have the name of `to`: it has
    /// to be there before anybody asks whether `to` is free. Upper and lower
    /// case are taken for one, as they are on some hosts.
    pub(crate) fn has_name(&self, to: &Location) -> bool {
        self.names.contains(&folded_name(to))
    }

    pub(crate) fn push(&mut self, provider: Arc<dyn ext::Provider>, dir: Location, item: Location) {
        if self.target.is_none() {
            self.target = Some((provider, dir));
        }
        self.names.insert(folded_name(&item));
        self.items.push(item);
    }

    /// Hands the batch to the provider and empties it. Items the provider
    /// has no native path for go through the kernel's path, and when the
    /// provider gives up half way the ones it did not bring are tried one by
    /// one, so that each can be asked about. `moved` gets what was moved of
    /// each item, by its place in the batch, also when the job is cancelled;
    /// one that ended the move does not end the batch, but is the last.
    pub(crate) async fn flush(
        &mut self,
        mounts: &Mounts,
        job: &JobCtx,
        mode: TransferMode,
        failures: &dyn Failures,
        moved: &mut Vec<(usize, Moved)>,
    ) -> Result<(), Error> {
        let Some((provider, dir)) = self.target.take() else {
            return Ok(());
        };
        let items = std::mem::take(&mut self.items);
        self.names.clear();
        let place = |from: &Location| crate::inside(&dir, split(from).1);
        let result = provider
            .transfer(&items, &dir, mode, job.progress.clone(), job.cancel.clone())
            .await;
        let mut error = match result {
            Ok(()) => {
                let whole = |from: &Location| moved_whole(from, place(from));
                moved.extend(items.iter().map(whole).enumerate());
                return Ok(());
            }
            Err(error) => error,
        };
        let native = !matches!(error, Error::Unsupported(_));
        if native {
            tracing::debug!(%error, ?mode, "the transfer stopped; one item at a time");
        } else {
            tracing::debug!(%error, ?mode, "no native transfer; the kernel's path");
        }
        let cancelled = matches!(error, Error::Cancelled);
        // What was refused for a name that is taken was not begun, so what
        // has the name is somebody else's.
        let halved = native && !is_taken(&error);
        let alone = items.len() == 1;
        for (n, from) in items.iter().enumerate() {
            let to = place(from);
            if native && arrived(&*provider, from, &to, mode).await {
                moved.push((n, moved_whole(from, to)));
                continue;
            }
            if cancelled {
                continue;
            }
            job.pause.wait().await;
            // What went wrong with the only item is known.
            if native && alone {
                let error = std::mem::replace(&mut error, Error::NotFound);
                if failures.failed(from, error).await? == Verdict::Skip {
                    continue;
                }
            }
            match mode {
                // What is at a place that was free is the half it brought.
                TransferMode::Copy => {
                    copy_one(mounts, job, from, &to, halved, failures).await?;
                }
                TransferMode::Move => {
                    let parts = if native {
                        move_alone(&*provider, mounts, job, from, &to, failures).await?
                    } else {
                        move_one(mounts, job, from, &to, false, failures).await?
                    };
                    let ended = parts.ended.is_some();
                    moved.push((n, parts));
                    if ended {
                        return Ok(());
                    }
                }
            }
        }
        if cancelled {
            return Err(Error::Cancelled);
        }
        Ok(())
    }
}

/// Whether the provider brought `from` to `to` before it gave up: a moved
/// item has left its old place, a copied file is there in full.
async fn arrived(
    provider: &dyn ext::Provider,
    from: &Location,
    to: &Location,
    mode: TransferMode,
) -> bool {
    let Ok(there) = provider.stat(to).await else {
        return false;
    };
    match (mode, provider.stat(from).await) {
        (TransferMode::Move, source) => matches!(source, Err(Error::NotFound)),
        (TransferMode::Copy, Ok(source)) => {
            source.kind == EntryKind::File && source.size.is_some() && source.size == there.size
        }
        (TransferMode::Copy, Err(_)) => false,
    }
}

/// Moves one item through the provider's own `transfer`.
pub(crate) async fn move_alone(
    provider: &dyn ext::Provider,
    mounts: &Mounts,
    job: &JobCtx,
    from: &Location,
    to: &Location,
    failures: &dyn Failures,
) -> Result<Moved, Error> {
    let (dir, _) = split(to);
    let items = std::slice::from_ref(from);
    let mode = TransferMode::Move;
    loop {
        let (progress, cancel) = (job.progress.clone(), job.cancel.clone());
        let error = match provider.transfer(items, &dir, mode, progress, cancel).await {
            Ok(()) => return Ok(moved_whole(from, to.clone())),
            Err(Error::Unsupported(_)) => {
                return move_one(mounts, job, from, to, true, failures).await;
            }
            Err(_) if arrived(provider, from, to, mode).await => {
                return Ok(moved_whole(from, to.clone()));
            }
            Err(error) => error,
        };
        match failures.failed(from, error).await? {
            Verdict::Retry => {}
            Verdict::Skip => return Ok(Moved::default()),
        }
    }
}

/// Copies the selection next to itself with a derived name.
pub(crate) struct Duplicate(pub(crate) Arc<State>);

/// `name (copy).ext`, then `name (copy 2).ext`, and so on, in the language
/// in use. The name is bytes, which need not be text, so what is translated
/// is the part that is put between its stem and its extension.
fn derived_name(name: &[u8], attempt: u32) -> Vec<u8> {
    let (stem, ext) = match name.iter().rposition(|&b| b == b'.') {
        Some(dot) if dot > 0 => (&name[..dot], &name[dot..]),
        _ => (name, &name[name.len()..]),
    };
    let mut out = stem.to_vec();
    let copy = if attempt <= 1 {
        t!("name-copy")
    } else {
        t!("name-copy-number", number = attempt.to_string())
    };
    out.push(b' ');
    out.extend_from_slice(copy.as_bytes());
    out.extend_from_slice(ext);
    out
}

impl Action for Duplicate {
    fn id(&self) -> ActionId {
        ActionId("core.duplicate")
    }
    fn label(&self) -> Text {
        Text("action-duplicate")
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
            t!("job-duplicate", what = describe(&ctx.selection)),
            JobKind::Copy,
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
        crate::tests::job_names();
        assert_eq!(derived_name(b"a.txt", 1), b"a (copy).txt");
        assert_eq!(derived_name(b"a.txt", 2), b"a (copy 2).txt");
        assert_eq!(derived_name(b"Makefile", 1), b"Makefile (copy)");
        assert_eq!(derived_name(b".hidden", 1), b".hidden (copy)");
        assert_eq!(derived_name(b"x.tar.gz", 3), b"x.tar (copy 3).gz");
    }

    #[test]
    fn a_remote_name_keeps_its_backslash() {
        let at = |path: &str| Location::new(types::ProviderId("ssh"), path);
        for (path, dir, name) in [
            ("/a/b\\c", "/a", "b\\c"),
            ("/a", "/", "a"),
            ("bucket/dir/", "bucket", "dir"),
            ("bucket", "", "bucket"),
        ] {
            assert_eq!(split(&at(path)), (at(dir), name.as_bytes()), "{path}");
        }
    }

    #[test]
    fn parent_strips_the_last_component() {
        assert_eq!(parent(&"/a/b/c".into()).to_string(), "/a/b");
        assert_eq!(parent(&"/a".into()).to_string(), "/");
        assert_eq!(parent(&"C:\\x\\y".into()).to_string(), "C:\\x");
        assert_eq!(parent(&"name".into()).to_string(), "");
    }
}
