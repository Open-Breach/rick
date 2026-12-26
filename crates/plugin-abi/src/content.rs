//! What a pane lays out itself, as the structures of the contract, and back:
//! the rows of a table, the entries of an archive, and the blocks of a
//! document.
//!
//! As in [`convert`](crate::convert), what cannot be read is left out, and a
//! kind nobody here knows is what the contract reads it as.

use std::sync::Arc;

use ext::{Block, Buffer, Document, Image, Inline, Listing, ListingEntry, Style};
use types::EntryKind;

use crate::args::{Args, Fault, Pack, time_of, time_parts};
use crate::contract::{
    BLOCK, ENTRY_KIND, INLINE, block, entry_kind, inline, inline_style, listed_given,
};
use crate::convert::lossy;
use crate::raw::{
    RickArray, RickBlock, RickBytes, RickInline, RickListedEntry, RickTableRow, Structure,
};

/// The elements of `array`; none when it is no array of `T`s.
///
/// # Safety
///
/// If it is one, its elements are there while this reads them.
pub(crate) unsafe fn each<T: Structure>(array: RickArray) -> impl Iterator<Item = T> {
    let len = if array.fits(&T::SHAPE) { array.len } else { 0 };
    // SAFETY: it fits, the index is inside, and the caller's word.
    (0..len).map(move |at| unsafe { array.element(at) })
}

// ---------------------------------------------------------------------------
// Tables

impl Pack<'_> {
    /// Rows of a table.
    pub fn table_rows(&mut self, name: &str, rows: Vec<Vec<String>>) {
        self.structures(name, &rows, |pack, row| {
            let cells = row.iter().map(|cell| RickBytes::of(cell.as_bytes()));
            RickTableRow {
                cells: pack.array::<RickBytes>(cells.collect()),
            }
        });
        self.keep(rows);
    }
}

impl Args<'_> {
    /// Rows of a table.
    ///
    /// # Errors
    ///
    /// [`Fault::Bad`] when there are none to read.
    pub fn table_rows(&self, name: &str) -> Result<Vec<Vec<String>>, Fault> {
        let array = self.array::<RickTableRow>(name)?;
        // SAFETY: an array of rows, lent while these arguments are, and so
        // is what they point to.
        let rows = unsafe { each::<RickTableRow>(array) };
        Ok(rows
            // SAFETY: as above.
            .map(|row| unsafe {
                each::<RickBytes>(row.cells)
                    .map(|cell| lossy(cell))
                    .collect()
            })
            .collect())
    }
}

// ---------------------------------------------------------------------------
// Archives

impl Pack<'_> {
    /// The entries of an archive.
    pub fn listed_entries(&mut self, name: &str, listing: Arc<Listing>) {
        self.structures(name, &listing.entries, |_, entry| raw_listed(entry));
        self.keep(vec![listing]);
    }
}

fn raw_listed(entry: &ListingEntry) -> RickListedEntry {
    let mut given = 0;
    let mut note = |there: bool, bit| given |= if there { bit } else { 0 };
    note(entry.size.is_some(), listed_given::SIZE);
    note(entry.compressed.is_some(), listed_given::COMPRESSED);
    note(entry.modified.is_some(), listed_given::MODIFIED);
    note(entry.encrypted, listed_given::ENCRYPTED);
    let (kind, target) = match &entry.kind {
        EntryKind::File => (entry_kind::FILE, RickBytes::zero()),
        EntryKind::Dir => (entry_kind::DIR, RickBytes::zero()),
        EntryKind::Symlink { target, broken } => {
            note(*broken, listed_given::BROKEN);
            (entry_kind::SYMLINK, RickBytes::of(target.as_bytes()))
        }
        EntryKind::Other => (entry_kind::OTHER, RickBytes::zero()),
    };
    let (modified_secs, modified_nanos) = entry.modified.map_or((0, 0), time_parts);
    RickListedEntry {
        name: RickBytes::of(entry.name.as_bytes()),
        path: RickBytes::of(entry.path.as_bytes()),
        target,
        size: entry.size.unwrap_or(0),
        compressed: entry.compressed.unwrap_or(0),
        modified_secs,
        modified_nanos,
        depth: u32::try_from(entry.depth).unwrap_or(u32::MAX),
        kind,
        given,
    }
}

