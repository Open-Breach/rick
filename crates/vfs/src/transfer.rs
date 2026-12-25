//! Copying and moving one entry with everything in it.
//!
//! An item that fails does not end the transfer: [`Failures`] says whether
//! to try it again or to go on without it. A move removes from its source
//! only what has arrived, and is still what was copied.
//!
//! What the new entry replaces is given up last. A provider's own copy and
//! `open_write` put a file in another's place when it is complete; a folder
//! that takes a file's place, a file that takes a folder's, and a link are
//! made under a hidden name beside the target and change places with it.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ext::{
    Capabilities, CopyOptions, Depth, LinkKind, ListOptions, Provider, RemoveMode, WriteOptions,
    async_trait, platform,
};
use futures::StreamExt;
use runtime::{PauseGate, ProgressSink};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use types::{CancelToken, Entry, EntryKind, Error, Location, Progress, VPath};

use crate::{Mounts, overlap};

/// Bytes moved per read when streaming between providers.
const BUFFER: usize = 1 << 20;

/// A disk of this machine that is held open.
type Disk = Arc<std::fs::File>;

/// What to do about an item that failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// Try it again.
    Retry,
    /// Go on without it.
    Skip,
}

/// Why an item is left out without anybody being asked: trying again would
/// not change it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeftOut {
    /// It is a socket, a pipe or a device, which has no content to copy.
    Special,
    /// Its folder is merged into one that has a folder of its name where it
    /// is a file, or the reverse.
    Mismatch,
    /// Nothing is missing: the entry that was replaced could not be removed
    /// and still is where the location says, under a hidden name.
    OldKept,
    /// It came into the source, or was changed there, while the source was
    /// copied to be moved; it stays in the source as it is.
    Changed,
    /// It was copied to be moved, and the copy is no longer there or no
    /// longer whole; it stays in the source.
    CopyGone,
}

/// Decides about the items of a [`Transfer`] that cannot be brought.
#[async_trait]
pub trait Failures: Send + Sync {
    /// `item`, an entry of the source, could not be listed, copied or, in a
    /// move, removed after it was copied. The error is never
    /// `Error::Cancelled`.
    ///
    /// # Errors
    ///
    /// The error the transfer ends with, for one that is to end here.
    async fn failed(&self, item: &Location, error: Error) -> Result<Verdict, Error>;

    /// `item` is left out, and `why`.
    ///
    /// # Errors
    ///
    /// As for [`failed`](Self::failed).
    fn left_out(&self, item: &Location, why: LeftOut) -> Result<(), Error>;
}

/// Ends the transfer at the first item that cannot be brought.
#[derive(Debug, Clone, Copy)]
pub struct Stop;

#[async_trait]
impl Failures for Stop {
    async fn failed(&self, _item: &Location, error: Error) -> Result<Verdict, Error> {
        Err(error)
    }

    fn left_out(&self, _item: &Location, why: LeftOut) -> Result<(), Error> {
        match why {
            LeftOut::Special => Err(Error::Unsupported("cannot copy a special file")),
            LeftOut::Mismatch => Err(Error::Io(std::io::ErrorKind::AlreadyExists.into())),
            LeftOut::OldKept => Ok(()),
            LeftOut::Changed => Err(Error::Io(std::io::Error::other(
                "something was added or changed while it was moved",
            ))),
            LeftOut::CopyGone => Err(Error::Io(std::io::Error::other(
                "its copy was removed before the move was done",
            ))),
        }
    }
}

/// How entries are copied and moved: between which providers, with which
/// options, and what the job that does it hears and says meanwhile.
pub struct Transfer<'a> {
    /// The providers.
    pub mounts: &'a Mounts,
    /// Whether what has the target's name is replaced: a file by a file, a
    /// folder by a file and the reverse, while two folders merge.
    pub opts: CopyOptions,
    /// Bytes over the whole of the entry.
    pub progress: ProgressSink,
    /// Ends the transfer within one buffer, leaving what was brought so far
    /// and what was to be replaced next.
    pub cancel: CancelToken,
    /// Holds the transfer before the next folder, file or streamed buffer.
    pub pause: &'a PauseGate,
    /// Who decides about an item that fails.
    pub failures: &'a dyn Failures,
}

impl std::fmt::Debug for Transfer<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Transfer")
            .field("opts", &self.opts)
            .finish_non_exhaustive()
    }
}

/// The two ends of a transfer.
struct Ends {
    src: Arc<dyn Provider>,
    dst: Arc<dyn Provider>,
}

impl Ends {
    fn of(mounts: &Mounts, from: &Location, to: &Location) -> Result<Self, Error> {
        Ok(Self {
            src: mounts.resolve(from)?,
            dst: mounts.resolve(to)?,
        })
    }

    fn are_one(&self) -> bool {
        Arc::ptr_eq(&self.src, &self.dst) || self.src.id() == self.dst.id()
    }

    /// The paths of both entries, where both are files of this machine.
    fn local(&self, source: &Location, target: &Location) -> Option<(PathBuf, PathBuf)> {
        Some((self.src.local_path(source)?, self.dst.local_path(target)?))
    }
}

/// What a move did.
#[derive(Debug, Default)]
pub struct Moved {
    /// Each entry with where it was and where it is: what was to be moved,
    /// or the parts of a folder of which something had to stay behind.
    pub parts: Vec<(Location, Location)>,
    /// The error that ended the move after everything was copied, with only
    /// `parts` removed from the source.
    pub ended: Option<Error>,
}

/// What a move has copied in full; its source is still to go
/// ([`Transfer::let_go`]).
pub struct Arrived {
    src: Arc<dyn Provider>,
    dst: Arc<dyn Provider>,
    from: Location,
    to: Location,
    /// How often a disk had lost something when the copy began.
    lost: u64,
    /// The entry itself was left out: there is no copy.
    left_out: bool,
    /// Where the copy is, if on a disk of this machine.
    on_disk: Option<PathBuf>,
    /// That disk, open since before the copy began.
    disk: Option<Disk>,
    copied: Copied,
}

impl Arrived {
    /// How many files, links and folders were copied.
    #[must_use]
    pub fn entries(&self) -> usize {
        self.copied.plan.items().count()
    }

    /// The entry as it was in the source; `None` when it was left out.
    #[must_use]
    pub fn source(&self) -> Option<&Entry> {
        self.copied.plan.items().next().map(|item| &item.entry)
    }

    /// Whether `there`, at the place of the copy of `planned`, can be that
    /// copy. Only between files of this machine does the size tell, and only
    /// that something is missing: what was written to since is still there.
    fn is_copy(&self, planned: &Entry, there: &Entry) -> bool {
        let local = self.on_disk.is_some() && self.src.local_path(&self.from).is_some();
        let sizes = planned.size.zip(there.size).filter(|_| local);
        is_dir(planned) == is_dir(there)
            && (planned.kind != EntryKind::File || sizes.is_none_or(|(all, now)| now >= all))
    }

