//! Moves: the undoable command behind Cut and Paste and a drop, its job,
//! and the job that undoes it.
//!
//! The job writes down each thing it did: an item moved, with where it
//! really landed, and a source folder removed because a merge had emptied
//! it. Undo reverses that record and nothing else. The rules (SPEC.md
//! *Execution*, *Undo / redo*):
//!
//! - An item that was skipped, or that a cancelled job did not reach, was
//!   not moved and is not touched. Of a folder that lost some of its
//!   entries to a failure, what was moved is written down part by part.
//! - A merged folder is moved item by item, so what the merge brought goes
//!   back and what was in the target folder before, or came since, stays; a
//!   folder the target did not have is one item, with whatever is in it by
//!   then. A replaced file does not come back.
//! - Undo asks nothing and replaces nothing: an item whose old place is
//!   taken, or whose new place holds another item by now, stays where it
//!   is, and the job says so once the others are back.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::SystemTime;

use ext::{Capabilities, RemoveMode, TransferMode, UndoCommand, t};
use runtime::{JobCtx, JobRunner};
use tokio::sync::OwnedMutexGuard;
use types::{Entry, EntryId, EntryKind, Error, FailedStep, Location, Progress};
use vfs::{Failures, LeftOut, Mounts, Moved, Stop};

use crate::conflict::{self, Conflicts, Landing, Policy, name_of};
use crate::edit::{Batch, move_alone, move_one, native_target};
use crate::failed::{Failed, attempt};
use crate::place::{children, overlapping, refusal, remove_empty};
use crate::schedule::{self, Scheduler};
use crate::track::{Track, nothing, whole};

/// Moves a set of items forward, or what it moved back again.
pub(crate) struct MoveCommand {
    env: Env,
    label: String,
    /// The volumes both directions touch, told by the planned pairs.
    pairs: Arc<Vec<(Location, Location)>>,
}

/// What the jobs of one command work with.
#[derive(Clone)]
struct Env {
    mounts: Arc<Mounts>,
    conflicts: Arc<Conflicts>,
    scheduler: Arc<Scheduler>,
    track: Track<Log>,
}

/// What a move is still to do and what it did.
#[derive(Default)]
struct Log {
    /// What the next run forward does: the planned pairs at first, what
    /// the last undo took back afterwards.
    todo: VecDeque<Step>,
    /// What was done, in order; `None` once it is undone.
    done: Vec<Option<Done>>,
}

/// One thing a move does.
#[derive(Debug, Clone)]
enum Step {
    /// Moves an entry.
    Move { from: Location, to: Location },
    /// Removes a folder a merge emptied.
    Clear(Location),
}

/// One thing a move did.
#[derive(Debug, Clone)]
struct Done {
    step: Step,
    /// The moved entry as it was at its new place.
    seen: Option<Seen>,
}

/// Enough of an entry to know it again.
#[derive(Debug, Clone)]
struct Seen {
    id: EntryId,
    is_dir: bool,
    created: Option<SystemTime>,
    size: Option<u64>,
    modified: Option<SystemTime>,
}

impl Seen {
    fn of(entry: &Entry) -> Self {
        Self {
            id: entry.id,
            is_dir: entry.kind == EntryKind::Dir,
            created: entry.created,
            size: entry.size,
            modified: entry.modified,
        }
    }

    /// Whether `entry` is the same one. The id alone does not say so for a
    /// file: some providers make it from the path, and a file system gives a
    /// removed file's id to the next one. The creation time, which an edit
    /// leaves alone, or else size and time tell. Those also stand in where
    /// ids do not last, as on FAT.
    fn is(&self, entry: &Entry) -> bool {
        let now = Self::of(entry);
        let same_id = self.id == now.id && self.created == now.created;
        let same_content = self.size == now.size && self.modified == now.modified;
        self.is_dir == now.is_dir
            && if same_id {
                self.is_dir || self.created.is_some() || same_content
            } else {
                self.modified.is_some() && same_content
            }
    }
}

