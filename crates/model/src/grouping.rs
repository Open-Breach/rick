//! The rows of a list under headers (specs/functions.md *Group by*): which
//! groups there are, in which order, and which rows show under them.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::time::SystemTime;

use types::{Entry, EntryKind};

use crate::listing::{Column, Listing, Sort, SortDir, type_of};

/// What the entries of one group have in common. The order is that of the
/// groups in a list; the UI writes the header.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum GroupKey {
    /// The folders, by size and by type: always the first group.
    Folders,
    /// Names that begin with no letter.
    NoLetter,
    /// Names that begin with this letter, given as a capital.
    Letter(char),
    /// Files of this size.
    Size(SizeBand),
    /// Entries of this time.
    Date(DateBand),
    /// Files of this type, as [`type_of`] names it.
    Type(String),
    /// Entries of which the size or the date is not known: always the last
    /// group.
    Unknown,
}

/// The bands of the groups by size, the smallest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SizeBand {
    /// Nothing.
    Empty,
    /// Under 16 KiB.
    Tiny,
    /// Under 1 MiB.
    Small,
    /// Under 128 MiB.
    Medium,
    /// Under 1 GiB.
    Large,
    /// 1 GiB and more.
    Huge,
}

/// The bands of the groups by date, the latest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DateBand {
    /// Today, or later.
    Today,
    /// Yesterday.
    Yesterday,
    /// The two to six days before today.
    ThisWeek,
    /// The calendar month.
    ThisMonth,
    /// Before all that.
    Earlier,
}

/// When the days begin that the groups by date are told by, in the user's
/// time zone, which only the UI knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Days {
    /// The start of today.
    pub today: SystemTime,
    /// The start of yesterday.
    pub yesterday: SystemTime,
    /// The start of the day six days before today.
    pub week: SystemTime,
    /// The start of the calendar month.
    pub month: SystemTime,
}

impl Default for Days {
    fn default() -> Self {
        Self {
            today: SystemTime::UNIX_EPOCH,
            yesterday: SystemTime::UNIX_EPOCH,
            week: SystemTime::UNIX_EPOCH,
            month: SystemTime::UNIX_EPOCH,
        }
    }
}

impl Days {
    fn band(&self, time: SystemTime) -> DateBand {
        if time >= self.today {
            DateBand::Today
        } else if time >= self.yesterday {
            DateBand::Yesterday
        } else if time >= self.week {
            DateBand::ThisWeek
        } else if time >= self.month {
            DateBand::ThisMonth
        } else {
            DateBand::Earlier
        }
    }
}

/// The group of `entry` by `by`.
pub(crate) fn key_of(entry: &Entry, by: Column, days: &Days) -> GroupKey {
    let date = |time: Option<SystemTime>| {
        time.map_or(GroupKey::Unknown, |time| GroupKey::Date(days.band(time)))
    };
    let folder = entry.kind == EntryKind::Dir;
    match by {
        Column::Name => entry
            .name
            .chars()
            .next()
            .filter(|c| c.is_alphabetic())
            .and_then(|c| c.to_uppercase().next())
            .map_or(GroupKey::NoLetter, GroupKey::Letter),
        Column::Type | Column::Size | Column::Items if folder => GroupKey::Folders,
        Column::Type => GroupKey::Type(type_of(entry)),
        Column::Modified => date(entry.modified),
        Column::Created => date(entry.created),
        Column::Accessed => date(entry.accessed),
        Column::Size | Column::Items => match entry.size {
            None => GroupKey::Unknown,
            Some(0) => GroupKey::Size(SizeBand::Empty),
            Some(n) if n < 16 << 10 => GroupKey::Size(SizeBand::Tiny),
            Some(n) if n < 1 << 20 => GroupKey::Size(SizeBand::Small),
            Some(n) if n < 128 << 20 => GroupKey::Size(SizeBand::Medium),
            Some(n) if n < 1 << 30 => GroupKey::Size(SizeBand::Large),
            Some(_) => GroupKey::Size(SizeBand::Huge),
        },
    }
}

