//! The plugin's search indexes.

use std::sync::Arc;

use ext::SearchIndex;
use plugin_abi::args::{Args, Fault, Pack};
use plugin_abi::contract::{Call, SEARCH_AVAILABILITY, SEARCH_QUERY};
use plugin_abi::link::{Link, Object, Started, in_batches};

pub(crate) struct Searches(Arc<dyn SearchIndex>);

impl Searches {
    /// `index` behind the handle `number`, which Rick hears of when the
    /// index changes.
    pub(crate) fn behind(
        link: &Arc<Link>,
        number: u64,
        index: Arc<dyn SearchIndex>,
    ) -> Arc<dyn Object> {
        let link = Arc::clone(link);
        index.on_change(Arc::new(move || link.changed(number)));
        Arc::new(Self(index))
    }
}

impl Object for Searches {
    fn call(&self, call: &'static Call, _: Args<'_>, answer: &mut Pack<'_>) -> Result<(), Fault> {
        if call.name != SEARCH_AVAILABILITY.name {
            return Err(Fault::UnknownCall);
        }
        answer.availabilities("availability", vec![self.0.availability()]);
        Ok(())
    }

    fn start(
        &self,
        call: &'static Call,
        args: Args<'_>,
        _: &mut Pack<'_>,
        started: Started,
    ) -> Result<(), Fault> {
        if call.name != SEARCH_QUERY.name {
            return Err(Fault::UnknownCall);
        }
        let query = args.query()?;
        let index = Arc::clone(&self.0);
        let cancel = started.cancel().clone();
        let hits = move || in_batches(index.query(&query, cancel));
        started.stream_with(hits, |item, hits| {
            item.hits(hits);
        });
        Ok(())
    }
}
