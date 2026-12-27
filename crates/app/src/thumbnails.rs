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

use ext::{Capabilities, Previewer};
use model::PaneId;
use types::{CancelToken, Entry, EntryId, ExtId, Location};
use vfs::Mounts;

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

/// The previewer of the RAW photos, which reads the picture in the file and
/// not what the sensor saw.
const RAW: ExtId = ExtId("preview-raw");

/// The previewer of the HEIC photos, which decodes one whole photo at a time.
const HEIC: ExtId = ExtId("preview-heic");

/// The part of a RAW photo that is read for its thumbnail, as a divisor of
/// its size: a quarter. Of the files of nineteen cameras it was a fifth at
/// most, for those that hold no small picture beside the large one.
const RAW_PART: u64 = 4;

/// What draws an entry, where that says something about when it is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DrawnBy {
    /// LibreOffice.
    Office,
    /// The reader of the STEP files.
    Step,
    /// The reader of the RAW photos.
    Raw,
    /// libheif, which takes several cores for one photo.
    Heic,
}

impl DrawnBy {
    /// Whether it draws one file at a time. A second one beside it would
    /// only hold a place that a picture could have, and come before the file
    /// the user has selected.
    fn is_alone(self) -> bool {
        match self {
            Self::Office | Self::Step | Self::Heic => true,
            Self::Raw => false,
        }
    }
}

/// How many thumbnails are drawn at a time: one per core, at least two and
/// at most eight.
#[must_use]
pub fn workers() -> usize {
    std::thread::available_parallelism().map_or(2, |n| n.get().clamp(2, 8))
}

