//! The content kinds the pane lays out itself, beyond pixels and text
//! ([`ext::Content`]): the read-only file list of a folder, an archive or
//! a disk image in the explorer's columns with its stats line, the grid of
//! a CSV file with a header row, and the rendered document of a Markdown
//! or HTML file with its blocks and inlines. A previewer's textual
//! fallback is for a pane that cannot show these; this pane can.
//!
//! Nothing here asks for width: the listing and the grid are tables that
//! clip their cells, a document wraps its text at the pane's width and
//! scrolls its code sideways, and a picture is scaled down to fit, never
//! up.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};

use egui::{Align, ColorImage, Rect, RichText, TextureHandle, TextureOptions, Vec2, pos2, vec2};
use ext::{Block, Buffer, Content, Document, Grid, Image, Inline, Listing, ListingEntry, Style};
use runtime::oneshot;
use types::EntryKind;

use crate::table::Column;
use crate::{format, icons};

/// How many characters of a grid's cell are laid out: more than a line of a
/// screen has, and a cell can hold a megabyte.
const CELL_CHARS: usize = 1000;

/// How far a nested row or block is indented, in points.
const INDENT: f32 = 18.0;
/// The chevron's width in the listing.
const CHEVRON: f32 = 16.0;
/// How many grid columns are laid out; a wider table says so.
const MAX_COLUMNS: usize = 200;
/// The archive tree's columns as they start: Name is never narrower than
/// this, and takes what the others leave.
const LISTING_NAME: f32 = 160.0;
const LISTING_TYPE: f32 = 72.0;
const LISTING_MODIFIED: f32 = 112.0;
/// Size, and Packed.
const LISTING_SIZE: f32 = 88.0;
/// A grid's column as it starts.
const GRID_COLUMN: f32 = 132.0;
/// What stands between the columns of a document's table, the least one of
/// them has, and what a letter in it may take.
const TABLE_GAP: f32 = 12.0;
const MIN_COLUMN: f32 = 24.0;
const WIDE_LETTER: f32 = 10.0;
const FULL_LETTER: f32 = 16.0;

/// The heading sizes, level 1 to 6, as factors of the body size.
const HEADING_SCALE: [f32; 6] = [1.8, 1.5, 1.3, 1.15, 1.05, 1.0];

/// A picture of a document with more pixels than this shows its alt text.
const MAX_PIXELS: u64 = 64_000_000;
/// The widest a picture's texture is, and the most pixels it has: it is
/// fitted to the width of the pane, however tall it is.
const MAX_TEXTURE_WIDTH: f64 = 2048.0;
const MAX_TEXTURE_PIXELS: f64 = 16_000_000.0;
/// How many pictures are decoded at a time, those of documents that are gone
/// again included.
const MAX_DECODING: usize = 2;
static DECODING: AtomicUsize = AtomicUsize::new(0);

/// One picture being decoded. The pane draws again at its end, however that
/// comes.
struct Decoding(egui::Context);

impl Decoding {
    /// `None` while enough others are.
    fn start(ctx: &egui::Context) -> Option<Self> {
        DECODING
            .try_update(Ordering::AcqRel, Ordering::Acquire, |count| {
                (count < MAX_DECODING).then_some(count + 1)
            })
            .ok()
            .map(|_| Self(ctx.clone()))
    }
}

impl Drop for Decoding {
    fn drop(&mut self) {
        DECODING.fetch_sub(1, Ordering::AcqRel);
        self.0.request_repaint();
    }
}
/// How many pixels the textures of a document's pictures may have together
/// before those out of view are let go: 128 MiB.
const MAX_HELD: usize = 32 * 1024 * 1024;

/// The pane's state for the content it shows: what the listing has
/// folded, the textures of a document's pictures. Reset with the document.
#[derive(Default)]
pub struct State {
    /// The paths of the listing's collapsed directories.
    collapsed: HashSet<String>,
    /// The rows shown for the current fold state, as indexes into the
    /// listing; rebuilt when a fold changes.
    visible: Option<Vec<usize>>,
    /// A document's pictures by the address of their bytes; `None` when
    /// they are no picture the pane can show.
    images: HashMap<usize, Option<Picture>>,
    /// How many pixels their textures have together.
    held: usize,
    /// The number of the frame, and whether a picture in view in it waits
    /// for its texture.
    frame: u64,
    waiting: bool,
    /// What the last frame laid out, for tests.
    pub drawn: Drawn,
    /// The widths of a table's columns, every one but the last: the
    /// remembered ones or the defaults, then what the dividers were
    /// dragged to. Empty until the table is first laid out.
    widths: Vec<f32>,
    /// The table of the last frame, when the content is one.
    pub table: Option<crate::table::Drawn>,
}

impl std::fmt::Debug for State {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("State")
            .field("collapsed", &self.collapsed.len())
            .field("visible", &self.visible.as_ref().map(Vec::len))
            .field("images", &self.images.len())
            .field("drawn", &self.drawn)
            .field("held", &self.held)
            .field("frame", &self.frame)
            .field("waiting", &self.waiting)
            .field("widths", &self.widths)
            .field("table", &self.table)
            .finish()
    }
}

