//! A tab's listing: the entries a provider streamed, and the view over them
//! (filtered, sorted, grouped) that the list shows.

use std::cmp::Ordering;
use std::collections::{BTreeSet, HashMap};
use std::time::{Duration, SystemTime};

use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use types::{Attrs, Entry, EntryId, EntryKind};

use crate::memo::{Memo, Revision};

/// Views above this many rows sort on the compute pool.
const PARALLEL_SORT_FROM: usize = 4096;

/// How a tab shows its entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ViewMode {
    /// Name and icon only, in wrapping columns.
    List,
    /// Sortable columns; the default.
    Details,
    /// Expandable folders inline.
    Tree,
    /// A grid of icons or thumbnails.
    Icons(IconSize),
}

/// Cell size of the icon view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IconSize {
    /// Small.
    Small,
    /// Medium.
    Medium,
    /// Large.
    Large,
    /// Extra large.
    ExtraLarge,
}

/// A sortable, groupable column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Column {
    /// The entry name.
    Name,
    /// The file type as text.
    Type,
    /// Last modification time.
    Modified,
    /// Creation time.
    Created,
    /// Last access time.
    Accessed,
    /// Size in bytes.
    Size,
    /// Entry count of folders.
    Items,
}

impl Column {
    /// Every column, in default display order.
    pub const ALL: [Column; 7] = [
        Column::Name,
        Column::Type,
        Column::Modified,
        Column::Created,
        Column::Accessed,
        Column::Size,
        Column::Items,
    ];
}

/// Sort direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SortDir {
    /// A to Z, small to large, old to new.
    Ascending,
    /// The reverse.
    Descending,
}

/// A column and a direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sort {
    /// The column sorted on.
    pub by: Column,
    /// The direction.
    pub dir: SortDir,
}

/// What the view shows and in which order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ViewSpec<'a> {
    /// Sort column and direction.
    pub sort: Sort,
    /// Folders above files whatever the sort.
    pub folders_first: bool,
    /// Name must contain this, case-insensitively; empty shows all.
    pub filter: &'a str,
    /// Only entries of these types (as [`type_of`] names them), when a
    /// type filter is on; `None` shows every type.
    pub types: Option<&'a BTreeSet<String>>,
    /// Show entries flagged hidden.
    pub show_hidden: bool,
    /// Show entries flagged system.
    pub show_system: bool,
}

/// A group header and the view rows under it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    /// The header text.
    pub label: String,
    /// Indices into the entries, in view order.
    pub rows: Vec<usize>,
}

/// How many folders and files there are, and the files' total size.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Counts {
    /// The folders.
    pub folders: usize,
    /// Everything else.
    pub files: usize,
    /// The sum of the files' sizes.
    pub bytes: u64,
}

impl Counts {
    fn of<'a>(entries: impl Iterator<Item = &'a Entry>) -> Self {
        entries.fold(Self::default(), |mut counts, entry| {
            if is_dir(entry) {
                counts.folders += 1;
            } else {
                counts.files += 1;
                counts.bytes += entry.size.unwrap_or(0);
            }
            counts
        })
    }
}

/// The entries of one location and the view over them.
#[derive(Debug, Clone, Default)]
pub struct Listing {
    entries: Vec<Entry>,
    index: HashMap<EntryId, usize>,
    /// Indices into `entries`, filtered and sorted.
    view: Vec<usize>,
    /// Whether the provider has delivered the last batch.
    pub complete: bool,
    /// The state of the entries and the view: a new one after every change.
    revision: Revision,
    /// The counts of the view.
    counts: Memo<Revision, Counts>,
    /// The counts without the filter, with the two flags they are for.
    all_counts: Memo<(Revision, bool, bool), Counts>,
}

impl Listing {
    /// An empty, incomplete listing.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Forgets everything; the listing is incomplete again.
    pub fn clear(&mut self) {
        self.entries.clear();
        self.index.clear();
        self.view.clear();
        self.complete = false;
        self.revision = Revision::next();
    }

    /// The state of the entries and the view.
    pub(crate) fn revision(&self) -> Revision {
        self.revision
    }

    /// The counts of the visible rows, counted once per change of them.
    #[must_use]
    pub fn counts(&self) -> Counts {
        *self.counts.get(self.revision, || Counts::of(self.rows()))
    }

