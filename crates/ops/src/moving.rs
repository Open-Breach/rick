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
//! - What goes to another disk is copied in groups ([`cross`]), since the
//!   sources wait until the copies are on the disk, and waiting for it may
//!   take as long for one item as for many.
//! - Undo asks nothing and replaces nothing: an item whose old place is
//!   taken, or whose new place holds another item by now, stays where it
//!   is, and the job says so once the others are back.
//! - An item that came back from another disk, and a folder that was made
//!   again, is a new one to the file system. [`Returned`] tells the undo of
//!   the step before that it is the item that step moved.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use ext::{Capabilities, RemoveMode, TransferMode, UndoCommand, t};
use runtime::{JobCtx, JobKind, JobRunner, JobTitle};
use tokio::sync::OwnedMutexGuard;
use types::{CancelToken, Entry, EntryId, EntryKind, Error, FailedStep, Location, Progress, VPath};
use vfs::{Arrived, Failures, LeftOut, Mounts, Moved, Stop};

use crate::conflict::{self, Conflicts, Landing, Policy, name_of};
use crate::edit::{Batch, move_alone, moved_whole, native_target, transfer};
use crate::failed::{Failed, attempt};
use crate::place::{children, local, overlapping, refusal, remove_empty, taken};
use crate::schedule::{self, Scheduler};
use crate::track::{Track, nothing, whole};

/// How many entries are copied to another disk before their sources go.
const GROUP: usize = 256;
/// How long they are copied for, at most, before no more join them.
const GROUP_TIME: Duration = Duration::from_secs(2);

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
    /// Removes a folder a merge emptied; once done, with the Unix mode the
    /// folder had, where it had one.
    Clear(Location, Option<u32>),
}

/// One thing a move did.
#[derive(Debug, Clone)]
struct Done {
    step: Step,
    /// The moved entry as it was at its new place.
    seen: Option<Seen>,
    /// The entry that was copied and removed, or the removed folder, as it
    /// was at its old place: what the undo puts there is another one.
    was: Option<Seen>,
}

/// Enough of an entry to know it again.
#[derive(Debug, Clone)]
pub(crate) struct Seen {
    id: EntryId,
    is_dir: bool,
    created: Option<SystemTime>,
    size: Option<u64>,
    modified: Option<SystemTime>,
    /// Where a link points.
    target: Option<VPath>,
}

impl Seen {
    pub(crate) fn of(entry: &Entry) -> Self {
        Self {
            id: entry.id,
            is_dir: entry.kind == EntryKind::Dir,
            created: entry.created,
            size: entry.size,
            modified: entry.modified,
            target: match &entry.kind {
                EntryKind::Symlink { target, .. } => Some(target.clone()),
                _ => None,
            },
        }
    }

    fn identity(&self) -> Identity {
        (self.id, self.created)
    }