/// A picture of a document.
struct Picture {
    /// The encoded bytes, kept so that their address stays theirs.
    data: Buffer,
    /// The size in pixels.
    size: Vec2,
    /// Decoded when the picture first comes into view.
    texture: Option<TextureHandle>,
    /// The answer of the task that decodes it.
    pending: Option<oneshot::Receiver<Option<ColorImage>>>,
    /// The frame it was last in view in.
    seen: u64,
}

/// What the content layout drew in the last frame.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Drawn {
    /// Nothing of these kinds.
    #[default]
    None,
    /// A listing: the rows shown (after folding) and the stats line.
    Listing {
        /// How many rows were laid out or scrolled past.
        rows: usize,
        /// The stats line's text.
        stats: String,
    },
    /// A grid: the header cells and the number of body rows.
    Grid {
        /// The header row.
        header: Vec<String>,
        /// The body rows.
        rows: usize,
    },
    /// A document: the number of blocks laid out at the top level.
    Document {
        /// Top-level blocks.
        blocks: usize,
    },
}

impl State {
    /// Folds or unfolds the listing's directory at `path`.
    pub fn toggle(&mut self, path: &str) {
        if !self.collapsed.remove(path) {
            self.collapsed.insert(path.to_owned());
        }
        self.visible = None;
    }

    /// Whether the listing's directory at `path` is folded.
    #[must_use]
    pub fn is_collapsed(&self, path: &str) -> bool {
        self.collapsed.contains(path)
    }

    /// The picture of an image; `None` without bytes or when they are none the
    /// pane can show.
    fn picture(&mut self, image: &Image) -> Option<&mut Picture> {
        let data = image.data.as_ref()?;
        self.images
            .entry(data.as_ptr().addr())
            .or_insert_with(|| measure(data))
            .as_mut()
    }

    /// The texture of an image in view, once it is decoded; a few are at a
    /// time, the others wait for a later frame.
    fn texture(&mut self, ctx: &egui::Context, image: &Image) -> Option<TextureHandle> {
        let frame = self.frame;
        let picture = self.picture(image)?;
        picture.seen = frame;
        if picture.texture.is_some() {
            return picture.texture.clone();
        }
        if picture.pending.is_none()
            && let Some(decoding) = Decoding::start(ctx)
        {
            let (tx, rx) = oneshot::channel();
            let data = picture.data.clone();
            let most = ctx.input(|input| input.max_texture_side);
            runtime::handle().spawn_blocking(move || {
                // Taken along, and let go of after the answer.
                let _decoding = decoding;
                let tx = tx;
                if !tx.is_closed() {
                    let _ = tx.send(decode(&data, most));
                }
            });
            picture.pending = Some(rx);
        }
        self.waiting = true;
        None
    }

    /// Takes the pictures that are decoded, in view or not.
    fn take_decoded(&mut self, ctx: &egui::Context) {
        for slot in self.images.values_mut() {
            let Some(pending) = slot.as_mut().and_then(|picture| picture.pending.as_mut()) else {
                continue;
            };
            let decoded = match pending.try_recv() {
                Ok(decoded) => decoded,
                Err(oneshot::error::TryRecvError::Empty) => continue,
                // The task ended without an answer.
                Err(oneshot::error::TryRecvError::Closed) => None,
            };
            if let (Some(picture), Some(decoded)) = (slot.as_mut(), decoded) {
                let texture = ctx.load_texture("preview-document", decoded, TextureOptions::LINEAR);
                self.held += pixels(&texture);
                picture.texture = Some(texture);
                picture.pending = None;
            } else {
                // Its size could be read and the rest could not.
                *slot = None;
            }
        }
    }

    /// Lets the textures out of view go, when there are many.
    fn let_go(&mut self) {
        for picture in self.images.values_mut().flatten() {
            if self.held <= MAX_HELD {
                return;
            }
            if picture.seen != self.frame
                && let Some(texture) = picture.texture.take()
            {
                self.held -= pixels(&texture);
            }
        }
    }

    /// The rows the fold state leaves visible, as indexes into `listing`.
    fn visible(&mut self, listing: &Listing) -> &[usize] {
        if self.visible.is_none() {
            let mut rows = Vec::with_capacity(listing.entries.len());
            // A collapsed directory hides everything deeper than it until
            // the depth comes back to its own.
            let mut hidden_below: Option<usize> = None;
            for (index, entry) in listing.entries.iter().enumerate() {
                if let Some(depth) = hidden_below {
                    if entry.depth > depth {
                        continue;
                    }
                    hidden_below = None;
                }
                rows.push(index);
                if entry.kind == EntryKind::Dir && self.collapsed.contains(&entry.path) {
                    hidden_below = Some(entry.depth);
                }
            }
            self.visible = Some(rows);
        }
        self.visible.as_deref().unwrap_or(&[])
    }
}

/// Draws `content` into the Ui's available space. A table's columns
/// start at the `remembered` widths, by position, where there are any;
/// the return value is the widths to remember once a resize ended. A
/// missing library is not laid out here: the pane shows the File info card
/// for it.
pub fn draw(
    ui: &mut egui::Ui,
    content: &Content,
    state: &mut State,
    dates: format::Dates,
    remembered: &[u16],
) -> Option<Vec<u16>> {
    ui.style_mut().interaction.selectable_labels = false;
    state.table = None;
    match content {
        Content::Listing(listing) => draw_listing(ui, listing, state, dates, remembered),
        Content::Grid(grid) => draw_grid(ui, &**grid, state, remembered),
        Content::Document(document) => draw_document(ui, document, state),
        Content::MissingLibrary(_) => {}
    }
    let resized = state.table.as_ref()?.resized.as_ref()?;
    // Whole points are what the settings hold.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    Some(
        resized
            .iter()
            .map(|width| width.round().clamp(0.0, f32::from(u16::MAX)) as u16)
            .collect(),
    )
}