/// What draws `entry`: the best of `previewers` for it, as far as its name
/// tells. `None` for one that needs no rule of its own. A RAW photo needs
/// one where its provider in `mounts` gives a part of a file; in an archive
/// or the trash it is read, and held, from its start.
pub(crate) fn drawn_by(
    previewers: &[Arc<dyn Previewer>],
    mounts: &Mounts,
    entry: &Entry,
) -> Option<DrawnBy> {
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
    let in_parts = || {
        let loc = Location::new(entry.id.provider, entry.path.clone());
        mounts.resolve(&loc).is_ok_and(|provider| {
            provider.local_path(&loc).is_some()
                || provider.capabilities(&loc).contains(Capabilities::SEEK)
        })
    };
    if best == OFFICE {
        Some(DrawnBy::Office)
    } else if best == MODELS && step() {
        Some(DrawnBy::Step)
    } else if best == RAW && in_parts() {
        Some(DrawnBy::Raw)
    } else if best == HEIC {
        Some(DrawnBy::Heic)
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
    /// What draws it, as [`drawn_by`] says.
    by: Option<DrawnBy>,
}

impl Ask {
    fn cell(&self) -> Cell {
        (self.entry.id, self.size)
    }

    /// The bytes it counts against [`BYTES_AT_ONCE`]: a video is not read
    /// into memory, so it counts nothing, and a RAW photo in part.
    fn bytes(&self) -> u64 {
        let size = self.entry.size.unwrap_or(0);
        if model::is_video(&self.entry) {
            0
        } else if self.by == Some(DrawnBy::Raw) {
            size / RAW_PART
        } else {
            size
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
    /// Asks for `entry` at `size` for `pane`; `by` is what [`drawn_by`]
    /// says of it.
    pub fn ask(&mut self, pane: PaneId, entry: Entry, size: u32, by: Option<DrawnBy>) {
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
            by,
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
    /// drawn again, and `by` says once more what draws what.
    pub fn again(&mut self, by: impl Fn(&Entry) -> Option<DrawnBy>) {
        for running in self.running.values_mut().filter(|r| !r.dropped) {
            running.drop_it();
            self.waiting.push(Ask {
                entry: running.ask.entry.clone(),
                size: running.ask.size,
                panes: std::mem::take(&mut running.ask.panes),
                by: None,
            });
        }
        for ask in &mut self.waiting {
            ask.by = by(&ask.entry);
        }
    }

    /// The next one to draw, with its ticket, when there is a place for it.
    pub fn next(&mut self, places: usize) -> Option<(u64, &Ask)> {
        if self.running.len() >= places {
            return None;
        }
        let bytes: u64 = self.running.values().map(|r| r.ask.bytes()).sum();
        let at = self.waiting.iter().rposition(|ask| {
            let busy = |by| self.running.values().any(|r| r.ask.by == Some(by));
            !ask.by.is_some_and(|by| by.is_alone() && busy(by))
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
        queue.again(|entry| entry.name.ends_with("docx").then_some(DrawnBy::Office));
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
    fn raw_photos_count_with_the_part_that_is_read() {
        let mut queue = Queue::default();
        // As large as those of most cameras, and one larger than any.
        let size = BYTES_AT_ONCE / 2;
        for id in 1..10 {
            let photo = entry(id, &format!("{id}.nef"), size);
            queue.ask(A, photo, 80, Some(DrawnBy::Raw));
        }
        let large = entry(10, "10.nef", 9 * BYTES_AT_ONCE);
        queue.ask(A, large, 80, Some(DrawnBy::Raw));
        queue.visible(A, &(1..11).map(cell).collect::<Vec<_>>());
        let started = start(&mut queue, 9);
        assert_eq!(started.len(), 8);
        for (ticket, _) in &started {
            queue.ended(*ticket);
        }
        assert_eq!(names(&start(&mut queue, 9)), ["9.nef"]);
        // Read by another previewer it may be read whole.
        queue.again(|_| None);
        assert_eq!(start(&mut queue, 9).len(), 1);
    }

    /// A previewer of the name and score given, which opens nothing.
    struct Named(ExtId, u8);

    #[ext::async_trait]
    impl Previewer for Named {
        fn id(&self) -> ExtId {
            self.0
        }
        fn score(&self, entry: &Entry, _sniff: &[u8]) -> u8 {
            if entry.name.contains("txt") {
                0
            } else {
                self.1
            }
        }
        async fn open(
            &self,
            _loc: &Location,
            _provider: Arc<dyn ext::Provider>,
            _cancel: CancelToken,
        ) -> Result<Box<dyn ext::PreviewDoc>, types::Error> {
            Err(types::Error::NotFound)
        }
    }

    #[test]
    fn a_raw_photo_that_is_read_from_its_start_counts_whole() {
        struct Pins;
        impl vfs_rick::Favorites for Pins {
            fn pinned(&self) -> Vec<Location> {
                Vec::new()
            }
        }
        let fake = Arc::new(platform::Fake::new().unwrap_or_else(|e| panic!("{e}")));
        let mounts = Arc::new(Mounts::new());
        mounts.mount(Arc::new(vfs_local::LocalProvider::new(fake.clone())));
        let trash = vfs_rick::RickProvider::new(fake, Arc::new(Pins), Arc::clone(&mounts));
        mounts.mount(Arc::new(trash));
        let raw: Arc<dyn Previewer> = Arc::new(Named(RAW, 2));
        let image: Arc<dyn Previewer> = Arc::new(Named(ExtId("preview-image"), 1));
        let local = entry(1, "/1.nef", 1);
        let mut deleted = local.clone();
        deleted.id = EntryId::new(vfs_rick::PROVIDER_ID, 1);
        let by = |previewers: &[Arc<dyn Previewer>], entry| drawn_by(previewers, &mounts, entry);
        let heic: Arc<dyn Previewer> = Arc::new(Named(HEIC, 3));
        assert_eq!(by(&[heic], &local), Some(DrawnBy::Heic));
        let both = [image, raw];
        assert_eq!(by(&both, &local), Some(DrawnBy::Raw));
        assert_eq!(by(&both, &deleted), None);
        assert_eq!(by(&both[..1], &local), None);
        assert_eq!(by(&both, &entry(1, "/txt", 1)), None);
    }

    #[test]
    fn documents_go_through_libreoffice_one_at_a_time_beside_the_pictures() {
        let mut queue = Queue::default();
        for (id, name) in [(1, "1.docx"), (2, "2.xlsx"), (3, "3.png")] {
            let by = (id != 3).then_some(DrawnBy::Office);
            queue.ask(A, entry(id, name, 1), 80, by);
        }
        queue.visible(A, &(1..4).map(cell).collect::<Vec<_>>());
        let started = start(&mut queue, 8);
        assert_eq!(names(&started), ["1.docx", "3.png"]);
        queue.ended(started[0].0);
        assert_eq!(names(&start(&mut queue, 8)), ["2.xlsx"]);
    }

    #[test]
    fn heic_photos_leave_the_other_places_to_the_pictures() {
        let mut queue = Queue::default();
        for id in 1..=8 {
            queue.ask(
                A,
                entry(id, "photo.heic", 1),
                80,
                (id < 7).then_some(DrawnBy::Heic),
            );
        }
        queue.visible(A, &(1..9).map(cell).collect::<Vec<_>>());
        assert_eq!(start(&mut queue, 8).len(), 3);
    }

    #[test]
    fn step_files_take_one_place_beside_the_documents_and_the_pictures() {
        let mut queue = Queue::default();
        let files = [
            (1, "1.stp", Some(DrawnBy::Step)),
            (2, "2.step", Some(DrawnBy::Step)),
            (3, "3.docx", Some(DrawnBy::Office)),
            (4, "4.png", None),
        ];
        for (id, name, by) in files {
            queue.ask(A, entry(id, name, 1), 80, by);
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