impl MoveCommand {
    /// A move of every pair; nothing runs before
    /// [`redo`](UndoCommand::redo).
    pub(crate) fn new(
        mounts: Arc<Mounts>,
        conflicts: Arc<Conflicts>,
        scheduler: Arc<Scheduler>,
        pairs: Vec<(Location, Location)>,
        label: String,
    ) -> Self {
        let todo = pairs
            .iter()
            .map(|(from, to)| Step::Move {
                from: from.clone(),
                to: to.clone(),
            })
            .collect();
        Self {
            env: Env {
                mounts,
                conflicts,
                scheduler,
                track: Track::new(Log {
                    todo,
                    done: Vec::new(),
                }),
            },
            label,
            pairs: Arc::new(pairs),
        }
    }

    /// Spawns `run` as a job named `name`, after its turn on the volumes
    /// and after this command's job before it.
    fn spawn<F, Fut>(&self, jobs: &JobRunner, name: String, run: F)
    where
        F: FnOnce(Mover) -> Fut + Send + 'static,
        Fut: Future<Output = Result<(), Error>> + Send,
    {
        let env = self.env.clone();
        let pairs = Arc::clone(&self.pairs);
        jobs.spawn_pausable(name.clone(), move |job| async move {
            let keys = schedule::volume_keys(&env.mounts, &pairs).await;
            let _lease = env.scheduler.acquire(&job, &name, keys).await;
            let turn = Arc::new(env.track.turn().await);
            run(Mover {
                at: At {
                    env,
                    job,
                    _turn: turn,
                },
                batch: Batch::default(),
                notes: Vec::new(),
                failures: Arc::new(Stop),
            })
            .await
        });
    }
}

impl UndoCommand for MoveCommand {
    fn undo(&self, jobs: &JobRunner) -> Result<(), Error> {
        if self.env.track.idle() && self.env.track.state().done.iter().all(Option::is_none) {
            return Err(nothing());
        }
        self.spawn(jobs, format!("Undo {}", self.label), Mover::back);
        Ok(())
    }

    fn redo(&self, jobs: &JobRunner) -> Result<(), Error> {
        if self.env.track.idle() {
            let log = self.env.track.state();
            if log.todo.is_empty() {
                // An undo that could take nothing back leaves the step done:
                // it goes back on the undo log as it is.
                return if log.done.iter().all(Option::is_none) {
                    Err(nothing())
                } else {
                    Ok(())
                };
            }
        }
        self.spawn(jobs, self.label.clone(), Mover::forward);
        Ok(())
    }

    fn label(&self) -> String {
        self.label.clone()
    }
}

/// What the record gets when an item has moved.
#[derive(Debug, Clone, Copy)]
enum Note {
    /// Moved forward.
    Did,
    /// The thing done in this slot was taken back.
    Undid(usize),
}

/// One running job's hold on the command.
#[derive(Clone)]
struct At {
    env: Env,
    job: JobCtx,
    /// Kept by everything that may outlast a cancelled job, so the next job
    /// of the command begins with the record complete.
    _turn: Arc<OwnedMutexGuard<()>>,
}

impl At {
    /// Writes down that `note` happened to what was `moved`.
    ///
    /// # Errors
    ///
    /// What ended the move of the item.
    async fn note(&self, note: Note, moved: Moved) -> Result<(), Error> {
        match note {
            Note::Did => {
                for (from, to) in moved.parts {
                    let seen = match self.env.mounts.resolve(&to) {
                        Ok(provider) => provider.stat(&to).await.ok().map(|e| Seen::of(&e)),
                        Err(_) => None,
                    };
                    self.did(Step::Move { from, to }, seen);
                }
            }
            Note::Undid(_) if moved.parts.is_empty() => {}
            Note::Undid(slot) => self.undid(slot),
        }
        moved.ended.map_or(Ok(()), Err)
    }

    fn undid(&self, slot: usize) {
        let mut log = self.env.track.state();
        if let Some(done) = log.done.get_mut(slot).and_then(Option::take) {
            log.todo.push_front(done.step);
        }
    }

    fn did(&self, step: Step, seen: Option<Seen>) {
        self.env.track.state().done.push(Some(Done { step, seen }));
    }

    /// Whether nothing is at `loc`.
    async fn is_free(&self, loc: &Location) -> Result<bool, Error> {
        match self.env.mounts.resolve(loc)?.stat(loc).await {
            Ok(_) => Ok(false),
            Err(Error::NotFound) => Ok(true),
            Err(e) => Err(e),
        }
    }

    async fn check(&self) -> Result<(), Error> {
        self.job.pause.wait().await;
        if self.job.cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        Ok(())
    }
}