impl Args<'_> {
    /// The entries of an archive.
    ///
    /// # Errors
    ///
    /// [`Fault::Bad`] when there are none to read.
    pub fn listed_entries(&self, name: &str) -> Result<Vec<ListingEntry>, Fault> {
        let array = self.array::<RickListedEntry>(name)?;
        // SAFETY: an array of entries, lent while these arguments are.
        let entries = unsafe { each::<RickListedEntry>(array) };
        let entry = |raw: RickListedEntry| {
            let given = |bit| raw.given & bit != 0;
            // SAFETY: what an entry points to is lent like the entry.
            let text = |bytes| unsafe { lossy(bytes) };
            ListingEntry {
                name: text(raw.name),
                path: text(raw.path),
                depth: raw.depth as usize,
                kind: match ENTRY_KIND.numbered(raw.kind) {
                    Some(entry_kind::FILE) => EntryKind::File,
                    Some(entry_kind::DIR) => EntryKind::Dir,
                    Some(entry_kind::SYMLINK) => EntryKind::Symlink {
                        // SAFETY: as above.
                        target: unsafe { raw.target.get() }.unwrap_or(&[]).into(),
                        broken: given(listed_given::BROKEN),
                    },
                    _ => EntryKind::Other,
                },
                size: given(listed_given::SIZE).then_some(raw.size),
                compressed: given(listed_given::COMPRESSED).then_some(raw.compressed),
                modified: given(listed_given::MODIFIED)
                    .then(|| time_of(raw.modified_secs, raw.modified_nanos))
                    .flatten(),
                encrypted: given(listed_given::ENCRYPTED),
            }
        };
        Ok(entries.map(entry).collect())
    }
}

// ---------------------------------------------------------------------------
// Documents

impl Pack<'_> {
    /// A document: its blocks as `blocks`, and as `pictures` the pictures
    /// they name by their place there.
    pub fn document(&mut self, blocks: &str, pictures: &str, document: Arc<Document>) {
        let mut read = Vec::new();
        self.structures(blocks, &document.blocks, |pack, block| {
            pack.block(block, &mut read)
        });
        self.buffers(pictures, read);
        self.keep(vec![document]);
    }

    fn blocks(&mut self, blocks: &[Block], pictures: &mut Vec<Buffer>) -> RickArray {
        let blocks = blocks.iter().map(|b| self.block(b, pictures)).collect();
        self.array::<RickBlock>(blocks)
    }

    fn inlines(&mut self, inlines: &[Inline], pictures: &mut Vec<Buffer>) -> RickArray {
        let inlines = inlines.iter().map(|i| raw_inline(i, pictures)).collect();
        self.array::<RickInline>(inlines)
    }

    fn cells(&mut self, cells: &[Vec<Inline>], pictures: &mut Vec<Buffer>) -> RickArray {
        let cells = cells.iter().map(|c| self.inlines(c, pictures)).collect();
        self.array::<RickArray>(cells)
    }

    fn block(&mut self, block: &Block, pictures: &mut Vec<Buffer>) -> RickBlock {
        let none = RickBlock::zero();
        match block {
            Block::Heading { level, text } => RickBlock {
                kind: block::HEADING,
                level: (*level).into(),
                inlines: self.inlines(text, pictures),
                ..none
            },
            Block::Paragraph(text) => RickBlock {
                kind: block::PARAGRAPH,
                inlines: self.inlines(text, pictures),
                ..none
            },
            Block::List {
                ordered,
                start,
                items,
            } => {
                let items = items.iter().map(|i| self.blocks(i, pictures)).collect();
                RickBlock {
                    kind: if *ordered {
                        block::NUMBERED_LIST
                    } else {
                        block::LIST
                    },
                    start: *start,
                    items: self.array::<RickArray>(items),
                    ..none
                }
            }
            Block::Code { language, text } => RickBlock {
                kind: block::CODE,
                text: RickBytes::of(text.as_bytes()),
                language: RickBytes::of(language.as_deref().unwrap_or("").as_bytes()),
                ..none
            },
            Block::Quote(blocks) => RickBlock {
                kind: block::QUOTE,
                blocks: self.blocks(blocks, pictures),
                ..none
            },
            Block::Table { header, rows } => {
                let rows = rows.iter().map(|r| self.cells(r, pictures)).collect();
                RickBlock {
                    kind: block::TABLE,
                    header: self.cells(header, pictures),
                    rows: self.array::<RickArray>(rows),
                    ..none
                }
            }
            Block::Image(image) => {
                let image = raw_image(image, pictures);
                RickBlock {
                    kind: block::IMAGE,
                    inlines: self.array::<RickInline>(vec![image]),
                    ..none
                }
            }
            Block::Rule => RickBlock {
                kind: block::RULE,
                ..none
            },
        }
    }
}

fn raw_inline(of: &Inline, pictures: &mut Vec<Buffer>) -> RickInline {
    let none = RickInline::zero();
    match of {
        Inline::Text { text, style } => RickInline {
            kind: inline::TEXT,
            style: STYLES
                .iter()
                .filter(|(each, _)| style.contains(*each))
                .fold(0, |bits, (_, bit)| bits | bit),
            text: RickBytes::of(text.as_bytes()),
            ..none
        },
        Inline::Link { text, href } => RickInline {
            kind: inline::LINK,
            text: RickBytes::of(text.as_bytes()),
            target: RickBytes::of(href.as_bytes()),
            ..none
        },
        Inline::Image(image) => raw_image(image, pictures),
        Inline::Break => RickInline {
            kind: inline::BREAK,
            ..none
        },
    }
}

