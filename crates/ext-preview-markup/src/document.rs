//! Building an [`ext::Document`] from a stream of block and inline events:
//! the common ground of the Markdown and HTML renderers.

use std::sync::Arc;

use ext::{Block, Document, Image, Inline, Style};

/// How deep containers may be nested: what is nested deeper stands in the
/// innermost one. The pane lays a document out by recursion, so a file must
/// not decide how deep that goes.
const MAX_DEPTH: usize = 32;

/// A container being filled.
#[derive(Debug)]
enum Frame {
    /// The document itself, always the first frame.
    Root(Vec<Block>),
    /// An item of the list below it.
    Item(Vec<Block>),
    /// A quotation.
    Quote(Vec<Block>),
    /// A list whose items are collected one by one.
    List {
        ordered: bool,
        start: u64,
        items: Vec<Vec<Block>>,
    },
    /// A table: header cells, body rows, the row and cell in progress. A
    /// cell holds inlines only: blocks inside one become its lines.
    Table {
        header: Vec<Vec<Inline>>,
        rows: Vec<Vec<Vec<Inline>>>,
        in_head: bool,
        row: Vec<Vec<Inline>>,
        cell: Option<Vec<Inline>>,
        spans: Spans,
    },
}

/// Where the cells of a table that reach over several columns or rows leave
/// room for others.
#[derive(Debug, Default)]
struct Spans {
    /// The number of the row being filled, and whether its tag began it.
    row: usize,
    is_open: bool,
    /// The column after the last cell of the row.
    column: usize,
    /// For each column the first row that no cell above reaches into.
    free_from: Vec<usize>,
    /// For each column whether a cell of any row begins in it.
    begins: Vec<bool>,
}

impl Spans {
    /// The column of the row's next cell, which takes `columns` and `rows`
    /// from there.
    fn place(&mut self, columns: usize, rows: usize) -> usize {
        let taken = self.free_from.iter().skip(self.column);
        let taken = taken.take_while(|free| **free > self.row).count();
        let at = self.column + taken;
        self.column = at.saturating_add(columns.max(1));
        if rows > 1 && at < MAX_COLUMNS {
            let end = self.column.min(MAX_COLUMNS);
            if self.free_from.len() < end {
                self.free_from.resize(end, 0);
            }
            let free = self.row.saturating_add(rows);
            for column in &mut self.free_from[at..end] {
                *column = free.max(*column);
            }
        }
        at
    }

    /// A cell begins at place `at` of its row.
    fn begin(&mut self, at: usize) {
        if self.begins.len() <= at {
            self.begins.resize(at + 1, false);
        }
        self.begins[at] = true;
    }

    /// Takes the places out of `row` that no row has a cell for: a table
    /// laid out in twelve columns may use two.
    fn narrow(&self, row: &mut Vec<Vec<Inline>>) {
        let mut begins = self.begins.iter();
        row.retain(|_| begins.next().is_none_or(|begins| *begins));
    }

    /// The row ends, if there was one: one without cells is a row as well.
    fn end_row(&mut self, has_cells: bool) {
        if has_cells || self.is_open {
            self.row += 1;
        }
        self.is_open = false;
        self.column = 0;
    }
}

/// Cells after this column stand where the one before them ends, as if no
/// cell took more than one place.
const MAX_COLUMNS: usize = 1000;

/// How many empty cells a document may get for the places that others reach
/// over, and no more than one for each byte of its markup; the cells after
/// that move up.
const MAX_EMPTY: usize = 50_000;

/// A link with a longer address is only its text.
const MAX_HREF: usize = 2048;

/// How many bytes the address of a link that goes on after a picture is
/// written again for, in all; the pictures after that are their alt text.
const MAX_REPEATED: usize = 1024 * 1024;

/// A link whose text is being collected.
#[derive(Debug)]
struct Link {
    href: String,
    text: String,
    /// Whether a picture stands for it already.
    pictured: bool,
    /// Whether it began before the cell being filled, around the table.
    around: bool,
}

/// Collects blocks and inlines into a document.
#[derive(Debug)]
pub struct Builder {
    stack: Vec<Frame>,
    /// How many containers are open that [`MAX_DEPTH`] left out of the
    /// stack.
    beyond: usize,
    /// How many tables are open inside the cell being filled.
    inner_tables: usize,
    /// How many more empty cells may be added.
    empty: usize,
    /// Whether something was left out since the last item or quotation began
    /// because it shows nothing.
    emptied: bool,
    inlines: Vec<Inline>,
    style: Style,
    link: Option<Link>,
    /// What went into the addresses of links that pictures divide.
    repeated: usize,
    /// The image whose alt text is being collected, and the text so far.
    image: Option<(String, String)>,
    heading: Option<u8>,
}