/// Moves entries one after the other and writes each down once it is
/// moved, collecting those the provider moves by itself into one call per
/// target folder.
struct Mover {
    at: At,
    batch: Batch,
    /// What to write down for each item of `batch`.
    notes: Vec<Note>,
    /// What is to become of an item that fails. An undo asks nothing.
    failures: Arc<dyn Failures>,
}

impl Mover {
    /// Whether `from` to `to` cannot join the items that wait.
    fn must_flush(&self, from: &Location, to: &Location) -> bool {
        match native_target(&self.at.env.mounts, from, to) {
            Some((_, dir)) => !self.batch.takes(&dir),
            None => true,
        }
    }

    /// Moves `from` to `to`, a free place, now or with the items that wait.
    async fn queue(&mut self, from: Location, to: Location, note: Note) -> Result<(), Error> {
        if self.must_flush(&from, &to) {
            self.flush().await?;
        }
        if let Some((provider, dir)) = native_target(&self.at.env.mounts, &from, &to) {
            self.batch.push(provider, dir, from);
            self.notes.push(note);
            return Ok(());
        }
        self.alone(from, to, note, false).await
    }

    /// Moves `from` to `to` by itself, over what is there with `overwrite`.
    async fn alone(
        &self,
        from: Location,
        to: Location,
        note: Note,
        overwrite: bool,
    ) -> Result<(), Error> {
        let (at, failures) = (self.at.clone(), Arc::clone(&self.failures));
        whole(async move {
            let (mounts, job) = (&at.env.mounts, &at.job);
            let moved = move_one(mounts, job, &from, &to, overwrite, &*failures).await?;
            at.note(note, moved).await
        })
        .await
    }

    /// Moves the items that wait.
    async fn flush(&mut self) -> Result<(), Error> {
        let mut batch = std::mem::take(&mut self.batch);
        let notes = std::mem::take(&mut self.notes);
        if notes.is_empty() {
            return Ok(());
        }
        let (at, failures) = (self.at.clone(), Arc::clone(&self.failures));
        whole(async move {
            let mut moved = Vec::new();
            let (mounts, job, mode) = (&at.env.mounts, &at.job, TransferMode::Move);
            let mut result = batch.flush(mounts, job, mode, &*failures, &mut moved).await;
            for (n, moved) in moved {
                if let Some(note) = notes.get(n) {
                    let written = at.note(*note, moved).await;
                    result = result.and(written);
                }
            }
            result
        })
        .await
    }

    /// Moves `from` over what is at `to`, which goes for good once the new
    /// entry is in its place.
    async fn replace(&mut self, from: Location, to: Location) -> Result<(), Error> {
        self.flush().await?;
        let native = native_target(&self.at.env.mounts, &from, &to)
            .filter(|(provider, _)| !provider.capabilities(&to).contains(Capabilities::RENAME));
        let Some((provider, _)) = native else {
            return self.alone(from, to, Note::Did, true).await;
        };
        // An object store has no names to exchange: its own transfer
        // replaces an object, and only what is of another kind goes first.
        let (at, failures) = (self.at.clone(), Arc::clone(&self.failures));
        whole(async move {
            let (mounts, job) = (&at.env.mounts, &at.job);
            let is_dir = |entry: Entry| entry.kind == EntryKind::Dir;
            let clear = || async {
                if is_dir(provider.stat(&from).await?) != is_dir(provider.stat(&to).await?) {
                    provider.remove(&to, RemoveMode::Permanent).await?;
                }
                Ok(())
            };
            if attempt(&*failures, &from, clear).await?.is_none() {
                return Ok(());
            }
            let moved = move_alone(&*provider, mounts, job, &from, &to, &*failures).await?;
            at.note(Note::Did, moved).await
        })
        .await
    }

