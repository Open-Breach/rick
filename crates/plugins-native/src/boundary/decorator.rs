//! A plugin's decorators.

use std::sync::Arc;

use ext::{ColumnDef, DecorateCtx, Decoration, Decorator, PanelSection};
use plugin_abi::contract::{
    BATCH, DECORATOR_APPLIES_TO, DECORATOR_DECORATE, DECORATOR_INVALIDATE,
    DECORATOR_INVALIDATED_BY, DECORATOR_PANEL,
};
use plugin_abi::link::{self, Said};
use types::{CancelToken, Entry, EntryId, ExtId, Location};

use super::jobs::Jobs;

/// A decorator of a plugin.
pub(super) struct Remote {
    id: ExtId,
    columns: Vec<ColumnDef>,
    object: link::Remote,
}

impl Remote {
    pub(super) fn new(id: ExtId, columns: Vec<ColumnDef>, object: link::Remote) -> Self {
        Self {
            id,
            columns,
            object,
        }
    }

    /// Hands over one piece of the entries.
    fn piece(&self, entries: &[Entry], ctx: &DecorateCtx) -> Vec<(EntryId, Decoration)> {
        let over = CancelToken::new();
        let (later, ended) = (ctx.clone(), over.clone());
        let started = self.object.start(
            &DECORATOR_DECORATE,
            |args| {
                args.location("at", &ctx.location);
                args.entries("entries", entries);
                args.object("jobs", Arc::new(Jobs(ctx.jobs.clone())));
            },
            |answer| answer.decorations("decorations"),
            move |said| match said {
                Said::Item(item) => {
                    if let Ok(decorations) = item.decorations("decorations") {
                        later.publish(decorations);
                    }
                }
                Said::Progress(_) => {}
                Said::Done(_) | Said::Failed(_) => ended.cancel(),
            },
        );
        match started {
            Ok((decorations, asking)) => {
                // Something is still to come, for as long as it is wanted.
                if asking.runs() {
                    let cancel = ctx.cancel.clone();
                    ext::runtime::handle().spawn(async move {
                        tokio::select! {
                            () = cancel.cancelled() => {}
                            () = over.cancelled() => {}
                        }
                        drop(asking);
                    });
                }
                decorations
            }
            Err(fault) => {
                tracing::warn!(plugin = self.id.0, %fault, "a folder is not decorated");
                Vec::new()
            }
        }
    }
}

impl Decorator for Remote {
    fn id(&self) -> ExtId {
        self.id
    }

    fn applies_to(&self, loc: &Location) -> bool {
        let yes = self.object.call(
            &DECORATOR_APPLIES_TO,
            |args| args.location("at", loc),
            |answer| Ok(answer.bool("yes")),
        );
        yes.unwrap_or(false)
    }

    fn columns(&self) -> &[ColumnDef] {
        &self.columns
    }

    fn decorate(&self, entries: &[Entry], ctx: &DecorateCtx) -> Vec<(EntryId, Decoration)> {
        if entries.is_empty() {
            // Asked for an empty folder too, which some want to know of.
            return self.piece(entries, ctx);
        }
        let pieces = entries.chunks(BATCH);
        pieces.flat_map(|piece| self.piece(piece, ctx)).collect()
    }

    fn panel(&self, entry: &Entry) -> Option<PanelSection> {
        let section = self.object.call(
            &DECORATOR_PANEL,
            |args| args.entries("entry", std::slice::from_ref(entry)),
            |mut answer| {
                let there = answer.given("panel");
                there.then(|| answer.panel("panel")).transpose()
            },
        );
        section.unwrap_or_else(|fault| {
            tracing::debug!(plugin = self.id.0, %fault, "no section in the info panel");
            None
        })
    }

    fn invalidates_on(&self, loc: &Location) -> Vec<Location> {
        let locations = self.object.call(
            &DECORATOR_INVALIDATED_BY,
            |args| args.location("at", loc),
            |mut answer| Ok(answer.locations("locations")),
        );
        locations.unwrap_or_default()
    }

    fn invalidate(&self, loc: &Location) {
        let _ = self.object.call(
            &DECORATOR_INVALIDATE,
            |args| args.location("at", loc),
            |_| Ok(()),
        );
    }
}