    /// The counts of what [`unfiltered`](Self::unfiltered) lists, counted
    /// once per change of the entries.
    #[must_use]
    pub fn unfiltered_counts(&self, hidden: bool, system: bool) -> Counts {
        *self.all_counts.get((self.revision, hidden, system), || {
            Counts::of(self.unfiltered(hidden, system))
        })
    }

    /// Every entry known, in arrival order.
    #[must_use]
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// Number of entries known, visible or not.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// `true` when nothing is known.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The entry with this id, if known.
    #[must_use]
    pub fn get(&self, id: EntryId) -> Option<&Entry> {
        self.index.get(&id).map(|&i| &self.entries[i])
    }

    /// The visible entries in view order.
    pub fn rows(&self) -> impl Iterator<Item = &Entry> + '_ {
        self.view.iter().map(|&i| &self.entries[i])
    }

    /// The visible row at `index` in view order.
    #[must_use]
    pub fn row(&self, index: usize) -> Option<&Entry> {
        self.view.get(index).map(|&i| &self.entries[i])
    }

    /// Ids of the visible entries in view order.
    #[must_use]
    pub fn row_ids(&self) -> Vec<EntryId> {
        self.rows().map(|e| e.id).collect()
    }

    /// Number of visible rows.
    #[must_use]
    pub fn row_count(&self) -> usize {
        self.view.len()
    }

    /// Adds a batch from the provider. Entries already known by id are
    /// replaced. The visible ones are merged into the view in order, which
    /// costs one pass over the view rather than a sort.
    pub fn extend(&mut self, batch: Vec<Entry>, spec: &ViewSpec<'_>) {
        self.revision = Revision::next();
        let mut fresh = Vec::with_capacity(batch.len());
        for entry in batch {
            let entry = unmeasured(entry);
            if let Some(&existing) = self.index.get(&entry.id) {
                self.entries[existing] = entry;
                if passes(&self.entries[existing], spec) && !self.view.contains(&existing) {
                    fresh.push(existing);
                }
                continue;
            }
            let position = self.entries.len();
            self.index.insert(entry.id, position);
            let visible = passes(&entry, spec);
            self.entries.push(entry);
            if visible {
                fresh.push(position);
            }
        }
        if fresh.is_empty() {
            return;
        }
        let entries = &self.entries;
        fresh.sort_by(|&a, &b| compare(&entries[a], &entries[b], spec));
        let mut merged = Vec::with_capacity(self.view.len() + fresh.len());
        let (mut i, mut j) = (0, 0);
        while i < self.view.len() && j < fresh.len() {
            if compare(&entries[self.view[i]], &entries[fresh[j]], spec) == Ordering::Greater {
                merged.push(fresh[j]);
                j += 1;
            } else {
                merged.push(self.view[i]);
                i += 1;
            }
        }
        merged.extend_from_slice(&self.view[i..]);
        merged.extend_from_slice(&fresh[j..]);
        self.view = merged;
    }

    /// Recomputes the view from scratch, after the sort, filter or hidden
    /// settings changed. Large views sort on the compute pool.
    pub fn refresh_view(&mut self, spec: &ViewSpec<'_>) {
        self.revision = Revision::next();
        let entries = &self.entries;
        let mut view: Vec<usize> = (0..entries.len())
            .filter(|&i| passes(&entries[i], spec))
            .collect();
        if view.len() >= PARALLEL_SORT_FROM {
            runtime::compute::pool()
                .install(|| view.par_sort_by(|&a, &b| compare(&entries[a], &entries[b], spec)));
        } else {
            view.sort_by(|&a, &b| compare(&entries[a], &entries[b], spec));
        }
        self.view = view;
    }

    /// Inserts or replaces one entry, keeping the view in order.
    pub fn upsert(&mut self, entry: Entry, spec: &ViewSpec<'_>) {
        let entry = unmeasured(entry);
        if self.index.contains_key(&entry.id) {
            self.remove(entry.id);
        }
        self.revision = Revision::next();
        let position = self.entries.len();
        self.index.insert(entry.id, position);
        let visible = passes(&entry, spec);
        self.entries.push(entry);
        if visible {
            self.place(position, spec);
        }
    }

    /// Puts the entry at `position` into the view, in order.
    fn place(&mut self, position: usize, spec: &ViewSpec<'_>) {
        let entries = &self.entries;
        let at = self
            .view
            .binary_search_by(|&i| compare(&entries[i], &entries[position], spec))
            .unwrap_or_else(|at| at);
        self.view.insert(at, position);
    }

    /// Gives a folder the size that was counted for it, and the place in
    /// the view that goes with it. The provider's next word on the folder
    /// takes it away again. Returns whether the folder is known.
    pub(crate) fn set_size(&mut self, id: EntryId, bytes: u64, spec: &ViewSpec<'_>) -> bool {
        let Some(&position) = self.index.get(&id) else {
            return false;
        };
        if !is_dir(&self.entries[position]) {
            return false;
        }
        self.revision = Revision::next();
        self.entries[position].size = Some(bytes);
        let shown = self.view.len();
        self.view.retain(|&i| i != position);
        if self.view.len() < shown {
            self.place(position, spec);
        }
        true
    }

    /// Removes one entry. Returns whether it was known.
    pub fn remove(&mut self, id: EntryId) -> bool {
        let Some(position) = self.index.remove(&id) else {
            return false;
        };
        self.revision = Revision::next();
        let last = self.entries.len() - 1;
        self.entries.swap_remove(position);
        self.view.retain(|&i| i != position);
        if position != last {
            // The former last entry now lives at `position`.
            let moved = self.entries[position].id;
            self.index.insert(moved, position);
            for i in &mut self.view {
                if *i == last {
                    *i = position;
                }
            }
        }
        true
    }

    /// The visible rows under headers for `by`. `now` decides the date
    /// buckets. Rows keep their view order within a group.
    #[must_use]
    pub fn groups(&self, by: Column, now: SystemTime) -> Vec<Group> {
        let mut groups: Vec<Group> = Vec::new();
        for &i in &self.view {
            let label = group_label(&self.entries[i], by, now);
            match groups.iter_mut().find(|g| g.label == label) {
                Some(group) => group.rows.push(i),
                None => groups.push(Group {
                    label,
                    rows: vec![i],
                }),
            }
        }
        groups
    }
}