impl Default for Builder {
    fn default() -> Self {
        Self::new()
    }
}

impl Builder {
    /// An empty document.
    #[must_use]
    pub fn new() -> Self {
        Self {
            stack: vec![Frame::Root(Vec::new())],
            beyond: 0,
            inner_tables: 0,
            empty: MAX_EMPTY,
            emptied: false,
            inlines: Vec::new(),
            style: Style::empty(),
            link: None,
            repeated: 0,
            image: None,
            heading: None,
        }
    }

    /// An empty document for `len` bytes of markup.
    pub(crate) fn for_markup(len: usize) -> Self {
        Self {
            empty: MAX_EMPTY.min(len),
            ..Self::new()
        }
    }

    /// Adds a block to the innermost container that holds any: straight
    /// inside a list it belongs to the last item, and what stands in a
    /// table outside its cells comes before the table.
    fn push(&mut self, block: Block) {
        for frame in self.stack.iter_mut().rev() {
            match frame {
                Frame::Root(blocks) | Frame::Item(blocks) | Frame::Quote(blocks) => {
                    blocks.push(block);
                    return;
                }
                Frame::List { items, .. } => {
                    match items.last_mut() {
                        Some(item) => item.push(block),
                        None => items.push(vec![block]),
                    }
                    return;
                }
                Frame::Table { .. } => {}
            }
        }
    }

    /// Opens a container, unless that would be too deep.
    fn open(&mut self, frame: Frame) {
        if self.stack.len() > MAX_DEPTH {
            self.beyond += 1;
        } else {
            self.stack.push(frame);
        }
    }

    /// Whether the container that ends is one that was not opened.
    fn ends_beyond(&mut self) -> bool {
        let beyond = self.beyond > 0;
        self.beyond = self.beyond.saturating_sub(1);
        beyond
    }

    /// Closes the innermost container and puts it into the one around it.
    fn close(&mut self) {
        self.end_row();
        self.end_paragraph();
        if self.stack.len() < 2 {
            return;
        }
        match self.stack.pop() {
            Some(Frame::Item(blocks)) => {
                if let Some(Frame::List { items, ordered, .. }) = self.stack.last_mut()
                    // The numbers of the others stay.
                    && (*ordered || !blocks.is_empty() || !self.emptied)
                {
                    items.push(blocks);
                }
            }
            Some(Frame::Quote(blocks)) if blocks.is_empty() => self.emptied = true,
            Some(Frame::Quote(blocks)) => self.push(Block::Quote(blocks)),
            Some(Frame::List {
                ordered,
                start,
                items,
            }) if !items.is_empty() => self.push(Block::List {
                ordered,
                start,
                items,
            }),
            Some(Frame::Table {
                mut header,
                mut rows,
                spans,
                ..
            }) if !header.is_empty() || !rows.is_empty() => {
                if spans.begins.contains(&false) {
                    spans.narrow(&mut header);
                    for row in &mut rows {
                        spans.narrow(row);
                    }
                }
                self.push(Block::Table { header, rows });
            }
            _ => {}
        }
    }

    /// Closes the innermost container `wanted` names and all in it; none
    /// when a container `outside` names is in between, or there is none.
    fn close_to(&mut self, wanted: fn(&Frame) -> bool, outside: fn(&Frame) -> bool) {
        let found = self
            .stack
            .iter()
            .rposition(|frame| wanted(frame) || outside(frame))
            .filter(|at| wanted(&self.stack[*at]));
        if let Some(at) = found {
            while self.stack.len() > at {
                self.close();
            }
        }
    }

    /// Whether a table's cell is open. What starts or ends a block there is
    /// a new line of the cell.
    fn new_line_in_cell(&mut self) -> bool {
        self.end_image();
        if !self.in_cell() {
            return false;
        }
        self.divide_link();
        if let Some(Frame::Table {
            cell: Some(cell), ..
        }) = self.stack.last_mut()
        {
            // The space between two tags is not a line.
            if let Some(Inline::Text { text, .. }) = cell.last()
                && text.trim().is_empty()
            {
                cell.pop();
            }
            if !matches!(cell.last(), None | Some(Inline::Break)) {
                cell.push(Inline::Break);
            }
        }
        true
    }