    /// Where the copy of the entry at `path` of the source is.
    fn place_of(&self, path: &VPath) -> Location {
        let place = relocate(path, &self.from.path, &self.to.path);
        Location::new(self.to.provider, place)
    }

    /// Whether the copy of the file or link `planned` is still there.
    async fn has_copy(&self, planned: &Entry, copies: &mut Copies) -> Result<bool, Error> {
        let place = self.place_of(&planned.path);
        // A disk of this machine answers at once for each.
        if self.on_disk.is_none() {
            let folder = folder_of(&*self.dst, &place);
            if let Some(there) = copies.list(&*self.dst, folder, &place).await {
                return Ok(self.is_copy(planned, there));
            }
        }
        match at(&*self.dst, &place).await {
            Ok(there) => Ok(there.is_some_and(|there| self.is_copy(planned, &there))),
            // A file is where its folder was.
            Err(Error::Io(e)) if e.kind() == std::io::ErrorKind::NotADirectory => Ok(false),
            Err(error) => Err(error),
        }
    }

    /// Why the file or link `planned`, which is `now` what the source has at
    /// its place, is to stay there; `None` when it may go.
    async fn stays(
        &self,
        planned: Option<&Entry>,
        now: impl Future<Output = Result<Entry, Error>>,
        copies: &mut Copies,
    ) -> Result<Option<LeftOut>, Error> {
        let Some(planned) = planned else {
            return Ok(Some(LeftOut::Changed));
        };
        let has_copy = self.has_copy(planned, copies).await?;
        // Last, since that is what somebody works with.
        Ok(match now.await? {
            now if !is_unchanged(planned, &now) => Some(LeftOut::Changed),
            _ if !has_copy => Some(LeftOut::CopyGone),
            _ => None,
        })
    }
}

/// The copies in one folder of a provider that is asked over a network, or
/// may be: one question for all of them, asked again when the answer is old.
#[derive(Default)]
struct Copies {
    folder: Option<(VPath, Instant)>,
    listed: HashMap<VPath, Entry>,
}

impl Copies {
    /// The entry at `place`, as far as its `folder` can be listed.
    async fn list(
        &mut self,
        dst: &dyn Provider,
        folder: VPath,
        place: &Location,
    ) -> Option<&Entry> {
        const FRESH: Duration = Duration::from_secs(1);
        let is_fresh = |(dir, at): &(VPath, Instant)| *dir == folder && at.elapsed() < FRESH;
        if !self.folder.as_ref().is_some_and(is_fresh) {
            let dir = Location::new(place.provider, folder.clone());
            let listed = list(dst, &dir, CancelToken::new())
                .await
                .unwrap_or_default();
            self.listed = listed.into_iter().map(|e| (e.path.clone(), e)).collect();
            self.folder = Some((folder, Instant::now()));
        }
        self.listed.get(&place.path)
    }
}

impl std::fmt::Debug for Arrived {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Arrived")
            .field("from", &self.from)
            .field("to", &self.to)
            .finish_non_exhaustive()
    }
}

/// What a copy did: everything it planned, but for what was left out.
struct Copied {
    plan: Plan,
    left: Left,
}

/// The entries of the source that were left out, each with the folder it is
/// in.
#[derive(Default)]
struct Left(HashMap<VPath, Option<VPath>>);

impl Left {
    fn add(&mut self, item: &Item) {
        self.0.insert(item.entry.path.clone(), item.parent.clone());
    }

    fn has(&self, path: &VPath) -> bool {
        self.0.contains_key(path)
    }
}

