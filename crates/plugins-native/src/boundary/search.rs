//! A plugin's search indexes.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ext::{Availability, BoxStream, Query, SearchHit, SearchIndex, SearchScope};
use futures::StreamExt as _;
use plugin_abi::contract::{SEARCH_AVAILABILITY, SEARCH_QUERY};
use plugin_abi::link;
use types::{CancelToken, Error, ExtId};

/// Whoever follows the index.
type Tell = Arc<dyn Fn() + Send + Sync>;

/// Counts the changes the plugin tells of.
#[derive(Default)]
struct Changes {
    count: AtomicU64,
    tell: Mutex<Option<Tell>>,
}

/// A search index of a plugin.
pub(super) struct Remote {
    id: ExtId,
    scope: SearchScope,
    object: link::Remote,
    changes: Arc<Changes>,
    /// The last answer, and the count of changes before it was asked for.
    kept: Mutex<Option<(u64, Availability)>>,
}

fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Remote {
    pub(super) fn new(id: ExtId, scope: SearchScope, object: link::Remote) -> Self {
        let changes = Arc::new(Changes::default());
        let told = Arc::clone(&changes);
        object.on_change(Arc::new(move || {
            told.count.fetch_add(1, Ordering::AcqRel);
            let tell = lock(&told.tell).clone();
            if let Some(tell) = tell {
                tell();
            }
        }));
        Self {
            id,
            scope,
            object,
            changes,
            kept: Mutex::new(None),
        }
    }
}

impl SearchIndex for Remote {
    fn id(&self) -> ExtId {
        self.id
    }

    fn availability(&self) -> Availability {
        // Read first: a change while the plugin answers makes it ask again.
        let at = self.changes.count.load(Ordering::Acquire);
        if let Some((then, answer)) = &*lock(&self.kept)
            && *then == at
        {
            return answer.clone();
        }
        let answer = self.object.call(
            &SEARCH_AVAILABILITY,
            |_| {},
            |answer| Ok(answer.availabilities("availability")?.pop()),
        );
        let answer = match answer {
            Ok(answer) => answer.unwrap_or(Availability::Hidden),
            Err(fault) => {
                tracing::warn!(plugin = self.id.0, %fault, "a search index does not answer");
                Availability::Disabled(fault.to_string())
            }
        };
        *lock(&self.kept) = Some((at, answer.clone()));
        answer
    }

    fn on_change(&self, tell: Tell) {
        *lock(&self.changes.tell) = Some(tell);
    }

    fn scope(&self) -> SearchScope {
        self.scope.clone()
    }

    fn query(
        &self,
        q: &Query,
        cancel: CancelToken,
    ) -> BoxStream<'static, Result<Vec<SearchHit>, Error>> {
        let hits = self
            .object
            .stream(&SEARCH_QUERY, |args| args.query(q), |item| item.hits());
        match hits {
            Ok(hits) => hits
                .map(|batch| batch.map_err(Error::from))
                .take_until(async move { cancel.cancelled().await })
                .boxed(),
            Err(fault) => futures::stream::iter([Err(fault.into())]).boxed(),
        }
    }
}