    /// Moves what is in the folder `from` into the folder `to`: an entry
    /// `to` does not have goes over as a whole, two folders merge in turn, a
    /// file replaces a file, and of a file and a folder the one that is
    /// there stays. `from` goes once it is empty.
    async fn merge(&mut self, from: Location, to: Location) -> Result<(), Error> {
        let mounts = Arc::clone(&self.at.env.mounts);
        let (src, dst) = (mounts.resolve(&from)?, mounts.resolve(&to)?);
        let failures = Arc::clone(&self.failures);
        let Some(entries) = attempt(&*failures, &from, || children(&*src, &from)).await? else {
            return Ok(());
        };
        for child in entries {
            self.at.check().await?;
            let source = Location::new(from.provider, child.path.clone());
            let target = vfs::relocate(&child.path, &from.path, &to.path);
            let target = Location::new(to.provider, target);
            let there = || async {
                match dst.stat(&target).await {
                    Ok(there) => Ok(Some(there.kind == EntryKind::Dir)),
                    Err(Error::NotFound) => Ok(None),
                    Err(e) => Err(e),
                }
            };
            let Some(existing) = attempt(&*failures, &source, there).await? else {
                continue;
            };
            match (child.kind == EntryKind::Dir, existing) {
                (_, None) => self.queue(source, target, Note::Did).await?,
                (true, Some(true)) => Box::pin(self.merge(source, target)).await?,
                (false, Some(false)) => self.replace(source, target).await?,
                _ => failures.left_out(&source, LeftOut::Mismatch)?,
            }
        }
        self.flush().await?;
        self.clear(from).await
    }

    /// Removes `dir` if a merge left it empty; something that came into it
    /// meanwhile keeps it.
    async fn clear(&mut self, dir: Location) -> Result<(), Error> {
        let at = self.at.clone();
        whole(async move {
            match remove_empty(&at.env.mounts, &dir, EntryKind::Dir).await {
                // An object store's folder goes with the last object in it.
                Ok(()) | Err(Error::NotFound) => at.did(Step::Clear(dir), None),
                Err(error) => tracing::debug!(%error, %dir, "the merged folder stays"),
            }
            Ok(())
        })
        .await
    }

    /// The job of the move, and of its redo: everything the log has to do,
    /// each item landed through the conflict policy.
    async fn forward(mut self) -> Result<(), Error> {
        let failed = Failed::new(&self.at.env.conflicts, &self.at.job, FailedStep::Move);
        self.failures = Arc::new(failed.clone());
        let todo = std::mem::take(&mut self.at.env.track.state().todo);
        let pairs: Vec<(Location, Location)> = todo
            .iter()
            .filter_map(|step| match step {
                Step::Move { from, to } => Some((from.clone(), to.clone())),
                Step::Clear(_) => None,
            })
            .collect();
        let at = self.at.clone();
        let total = pairs.len() as u64;
        // The names are compared with the destination before anything is
        // brought, so the first question knows how many conflicts there are.
        let mut policy = Policy::counted(conflict::count(&at.env.mounts, &pairs).await);
        let mut done = 0;
        for step in todo {
            at.check().await?;
            let (from, to) = match step {
                Step::Move { from, to } => (from, to),
                Step::Clear(dir) => {
                    self.flush().await?;
                    self.clear(dir).await?;
                    continue;
                }
            };
            at.job.progress.report(Progress::Items {
                done,
                total: Some(total),
            });
            done += 1;
            if self.batch.has_name(&to) {
                self.flush().await?;
            }
            let landing = match policy
                .land_or_ask(
                    &at.env.conflicts,
                    &at.job,
                    &at.env.mounts,
                    &from,
                    &to,
                    &failed,
                )
                .await
            {
                Ok(landing) => landing,
                Err(error) => {
                    // Cancel stops the operation; what was accepted before
                    // it is brought.
                    self.flush().await?;
                    return Err(error);
                }
            };
            let Landing::At { to, overwrite } = landing else {
                continue;
            };
            if overwrite {
                self.flush().await?;
                self.over(from, to).await?;
            } else {
                self.queue(from, to, Note::Did).await?;
            }
        }
        self.flush().await?;
        at.job.progress.report(Progress::Items {
            done: total,
            total: Some(total),
        });
        failed.finish()
    }

    /// Moves `from` over what is at `to`: two folders merge, and anything
    /// else is replaced.
    async fn over(&mut self, from: Location, to: Location) -> Result<(), Error> {
        let failures = Arc::clone(&self.failures);
        let both = attempt(&*failures, &from, || self.at.meets_folder(&from, &to)).await?;
        let Some(both_dirs) = both else {
            return Ok(());
        };
        if both_dirs {
            self.merge(from, to).await
        } else {
            self.replace(from, to).await
        }
    }

