//! Change notification: `notify` events translated into `FsChange`.
//!
//! `notify` reports paths; `FsChange` speaks in entries and ids. The watch
//! keeps a map from path to id, seeded from a listing as it starts, so a
//! removal can name the id of what disappeared and a rename can pair the
//! old id with the new entry. Anything it cannot translate becomes
//! `FsChange::Rescan`.
//!
//! The OS may spell the watched directory differently from how it was
//! given: `FSEvents` reports canonical paths (`/private/var/…` for
//! `/var/…`), and may report the directory itself. Every reported path is
//! therefore reduced to a child name under one of the directory's known
//! spellings, and keyed under the directory as given.

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ext::{ChangeStream, FsChange};
use futures::StreamExt;
use futures::stream;
use notify::event::{ModifyKind, RenameMode};
use notify::{EventKind, RecursiveMode, Watcher};
use platform::fs::{DirReader, RawEntry};
use tokio::sync::mpsc;
use types::{Entry, EntryId, Error, Location, VPath};

use crate::{BATCH, PROVIDER_ID, entry_from_raw, path_of};

/// Events buffered between the watcher thread and the consumer.
const CHANNEL_DEPTH: usize = 1024;

pub(crate) fn stream(loc: &Location) -> Result<ChangeStream, Error> {
    let dir = path_of(loc)?;
    std::fs::symlink_metadata(&dir).map_err(Error::from_io)?;
    let (tx, rx) = mpsc::channel::<notify::Result<notify::Event>>(CHANNEL_DEPTH);
    let mut watcher = notify::recommended_watcher(move |event| {
        // The watcher thread blocks while the consumer catches up; when the
        // consumer is gone the send fails and the watcher is dropped soon.
        let _ = tx.blocking_send(event);
    })
    .map_err(notify_error)?;
    watcher
        .watch(&dir, RecursiveMode::NonRecursive)
        .map_err(notify_error)?;
    tracing::debug!(dir = %dir.display(), "watching");

    // The canonical spelling is what FSEvents reports; the given one is
    // what inotify and ReadDirectoryChangesW report.
    let mut aliases = vec![dir.clone()];
    if let Ok(canonical) = std::fs::canonicalize(&dir)
        && canonical != dir
    {
        aliases.push(canonical);
    }
    let state = State::new(watcher, rx, dir, loc.path.clone(), aliases);
    Ok(stream::unfold(state, |mut state| async move {
        // Not only once something has changed: a file that was replaced has
        // another id by then, and the id of its row could not be told.
        if !state.seeded {
            state.seed().await;
        }
        loop {
            if let Some(change) = state.queue.pop_front() {
                return Some((change, state));
            }
            let event = state.rx.recv().await?;
            state.translate(event).await;
        }
    })
    .boxed())
}

fn notify_error(error: notify::Error) -> Error {
    match error.kind {
        notify::ErrorKind::Io(io) => Error::from_io(io),
        notify::ErrorKind::PathNotFound => Error::NotFound,
        notify::ErrorKind::MaxFilesWatch => Error::Unsupported("too many watches"),
        notify::ErrorKind::InvalidConfig(_) | notify::ErrorKind::WatchNotFound => {
            Error::Unsupported("cannot watch this location")
        }
        notify::ErrorKind::Generic(text) => Error::Io(std::io::Error::other(text)),
    }
}

struct State {
    _watcher: notify::RecommendedWatcher,
    rx: mpsc::Receiver<notify::Result<notify::Event>>,
    /// The watched directory as given; ids are keyed under it.
    dir: PathBuf,
    /// Every spelling of `dir` the OS may report, `dir` itself first.
    aliases: Vec<PathBuf>,
    dir_vpath: VPath,
    ids: HashMap<Arc<Path>, Known>,
    /// The paths in `ids` by their files.
    names: BTreeSet<(EntryId, Arc<Path>)>,
    /// The files with several names whose rows are put right (`settle`).
    settled: HashSet<EntryId>,
    seeded: bool,
    pending_rename: Option<(PathBuf, Option<EntryId>)>,
    queue: VecDeque<FsChange>,
}

impl Drop for State {
    fn drop(&mut self) {
        // The watcher's callback blocks in its send while the channel is
        // full, and FSEvents joins that thread when the watcher drops: the
        // receiver closes first, so the send fails and the thread ends
        // (three workers of the macOS runner hung in a relist's drop over
        // a bulk rename of a thousand files, full.yml run 42528319760).
        self.rx.close();
    }
}

/// What is known of a path.
#[derive(Clone, Copy)]
struct Known {
    id: EntryId,
    /// The id of the file, which `id` is too unless it has other names.
    file: EntryId,
}

impl Known {
    fn of(id: EntryId, raw: &RawEntry) -> Self {
        let file = EntryId::new(PROVIDER_ID, raw.id);
        Self { id, file }
    }