impl Transfer<'_> {
    /// Copies an entry, recursively for directories, into `to`.
    ///
    /// Within one provider every file goes through the provider's own
    /// `copy`, which uses the native fast path. Across providers bytes are
    /// streamed through `open_read` and `open_write`. A folder made on the
    /// local file system from another one there gets that one's metadata
    /// once its contents are in.
    ///
    /// # Errors
    ///
    /// `Error::Cancelled` when cancelled; an I/O error holding an
    /// [`Overlap`](crate::Overlap), with nothing changed, when the target is
    /// the source, lies in it or holds it; the provider's error when the
    /// entry itself cannot be examined, or when it cannot take the place of
    /// what is there; what [`Failures`] answers with. A target that exists
    /// is an `AlreadyExists` I/O error unless `opts.overwrite` is set.
    pub async fn copy(&self, from: &Location, to: &Location) -> Result<(), Error> {
        let ends = Ends::of(self.mounts, from, to)?;
        let root = ends.src.stat(from).await?;
        self.refuse_overlap(from, &root, to).await?;
        self.copy_entry(&ends, from, &root, to).await.map(drop)
    }

    /// Moves an entry into `to` and returns what was moved.
    ///
    /// Within one provider this is a rename; when the rename crosses
    /// devices, or the providers differ, it is a [`copy`](Self::copy) after
    /// which the source is removed for good, once the copy has reached the
    /// disk. A part of the source that was left out stays where it is, with
    /// the folders it is in, and so does what came into the source or was
    /// changed there since the copy began, and that whose copy has gone.
    ///
    /// # Errors
    ///
    /// As for [`copy`](Self::copy); a failed copy leaves the source.
    pub async fn move_entry(&self, from: &Location, to: &Location) -> Result<Moved, Error> {
        if self.rename_entry(from, to).await? {
            return Ok(Moved {
                parts: vec![(from.clone(), to.clone())],
                ended: None,
            });
        }
        let mut arrived = self.bring(from, to).await?;
        self.check()?;
        match self.reached_the_disk(&mut [&mut arrived]).await.pop() {
            Some(Err(error)) => Err(error),
            Some(Ok(false)) => Ok(Moved::default()),
            _ => Ok(self.let_go(arrived).await),
        }
    }

    /// The first step of a [`move_entry`](Self::move_entry) for somebody who
    /// moves many: renames the entry, or answers `false` when it has to be
    /// copied. Then follow [`bring`](Self::bring) for each,
    /// [`reached_the_disk`](Self::reached_the_disk) once for many of them,
    /// which may take as long for one, and [`let_go`](Self::let_go) for each.
    ///
    /// # Errors
    ///
    /// As for [`copy`](Self::copy).
    pub async fn rename_entry(&self, from: &Location, to: &Location) -> Result<bool, Error> {
        if from.provider != to.provider {
            return Ok(false);
        }
        let provider = self.mounts.resolve(from)?;
        let root = provider.stat(from).await?;
        self.refuse_overlap(from, &root, to).await?;
        self.rename(&*provider, from, &root, to).await
    }

    /// Copies an entry that is to be moved into `to`.
    ///
    /// # Errors
    ///
    /// As for [`copy`](Self::copy).
    pub async fn bring(&self, from: &Location, to: &Location) -> Result<Arrived, Error> {
        let lost = self.mounts.lost();
        let ends = Ends::of(self.mounts, from, to)?;
        let root = ends.src.stat(from).await?;
        self.refuse_overlap(from, &root, to).await?;
        let disk = self.open_disk(&*ends.dst, to).await;
        let copied = self.copy_entry(&ends, from, &root, to).await?;
        let left_out = copied.left.has(&root.path);
        Ok(Arrived {
            lost,
            left_out,
            on_disk: ends.dst.local_path(to).filter(|_| !left_out),
            disk,
            src: ends.src,
            dst: ends.dst,
            from: from.clone(),
            to: to.clone(),
            copied,
        })
    }

    /// [`bring`](Self::bring) to a free place, with nothing left there when
    /// it is cut short: a folder gets its name once it is complete, where the
    /// provider can rename it, as every file does.
    ///
    /// # Errors
    ///
    /// As for [`copy`](Self::copy).
    pub async fn bring_whole(&self, from: &Location, to: &Location) -> Result<Arrived, Error> {
        let ends = Ends::of(self.mounts, from, to)?;
        let dst = &*ends.dst;
        let folder = is_dir(&ends.src.stat(from).await?);
        if !folder || !dst.capabilities(to).contains(Capabilities::RENAME) {
            return self.bring(from, to).await;
        }
        let staged = hidden(dst, to, "part");
        let result = async {
            let mut arrived = self.bring(from, &staged).await?;
            if !arrived.left_out {
                dst.rename(&staged, to).await?;
                arrived.on_disk = dst.local_path(to);
                arrived.to = to.clone();
            }
            Ok(arrived)
        }
        .await;
        if result.is_err() {
            discard(dst, &staged).await;
        }
        result
    }

    /// Waits for the copies to reach the disk, for all of them at once. For
    /// each `false` when it did not and its source is to stay. What is to be
    /// tried again is copied again: a disk says once that it lost something,
    /// and that it says nothing the second time proves nothing. Nobody is
    /// asked about another one once the answer was to cancel.
    pub async fn reached_the_disk(&self, arrived: &mut [&mut Arrived]) -> Vec<Result<bool, Error>> {
        let mut reached: Vec<Result<bool, Error>> = arrived.iter().map(|_| Ok(true)).collect();
        let mut waiting: Vec<usize> = (0..arrived.len()).collect();
        while !waiting.is_empty() {
            let missing = self.not_on_disk(arrived, &waiting).await;
            for n in waiting.drain(..) {
                reached[n] = Ok(!missing.iter().any(|(failed, _)| *failed == n));
            }
            for (n, mut error) in missing {
                loop {
                    match self.failed(&arrived[n].from, error).await {
                        Ok(Verdict::Retry) => {}
                        Ok(Verdict::Skip) => break,
                        Err(error) => {
                            let cancelled = matches!(error, Error::Cancelled);
                            reached[n] = Err(error);
                            if cancelled {
                                return reached;
                            }
                            break;
                        }
                    }
                    match self.bring_again(arrived[n]).await {
                        Ok(()) => {
                            waiting.push(n);
                            break;
                        }
                        Err(again) => error = again,
                    }
                }
            }
        }
        reached
    }

    /// Waits for the copies `waiting` of `arrived` to reach the disk; those
    /// that did not, each with its error.
    async fn not_on_disk(
        &self,
        arrived: &[&mut Arrived],
        waiting: &[usize],
    ) -> Vec<(usize, Error)> {
        let on_disk = |n: &usize| Some((*n, arrived[*n].on_disk.clone()?));
        let (on_disk, paths): (Vec<usize>, Vec<PathBuf>) =
            waiting.iter().filter_map(on_disk).unzip();
        if paths.is_empty() {
            return Vec::new();
        }
        let disks: Vec<_> = on_disk
            .iter()
            .filter_map(|n| arrived[*n].disk.clone())
            .collect();
        let done = blocking(move || Ok(platform::fs::sync_trees(&paths, &disks))).await;
        let mut done = done.unwrap_or_default().into_iter();
        let lost = self.mounts.lost();
        let other = |why| Error::Io(std::io::Error::other(why));
        let missing = on_disk.into_iter().filter_map(|n| {
            let error = match done.next() {
                Some(Ok(())) if arrived[n].lost == lost => return None,
                Some(Ok(())) => other("the disk lost something meanwhile"),
                Some(Err(error)) => self.mounts.note_lost(Error::from_io(error)),
                None => other("the disk was not waited for"),
            };
            Some((n, error))
        });
        missing.collect()
    }

    /// The disk `loc` is going to be on, where that is one of this machine's:
    /// opened before anything is written there, for [`sync`](Self::sync).
    async fn open_disk(&self, provider: &dyn Provider, loc: &Location) -> Option<Disk> {
        let path = provider.local_path(loc)?;
        let opened = blocking(move || Ok(platform::fs::open_disk(&path))).await;
        let (id, disk) = opened.ok().flatten()?;
        Some(self.mounts.share_disk(id, disk))
    }

    /// Waits for what is at `loc` to reach the `disk`, where that is one of
    /// this machine's; another provider has it when it says so.
    async fn sync(
        &self,
        provider: &dyn Provider,
        loc: &Location,
        disk: Option<Disk>,
    ) -> Result<(), Error> {
        let Some(path) = provider.local_path(loc) else {
            return Ok(());
        };
        let synced = blocking(move || platform::fs::sync_tree(&path, disk.as_slice())).await;
        synced.map_err(|error| self.mounts.note_lost(error))
    }

    /// Copies an entry once more, over its copy if that is still there.
    async fn bring_again(&self, arrived: &mut Arrived) -> Result<(), Error> {
        let there = at(&*arrived.dst, &arrived.to).await?;
        let root = arrived.copied.plan.items().next();
        let overwrite = there
            .zip(root)
            .is_some_and(|(there, root)| arrived.is_copy(&root.entry, &there));
        let again = Transfer {
            mounts: self.mounts,
            opts: CopyOptions { overwrite },
            progress: self.progress.clone(),
            cancel: self.cancel.clone(),
            pause: self.pause,
            failures: self.failures,
        };
        *arrived = again.bring(&arrived.from, &arrived.to).await?;
        Ok(())
    }

    /// Removes the source of what [`bring`](Self::bring) has copied and
    /// [has reached the disk](Self::reached_the_disk), and returns what was
    /// moved. When cancelled it says so with [`Moved::ended`].
    pub async fn let_go(&self, mut arrived: Arrived) -> Moved {
        if arrived.left_out {
            return Moved::default();
        }
        let left = std::mem::take(&mut arrived.copied.left);
        let src = &*arrived.src;
        let one_by_one = src.local_path(&arrived.from).is_some()
            && src
                .capabilities(&arrived.from)
                .contains(Capabilities::WRITE);
        let mut gone = HashSet::new();
        let ended = if one_by_one {
            self.clear_files(&arrived, left, &mut gone).await.err()
        } else {
            self.clear_parts(&arrived, left, &mut gone).await.err()
        };
        let pair = |part: &VPath| {
            let source = Location::new(arrived.from.provider, part.clone());
            (source, arrived.place_of(part))
        };
        let gone = arrived.copied.plan.outermost(&gone);
        Moved {
            parts: gone.map(pair).collect(),
            ended,
        }
    }

    /// Removes from a source on this machine what was copied and still is what
    /// was planned, if its copy is there still, and puts the paths of what has
    /// gone into `gone`. Every folder is listed again for this, its files are
    /// removed one by one, and the folder itself only when it is empty.
    async fn clear_files(
        &self,
        arrived: &Arrived,
        mut left: Left,
        gone: &mut HashSet<VPath>,
    ) -> Result<(), Error> {
        let (src, plan) = (&*arrived.src, &arrived.copied.plan);
        let at = |path: &VPath| Location::new(arrived.from.provider, path.clone());
        let (dirs, files) = (plan.dirs_by_path(), plan.files_by_path());
        // What is moved is a file, which no folder of the plan holds.
        if let Some(alone) = plan.files.iter().find(|file| file.parent.is_none()) {
            let path = &alone.entry.path;
            if self
                .clear_file(arrived, path, Some(&alone.entry), &mut Copies::default())
                .await?
            {
                gone.insert(path.clone());
            }
        }
        // Inner folders come first.
        for dir in plan.dirs.iter().rev() {
            let place = at(&dir.entry.path);
            if left.has(&place.path) {
                continue;
            }
            let now = loop {
                self.pause.wait().await;
                self.check()?;
                match list(src, &place, self.cancel.clone()).await {
                    Ok(now) => break Some(now),
                    Err(Error::NotFound) => break Some(Vec::new()),
                    Err(error) => match self.failed(&place, error).await? {
                        Verdict::Retry => {}
                        Verdict::Skip => break None,
                    },
                }
            };
            let Some(now) = now else {
                left.add(dir);
                continue;
            };
            let (mut copies, mut empty) = (Copies::default(), true);
            for entry in now {
                if is_dir(&entry) && dirs.contains_key(&entry.path) || left.has(&entry.path) {
                    // It has its reason to be there still.
                    empty = false;
                    continue;
                }
                let planned = files.get(&entry.path).map(|file| &file.entry);
                if self
                    .clear_file(arrived, &entry.path, planned, &mut copies)
                    .await?
                {
                    gone.insert(entry.path);
                } else {
                    empty = false;
                }
            }
            if empty && self.clear_folder(src, &place).await? {
                gone.insert(place.path);
            }
        }
        Ok(())
    }

    /// Removes the file or link at `path` of the source for good; `false`
    /// when it stays. It and its copy are looked at right before, and again
    /// after every pause and every question: what somebody saves meanwhile is
    /// nowhere else.
    async fn clear_file(
        &self,
        arrived: &Arrived,
        path: &VPath,
        planned: Option<&Entry>,
        copies: &mut Copies,
    ) -> Result<bool, Error> {
        let (src, source) = (
            &*arrived.src,
            Location::new(arrived.from.provider, path.clone()),
        );
        loop {
            self.pause.wait().await;
            self.check()?;
            let removed = match arrived.stays(planned, src.stat(&source), copies).await {
                Ok(None) => src.remove(&source, RemoveMode::Permanent).await,
                Ok(Some(why)) => {
                    self.failures.left_out(&source, why)?;
                    return Ok(false);
                }
                Err(error) => Err(error),
            };
            match removed {
                Ok(()) | Err(Error::NotFound) => return Ok(true),
                Err(error) => {
                    let verdict = self.failed(&source, error).await?;
                    *copies = Copies::default();
                    if verdict == Verdict::Skip {
                        return Ok(false);
                    }
                }
            }
        }
    }

    /// Removes the folder `dir` of this machine if nothing is in it any more;
    /// `false` when it stays.
    async fn clear_folder(&self, src: &dyn Provider, dir: &Location) -> Result<bool, Error> {
        let Some(path) = src.local_path(dir) else {
            return Ok(false);
        };
        loop {
            self.pause.wait().await;
            self.check()?;
            let path = path.clone();
            match blocking(move || platform::fs::remove_empty_dir(&path)).await {
                Ok(()) | Err(Error::NotFound) => return Ok(true),
                Err(Error::Io(e)) if e.kind() == std::io::ErrorKind::DirectoryNotEmpty => {
                    self.failures.left_out(dir, LeftOut::Changed)?;
                    return Ok(false);
                }
                Err(error) => {
                    if self.failed(dir, error).await? == Verdict::Skip {
                        return Ok(false);
                    }
                }
            }
        }
    }

    /// Does what [`clear_files`](Self::clear_files) does at another provider,
    /// which is told to remove whole folders: inside one it may be unable to
    /// remove anything (the trash) or slow at it (an archive is written anew
    /// each time). Everything in a part is looked at right before it goes.
    async fn clear_parts(
        &self,
        arrived: &Arrived,
        mut left: Left,
        gone: &mut HashSet<VPath>,
    ) -> Result<(), Error> {
        let (src, plan) = (&*arrived.src, &arrived.copied.plan);
        let at = |path: &VPath| Location::new(arrived.from.provider, path.clone());
        let known = (plan.dirs_by_path(), plan.files_by_path());
        let mut over: HashSet<VPath> = HashSet::new();
        let mut parts = plan.parts(&left);
        while let Some(part) = parts.pop_front() {
            self.pause.wait().await;
            self.check()?;
            let stay: Vec<Place> = match self.look_through(arrived, &part, &known).await {
                Ok(stay) => {
                    for (item, why) in &stay {
                        self.failures.left_out(&at(&item.path), *why)?;
                    }
                    stay.into_iter().map(|(item, _)| item).collect()
                }
                Err((item, error)) => match self.failed(&at(&item.path), error).await? {
                    Verdict::Retry => {
                        parts.push_front(part);
                        continue;
                    }
                    Verdict::Skip => vec![item],
                },
            };
            if !stay.is_empty() {
                // The part is now what is around them.
                left.0
                    .extend(stay.into_iter().map(|item| (item.path, item.parent)));
                parts = plan.parts(&left);
                parts.retain(|part| !over.contains(part));
                continue;
            }
            match src.remove(&at(&part), RemoveMode::Permanent).await {
                Ok(()) | Err(Error::NotFound) => {
                    gone.insert(part.clone());
                }
                Err(error) => {
                    plan.missing(src, &at(&part), gone).await;
                    if self.failed(&at(&part), error).await? == Verdict::Retry {
                        parts.push_front(part);
                        continue;
                    }
                }
            }
            over.insert(part);
        }
        Ok(())
    }

    /// Finds what is in `part` of the source and is to stay, or the first item
    /// that cannot be looked at.
    async fn look_through(
        &self,
        arrived: &Arrived,
        part: &VPath,
        (dirs, files): &(HashMap<&VPath, &Item>, HashMap<&VPath, &Item>),
    ) -> Result<Vec<(Place, LeftOut)>, (Place, Error)> {
        let src = &*arrived.src;
        let at = |path: &VPath| Location::new(arrived.from.provider, path.clone());
        let mut copies = Copies::default();
        if let Some(file) = files.get(part) {
            let source = at(part);
            let now = src.stat(&source);
            return match arrived.stays(Some(&file.entry), now, &mut copies).await {
                Ok(why) => Ok(why.map(|why| (file.place(), why)).into_iter().collect()),
                Err(Error::NotFound) => Ok(Vec::new()),
                Err(error) => Err((file.place(), error)),
            };
        }
        let mut stay = Vec::new();
        let all = arrived.copied.plan.dirs.iter().rev();
        for dir in all.filter(|dir| dir.entry.path.is_inside(part)) {
            let now = match list(src, &at(&dir.entry.path), self.cancel.clone()).await {
                Ok(now) => now,
                Err(Error::NotFound) => continue,
                Err(error) => return Err((dir.place(), error)),
            };
            for entry in now {
                if is_dir(&entry) && dirs.contains_key(&entry.path) {
                    continue;
                }
                let place = Place {
                    path: entry.path.clone(),
                    parent: Some(dir.entry.path.clone()),
                };
                let planned = files.get(&entry.path).map(|file| &file.entry);
                let now = async { Ok(entry) };
                match arrived.stays(planned, now, &mut copies).await {
                    Ok(None) => {}
                    Ok(Some(why)) => stay.push((place, why)),
                    Err(error) => return Err((place, error)),
                }
            }
        }
        Ok(stay)
    }

    /// Renames `from` to `to`, in place of what is there where that is
    /// asked for; `false` when it has to be copied instead.
    async fn rename(
        &self,
        provider: &dyn Provider,
        from: &Location,
        root: &Entry,
        to: &Location,
    ) -> Result<bool, Error> {
        let existing = if self.opts.overwrite {
            at(provider, to).await?
        } else {
            None
        };
        let renamed = match existing {
            None => provider.rename(from, to).await.map(drop),
            Some(old) if is_dir(&old) && is_dir(root) => return Ok(false),
            Some(old) => self.swap(provider, from, is_dir(root), to, &old).await,
        };
        match renamed {
            Ok(()) => Ok(true),
            Err(Error::Io(e)) if e.kind() == std::io::ErrorKind::CrossesDevices => {
                tracing::debug!("rename crosses devices; copying instead");
                Ok(false)
            }
            Err(e) => Err(e),
        }
    }

    /// Copies the entry `root` at `from` to `to`, the way that leaves what
    /// is there until the copy is complete.
    async fn copy_entry(
        &self,
        ends: &Ends,
        from: &Location,
        root: &Entry,
        to: &Location,
    ) -> Result<Copied, Error> {
        let old = if self.opts.overwrite && is_dir(root) {
            at(&*ends.dst, to).await?.filter(|old| !is_dir(old))
        } else {
            None
        };
        // Two folders merge, and what is no folder is looked after as every
        // file is.
        let Some(old) = old else {
            return self.copy_tree(ends, from, root, to).await;
        };
        if !ends.dst.capabilities(to).contains(Capabilities::RENAME) {
            ends.dst.remove(to, RemoveMode::Permanent).await?;
            return self.copy_tree(ends, from, root, to).await;
        }
        let staged = hidden(&*ends.dst, to, "part");
        let disk = self.open_disk(&*ends.dst, &staged).await;
        let result = async {
            let copied = self.copy_tree(ends, from, root, &staged).await?;
            if !copied.left.has(&root.path) {
                self.sync(&*ends.dst, &staged, disk).await?;
                self.swap(&*ends.dst, &staged, true, to, &old).await?;
            }
            Ok(copied)
        }
        .await;
        if result.is_err() {
            discard(&*ends.dst, &staged).await;
        }
        result
    }

    /// Copies `root` with everything in it to `to`, into the folder that is
    /// there if one is.
    async fn copy_tree(
        &self,
        ends: &Ends,
        from: &Location,
        root: &Entry,
        to: &Location,
    ) -> Result<Copied, Error> {
        let mut left = Left::default();
        let plan = self.plan(&*ends.src, from, root, &mut left).await?;
        tracing::debug!(files = plan.files.len(), bytes = plan.total, "copy planned");
        let mut made = Made::default();
        let result = self
            .copy_planned(ends, from, to, &plan, &mut left, &mut made)
            .await;
        // Also when it was cancelled: what was brought stays, and should
        // not stay closed.
        made.finish(ends).await;
        result.map(|()| Copied { plan, left })
    }

    async fn copy_planned(
        &self,
        ends: &Ends,
        from: &Location,
        to: &Location,
        plan: &Plan,
        left: &mut Left,
        made: &mut Made,
    ) -> Result<(), Error> {
        let place = |item: &Item| {
            let path = &item.entry.path;
            (
                Location::new(from.provider, path.clone()),
                Location::new(to.provider, relocate(path, &from.path, &to.path)),
            )
        };
        let mut done = 0u64;
        self.report(done, plan.total);
        for item in &plan.dirs {
            // What is in a folder that was left out is left out with it.
            if item.is_in(left) {
                left.add(item);
                continue;
            }
            let (source, target) = place(item);
            loop {
                self.pause.wait().await;
                self.check()?;
                match self.make_dir(ends, &source, &target).await {
                    Ok(Dir::Made) => {
                        made.fresh.insert(item.entry.path.clone());
                        made.dirs.push((source, target));
                    }
                    Ok(Dir::Merged) => {}
                    Ok(Dir::Taken) => {
                        self.failures.left_out(&source, LeftOut::Mismatch)?;
                        left.add(item);
                    }
                    Err(error) => match self.failed(&source, error).await? {
                        Verdict::Retry => continue,
                        Verdict::Skip => {
                            left.add(item);
                        }
                    },
                }
                break;
            }
        }
        for item in &plan.files {
            let size = item.entry.size.unwrap_or(0);
            let (source, target) = place(item);
            // Nothing is in the way in a folder this copy has made.
            let in_fresh = item.parent.as_ref().is_some_and(|p| made.fresh.contains(p));
            let file = File {
                entry: &item.entry,
                source: &source,
                target: &target,
                overwrite: self.opts.overwrite && !in_fresh,
                is_root: item.parent.is_none(),
                base: done,
                total: plan.total,
            };
            while !item.is_in(left) {
                self.pause.wait().await;
                self.check()?;
                match self.copy_file(ends, &file).await {
                    Ok(true) => {}
                    Ok(false) => {
                        self.failures.left_out(&source, LeftOut::Mismatch)?;
                        left.add(item);
                    }
                    Err(error) => match self.failed(&source, error).await? {
                        Verdict::Retry => continue,
                        Verdict::Skip => {
                            left.add(item);
                        }
                    },
                }
                break;
            }
            done += size;
            self.report(done, plan.total);
        }
        Ok(())
    }

    /// Makes the folder `target` for `source`, closed to others while it is
    /// filled if it gets the source's permissions afterwards.
    async fn make_dir(
        &self,
        ends: &Ends,
        source: &Location,
        target: &Location,
    ) -> Result<Dir, Error> {
        match ends.dst.create_dir(target).await {
            Ok(_) => {}
            Err(Error::Io(e))
                if e.kind() == std::io::ErrorKind::AlreadyExists && self.opts.overwrite =>
            {
                return Ok(match at(&*ends.dst, target).await? {
                    Some(entry) if !is_dir(&entry) => Dir::Taken,
                    _ => Dir::Merged,
                });
            }
            Err(e) => return Err(e),
        }
        if let Some((_, path)) = ends.local(source, target) {
            let closed = blocking(move || platform::fs::make_private(&path)).await;
            if let Err(error) = closed {
                tracing::debug!(%error, %target, "the folder keeps its permissions");
            }
        }
        Ok(Dir::Made)
    }

    /// Copies a file or a link. `false` when a folder has its name in the
    /// folder it is merged into.
    async fn copy_file(&self, ends: &Ends, file: &File<'_>) -> Result<bool, Error> {
        let old = if file.overwrite {
            at(&*ends.dst, file.target).await?
        } else {
            None
        };
        let Some(old) = old else {
            self.write(ends, file, file.target, false).await?;
            return Ok(true);
        };
        if is_dir(&old) && !file.is_root {
            return Ok(false);
        }
        let is_link = |entry: &Entry| matches!(entry.kind, EntryKind::Symlink { .. });
        // Windows replaces no link to a folder by a file.
        let folder_link = is_link(&old) && platform::fs::HAS_WINDOWS_LINKS;
        if !is_dir(&old) && !is_link(file.entry) && !folder_link {
            self.write(ends, file, file.target, true).await?;
            return Ok(true);
        }
        let dst = &*ends.dst;
        if !dst.capabilities(file.target).contains(Capabilities::RENAME) {
            dst.remove(file.target, RemoveMode::Permanent).await?;
            self.write(ends, file, file.target, false).await?;
            return Ok(true);
        }
        let staged = hidden(dst, file.target, "part");
        let disk = self.open_disk(dst, &staged).await;
        let result = async {
            self.write(ends, file, &staged, false).await?;
            if !is_link(file.entry) {
                self.sync(dst, &staged, disk).await?;
            }
            self.swap(dst, &staged, false, file.target, &old).await
        }
        .await;
        if result.is_err() {
            discard(dst, &staged).await;
        }
        result.map(|()| true)
    }

    /// Puts the content of `file` to `target`.
    async fn write(
        &self,
        ends: &Ends,
        file: &File<'_>,
        target: &Location,
        overwrite: bool,
    ) -> Result<(), Error> {
        if let EntryKind::Symlink { target: to, .. } = &file.entry.kind {
            let to = Location::new(target.provider, to.clone());
            return ends
                .dst
                .link(&to, target, LinkKind::Symbolic)
                .await
                .map(drop);
        }
        if ends.are_one() {
            return self.copy_native(&*ends.src, file, target, overwrite).await;
        }
        let streamed = self.stream(ends, file, target, overwrite).await?;
        if Some(streamed) != file.entry.size {
            tracing::warn!(
                path = %file.entry.path,
                planned = file.entry.size,
                streamed,
                "the file's size changed between the plan and the copy"
            );
        }
        Ok(())
    }

    async fn copy_native(
        &self,
        provider: &dyn Provider,
        file: &File<'_>,
        target: &Location,
        overwrite: bool,
    ) -> Result<(), Error> {
        let (sink, mut sub) = ProgressSink::channel();
        let forward = self.progress.clone();
        let (base, total) = (file.base, file.total);
        let relay = runtime::handle().spawn(async move {
            while sub.changed().await.is_ok() {
                if let Progress::Bytes { done, .. } = *sub.borrow_and_update() {
                    forward.report(Progress::Bytes {
                        done: base + done,
                        total: Some(total),
                    });
                }
            }
        });
        let opts = CopyOptions { overwrite };
        let result = provider
            .copy(file.source, target, opts, sink, self.cancel.clone())
            .await;
        relay.abort();
        result
    }

    /// Reads the file from one provider and writes it to the other, whose
    /// writer gives it its name when it is shut down.
    async fn stream(
        &self,
        ends: &Ends,
        file: &File<'_>,
        target: &Location,
        overwrite: bool,
    ) -> Result<u64, Error> {
        let mut reader = ends.src.open_read(file.source).await?;
        let mut writer = ends
            .dst
            .open_write(target, WriteOptions { overwrite })
            .await?;
        let mut buffer = vec![0u8; BUFFER];
        let mut done = 0u64;
        loop {
            self.pause.wait().await;
            self.check()?;
            let read = reader.read(&mut buffer).await.map_err(Error::from_io)?;
            if read == 0 {
                break;
            }
            writer
                .write_all(&buffer[..read])
                .await
                .map_err(Error::from_io)?;
            done += read as u64;
            self.report(file.base + done, file.total);
        }
        writer.shutdown().await.map_err(Error::from_io)?;
        Ok(done)
    }

    /// Puts `new` in the place of `old`, the entry at `to`: in one step
    /// where the system has one, and otherwise by giving the old entry a
    /// hidden name first, which it loses again if the new one cannot have
    /// its place.
    async fn swap(
        &self,
        provider: &dyn Provider,
        new: &Location,
        new_is_dir: bool,
        to: &Location,
        old: &Entry,
    ) -> Result<(), Error> {
        let in_one_step = !new_is_dir
            && !is_dir(old)
            && (old.kind == EntryKind::File || !platform::fs::HAS_WINDOWS_LINKS);
        if in_one_step
            && let (Some(new), Some(to)) = (provider.local_path(new), provider.local_path(to))
        {
            return blocking(move || platform::fs::rename_over(&new, &to)).await;
        }
        let aside = hidden(provider, to, "old");
        let renamed = match provider.rename(to, &aside).await {
            Ok(_) => provider.rename(new, to).await,
            // A provider may fail after the rename was done.
            Err(error) if matches!(at(provider, &aside).await, Ok(Some(_))) => Err(error),
            Err(error) => return Err(error),
        };
        if let Err(error) = renamed {
            if let Err(stuck) = provider.rename(&aside, to).await {
                tracing::warn!(%stuck, %aside, "the replaced entry keeps its hidden name");
                self.failures.left_out(&aside, LeftOut::OldKept)?;
            }
            return Err(error);
        }
        match provider.remove(&aside, RemoveMode::Permanent).await {
            Ok(()) | Err(Error::NotFound) => Ok(()),
            Err(error) => {
                tracing::warn!(%error, %aside, "the replaced entry was not removed");
                self.failures.left_out(&aside, LeftOut::OldKept)
            }
        }
    }

    /// Everything under the source, decided before anything is written.
    /// What cannot be listed, and what has no content to copy, goes into
    /// `left`.
    async fn plan(
        &self,
        src: &dyn Provider,
        from: &Location,
        root: &Entry,
        left: &mut Left,
    ) -> Result<Plan, Error> {
        let mut plan = Plan::default();
        let mut pending = vec![Item {
            entry: root.clone(),
            parent: None,
        }];
        while let Some(item) = pending.pop() {
            self.check()?;
            let entry = &item.entry;
            let loc = Location::new(from.provider, entry.path.clone());
            match entry.kind {
                EntryKind::Dir => {
                    let children = loop {
                        match list(src, &loc, self.cancel.clone()).await {
                            Ok(children) => break Some(children),
                            Err(error) => match self.failed(&loc, error).await? {
                                Verdict::Retry => {}
                                Verdict::Skip => break None,
                            },
                        }
                    };
                    let Some(children) = children else {
                        left.add(&item);
                        continue;
                    };
                    let parent = entry.path.clone();
                    plan.dirs.push(item);
                    // Reverse so siblings come off the stack in listing order.
                    pending.extend(children.into_iter().rev().map(|entry| Item {
                        entry,
                        parent: Some(parent.clone()),
                    }));
                }
                EntryKind::File | EntryKind::Symlink { .. } => {
                    plan.total += entry.size.unwrap_or(0);
                    plan.files.push(item);
                }
                EntryKind::Other => {
                    self.failures.left_out(&loc, LeftOut::Special)?;
                    left.add(&item);
                }
            }
        }
        Ok(plan)
    }

    /// Asks about `item`, unless the job is over.
    async fn failed(&self, item: &Location, error: Error) -> Result<Verdict, Error> {
        if matches!(error, Error::Cancelled) {
            return Err(error);
        }
        self.failures.failed(item, error).await
    }

    fn report(&self, done: u64, total: u64) {
        self.progress.report(Progress::Bytes {
            done,
            total: Some(total),
        });
    }

    fn check(&self) -> Result<(), Error> {
        if self.cancel.is_cancelled() {
            Err(Error::Cancelled)
        } else {
            Ok(())
        }
    }

    /// The error of [`overlap`], if there is one.
    async fn refuse_overlap(
        &self,
        from: &Location,
        source: &Entry,
        to: &Location,
    ) -> Result<(), Error> {
        match overlap(self.mounts, from, source, to, self.opts.overwrite).await? {
            Some(overlap) => Err(overlap.into()),
            None => Ok(()),
        }
    }
}

