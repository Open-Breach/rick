//! One sheet in memory: the texts of its cells, packed, and the grid the
//! pane lays out from them.

use std::ops::Range;

use ext::Grid;

/// How many rows a sheet has at most: what Excel and LibreOffice hold.
/// Anything below is not read, and the sheet is cut.
pub const MAX_ROWS: u32 = 1_048_576;

/// How many columns a sheet has at most: what Excel and LibreOffice hold.
/// Anything to the right is not read, and the sheet is cut.
pub const MAX_COLUMNS: u32 = 16_384;

/// How much memory the cells of one sheet take at most. A sheet that needs
/// more shows the rows that fit.
pub const MAX_MEMORY: usize = 256 * 1024 * 1024;

/// The longest text of a cell that is kept, in bytes: a cell holds 32,767
/// characters.
pub const MAX_CELL: usize = 1024 * 1024;

/// One cell with a value: where it stands and where its text is.
#[derive(Debug, Clone, Copy)]
struct Cell {
    row: u32,
    column: u32,
    start: u32,
    len: u32,
}

impl Cell {
    fn at(&self) -> (u32, u32) {
        (self.row, self.column)
    }
}

/// A sheet as it is shown: every value as text, from cell A1 to the last
/// row and column with a value. The empty cells take no memory.
#[derive(Debug, Default)]
pub struct Table {
    header: Vec<String>,
    /// By row, then by column.
    cells: Vec<Cell>,
    text: String,
    rows: usize,
    cut: bool,
}

impl Table {
    /// The number of columns up to the last one with a value, at least one.
    #[must_use]
    pub fn columns(&self) -> usize {
        self.header.len()
    }

    /// Whether the sheet holds more than is shown.
    #[must_use]
    pub fn is_cut(&self) -> bool {
        self.cut
    }

    /// The bytes the cells take.
    #[must_use]
    pub fn memory(&self) -> usize {
        self.text.len() + self.cells.len() * size_of::<Cell>()
    }

    fn text_of(&self, cell: &Cell) -> &str {
        let start = cell.start as usize;
        &self.text[start..start + cell.len as usize]
    }
}

impl Grid for Table {
    /// The columns as a spreadsheet names them: A, B, C.
    fn header(&self) -> &[String] {
        &self.header
    }

    fn rows(&self) -> usize {
        self.rows
    }

    fn cells(&self, range: Range<usize>) -> Vec<Vec<String>> {
        let range = range.start..range.end.min(self.rows);
        let mut from = self
            .cells
            .partition_point(|cell| (cell.row as usize) < range.start);
        range
            .map(|row| {
                let rest = &self.cells[from..];
                let here = rest.partition_point(|cell| cell.row as usize <= row);
                from += here;
                let mut texts = Vec::new();
                for cell in &rest[..here] {
                    texts.resize(cell.column as usize, String::new());
                    texts.push(self.text_of(cell).to_owned());
                }
                texts
            })
            .collect()
    }
}

/// The name of the column at `index` (0 is A) as a spreadsheet writes it.
#[must_use]
pub fn column_name(index: usize) -> String {
    let mut letters = Vec::new();
    let mut left = index + 1;
    while left > 0 {
        left -= 1;
        let letter = u8::try_from(left % 26).unwrap_or_default();
        letters.push(char::from(b'A' + letter));
        left /= 26;
    }
    letters.into_iter().rev().collect()
}

/// Takes the cells of a sheet one by one, within the limits.
#[derive(Debug)]
pub struct Builder {
    table: Table,
    limit: usize,
    /// Every cell came after the one before it, as it should.
    sorted: bool,
}

impl Default for Builder {
    fn default() -> Self {
        Self::new(MAX_MEMORY)
    }
}

impl Builder {
    /// A builder that takes cells until they need `limit` bytes; never more
    /// than [`MAX_MEMORY`].
    #[must_use]
    pub fn new(limit: usize) -> Self {
        Self {
            table: Table::default(),
            limit: limit.min(MAX_MEMORY),
            sorted: true,
        }
    }

    /// Takes the value of a cell; an empty text is an empty cell. Returns
    /// whether the sheet has room for more: once it answers `false` the
    /// rest need not be read.
    pub fn push(&mut self, row: u32, column: u32, text: &str) -> bool {
        if text.is_empty() {
            return true;
        }
        if row >= MAX_ROWS {
            self.table.cut = true;
            return false;
        }
        if column >= MAX_COLUMNS {
            self.table.cut = true;
            return true;
        }
        let text = if text.len() > MAX_CELL {
            self.table.cut = true;
            &text[..text.floor_char_boundary(MAX_CELL)]
        } else {
            text
        };
        let room = self.limit.saturating_sub(self.table.memory());
        let (Ok(start), Ok(len)) = (
            u32::try_from(self.table.text.len()),
            u32::try_from(text.len()),
        ) else {
            return self.full(row);
        };
        if text.len() + size_of::<Cell>() > room {
            return self.full(row);
        }
        let cell = Cell {
            row,
            column,
            start,
            len,
        };
        self.sorted &= self
            .table
            .cells
            .last()
            .is_none_or(|last| last.at() < cell.at());
        self.table.text.push_str(text);
        self.table.cells.push(cell);
        true
    }