    /// The job of the undo: what the log says was done, last first.
    async fn back(mut self) -> Result<(), Error> {
        let at = self.at.clone();
        let done: Vec<(usize, Done)> = {
            let log = at.env.track.state();
            let slots = log.done.iter().enumerate().rev();
            slots
                .filter_map(|(slot, done)| Some((slot, done.clone()?)))
                .collect()
        };
        let total = done.len() as u64;
        let mut left = Left::default();
        for (n, (slot, done)) in done.into_iter().enumerate() {
            at.check().await?;
            at.job.progress.report(Progress::Items {
                done: n as u64,
                total: Some(total),
            });
            match done.step {
                Step::Clear(dir) => {
                    left.keep(self.flush().await)?;
                    let at = at.clone();
                    let restored = whole(async move {
                        restore_folder(&at.env.mounts, &dir).await?;
                        at.undid(slot);
                        Ok(())
                    });
                    left.keep(restored.await)?;
                }
                Step::Move { from, to } => {
                    if let Err(error) = at.can_go_back(&from, &to, done.seen.as_ref()).await {
                        left.keep(Err(error))?;
                        continue;
                    }
                    if self.must_flush(&to, &from) {
                        left.keep(self.flush().await)?;
                    }
                    left.keep(self.queue(to, from, Note::Undid(slot)).await)?;
                }
            }
        }
        left.keep(self.flush().await)?;
        at.job.progress.report(Progress::Items {
            done: total,
            total: Some(total),
        });
        left.finish()
    }
}

impl At {
    /// Whether `from` and `to` are both folders; an error when one is the
    /// other or lies in it.
    async fn meets_folder(&self, from: &Location, to: &Location) -> Result<bool, Error> {
        let mounts = &self.env.mounts;
        let source = mounts.resolve(from)?.stat(from).await?;
        if let Some(overlap) = vfs::overlap(mounts, from, &source, to, true).await? {
            return Err(overlapping(overlap.into(), from));
        }
        Ok(source.kind == EntryKind::Dir
            && matches!(mounts.resolve(to)?.stat(to).await, Ok(e) if e.kind == EntryKind::Dir))
    }

    /// Whether what was moved to `to` can go back to `from`: it is there
    /// still, it is what was moved, and nothing has its old place.
    async fn can_go_back(
        &self,
        from: &Location,
        to: &Location,
        seen: Option<&Seen>,
    ) -> Result<(), Error> {
        match self.env.mounts.resolve(to)?.stat(to).await {
            Ok(entry) if seen.is_none_or(|seen| seen.is(&entry)) => {}
            Ok(_) => return Err(refusal(t!("ops-undo-other-item", name = name_of(to)))),
            Err(Error::NotFound) => {
                return Err(refusal(t!("ops-undo-gone", name = name_of(to))));
            }
            Err(e) => return Err(e),
        }
        if self.is_free(from).await? {
            Ok(())
        } else {
            Err(refusal(t!("ops-undo-place-taken", name = name_of(from))))
        }
    }
}

/// Makes the folder a merge had emptied and removed again; one that is
/// there by now serves as well.
async fn restore_folder(mounts: &Mounts, dir: &Location) -> Result<(), Error> {
    let provider = mounts.resolve(dir)?;
    match provider.create_dir(dir).await {
        Ok(_) => Ok(()),
        Err(error) => match provider.stat(dir).await {
            Ok(entry) if entry.kind == EntryKind::Dir => Ok(()),
            _ => Err(error),
        },
    }
}

/// What an undo could not take back: the first reason and how many more.
#[derive(Default)]
struct Left {
    first: Option<Error>,
    more: u64,
}

impl Left {
    /// Keeps an error and goes on; only a cancelled job stops.
    fn keep(&mut self, result: Result<(), Error>) -> Result<(), Error> {
        match result {
            Err(Error::Cancelled) => return Err(Error::Cancelled),
            Err(_) if self.first.is_some() => self.more += 1,
            Err(error) => self.first = Some(error),
            Ok(()) => {}
        }
        Ok(())
    }

    fn finish(self) -> Result<(), Error> {
        match self.first {
            None => Ok(()),
            Some(first) if self.more == 0 => Err(first),
            Some(first) => Err(refusal(t!(
                "ops-undo-and-more",
                first = crate::said(&first),
                count = self.more
            ))),
        }
    }
}