/// One file or link on its way.
struct File<'a> {
    entry: &'a Entry,
    source: &'a Location,
    target: &'a Location,
    /// Whether something may have the target's name, and is replaced.
    overwrite: bool,
    /// Whether it is what the transfer was asked to bring, and not an entry
    /// of a folder.
    is_root: bool,
    /// The bytes that were brought before it.
    base: u64,
    total: u64,
}

/// What became of a folder's target.
enum Dir {
    Made,
    /// A folder was there.
    Merged,
    /// Something else was there.
    Taken,
}

/// The folders a copy made.
#[derive(Default)]
struct Made {
    /// Their paths in the source.
    fresh: HashSet<VPath>,
    /// Source and target, parents first.
    dirs: Vec<(Location, Location)>,
}

impl Made {
    /// Gives them their metadata, inner ones first: what is put into a
    /// folder changes its time, and its permissions may close it.
    async fn finish(self, ends: &Ends) {
        let pairs: Vec<(PathBuf, PathBuf)> = self
            .dirs
            .iter()
            .rev()
            .filter_map(|(source, target)| ends.local(source, target))
            .collect();
        if pairs.is_empty() {
            return;
        }
        let done = blocking(move || {
            for (from, to) in pairs {
                if let Err(error) = platform::fs::copy_folder_metadata(&from, &to) {
                    tracing::warn!(%error, to = %to.display(), "a folder's metadata was not kept");
                }
            }
            Ok(())
        });
        if let Err(error) = done.await {
            tracing::warn!(%error, "the folders' metadata was not kept");
        }
    }
}

