//! The document of a notebook: its cells in order, each with its results
//! under it, indented as a quotation is.

use std::sync::Arc;

use base64::Engine as _;
use base64::alphabet::STANDARD;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use ext::{Block, Document, Image, Inline, Style, t};
use ext_preview_markup::{IMAGE_LIMIT, IMAGES_LIMIT, WINDOW, document, html, percent_decode};
use types::CancelToken;

use crate::error::NotebookError;
use crate::read::{ASIDE, Attachments, Cell, Data, Kind, Notebook, Output, Text};
use crate::{math, spans, terminal};

/// How much of what a cell printed is shown, in bytes and in lines.
const PRINTED: usize = 64 * 1024;
const LINES: usize = 500;

/// How many parts a cell's text or a result may have, and all of them: cells
/// of a table, blocks, and pieces of a line. The pane lays out each of them.
const PARTS: usize = 3000;
const ALL_PARTS: usize = 20_000;

/// At most this many pictures are shown.
const PICTURES: usize = 200;

/// Padding is often missing, and does no harm.
const BASE64: GeneralPurpose = GeneralPurpose::new(
    &STANDARD,
    GeneralPurposeConfig::new()
        .with_decode_padding_mode(DecodePaddingMode::Indifferent)
        .with_decode_allow_trailing_bits(true),
);

/// Elements that show something only by a script or a player.
const ACTIVE: &[&str] = &[
    "<script", "<iframe", "<video", "<audio", "<object", "<embed",
];

/// Elements that open and close by hand. Around a table they are a view of
/// an object that has a text as well, as scikit-learn and xarray write it.
const WIDGET: &[&str] = &["<details", "<input"];

/// What is shown of a notebook.
#[derive(Debug)]
pub struct Page {
    pub document: Document,
    /// How many of the cells are shown.
    pub cells: usize,
    /// How many pictures are not.
    pub left_out: usize,
}

/// Lays out the cells of `notebook`, whose code is in `language`.
pub fn page(
    notebook: &Notebook,
    language: Option<&str>,
    cancel: &CancelToken,
) -> Result<Page, NotebookError> {
    let mut writer = Writer::new(cancel);
    let mut cells = 0;
    for cell in &notebook.cells {
        if writer.is_full() {
            break;
        }
        writer.cell(cell, language);
        cells += 1;
    }
    if cancel.is_cancelled() {
        return Err(NotebookError::Cancelled);
    }
    if notebook.count == 0 {
        writer.note(t!("preview-notebook-empty"));
    } else if cells < notebook.count {
        writer.note(t!(
            "preview-notebook-more-cells",
            shown = cells,
            count = notebook.count
        ));
    }
    Ok(Page {
        document: Document {
            blocks: writer.blocks,
        },
        cells,
        left_out: writer.left_out,
    })
}

/// Collects the blocks, within what a preview may show.
struct Writer<'c> {
    cancel: &'c CancelToken,
    blocks: Vec<Block>,
    /// How many bytes of text may still come.
    text: usize,
    /// How many parts.
    parts: usize,
    /// How many pictures, and how many bytes of them.
    pictures: usize,
    bytes: usize,
    left_out: usize,
}

fn line(text: String, style: Style) -> Block {
    Block::Paragraph(vec![Inline::Text { text, style }])
}

impl<'c> Writer<'c> {
    fn new(cancel: &'c CancelToken) -> Self {
        Self {
            cancel,
            blocks: Vec::new(),
            text: WINDOW,
            parts: ALL_PARTS,
            pictures: PICTURES,
            bytes: IMAGES_LIMIT,
            left_out: 0,
        }
    }

    /// Whether nothing more is to come.
    fn is_full(&self) -> bool {
        self.text == 0 || self.parts == 0 || self.cancel.is_cancelled()
    }

    /// Adds a block that is one part.
    fn push(&mut self, block: Block) {
        self.parts = self.parts.saturating_sub(1);
        self.blocks.push(block);
    }

    /// A line of Rick's own.
    fn note(&mut self, text: String) {
        self.push(line(text, Style::ITALIC));
    }

    fn cell(&mut self, cell: &Cell, language: Option<&str>) {
        match cell.kind {
            Kind::Markdown => {
                self.markdown(&cell.source, &cell.attachments, &cell.embedded);
            }
            Kind::Code => {
                // Notebooks often end with an empty cell.
                if cell.source.is_blank() && cell.outputs.is_empty() {
                    return;
                }
                let number = cell.number.map_or(" ".to_owned(), |n| n.to_string());
                self.push(line(format!("In [{number}]"), Style::CODE));
                self.code(&cell.source, language);
                self.results(cell);
            }
            Kind::Raw => self.code(&cell.source, None),
        }
    }