    fn is_linked(self) -> bool {
        self.id != self.file
    }
}

/// A reported path reduced to the watched directory's child.
struct Child {
    /// `dir` joined with the name: the key in the id map.
    key: PathBuf,
    /// The path as reported, for `stat`.
    reported: PathBuf,
}

impl State {
    fn new(
        watcher: notify::RecommendedWatcher,
        rx: mpsc::Receiver<notify::Result<notify::Event>>,
        dir: PathBuf,
        dir_vpath: VPath,
        aliases: Vec<PathBuf>,
    ) -> Self {
        Self {
            _watcher: watcher,
            rx,
            dir,
            aliases,
            dir_vpath,
            ids: HashMap::new(),
            names: BTreeSet::new(),
            settled: HashSet::new(),
            seeded: false,
            pending_rename: None,
            queue: VecDeque::new(),
        }
    }

    /// The name of a direct child of the watched directory, however the OS
    /// spelt the directory; `None` for the directory itself or anything
    /// outside it.
    fn child_name(&self, path: &Path) -> Option<OsString> {
        let parent = path.parent()?;
        if !self.aliases.iter().any(|alias| alias == parent) {
            return None;
        }
        path.file_name().map(ToOwned::to_owned)
    }

    fn child(&self, path: &Path) -> Option<Child> {
        let name = self.child_name(path)?;
        Some(Child {
            key: self.dir.join(name),
            reported: path.to_path_buf(),
        })
    }

    async fn translate(&mut self, event: notify::Result<notify::Event>) {
        if !self.seeded {
            self.seed().await;
        }
        let event = match event {
            Ok(event) => event,
            Err(error) => {
                tracing::warn!(%error, "watch error; asking for a rescan");
                self.queue.push_back(FsChange::Rescan);
                return;
            }
        };
        if event.need_rescan() {
            self.queue.push_back(FsChange::Rescan);
            return;
        }
        let paths: Vec<Child> = event.paths.iter().filter_map(|p| self.child(p)).collect();
        match event.kind {
            EventKind::Create(_) => {
                for path in paths {
                    self.changed(&path, true).await;
                }
            }
            EventKind::Remove(_) => {
                for path in paths {
                    // It can be there anew: FSEvents tells of both at once,
                    // and the creation first.
                    let is_there = self.look(&path.reported).await.is_some();
                    // Names that share a row (Windows): it is the others' now.
                    if !is_there || self.shares_its_row(&path.key) {
                        self.removed(&path.key).await;
                    }
                    if is_there {
                        self.changed(&path, false).await;
                    }
                }
            }
            EventKind::Modify(ModifyKind::Name(RenameMode::From)) => {
                if let Some(from) = paths.first() {
                    let id = self.forget(&from.key).map(|known| known.id);
                    self.pending_rename = Some((from.key.clone(), id));
                }
            }
            EventKind::Modify(ModifyKind::Name(RenameMode::To)) => {
                if let Some(to) = paths.first() {
                    let from = self.pending_rename.take();
                    self.renamed(from, to).await;
                }
            }
            EventKind::Modify(ModifyKind::Name(RenameMode::Both)) => {
                if let [from, to] = paths.as_slice() {
                    let id = self.forget(&from.key).map(|known| known.id);
                    self.renamed(Some((from.key.clone(), id)), to).await;
                }
            }
            EventKind::Modify(_) => {
                for path in paths {
                    self.changed(&path, false).await;
                }
            }
            EventKind::Access(_) => {}
            EventKind::Any | EventKind::Other => self.queue.push_back(FsChange::Rescan),
        }
    }

    /// Fills the path-to-id map from a listing so removals can be named.
    async fn seed(&mut self) {
        self.seeded = true;
        let (dir, dir_vpath) = (self.dir.clone(), self.dir_vpath.clone());
        // Gone with this future: nobody waits for the rest of the folder.
        let waiting = Arc::new(());
        let waits = Arc::downgrade(&waiting);
        let listed = runtime::handle()
            .spawn_blocking(move || -> std::io::Result<_> {
                let mut reader = DirReader::open(&dir)?;
                let mut out = Vec::new();
                loop {
                    let batch = reader.next_batch(BATCH)?;
                    if batch.is_empty() || waits.strong_count() == 0 {
                        break;
                    }
                    for raw in batch {
                        let vpath = dir_vpath.join(raw.name.as_encoded_bytes());
                        let id = EntryId::new(PROVIDER_ID, raw.id_at(vpath.as_bytes()));
                        out.push((dir.join(&raw.name), Known::of(id, &raw)));
                    }
                }
                Ok(out)
            })
            .await;
        drop(waiting);
        match listed {
            Ok(Ok(listed)) => {
                for (path, known) in listed {
                    self.know(&path, known);
                }
            }
            Ok(Err(error)) => tracing::warn!(%error, "could not seed watch ids"),
            Err(join) => tracing::warn!(error = %join, "could not seed watch ids"),
        }
    }

