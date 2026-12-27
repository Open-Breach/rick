//! Cells of a table that reach over several columns or rows. The basic HTML
//! reader takes each cell for one place, so what follows such a cell would
//! stand under the wrong heading: pandas writes them for an index of several
//! levels.

use std::borrow::Cow;

const EMPTY: &str = "<td></td>";

/// `html` with an empty cell in each place that a cell reaches over besides
/// its own; no more than `most` of them.
pub fn filled(html: &str, most: usize) -> Cow<'_, str> {
    let lower = html.to_ascii_lowercase();
    if !lower.contains("colspan") && !lower.contains("rowspan") {
        return Cow::Borrowed(html);
    }
    let mut table = Table {
        out: String::with_capacity(html.len()),
        left: most,
        ..Table::default()
    };
    // How many tables are open; one in a cell is no table to the reader.
    let mut depth = 0usize;
    let (mut at, mut copied) = (0, 0);
    while (table.left > 0 || table.after > 0)
        && let Some(found) = lower[at..].find('<')
    {
        at += found;
        let rest = &lower[at..];
        let Some(end) = tag_end(rest) else {
            break;
        };
        let tag = &rest[1..end];
        let (closing, tag) = match tag.strip_prefix('/') {
            Some(tag) => (true, tag),
            None => (false, tag),
        };
        let name = tag.find(|c: char| !c.is_ascii_alphanumeric());
        let name = &tag[..name.unwrap_or(tag.len())];
        if name == "table" && !closing {
            depth += 1;
        }
        if depth == 1 {
            let cell = matches!(name, "td" | "th") && !closing;
            let group = matches!(name, "table" | "thead" | "tbody" | "tfoot");
            if cell || group || name == "tr" {
                table.out.push_str(&html[copied..at]);
                copied = at;
            }
            if cell {
                table.cell(span(tag, "colspan"), span(tag, "rowspan"));
            } else if group || name == "tr" {
                table.end_row();
                table.row = name == "tr" && !closing;
            }
            if group {
                table.below.clear();
            }
        }
        if name == "table" && closing {
            depth = depth.saturating_sub(1);
        }
        at += end + 1;
        if matches!(name, "script" | "style") && !closing {
            let end = lower[at..].find(&format!("</{name}"));
            at = end.map_or(lower.len(), |end| at + end);
        }
    }
    table.out.push_str(&html[copied..]);
    // The last row may have no end.
    table.end_row();
    Cow::Owned(table.out)
}

/// The index of the `>` that ends the tag or comment `text` starts with.
fn tag_end(text: &str) -> Option<usize> {
    if text.starts_with("<!--") {
        return text.find("-->").map(|at| at + 2);
    }
    let mut quote = None;
    text.bytes().position(|b| {
        match quote {
            Some(q) if q == b => quote = None,
            None if matches!(b, b'"' | b'\'') => quote = Some(b),
            _ => {}
        }
        quote.is_none() && b == b'>'
    })
}

/// The number the attribute `name` of a cell gives; 1 for none.
fn span(tag: &str, name: &str) -> usize {
    tag.match_indices(name)
        .filter(|(at, _)| tag[..*at].ends_with(|c: char| c.is_ascii_whitespace() || c == '"'))
        .find_map(|(at, _)| {
            let value = tag[at + name.len()..].trim_start().strip_prefix('=')?;
            let value = value
                .trim_start()
                .trim_start_matches(['"', '\''])
                .trim_start();
            let digits = value.bytes().take_while(u8::is_ascii_digit).count();
            // One too large for a number is cut to what is left anyway.
            Some(value[..digits.min(9)].parse().unwrap_or(1))
        })
        .unwrap_or(1)
        .max(1)
}

/// The table being filled.
#[derive(Default)]
struct Table {
    out: String,
    /// How many cells may still be added.
    left: usize,
    /// For how many more rows a cell above takes the place, by column.
    below: Vec<usize>,
    /// Whether a row is open, and the column its next cell has.
    row: bool,
    column: usize,
    /// How many empty cells go after the last one.
    after: usize,
}

impl Table {
    /// Adds the empty cells that come before one that starts here.
    fn cell(&mut self, columns: usize, rows: usize) {
        self.finish_cell();
        self.row = true;
        while self.below.get(self.column).is_some_and(|rows| *rows > 0) && self.left > 0 {
            self.covered();
        }
        self.after = (columns - 1).min(self.left);
        self.left -= self.after;
        let end = self.column + 1 + self.after;
        if rows > 1 {
            self.below.resize(self.below.len().max(end), 0);
            self.below[self.column..end].fill(rows - 1);
        }
        self.column = end;
    }