    /// Text as it is: code, or a cell for another program.
    fn code(&mut self, source: &Text, language: Option<&str>) {
        let text = if source.text.contains('\r') {
            &source.text.replace("\r\n", "\n").replace('\r', "\n")
        } else {
            &source.text
        };
        self.block(text, usize::MAX, usize::MAX, source.cut, language);
    }

    /// A block of `text` up to the limits; `cut` says that there was more.
    fn block(&mut self, text: &str, bytes: usize, lines: usize, cut: bool, language: Option<&str>) {
        let text = text.trim_end();
        let shown = terminal::cut(text, bytes.min(self.text), lines);
        self.text -= shown.len();
        self.push(Block::Code {
            language: language.map(str::to_owned),
            text: shown.to_owned(),
        });
        if cut || shown.len() < text.len() {
            self.cut_off();
        }
    }

    /// Says that there is a picture that cannot be shown.
    fn no_picture(&mut self) {
        self.left_out += 1;
        self.note(t!("preview-notebook-no-picture"));
    }

    fn cut_off(&mut self) {
        self.note(t!("preview-notebook-cut"));
    }

    fn results(&mut self, cell: &Cell) {
        let before = std::mem::take(&mut self.blocks);
        let mut shown = 0;
        for output in &cell.outputs {
            if self.is_full() {
                break;
            }
            self.output(output);
            shown += 1;
        }
        if shown < cell.count {
            let count = cell.count - shown;
            self.note(t!("preview-notebook-more-outputs", count = count));
        }
        let results = std::mem::replace(&mut self.blocks, before);
        if !results.is_empty() {
            self.blocks.push(Block::Quote(results));
        }
    }

    fn output(&mut self, output: &Output) {
        let data = &output.data;
        if !output.text.is_blank() {
            self.printed(&output.text);
        } else if !output.traceback.is_blank() {
            self.printed(&output.traceback);
        } else if !(output.error.is_blank() && output.message.is_blank()) {
            let text = format!("{}: {}", output.error.text, output.message.text);
            let cut = output.message.cut;
            self.printed(&Text { text, cut });
        } else {
            self.data(data);
        }
    }

    /// What a program printed.
    fn printed(&mut self, printed: &Text) {
        let text = terminal::clean(&printed.text);
        self.block(&text, PRINTED, LINES, printed.cut, None);
    }

    /// A result, in the type that shows it best.
    fn data(&mut self, data: &Data) {
        if !data.pictures.is_empty() {
            let alt = data.plain.text.lines().next().unwrap_or_default();
            let picture = data.pictures.iter().find_map(|p| self.picture(&p.text));
            if let Some(picture) = picture {
                self.push(Block::Image(Image {
                    alt: alt.chars().take(200).collect(),
                    source: String::new(),
                    data: Some(picture),
                }));
            } else {
                self.no_picture();
            }
            return;
        }
        // How Python writes an object that has no text: `<Figure …>`.
        let text = data.plain.text.trim();
        let nameless = text.is_empty() || text.starts_with('<') && text.ends_with('>');
        // In all of the HTML: the tag may be the one that is cut.
        let lower = data.html.text.to_ascii_lowercase();
        let has = |tags: &[&str]| tags.iter().any(|tag| lower.contains(tag));
        let active = has(ACTIVE);
        let markup = before_tag(&data.html, self.text);
        let mut page = Document::default();
        // Only where it may be what is shown: reading it takes time.
        if has(&["<table"]) && (nameless || !has(WIDGET))
            || nameless && !active && !data.interactive
        {
            page = html::render(&spans::filled(markup, PARTS));
        }
        let table = page
            .blocks
            .iter()
            .any(|block| matches!(block, Block::Table { .. }));
        let cut = data.html.cut || markup.len() < data.html.text.len();
        if table || !active && !data.interactive && nameless && !page.blocks.is_empty() {
            self.text -= markup.len();
            self.document(page, cut, &Attachments::default(), &data.embedded);
        } else if data.interactive || active && nameless {
            self.note(t!("preview-notebook-interactive"));
        } else if data.svg {
            self.note(t!("preview-notebook-not-shown", kind = "SVG"));
        } else if !data.markdown.is_blank() {
            self.markdown(&data.markdown, &Attachments::default(), &data.embedded);
        } else if !data.latex.is_blank() {
            self.printed(&data.latex);
        } else if nameless && let Some(kind) = &data.other {
            if kind.starts_with("image/") {
                self.no_picture();
            } else {
                self.note(t!("preview-notebook-not-shown", kind = kind.as_str()));
            }
        } else if nameless && cut {
            self.note(t!("preview-notebook-not-shown", kind = "HTML"));
        } else if !text.is_empty() {
            self.printed(&data.plain);
        }
    }

    fn markdown(&mut self, source: &Text, attachments: &Attachments, embedded: &[Text]) {
        let text = terminal::cut(&source.text, self.text, usize::MAX);
        self.text -= text.len();
        let cut = source.cut || text.len() < source.text.len();
        self.document(math::render(text), cut, attachments, embedded);
    }