impl Listing {
    /// The entries the view would show without its filter and its type
    /// filter: every known entry, but a hidden one only with `hidden` and
    /// a system one only with `system`. What a count "of the folder"
    /// counts.
    pub fn unfiltered(&self, hidden: bool, system: bool) -> impl Iterator<Item = &Entry> + '_ {
        self.entries.iter().filter(move |entry| {
            (hidden || !entry.attrs.contains(Attrs::HIDDEN))
                && (system || !entry.attrs.contains(Attrs::SYSTEM))
        })
    }

    /// How many entries the view leaves out only because they are hidden:
    /// the ones flagged `HIDDEN` that the rest of `spec` — the filter, the
    /// types, the system flag — would show. Zero while hidden entries are
    /// shown.
    #[must_use]
    pub fn hidden_left_out(&self, spec: &ViewSpec<'_>) -> usize {
        if spec.show_hidden {
            return 0;
        }
        let shown = ViewSpec {
            show_hidden: true,
            ..*spec
        };
        self.entries
            .iter()
            .filter(|entry| entry.attrs.contains(Attrs::HIDDEN) && passes(entry, &shown))
            .count()
    }
}

fn passes(entry: &Entry, spec: &ViewSpec<'_>) -> bool {
    if !spec.show_hidden && entry.attrs.contains(Attrs::HIDDEN) {
        return false;
    }
    if !spec.show_system && entry.attrs.contains(Attrs::SYSTEM) {
        return false;
    }
    if spec
        .types
        .is_some_and(|types| !types.contains(&type_of(entry)))
    {
        return false;
    }
    spec.filter.is_empty() || contains_ignore_case(&entry.name, spec.filter)
}

/// `haystack` contains `needle` ignoring case.
fn contains_ignore_case(haystack: &str, needle: &str) -> bool {
    if needle.is_ascii() && haystack.is_ascii() {
        let needle = needle.as_bytes();
        return haystack
            .as_bytes()
            .windows(needle.len())
            .any(|window| window.eq_ignore_ascii_case(needle));
    }
    haystack.to_lowercase().contains(&needle.to_lowercase())
}

/// The entry as a provider told it, a folder without its size: what a file
/// system gives as one is the size of the folder's own entry, 4 KiB on
/// Linux, and says nothing about what is in it.
fn unmeasured(mut entry: Entry) -> Entry {
    if is_dir(&entry) {
        entry.size = None;
    }
    entry
}