    /// The known paths of `file`.
    fn names_of(&self, file: EntryId) -> impl Iterator<Item = &Arc<Path>> {
        self.names
            .range((file, Arc::from(Path::new("")))..)
            .take_while(move |(of, _)| *of == file)
            .map(|(_, path)| path)
    }

    /// Whether the row of `path` is that of another known name too.
    fn shares_its_row(&self, path: &Path) -> bool {
        self.ids
            .get(path)
            .is_some_and(|known| !known.is_linked() && self.names_of(known.file).nth(1).is_some())
    }

    /// Records what is known of `path`, and says which other id its row had:
    /// the file has got its second name since, or lost it, or was replaced by
    /// another file. Not if that is the row of another name by now.
    fn know(&mut self, path: &Path, known: Known) -> Option<EntryId> {
        let path: Arc<Path> = path.into();
        let before = self.ids.insert(path.clone(), known);
        let mut old = before.filter(|before| before.id != known.id);
        if let Some(before) = before.filter(|before| before.file != known.file) {
            self.names.remove(&(before.file, path.clone()));
            self.unsettle(before.file);
            old = old.filter(|old| self.names_of(old.id).next().is_none());
        }
        if !known.is_linked() {
            self.settled.remove(&known.file);
            // The only name of the file was spelt so before.
            if let Some(old) = self.known_in_another_case(known.file, &path) {
                self.forget(&old);
            }
        }
        self.names.insert((known.file, path));
        old.map(|old| old.id)
    }

    /// The known name of `file` that differs from `path` in its case only.
    fn known_in_another_case(&self, file: EntryId, path: &Path) -> Option<Arc<Path>> {
        let in_another_case =
            |name: &&Arc<Path>| ***name != *path && name.as_os_str().eq_ignore_ascii_case(path);
        self.names_of(file).find(in_another_case).cloned()
    }

    fn forget(&mut self, path: &Path) -> Option<Known> {
        let (path, known) = self.ids.remove_entry(path)?;
        self.names.remove(&(known.file, path));
        self.unsettle(known.file);
        Some(known)
    }

    /// Forgets that the rows of `file` are right if it has none.
    fn unsettle(&mut self, file: EntryId) {
        if self.names_of(file).next().is_none() {
            self.settled.remove(&file);
        }
    }

    /// The entry at `path`, spelt as the OS likes, as it is listed and as the
    /// system reports it.
    async fn look(&self, path: &Path) -> Option<(Entry, RawEntry)> {
        let (dir, dir_vpath) = (self.dir.clone(), self.dir_vpath.clone());
        let path = path.to_path_buf();
        let looked = runtime::handle()
            .spawn_blocking(move || {
                let raw = platform::fs::stat(&path).ok()?;
                Some((entry_from_raw(&dir, &dir_vpath, raw.clone()), raw))
            })
            .await;
        looked.ok()?
    }

    /// `look` at a child, whose id is known from here on, and what `know`
    /// says of its row.
    async fn stat(&mut self, path: &Child) -> Option<(Entry, RawEntry, Option<EntryId>)> {
        let (entry, raw) = self.look(&path.reported).await?;
        let old = self.know(&path.key, Known::of(entry.id, &raw));
        Some((entry, raw, old))
    }

    /// Puts the rows of a `file` with several names right, once. It may be
    /// listed with the id of the file, as the only name it had: that row goes,
    /// and each name here but `told`, which was told of, has one of its own.
    async fn settle(&mut self, file: EntryId, told: &Path) {
        if !self.settled.insert(file) {
            return;
        }
        let others: Vec<_> = self
            .names_of(file)
            .filter(|path| ***path != *told)
            .map(|path| (path.clone(), self.ids[path].id))
            .collect();
        let mut single = false;
        for (path, from) in others {
            // What is another file by now is told of by itself.
            if let Some((to, raw)) = self.look(&path).await
                && raw.id == file.key
            {
                self.know(&path, Known::of(to.id, &raw));
                single |= to.id == file;
                self.queue.push_back(FsChange::Renamed { from, to });
            }
        }
        if !single {
            self.queue.push_back(FsChange::Removed(file));
        }
    }