    /// The memory is used up in `row`: the table ends with the row before
    /// it, unless that would leave nothing.
    fn full(&mut self, row: u32) -> bool {
        self.table.cut = true;
        if self.sorted {
            let whole = self.table.cells.partition_point(|cell| cell.row < row);
            if whole > 0 {
                self.table.cells.truncate(whole);
            }
        }
        false
    }

    /// The table of what was taken.
    #[must_use]
    pub fn finish(self) -> Table {
        let mut table = self.table;
        if !self.sorted {
            // Two values for one cell: the later one holds.
            table.cells.reverse();
            table.cells.sort_by_key(Cell::at);
            table.cells.dedup_by_key(|cell| cell.at());
        }
        table.rows = table.cells.last().map_or(0, |cell| cell.row as usize + 1);
        let columns = table
            .cells
            .iter()
            .map(|cell| cell.column as usize + 1)
            .max()
            .unwrap_or(0);
        // A sheet without a value has a column A all the same.
        table.header = (0..columns.max(1)).map(column_name).collect();
        table
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_are_named_as_in_a_spreadsheet() {
        for (index, name) in [
            (0, "A"),
            (25, "Z"),
            (26, "AA"),
            (51, "AZ"),
            (52, "BA"),
            (701, "ZZ"),
            (702, "AAA"),
            (16_383, "XFD"),
        ] {
            assert_eq!(column_name(index), name);
        }
    }

    #[test]
    fn a_table_starts_at_a1_and_ends_at_the_last_value() {
        let mut builder = Builder::default();
        assert!(builder.push(2, 1, "x"));
        assert!(builder.push(2, 3, ""));
        assert!(builder.push(4, 2, "y"));
        let table = builder.finish();
        assert_eq!(table.header(), ["A", "B", "C"]);
        assert_eq!(table.rows(), 5);
        assert!(!table.is_cut());
        assert_eq!(
            table.cells(1..9),
            vec![vec![], vec!["", "x"], vec![], vec!["", "", "y"]]
        );
        assert_eq!(table.cells(7..9), Vec::<Vec<String>>::new());
    }

    #[test]
    fn cells_out_of_order_are_put_in_order_and_the_last_value_holds() {
        let mut builder = Builder::default();
        for (row, column, text) in [(3, 0, "d"), (0, 1, "old"), (0, 0, "a"), (0, 1, "new")] {
            assert!(builder.push(row, column, text));
        }
        let table = builder.finish();
        assert_eq!(table.cells(0..1), vec![vec!["a", "new"]]);
        assert_eq!(table.cells(3..4), vec![vec!["d"]]);
    }

    #[test]
    fn a_table_that_is_full_ends_with_a_whole_row_and_says_so() {
        let mut builder = Builder::new(5 * (size_of::<Cell>() + 1));
        let taken = (0..100u32)
            .take_while(|n| builder.push(n / 2, n % 2, "v"))
            .count();
        assert_eq!(taken, 5);
        let table = builder.finish();
        assert!(table.is_cut());
        assert_eq!(table.rows(), 2);
        assert_eq!(table.cells(1..2), vec![vec!["v", "v"]]);
    }

    #[test]
    fn what_lies_outside_a_sheet_is_left_out() {
        let mut builder = Builder::default();
        assert!(builder.push(0, 0, "in"));
        assert!(builder.push(0, MAX_COLUMNS, "right"));
        assert!(!builder.push(MAX_ROWS, 0, "below"));
        let table = builder.finish();
        assert!(table.is_cut());
        assert_eq!((table.rows(), table.columns()), (1, 1));
    }

    #[test]
    fn an_endless_text_is_cut_between_two_characters() {
        let mut builder = Builder::default();
        assert!(builder.push(0, 0, &"東".repeat(MAX_CELL)));
        assert!(builder.push(0, 1, "next"));
        let table = builder.finish();
        assert!(table.is_cut());
        let row = table.cells(0..1).remove(0);
        assert_eq!(row[0].len(), MAX_CELL - MAX_CELL % 3);
        assert_eq!(row[1], "next");
    }
}