/// Everything under the source, decided before anything is written.
#[derive(Default)]
struct Plan {
    /// Directories in creation order, parents first.
    dirs: Vec<Item>,
    /// Files and links, in listing order.
    files: Vec<Item>,
    total: u64,
}

/// An entry of the plan.
struct Item {
    entry: Entry,
    /// The path of the folder it is in; `None` for what is transferred.
    parent: Option<VPath>,
}

impl Plan {
    fn items(&self) -> impl Iterator<Item = &Item> {
        self.dirs.iter().chain(&self.files)
    }

    fn dirs_by_path(&self) -> HashMap<&VPath, &Item> {
        self.dirs.iter().map(|dir| (&dir.entry.path, dir)).collect()
    }

    fn files_by_path(&self) -> HashMap<&VPath, &Item> {
        let files = self.files.iter();
        files.map(|file| (&file.entry.path, file)).collect()
    }

    /// Those of `paths` that are in no other.
    fn outermost(&self, paths: &HashSet<VPath>) -> impl Iterator<Item = &VPath> {
        self.items()
            .filter(|item| {
                paths.contains(&item.entry.path)
                    && item.parent.as_ref().is_none_or(|p| !paths.contains(p))
            })
            .map(|item| &item.entry.path)
    }

    /// The largest parts of the source with nothing in them that was `left`
    /// out: the whole of it, as a rule.
    fn parts(&self, left: &Left) -> VecDeque<VPath> {
        // The folders something was left out of, up to the topmost.
        let mut stay: HashSet<&VPath> = left.0.keys().collect();
        stay.extend(left.0.values().flatten());
        for item in self.dirs.iter().rev() {
            if stay.contains(&item.entry.path) {
                stay.extend(&item.parent);
            }
        }
        self.items()
            .filter(|item| {
                !stay.contains(&item.entry.path)
                    && !item.is_in(left)
                    && item.parent.as_ref().is_none_or(|p| stay.contains(p))
            })
            .map(|item| item.entry.path.clone())
            .collect()
    }