    async fn changed(&mut self, path: &Child, created: bool) {
        let before = self.ids.get(path.key.as_path()).copied();
        let Some((entry, raw, old)) = self.stat(path).await else {
            if before.is_some() && !created {
                self.removed(&path.key).await;
            }
            return;
        };
        let now = Known::of(entry.id, &raw);
        // This can be a name that was spelt so before, where the case does not
        // matter, or another one: only a listing tells.
        if now.is_linked()
            && before.is_none()
            && self.known_in_another_case(now.file, &path.key).is_some()
        {
            self.queue.push_back(FsChange::Rescan);
            return;
        }
        let alone = self.names_of(now.file).nth(1).is_none();
        // The first look at a file that has several names by now.
        let is_new = now.is_linked() && alone && !self.settled.contains(&now.file);
        let from = old.or(is_new.then_some(now.file));
        self.queue.push_back(match from {
            Some(from) => FsChange::Renamed { from, to: entry },
            None if created || before.is_none() => FsChange::Created(entry),
            None => FsChange::Modified(entry),
        });
        if now.is_linked() {
            self.settle(now.file, &path.key).await;
        }
    }

    /// The name whose row had the `id` is no more. The row is that of another
    /// name of the file by now if that is known with the same id.
    async fn gone(&mut self, id: EntryId) {
        let other = self.names_of(id).next().cloned();
        if let Some(other) = other
            && let Some((entry, raw)) = self.look(&other).await
            && raw.id == id.key
        {
            let from = self.ids[&other].id;
            self.know(&other, Known::of(entry.id, &raw));
            if from != id {
                self.queue.push_back(FsChange::Removed(id));
            }
            self.queue.push_back(FsChange::Renamed { from, to: entry });
        } else {
            self.queue.push_back(FsChange::Removed(id));
        }
    }

    async fn removed(&mut self, path: &Path) {
        let Some(known) = self.forget(path) else {
            self.queue.push_back(FsChange::Rescan);
            return;
        };
        self.gone(known.id).await;
        if known.is_linked() {
            self.settle(known.file, path).await;
            self.unsettle(known.file);
        }
    }

    /// The entry at `to` was at the path `from`, with the id that was known.
    async fn renamed(&mut self, from: Option<(PathBuf, Option<EntryId>)>, to: &Child) {
        let Some((entry, raw, old)) = self.stat(to).await else {
            if let Some((_, Some(id))) = from {
                self.gone(id).await;
            }
            return;
        };
        let now = Known::of(entry.id, &raw);
        // The id of one of several names can be told from its path.
        let id_at = |path: PathBuf| {
            let name = path.file_name().filter(|_| now.is_linked())?;
            let path = self.dir_vpath.join(name.as_encoded_bytes());
            Some(EntryId::new(PROVIDER_ID, raw.id_at(path.as_bytes())))
        };
        let from = from.and_then(|(path, id)| id.or_else(|| id_at(path)));
        if from.is_none() && old.is_none() {
            self.queue.push_back(FsChange::Created(entry));
        } else {
            // One row for the two there may be, selected if either was.
            let renamed = [from, old].into_iter().flatten();
            let to = |from| FsChange::Renamed {
                from,
                to: entry.clone(),
            };
            self.queue.extend(renamed.map(to));
        }
        if now.is_linked() {
            self.settle(now.file, &to.key).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use notify::event::{AccessKind, CreateKind, RemoveKind};

    use super::*;

    /// More events than the channel holds while nothing reads them, then
    /// the stream is dropped: the watcher thread is blocked in its send,
    /// and `FSEvents` joins that thread on drop, so the drop must close the
    /// receiver first or wait for ever, as the macOS runner did.
    #[test]
    fn dropping_a_full_watch_does_not_wait_for_its_blocked_thread() {
        let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let location = Location::new(PROVIDER_ID, platform::paths::from_path(tmp.path()));
        let watch = stream(&location).unwrap_or_else(|e| panic!("{e}"));
        for i in 0..CHANNEL_DEPTH + 256 {
            fs::write(tmp.path().join(format!("f{i}")), b"").unwrap_or_else(|e| panic!("{e}"));
        }
        // Time for the events to reach the callback and fill the channel.
        std::thread::sleep(std::time::Duration::from_millis(1500));
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            drop(watch);
            let _ = done_tx.send(());
        });
        assert!(
            done_rx
                .recv_timeout(std::time::Duration::from_secs(20))
                .is_ok(),
            "dropping the watch waited for its blocked thread"
        );
    }

