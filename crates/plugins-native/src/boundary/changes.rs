//! What an object of a plugin says *changed* of: the adapter keeps its
//! answers until then, and passes it on to whoever follows the object.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use plugin_abi::link;

/// Whoever follows the object.
pub(super) type Tell = Arc<dyn Fn() + Send + Sync>;

/// Counts the changes the plugin tells of.
#[derive(Default)]
pub(super) struct Changes {
    count: AtomicU64,
    tell: Mutex<Option<Tell>>,
}

impl Changes {
    /// Those of `object` from now on.
    pub(super) fn of(object: &link::Remote) -> Arc<Self> {
        let changes = Arc::new(Self::default());
        let told = Arc::clone(&changes);
        object.on_change(Arc::new(move || {
            told.one_more();
            let tell = lock(&told.tell).clone();
            if let Some(tell) = tell {
                tell();
            }
        }));
        changes
    }

    /// How many there were. To be read before the plugin is asked: what
    /// changes while it answers makes the answer an old one then.
    pub(super) fn count(&self) -> u64 {
        self.count.load(Ordering::Acquire)
    }

    /// Has what was kept asked for again, without telling anybody.
    pub(super) fn one_more(&self) {
        self.count.fetch_add(1, Ordering::AcqRel);
    }

    pub(super) fn follow(&self, tell: Tell) {
        *lock(&self.tell) = Some(tell);
    }
}

pub(super) fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(PoisonError::into_inner)
}