    /// Adds to `gone` what is no longer at or in `part`, which could not be
    /// removed to its end.
    async fn missing(&self, src: &dyn Provider, part: &Location, gone: &mut HashSet<VPath>) {
        match src.stat(part).await {
            Ok(_) => {}
            Err(Error::NotFound) => {
                gone.insert(part.path.clone());
                return;
            }
            Err(_) => return,
        }
        let mut there = HashSet::from([part.path.clone()]);
        let mut listed = HashSet::new();
        for dir in self.dirs.iter().map(|dir| &dir.entry.path) {
            let loc = Location::new(part.provider, dir.clone());
            // Also when the job was cancelled: it is for the undo.
            if there.contains(dir)
                && let Ok(children) = list(src, &loc, CancelToken::new()).await
            {
                there.extend(children.into_iter().map(|child| child.path));
                listed.insert(dir);
            }
        }
        for item in self.items() {
            if item.parent.as_ref().is_some_and(|p| listed.contains(p))
                && !there.contains(&item.entry.path)
            {
                gone.insert(item.entry.path.clone());
            }
        }
    }
}

/// Where an entry of the source is.
struct Place {
    path: VPath,
    /// As for an [`Item`].
    parent: Option<VPath>,
}

impl Item {
    fn place(&self) -> Place {
        Place {
            path: self.entry.path.clone(),
            parent: self.parent.clone(),
        }
    }