    /// Watches stop while their folder changes, and other threads read a
    /// folder nothing changes in. A stopped watch must leave that folder
    /// alone: on Windows `notify` 8.2.1 closed the handle of its folder and
    /// then asked the same handle value for more changes, which by then
    /// could be the handle of a folder being read. The reader then waited
    /// for a change that never came, and the pane went on *listing*.
    #[test]
    fn a_watch_that_stops_does_not_block_a_folder_being_read() {
        use std::time::{Duration, Instant};

        let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let (watched, read) = (tmp.path().join("watched"), tmp.path().join("read"));
        for dir in [&watched, &read] {
            fs::create_dir(dir).unwrap_or_else(|e| panic!("{e}"));
            fs::write(dir.join("a.txt"), "a").unwrap_or_else(|e| panic!("{e}"));
        }
        let until = Instant::now() + Duration::from_secs(3);

        let changed = watched.join("b.txt");
        std::thread::spawn(move || {
            while Instant::now() < until {
                let _ = fs::write(&changed, "b");
                let _ = fs::remove_file(&changed);
            }
        });
        for _ in 0..2 {
            let location = Location::new(PROVIDER_ID, platform::paths::from_path(&watched));
            std::thread::spawn(move || {
                while Instant::now() < until {
                    // An OS may refuse a watch while many are still going
                    // away; the next round asks again.
                    drop(stream(&location));
                }
            });
        }
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        for _ in 0..4 {
            let (read, done) = (read.clone(), done_tx.clone());
            std::thread::spawn(move || {
                let mut listed = Ok(1);
                while Instant::now() < until && matches!(listed, Ok(1)) {
                    listed = DirReader::open(&read)
                        .and_then(|mut reader| reader.next_batch(BATCH))
                        .map(|batch| batch.len());
                }
                let _ = done.send(listed.map_err(|e| e.to_string()));
            });
        }
        for _ in 0..4 {
            let listed = done_rx.recv_timeout(Duration::from_secs(20));
            assert_eq!(listed, Ok(Ok(1)), "a folder nobody changed was not read");
        }
    }

    /// A folder, the watch on it, which hears only what the test tells it,
    /// and the rows a list keeps from what the watch says.
    struct Told {
        _tmp: tempfile::TempDir,
        folder: PathBuf,
        state: State,
        rows: HashMap<EntryId, String>,
        selected: Option<EntryId>,
        changes: Vec<FsChange>,
    }

    const CREATE: EventKind = EventKind::Create(CreateKind::File);
    const WRITE: EventKind = EventKind::Modify(ModifyKind::Any);
    const REMOVE: EventKind = EventKind::Remove(RemoveKind::File);

    impl Told {
        fn new(files: &[&str]) -> Self {
            let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
            let folder = tmp.path().join("folder");
            fs::create_dir(&folder).unwrap_or_else(|e| panic!("{e}"));
            for name in files {
                fs::write(folder.join(name), name).unwrap_or_else(|e| panic!("{e}"));
            }
            let (_tx, rx) = mpsc::channel(1);
            let noop = notify::recommended_watcher(|_| {}).unwrap_or_else(|e| panic!("{e}"));
            let vpath = VPath::from(folder.as_path());
            let state = State::new(noop, rx, folder.clone(), vpath, vec![folder.clone()]);
            let mut told = Self {
                _tmp: tmp,
                folder,
                state,
                rows: HashMap::new(),
                selected: None,
                changes: Vec::new(),
            };
            told.rows = told.listed();
            told
        }

        fn at(&self, name: &str) -> PathBuf {
            self.folder.join(name)
        }

        fn link(&self, from: &str, to: &str) {
            fs::hard_link(self.at(from), self.at(to)).unwrap_or_else(|e| panic!("{e}"));
        }

        fn rename(&self, from: &str, to: &str) {
            fs::rename(self.at(from), self.at(to)).unwrap_or_else(|e| panic!("{e}"));
        }

        fn remove(&self, name: &str) {
            fs::remove_file(self.at(name)).unwrap_or_else(|e| panic!("{e}"));
        }

        /// The rows a list made now has.
        fn listed(&self) -> HashMap<EntryId, String> {
            let mut reader = DirReader::open(&self.folder).unwrap_or_else(|e| panic!("{e}"));
            let batch = reader.next_batch(BATCH).unwrap_or_else(|e| panic!("{e}"));
            let entry = |raw| entry_from_raw(&self.folder, &self.state.dir_vpath, raw);
            let rows = batch.into_iter().map(entry).map(|e| (e.id, e.name));
            rows.collect()
        }

        /// The watch hears of `kind` at `paths`, and the rows change by it as
        /// `Model::apply_change` changes them.
        fn tell(&mut self, kind: EventKind, paths: &[&str]) {
            let paths = paths.iter().map(|name| self.at(name));
            let event = paths.fold(notify::Event::new(kind), notify::Event::add_path);
            runtime::block_on(self.state.translate(Ok(event)));
            for change in self.state.queue.drain(..) {
                match change.clone() {
                    FsChange::Created(e) | FsChange::Modified(e) => {
                        self.rows.insert(e.id, e.name);
                    }
                    FsChange::Removed(id) => {
                        self.rows.remove(&id);
                        self.selected = self.selected.filter(|selected| *selected != id);
                    }
                    FsChange::Renamed { from, to } => {
                        self.rows.remove(&from);
                        if self.selected == Some(from) {
                            self.selected = Some(to.id);
                        }
                        self.rows.insert(to.id, to.name);
                    }
                    FsChange::Rescan => panic!("a list made anew"),
                }
                self.changes.push(change);
            }
        }