/// One group of a [`Grouping`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    /// What its entries have in common.
    pub key: GroupKey,
    /// How many entries it has, shown or not.
    pub count: usize,
    /// Whether its rows are hidden under the header.
    pub collapsed: bool,
    /// The first of its rows among those of the whole list, or where they
    /// would be.
    first: usize,
}

/// A line of a grouped list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Line {
    /// The header of the group with this index.
    Header(usize),
    /// The row with this index; headers are no rows.
    Row(usize),
}

/// A listing's rows in groups. The rows of a collapsed group are left out,
/// as those a filter hides are; a line is a header or a row, and either way
/// round is found by halving, so a list draws only what is in view.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Grouping {
    groups: Vec<Group>,
    /// The rows, as rows of the listing.
    rows: Vec<usize>,
}

impl Grouping {
    /// The rows of `listing` under headers for `by`, in the listing's order
    /// within each group. The groups go from the smallest, the first letter
    /// and the latest date on, or the way of `sort` when it is by the same
    /// column.
    #[must_use]
    pub fn of(
        listing: &Listing,
        by: Column,
        sort: Sort,
        days: &Days,
        collapsed: &BTreeSet<GroupKey>,
    ) -> Self {
        let mut found: BTreeMap<GroupKey, Vec<usize>> = BTreeMap::new();
        for (row, entry) in listing.rows().enumerate() {
            found.entry(key_of(entry, by, days)).or_default().push(row);
        }
        let dated = matches!(by, Column::Modified | Column::Created | Column::Accessed);
        let own = if dated {
            SortDir::Descending
        } else {
            SortDir::Ascending
        };
        let mut found: Vec<(GroupKey, Vec<usize>)> = found.into_iter().collect();
        if sort.by == by && sort.dir != own {
            found.reverse();
            // What has no place in the order keeps its own.
            found.sort_by_key(|(key, _)| match key {
                GroupKey::Folders => 0,
                GroupKey::Unknown => 2,
                _ => 1,
            });
        }
        let mut grouping = Self::default();
        for (key, rows) in found {
            let collapsed = collapsed.contains(&key);
            grouping.groups.push(Group {
                key,
                count: rows.len(),
                collapsed,
                first: grouping.rows.len(),
            });
            if !collapsed {
                grouping.rows.extend(rows);
            }
        }
        grouping
    }

    /// The groups, in order.
    #[must_use]
    pub fn groups(&self) -> &[Group] {
        &self.groups
    }

    /// The rows that show, each as its row in the listing.
    #[must_use]
    pub fn rows(&self) -> &[usize] {
        &self.rows
    }

    /// How many lines the list has: the headers and the rows that show.
    #[must_use]
    pub fn lines(&self) -> usize {
        self.groups.len() + self.rows.len()
    }

    /// What is on this line.
    #[must_use]
    pub fn line(&self, line: usize) -> Option<Line> {
        if line >= self.lines() {
            return None;
        }
        let group = self.headers_before(line + 1) - 1;
        Some(if self.groups[group].first + group == line {
            Line::Header(group)
        } else {
            Line::Row(line - group - 1)
        })
    }

    /// The line the row with this index is on.
    #[must_use]
    pub fn line_of(&self, row: usize) -> usize {
        row + self.groups.partition_point(|group| group.first <= row)
    }

    /// The rows on these lines.
    #[must_use]
    pub fn rows_on(&self, lines: Range<usize>) -> Range<usize> {
        lines.start - self.headers_before(lines.start)..lines.end - self.headers_before(lines.end)
    }