    /// Whether its folder is one of `left`.
    fn is_in(&self, left: &Left) -> bool {
        self.parent.as_ref().is_some_and(|p| left.has(p))
    }
}

fn is_dir(entry: &Entry) -> bool {
    entry.kind == EntryKind::Dir
}

/// Whether a file or a link is what it was when it was planned.
fn is_unchanged(planned: &Entry, now: &Entry) -> bool {
    let kind = match (&planned.kind, &now.kind) {
        // Not whether it is broken, which it is once its target has moved.
        (EntryKind::Symlink { target: a, .. }, EntryKind::Symlink { target: b, .. }) => a == b,
        (a, b) => a == b,
    };
    kind && planned.size == now.size && planned.modified == now.modified
}

/// Everything directly in `dir`.
async fn list(
    src: &dyn Provider,
    dir: &Location,
    cancel: CancelToken,
) -> Result<Vec<Entry>, Error> {
    let options = ListOptions {
        hidden: true,
        system: true,
        depth: Depth::One,
    };
    let mut batches = src.list(dir, options, cancel);
    let mut children = Vec::new();
    while let Some(batch) = batches.next().await {
        children.extend(batch?);
    }
    Ok(children)
}

/// What is at `loc`; `None` when nothing is.
async fn at(provider: &dyn Provider, loc: &Location) -> Result<Option<Entry>, Error> {
    match provider.stat(loc).await {
        Ok(entry) => Ok(Some(entry)),
        Err(Error::NotFound) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Removes what was half made; what cannot be removed stays hidden.
async fn discard(provider: &dyn Provider, loc: &Location) {
    let mut removed = provider.remove(loc, RemoveMode::Permanent).await;
    if let (Err(Error::PermissionDenied), Some(path)) = (&removed, provider.local_path(loc)) {
        // Its folders may have the permissions of the source by now.
        let opened = blocking(move || {
            open_up(&path);
            Ok(())
        });
        if opened.await.is_ok() {
            removed = provider.remove(loc, RemoveMode::Permanent).await;
        }
    }
    match removed {
        Ok(()) | Err(Error::NotFound) => {}
        Err(error) => tracing::warn!(%error, %loc, "an incomplete copy was not removed"),
    }
}

/// Lets the owner remove what is in the folder `path` and in those below it.
fn open_up(path: &Path) {
    if !std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir()) {
        return;
    }
    if let Err(error) = platform::fs::make_private(path) {
        tracing::debug!(%error, path = %path.display(), "the folder stays closed");
    }
    for entry in std::fs::read_dir(path).into_iter().flatten().flatten() {
        open_up(&entry.path());
    }
}

/// A hidden name beside `to` that nothing else has.
fn hidden(provider: &dyn Provider, to: &Location, suffix: &str) -> Location {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    let count = COUNT.fetch_add(1, Ordering::Relaxed);
    let name = format!(".rick-{:x}-{now:x}-{count:x}.{suffix}", std::process::id());
    Location::new(to.provider, folder_of(provider, to).join(name))
}

/// The path of the folder `loc` is in. `VPath::parent` does not know in
/// whose name a `\` is just a character: this machine tells for its own
/// files, and to every other provider only `/` separates.
fn folder_of(provider: &dyn Provider, loc: &Location) -> VPath {
    let local = provider.local_path(loc);
    if let Some(dir) = local.as_deref().and_then(Path::parent) {
        return platform::paths::from_path(dir);
    }
    let path = loc.path.as_bytes();
    match path.iter().rposition(|b| *b == b'/') {
        Some(0) => VPath::from("/"),
        Some(end) => VPath::from_bytes(path[..end].to_vec()),
        None => VPath::default(),
    }
}

/// Runs a blocking call on the runtime's blocking pool.
async fn blocking<T, F>(work: F) -> Result<T, Error>
where
    T: Send + 'static,
    F: FnOnce() -> std::io::Result<T> + Send + 'static,
{
    runtime::handle()
        .spawn_blocking(work)
        .await
        .map_err(|join| Error::Io(std::io::Error::other(join)))?
        .map_err(Error::from_io)
}

/// `path`, which is `from` or lies in it, with that prefix swapped for `to`
/// and written the way `to` is: what lies below `C:\src` has backslashes
/// between its names, and a server would take those for a part of one name.
/// In a path that starts with a slash a backslash is such a part, and stays.
#[must_use]
pub fn relocate(path: &VPath, from: &VPath, to: &VPath) -> VPath {
    let slashes = from.as_bytes().starts_with(b"/");
    match path.as_bytes().strip_prefix(from.as_bytes()) {
        Some(rest) => rest
            .split(|&b| b == b'/' || b == b'\\' && !slashes)
            .filter(|name| !name.is_empty())
            .fold(to.clone(), |path, name| path.join(name)),
        None => to.join(path.file_name().unwrap_or_default()),
    }
}