/// The widths a table starts with, every column's but the last: the
/// remembered one by position, the default for a column beyond those
/// remembered.
fn start_widths(remembered: &[u16], defaults: &[f32]) -> Vec<f32> {
    defaults
        .iter()
        .enumerate()
        .map(|(index, default)| {
            remembered
                .get(index)
                .map_or(*default, |width| f32::from(*width))
                .max(crate::table::MIN)
        })
        .collect()
}

/// The glyph of a listing row: the folder, the link, or the type by name.
fn listing_icon(entry: &ListingEntry) -> &'static str {
    match entry.kind {
        EntryKind::Dir => icons::FOLDER,
        EntryKind::Symlink { .. } => icons::LINK,
        _ => icons::by_extension(&entry.name),
    }
}

/// A read-only file list as a table (SPEC.md *Tables in previews*, the
/// archive tree): Name, Type, Modified, Size and, when the format records
/// it, Packed; the directories folding in place, and the stats line under
/// it.
fn draw_listing(
    ui: &mut egui::Ui,
    listing: &Listing,
    state: &mut State,
    dates: format::Dates,
    remembered: &[u16],
) {
    let compressed = listing.entries.iter().any(|e| e.compressed.is_some());
    let stats_h = ui.text_style_height(&egui::TextStyle::Small) + 8.0;
    let whole = ui.available_rect_before_wrap();
    let table_rect = Rect::from_min_max(
        whole.min,
        pos2(whole.right(), (whole.bottom() - stats_h).max(whole.top())),
    );
    let visible: Vec<usize> = state.visible(listing).to_vec();
    let mut columns = vec![
        Column::new(ext::t!("preview-column-name")),
        Column::new(ext::t!("preview-column-type")),
        Column::new(ext::t!("preview-column-modified")),
        Column::right(ext::t!("preview-column-size")),
    ];
    if compressed {
        columns.push(Column::right(ext::t!("preview-column-compressed")));
    }
    if state.widths.len() + 1 != columns.len() {
        // Name takes what the other columns leave, the last one included.
        let others = [LISTING_TYPE, LISTING_MODIFIED, LISTING_SIZE, LISTING_SIZE];
        let rest: f32 = others.iter().take(columns.len() - 1).sum();
        let name = (table_rect.width() - rest).max(LISTING_NAME);
        let defaults: Vec<f32> = [name]
            .into_iter()
            .chain(others)
            .take(columns.len() - 1)
            .collect();
        state.widths = start_widths(remembered, &defaults);
    }
    let mut toggled: Option<String> = None;
    let folds = state.collapsed.clone();
    let mut table_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(table_rect)
            .layout(egui::Layout::top_down(Align::Min)),
    );
    table_ui.set_clip_rect(table_rect.intersect(ui.clip_rect()));
    let entry_at = |row: usize| visible.get(row).and_then(|i| listing.entries.get(*i));
    let drawn = crate::table::show(
        &mut table_ui,
        egui::Id::new("preview-listing"),
        &columns,
        &mut state.widths,
        visible.len(),
        &mut |ui, row, col| {
            if let Some(entry) = entry_at(row)
                && listing_cell(ui, entry, col, folds.contains(&entry.path), dates)
            {
                toggled = Some(entry.path.clone());
            }
        },
        &|ui, row, col| entry_at(row).map_or(0.0, |entry| listing_width(ui, entry, col, dates)),
    );
    state.table = Some(drawn);
    if let Some(path) = toggled {
        state.toggle(&path);
        ui.ctx().request_repaint();
    }
    let stats_rect = Rect::from_min_max(pos2(whole.left(), table_rect.bottom()), whole.max);
    draw_stats(ui, stats_rect, &listing.stats);
    state.drawn = Drawn::Listing {
        rows: visible.len(),
        stats: listing.stats.clone(),
    };
}

/// The texts of a listing row's Type, Modified, Size and Packed cells.
fn listing_text(entry: &ListingEntry, col: usize, dates: format::Dates) -> String {
    match col {
        1 => listing_type(entry),
        2 => dates.write(entry.modified).0,
        3 if entry.kind != EntryKind::Dir => format::size(entry.size),
        4 => entry
            .compressed
            .map_or_else(String::new, |size| format::size(Some(size))),
        _ => String::new(),
    }
}

/// How wide the content of a listing cell is, for a column's fit.
fn listing_width(ui: &egui::Ui, entry: &ListingEntry, col: usize, dates: format::Dates) -> f32 {
    let body = egui::TextStyle::Body.resolve(ui.style());
    let measure = |text: &str| {
        ui.painter()
            .layout_no_wrap(text.to_owned(), body.clone(), egui::Color32::PLACEHOLDER)
            .size()
            .x
    };
    if col == 0 {
        let spacing = ui.spacing().item_spacing.x;
        #[allow(clippy::cast_precision_loss)]
        let indent = entry.depth as f32 * INDENT;
        indent + CHEVRON + spacing + measure(listing_icon(entry)) + spacing + measure(&entry.name)
    } else {
        measure(&listing_text(entry, col, dates))
    }
}

