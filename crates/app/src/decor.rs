//! What the decorators of a pane are handed and when: the entries of a big
//! folder piece by piece, one message each, so that [`App::poll`] looks at
//! its time budget in between; and what follows when a decorator says that
//! it changed ([`Decorator::on_change`]).

use std::sync::Arc;

use ext::{DecorateCtx, Decorator};
use model::PaneId;
use types::Entry;

use crate::{App, Event, Mailbox, Msg};

/// How many entries a decorator is handed at once.
pub(crate) const PIECE: usize = 1024;

/// Entries that are still to be handed to decorators.
pub(crate) struct Walk {
    pane: PaneId,
    generation: u64,
    decorators: Vec<Arc<dyn Decorator>>,
    over: Over,
}

/// What a [`Walk`] goes over.
pub(crate) enum Over {
    /// What is left of these.
    Entries(std::vec::IntoIter<Entry>),
    /// The folder's own entries as they are listed when their turn comes,
    /// from this position on; given up once the pane is decorated again,
    /// which `round` counts.
    Listing { from: usize, round: u64 },
    /// The same with those of the expanded folders.
    Tab { from: usize },
}

/// Has each of `decorators` leave a message when it changed.
pub(crate) fn follow_decorators(decorators: &[Arc<dyn Decorator>], mailbox: &Mailbox) {
    for decorator in decorators {
        let mailbox = mailbox.clone();
        decorator.on_change(Arc::new(move || {
            mailbox.send(Msg::Decorators);
        }));
    }
}

impl App {
    /// Runs `decorators` over `entries`: the first piece now, the others in
    /// the messages that follow. Those that do not look at the entries are
    /// called once, without any.
    pub(crate) fn decorate_with(
        &mut self,
        pane: PaneId,
        decorators: &[Arc<dyn Decorator>],
        entries: &[Entry],
        events: &mut Vec<Event>,
    ) {
        let (now, later) = entries.split_at(entries.len().min(PIECE));
        self.hand_over(pane, decorators, now, events);
        if !later.is_empty() {
            let over = Over::Entries(Vec::from(later).into_iter());
            self.queue_walk(pane, readers(decorators), over);
        }
    }

    /// Runs the pane's decorators over the folder's entries again.
    pub(crate) fn decorate_again(&mut self, pane: PaneId, events: &mut Vec<Event>) {
        let Some(live) = self.live.get_mut(&pane) else {
            return;
        };
        live.round += 1;
        let (decorators, round) = (live.decorators.clone(), live.round);
        self.walk_from_the_top(pane, decorators, Over::Listing { from: 0, round }, events);
    }

    /// Calls the decorators that take no entries, and starts the walk of
    /// the others.
    fn walk_from_the_top(
        &mut self,
        pane: PaneId,
        decorators: Vec<Arc<dyn Decorator>>,
        over: Over,
        events: &mut Vec<Event>,
    ) {
        let (reading, rest): (Vec<_>, Vec<_>) = decorators
            .into_iter()
            .partition(|decorator| decorator.reads_entries());
        self.hand_over(pane, &rest, &[], events);
        let Some(live) = self.live.get(&pane) else {
            return;
        };
        if !reading.is_empty() {
            let generation = live.generation;
            self.walk(
                Walk {
                    pane,
                    generation,
                    decorators: reading,
                    over,
                },
                events,
            );
        }
    }

    fn queue_walk(&mut self, pane: PaneId, decorators: Vec<Arc<dyn Decorator>>, over: Over) {
        let Some(live) = self.live.get(&pane) else {
            return;
        };
        if !decorators.is_empty() {
            let walk = Walk {
                pane,
                generation: live.generation,
                decorators,
                over,
            };
            self.send_walk(walk);
        }
    }

    fn send_walk(&mut self, walk: Walk) {
        if self.mailbox.send(Msg::Decorate(walk)) {
            self.walks += 1;
        }
    }

    /// The next piece of a walk had its turn in the mailbox.
    pub(crate) fn walk_on(&mut self, walk: Walk, events: &mut Vec<Event>) {
        self.walks -= 1;
        self.walk(walk, events);
    }

