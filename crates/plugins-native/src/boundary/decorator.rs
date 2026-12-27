//! A plugin's decorators.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use ext::{ColumnDef, DecorateCtx, Decoration, Decorator, PanelSection, Timeline};
use plugin_abi::contract::{
    BATCH, DECORATOR_APPLIES_TO, DECORATOR_DECORATE, DECORATOR_INVALIDATE,
    DECORATOR_INVALIDATED_BY, DECORATOR_PANEL, DECORATOR_TIMELINE,
};
use plugin_abi::link::{self, Said};
use types::{CancelToken, Entry, EntryId, ExtId, Location};

use super::changes::{Changes, Tell, lock};
use super::jobs::Jobs;

/// The panels kept: of the selection in each of a few windows.
const PANELS: usize = 8;

/// What a decorator said of itself when it was registered.
pub(super) struct About {
    pub(super) id: ExtId,
    pub(super) columns: Vec<ColumnDef>,
    /// Whether it knows earlier states of folders.
    pub(super) timelines: bool,
    /// Whether it is handed the entries.
    pub(super) reads_entries: bool,
}

/// A panel's answer and what it was asked for.
struct Panel {
    entry: Entry,
    /// The texts are in it.
    language: String,
    section: Option<PanelSection>,
}

/// The last panels, all asked for after this many changes.
#[derive(Default)]
struct Panels(u64, VecDeque<Panel>);

/// A decorator of a plugin.
pub(super) struct Remote {
    about: About,
    object: link::Remote,
    changes: Arc<Changes>,
    panels: Mutex<Panels>,
}

impl Remote {
    pub(super) fn new(about: About, object: link::Remote) -> Self {
        Self {
            about,
            changes: Changes::of(&object),
            object,
            panels: Mutex::default(),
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
                tracing::warn!(plugin = self.about.id.0, %fault, "a folder is not decorated");
                Vec::new()
            }
        }
    }
}

impl Decorator for Remote {
    fn id(&self) -> ExtId {
        self.about.id
    }

    fn applies_to(&self, loc: &Location) -> bool {
        let yes = self.object.call(
            &DECORATOR_APPLIES_TO,
            |args| args.location("at", loc),
            |answer| Ok(answer.bool("yes")),
        );
        yes.unwrap_or(false)
    }

    fn on_change(&self, tell: Tell) {
        self.changes.follow(tell);
    }

    fn columns(&self) -> &[ColumnDef] {
        &self.about.columns
    }

    fn reads_entries(&self) -> bool {
        self.about.reads_entries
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
        let at = self.changes.count();
        let language = ext::i18n::language();
        {
            let mut panels = lock(&self.panels);
            if panels.0 != at {
                *panels = Panels(at, VecDeque::new());
            }
            let same = |panel: &&Panel| panel.entry == *entry && panel.language == language;
            if let Some(panel) = panels.1.iter().find(same) {
                return panel.section.clone();
            }
        }
        let section = self.object.call(
            &DECORATOR_PANEL,
            |args| args.entries("entry", std::slice::from_ref(entry)),
            |mut answer| {
                let there = answer.given("panel");
                there.then(|| answer.panel("panel")).transpose()
            },
        );
        let section = section.unwrap_or_else(|fault| {
            tracing::debug!(plugin = self.about.id.0, %fault, "no section in the info panel");
            None
        });
        let mut panels = lock(&self.panels);
        // Of an answer that is old already nothing is kept.
        if panels.0 == at {
            panels.1.truncate(PANELS - 1);
            panels.1.push_front(Panel {
                entry: entry.clone(),
                language,
                section: section.clone(),
            });
        }
        section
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
        // The panel may have been about it.
        self.changes.one_more();
    }

    fn offers_timelines(&self) -> bool {
        self.about.timelines
    }

    fn timeline(&self, loc: &Location) -> Option<Timeline> {
        if !self.about.timelines {
            return None;
        }
        let timeline = self.object.call(
            &DECORATOR_TIMELINE,
            |args| args.location("at", loc),
            |mut answer| answer.timeline(),
        );
        timeline.unwrap_or_else(|fault| {
            tracing::warn!(plugin = self.about.id.0, %fault, "the earlier states of a folder were not read");
            None
        })
    }
}
