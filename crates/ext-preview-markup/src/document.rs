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
    },
}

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
            inlines: Vec::new(),
            style: Style::empty(),
            link: None,
            repeated: 0,
            image: None,
            heading: None,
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
                if let Some(Frame::List { items, .. }) = self.stack.last_mut() {
                    items.push(blocks);
                }
            }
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
            Some(Frame::Table { header, rows, .. }) if !header.is_empty() || !rows.is_empty() => {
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
        self.end_link();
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
        });
    }

    /// Closes the link, if one is open.
    pub fn end_link(&mut self) {
        if let Some(Link {
            href,
            text,
            pictured,
        }) = self.link.take()
        {
            let text = match (text.trim().is_empty(), pictured) {
                (true, true) => return,
                (true, false) => href.clone(),
                (false, _) => text,
            };
            self.inline_target().push(Inline::Link { text, href });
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
            self.image(&alt, &source);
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
        self.end_link();
        let mut inlines = std::mem::take(&mut self.inlines);
        trim_inlines(&mut inlines);
        if inlines.is_empty() {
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
            self.text("• ");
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
            });
        }
    }

    /// The rows that follow are the header.
    pub fn start_head(&mut self) {
        if self.inner_tables > 0 {
            return;
        }
        if let Some(Frame::Table { in_head, .. }) = self.stack.last_mut() {
            *in_head = true;
        }
    }

    /// The header is complete.
    pub fn end_head(&mut self) {
        if self.inner_tables > 0 {
            return;
        }
        self.end_row();
        if let Some(Frame::Table { in_head, .. }) = self.stack.last_mut() {
            *in_head = false;
        }
    }

    /// Starts a row.
    pub fn start_row(&mut self) {
        self.end_row();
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
            ..
        }) = self.stack.last_mut()
            && !row.is_empty()
        {
            let row = std::mem::take(row);
            if *in_head && header.is_empty() {
                *header = row;
            } else {
                rows.push(row);
            }
        }
    }

    /// Starts a cell; `header` marks a `th`, which makes a first row the
    /// header.
    pub fn start_cell(&mut self, header: bool) {
        if self.inner_tables > 0 {
            self.end_paragraph();
            return;
        }
        self.end_cell();
        // A caption, or text that is in no cell.
        self.end_paragraph();
        if let Some(Frame::Table {
            cell,
            in_head,
            rows,
            header: head,
            ..
        }) = self.stack.last_mut()
        {
            if header && rows.is_empty() && head.is_empty() {
                *in_head = true;
            }
            *cell = Some(Vec::new());
        }
    }

    /// Ends the cell.
    pub fn end_cell(&mut self) {
        if self.inner_tables > 0 {
            return;
        }
        self.end_image();
        self.end_link();
        if let Some(Frame::Table { cell, row, .. }) = self.stack.last_mut()
            && let Some(mut cell) = cell.take()
        {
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