    /// Hands over one piece and sends the rest on its way.
    fn walk(&mut self, mut walk: Walk, events: &mut Vec<Event>) {
        let Some(live) = self.live.get(&walk.pane) else {
            return;
        };
        if live.generation != walk.generation {
            return;
        }
        let tab = self.model.active_tab(walk.pane).map(|(_, tab)| tab);
        // A folder without entries is asked about once, with none.
        let (piece, first): (Vec<Entry>, bool) = match &mut walk.over {
            Over::Entries(entries) => (entries.take(PIECE).collect(), false),
            Over::Listing { from, round } => {
                if live.round != *round {
                    return;
                }
                let listed = tab.map_or(&[][..], |tab| tab.listing.entries());
                let piece = listed.iter().skip(*from).take(PIECE).cloned().collect();
                (piece, std::mem::replace(from, *from + PIECE) == 0)
            }
            Over::Tab { from } => {
                let piece = tab
                    .map_or_default(|tab| tab.entries().skip(*from).take(PIECE).cloned().collect());
                (piece, std::mem::replace(from, *from + PIECE) == 0)
            }
        };
        if piece.is_empty() && !first {
            return;
        }
        self.hand_over(walk.pane, &walk.decorators, &piece, events);
        if piece.len() == PIECE {
            self.send_walk(walk);
        }
    }

    /// Runs `decorators` over one piece, records what they answer at once
    /// and routes what they publish later through the mailbox.
    fn hand_over(
        &mut self,
        pane: PaneId,
        decorators: &[Arc<dyn Decorator>],
        piece: &[Entry],
        events: &mut Vec<Event>,
    ) {
        let Some(live) = self.live.get(&pane) else {
            return;
        };
        let generation = live.generation;
        let mut items = Vec::new();
        for decorator in decorators {
            let tx = self.mailbox.clone();
            let ctx = DecorateCtx::new(
                live.key.location.clone(),
                live.cancel.clone(),
                self.decor_jobs.clone(),
                move |late| {
                    tx.send(Msg::Decorated {
                        pane,
                        generation,
                        items: late,
                    });
                },
            );
            let piece = if decorator.reads_entries() {
                piece
            } else {
                &[]
            };
            items.extend(decorator.decorate(piece, &ctx));
        }
        self.decorated(pane, items, events);
    }

    /// Asks the decorators again which of the open folders they apply to:
    /// one said that it changed, or has just come. One that has come to
    /// apply looks at what is listed now, and with the others at what
    /// follows; one that applied before stays, so that it can take back
    /// what it said, and is not run again. Returns whether one with
    /// timelines has come to apply.
    pub(crate) fn ask_decorators(&mut self, events: &mut Vec<Event>) -> bool {
        let mut asked: Vec<(PaneId, Vec<Arc<dyn Decorator>>)> = Vec::new();
        let mut watches = Vec::new();
        for (pane, live) in &mut self.live {
            // What a search found is not decorated.
            if live.key.search.is_some() {
                continue;
            }
            let new: Vec<Arc<dyn Decorator>> = self
                .registry
                .decorators()
                .iter()
                .filter(|decorator| {
                    !live
                        .decorators
                        .iter()
                        .any(|had| Arc::ptr_eq(had, decorator))
                })
                .filter(|decorator| decorator.applies_to(&live.key.location))
                .cloned()
                .collect();
            live.decorators.extend(new.iter().cloned());
            for decorator in &live.decorators {
                for watched in decorator.invalidates_on(&live.key.location) {
                    if !live.watched.contains(&watched) {
                        live.watched.push(watched.clone());
                        watches.push((*pane, live.generation, live.cancel.clone(), watched));
                    }
                }
            }
            if !new.is_empty() {
                asked.push((*pane, new));
            }
        }
        for (pane, generation, cancel, watched) in watches {
            self.watch_invalidation(pane, generation, cancel, &watched);
        }
        let mut timelines = false;
        for (pane, decorators) in asked {
            timelines |= decorators.iter().any(|d| d.offers_timelines());
            // An empty folder is asked about once it is known to be empty.
            let known = self.live.get(&pane).is_some_and(|live| live.complete)
                || self
                    .model
                    .active_tab(pane)
                    .is_some_and(|(_, tab)| tab.entries().next().is_some());
            if known {
                self.walk_from_the_top(pane, decorators, Over::Tab { from: 0 }, events);
            }
        }
        timelines
    }

    /// Reads the timelines again: a source that was not asked has come.
    pub(crate) fn read_timelines_again(&mut self) {
        self.forget_timelines();
        for pane in self.model.all_panes() {
            self.sync_timeline(pane);
        }
    }
}

/// Those of `decorators` that look at the entries.
fn readers(decorators: &[Arc<dyn Decorator>]) -> Vec<Arc<dyn Decorator>> {
    decorators
        .iter()
        .filter(|decorator| decorator.reads_entries())
        .cloned()
        .collect()
}
