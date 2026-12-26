//! The queue of the Icons view's thumbnails.
//!
//! Every cell on screen without a picture is asked for; no more than
//! [`workers`] are drawn at a time, the cells on screen last first, and
//! among those in reading order. What a pane no longer shows is dropped,
//! and cancelled where it already runs. A render that is cancelled keeps
//! its place until its work has really ended — a decoder in the middle of
//! a picture does not stop — so scrolling fast never adds up to more
//! pictures in memory than there are places.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use ext::Previewer;
use model::PaneId;
use types::{CancelToken, Entry, EntryId, ExtId};

/// How many bytes of picture files are drawn at the same time; a larger
/// file is drawn alone. The size of the file is what is known before it is
/// opened, and for the formats that are decoded whole it follows the size
/// of the picture.
const BYTES_AT_ONCE: u64 = 64 * 1024 * 1024;

/// The previewer that starts LibreOffice, a process of several hundred
/// megabytes with one profile.
const OFFICE: ExtId = ExtId("preview-office");

/// The previewer of the 3D models, which reads one STEP file at a time.
const MODELS: ExtId = ExtId("preview-3d");

/// What draws one file at a time. A second one beside it would only hold a
/// place that a picture could have, and come before the file the user has
/// selected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Alone {
    /// LibreOffice.
    Office,
    /// The reader of the STEP files.
    Step,
}

/// How many thumbnails are drawn at a time: one per core, at least two and
/// at most eight.
#[must_use]
pub fn workers() -> usize {
    std::thread::available_parallelism().map_or(2, |n| n.get().clamp(2, 8))
}

/// What draws `entry` one file at a time, when the best of `previewers`
/// for it, as far as its name tells, does.
pub(crate) fn alone(previewers: &[Arc<dyn Previewer>], entry: &Entry) -> Option<Alone> {
    let (_, best) = previewers
        .iter()
        .map(|p| (p.score(entry, &[]), p.id()))
        .max_by_key(|(score, _)| *score)
        .filter(|(score, _)| *score > 0)?;
    let step = || {
        std::path::Path::new(&entry.name)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("stp") || ext.eq_ignore_ascii_case("step"))
    };
    if best == OFFICE {
        Some(Alone::Office)
    } else if best == MODELS && step() {
        Some(Alone::Step)
    } else {
        None
    }
}

/// An entry at a size in pixels.
pub(crate) type Cell = (EntryId, u32);

/// One thumbnail asked for.
#[derive(Debug)]
pub(crate) struct Ask {
    /// The entry as it was when it was asked for.
    pub entry: Entry,
    /// The size in pixels.
    pub size: u32,
    /// The panes that show it.
    panes: BTreeSet<PaneId>,
    /// What draws it, if that draws one file at a time.
    alone: Option<Alone>,
}

impl Ask {
    fn cell(&self) -> Cell {
        (self.entry.id, self.size)
    }

    /// The bytes it counts against [`BYTES_AT_ONCE`]: a video is not read
    /// into memory, so it counts nothing.
    fn bytes(&self) -> u64 {
        if model::is_video(&self.entry) {
            0
        } else {
            self.entry.size.unwrap_or(0)
        }
    }

    /// Whether it draws the same file in the same state.
    fn draws(&self, entry: &Entry) -> bool {
        self.entry.name == entry.name
            && self.entry.modified == entry.modified
            && self.entry.size == entry.size
    }
}

/// One thumbnail being drawn.
#[derive(Debug)]
struct Running {
    ask: Ask,
    /// Stops it; `None` until its job is known.
    cancel: Option<CancelToken>,
    /// Nobody waits for it any more.
    dropped: bool,
}

impl Running {
    fn drop_it(&mut self) {
        self.dropped = true;
        if let Some(cancel) = &self.cancel {
            cancel.cancel();
        }
    }
}

/// What waits and what runs.
#[derive(Debug, Default)]
pub(crate) struct Queue {
    /// What waits; the last is next.
    waiting: Vec<Ask>,
    /// What runs, by ticket.
    running: BTreeMap<u64, Running>,
    tickets: u64,
}

impl Queue {
    /// Asks for `entry` at `size` for `pane`; `alone` is what [`alone`]
    /// says of it.
    pub fn ask(&mut self, pane: PaneId, entry: Entry, size: u32, alone: Option<Alone>) {
        let cell = (entry.id, size);
        let mut panes = BTreeSet::from([pane]);
        for running in self.running.values_mut() {
            if running.dropped || running.ask.cell() != cell {
                continue;
            }
            if running.ask.draws(&entry) {
                running.ask.panes.insert(pane);
                return;
            }
            // The file changed under it: what it draws is out of date.
            panes.append(&mut running.ask.panes);
            running.drop_it();
        }
        if let Some(at) = self.waiting.iter().position(|ask| ask.cell() == cell) {
            panes.append(&mut self.waiting.remove(at).panes);
        }
        self.waiting.push(Ask {
            entry,
            size,
            panes,
            alone,
        });
    }