/// One cell of a listing row; the Name cell holds the caret of a folder,
/// the icon and the name, indented 18 px per level. Returns whether the
/// caret was clicked.
fn listing_cell(
    ui: &mut egui::Ui,
    entry: &ListingEntry,
    col: usize,
    folded: bool,
    dates: format::Dates,
) -> bool {
    if col > 0 {
        let text = listing_text(entry, col, dates);
        let label = ui.add(egui::Label::new(text).truncate());
        if col == 2 {
            label.on_hover_text(dates.write(entry.modified).1);
        }
        return false;
    }
    let mut toggled = false;
    #[allow(clippy::cast_precision_loss)]
    ui.add_space(entry.depth as f32 * INDENT);
    if entry.kind == EntryKind::Dir {
        let glyph = if folded {
            icons::TREE_CLOSED
        } else {
            icons::TREE_OPEN
        };
        let chevron = ui.add_sized(
            [CHEVRON, ui.available_height()],
            egui::Button::new(RichText::new(glyph).weak()).frame(false),
        );
        toggled = chevron.clicked();
    } else {
        ui.add_space(CHEVRON + ui.spacing().item_spacing.x);
    }
    ui.label(listing_icon(entry));
    if entry.encrypted {
        ui.label(RichText::new(icons::LOCK).weak())
            .on_hover_text(ext::t!("preview-encrypted"));
    }
    ui.add(egui::Label::new(&entry.name).truncate());
    toggled
}

/// The stats line under a listing, in small text.
fn draw_stats(ui: &mut egui::Ui, rect: Rect, stats: &str) {
    let mut foot = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::left_to_right(Align::Center)),
    );
    foot.set_clip_rect(rect.intersect(ui.clip_rect()));
    foot.add_space(6.0);
    foot.add(
        egui::Label::new(RichText::new(stats).small().weak())
            .selectable(false)
            .truncate(),
    );
}

/// The type text of a listing row, as the explorer's Type column would
/// show it.
fn listing_type(entry: &ListingEntry) -> String {
    match entry.kind {
        EntryKind::Dir => ext::t!("preview-type-folder"),
        EntryKind::Symlink { .. } => ext::t!("preview-type-link"),
        EntryKind::Other => ext::t!("preview-type-special"),
        EntryKind::File => entry
            .name
            .rsplit_once('.')
            .filter(|(stem, ext)| !stem.is_empty() && !ext.is_empty())
            .map_or_else(
                || ext::t!("preview-type-file"),
                |(_, ext)| ext.to_uppercase(),
            ),
    }
}

/// A grid as a table (SPEC.md *Tables in previews*): the header's titles,
/// then the rows, each parsed as it comes into view.
fn draw_grid(ui: &mut egui::Ui, grid: &dyn Grid, state: &mut State, remembered: &[u16]) {
    let header = grid.header();
    let rows = grid.rows();
    let shown = header.len().clamp(1, MAX_COLUMNS);
    let mut columns: Vec<Column> = (0..shown)
        .map(|i| match header.get(i).filter(|title| !title.is_empty()) {
            Some(title) => Column::new(title.clone()).plain(),
            // A column without a title is named by its number.
            None => Column::new((i + 1).to_string()).plain(),
        })
        .collect();
    if header.len() > shown {
        columns.push(Column::new(ext::t!(
            "preview-more-columns",
            count = header.len() - shown
        )));
    }
    if state.widths.len() + 1 != columns.len() {
        let defaults = vec![GRID_COLUMN; columns.len() - 1];
        state.widths = start_widths(remembered, &defaults);
    }
    // The rows in view are asked for together, once in a frame, when the
    // first of them is drawn.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let in_view = (ui.available_height().max(0.0) / crate::views::row_height(ui)).ceil() as usize;
    let parsed = RefCell::new((0, Vec::new()));
    let cell_text = |row: usize, col: usize| {
        let mut parsed = parsed.borrow_mut();
        if !(parsed.0..parsed.0 + parsed.1.len()).contains(&row) {
            let end = rows.min(row + in_view + 1);
            *parsed = (row, grid.cells(row..end));
        }
        let (first, cells) = &*parsed;
        let text = cells.get(row - first)?.get(col)?;
        Some(text.chars().take(CELL_CHARS).collect::<String>())
    };
    let drawn = crate::table::show(
        ui,
        egui::Id::new("preview-grid"),
        &columns,
        &mut state.widths,
        rows,
        &mut |ui, row, col| {
            if col < shown
                && let Some(text) = cell_text(row, col)
            {
                ui.add(egui::Label::new(text).truncate());
            }
        },
        &|ui, row, col| {
            let body = egui::TextStyle::Body.resolve(ui.style());
            cell_text(row, col).map_or(0.0, |text| {
                ui.painter()
                    .layout_no_wrap(text, body, egui::Color32::PLACEHOLDER)
                    .size()
                    .x
            })
        },
    );
    state.table = Some(drawn);
    state.drawn = Drawn::Grid {
        header: header.to_vec(),
        rows,
    };
}