        /// The rows are those of the names in the folder.
        #[track_caller]
        fn names(&self, expected: &[&str]) {
            let mut names: Vec<_> = self.rows.values().map(String::as_str).collect();
            names.sort_unstable();
            assert_eq!(names, expected, "{:?}", self.changes);
        }

        #[track_caller]
        fn as_listed(&self) {
            assert_eq!(self.rows, self.listed(), "{:?}", self.changes);
        }
    }

    /// Names of one file (hard links) as they come, change and go, with one
    /// row each all the way.
    #[test]
    fn the_changes_of_each_name_of_a_file_are_told_of_it_alone() {
        if platform::fs::HAS_WINDOWS_LINKS {
            // Windows does not say of a listed file that it has other names.
            return;
        }
        // Whether the watch has read the folder before the links are made.
        for seeded in [true, false] {
            let mut told = Told::new(&["a", "c"]);
            if seeded {
                told.tell(EventKind::Access(AccessKind::Any), &["a"]);
            }
            told.link("a", "b");
            told.tell(CREATE, &["b"]);
            told.as_listed();
            told.tell(WRITE, &["a"]);
            told.as_listed();

            // Another name elsewhere, which nothing here is told of.
            told.link("c", "../c");
            told.tell(WRITE, &["c"]);
            told.as_listed();
            told.remove("../c");
            told.tell(CREATE, &["c"]);
            told.tell(WRITE, &["c"]);
            told.as_listed();

            told.remove("a");
            told.tell(REMOVE, &["a"]);
            told.names(&["b", "c"]);
            told.tell(WRITE, &["b"]);
            told.as_listed();
            told.remove("b");
            told.tell(REMOVE, &["b"]);
            told.as_listed();
        }
    }

    /// `ln -f` and what replaces copies by links make the link under a
    /// temporary name, which is gone before it can be looked at.
    #[test]
    fn a_link_that_comes_by_a_rename_leaves_the_other_name_its_row() {
        if platform::fs::HAS_WINDOWS_LINKS {
            return;
        }
        for seeded in [true, false] {
            let mut told = Told::new(&["a"]);
            if seeded {
                told.tell(EventKind::Access(AccessKind::Any), &["a"]);
            }
            told.link("a", "t");
            told.rename("t", "c");
            told.tell(CREATE, &["t"]);
            for (mode, paths) in [
                (RenameMode::From, &["t"][..]),
                (RenameMode::To, &["c"]),
                (RenameMode::Both, &["t", "c"]),
            ] {
                told.tell(EventKind::Modify(ModifyKind::Name(mode)), paths);
            }
            told.as_listed();
            told.tell(WRITE, &["a"]);
            told.as_listed();
            told.remove("a");
            told.tell(REMOVE, &["a"]);
            told.names(&["c"]);
        }
        // A file that is written under another name and linked to its own.
        let mut told = Told::new(&[]);
        fs::write(told.at("t"), "a").unwrap_or_else(|e| panic!("{e}"));
        told.tell(CREATE, &["t"]);
        told.link("t", "a");
        told.remove("t");
        told.tell(CREATE, &["a"]);
        told.tell(REMOVE, &["t"]);
        told.as_listed();
    }

    /// A name that is another file by the time the rows of its old one are
    /// put right keeps no row of that.
    #[test]
    fn a_name_that_is_another_file_by_now_has_one_row() {
        if platform::fs::HAS_WINDOWS_LINKS {
            return;
        }
        let mut told = Told::new(&["a"]);
        told.link("a", "b");
        told.link("a", "../c");
        told.rows = told.listed();
        told.tell(EventKind::Access(AccessKind::Any), &["a"]);
        told.remove("b");
        fs::write(told.at("b"), "b").unwrap_or_else(|e| panic!("{e}"));
        told.tell(WRITE, &["a"]);
        told.tell(REMOVE, &["b"]);
        told.tell(CREATE, &["b"]);
        told.as_listed();
    }

    /// A save that keeps the old file as a backup by a link, as package
    /// managers do: the name has the row of the new file alone.
    #[test]
    fn a_file_that_is_replaced_after_a_link_to_it_has_one_row() {
        if platform::fs::HAS_WINDOWS_LINKS {
            return;
        }
        let mut told = Told::new(&["a"]);
        told.tell(EventKind::Access(AccessKind::Any), &["a"]);
        told.link("a", "old");
        told.tell(CREATE, &["old"]);
        fs::write(told.at("new"), "new").unwrap_or_else(|e| panic!("{e}"));
        told.tell(CREATE, &["new"]);
        told.rename("new", "a");
        for (mode, paths) in [
            (RenameMode::From, &["new"][..]),
            (RenameMode::To, &["a"]),
            (RenameMode::Both, &["new", "a"]),
        ] {
            told.tell(EventKind::Modify(ModifyKind::Name(mode)), paths);
        }
        told.remove("old");
        told.tell(REMOVE, &["old"]);
        told.as_listed();
    }