    fn finish_cell(&mut self) {
        self.out.push_str(&EMPTY.repeat(self.after));
        self.after = 0;
    }

    /// Goes past a column that a cell above may reach into.
    fn covered(&mut self) {
        if let Some(rows) = self.below.get_mut(self.column) {
            *rows = rows.saturating_sub(1);
        }
        self.out.push_str(EMPTY);
        self.left -= 1;
        self.column += 1;
    }

    fn end_row(&mut self) {
        self.finish_cell();
        while self.row && self.column < self.below.len() && self.left > 0 {
            self.covered();
        }
        self.row = false;
        self.column = 0;
        while self.below.last() == Some(&0) {
            self.below.pop();
        }
    }
}

#[cfg(test)]
mod tests {
    use ext::Block;

    use super::*;

    /// The rows of the only table in `html`, its header first.
    fn table(html: &str) -> Vec<String> {
        let mut document = ext_preview_markup::html::render(&filled(html, 100));
        let Some(Block::Table { mut header, rows }) = document.blocks.pop() else {
            panic!("no table: {html}")
        };
        let row = |cells: &mut Vec<Vec<ext::Inline>>| {
            let cells = cells.drain(..).map(|cell| {
                let blocks = vec![Block::Paragraph(cell)];
                ext::Document { blocks }.text()
            });
            cells.collect::<Vec<_>>().join("|")
        };
        let mut all = vec![row(&mut header)];
        all.extend(rows.into_iter().map(|mut cells| row(&mut cells)));
        all
    }

    #[test]
    fn every_cell_stands_in_its_column() {
        // An index of two levels, as pandas writes it.
        assert_eq!(
            table(
                r#"<style>a > b { c: "d }</style><table border="1"><thead><tr><th></th><th></th><th>sales</th></tr><tr><th>region</th><th>year</th><th></th></tr></thead>
                <tbody><tr><th rowspan="2" valign="top">N</th><th>2024</th><td>1</td></tr>
                <tr><th>2025</th><td>2</td></tr><tr><th>S</th><th>2024</th><td>3</td></tr></tbody></table>"#
            ),
            ["||sales", "region|year|", "N|2024|1", "|2025|2", "S|2024|3"]
        );
        // Columns of two levels.
        assert_eq!(
            table(
                "<table><thead><tr><th></th><th colspan='2'>sales</th><th COLSPAN=2>cost</th></tr><tr><th>year</th><th>1</th><th>2</th><th>1</th><th>2</th></tr></thead></table>"
            ),
            ["|sales||cost|", "year|1|2|1|2"]
        );
        // Both at once, in the last column, and rows without end tags.
        assert_eq!(
            table(
                "<table><tr><th>a<th>b<th>c<th>d<tr><td>1<td rowspan=2 colspan=2>2<td rowspan=3>3<tr><td>4<tr><td>5<tr><td>6"
            ),
            ["a|b|c|d", "1|2||3", "4|||", "5|||", "6"]
        );
        // The next part of the table and the next table start anew; a table
        // in a cell and a comment have no columns.
        assert_eq!(
            table(
                "<table><thead><tr><th rowspan=9>a<th>b</thead><tbody><tr><td data-colspan=2 title='colspan'>1<table><tr><td rowspan=2 colspan=3>x</table><td>2<!-- <td colspan=4>' --></table>"
            ),
            ["a|b", "1\nx|2"]
        );
    }

    #[test]
    fn a_file_does_not_decide_how_many_cells_are_added() {
        for html in [
            "<table><tr><td colspan=1000000000>a<td>b",
            "<table><tr><td rowspan=99999999999999999999>a"
                .repeat(500)
                .as_str(),
            &format!(
                "<table><tr>{}<td rowspan=9 colspan=0>{}",
                "<td>".repeat(20_000),
                "<tr><td>a".repeat(20_000)
            ),
        ] {
            let added = filled(html, 3000).matches(EMPTY).count();
            assert!(added <= 3000, "{added}");
        }
        for html in [
            "<colspan",
            "<td colspan=2",
            "é<td rowspan='",
            "</table></table><td colspan=2>",
        ] {
            assert_eq!(filled(html, 9), html);
        }
        assert!(matches!(filled("<td>a", 9), Cow::Borrowed(_)));
    }
}