    /// Whether a cell of a table is being filled.
    fn in_cell(&self) -> bool {
        matches!(self.stack.last(), Some(Frame::Table { cell: Some(_), .. }))
    }

    /// Adds inline text in the current style, into the link text when a
    /// link is open, into the table cell when one is open.
    pub fn text(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        if let Some((_, alt)) = &mut self.image {
            alt.push_str(text);
            return;
        }
        if let Some(link) = &mut self.link {
            link.text.push_str(text);
            return;
        }
        let style = self.style;
        let target = self.inline_target();
        if let Some(Inline::Text {
            text: last,
            style: last_style,
        }) = target.last_mut()
            && *last_style == style
        {
            last.push_str(text);
            return;
        }
        target.push(Inline::Text {
            text: text.to_owned(),
            style,
        });
    }

    /// Where inlines go right now: the open table cell, else the run.
    fn inline_target(&mut self) -> &mut Vec<Inline> {
        if let Some(Frame::Table {
            cell: Some(cell), ..
        }) = self.stack.last_mut()
        {
            return cell;
        }
        &mut self.inlines
    }

    /// Turns a style on.
    pub fn push_style(&mut self, style: Style) {
        self.style |= style;
    }

    /// Turns a style off.
    pub fn pop_style(&mut self, style: Style) {
        self.style &= !style;
    }

    /// A hard line break.
    pub fn line_break(&mut self) {
        if self.link.is_some() {
            self.text(" ");
            return;
        }
        self.inline_target().push(Inline::Break);
    }

    /// Opens a link; its text is what follows until [`Self::end_link`].
    pub fn start_link(&mut self, href: &str) {
        self.end_link();
        if href.len() > MAX_HREF {
            return;
        }
        self.link = Some(Link {
            href: href.to_owned(),
            text: String::new(),
            pictured: false,
            around: false,
        });
    }

    /// A block begins or ends inside the link, which ends it, unless it has
    /// nothing to show yet: then it goes on in the block.
    fn divide_link(&mut self) {
        match &mut self.link {
            Some(link) if !link.pictured && link.text.trim().is_empty() => link.text.clear(),
            _ => self.end_link(),
        }
    }

    /// Closes the link, if one is open. One without a text or a picture
    /// shows nothing: its address is no text to read. It leaves a link with
    /// an empty text, which [`Self::end_paragraph`] and [`Self::end_cell`]
    /// take out.
    pub fn end_link(&mut self) {
        if let Some(Link {
            href,
            text,
            pictured,
            ..
        }) = self.link.take()
        {
            if !text.trim().is_empty() {
                self.inline_target().push(Inline::Link { text, href });
            } else if !pictured {
                self.inline_target().push(nothing());
                // The space between two words.
                self.text(&text);
            }
        }
    }

    /// A picture that shows even inside a link, where [`Self::image`] only
    /// gives the link its alt text.
    pub fn picture(&mut self, alt: &str, source: &str) {
        self.repeated += self.link.as_ref().map_or(0, |link| link.href.len());
        if self.repeated > MAX_REPEATED {
            self.image(alt, source);
            return;
        }
        let href = self.link.as_mut().map(|link| {
            link.pictured |= link.text.trim().is_empty();
            link.href.clone()
        });
        self.end_link();
        self.image(alt, source);
        if let Some(href) = href {
            self.start_link(&href);
            if let Some(link) = &mut self.link {
                link.pictured = true;
            }
        }
    }

    /// Opens a picture whose alt text is what follows until
    /// [`Self::end_image`].
    pub fn start_image(&mut self, source: &str) {
        self.end_image();
        self.image = Some((source.to_owned(), String::new()));
    }

    /// Closes the picture, if one is open.
    pub fn end_image(&mut self) {
        if let Some((source, alt)) = self.image.take() {
            // One that shows, and has no words to stand for it in a link.
            if alt.trim().is_empty() && !is_web(&source) {
                self.picture(&alt, &source);
            } else {
                self.image(&alt, &source);
            }
        }
    }