    /// The other name goes between the looks at the two.
    #[test]
    fn a_name_that_becomes_the_only_one_has_one_row() {
        if platform::fs::HAS_WINDOWS_LINKS {
            return;
        }
        let mut told = Told::new(&["t"]);
        told.tell(EventKind::Access(AccessKind::Any), &["t"]);
        let file = told.state.ids[told.at("t").as_path()].file;
        told.link("t", "a");
        // The look at `t` that finds nothing.
        told.state.settled.insert(file);
        told.tell(CREATE, &["a"]);
        told.remove("t");
        told.tell(REMOVE, &["t"]);
        told.as_listed();
    }

    /// A Mac tells of both spellings of a name that is changed in its case,
    /// and finds the file under either.
    #[test]
    fn a_linked_name_in_another_case_asks_for_a_listing() {
        if platform::fs::HAS_WINDOWS_LINKS {
            return;
        }
        let mut told = Told::new(&["foo"]);
        told.link("foo", "../c");
        told.tell(EventKind::Access(AccessKind::Any), &["foo"]);
        let foo = told.state.child(&told.at("foo"));
        let foo = foo.unwrap_or_else(|| panic!("no child"));
        // As a volume that ignores the case answers for the other spelling.
        let other = Child {
            key: told.at("Foo"),
            reported: foo.reported,
        };
        runtime::block_on(told.state.changed(&other, false));
        assert_eq!(told.state.queue, [FsChange::Rescan]);
    }

    /// The new row takes the place of the old one, with its selection, also
    /// where the rename is the first the watch hears of.
    #[test]
    fn a_linked_name_that_is_renamed_is_the_same_row() {
        if platform::fs::HAS_WINDOWS_LINKS {
            return;
        }
        let mut told = Told::new(&["a"]);
        told.link("a", "../a");
        told.rows = told.listed();
        let old: Vec<_> = told.rows.keys().copied().collect();
        told.rename("a", "b");
        let both = EventKind::Modify(ModifyKind::Name(RenameMode::Both));
        told.tell(both, &["a", "b"]);
        told.as_listed();
        assert!(
            matches!(&told.changes[0], FsChange::Renamed { from, .. } if [*from] == old[..]),
            "{:?}",
            told.changes
        );
    }

    /// The same for a file with one name, which goes later.
    #[test]
    fn a_file_whose_name_changed_its_case_goes_from_the_list() {
        let mut told = Told::new(&["foo"]);
        told.tell(EventKind::Access(AccessKind::Any), &["foo"]);
        let other = Child {
            key: told.at("Foo"),
            reported: told.at("foo"),
        };
        runtime::block_on(told.state.changed(&other, false));
        // The old spelling is no name of it any more.
        let file = told.state.ids[told.at("Foo").as_path()].file;
        assert_eq!(told.state.names_of(file).count(), 1);
        told.remove("foo");
        told.tell(REMOVE, &["Foo"]);
        told.names(&[]);
    }

    /// What most editors do: the new content is written to another file,
    /// which is renamed over the old one. `kinds` is how that is told of.
    #[test]
    fn a_file_that_is_replaced_keeps_one_row_and_its_selection() {
        let name = |mode| EventKind::Modify(ModifyKind::Name(mode));
        let any = name(RenameMode::Any);
        let inotify: &[(EventKind, &[&str])] = &[
            (name(RenameMode::From), &["t"]),
            (name(RenameMode::To), &["a"]),
            (name(RenameMode::Both), &["t", "a"]),
        ];
        let windows: &[(EventKind, &[&str])] = &[
            (REMOVE, &["a"]),
            (name(RenameMode::From), &["t"]),
            (name(RenameMode::To), &["a"]),
        ];
        let mac: &[(EventKind, &[&str])] = &[(any, &["t"]), (any, &["a"])];
        let mac_late: &[(EventKind, &[&str])] = &[(any, &["a"]), (any, &["t"])];
        for kinds in [inotify, windows, mac, mac_late] {
            // Whether the other file is in the list by then.
            for listed in [true, false] {
                let mut told = Told::new(&["a", "b"]);
                told.tell(EventKind::Access(AccessKind::Any), &["a"]);
                told.selected = Some(told.state.ids[told.at("a").as_path()].id);
                fs::write(told.at("t"), "new").unwrap_or_else(|e| panic!("{e}"));
                if listed {
                    told.tell(CREATE, &["t"]);
                }
                told.rename("t", "a");
                for (kind, paths) in kinds {
                    told.tell(*kind, paths);
                }
                told.as_listed();
                let selected = told.selected.map(|id| told.rows[&id].as_str());
                assert_eq!(selected, Some("a"), "{:?}", told.changes);
            }
        }
    }