/// A document, top to bottom in one scroll: headings, paragraphs, lists,
/// code, quotes, tables, pictures and rules.
fn draw_document(ui: &mut egui::Ui, document: &Document, state: &mut State) {
    let width = ui.available_width();
    state.take_decoded(ui.ctx());
    state.frame += 1;
    state.waiting = false;
    egui::ScrollArea::vertical()
        .id_salt("preview-document")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_max_width(width);
            ui.add_space(6.0);
            let mut position = 0usize;
            for block in &document.blocks {
                draw_block(ui, block, state, &mut position, width);
                ui.add_space(ui.spacing().item_spacing.y * 2.0);
            }
        });
    state.let_go();
    state.drawn = Drawn::Document {
        blocks: document.blocks.len(),
    };
}

/// One block; `position` counts the blocks and nested blocks laid out so
/// far, what sets one table or code block apart from the next. `width` is
/// what the block may take: the pane's, whatever a wide block before it took.
fn draw_block(
    ui: &mut egui::Ui,
    block: &Block,
    state: &mut State,
    position: &mut usize,
    width: f32,
) {
    *position += 1;
    let here = *position;
    match block {
        Block::Heading { level, text } => {
            let scale = HEADING_SCALE[usize::from(level.clamp(&1, &6) - 1)];
            let size = ui.text_style_height(&egui::TextStyle::Body) * scale;
            draw_inlines(ui, text, state, Some(size), width);
        }
        Block::Paragraph(inlines) => draw_inlines(ui, inlines, state, None, width),
        Block::List {
            ordered,
            start,
            items,
        } => {
            for (i, item) in items.iter().enumerate() {
                let marker = if *ordered {
                    format!("{}.", start.saturating_add(i as u64))
                } else {
                    "•".to_owned()
                };
                draw_indented(ui, &marker, item, state, position, width);
            }
        }
        Block::Code { language, text } => draw_code(ui, language.as_deref(), text, here, width),
        Block::Quote(blocks) => {
            let bar = ui.visuals().weak_text_color();
            let rect = draw_indented(ui, "", blocks, state, position, width);
            ui.painter().vline(
                rect.left() + 4.0,
                rect.y_range(),
                egui::Stroke::new(2.0, bar),
            );
        }
        Block::Table { header, rows } => draw_table(ui, header, rows, state, here, width),
        Block::Image(image) => draw_image(ui, image, state, width),
        Block::Rule => {
            ui.separator();
        }
    }
}

/// Blocks indented by one step behind a marker (a bullet, a number, or
/// nothing for a quotation); returns the rectangle they took.
fn draw_indented(
    ui: &mut egui::Ui,
    marker: &str,
    blocks: &[Block],
    state: &mut State,
    position: &mut usize,
    width: f32,
) -> Rect {
    ui.horizontal_top(|ui| {
        ui.add_sized(
            [INDENT, ui.text_style_height(&egui::TextStyle::Body)],
            egui::Label::new(RichText::new(marker).weak()),
        );
        ui.vertical(|ui| {
            let width = (width - INDENT - ui.spacing().item_spacing.x).max(0.0);
            ui.set_max_width(width);
            for block in blocks {
                draw_block(ui, block, state, position, width);
            }
        });
    })
    .response
    .rect
}

/// Preformatted code on its own background, scrolling sideways instead of
/// wrapping, with the language named under it.
fn draw_code(ui: &mut egui::Ui, language: Option<&str>, text: &str, key: usize, width: f32) {
    let fill = ui.visuals().extreme_bg_color;
    egui::Frame::new()
        .fill(fill)
        .corner_radius(4)
        .inner_margin(6)
        .show(ui, |ui| {
            ui.set_width((width - 12.0).max(0.0));
            egui::ScrollArea::horizontal()
                .id_salt(("preview-code", key))
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.add(
                        egui::Label::new(RichText::new(text).monospace())
                            .wrap_mode(egui::TextWrapMode::Extend),
                    );
                });
            if let Some(language) = language {
                ui.label(RichText::new(language).small().weak());
            }
        });
}

/// A table: the header cells in bold, then the rows, striped.
fn draw_table(
    ui: &mut egui::Ui,
    header: &[Vec<Inline>],
    rows: &[Vec<Vec<Inline>>],
    state: &mut State,
    key: usize,
    width: f32,
) {
    let widths = column_widths(header, rows, state, width);
    egui::Grid::new(("preview-table", key))
        .striped(true)
        .spacing(vec2(TABLE_GAP, 4.0))
        .min_col_width(MIN_COLUMN)
        .show(ui, |ui| {
            if !header.is_empty() {
                for (cell, width) in header.iter().zip(&widths) {
                    ui.vertical(|ui| draw_inlines_strong(ui, cell, state, *width));
                }
                ui.end_row();
            }
            for row in rows {
                for (cell, width) in row.iter().zip(&widths) {
                    ui.vertical(|ui| draw_inlines(ui, cell, state, None, *width));
                }
                ui.end_row();
            }
        });
}

/// How wide each column of a table may be, so that all of them fit: one that
/// needs less than its share leaves the rest to the others.
fn column_widths(
    header: &[Vec<Inline>],
    rows: &[Vec<Vec<Inline>>],
    state: &mut State,
    width: f32,
) -> Vec<f32> {
    let mut needs: Vec<f32> = Vec::new();
    for row in std::iter::once(header).chain(rows.iter().map(Vec::as_slice)) {
        needs.resize(needs.len().max(row.len()), 0.0);
        for (need, cell) in needs.iter_mut().zip(row) {
            *need = need.max(needed(cell, state));
        }
    }
    // Counts of columns; the precision loss is immaterial.
    #[allow(clippy::cast_precision_loss)]
    let count = |columns: usize| columns as f32;
    let mut left = (width - TABLE_GAP * count(needs.len().saturating_sub(1))).max(0.0);
    let mut order: Vec<usize> = (0..needs.len()).collect();
    order.sort_by(|a, b| needs[*a].total_cmp(&needs[*b]));
    let mut widths = vec![0.0; needs.len()];
    for (done, column) in order.into_iter().enumerate() {
        let share = left / count(needs.len() - done);
        widths[column] = needs[column].min(share).max(MIN_COLUMN);
        left = (left - widths[column]).max(0.0);
    }
    widths
}