    /// A picture: on its own when nothing else is in the paragraph, inline
    /// otherwise.
    pub fn image(&mut self, alt: &str, source: &str) {
        let image = Image {
            alt: alt.to_owned(),
            source: source.to_owned(),
            data: None,
        };
        if self.link.is_some() {
            self.text(alt);
            if alt.trim().is_empty() {
                self.inline_target().push(nothing());
            }
            return;
        }
        self.inline_target().push(Inline::Image(image));
    }

    /// Ends the paragraph in progress, if it holds anything: a lone image
    /// becomes a block of its own.
    pub fn end_paragraph(&mut self) {
        if self.new_line_in_cell() {
            return;
        }
        self.divide_link();
        let mut inlines = std::mem::take(&mut self.inlines);
        let cleaned = clean(&mut inlines);
        trim_inlines(&mut inlines);
        if inlines.is_empty() {
            self.emptied |= cleaned;
            return;
        }
        let block = match (inlines.len(), inlines.first()) {
            (1, Some(Inline::Image(image))) => Block::Image(image.clone()),
            _ => Block::Paragraph(inlines),
        };
        if let Some(level) = self.heading.take() {
            let text = match block {
                Block::Paragraph(inlines) => inlines,
                Block::Image(image) => vec![Inline::Image(image)],
                _ => Vec::new(),
            };
            self.push(Block::Heading { level, text });
        } else {
            self.push(block);
        }
    }

    /// Starts a heading of `level` (1 to 6); its text is the paragraph
    /// that follows.
    pub fn start_heading(&mut self, level: u8) {
        self.end_paragraph();
        if !self.in_cell() {
            self.heading = Some(level.clamp(1, 6));
        }
    }

    /// Ends the heading.
    pub fn end_heading(&mut self) {
        self.end_paragraph();
        self.heading = None;
    }

    /// Starts a list.
    pub fn start_list(&mut self, ordered: bool, start: u64) {
        self.end_paragraph();
        if !self.in_cell() {
            self.open(Frame::List {
                ordered,
                start,
                items: Vec::new(),
            });
        }
    }

    /// Starts a list item; one still open ends.
    pub fn start_item(&mut self) {
        self.end_paragraph();
        if self.in_cell() {
            // The mark of the item is not the text of a link around the list.
            let link = self.link.take();
            self.text("• ");
            self.link = link;
            return;
        }
        if self.beyond == 0 {
            self.close_to(
                |frame| matches!(frame, Frame::Item(_)),
                |frame| matches!(frame, Frame::List { .. } | Frame::Table { .. }),
            );
            if !matches!(self.stack.last(), Some(Frame::List { .. })) {
                self.start_list(false, 1);
            }
        }
        self.emptied = false;
        self.open(Frame::Item(Vec::new()));
    }

    /// Ends the list item.
    pub fn end_item(&mut self) {
        self.end_paragraph();
        if !self.in_cell() && !self.ends_beyond() {
            self.close_to(
                |frame| matches!(frame, Frame::Item(_)),
                |frame| matches!(frame, Frame::List { .. } | Frame::Table { .. }),
            );
        }
    }

    /// Ends the list, and an item left open in it.
    pub fn end_list(&mut self) {
        self.end_paragraph();
        if !self.in_cell() && !self.ends_beyond() {
            self.close_to(
                |frame| matches!(frame, Frame::List { .. }),
                |frame| matches!(frame, Frame::Table { .. }),
            );
        }
    }

    /// Starts a quotation.
    pub fn start_quote(&mut self) {
        self.end_paragraph();
        if !self.in_cell() {
            self.emptied = false;
            self.open(Frame::Quote(Vec::new()));
        }
    }

    /// Ends the quotation.
    pub fn end_quote(&mut self) {
        self.end_paragraph();
        if !self.in_cell() && !self.ends_beyond() {
            self.close_to(
                |frame| matches!(frame, Frame::Quote(_)),
                |frame| matches!(frame, Frame::Table { .. }),
            );
        }
    }

    /// A code block.
    pub fn code_block(&mut self, language: Option<&str>, text: &str) {
        self.end_paragraph();
        let text = text.strip_suffix('\n').unwrap_or(text);
        if self.in_cell() {
            let style = self.style;
            self.style |= Style::CODE;
            for line in text.split('\n') {
                self.text(line);
                self.new_line_in_cell();
            }
            self.style = style;
            return;
        }
        self.push(Block::Code {
            language: language
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .map(str::to_owned),
            text: text.to_owned(),
        });
    }