    /// Windows does not say of a listed file that it has other names, so two
    /// names in one folder have one row, that of the last one listed.
    #[test]
    fn a_row_that_two_names_share_goes_to_the_other_as_one_is_replaced() {
        for shown in ["a", "b"] {
            let mut told = Told::new(&["a", "c"]);
            told.tell(EventKind::Access(AccessKind::Any), &["c"]);
            let known = told.state.ids[told.at("a").as_path()];
            told.link("a", "b");
            told.state.know(&told.folder.join("b"), known);
            told.rows.insert(known.id, shown.to_owned());
            fs::write(told.at("t"), "new").unwrap_or_else(|e| panic!("{e}"));
            told.rename("t", "b");
            let name = |mode| EventKind::Modify(ModifyKind::Name(mode));
            told.tell(REMOVE, &["b"]);
            told.tell(name(RenameMode::From), &["t"]);
            told.tell(name(RenameMode::To), &["b"]);
            told.as_listed();
        }
    }

    /// `FSEvents` tells of a file that is deleted and made again at once as
    /// one change, and `notify` makes a creation and then a removal of it.
    #[test]
    fn a_file_that_is_deleted_and_made_again_stays_listed() {
        for kinds in [[CREATE, REMOVE], [REMOVE, CREATE]] {
            let mut told = Told::new(&["a", "b"]);
            told.tell(EventKind::Access(AccessKind::Any), &["a"]);
            // The new one is made first, so that it is another file for sure.
            fs::write(told.folder.with_extension("new"), "new").unwrap_or_else(|e| panic!("{e}"));
            told.remove("a");
            fs::rename(told.folder.with_extension("new"), told.at("a"))
                .unwrap_or_else(|e| panic!("{e}"));
            for kind in kinds {
                told.tell(kind, &["a"]);
            }
            told.as_listed();
        }
    }

    /// Two files that swap their names, told of as `FSEvents` tells it: each
    /// path has changed.
    #[test]
    fn files_that_swap_their_names_stay_two_rows() {
        let mut told = Told::new(&["a", "b"]);
        told.tell(EventKind::Access(AccessKind::Any), &["a"]);
        for (from, to) in [("a", "c"), ("b", "a"), ("c", "b")] {
            told.rename(from, to);
        }
        for name in ["a", "b"] {
            told.tell(
                EventKind::Modify(ModifyKind::Name(RenameMode::Any)),
                &[name],
            );
        }
        told.as_listed();
    }

    /// Events may name the directory the way the OS spells it, not the way
    /// it was watched; `FSEvents` does, and also reports the directory itself.
    #[test]
    fn events_spelt_with_another_form_of_the_directory_map_to_its_children() {
        let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let real = tmp.path().join("real");
        fs::create_dir(&real).unwrap_or_else(|e| panic!("{e}"));
        fs::write(real.join("a.txt"), "a").unwrap_or_else(|e| panic!("{e}"));
        // How the directory was asked for; it need not exist for this test,
        // because every reported path uses the other spelling.
        let watched = tmp.path().join("watched");

        let (_tx, rx) = mpsc::channel(1);
        let noop = notify::recommended_watcher(|_| {}).unwrap_or_else(|e| panic!("{e}"));
        let mut state = State::new(
            noop,
            rx,
            watched.clone(),
            VPath::from(watched.as_path()),
            vec![watched.clone(), real.clone()],
        );
        state.seeded = true;

        runtime::block_on(async {
            let dir_itself =
                notify::Event::new(EventKind::Create(CreateKind::Folder)).add_path(real.clone());
            state.translate(Ok(dir_itself)).await;
            assert_eq!(
                state.queue,
                VecDeque::new(),
                "the directory is not its own child"
            );

            let child = notify::Event::new(EventKind::Create(CreateKind::File))
                .add_path(real.join("a.txt"));
            state.translate(Ok(child)).await;
            let id = match state.queue.pop_front() {
                Some(FsChange::Created(entry)) => {
                    assert_eq!(entry.name, "a.txt");
                    assert_eq!(
                        entry.path,
                        VPath::from(watched.as_path()).join("a.txt"),
                        "the entry is spelt the way the directory was watched"
                    );
                    entry.id
                }
                other => panic!("{other:?}"),
            };
            let known = state.ids.get(watched.join("a.txt").as_path());
            assert_eq!(known.map(|known| known.id), Some(id));

            fs::remove_file(real.join("a.txt")).unwrap_or_else(|e| panic!("{e}"));
            let gone = notify::Event::new(EventKind::Remove(RemoveKind::File))
                .add_path(real.join("a.txt"));
            state.translate(Ok(gone)).await;
            assert_eq!(state.queue.pop_front(), Some(FsChange::Removed(id)));
            assert_eq!(state.queue, VecDeque::new());
        });
    }
}