    /// How many of the lines before `line` are headers.
    fn headers_before(&self, line: usize) -> usize {
        // A header is on the line of its rows' first and of the headers
        // before it; both rise from group to group.
        let (mut low, mut high) = (0, self.groups.len());
        while low < high {
            let middle = usize::midpoint(low, high);
            if self.groups[middle].first + middle < line {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        low
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use types::{Attrs, EntryId, ProviderId, VPath};

    use super::*;
    use crate::listing::ViewSpec;

    const DAY: u64 = 86_400;

    fn entry(id: u128, name: &str, size: Option<u64>, modified: Option<u64>) -> Entry {
        Entry {
            id: EntryId::new(ProviderId("t"), id),
            name: name.to_owned(),
            path: VPath::from(format!("/{name}")),
            kind: EntryKind::File,
            size,
            created: None,
            modified: modified.map(at),
            accessed: None,
            attrs: Attrs::empty(),
            mime: None,
        }
    }

    fn folder(id: u128, name: &str) -> Entry {
        Entry {
            kind: EntryKind::Dir,
            ..entry(id, name, None, Some(36 * DAY))
        }
    }

    fn at(seconds: u64) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(seconds)
    }

    /// Day 40 is the ninth of its month.
    fn days() -> Days {
        Days {
            today: at(40 * DAY),
            yesterday: at(39 * DAY),
            week: at(34 * DAY),
            month: at(32 * DAY),
        }
    }

    fn sort(by: Column, dir: SortDir) -> Sort {
        Sort { by, dir }
    }

    fn listing(entries: Vec<Entry>, sort: Sort) -> Listing {
        let mut listing = Listing::new();
        listing.extend(
            entries,
            &ViewSpec {
                sort,
                folders_first: true,
                filter: "",
                types: None,
                show_hidden: false,
                show_system: false,
            },
        );
        listing
    }

    /// The groups with the names in each.
    fn grouped(entries: Vec<Entry>, by: Column, sort: Sort) -> Vec<(GroupKey, Vec<String>)> {
        let listing = listing(entries, sort);
        let grouping = Grouping::of(&listing, by, sort, &days(), &BTreeSet::new());
        grouping
            .groups()
            .iter()
            .map(|group| {
                let names = grouping.rows()[group.first..group.first + group.count]
                    .iter()
                    .filter_map(|row| listing.row(*row).map(|e| e.name.clone()))
                    .collect();
                (group.key.clone(), names)
            })
            .collect()
    }

    #[test]
    fn groups_follow_the_spec_bands() {
        let by_name = sort(Column::Name, SortDir::Ascending);
        let entries = || {
            vec![
                entry(1, "a", Some(0), Some(40 * DAY)),
                entry(2, "b", Some(5 << 20), Some(40 * DAY - 1)),
                entry(3, "c", Some(2 << 30), Some(5 * DAY)),
                folder(4, "d"),
                entry(5, "e", None, None),
                entry(6, "f", Some(7), Some(33 * DAY)),
            ]
        };
        let keys = |by, sort| {
            grouped(entries(), by, sort)
                .into_iter()
                .map(|(key, names)| (key, names.concat()))
                .collect::<Vec<_>>()
        };
        let text = |key, names: &str| (key, names.to_owned());
        assert_eq!(
            keys(Column::Size, by_name),
            [
                text(GroupKey::Folders, "d"),
                text(GroupKey::Size(SizeBand::Empty), "a"),
                text(GroupKey::Size(SizeBand::Tiny), "f"),
                text(GroupKey::Size(SizeBand::Medium), "b"),
                text(GroupKey::Size(SizeBand::Huge), "c"),
                text(GroupKey::Unknown, "e"),
            ]
        );
        let dates = [
            text(GroupKey::Date(DateBand::Today), "a"),
            text(GroupKey::Date(DateBand::Yesterday), "b"),
            text(GroupKey::Date(DateBand::ThisWeek), "d"),
            text(GroupKey::Date(DateBand::ThisMonth), "f"),
            text(GroupKey::Date(DateBand::Earlier), "c"),
            text(GroupKey::Unknown, "e"),
        ];
        assert_eq!(keys(Column::Modified, by_name), dates);
        // Sorted by the same column, the groups go the way of the sort.
        assert_eq!(
            keys(
                Column::Modified,
                sort(Column::Modified, SortDir::Descending)
            ),
            dates
        );
        let [today, yesterday, week, month, earlier, unknown] = dates;
        assert_eq!(
            keys(Column::Modified, sort(Column::Modified, SortDir::Ascending)),
            [earlier, month, week, yesterday, today, unknown]
        );
    }

    #[test]
    fn rows_keep_their_order_inside_their_group() {
        let entries = || {
            vec![
                entry(1, "alpha.txt", Some(3), None),
                entry(2, "Apple.md", Some(9), None),
                entry(3, "7up.txt", Some(1), None),
                entry(4, "émile.txt", Some(2), None),
                folder(5, "attic"),
            ]
        };
        let names = |by, sort| {
            grouped(entries(), by, sort)
                .into_iter()
                .map(|(key, names)| (key, names.join(" ")))
                .collect::<Vec<_>>()
        };
        let by_size = sort(Column::Size, SortDir::Descending);
        assert_eq!(
            names(Column::Name, by_size),
            [
                (GroupKey::NoLetter, "7up.txt".to_owned()),
                (GroupKey::Letter('A'), "attic Apple.md alpha.txt".to_owned()),
                (GroupKey::Letter('É'), "émile.txt".to_owned()),
            ]
        );
        assert_eq!(
            names(Column::Type, by_size),
            [
                (GroupKey::Folders, "attic".to_owned()),
                (GroupKey::Type("MD".to_owned()), "Apple.md".to_owned()),
                (
                    GroupKey::Type("TXT".to_owned()),
                    "alpha.txt émile.txt 7up.txt".to_owned()
                ),
            ]
        );
    }

    /// Every line is a header or a row and every row has its line, with
    /// the rows of a collapsed group left out, at either end of the list
    /// and beside another one too.
    #[test]
    fn lines_and_rows_lead_to_each_other() {
        let entries = || {
            ["a1", "a2", "b1", "c1", "d1", "d2", "e1"]
                .into_iter()
                .zip(1..)
                .map(|(name, id)| entry(id, name, None, None))
                .collect()
        };
        let by_name = sort(Column::Name, SortDir::Ascending);
        let listing = listing(entries(), by_name);
        for collapsed in ["", "A", "BC", "E", "ACE", "ABCDE"] {
            let keys = collapsed.chars().map(GroupKey::Letter).collect();
            let grouping = Grouping::of(&listing, Column::Name, by_name, &days(), &keys);
            let mut text = String::new();
            let mut rows = 0;
            for line in 0..grouping.lines() {
                match grouping.line(line) {
                    Some(Line::Header(group)) => {
                        let group = &grouping.groups()[group];
                        assert_eq!(group.collapsed, keys.contains(&group.key));
                        if let GroupKey::Letter(letter) = group.key {
                            text.push(letter);
                        }
                    }
                    Some(Line::Row(row)) => {
                        assert_eq!(row, rows, "{collapsed}: rows count up");
                        assert_eq!(grouping.line_of(row), line, "{collapsed}");
                        assert_eq!(grouping.rows_on(line..line + 1), row..row + 1);
                        rows += 1;
                        let entry = listing.row(grouping.rows()[row]);
                        text.push_str(entry.map_or("?", |e| &e.name));
                    }
                    None => panic!("{collapsed}: nothing on line {line}"),
                }
            }
            let expected: String = ["Aa1a2", "Bb1", "Cc1", "Dd1d2", "Ee1"]
                .into_iter()
                .map(|group| {
                    if collapsed.contains(&group[..1]) {
                        &group[..1]
                    } else {
                        group
                    }
                })
                .collect();
            assert_eq!(text, expected);
            assert_eq!(rows, grouping.rows().len());
            assert_eq!(grouping.line(grouping.lines()), None);
            assert_eq!(grouping.rows_on(0..grouping.lines()), 0..rows);
        }
    }
}
