//! A folder that is watched.

use std::sync::Arc;

use ext::{ChangeStream, FsChange, Provider};
use futures::StreamExt as _;
use types::{CancelToken, Error, Location};

use crate::args::{Args, Fault};
use crate::contract::PROVIDER_WATCH;
use crate::link::{Remote, Started};

/// How many changes may be on their way to this side. Beyond them the other
/// side keeps none and has the folder listed again.
const AHEAD: u64 = 1024;

/// Watches a folder of this side. Whether that can be done is known before
/// the call has started: without it the folder is looked at again and again.
pub(super) fn start(
    provider: &Arc<dyn Provider>,
    args: &Args<'_>,
    started: Started,
) -> Result<(), Fault> {
    let changes = provider.watch(args.location("at")?)?;
    started.stream_or_lose(
        changes,
        || FsChange::Rescan,
        |item, change| {
            item.change(change);
        },
    );
    Ok(())
}

/// Watches a folder of the other side.
pub(super) fn watch(
    remote: &Remote,
    at: &Location,
    cancel: &CancelToken,
) -> Result<ChangeStream, Error> {
    let changes = remote.stream_ahead(
        &PROVIDER_WATCH,
        AHEAD,
        |args| args.location("at", at),
        |item| Ok(item.change()),
    );
    let changes = changes.map_err(|fault| match fault {
        Fault::UnknownCall => Error::Unsupported("this provider does not watch"),
        fault => fault.into(),
    })?;
    let provider = at.provider;
    Ok(changes
        .filter_map(move |change| {
            let change = change.inspect_err(|fault| {
                tracing::warn!(provider = provider.0, %fault, "a watch ended");
            });
            std::future::ready(change.ok())
        })
        .take_until(cancel.cancelled())
        .boxed())
}
