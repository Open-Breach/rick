//! Which working copy a folder is in. Finding out looks at the disk, which on
//! a network share takes its time, so a folder that was not looked at is
//! looked up in the background, and whoever listens is told when the answer
//! is another one than was given meanwhile.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// Who is told that something changed.
#[derive(Default)]
pub(crate) struct Listener(Mutex<Option<Arc<dyn Fn() + Send + Sync>>>);

impl Listener {
    pub(crate) fn listens(&self, tell: Arc<dyn Fn() + Send + Sync>) {
        *lock(&self.0) = Some(tell);
    }

    pub(crate) fn changed(&self) {
        // Out of the lock while it is called.
        let tell = lock(&self.0).clone();
        if let Some(tell) = tell {
            tell();
        }
    }
}

/// What is known of one folder.
#[derive(Default)]
struct Known {
    /// The root of its working copy; while `settled` is not set, what it was
    /// or probably is.
    root: Option<PathBuf>,
    settled: bool,
    /// Whether a look in the background is under way.
    looking: bool,
    /// How often it was forgotten: a look that began before is repeated.
    forgotten: u64,
}

/// The folders asked about so far. Clones share them.
#[derive(Clone)]
pub(crate) struct Copies {
    known: Arc<Mutex<HashMap<PathBuf, Known>>>,
    find: fn(&Path) -> Option<PathBuf>,
    listener: Arc<Listener>,
}

impl Copies {
    /// None known yet; `find` looks for one at the disk.
    pub(crate) fn new(find: fn(&Path) -> Option<PathBuf>, listener: Arc<Listener>) -> Self {
        Self {
            known: Arc::default(),
            find,
            listener,
        }
    }

    pub(crate) fn len(&self) -> usize {
        lock(&self.known).len()
    }

    /// The working copy holding `dir` as far as it is known, without waiting. A
    /// folder not asked about before is taken to be where the nearest one
    /// above it is until the look that this starts is done.
    pub(crate) fn of(&self, dir: &Path) -> Option<PathBuf> {
        let mut known = lock(&self.known);
        if !known.contains_key(dir) {
            let above = dir.ancestors().skip(1).find_map(|up| known.get(up));
            let guess = Known {
                root: above.and_then(|above| above.root.clone()),
                ..Known::default()
            };
            known.insert(dir.to_path_buf(), guess);
        }
        let entry = known.get_mut(dir)?;
        if !entry.settled && !entry.looking {
            entry.looking = true;
            let (copies, dir) = (self.clone(), dir.to_path_buf());
            ext::runtime::handle().spawn(async move {
                // Lost only when the look panicked, which said so itself.
                let _ = ext::runtime::blocking(move || copies.look(&dir)).await;
            });
        }
        entry.root.clone()
    }

    /// The working copy holding `dir` if a look has settled that.
    #[allow(clippy::option_option)]
    pub(crate) fn settled(&self, dir: &Path) -> Option<Option<PathBuf>> {
        lock(&self.known)
            .get(dir)
            .filter(|entry| entry.settled)
            .map(|entry| entry.root.clone())
    }

    /// The working copy holding `dir`, looked up now unless it is settled.
    pub(crate) fn look(&self, dir: &Path) -> Option<PathBuf> {
        loop {
            let forgotten = match lock(&self.known).get(dir) {
                Some(entry) if entry.settled => return entry.root.clone(),
                Some(entry) => entry.forgotten,
                None => 0,
            };
            let found = (self.find)(dir);
            let mut known = lock(&self.known);
            let entry = known.entry(dir.to_path_buf()).or_default();
            if entry.forgotten != forgotten {
                continue;
            }
            let changed = entry.root != found;
            entry.root.clone_from(&found);
            entry.settled = true;
            entry.looking = false;
            drop(known);
            if changed {
                self.listener.changed();
            }
            return found;
        }
    }

    /// Has the folders at and below `path` looked up again when they are
    /// asked about next; till then they keep their answer.
    pub(crate) fn forget(&self, path: &Path) {
        for (dir, entry) in lock(&self.known).iter_mut() {
            if dir.starts_with(path) {
                entry.settled = false;
                entry.forgotten += 1;
            }
        }
    }
}

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // Plain maps; a panic elsewhere leaves them usable.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    use super::*;

    /// Looks for a while, as on a slow share: everything below `/repo` is
    /// in it, except `/repo/other`, which is one of its own.
    fn slow(dir: &Path) -> Option<PathBuf> {
        std::thread::sleep(Duration::from_millis(200));
        ["/repo/other", "/repo"]
            .iter()
            .map(PathBuf::from)
            .find(|root| dir.starts_with(root))
    }

    fn until(what: &str, done: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !done() {
            assert!(Instant::now() < deadline, "{what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_folder_is_looked_up_in_the_background_and_a_new_answer_is_told() {
        let told = Arc::new(AtomicUsize::new(0));
        let listener = Arc::<Listener>::default();
        let count = Arc::clone(&told);
        listener.listens(Arc::new(move || {
            count.fetch_add(1, Ordering::SeqCst);
        }));
        let copies = Copies::new(slow, listener);
        let told = || told.load(Ordering::SeqCst);
        let repo = PathBuf::from("/repo");
        let settled = |dir: &str| copies.settled(Path::new(dir)).is_some();

        // Nothing is known: nothing is said, at once.
        let started = Instant::now();
        assert_eq!(copies.of(&repo), None);
        assert!(started.elapsed() < Duration::from_millis(100), "it waited");
        assert!(!settled("/repo"));
        until("the folder is found", || told() == 1);
        assert_eq!(copies.of(&repo), Some(repo.clone()));

        // What is below is taken to be in the same one meanwhile, and
        // nothing is told where that was right.
        assert_eq!(copies.of(Path::new("/repo/src")), Some(repo.clone()));
        assert_eq!(copies.of(Path::new("/repo/other")), Some(repo.clone()));
        until("both are looked up", || {
            settled("/repo/src") && settled("/repo/other")
        });
        until("the other one is told", || told() == 2);
        assert_eq!(
            copies.of(Path::new("/repo/other")),
            Some(PathBuf::from("/repo/other"))
        );

        // Forgotten, it keeps its answer till the next look is done.
        copies.forget(&repo);
        assert!(!settled("/repo"));
        assert_eq!(copies.of(&repo), Some(repo.clone()));
        until("it is looked up again", || settled("/repo"));
        assert_eq!(told(), 2, "with the same answer");

        // One that waits for the answer gets the right one.
        assert_eq!(copies.look(Path::new("/elsewhere")), None);
        assert_eq!(copies.settled(Path::new("/elsewhere")), Some(None));
    }
}
