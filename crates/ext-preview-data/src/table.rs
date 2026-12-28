//! The first rows of one table in memory: the texts of its cells, packed by
//! column, and the grid the pane lays out from them.

use std::ops::Range;

use ext::Grid;
use ext::i18n::number;

/// How many rows of a table are shown.
pub const MAX_ROWS: usize = 10_000;

/// How many columns are shown: as many as a table of SQLite has at most.
pub const MAX_COLUMNS: usize = 2000;

/// How much memory the cells of one table take at most. A table that needs
/// more shows the rows that fit.
pub const MAX_MEMORY: usize = 256 * 1024 * 1024;

/// The longest text of a cell, in bytes. A longer one shows its size, as a
/// blob does.
pub const MAX_CELL: usize = 1024 * 1024;

/// The cells of one column, one text after the other.
#[derive(Debug, Default, Clone)]
pub(crate) struct Column {
    text: String,
    /// Where each cell ends in `text`.
    ends: Vec<u32>,
}

impl Column {
    /// Adds a cell. [`MAX_MEMORY`] keeps the text far below 4 GiB.
    pub(crate) fn push(&mut self, cell: &str) {
        self.text.push_str(cell);
        self.ends
            .push(u32::try_from(self.text.len()).unwrap_or(u32::MAX));
    }

    pub(crate) fn len(&self) -> usize {
        self.ends.len()
    }

    /// The bytes the cells take.
    pub(crate) fn memory(&self) -> usize {
        self.text.len() + self.ends.len() * size_of::<u32>()
    }

    /// Drops the cells from row `rows` on.
    pub(crate) fn truncate(&mut self, rows: usize) {
        self.ends.truncate(rows);
        let end = self.ends.last().map_or(0, |end| *end as usize);
        self.text.truncate(end);
        self.text.shrink_to_fit();
    }

    fn get(&self, row: usize) -> &str {
        let start = match row.checked_sub(1) {
            Some(before) => self.ends.get(before).copied().unwrap_or_default(),
            None => 0,
        };
        let end = self.ends.get(row).copied().unwrap_or(start);
        self.text
            .get(start as usize..end as usize)
            .unwrap_or_default()
    }
}

/// A table as it is shown: every value as text.
#[derive(Debug, Default)]
pub struct Table {
    pub(crate) header: Vec<String>,
    pub(crate) columns: Vec<Column>,
    pub(crate) rows: usize,
    /// Whether the table goes on after the rows here.
    pub(crate) cut: bool,
}

impl Table {
    /// An empty table with these columns.
    pub(crate) fn new(header: Vec<String>) -> Self {
        Self {
            columns: vec![Column::default(); header.len()],
            header,
            rows: 0,
            cut: false,
        }
    }

    /// Whether the table goes on after the rows here.
    #[must_use]
    pub fn is_cut(&self) -> bool {
        self.cut
    }

    /// The bytes the cells take.
    #[must_use]
    pub fn memory(&self) -> usize {
        self.columns.iter().map(Column::memory).sum()
    }
}

impl Grid for Table {
    fn header(&self) -> &[String] {
        &self.header
    }

    fn rows(&self) -> usize {
        self.rows
    }

    fn cells(&self, range: Range<usize>) -> Vec<Vec<String>> {
        (range.start..range.end.min(self.rows))
            .map(|row| {
                self.columns
                    .iter()
                    .map(|column| column.get(row).to_owned())
                    .collect()
            })
            .collect()
    }
}

/// A byte count as `n B`, `n.n KiB`, `n.n MiB` or `n.n GiB`.
pub(crate) fn format_size(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    // Sizes shown to one decimal; the precision loss is immaterial.
    #[allow(clippy::cast_precision_loss)]
    let value = bytes as f64;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if value < KIB * KIB {
        format!("{} KiB", number(value / KIB, 1))
    } else if value < KIB * KIB * KIB {
        format!("{} MiB", number(value / (KIB * KIB), 1))
    } else {
        format!("{} GiB", number(value / (KIB * KIB * KIB), 1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_table_gives_the_cells_of_a_window() {
        let mut table = Table::new(vec!["a".into(), "b".into()]);
        for row in ["1", "", "drei"] {
            table.columns[0].push(row);
            table.columns[1].push("x");
        }
        table.rows = 3;
        assert_eq!(table.cells(1..9), vec![vec!["", "x"], vec!["drei", "x"]]);
        assert_eq!(table.cells(7..9), Vec::<Vec<String>>::new());
        table.columns[0].truncate(1);
        assert_eq!(table.columns[0].len(), 1);
        table.columns[0].push("neu");
        assert_eq!(table.cells(1..2), vec![vec!["neu", "x"]]);
    }

    #[test]
    fn sizes_have_one_decimal() {
        for (bytes, text) in [
            (0, "0 B"),
            (1023, "1023 B"),
            (1536, "1.5 KiB"),
            (4_404_019, "4.2 MiB"),
            (5 << 30, "5.0 GiB"),
        ] {
            assert_eq!(format_size(bytes), text);
        }
    }
}
