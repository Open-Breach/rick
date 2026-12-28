//! A decorator that never looks at an entry: it has a section in the info
//! panel, knows earlier states of folders and says when its section is
//! another one.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use ext::{ColumnDef, DecorateCtx, Decoration, Decorator, PanelSection, TimePoint, Timeline};
use types::{Entry, EntryId, EntryKind, ExtId, Location};

use crate::ID;
use crate::stand_in::PROVIDER;

/// Its section tells how often it was asked for one and how often it
/// changed, which [`timeline`](Decorator::timeline) of `/changes` does.
#[derive(Default)]
pub struct Past {
    asked: AtomicU64,
    changed: AtomicU64,
    tell: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
}

impl std::fmt::Debug for Past {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Past").finish_non_exhaustive()
    }
}

/// What it knows of `loc`.
#[must_use]
pub fn states(loc: &Location) -> Timeline {
    let state = |n: u64| TimePoint {
        time: SystemTime::UNIX_EPOCH + Duration::from_nanos(n * 1_000_000_007),
        label: format!("state {n}"),
        source: "Probe".to_owned(),
        location: Location::new(PROVIDER, format!("/past/{n}").as_str()),
    };
    Timeline {
        live: loc.clone(),
        points: (1..=3).rev().map(state).collect(),
    }
}

impl Decorator for Past {
    fn id(&self) -> ExtId {
        ID
    }

    fn on_change(&self, tell: Arc<dyn Fn() + Send + Sync>) {
        *self.tell.lock().unwrap_or_else(PoisonError::into_inner) = Some(tell);
    }

    fn applies_to(&self, loc: &Location) -> bool {
        loc.provider == PROVIDER
    }

    fn columns(&self) -> &[ColumnDef] {
        &[]
    }

    fn reads_entries(&self) -> bool {
        false
    }

    fn decorate(&self, _: &[Entry], _: &DecorateCtx) -> Vec<(EntryId, Decoration)> {
        Vec::new()
    }

    /// None for a folder, and a panic for `panics`.
    fn panel(&self, entry: &Entry) -> Option<PanelSection> {
        assert!(entry.name != "panics", "the probe panics in a panel");
        let asked = self.asked.fetch_add(1, Ordering::SeqCst) + 1;
        let changed = self.changed.load(Ordering::SeqCst);
        (entry.kind == EntryKind::File).then(|| PanelSection {
            title: format!("Past of {}", entry.name),
            rows: vec![
                ("Asked".to_owned(), asked.to_string()),
                ("Changed".to_owned(), changed.to_string()),
            ],
        })
    }

    fn invalidates_on(&self, _: &Location) -> Vec<Location> {
        Vec::new()
    }

    fn invalidate(&self, _: &Location) {}

    fn offers_timelines(&self) -> bool {
        true
    }

    fn timeline(&self, loc: &Location) -> Option<Timeline> {
        match &*loc.path.to_string_lossy() {
            "/none" => None,
            "/panics" => panic!("the probe panics in a timeline"),
            "/changes" => {
                self.changed.fetch_add(1, Ordering::SeqCst);
                let tell = self.tell.lock().unwrap_or_else(PoisonError::into_inner);
                if let Some(tell) = tell.clone() {
                    tell();
                }
                Some(states(loc))
            }
            _ => Some(states(loc)),
        }
    }
}
