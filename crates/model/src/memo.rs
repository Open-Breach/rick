//! What is worked out from many rows and asked for in every frame: kept
//! until what it was worked out from changes.

use std::ops::{Deref, DerefMut};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use std::collections::BTreeSet;

use types::EntryId;

use crate::grouping::GroupKey;

/// A number no other revision has: two states with the same revision are
/// the same state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Revision(u64);

impl Revision {
    /// The next number.
    pub(crate) fn next() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

impl Default for Revision {
    fn default() -> Self {
        Self::next()
    }
}

/// One value and the key it was worked out for. A clone starts empty.
#[derive(Debug)]
pub(crate) struct Memo<K, V>(Mutex<Option<(K, Arc<V>)>>);

impl<K, V> Default for Memo<K, V> {
    fn default() -> Self {
        Self(Mutex::new(None))
    }
}

impl<K, V> Clone for Memo<K, V> {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl<K: PartialEq, V> Memo<K, V> {
    /// The value for `key`: the one kept, or what `make` works out, which
    /// is kept in its place.
    pub(crate) fn get(&self, key: K, make: impl FnOnce() -> V) -> Arc<V> {
        let mut kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((known, value)) = &*kept
            && *known == key
        {
            return Arc::clone(value);
        }
        let value = Arc::new(make());
        *kept = Some((key, Arc::clone(&value)));
        value
    }
}

/// The selected entries' ids.
pub type Selection = Tracked<EntryId>;

/// The groups whose rows are hidden under their header.
pub type Collapsed = Tracked<GroupKey>;

/// A set that knows when it was changed, so that what is worked out from it
/// is worked out once per change.
#[derive(Debug, Clone)]
pub struct Tracked<T> {
    items: BTreeSet<T>,
    revision: Revision,
}

impl<T> Tracked<T> {
    /// The state of the set.
    pub(crate) fn revision(&self) -> Revision {
        self.revision
    }
}

impl<T> Default for Tracked<T> {
    fn default() -> Self {
        Self {
            items: BTreeSet::new(),
            revision: Revision::next(),
        }
    }
}

impl<T> Deref for Tracked<T> {
    type Target = BTreeSet<T>;

    fn deref(&self) -> &Self::Target {
        &self.items
    }
}

impl<T> DerefMut for Tracked<T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.revision = Revision::next();
        &mut self.items
    }
}

impl<T: Ord> FromIterator<T> for Tracked<T> {
    fn from_iter<I: IntoIterator<Item = T>>(iter: I) -> Self {
        Self {
            items: iter.into_iter().collect(),
            revision: Revision::next(),
        }
    }
}

impl<T: PartialEq> PartialEq for Tracked<T> {
    fn eq(&self, other: &Self) -> bool {
        self.items == other.items
    }
}

impl<T: Eq> Eq for Tracked<T> {}

#[cfg(test)]
mod tests {
    use types::ProviderId;

    use super::*;

    #[test]
    fn a_value_is_worked_out_once_per_key() {
        let memo: Memo<u8, u8> = Memo::default();
        let mut made = 0;
        for key in [1, 1, 2, 2, 1] {
            let value = memo.get(key, || {
                made += 1;
                key * 10
            });
            assert_eq!(*value, key * 10);
        }
        assert_eq!(made, 3);
    }

    #[test]
    fn a_selection_has_a_new_revision_after_every_change_and_only_then() {
        let id = |n| EntryId::new(ProviderId("t"), n);
        let mut selection: Selection = [id(1)].into_iter().collect();
        let before = selection.revision();
        assert!(selection.contains(&id(1)));
        assert_eq!(selection.revision(), before, "reading changes nothing");
        selection.insert(id(2));
        assert_ne!(selection.revision(), before);
        assert_eq!(selection.len(), 2);
    }
}