    /// A horizontal rule.
    pub fn rule(&mut self) {
        self.end_paragraph();
        if !self.in_cell() {
            self.push(Block::Rule);
        }
    }

    /// Starts a table. One inside the cell of another becomes lines of that
    /// cell, which tables made for layout lose least by.
    pub fn start_table(&mut self) {
        self.end_paragraph();
        if self.in_cell() {
            self.inner_tables += 1;
        } else {
            self.open(Frame::Table {
                header: Vec::new(),
                rows: Vec::new(),
                in_head: false,
                row: Vec::new(),
                cell: None,
                spans: Spans::default(),
            });
        }
    }

    /// The rows that follow are the header.
    pub fn start_head(&mut self) {
        if self.inner_tables > 0 {
            return;
        }
        self.end_row_group();
        if let Some(Frame::Table { in_head, .. }) = self.stack.last_mut() {
            *in_head = true;
        }
    }

    /// The header is complete.
    pub fn end_head(&mut self) {
        if self.inner_tables > 0 {
            return;
        }
        self.end_row_group();
        if let Some(Frame::Table { in_head, .. }) = self.stack.last_mut() {
            *in_head = false;
        }
    }

    /// A part of the table begins or ends: no cell reaches into the next.
    pub fn end_row_group(&mut self) {
        if self.inner_tables > 0 {
            return;
        }
        self.end_row();
        if let Some(Frame::Table { spans, .. }) = self.stack.last_mut() {
            spans.free_from.clear();
        }
    }

    /// Starts a row.
    pub fn start_row(&mut self) {
        self.end_row();
        if self.inner_tables == 0
            && let Some(Frame::Table { spans, .. }) = self.stack.last_mut()
        {
            spans.is_open = true;
        }
    }

    /// Ends the row, if one has cells.
    pub fn end_row(&mut self) {
        if self.inner_tables > 0 {
            self.end_paragraph();
            return;
        }
        self.end_cell();
        if let Some(Frame::Table {
            header,
            rows,
            in_head,
            row,
            spans,
            ..
        }) = self.stack.last_mut()
        {
            spans.end_row(!row.is_empty());
            if row.is_empty() {
                return;
            }
            let row = std::mem::take(row);
            if *in_head && header.is_empty() {
                *header = row;
            } else {
                rows.push(row);
            }
        }
    }

    /// Starts a cell that takes `columns` and `rows`, one of each or more;
    /// `header` marks a `th`, which makes a first row the header. The places
    /// it reaches over stay empty where another cell comes after them.
    pub fn start_cell(&mut self, header: bool, columns: usize, rows: usize) {
        if self.inner_tables > 0 {
            self.end_paragraph();
            return;
        }
        self.end_cell();
        // A caption, or text that is in no cell.
        self.end_paragraph();
        if let Some(link) = &mut self.link {
            link.around = true;
        }
        if let Some(Frame::Table {
            cell,
            in_head,
            rows: body,
            header: head,
            row,
            spans,
        }) = self.stack.last_mut()
        {
            if header && body.is_empty() && head.is_empty() {
                *in_head = true;
            }
            let at = spans.place(columns, rows);
            if at < MAX_COLUMNS {
                let missing = at.saturating_sub(row.len()).min(self.empty);
                self.empty -= missing;
                row.resize(row.len() + missing, Vec::new());
            }
            spans.begin(row.len());
            *cell = Some(Vec::new());
        }
    }

    /// Ends the cell.
    pub fn end_cell(&mut self) {
        if self.inner_tables > 0 {
            return;
        }
        self.end_image();
        let in_cell = self.in_cell();
        match &self.link {
            // One around the table goes on in the first cell with a text.
            Some(link) if link.around || !in_cell => self.divide_link(),
            _ => self.end_link(),
        }
        if !in_cell {
            return;
        }
        if let Some(Frame::Table { cell, row, .. }) = self.stack.last_mut()
            && let Some(mut cell) = cell.take()
        {
            clean(&mut cell);
            trim_inlines(&mut cell);
            row.push(cell);
        }
    }

    /// Ends the table, and what was left open in it.
    pub fn end_table(&mut self) {
        if self.inner_tables > 0 {
            self.end_paragraph();
            self.inner_tables -= 1;
        } else if !self.ends_beyond() {
            self.close_to(|frame| matches!(frame, Frame::Table { .. }), |_| false);
        }
    }