/// About how wide text is on one line, with each letter as wide as a wide one
/// of its script: Chinese and Japanese ones, and emoji, fill a square.
fn text_width(text: &str) -> f32 {
    let widths = text.chars().take(1000).map(|c| match c {
        '\0'..'\u{1100}' => WIDE_LETTER,
        _ => FULL_LETTER,
    });
    widths.sum()
}

/// About how wide a cell is on one line.
fn needed(cell: &[Inline], state: &mut State) -> f32 {
    let (mut widest, mut line) = (0f32, 0f32);
    for inline in cell {
        match inline {
            Inline::Text { text, .. } | Inline::Link { text, .. } => line += text_width(text),
            Inline::Image(image) => {
                line += match state.picture(image) {
                    Some(picture) => picture.size.x,
                    // The sign of a picture stands before its words.
                    None => 2.0 * FULL_LETTER + text_width(described(image)),
                };
            }
            Inline::Break => line = 0.0,
        }
        widest = widest.max(line);
    }
    widest
}

/// A header cell: its inlines in bold.
fn draw_inlines_strong(ui: &mut egui::Ui, inlines: &[Inline], state: &mut State, width: f32) {
    let bold: Vec<Inline> = inlines
        .iter()
        .map(|inline| match inline {
            Inline::Text { text, style } => Inline::Text {
                text: text.clone(),
                style: *style | Style::BOLD,
            },
            other => other.clone(),
        })
        .collect();
    draw_inlines(ui, &bold, state, None, width);
}

/// A run of inlines, wrapping at `width`: text in its style, a link that
/// opens with the system, a line break, a picture in the line.
fn draw_inlines(
    ui: &mut egui::Ui,
    inlines: &[Inline],
    state: &mut State,
    size: Option<f32>,
    width: f32,
) {
    ui.horizontal_wrapped(|ui| {
        ui.set_max_width(width);
        ui.spacing_mut().item_spacing.x = 0.0;
        for inline in inlines {
            match inline {
                Inline::Text { text, style } => {
                    let mut rich = RichText::new(text.as_str());
                    if let Some(size) = size {
                        rich = rich.size(size).strong();
                    }
                    if style.contains(Style::BOLD) {
                        rich = rich.strong();
                    }
                    if style.contains(Style::ITALIC) {
                        rich = rich.italics();
                    }
                    if style.contains(Style::CODE) {
                        rich = rich.code();
                    }
                    if style.contains(Style::STRIKETHROUGH) {
                        rich = rich.strikethrough();
                    }
                    ui.add(egui::Label::new(rich).wrap());
                }
                Inline::Link { text, href } => {
                    let mut rich = RichText::new(text.as_str());
                    if let Some(size) = size {
                        rich = rich.size(size).strong();
                    }
                    let link = ui.add(egui::Link::new(rich)).on_hover_text(href);
                    if link.clicked() && is_url(href) {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(href));
                    }
                }
                Inline::Image(image) => draw_image(ui, image, state, width),
                Inline::Break => {
                    ui.end_row();
                }
            }
        }
    });
}

/// Whether a link's target is a URL the system can open; a relative path
/// or an anchor is not.
fn is_url(href: &str) -> bool {
    let lower = href.to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("mailto:")
}

/// A picture, scaled to the width and never above its own size; its alt
/// text when the bytes are missing or no picture. It is decoded when it
/// comes into view, away from the thread of the window; its place is there
/// before.
fn draw_image(ui: &mut egui::Ui, image: &Image, state: &mut State, width: f32) {
    if let Some(picture) = state.picture(image) {
        let scale = (width / picture.size.x).min(1.0);
        let (rect, response) = ui.allocate_exact_size(picture.size * scale, egui::Sense::hover());
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Image, true, image.alt.clone())
        });
        if ui.is_rect_visible(rect)
            && let Some(texture) = state.texture(ui.ctx(), image)
        {
            egui::Image::from_texture(&texture).paint_at(ui, rect);
        }
        if !image.alt.is_empty() {
            response.on_hover_text(&image.alt);
        }
        return;
    }
    let text = described(image);
    let label = egui::Label::new(
        RichText::new(format!("{} {text}", icons::PREVIEW))
            .weak()
            .italics(),
    );
    let response = ui.add(label.wrap());
    let source = address(image);
    if !source.is_empty() {
        response.on_hover_text(source);
    }
}

/// Where a picture is; nothing where the address holds the picture itself,
/// which is nothing to read.
fn address(image: &Image) -> &str {
    let start = image.source.get(..5).unwrap_or_default();
    if start.eq_ignore_ascii_case("data:") {
        return "";
    }
    &image.source
}

/// What stands for a picture that cannot be shown.
fn described(image: &Image) -> &str {
    if image.alt.is_empty() {
        return address(image);
    }
    &image.alt
}