fn is_dir(entry: &Entry) -> bool {
    entry.kind == EntryKind::Dir
}

/// The type text of a folder, as [`type_of`] names it.
pub const FOLDER_TYPE: &str = "Folder";

/// The type text of an entry, as the Type column shows it.
#[must_use]
pub fn type_of(entry: &Entry) -> String {
    match &entry.kind {
        EntryKind::Dir => FOLDER_TYPE.to_owned(),
        EntryKind::Symlink { .. } => "Link".to_owned(),
        EntryKind::Other => "Special".to_owned(),
        EntryKind::File => entry
            .name
            .rsplit_once('.')
            .filter(|(stem, ext)| !stem.is_empty() && !ext.is_empty())
            .map_or_else(|| "File".to_owned(), |(_, ext)| ext.to_uppercase()),
    }
}

/// The extensions of the image types, as the Type column names them.
const IMAGE_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "bmp", "webp", "tif", "tiff", "ico", "heic", "avif", "svg",
];
/// The extensions of the video types.
const VIDEO_EXTENSIONS: &[&str] = &["mp4", "mkv", "mov", "avi", "webm", "m4v"];

/// Whether an entry is media as *Icons view for a folder of media* counts
/// it (SPEC.md, under Functions): a file that is an image or a video by
/// the type its name gives. Audio is not, and nothing is read from disk.
#[must_use]
pub fn is_media(entry: &Entry) -> bool {
    entry.kind == EntryKind::File
        && entry
            .name
            .rsplit_once('.')
            .filter(|(stem, _)| !stem.is_empty())
            .is_some_and(|(_, ext)| {
                // No copy of the name: the rule looks at every file of a
                // folder that may hold 200,000.
                IMAGE_EXTENSIONS
                    .iter()
                    .chain(VIDEO_EXTENSIONS)
                    .any(|known| ext.eq_ignore_ascii_case(known))
            })
}

/// Case-insensitive name order, with case as the tie-break so equal names
/// keep a stable order.
fn name_cmp(a: &str, b: &str) -> Ordering {
    let lower = a
        .chars()
        .flat_map(char::to_lowercase)
        .cmp(b.chars().flat_map(char::to_lowercase));
    lower.then_with(|| a.cmp(b))
}

fn compare(a: &Entry, b: &Entry, spec: &ViewSpec<'_>) -> Ordering {
    if spec.folders_first {
        match (is_dir(a), is_dir(b)) {
            (true, false) => return Ordering::Less,
            (false, true) => return Ordering::Greater,
            _ => {}
        }
    }
    let by_column = match spec.sort.by {
        Column::Name => Ordering::Equal,
        Column::Type => type_of(a).cmp(&type_of(b)),
        Column::Modified => a.modified.cmp(&b.modified),
        Column::Created => a.created.cmp(&b.created),
        Column::Accessed => a.accessed.cmp(&b.accessed),
        // A folder has a size once it was counted, and no provider counts
        // items yet; what is unknown sorts together.
        Column::Size | Column::Items => a.size.cmp(&b.size),
    };
    let by_column = match spec.sort.dir {
        SortDir::Ascending => by_column,
        SortDir::Descending => by_column.reverse(),
    };
    let by_name = name_cmp(&a.name, &b.name);
    let by_name = match (spec.sort.by, spec.sort.dir) {
        (Column::Name, SortDir::Descending) => by_name.reverse(),
        _ => by_name,
    };
    by_column.then(by_name).then_with(|| a.id.cmp(&b.id))
}

fn group_label(entry: &Entry, by: Column, now: SystemTime) -> String {
    match by {
        Column::Name => entry
            .name
            .chars()
            .next()
            .filter(char::is_ascii_alphabetic)
            .map_or_else(|| "#".to_owned(), |c| c.to_ascii_uppercase().to_string()),
        Column::Type => type_of(entry),
        Column::Modified => date_bucket(entry.modified, now),
        Column::Created => date_bucket(entry.created, now),
        Column::Accessed => date_bucket(entry.accessed, now),
        Column::Size | Column::Items => {
            if is_dir(entry) {
                return "Folders".to_owned();
            }
            match entry.size {
                None => "Unknown",
                Some(0) => "Empty",
                Some(n) if n < 16 << 10 => "Tiny",
                Some(n) if n < 1 << 20 => "Small",
                Some(n) if n < 128 << 20 => "Medium",
                Some(n) if n < 1 << 30 => "Large",
                Some(_) => "Huge",
            }
            .to_owned()
        }
    }
}