    /// Closes whatever is open and returns the document.
    #[must_use]
    pub fn finish(mut self) -> Document {
        self.inner_tables = 0;
        while self.stack.len() > 1 {
            self.close();
        }
        self.end_paragraph();
        let blocks = match self.stack.pop() {
            Some(Frame::Root(blocks)) => blocks,
            _ => Vec::new(),
        };
        Document { blocks }
    }
}

/// Stands in a run where a link or a picture of the web shows nothing, until
/// [`clean`].
fn nothing() -> Inline {
    Inline::Link {
        text: String::new(),
        href: String::new(),
    }
}

/// Whether an address is one of the web.
fn is_web(source: &str) -> bool {
    let start = source.get(..6).unwrap_or(source).to_ascii_lowercase();
    ["//", "http:", "https:"]
        .iter()
        .any(|scheme| start.starts_with(scheme))
}

/// Takes what [`nothing`] marks out of a run, with the rest of a line that
/// held nothing else. Whether there was any.
fn clean(inlines: &mut Vec<Inline>) -> bool {
    let mark = nothing();
    let is_empty = |inline: &Inline| *inline == mark;
    if !inlines.iter().any(is_empty) {
        return false;
    }
    let mut kept: Vec<Inline> = Vec::with_capacity(inlines.len());
    let mut left_out = false;
    for mut inline in inlines.drain(..) {
        if is_empty(&inline) {
            // The space between a break and the link is not a line. Looked at
            // once: there may be many links after a long text.
            if !left_out
                && let [.., Inline::Break, Inline::Text { text, .. }] = &kept[..]
                && text.trim().is_empty()
            {
                kept.pop();
            }
            left_out = true;
            continue;
        }
        if left_out && matches!(kept.last(), None | Some(Inline::Break)) {
            match &mut inline {
                Inline::Break => {
                    left_out = false;
                    continue;
                }
                Inline::Text { text, .. } if text.trim().is_empty() => continue,
                Inline::Text { text, .. } => *text = text.trim_start().to_owned(),
                Inline::Link { .. } | Inline::Image(_) => {}
            }
        }
        left_out = false;
        kept.push(inline);
    }
    *inlines = kept;
    true
}

/// Drops leading and trailing whitespace and breaks of a run.
fn trim_inlines(inlines: &mut Vec<Inline>) {
    let blank = |inline: &Inline| match inline {
        Inline::Break => true,
        Inline::Text { text, .. } => text.trim().is_empty(),
        Inline::Link { .. } | Inline::Image(_) => false,
    };
    let Some(last) = inlines.iter().rposition(|inline| !blank(inline)) else {
        inlines.clear();
        return;
    };
    inlines.truncate(last + 1);
    let first = inlines.iter().position(|inline| !blank(inline));
    inlines.drain(..first.unwrap_or(0));
    if let Some(Inline::Text { text, .. }) = inlines.first_mut() {
        *text = text.trim_start().to_owned();
    }
    if let Some(Inline::Text { text, .. }) = inlines.last_mut() {
        text.truncate(text.trim_end().len());
    }
}

/// Every image of a document, for loading their bytes.
pub fn images_mut(document: &mut Document) -> Vec<&mut Image> {
    fn walk<'a>(blocks: &'a mut [Block], out: &mut Vec<&'a mut Image>) {
        for block in blocks {
            match block {
                Block::Image(image) => out.push(image),
                Block::Paragraph(inlines) | Block::Heading { text: inlines, .. } => {
                    inline_images(inlines, out);
                }
                Block::List { items, .. } => {
                    for item in items {
                        walk(item, out);
                    }
                }
                Block::Quote(blocks) => walk(blocks, out),
                Block::Table { header, rows } => {
                    inline_images(header.iter_mut().flatten(), out);
                    inline_images(rows.iter_mut().flatten().flatten(), out);
                }
                Block::Code { .. } | Block::Rule => {}
            }
        }
    }
    fn inline_images<'a>(
        inlines: impl IntoIterator<Item = &'a mut Inline>,
        out: &mut Vec<&'a mut Image>,
    ) {
        for inline in inlines {
            if let Inline::Image(image) = inline {
                out.push(image);
            }
        }
    }
    let mut out = Vec::new();
    walk(&mut document.blocks, &mut out);
    out
}

/// The document shared, as [`ext::Content`] wants it.
#[must_use]
pub fn share(document: Document) -> Arc<Document> {
    Arc::new(document)
}