    /// Whether `entry` is the same one. The id alone does not say so for a
    /// file: some providers make it from the path, and a file system gives a
    /// removed file's id to the next one. The creation time, which an edit
    /// leaves alone, or else size and time tell. Those also stand in where
    /// ids do not last, as on FAT. A link is where it points: a copy of one
    /// that came back from another disk has a time of its own.
    pub(crate) fn is(&self, entry: &Entry) -> bool {
        let now = Self::of(entry);
        if self.target.is_some() || now.target.is_some() {
            return self.target == now.target;
        }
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

/// What the undos of the application put back as a new entry, by what it was
/// before.
#[derive(Debug, Default)]
pub(crate) struct Returned(Mutex<HashMap<Identity, Seen>>);

/// The id and the creation time of an entry; file systems give the id of a
/// removed file to the next one.
type Identity = (EntryId, Option<SystemTime>);

impl Returned {
    fn put(&self, was: &Seen, now: Seen) {
        let (was, new) = (was.identity(), now.identity());
        let mut returned = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        // Where ids are made from paths it may be the old one again.
        returned.remove(&new);
        if was != new {
            returned.insert(was, now);
        }
    }

    /// What `seen` is by now, after every undo that put it back.
    fn now(&self, seen: &Seen) -> Option<Seen> {
        let returned = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let next = |seen: &Seen| returned.get(&seen.identity()).cloned();
        std::iter::successors(next(seen), next).last()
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
        let title = JobTitle::new(name.clone(), JobKind::Move);
        jobs.spawn_pausable(title, move |job| async move {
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
                waiting: Waiting::default(),
                stands: Progress::Items {
                    done: 0,
                    total: None,
                },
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
        self.spawn(
            jobs,
            t!("job-undo", step = self.label.as_str()),
            Mover::back,
        );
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
    /// Writes down that `note` happened to what was `moved`; `was` is the
    /// entry at its old place when it was copied from there and removed.
    ///
    /// # Errors
    ///
    /// What ended the move of the item.
    async fn note(&self, note: Note, moved: Moved, was: Option<&Entry>) -> Result<(), Error> {
        match note {
            Note::Did => {
                for (from, to) in moved.parts {
                    let seen = self.seen_at(&to).await;
                    let was = was.filter(|was| was.path == from.path).map(Seen::of);
                    self.did(Step::Move { from, to }, seen, was);
                }
            }
            Note::Undid(_) if moved.parts.is_empty() => {}
            Note::Undid(slot) => self.undid(slot, true).await,
        }
        moved.ended.map_or(Ok(()), Err)
    }

    /// Writes down that the thing done in `slot` was taken back, and with
    /// `put_back` what its entry is now.
    async fn undid(&self, slot: usize, put_back: bool) {
        let done = {
            let mut log = self.env.track.state();
            let done = log.done.get_mut(slot).and_then(Option::take);
            if let Some(done) = &done {
                log.todo.push_front(done.step.clone());
            }
            done
        };
        if let Some(Done {
            step,
            was: Some(was),
            ..
        }) = done.filter(|_| put_back)
        {
            let (Step::Move { from: place, .. } | Step::Clear(place, _)) = step;
            if let Some(now) = self.seen_at(&place).await {
                self.env.scheduler.returned.put(&was, now);
            }
        }
    }

    fn did(&self, step: Step, seen: Option<Seen>, was: Option<Seen>) {
        self.env
            .track
            .state()
            .done
            .push(Some(Done { step, seen, was }));
    }

    async fn seen_at(&self, loc: &Location) -> Option<Seen> {
        let provider = self.env.mounts.resolve(loc).ok()?;
        provider.stat(loc).await.ok().map(|entry| Seen::of(&entry))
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

/// One thing that waits its turn to be done with others.
enum Next {
    /// To copy an entry to another disk or provider, over what is there
    /// with `overwrite`, and to remove it from its source.
    Bring {
        from: Location,
        to: Location,
        overwrite: bool,
        note: Note,
        /// How far the job is when it comes to this one.
        stands: Progress,
    },
    /// To remove a folder a merge has emptied by then.
    Clear(Location),
}

/// What waits, in order.
#[derive(Default)]
struct Waiting {
    steps: Vec<Next>,
    /// The [`folded_path`]s the entries are going to have.
    places: HashSet<String>,
}

impl Waiting {
    /// Whether an entry that waits is `from`, lies in it or holds it: what
    /// is in the one is to be copied before or after the other has gone, not
    /// with both.
    fn brings_part_of(&self, from: &Location) -> bool {
        self.steps.iter().any(|step| match step {
            Next::Bring { from: waits, .. } => {
                waits.provider == from.provider
                    && (waits.path.is_inside(&from.path) || from.path.is_inside(&waits.path))
            }
            Next::Clear(_) => false,
        })
    }
}

/// The path of `loc` with upper and lower case taken for one, as they are
/// on some hosts.
fn folded_path(loc: &Location) -> String {
    loc.path.to_string_lossy().to_lowercase()
}

/// One thing of a group after everything in it was copied.
enum Copied {
    Arrived(Box<Arrived>, Note),
    Clear(Location),
}

/// Moves entries one after the other and writes each down once it is
/// moved, collecting those the provider moves by itself into one call per
/// target folder, and those that have to be copied into groups. Only one of
/// the two collections has something in it at a time.
struct Mover {
    at: At,
    batch: Batch,
    /// What to write down for each item of `batch`.
    notes: Vec<Note>,
    waiting: Waiting,
    /// How far the job is.
    stands: Progress,
    /// What is to become of an item that fails. An undo asks nothing.
    failures: Arc<dyn Failures>,
}

impl Mover {
    /// Whether `from` to `to` cannot join the items that wait.
    fn must_flush(&self, from: &Location, to: &Location) -> bool {
        match native_target(&self.at.env.mounts, from, to) {
            Some((_, dir)) => !self.waiting.steps.is_empty() || !self.batch.takes(&dir),
            None => self.must_flush_to_cross() || self.waiting.brings_part_of(from),
        }
    }

    /// The same for one that the provider does not move by itself.
    fn must_flush_to_cross(&self) -> bool {
        !self.notes.is_empty() || self.waiting.steps.len() >= GROUP
    }

    /// Whether an item that waits is going to be at `to`, around it or in
    /// it.
    fn has_place(&self, to: &Location) -> bool {
        let path = folded_path(to);
        let separators = ['/', '\\'];
        let places = &self.waiting.places;
        let mut around = path.match_indices(separators).map(|(end, _)| &path[..end]);
        let is_in = |place: &String| {
            let rest = place.strip_prefix(&path);
            rest.is_some_and(|rest| rest.starts_with(separators))
        };
        self.batch.has_name(to)
            || places.contains(&path)
            || around.any(|folder| places.contains(folder))
            || places.iter().any(is_in)
    }

    /// Says that the job has `done` of `total` items behind it, unless some
    /// that wait are not done yet: those say it themselves.
    fn stands(&mut self, done: u64, total: u64) {
        self.stands = Progress::Items {
            done,
            total: Some(total),
        };
        if self.waiting.steps.is_empty() {
            self.at.job.progress.report(self.stands.clone());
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
        self.cross(from, to, note, false).await
    }

    /// Moves `from` to `to`, over what is there with `overwrite`: at once
    /// where a rename does it, and otherwise with the items that wait to be
    /// copied.
    async fn cross(
        &mut self,
        from: Location,
        to: Location,
        note: Note,
        overwrite: bool,
    ) -> Result<(), Error> {
        let (at, failures) = (self.at.clone(), Arc::clone(&self.failures));
        let pair = (from.clone(), to.clone());
        let settled = whole(async move {
            let (from, to) = pair;
            let transfer = transfer(&at.env.mounts, &at.job, overwrite, &*failures);
            let rename = || async {
                let renamed = transfer.rename_entry(&from, &to).await;
                renamed.map_err(|e| taken(overlapping(e, &from), &to))
            };
            match attempt(&*failures, &from, rename).await? {
                Some(true) => at
                    .note(note, moved_whole(&from, to), None)
                    .await
                    .map(|()| true),
                Some(false) => Ok(false),
                None => Ok(true),
            }
        });
        if !settled.await? {
            self.waiting.places.insert(folded_path(&to));
            self.waiting.steps.push(Next::Bring {
                from,
                to,
                overwrite,
                note,
                stands: self.stands.clone(),
            });
        }
        Ok(())
    }

    /// Moves the items that wait.
    async fn flush(&mut self) -> Result<(), Error> {
        let first = self.flush_each().await.into_iter().next();
        first.map_or(Ok(()), Err)
    }

    /// Moves the items that wait, and returns every error of those that did
    /// not.
    async fn flush_each(&mut self) -> Vec<Error> {
        let mut errors = Vec::new();
        errors.extend(self.flush_batch().await.err());
        let steps = std::mem::take(&mut self.waiting).steps;
        if !steps.is_empty() {
            let (at, failures) = (self.at.clone(), Arc::clone(&self.failures));
            let crossed = whole(async move { Ok(cross(&at, &*failures, steps).await) });
            errors.extend(crossed.await.unwrap_or_else(|error| vec![error]));
        }
        errors
    }

    /// Hands the items of `batch` to their provider.
    async fn flush_batch(&mut self) -> Result<(), Error> {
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
                    let written = at.note(*note, moved, None).await;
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
        let native = native_target(&self.at.env.mounts, &from, &to)
            .filter(|(provider, _)| !provider.capabilities(&to).contains(Capabilities::RENAME));
        let Some((provider, _)) = native else {
            if self.must_flush_to_cross() {
                self.flush().await?;
            }
            return self.cross(from, to, Note::Did, true).await;
        };
        self.flush().await?;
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
            at.note(Note::Did, moved, None).await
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
            // Of two folders merged into one, both may bring it.
            if self.has_place(&target) {
                self.flush().await?;
            }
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
        self.clear(from).await
    }

    /// Removes `dir` if a merge has left it empty, once the items that wait
    /// are out of it.
    async fn clear(&mut self, dir: Location) -> Result<(), Error> {
        if !self.waiting.steps.is_empty() {
            self.waiting.steps.push(Next::Clear(dir));
            return Ok(());
        }
        self.flush().await?;
        let at = self.at.clone();
        whole(async move {
            at.clear(dir).await;
            Ok(())
        })
        .await
    }

    /// Where `from` lands on its way to `to`. What waits is brought first
    /// where that could change the answer, or where somebody is asked.
    async fn land(
        &mut self,
        policy: &mut Policy,
        failed: &Failed,
        from: &Location,
        to: &Location,
    ) -> Result<Landing, Error> {
        let at = self.at.clone();
        let (mounts, conflicts) = (&at.env.mounts, &at.env.conflicts);
        let waits = !self.waiting.steps.is_empty();
        if self.has_place(to) || waits && policy.asks() && !at.is_free(to).await.unwrap_or(false) {
            self.flush().await?;
        }
        loop {
            let landing = policy.land_or_ask(conflicts, &at.job, mounts, from, to, failed);
            let landing = match landing.await {
                Ok(landing) => landing,
                Err(error) => {
                    // Cancel stops the operation; what was accepted before
                    // it is brought.
                    self.flush().await?;
                    return Err(error);
                }
            };
            match &landing {
                // A numbered name that is free, but not for long.
                Landing::At { to: found, .. } if found != to && self.has_place(found) => {
                    policy.uncount();
                    self.flush().await?;
                }
                _ => return Ok(landing),
            }
        }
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
                Step::Clear(..) => None,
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
                Step::Clear(dir, _) => {
                    self.clear(dir).await?;
                    continue;
                }
            };
            self.stands(done, total);
            done += 1;
            let landing = self.land(&mut policy, &failed, &from, &to).await?;
            let Landing::At { to, overwrite } = landing else {
                continue;
            };
            if overwrite {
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
            self.stands(n as u64, total);
            match done.step {
                Step::Clear(dir, mode) => {
                    // Nothing that waits to be copied needs to be back.
                    left.keep(self.flush_batch().await)?;
                    let at = at.clone();
                    let restored = whole(async move {
                        let is_new = restore_folder(&at.env.mounts, &dir, mode).await?;
                        at.undid(slot, is_new).await;
                        Ok(())
                    });
                    left.keep(restored.await)?;
                }
                Step::Move { from, to } => {
                    // First, since two items may have had one new place.
                    if self.must_flush(&to, &from) {
                        left.keep_all(self.flush_each().await)?;
                    }
                    if let Err(error) = at.can_go_back(&from, &to, done.seen.as_ref()).await {
                        left.keep(Err(error))?;
                        continue;
                    }
                    left.keep(self.queue(to, from, Note::Undid(slot)).await)?;
                }
            }
        }
        left.keep_all(self.flush_each().await)?;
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

    /// Whether `entry` is what was `seen`, or what an undo has put in its
    /// place since.
    fn is_that(&self, seen: &Seen, entry: &Entry) -> bool {
        let returned = || self.env.scheduler.returned.now(seen);
        seen.is(entry) || returned().is_some_and(|now| now.is(entry))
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
            Ok(entry) if seen.is_none_or(|seen| self.is_that(seen, &entry)) => {}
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

/// Copies the entries of `steps` a group at a time; a group's sources go once
/// all of it is on the disk, and each entry is written down. Returns the
/// errors of the entries that did not move. After a cancel nothing more is
/// copied, and what has arrived is moved to its end.
async fn cross(at: &At, failures: &dyn Failures, steps: Vec<Next>) -> Vec<Error> {
    let mut errors = Vec::new();
    let mut group = Vec::new();
    let (mut entries, mut since) = (0, Instant::now());
    for step in steps {
        if group.is_empty() {
            (entries, since) = (0, Instant::now());
        }
        let copied = match at.check().await {
            Ok(()) => at.copy(failures, step).await,
            Err(error) => Err(error),
        };
        match copied {
            Ok(None) => {}
            Ok(Some(copied)) => {
                entries += match &copied {
                    Copied::Arrived(arrived, _) => arrived.entries(),
                    Copied::Clear(_) => 1,
                };
                group.push(copied);
            }
            Err(error) => errors.push(error),
        }
        let cancelled = errors.iter().any(is_cancelled);
        if cancelled || entries >= GROUP || since.elapsed() >= GROUP_TIME {
            at.settle(failures, std::mem::take(&mut group), &mut errors)
                .await;
            if errors.iter().any(is_cancelled) {
                return errors;
            }
        }
    }
    at.settle(failures, group, &mut errors).await;
    errors
}

fn is_cancelled(error: &Error) -> bool {
    matches!(error, Error::Cancelled)
}

impl At {
    /// Copies the entry of `step`; `None` when it was left out.
    async fn copy(&self, failures: &dyn Failures, step: Next) -> Result<Option<Copied>, Error> {
        let (from, to, overwrite, note) = match step {
            Next::Clear(dir) => return Ok(Some(Copied::Clear(dir))),
            Next::Bring {
                from,
                to,
                overwrite,
                note,
                stands,
            } => {
                self.job.progress.report(stands);
                (from, to, overwrite, note)
            }
        };
        let transfer = transfer(&self.env.mounts, &self.job, overwrite, failures);
        let bring = || async {
            let arrived = match note {
                Note::Did => transfer.bring(&from, &to).await,
                // Half an entry at its old place would be in the way of the
                // next undo.
                Note::Undid(_) => transfer.bring_whole(&from, &to).await,
            };
            arrived.map_err(|e| taken(overlapping(e, &from), &to))
        };
        let arrived = attempt(failures, &from, bring).await?;
        Ok(arrived.map(|arrived| Copied::Arrived(Box::new(arrived), note)))
    }

    /// Removes the sources of a group and the folders that are empty then,
    /// adding to `errors`. Once the job is cancelled nobody is asked any
    /// more, and only an entry as large as a group keeps its source; in an
    /// undo none does, since what is at the old place keeps the next undo
    /// from bringing it.
    async fn settle(
        &self,
        failures: &dyn Failures,
        mut group: Vec<Copied>,
        errors: &mut Vec<Error>,
    ) {
        let mut arrived: Vec<&mut Arrived> = group
            .iter_mut()
            .filter_map(|copied| match copied {
                Copied::Arrived(arrived, _) => Some(&mut **arrived),
                Copied::Clear(_) => None,
            })
            .collect();
        let ask = |errors: &[Error]| -> &dyn Failures {
            if errors.iter().any(is_cancelled) {
                &Stop
            } else {
                failures
            }
        };
        let (mounts, job) = (&self.env.mounts, &self.job);
        let waiting = transfer(mounts, job, false, ask(errors));
        let mut reached = waiting.reached_the_disk(&mut arrived).await.into_iter();
        for copied in group {
            let (arrived, note) = match copied {
                Copied::Arrived(arrived, note) => (arrived, note),
                Copied::Clear(dir) => {
                    self.clear(dir).await;
                    continue;
                }
            };
            match reached.next() {
                Some(Ok(true)) => {}
                Some(Err(error)) => {
                    errors.push(error);
                    continue;
                }
                _ => continue,
            }
            let mut last = transfer(mounts, job, false, ask(errors));
            let over = job.cancel.is_cancelled() || errors.iter().any(is_cancelled);
            let to_its_end = match note {
                Note::Did => over && arrived.entries() < GROUP,
                Note::Undid(_) => true,
            };
            if to_its_end {
                last.cancel = CancelToken::new();
            }
            let was = arrived.source().cloned();
            let moved = last.let_go(*arrived).await;
            errors.extend(self.note(note, moved, was.as_ref()).await.err());
        }
    }

    /// Removes `dir` if a merge left it empty; something that came into it
    /// meanwhile keeps it.
    async fn clear(&self, dir: Location) {
        let mode = match local(&self.env.mounts, &dir) {
            Some(path) => runtime::handle()
                .spawn_blocking(move || platform::fs::unix_mode(&path).ok().flatten())
                .await
                .unwrap_or_default(),
            None => None,
        };
        let was = self.seen_at(&dir).await;
        match remove_empty(&self.env.mounts, &dir, EntryKind::Dir).await {
            // An object store's folder goes with the last object in it.
            Ok(()) | Err(Error::NotFound) => self.did(Step::Clear(dir, mode), None, was),
            Err(error) => tracing::debug!(%error, %dir, "the merged folder stays"),
        }
    }
}

/// Makes the folder a merge had emptied and removed again, as open to others
/// as it was; `false` when one is there by now, which serves as well.
async fn restore_folder(mounts: &Mounts, dir: &Location, mode: Option<u32>) -> Result<bool, Error> {
    let provider = mounts.resolve(dir)?;
    match provider.create_dir(dir).await {
        Ok(_) => {
            if let (Some(mode), Some(path)) = (mode, provider.local_path(dir)) {
                let set = move || platform::fs::set_unix_mode(&path, mode);
                let set = runtime::handle().spawn_blocking(set).await;
                if !matches!(set, Ok(Ok(()))) {
                    tracing::warn!(?set, %dir, "the folder has other permissions than before");
                }
            }
            Ok(true)
        }
        Err(error) => match provider.stat(dir).await {
            Ok(entry) if entry.kind == EntryKind::Dir => Ok(false),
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

    fn keep_all(&mut self, errors: Vec<Error>) -> Result<(), Error> {
        errors
            .into_iter()
            .try_for_each(|error| self.keep(Err(error)))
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

#[cfg(test)]
mod tests {
    use super::*;

    /// What came back from another disk is a new entry with a new time. A
    /// link in a folder is known by where it points, whichever step of a
    /// move had it.
    #[test]
    fn a_link_that_was_made_again_is_the_same_link() {
        let link = |target: &str, time: u64| Entry {
            id: EntryId::new(types::ProviderId("local"), u128::from(time)),
            name: "link".into(),
            path: VPath::from("/link"),
            kind: EntryKind::Symlink {
                target: VPath::from(target),
                broken: false,
            },
            size: None,
            created: None,
            modified: Some(SystemTime::UNIX_EPOCH + Duration::from_secs(time)),
            accessed: None,
            attrs: types::Attrs::default(),
            mime: None,
        };
        let seen = Seen::of(&link("a.txt", 1));
        assert!(seen.is(&link("a.txt", 2)));
        assert!(!seen.is(&link("b.txt", 1)));
    }
}