    /// `pane` shows `cells` without a picture and nothing else: what it
    /// asked for beside them is dropped, and they are drawn next, the first
    /// one first.
    pub fn visible(&mut self, pane: PaneId, cells: &[Cell]) {
        let places: BTreeMap<Cell, usize> = cells
            .iter()
            .enumerate()
            .map(|(i, cell)| (*cell, i))
            .collect();
        self.waiting.retain_mut(|ask| {
            if !places.contains_key(&ask.cell()) {
                ask.panes.remove(&pane);
            }
            !ask.panes.is_empty()
        });
        for running in self.running.values_mut() {
            if !places.contains_key(&running.ask.cell()) {
                running.ask.panes.remove(&pane);
            }
            if running.ask.panes.is_empty() && !running.dropped {
                running.drop_it();
            }
        }
        // The next one is at the end.
        self.waiting.sort_by_key(|ask| {
            std::cmp::Reverse(places.get(&ask.cell()).copied().unwrap_or(usize::MAX))
        });
    }

    /// A previewer came that was not asked for what is being drawn: it is
    /// drawn again, and `alone` says once more what is drawn alone.
    pub fn again(&mut self, alone: impl Fn(&Entry) -> Option<Alone>) {
        for running in self.running.values_mut().filter(|r| !r.dropped) {
            running.drop_it();
            self.waiting.push(Ask {
                entry: running.ask.entry.clone(),
                size: running.ask.size,
                panes: std::mem::take(&mut running.ask.panes),
                alone: None,
            });
        }
        for ask in &mut self.waiting {
            ask.alone = alone(&ask.entry);
        }
    }

    /// The next one to draw, with its ticket, when there is a place for it.
    pub fn next(&mut self, places: usize) -> Option<(u64, &Ask)> {
        if self.running.len() >= places {
            return None;
        }
        let bytes: u64 = self.running.values().map(|r| r.ask.bytes()).sum();
        let at = self.waiting.iter().rposition(|ask| {
            let busy = |alone| self.running.values().any(|r| r.ask.alone == Some(alone));
            !ask.alone.is_some_and(busy)
                && (bytes == 0 || bytes.saturating_add(ask.bytes()) <= BYTES_AT_ONCE)
        })?;
        let ask = self.waiting.remove(at);
        self.tickets += 1;
        let running = self.running.entry(self.tickets).or_insert(Running {
            ask,
            cancel: None,
            dropped: false,
        });
        Some((self.tickets, &running.ask))
    }

    /// The render of `ticket` stops with `cancel`.
    pub fn started(&mut self, ticket: u64, cancel: CancelToken) {
        if let Some(running) = self.running.get_mut(&ticket) {
            running.cancel = Some(cancel);
        }
    }

    /// The work of `ticket` has ended and its place is free. The cell it
    /// drew, unless it was dropped meanwhile.
    pub fn ended(&mut self, ticket: u64) -> Option<Cell> {
        self.running
            .remove(&ticket)
            .filter(|running| !running.dropped)
            .map(|running| running.ask.cell())
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, SystemTime};

    use types::{Attrs, EntryKind, ProviderId, VPath};

    use super::*;

    const A: PaneId = PaneId(1);
    const B: PaneId = PaneId(2);

    fn entry(id: u128, name: &str, size: u64) -> Entry {
        Entry {
            id: EntryId::new(ProviderId("local"), id),
            name: name.to_owned(),
            path: VPath::from(name),
            kind: EntryKind::File,
            size: Some(size),
            created: None,
            modified: Some(SystemTime::UNIX_EPOCH),
            accessed: None,
            attrs: Attrs::empty(),
            mime: None,
        }
    }

    fn cell(id: u128) -> Cell {
        (EntryId::new(ProviderId("local"), id), 80)
    }

    /// Takes every place there is and says which entries have one.
    fn start(queue: &mut Queue, places: usize) -> Vec<(u64, String)> {
        let mut out = Vec::new();
        while let Some((ticket, ask)) = queue.next(places) {
            out.push((ticket, ask.entry.name.clone()));
        }
        for (ticket, _) in &out {
            queue.started(*ticket, CancelToken::new());
        }
        out
    }

    fn names(started: &[(u64, String)]) -> Vec<&str> {
        started.iter().map(|(_, name)| name.as_str()).collect()
    }

    #[test]
    fn the_cells_in_view_come_first_in_reading_order_and_the_others_go() {
        let mut queue = Queue::default();
        for id in 0..6 {
            queue.ask(A, entry(id, &format!("{id}.png"), 1), 80, None);
        }
        queue.visible(A, &(0..6).map(cell).collect::<Vec<_>>());
        let first = start(&mut queue, 2);
        assert_eq!(names(&first), ["0.png", "1.png"]);
        // Scrolled: 4 and 5 stay, 8 and 9 are new.
        for id in 8..10 {
            queue.ask(A, entry(id, &format!("{id}.png"), 1), 80, None);
        }
        queue.visible(A, &[cell(4), cell(5), cell(8), cell(9)]);
        assert!(start(&mut queue, 2).is_empty(), "the places are taken");
        assert_eq!(queue.ended(first[0].0), None, "dropped while it ran");
        assert_eq!(queue.ended(first[1].0), None);
        assert_eq!(
            names(&start(&mut queue, 9)),
            ["4.png", "5.png", "8.png", "9.png"]
        );
    }

