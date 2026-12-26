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
use std::sync::Arc;

use egui::{Align, Rect, RichText, TextureHandle, TextureOptions, Vec2, pos2, vec2};
use ext::{Block, Content, Document, Grid, Image, Inline, Listing, ListingEntry, Style};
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
/// The heading sizes, level 1 to 6, as factors of the body size.
const HEADING_SCALE: [f32; 6] = [1.8, 1.5, 1.3, 1.15, 1.05, 1.0];

/// A picture of a document with more pixels than this shows its alt text.
const MAX_PIXELS: u64 = 64_000_000;
/// The longest side of a picture's texture.
const MAX_TEXTURE: u32 = 2048;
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
            .field("widths", &self.widths)
            .field("table", &self.table)
            .finish()
    }
}

/// A picture of a document.
struct Picture {
    /// The encoded bytes, kept so that their address stays theirs.
    data: Arc<[u8]>,
    /// The size in pixels.
    size: Vec2,
    /// Decoded when the picture first comes into view.
    texture: Option<TextureHandle>,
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
    // The table asks cell by cell, a row's one after the other: the row is
    // read once.
    let last: RefCell<Option<(usize, Vec<String>)>> = RefCell::new(None);
    let cell_text = |row: usize, col: usize| {
        let mut last = last.borrow_mut();
        if last.as_ref().is_none_or(|(at, _)| *at != row) {
            let cells = grid.cells(row..row + 1).into_iter().next();
            *last = Some((row, cells.unwrap_or_default()));
        }
        last.as_ref()
            .and_then(|(_, cells)| cells.get(col))
            .map(|text| text.chars().take(CELL_CHARS).collect::<String>())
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
    egui::ScrollArea::vertical()
        .id_salt("preview-document")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_max_width(width);
            ui.add_space(6.0);
            let mut position = 0usize;
            for block in &document.blocks {
                draw_block(ui, block, state, &mut position);
                ui.add_space(ui.spacing().item_spacing.y * 2.0);
            }
        });
    state.drawn = Drawn::Document {
        blocks: document.blocks.len(),
    };
}

/// One block; `position` counts the blocks and nested blocks laid out so
/// far, what sets one table or code block apart from the next.
fn draw_block(ui: &mut egui::Ui, block: &Block, state: &mut State, position: &mut usize) {
    *position += 1;
    let here = *position;
    let left = ui.cursor().left();
    let right = ui.max_rect().right();
    let width = (right - left).max(0.0);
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
                    format!("{}.", start + i as u64)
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
            ui.set_max_width((width - INDENT - ui.spacing().item_spacing.x).max(0.0));
            for block in blocks {
                draw_block(ui, block, state, position);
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
    egui::Grid::new(("preview-table", key))
        .striped(true)
        .spacing(vec2(12.0, 4.0))
        .show(ui, |ui| {
            if !header.is_empty() {
                for cell in header {
                    ui.vertical(|ui| draw_inlines_strong(ui, cell, state, width));
                }
                ui.end_row();
            }
            for row in rows {
                for cell in row {
                    ui.vertical(|ui| draw_inlines(ui, cell, state, None, width));
                }
                ui.end_row();
            }
        });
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
/// first comes into view, so that a document of many opens at once.
fn draw_image(ui: &mut egui::Ui, image: &Image, state: &mut State, width: f32) {
    if let Some(data) = &image.data {
        let slot = state
            .images
            .entry(data.as_ptr().addr())
            .or_insert_with(|| measure(data));
        if let Some(picture) = slot {
            let scale = (width / picture.size.x).min(1.0);
            let (rect, response) =
                ui.allocate_exact_size(picture.size * scale, egui::Sense::hover());
            response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Image, true, image.alt.clone())
            });
            if ui.is_rect_visible(rect) {
                if picture.texture.is_none() {
                    picture.texture = decode(ui.ctx(), &picture.data);
                    state.held += pixels(picture.texture.as_ref());
                }
                if let Some(texture) = &picture.texture {
                    egui::Image::from_texture(texture).paint_at(ui, rect);
                } else {
                    // Its size could be read and the rest could not.
                    *slot = None;
                    ui.ctx().request_repaint();
                }
            } else if state.held > MAX_HELD {
                state.held -= pixels(picture.texture.take().as_ref());
            }
            if !image.alt.is_empty() {
                response.on_hover_text(&image.alt);
            }
            return;
        }
    }
    let text = if image.alt.is_empty() {
        &image.source
    } else {
        &image.alt
    };
    ui.add(
        egui::Label::new(
            RichText::new(format!("{} {text}", icons::PREVIEW))
                .weak()
                .italics(),
        )
        .wrap(),
    )
    .on_hover_text(&image.source);
}

/// How many pixels a texture has.
fn pixels(texture: Option<&TextureHandle>) -> usize {
    texture.map_or(0, |texture| texture.size().iter().product())
}

/// Reads the size of a picture from its first bytes; `None` for a format
/// the decoder does not know and for a size no preview needs.
fn measure(data: &Arc<[u8]>) -> Option<Picture> {
    let (width, height) = image::ImageReader::new(std::io::Cursor::new(&data[..]))
        .with_guessed_format()
        .ok()?
        .into_dimensions()
        .ok()?;
    let pixels = u64::from(width) * u64::from(height);
    // Sizes on a screen; the precision loss is immaterial.
    #[allow(clippy::cast_precision_loss)]
    (1..=MAX_PIXELS).contains(&pixels).then(|| Picture {
        data: Arc::clone(data),
        size: vec2(width as f32, height as f32),
        texture: None,
    })
}

/// Decodes a picture's bytes into a texture, scaled down where it is larger
/// than any pane.
fn decode(ctx: &egui::Context, data: &[u8]) -> Option<TextureHandle> {
    let mut decoded = image::load_from_memory(data).ok()?;
    let most = ctx
        .input(|input| input.max_texture_side)
        .min(MAX_TEXTURE as usize);
    let most = u32::try_from(most).unwrap_or(MAX_TEXTURE);
    if decoded.width().max(decoded.height()) > most {
        decoded = decoded.thumbnail(most, most);
    }
    let decoded = decoded.into_rgba8();
    let (w, h) = decoded.dimensions();
    let color =
        egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], decoded.as_raw());
    Some(ctx.load_texture("preview-document", color, TextureOptions::LINEAR))
}