/// How many pixels a texture has.
fn pixels(texture: &TextureHandle) -> usize {
    texture.size().iter().product()
}

/// Reads the size of a picture from its first bytes; `None` for a format
/// the decoder does not know and for a size no preview needs.
fn measure(data: &Buffer) -> Option<Picture> {
    let (width, height) = image::ImageReader::new(std::io::Cursor::new(&data[..]))
        .with_guessed_format()
        .ok()?
        .into_dimensions()
        .ok()?;
    let pixels = u64::from(width) * u64::from(height);
    // Sizes on a screen; the precision loss is immaterial.
    #[allow(clippy::cast_precision_loss)]
    (1..=MAX_PIXELS).contains(&pixels).then(|| Picture {
        data: data.clone(),
        size: vec2(width as f32, height as f32),
        texture: None,
        pending: None,
        seen: 0,
    })
}

/// Decodes a picture's bytes, scaled down to what a pane shows of it; no
/// side is longer than `most`, which a texture may be.
fn decode(data: &[u8], most: usize) -> Option<ColorImage> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(data));
    reader = reader.with_guessed_format().ok()?;
    let decoded = reader.decode().ok()?;
    let (width, height) = (f64::from(decoded.width()), f64::from(decoded.height()));
    // A side of a texture is far below the numbers this is exact for.
    #[allow(clippy::cast_precision_loss)]
    let most = most as f64;
    let scale = (MAX_TEXTURE_WIDTH / width)
        .min(most / width)
        .min(most / height)
        .min((MAX_TEXTURE_PIXELS / (width * height)).sqrt());
    let decoded = if scale < 1.0 {
        // Below the side it had, which is a `u32`.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let side = |side: f64| (side * scale).max(1.0) as u32;
        decoded.thumbnail_exact(side(width), side(height))
    } else {
        decoded
    };
    let decoded = decoded.into_rgba8();
    let (w, h) = decoded.dimensions();
    Some(ColorImage::from_rgba_unmultiplied(
        [w as usize, h as usize],
        decoded.as_raw(),
    ))
}

#[cfg(test)]
mod tests {
    use std::ops::Range;
    use std::rc::Rc;
    use std::sync::{Mutex, PoisonError};
    use std::time::{Duration, Instant};

    use egui::accesskit::Role;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable as _;

    use super::*;

    /// A table that notes which rows it was asked for.
    #[derive(Default)]
    struct Noted(Vec<String>, Mutex<Vec<Range<usize>>>);

    impl Grid for Noted {
        fn header(&self) -> &[String] {
            &self.0
        }
        fn rows(&self) -> usize {
            100_000
        }
        fn cells(&self, range: Range<usize>) -> Vec<Vec<String>> {
            let mut asked = self.1.lock().unwrap_or_else(PoisonError::into_inner);
            asked.push(range.clone());
            range.map(|row| vec![format!("cell {row}"); 8]).collect()
        }
    }