    /// The blocks of a text in Markdown or HTML, with the pictures that are
    /// in the notebook.
    fn document(
        &mut self,
        mut page: Document,
        cut: bool,
        attachments: &Attachments,
        embedded: &[Text],
    ) {
        let most = PARTS.min(self.parts);
        let mut left = most;
        let cut = !within(&mut page.blocks, &mut left) || cut;
        self.parts -= most - left;
        for image in document::images_mut(&mut page) {
            let base64 = if let Some(name) = image.source.strip_prefix("attachment:") {
                let picture = attachments.get(&percent_decode(name));
                let picture = picture.or_else(|| attachments.get(name));
                picture.map(|picture| picture.text.as_str())
            } else if let Some(data) = image.source.strip_prefix("data:image/") {
                let base64 = data.split_once(";base64,").map(|(_, base64)| base64);
                match base64.and_then(|base64| base64.strip_prefix(ASIDE)) {
                    Some(place) => place
                        .parse()
                        .ok()
                        .and_then(|place: usize| embedded.get(place))
                        .map(|picture| picture.text.as_str()),
                    None => base64,
                }
            } else {
                continue;
            };
            image.data = base64.and_then(|base64| self.picture(base64));
            if image.data.is_none() {
                self.left_out += 1;
                if image.alt.trim().is_empty() {
                    image.alt = t!("preview-notebook-no-picture");
                }
            }
            // It is no file beside the notebook.
            image.source = String::new();
        }
        self.blocks.append(&mut page.blocks);
        if cut {
            self.cut_off();
        }
    }

    /// The PNG or JPEG picture in `base64`, unless there are too many. One
    /// that is none counts too: a text can name it any number of times.
    fn picture(&mut self, base64: &str) -> Option<Arc<[u8]>> {
        let size = base64.len() / 4 * 3;
        if self.pictures == 0 || size > self.bytes {
            return None;
        }
        self.pictures -= 1;
        self.bytes -= size;
        let mut packed = base64.as_bytes().to_vec();
        packed.retain(|byte| !byte.is_ascii_whitespace());
        let bytes = BASE64.decode(packed).ok()?;
        let known = bytes.starts_with(b"\x89PNG\r\n\x1a\n") || bytes.starts_with(b"\xFF\xD8\xFF");
        (known && bytes.len() <= IMAGE_LIMIT).then(|| bytes.into())
    }
}

/// At most `most` bytes of some HTML; where that is not all, up to the end
/// of a tag or in a text.
fn before_tag(html: &Text, most: usize) -> &str {
    let text = terminal::cut(&html.text, most, usize::MAX);
    if !html.cut && text.len() == html.text.len() {
        return text;
    }
    match (text.rfind('<'), text.rfind('>')) {
        (Some(open), close) if close.is_none_or(|close| close < open) => &text[..open],
        _ => text,
    }
}

/// Whether the blocks have no more than `left` parts, which they are taken
/// from; what goes beyond is taken out.
fn within(blocks: &mut Vec<Block>, left: &mut usize) -> bool {
    keep(blocks, left, |block, left| match block {
        Block::Heading { text, .. } | Block::Paragraph(text) => keep(text, left, |_, _| true),
        Block::List { items, .. } => keep(items, left, within),
        Block::Quote(blocks) => within(blocks, left),
        Block::Table { header, rows } => {
            let cells = |row: &mut Vec<Vec<Inline>>, left: &mut usize| {
                keep(row, left, |cell, left| keep(cell, left, |_, _| true))
            };
            // Without `&&`: where the header is cut, the rows go.
            cells(header, left) & keep(rows, left, cells)
        }
        Block::Code { .. } | Block::Image(_) | Block::Rule => true,
    })
}

/// Keeps the items that are within what is `left`, by what each of them
/// `takes` besides itself.
fn keep<T>(
    items: &mut Vec<T>,
    left: &mut usize,
    mut takes: impl FnMut(&mut T, &mut usize) -> bool,
) -> bool {
    for at in 0..items.len() {
        if *left == 0 {
            items.truncate(at);
            return false;
        }
        *left -= 1;
        if !takes(&mut items[at], left) {
            items.truncate(at + 1);
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Selecting the next file stops the work on this one within a cell too.
    #[test]
    fn a_cancelled_notebook_does_not_lay_out_the_rest_of_a_cell() {
        let mut cell = Cell::default();
        cell.outputs.resize_with(100, Output::default);
        for output in &mut cell.outputs {
            output.data.html.text = "<table><tr><td>a".to_owned();
        }
        let cancel = CancelToken::new();
        let mut writer = Writer::new(&cancel);
        writer.results(&cell);
        assert_eq!(writer.parts, ALL_PARTS - 100 * 4);
        cancel.cancel();
        writer.results(&cell);
        assert_eq!(writer.parts, ALL_PARTS - 100 * 4);
    }
}