    #[test]
    fn a_cell_two_panes_show_is_drawn_once_and_stays_while_one_shows_it() {
        let mut queue = Queue::default();
        queue.ask(A, entry(1, "1.png", 1), 80, None);
        queue.ask(B, entry(1, "1.png", 1), 80, None);
        let started = start(&mut queue, 4);
        assert_eq!(started.len(), 1);
        queue.ask(B, entry(1, "1.png", 1), 80, None);
        assert!(start(&mut queue, 4).is_empty(), "it runs already");
        queue.visible(A, &[]);
        assert_eq!(queue.ended(started[0].0), Some(cell(1)));
    }

    #[test]
    fn a_file_that_changes_while_it_is_drawn_is_drawn_again() {
        let mut queue = Queue::default();
        queue.ask(A, entry(1, "1.png", 1), 80, None);
        let old = start(&mut queue, 4);
        let mut changed = entry(1, "1.png", 1);
        changed.modified = Some(SystemTime::UNIX_EPOCH + Duration::from_secs(1));
        queue.ask(A, changed, 80, None);
        let new = start(&mut queue, 4);
        assert_eq!(new.len(), 1);
        assert_eq!(queue.ended(old[0].0), None, "the old picture is not shown");
        assert_eq!(queue.ended(new[0].0), Some(cell(1)));
    }

    #[test]
    fn what_is_drawn_is_drawn_again_when_a_previewer_comes() {
        let mut queue = Queue::default();
        queue.ask(A, entry(1, "1.docx", 1), 80, None);
        let old = start(&mut queue, 1);
        queue.ask(B, entry(2, "2.docx", 1), 80, None);
        queue.again(|entry| entry.name.ends_with("docx").then_some(Alone::Office));
        assert_eq!(queue.ended(old[0].0), None, "nobody waits for the old one");
        // Both are LibreOffice's now, which draws one at a time.
        let first = start(&mut queue, 4);
        assert_eq!(first.len(), 1);
        assert!(queue.ended(first[0].0).is_some());
        let second = start(&mut queue, 4);
        assert_eq!(second.len(), 1);
        assert!(queue.ended(second[0].0).is_some());
        assert_ne!(first[0].1, second[0].1);
    }

    #[test]
    fn large_pictures_wait_for_each_other_and_videos_do_not() {
        let mut queue = Queue::default();
        let large = BYTES_AT_ONCE;
        for (id, name) in [(1, "1.tif"), (2, "2.tif"), (3, "3.mkv"), (4, "4.mkv")] {
            queue.ask(A, entry(id, name, large), 80, None);
        }
        queue.visible(A, &(1..5).map(cell).collect::<Vec<_>>());
        let started = start(&mut queue, 8);
        assert_eq!(names(&started), ["1.tif", "3.mkv", "4.mkv"]);
        queue.ended(started[0].0);
        assert_eq!(names(&start(&mut queue, 8)), ["2.tif"]);
    }

    #[test]
    fn documents_go_through_libreoffice_one_at_a_time_beside_the_pictures() {
        let mut queue = Queue::default();
        for (id, name) in [(1, "1.docx"), (2, "2.xlsx"), (3, "3.png")] {
            let alone = (id != 3).then_some(Alone::Office);
            queue.ask(A, entry(id, name, 1), 80, alone);
        }
        queue.visible(A, &(1..4).map(cell).collect::<Vec<_>>());
        let started = start(&mut queue, 8);
        assert_eq!(names(&started), ["1.docx", "3.png"]);
        queue.ended(started[0].0);
        assert_eq!(names(&start(&mut queue, 8)), ["2.xlsx"]);
    }

    #[test]
    fn step_files_take_one_place_beside_the_documents_and_the_pictures() {
        let mut queue = Queue::default();
        let files = [
            (1, "1.stp", Some(Alone::Step)),
            (2, "2.step", Some(Alone::Step)),
            (3, "3.docx", Some(Alone::Office)),
            (4, "4.png", None),
        ];
        for (id, name, alone) in files {
            queue.ask(A, entry(id, name, 1), 80, alone);
        }
        queue.visible(A, &(1..5).map(cell).collect::<Vec<_>>());
        let started = start(&mut queue, 8);
        assert_eq!(names(&started), ["1.stp", "3.docx", "4.png"]);
        // Scrolled away: the reader is still at it, so the next one waits.
        queue.visible(A, &[cell(2)]);
        assert_eq!(start(&mut queue, 8), []);
        queue.ended(started[0].0);
        assert_eq!(names(&start(&mut queue, 8)), ["2.step"]);
    }
}