fn raw_image(image: &Image, pictures: &mut Vec<Buffer>) -> RickInline {
    RickInline {
        kind: inline::IMAGE,
        text: RickBytes::of(image.alt.as_bytes()),
        target: RickBytes::of(image.source.as_bytes()),
        picture: image.data.as_ref().map_or(0, |data| {
            pictures.push(data.clone());
            pictures.len() as u64
        }),
        ..RickInline::zero()
    }
}

const STYLES: [(Style, u32); 4] = [
    (Style::BOLD, inline_style::BOLD),
    (Style::ITALIC, inline_style::ITALIC),
    (Style::CODE, inline_style::CODE),
    (Style::STRIKETHROUGH, inline_style::STRIKETHROUGH),
];

impl Args<'_> {
    /// A document, of the blocks and the pictures under these keys.
    ///
    /// # Errors
    ///
    /// [`Fault::Bad`] when there is none to read.
    pub fn document(&mut self, blocks: &str, pictures: &str) -> Result<Document, Fault> {
        let pictures = self.buffers(pictures);
        let array = self.array::<RickBlock>(blocks)?;
        // SAFETY: an array of blocks, lent while these arguments are, and
        // so is all they point to.
        let blocks = unsafe { blocks_of(array, &pictures) };
        Ok(Document { blocks })
    }
}

/// # Safety
///
/// What the array points to is there while this reads it.
unsafe fn blocks_of(array: RickArray, pictures: &[Buffer]) -> Vec<Block> {
    // SAFETY, here and below: the caller's word.
    let blocks = unsafe { each::<RickBlock>(array) };
    blocks
        .map(|raw| unsafe { block_of(&raw, pictures) })
        .collect()
}

/// # Safety
///
/// As for [`blocks_of`].
unsafe fn inlines_of(array: RickArray, pictures: &[Buffer]) -> Vec<Inline> {
    // SAFETY, here and below: the caller's word.
    let inlines = unsafe { each::<RickInline>(array) };
    inlines
        .map(|raw| unsafe { inline_of(&raw, pictures) })
        .collect()
}

/// # Safety
///
/// As for [`blocks_of`].
unsafe fn cells_of(array: RickArray, pictures: &[Buffer]) -> Vec<Vec<Inline>> {
    // SAFETY, here and below: the caller's word.
    let cells = unsafe { each::<RickArray>(array) };
    cells
        .map(|cell| unsafe { inlines_of(cell, pictures) })
        .collect()
}

/// # Safety
///
/// As for [`blocks_of`].
unsafe fn block_of(raw: &RickBlock, pictures: &[Buffer]) -> Block {
    // SAFETY, here and below: the caller's word.
    let inlines = || unsafe { inlines_of(raw.inlines, pictures) };
    let list = |ordered| Block::List {
        ordered,
        start: raw.start,
        items: unsafe { each::<RickArray>(raw.items) }
            .map(|item| unsafe { blocks_of(item, pictures) })
            .collect(),
    };
    match BLOCK.numbered(raw.kind) {
        Some(block::HEADING) => Block::Heading {
            level: u8::try_from(raw.level.clamp(1, 6)).unwrap_or(6),
            text: inlines(),
        },
        Some(block::LIST) => list(false),
        Some(block::NUMBERED_LIST) => list(true),
        Some(block::CODE) => Block::Code {
            language: Some(unsafe { lossy(raw.language) }).filter(|l| !l.is_empty()),
            text: unsafe { lossy(raw.text) },
        },
        Some(block::QUOTE) => Block::Quote(unsafe { blocks_of(raw.blocks, pictures) }),
        Some(block::TABLE) => Block::Table {
            header: unsafe { cells_of(raw.header, pictures) },
            rows: unsafe { each::<RickArray>(raw.rows) }
                .map(|row| unsafe { cells_of(row, pictures) })
                .collect(),
        },
        Some(block::RULE) => Block::Rule,
        kind => {
            let mut inlines = inlines();
            match inlines.pop() {
                Some(Inline::Image(image)) if kind == Some(block::IMAGE) => Block::Image(image),
                other => {
                    inlines.extend(other);
                    Block::Paragraph(inlines)
                }
            }
        }
    }
}

/// # Safety
///
/// As for [`blocks_of`].
unsafe fn inline_of(raw: &RickInline, pictures: &[Buffer]) -> Inline {
    // SAFETY: the caller's word.
    let (text, target) = unsafe { (lossy(raw.text), lossy(raw.target)) };
    match INLINE.numbered(raw.kind) {
        Some(inline::LINK) => Inline::Link { text, href: target },
        Some(inline::IMAGE) => Inline::Image(Image {
            alt: text,
            source: target,
            data: usize::try_from(raw.picture)
                .ok()
                .and_then(|at| pictures.get(at.checked_sub(1)?))
                .cloned(),
        }),
        Some(inline::BREAK) => Inline::Break,
        _ => Inline::Text {
            text,
            style: STYLES
                .iter()
                .filter(|(_, bit)| raw.style & bit != 0)
                .map(|(style, _)| *style)
                .collect(),
        },
    }
}
