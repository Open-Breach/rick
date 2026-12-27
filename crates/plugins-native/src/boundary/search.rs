//! A plugin's search indexes.

use std::sync::{Arc, Mutex};

use ext::{Availability, BoxStream, Query, SearchHit, SearchIndex, SearchScope};
use futures::StreamExt as _;
use plugin_abi::contract::{SEARCH_AVAILABILITY, SEARCH_QUERY};
use plugin_abi::link;
use types::{CancelToken, Error, ExtId};

use super::changes::{Changes, Tell, lock};

/// A search index of a plugin.
pub(super) struct Remote {
    id: ExtId,
    scope: SearchScope,
    object: link::Remote,
    changes: Arc<Changes>,
    /// The last answer, and the count of changes before it was asked for.
    kept: Mutex<Option<(u64, Availability)>>,
}

impl Remote {
    pub(super) fn new(id: ExtId, scope: SearchScope, object: link::Remote) -> Self {
        let changes = Changes::of(&object);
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
        let at = self.changes.count();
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
        self.changes.follow(tell);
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