fn date_bucket(time: Option<SystemTime>, now: SystemTime) -> String {
    const DAY: Duration = Duration::from_hours(24);
    let Some(time) = time else {
        return "Unknown".to_owned();
    };
    let day = |t: SystemTime| {
        t.duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() / DAY.as_secs())
    };
    let (today, that) = (day(now), day(time));
    if that >= today {
        "Today"
    } else if that + 1 == today {
        "Yesterday"
    } else if that + 7 > today {
        "This week"
    } else if that + 31 > today {
        "This month"
    } else {
        "Earlier"
    }
    .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use types::{ProviderId, VPath};

    fn entry(id: u128, name: &str, kind: EntryKind, size: Option<u64>, modified: u64) -> Entry {
        Entry {
            id: EntryId::new(ProviderId("t"), id),
            name: name.to_owned(),
            path: VPath::from(format!("/{name}")),
            kind,
            size,
            created: None,
            modified: Some(SystemTime::UNIX_EPOCH + Duration::from_secs(modified)),
            accessed: None,
            attrs: if name.starts_with('.') {
                Attrs::HIDDEN
            } else {
                Attrs::empty()
            },
            mime: None,
        }
    }

    fn spec(sort: Sort, filter: &str) -> ViewSpec<'_> {
        ViewSpec {
            sort,
            folders_first: true,
            filter,
            types: None,
            show_hidden: false,
            show_system: false,
        }
    }

    #[test]
    fn a_type_filter_keeps_only_the_named_types() {
        let mut listing = Listing::new();
        let sort = by(Column::Name, SortDir::Ascending);
        let types: BTreeSet<String> = ["SVG".to_owned(), "Folder".to_owned()].into();
        let narrowed = ViewSpec {
            types: Some(&types),
            ..spec(sort, "")
        };
        listing.extend(
            vec![
                entry(1, "a.svg", EntryKind::File, Some(1), 0),
                entry(2, "b.png", EntryKind::File, Some(2), 0),
                entry(3, "c.SVG", EntryKind::File, Some(3), 0),
                entry(4, "d", EntryKind::Dir, None, 0),
            ],
            &narrowed,
        );
        assert_eq!(names(&listing), ["d", "a.svg", "c.SVG"]);
        listing.refresh_view(&spec(sort, ""));
        assert_eq!(listing.row_count(), 4, "no filter shows every type");
    }

    fn by(by: Column, dir: SortDir) -> Sort {
        Sort { by, dir }
    }

    fn sample() -> Vec<Entry> {
        vec![
            entry(1, "zeta.txt", EntryKind::File, Some(10), 300),
            entry(2, "Alpha.rs", EntryKind::File, Some(3000), 100),
            entry(3, "docs", EntryKind::Dir, None, 200),
            entry(4, ".hidden", EntryKind::File, Some(1), 400),
            entry(5, "beta.txt", EntryKind::File, Some(20), 500),
        ]
    }

    fn names(listing: &Listing) -> Vec<&str> {
        listing.rows().map(|e| e.name.as_str()).collect()
    }

    #[test]
    fn batches_merge_into_a_sorted_filtered_view() {
        let mut listing = Listing::new();
        let spec = spec(by(Column::Name, SortDir::Ascending), "");
        let mut all = sample();
        let second = all.split_off(3);
        listing.extend(all, &spec);
        assert_eq!(names(&listing), ["docs", "Alpha.rs", "zeta.txt"]);
        listing.extend(second, &spec);
        assert_eq!(
            names(&listing),
            ["docs", "Alpha.rs", "beta.txt", "zeta.txt"]
        );
        assert_eq!(listing.len(), 5, "hidden entries are known but not shown");
        assert_eq!(listing.row_count(), 4);
    }

    #[test]
    fn every_column_sorts_both_ways_with_folders_first() {
        let mut listing = Listing::new();
        listing.extend(sample(), &spec(by(Column::Name, SortDir::Ascending), ""));
        let mut s = spec(by(Column::Name, SortDir::Descending), "");
        listing.refresh_view(&s);
        assert_eq!(
            names(&listing),
            ["docs", "zeta.txt", "beta.txt", "Alpha.rs"]
        );
        s.sort = by(Column::Size, SortDir::Ascending);
        listing.refresh_view(&s);
        assert_eq!(
            names(&listing),
            ["docs", "zeta.txt", "beta.txt", "Alpha.rs"]
        );
        s.sort = by(Column::Size, SortDir::Descending);
        listing.refresh_view(&s);
        assert_eq!(
            names(&listing),
            ["docs", "Alpha.rs", "beta.txt", "zeta.txt"]
        );
        s.sort = by(Column::Modified, SortDir::Ascending);
        listing.refresh_view(&s);
        assert_eq!(
            names(&listing),
            ["docs", "Alpha.rs", "zeta.txt", "beta.txt"]
        );
        s.sort = by(Column::Type, SortDir::Ascending);
        listing.refresh_view(&s);
        assert_eq!(
            names(&listing),
            ["docs", "Alpha.rs", "beta.txt", "zeta.txt"]
        );
        s.folders_first = false;
        s.sort = by(Column::Name, SortDir::Ascending);
        listing.refresh_view(&s);
        assert_eq!(
            names(&listing),
            ["Alpha.rs", "beta.txt", "docs", "zeta.txt"]
        );
        s.show_hidden = true;
        listing.refresh_view(&s);
        assert_eq!(names(&listing)[0], ".hidden");
    }

    #[test]
    fn filter_is_case_insensitive_and_upsert_remove_keep_order() {
        let mut listing = Listing::new();
        let s = spec(by(Column::Name, SortDir::Ascending), "ETA");
        listing.extend(sample(), &s);
        assert_eq!(names(&listing), ["beta.txt", "zeta.txt"]);

        listing.upsert(entry(6, "Theta.md", EntryKind::File, Some(1), 1), &s);
        assert_eq!(names(&listing), ["beta.txt", "Theta.md", "zeta.txt"]);
        listing.upsert(entry(5, "beta.txt", EntryKind::File, Some(99), 1), &s);
        assert_eq!(
            listing
                .get(EntryId::new(ProviderId("t"), 5))
                .and_then(|e| e.size),
            Some(99)
        );
        assert!(listing.remove(EntryId::new(ProviderId("t"), 1)));
        assert!(!listing.remove(EntryId::new(ProviderId("t"), 1)));
        assert_eq!(names(&listing), ["beta.txt", "Theta.md"]);
        assert_eq!(listing.len(), 5);
        // Every surviving id still resolves to the right entry.
        for e in listing.entries() {
            assert_eq!(listing.get(e.id).map(|x| &x.name), Some(&e.name));
        }
    }

    /// Issue 149: sorting by Modified sorts the timestamp, never the label
    /// the column shows; equal times fall back to the name; and folders
    /// stay first in both directions while that switch is on.
    #[test]
    fn modified_sorts_by_the_timestamp_with_the_name_as_tiebreak() {
        const DAY: u64 = 24 * 3600;
        // Read as labels, on a day in 2026: "Yesterday", "Aug 24" and
        // "Aug 24 2025" — an order by the text would be another one.
        let now = 1_790_000_000;
        let mut listing = Listing::new();
        let by_modified = |dir| Sort {
            by: Column::Modified,
            dir,
        };
        let descending = by_modified(SortDir::Descending);
        listing.extend(
            vec![
                entry(1, "august.txt", EntryKind::File, Some(1), now - 80 * DAY),
                entry(2, "yesterday.txt", EntryKind::File, Some(1), now - DAY),
                entry(
                    3,
                    "last-year.txt",
                    EntryKind::File,
                    Some(1),
                    now - 400 * DAY,
                ),
                entry(4, "twin-b.txt", EntryKind::File, Some(1), now - 10 * DAY),
                entry(5, "twin-a.txt", EntryKind::File, Some(1), now - 10 * DAY),
                entry(6, "old-folder", EntryKind::Dir, None, now - 900 * DAY),
                entry(7, "new-folder", EntryKind::Dir, None, now - 2 * DAY),
            ],
            &spec(descending, ""),
        );
        assert_eq!(
            names(&listing),
            [
                "new-folder",
                "old-folder",
                "yesterday.txt",
                "twin-a.txt",
                "twin-b.txt",
                "august.txt",
                "last-year.txt",
            ]
        );
        listing.refresh_view(&spec(by_modified(SortDir::Ascending), ""));
        assert_eq!(
            names(&listing),
            [
                "old-folder",
                "new-folder",
                "last-year.txt",
                "august.txt",
                "twin-a.txt",
                "twin-b.txt",
                "yesterday.txt",
            ]
        );
        // Without folders first, they take their place by their time.
        let mixed = ViewSpec {
            folders_first: false,
            ..spec(descending, "")
        };
        listing.refresh_view(&mixed);
        assert_eq!(names(&listing)[0], "yesterday.txt");
        assert_eq!(names(&listing)[1], "new-folder");
        assert_eq!(names(&listing)[6], "old-folder");
    }

    /// Issue 149: what the view leaves out only for being hidden is
    /// counted, for Select all, and the rest of the folder is what a count
    /// "of the folder" counts.
    #[test]
    fn hidden_entries_are_counted_apart_from_what_the_filter_leaves_out() {
        let mut listing = Listing::new();
        let sort = Sort {
            by: Column::Name,
            dir: SortDir::Ascending,
        };
        let hidden = |id, name: &str| {
            let mut e = entry(id, name, EntryKind::File, Some(1), 1);
            e.attrs |= Attrs::HIDDEN;
            e
        };
        listing.extend(
            vec![
                entry(1, "a.txt", EntryKind::File, Some(1), 1),
                entry(2, "b.txt", EntryKind::File, Some(1), 1),
                hidden(3, ".cache"),
                hidden(4, ".secret"),
            ],
            &spec(sort, ""),
        );
        assert_eq!(names(&listing), ["a.txt", "b.txt"]);
        assert_eq!(listing.hidden_left_out(&spec(sort, "")), 2);
        // The filter narrows what counts, as it narrows what is shown.
        assert_eq!(listing.hidden_left_out(&spec(sort, "a")), 1);
        assert_eq!(listing.unfiltered(false, false).count(), 2);
        assert_eq!(listing.unfiltered(true, false).count(), 4);
        let shown = ViewSpec {
            show_hidden: true,
            ..spec(sort, "")
        };
        assert_eq!(listing.hidden_left_out(&shown), 0);
    }

    #[test]
    fn groups_follow_the_spec_buckets() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_hours(40 * 24);
        let mut listing = Listing::new();
        let s = spec(by(Column::Name, SortDir::Ascending), "");
        listing.extend(
            vec![
                entry(1, "a", EntryKind::File, Some(0), 40 * 86_400),
                entry(2, "b", EntryKind::File, Some(5 << 20), 39 * 86_400),
                entry(3, "c", EntryKind::File, Some(2 << 30), 5 * 86_400),
                entry(4, "d", EntryKind::Dir, None, 36 * 86_400),
            ],
            &s,
        );
        let labels = |by| {
            listing
                .groups(by, now)
                .into_iter()
                .map(|g| (g.label, g.rows.len()))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            labels(Column::Size),
            [
                ("Folders".into(), 1),
                ("Empty".into(), 1),
                ("Medium".into(), 1),
                ("Huge".into(), 1)
            ]
        );
        assert_eq!(
            labels(Column::Modified),
            [
                ("This week".into(), 1),
                ("Today".into(), 1),
                ("Yesterday".into(), 1),
                ("Earlier".into(), 1)
            ]
        );
        assert_eq!(labels(Column::Name).len(), 4);
        assert_eq!(
            type_of(&entry(9, "x.tar.gz", EntryKind::File, None, 0)),
            "GZ"
        );
        assert_eq!(
            type_of(&entry(9, "Makefile", EntryKind::File, None, 0)),
            "File"
        );
    }

    #[test]
    fn large_views_sort_in_parallel_and_match_the_serial_order() {
        let mut listing = Listing::new();
        let s = spec(by(Column::Size, SortDir::Descending), "");
        let entries: Vec<Entry> = (0..10_000u64)
            .map(|i| {
                entry(
                    u128::from(i),
                    &format!("f{}", (i * 7919) % 10_000),
                    EntryKind::File,
                    Some((i * 31) % 977),
                    i,
                )
            })
            .collect();
        listing.extend(entries, &s);
        let merged = listing.row_ids();
        listing.refresh_view(&s);
        assert_eq!(listing.row_ids(), merged);
        let sizes: Vec<u64> = listing.rows().filter_map(|e| e.size).collect();
        assert!(sizes.windows(2).all(|w| w[0] >= w[1]));
    }
}