    /// The rows may come from a plugin (specs/plugin-boundary.md §7), so
    /// those in view are asked for in one call, not each cell by itself.
    #[test]
    fn a_frame_asks_a_table_once_for_the_rows_in_view() {
        let grid = Noted(vec!["Title".to_owned(); 8], Mutex::default());
        let mut state = State::default();
        let mut harness = Harness::builder().with_size([600.0, 400.0]).build_ui(|ui| {
            if crate::fonts::installed(ui.ctx()) {
                draw_grid(ui, &grid, &mut state, &[]);
            }
        });
        let asked = || std::mem::take(&mut *grid.1.lock().unwrap_or_else(PoisonError::into_inner));
        asked();
        for scrolled in [false, true] {
            if scrolled {
                harness.hover_at(egui::pos2(100.0, 200.0));
                harness.event(egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, -5000.0),
                    phase: egui::TouchPhase::Move,
                    modifiers: egui::Modifiers::NONE,
                });
                harness.run_steps(30);
                asked();
            }
            harness.step();
            let asked = asked();
            assert_eq!(asked.len(), 1, "{asked:?}");
            assert_eq!(asked[0].start > 0, scrolled, "{asked:?}");
            // It is the window that was asked for, not the table.
            assert!((5..60).contains(&asked[0].len()), "{asked:?}");
        }
    }

    fn png(width: u32, height: u32) -> Buffer {
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::GrayImage::from_pixel(width, height, image::Luma([90]))
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap_or_else(|e| panic!("{e}"));
        bytes.into_inner().into()
    }

    fn picture(alt: &str, data: Option<Buffer>) -> Image {
        Image {
            alt: alt.to_owned(),
            source: "data:image/png;base64,AAAA".to_owned(),
            data,
        }
    }

    fn words(text: &str) -> Vec<Inline> {
        vec![Inline::Text {
            text: text.to_owned(),
            style: Style::empty(),
        }]
    }

    /// A pane of 500 points with a document in it, once its pictures are
    /// decoded.
    fn pane(blocks: Vec<Block>) -> (Harness<'static>, Rc<RefCell<State>>) {
        let state = Rc::new(RefCell::new(State::default()));
        let drawn = Rc::clone(&state);
        let document = Document { blocks };
        let mut harness = Harness::builder()
            .with_size(vec2(500.0, 900.0))
            .build_ui(move |ui| draw_document(ui, &document, &mut drawn.borrow_mut()));
        let started = Instant::now();
        loop {
            harness.step();
            harness.step();
            if !state.borrow().waiting {
                return (harness, state);
            }
            assert!(started.elapsed() < Duration::from_secs(60), "not decoded");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn a_table_of_wide_pictures_stays_in_the_pane() {
        let cell = |alt| vec![Inline::Image(picture(alt, Some(png(1000, 600))))];
        let long = "word ".repeat(60);
        let table = Block::Table {
            header: Vec::new(),
            rows: vec![
                vec![cell("one"), cell("two")],
                vec![words("short"), words(&long)],
            ],
        };
        let after = Block::Paragraph(words(&format!("after {long}")));
        let (harness, state) = pane(vec![table, after]);
        let one = harness.get_by_role_and_label(Role::Image, "one").rect();
        let two = harness.get_by_role_and_label(Role::Image, "two").rect();
        assert!(one.width() > 200.0 && one.width() < 260.0, "{one:?}");
        assert!(two.left() >= one.right(), "{one:?} {two:?}");
        let mut lines = 0;
        for node in harness.query_all_by_label_contains("word") {
            lines += 1;
            assert!(node.rect().right() <= 500.0, "{:?}", node.rect());
        }
        assert!(lines >= 2, "{lines}");
        assert!(two.right() <= 500.0, "{two:?}");
        assert_eq!(
            state
                .borrow()
                .images
                .values()
                .flatten()
                .filter(|picture| picture.texture.is_some())
                .count(),
            2
        );
    }

    #[test]
    fn a_column_that_needs_less_leaves_it_to_the_others() {
        let row = vec![words("ab"), words(&"x".repeat(300)), words("cd")];
        let widths = column_widths(&[], &[row], &mut State::default(), 500.0);
        assert_eq!(widths.len(), 3);
        assert!(widths[0] < 30.0 && widths[2] < 30.0, "{widths:?}");
        assert!(widths[1] > 400.0, "{widths:?}");
        let total: f32 = widths.iter().sum();
        assert!(total + 2.0 * TABLE_GAP <= 500.5, "{widths:?}");
    }

    #[test]
    fn short_words_stay_on_one_line_and_narrow_columns_in_the_pane() {
        let mut row: Vec<Vec<Inline>> = ["1", "2", "3", "4", "5", "東京都", "四文字列"]
            .map(words)
            .into();
        row.push(vec![Inline::Image(picture("Linux", None))]);
        row.push(words(&"word ".repeat(60)));
        let (harness, _) = pane(vec![Block::Table {
            header: Vec::new(),
            rows: vec![row],
        }]);
        let one = harness.get_by_label("1").rect();
        for text in ["東京都", "四文字列"] {
            let rect = harness.get_by_label(text).rect();
            assert!(rect.height() < one.height() * 1.6, "{text}: {rect:?}");
        }
        let mut left: f32 = 0.0;
        for node in harness.query_all_by_label_contains("word") {
            assert!(node.rect().right() <= 500.0, "{:?}", node.rect());
            left = left.max(node.rect().width());
        }
        assert!(left > 60.0, "{left}");
    }

    #[test]
    fn a_tall_picture_keeps_the_width_it_is_shown_at() {
        let decoded = decode(&png(1200, 12_000), 16_384).unwrap_or_else(|| panic!("a picture"));
        assert_eq!(decoded.size, [1200, 12_000]);
        // One almost without height has one row.
        let decoded = decode(&png(100_000, 1), 16_384).unwrap_or_else(|| panic!("a picture"));
        assert_eq!(decoded.size, [2048, 1]);
        assert!(decode(b"no picture", 2048).is_none());
    }

    #[test]
    fn a_picture_that_cannot_be_shown_leaves_no_address_to_read() {
        let whole = png(40, 20);
        let half: Buffer = whole[..whole.len() - 20].to_vec().into();
        let last = Block::List {
            ordered: true,
            start: u64::MAX,
            items: vec![vec![], vec![]],
        };
        let (harness, _) = pane(vec![
            Block::Image(picture("", None)),
            Block::Image(picture("its size is there", Some(half))),
            last,
        ]);
        assert!(harness.query_by_label_contains("base64").is_none());
        assert!(
            harness
                .query_by_role_and_label(Role::Image, "its size is there")
                .is_none()
        );
        harness.get_by_label_contains("its size is there");
    }

    #[test]
    fn textures_out_of_view_go_when_there_are_many() {
        let mut state = State::default();
        let image = picture("", Some(png(4, 2)));
        let ctx = egui::Context::default();
        let texture = ctx.load_texture(
            "t",
            ColorImage::filled([4, 2], egui::Color32::RED),
            TextureOptions::LINEAR,
        );
        state
            .picture(&image)
            .unwrap_or_else(|| panic!("a picture"))
            .texture = Some(texture);
        state.held = MAX_HELD;
        state.frame = 1;
        state.let_go();
        assert_eq!(state.held, MAX_HELD);
        state.held += 8;
        // One in view stays, also when it stands elsewhere as well.
        assert!(state.texture(&ctx, &image).is_some());
        state.let_go();
        assert_eq!(state.held, MAX_HELD + 8);
        state.frame = 2;
        state.let_go();
        assert_eq!(state.held, MAX_HELD);
        assert!(state.picture(&image).is_some_and(|p| p.texture.is_none()));
    }
}
