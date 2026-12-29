//! The documents the Preview tab shows: one slot per pane holding the
//! opened document, the frames it rendered as textures, and the render in
//! flight.
//!
//! Rendering decodes pixels, so it never runs on the UI thread: the slot
//! hands its document to a blocking task on the runtime and takes it back
//! with the frame through a channel it polls each frame, showing the last
//! frame or a placeholder meanwhile. Frames are cached per page, size and
//! theme ([`RenderKey`]), a bounded number of them, so paging back shows
//! the page at once; the pane asks for one frame at a time.
//!
//! Text frames are laid out here, only the visible lines of them: with wrap
//! off each line is one row and the view scrolls both ways; with wrap on
//! lines break at the pane width (anywhere, so a monospace line's row count
//! follows from its length and the whole file never needs laying out), the
//! continuation rows start at the text column and the gutter marks them.
//! Find's matches are drawn as backgrounds on the text, the current one
//! darker.
//!
//! The content never sets the pane's width: frames are asked for at the
//! pane's width and scaled down to fit, text scrolls inside a clipped area,
//! and nothing here asks for more than the width it was given.
//!
//! A document that claims a pointer gesture ([`PreviewControl::Pointer`]:
//! a 3D view's orbit by drag, zoom by wheel, reset by double-click) gets
//! the gesture through `set_control` instead of the pane's pan, scroll or
//! 1:1, and a control change keeps the last frame on screen, marked stale,
//! until the next render lands, so an orbit never drops to a spinner.
//!
//! Another part of a document (a sheet, a chapter:
//! [`PreviewControl::Choice`]) is read on the same blocking pool: the
//! document goes to the task and comes back on the new part, and the pane
//! shows the loading state meanwhile. A choice made while one is being read
//! cancels it, and only the last is shown.

use ext::i18n::number;
use ext::t;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

use egui::text::{LayoutJob, TextFormat};
use egui::{Align2, Color32, FontId, Rect, TextStyle, TextureHandle, TextureOptions, pos2, vec2};
use ext::{
    Content, ControlId, ControlValue, Frame, Gesture, InfoSection, PreviewControl, PreviewDoc,
    RenderRequest, TextBlock, TextLayer, Transport,
};
use model::{PaneId, TextPreview};
use platform::fs::SpecialKind;
use runtime::oneshot;
use types::{Attrs, CancelToken, Entry, EntryId, EntryKind, Error, ExtId};

use crate::info_card::{self, Action, Card, Row};
use crate::{content, format, icons, portal, theme};

type Rendered = (Box<dyn PreviewDoc>, Result<Frame, Error>);

/// A part of the document being read, after a choice in the toolbar.
struct Choosing {
    cancel: CancelToken,
    rx: oneshot::Receiver<(Box<dyn PreviewDoc>, Result<(), Error>)>,
}

impl Drop for Choosing {
    /// Nobody waits for the part any more: another file was selected, or
    /// the pane closed.
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

/// Requests are rounded up to this many pixels so a slow resize does not
/// re-render on every frame.
pub const QUANTUM: f32 = 64.0;

/// The largest frame asked for at actual size, per axis, within what GPUs
/// take as one texture.
pub const MAX_ACTUAL: u32 = 8192;

/// How many rendered frames a slot keeps: the pages of a document paged
/// through, so going back costs nothing.
const CACHE: usize = 32;

/// A tab counts as this many columns.
const TAB_COLUMNS: u32 = 4;

/// Content kind of a text document, for the pinned section setting.
pub const KIND_TEXT: &str = "text";
/// Content kind of a single raster, for the pinned section setting.
pub const KIND_IMAGE: &str = "image";

/// The previewers whose pictures show over the checkerboard where they are
/// transparent.
const PICTURES: [ExtId; 4] = [
    ExtId("preview-image"),
    ExtId("preview-icons"),
    ExtId("preview-psd"),
    ExtId("preview-heic"),
];
/// Content kind of a paged document, for the pinned section setting.
pub const KIND_PAGES: &str = "pages";

/// What a frame was rendered for: the page, the requested size and the
/// theme. The same key never renders twice while the frame is cached.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RenderKey {
    /// The page, zero-based.
    pub page: usize,
    /// The requested width in pixels.
    pub width: u32,
    /// The requested height in pixels.
    pub height: u32,
    /// Rendered for the dark theme.
    pub dark: bool,
}

/// A rendered frame kept as a texture.
struct Cached {
    key: RenderKey,
    texture: TextureHandle,
    /// The frame's size in pixels, which is at most the requested one.
    size: (u32, u32),
    /// Some of it shows what is behind it.
    transparent: bool,
    /// The slot's tick when it was last drawn, for eviction.
    used: u64,
    /// Rendered before a control changed the document: shown until the
    /// next frame for its key lands, which `request` starts.
    stale: bool,
    /// What the document said of the page when it was rendered.
    sections: Vec<InfoSection>,
    status: Vec<String>,
}

/// Wrapped row counts per line at one column width, with prefix sums so a
/// scroll offset maps to a line by binary search.
struct WrapIndex {
    cols: u32,
    rows: Vec<u32>,
    /// `starts[i]` is the first row of line `i`; one more entry holds the
    /// total.
    starts: Vec<u32>,
    dirty: bool,
}

impl WrapIndex {
    fn new(cells: &[u32], cols: u32) -> Self {
        let rows: Vec<u32> = cells.iter().map(|c| c.div_ceil(cols).max(1)).collect();
        let mut index = Self {
            cols,
            rows,
            starts: Vec::new(),
            dirty: true,
        };
        index.rebuild();
        index
    }

    fn rebuild(&mut self) {
        let mut starts = Vec::with_capacity(self.rows.len() + 1);
        let mut total = 0u32;
        for rows in &self.rows {
            starts.push(total);
            total = total.saturating_add(*rows);
        }
        starts.push(total);
        self.starts = starts;
        self.dirty = false;
    }

    fn total(&self) -> u32 {
        self.starts.last().copied().unwrap_or(0)
    }

    /// The line holding `row`.
    fn line_at(&self, row: u32) -> usize {
        self.starts.partition_point(|s| *s <= row).saturating_sub(1)
    }
}

/// A text frame prepared for drawing: the block, its line ranges, the
/// column count of each line, and the wrap index of the last width.
pub struct TextView {
    block: TextBlock,
    lines: Vec<Range<usize>>,
    cells: Vec<u32>,
    max_cells: u32,
    wrap: Option<WrapIndex>,
}

impl TextView {
    fn new(block: TextBlock) -> Self {
        let lines = line_ranges(&block.text);
        let cells: Vec<u32> = lines
            .iter()
            .map(|range| columns(&block.text[range.clone()]))
            .collect();
        let max_cells = cells.iter().copied().max().unwrap_or(0);
        Self {
            block,
            lines,
            cells,
            max_cells,
            wrap: None,
        }
    }

    /// The text.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.block.text
    }

    /// The zero-based line holding byte `offset`.
    #[must_use]
    pub fn line_of(&self, offset: usize) -> usize {
        self.lines
            .partition_point(|range| range.start <= offset)
            .saturating_sub(1)
    }

    /// The wrap index for `cols` columns, built or rebuilt as needed.
    fn wrap_index(&mut self, cols: u32) -> &mut WrapIndex {
        let stale = self.wrap.as_ref().is_none_or(|w| w.cols != cols);
        if stale {
            self.wrap = Some(WrapIndex::new(&self.cells, cols));
        }
        let index = self
            .wrap
            .as_mut()
            .unwrap_or_else(|| unreachable!("just set"));
        if index.dirty {
            index.rebuild();
        }
        index
    }
}

/// How many columns `line` takes: a tab is [`TAB_COLUMNS`], anything else
/// one.
fn columns(line: &str) -> u32 {
    line.chars()
        .map(|c| if c == '\t' { TAB_COLUMNS } else { 1 })
        .sum()
}

/// What one line of text looked like when it was last drawn, for tests.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DrawnLine {
    /// Zero-based line number.
    pub line: usize,
    /// Rows the line took.
    pub rows: usize,
    /// Width of the laid-out text in points.
    pub width: f32,
    /// Where the text starts, in points from the left of the content.
    pub x: f32,
    /// Where the gutter starts: the content's left edge.
    pub gutter_x: f32,
}

/// How a text frame is drawn: the settings, find's matches and a line to
/// scroll into view.
#[derive(Debug, Clone, Copy, Default)]
pub struct TextOptions<'a> {
    /// Lines break at the width.
    pub wrap: bool,
    /// Line numbers in the gutter.
    pub numbers: bool,
    /// Byte ranges drawn with a highlight background.
    pub highlights: &'a [Range<usize>],
    /// The index into `highlights` drawn stronger: the current match.
    pub current: Option<usize>,
    /// A line to bring into view this frame.
    pub scroll_to_line: Option<usize>,
}

impl TextOptions<'_> {
    /// The settings alone: no highlights, no scrolling.
    #[must_use]
    pub fn from_settings(settings: TextPreview) -> Self {
        Self {
            wrap: settings.wrap,
            numbers: settings.line_numbers,
            ..Self::default()
        }
    }
}

/// One pane's document and its frames.
#[derive(Default)]
#[allow(clippy::struct_excessive_bools)]
pub struct Slot {
    entry: Option<EntryId>,
    doc: Option<Box<dyn PreviewDoc>>,
    /// The document's playback, also while the document is out.
    transport: Option<Arc<dyn Transport>>,
    /// Playback was stopped or started while a frame was drawn, which may
    /// show the moment before.
    outrun: bool,
    pending: Option<(RenderKey, oneshot::Receiver<Rendered>)>,
    textures: Vec<Cached>,
    tick: u64,
    /// The laid-out text frame and the theme it was rendered for.
    text: Option<(bool, TextView)>,
    /// Content the pane lays out itself (a file list, a grid, a
    /// document), when the document offers it; the frame is not rendered
    /// then.
    content: Option<Content>,
    /// Whether the document offers content the pane lays out, also while a
    /// part of it is read or could not be.
    laid_out: bool,
    /// The layout state of that content: folds, picture textures.
    content_state: content::State,
    /// The page shown, zero-based; [`turn`](Self::turn) changes it.
    page: usize,
    pages: Option<usize>,
    text_layer: Option<TextLayer>,
    sections: Vec<InfoSection>,
    status: Vec<String>,
    controls: Vec<PreviewControl>,
    error: Option<String>,
    /// The document shows a prefix of a remote file: the bytes served and
    /// the file's size; the pane offers *Load more*.
    prefix: Option<(u64, Option<u64>)>,
    /// A remote file above the size cap for whole-file previews: its size
    /// and the cap; the pane offers *Preview anyway*.
    capped: Option<(u64, u64)>,
    /// The source the capped file is on, for *Always preview on <source>*.
    cap_source: Option<String>,
    /// The name of the provider that source is on, for the card's head.
    cap_provider: Option<String>,
    /// A whole remote file is being fetched for the preview: the bytes
    /// read so far and the file's size.
    download: Option<(u64, Option<u64>)>,
    /// No previewer claims the file: the pane shows the File info card,
    /// centred.
    placeholder: Option<Placeholder>,
    /// The previewer that opened the document, by its extension's id: what
    /// the File info card's pin is remembered under.
    previewer: Option<ExtId>,
    /// The centred card's folds, for as long as the pane shows this file.
    card: info_card::State,
    /// Control changes made while the document was out rendering.
    queued: Vec<(ControlId, ControlValue)>,
    /// The part being read.
    choosing: Option<Choosing>,
    /// The part to read next, by its control and its position: the last
    /// one picked, until the document is there to read it.
    wanted: Option<(ControlId, usize)>,
    /// The pass a picked part was first shown in. What scrolls in it is
    /// remembered under this number, so every part starts at its top.
    part: Option<u64>,
    /// Rasters at actual pixels instead of fitted to the pane.
    pub actual_size: bool,
    /// The language the frames were rendered in: one may have a text of the
    /// interface in it, such as the sample of a font.
    language: String,
    /// How far the picture is panned at actual size.
    pan: egui::Vec2,
    drawn: Vec<DrawnLine>,
    h_scroll: bool,
    frame_rect: Option<Rect>,
}

impl std::fmt::Debug for Slot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Slot")
            .field("entry", &self.entry)
            .field("open", &self.doc.is_some())
            .field("pending", &self.pending.is_some())
            .field("page", &self.page)
            .field("pages", &self.pages)
            .field("frames", &self.textures.len())
            .field("error", &self.error)
            .finish_non_exhaustive()
    }
}

impl Slot {
    fn reset(&mut self, entry: Option<EntryId>) {
        *self = Self {
            entry,
            ..Self::default()
        };
    }

    /// Shows the page `delta` further on, within the document. What was
    /// said of the page before goes: its error, which its own render brings
    /// back, and the facts of the footer and of File info, for those of the
    /// page shown now when it was rendered already.
    pub fn turn(&mut self, delta: isize) {
        let last = self.pages.unwrap_or(1).saturating_sub(1);
        let page = self.page.saturating_add_signed(delta).min(last);
        if page == self.page || (self.doc.is_none() && self.pending.is_none()) {
            return;
        }
        self.page = page;
        self.error = None;
        if let Some(cached) = self
            .textures
            .iter()
            .filter(|cached| cached.key.page == page)
            .max_by_key(|cached| cached.used)
        {
            self.sections.clone_from(&cached.sections);
            self.status.clone_from(&cached.status);
        }
    }

    /// The page shown, zero-based.
    #[must_use]
    pub fn page(&self) -> usize {
        self.page
    }

    fn take_facts(&mut self, doc: &dyn PreviewDoc) {
        self.pages = doc.pages().or(self.pages);
        self.sections = doc.sections();
        self.status = doc.status();
        self.controls = doc.controls();
        self.content = doc.content();
        self.laid_out = self.content.is_some();
        self.transport = doc.transport();
        // The layer grows as pages render; copy it when it changed.
        let size = |layer: &TextLayer| {
            (
                layer.pages.len(),
                layer.pages.iter().map(String::len).sum::<usize>(),
            )
        };
        let fresh = doc.text_layer();
        if fresh.map(size) != self.text_layer.as_ref().map(size) {
            self.text_layer = fresh.cloned();
        }
    }

    fn set_doc(&mut self, doc: Box<dyn PreviewDoc>) {
        self.download = None;
        self.pages = None;
        self.text_layer = None;
        self.take_facts(&*doc);
        self.page = 0;
        self.error = None;
        self.capped = None;
        self.placeholder = None;
        self.prefix = None;
        self.textures.clear();
        self.text = None;
        self.content_state = content::State::default();
        self.choosing = None;
        self.wanted = None;
        self.part = None;
        self.doc = Some(doc);
    }

    /// The entry the slot is about: the one the pane's preview follows.
    #[must_use]
    pub fn entry(&self) -> Option<EntryId> {
        self.entry
    }

    /// The prefix the document shows of a remote file, as the bytes served
    /// and the file's size, when it shows one.
    #[must_use]
    pub fn prefix(&self) -> Option<(u64, Option<u64>)> {
        self.prefix
    }

    /// The size and the cap of a remote file held behind *Preview this
    /// file*.
    #[must_use]
    pub fn capped(&self) -> Option<(u64, u64)> {
        self.capped
    }

    /// Whether a whole remote file is being fetched for the preview, which
    /// Escape cancels.
    #[must_use]
    pub fn downloading(&self) -> bool {
        self.download.is_some() && self.doc.is_none()
    }

    /// How far that download is: the bytes read and the file's size.
    #[must_use]
    pub fn download(&self) -> Option<(u64, Option<u64>)> {
        self.download
    }

    /// The placeholder shown because no previewer claims the file, if so.
    #[must_use]
    pub fn placeholder(&self) -> Option<&Placeholder> {
        self.placeholder.as_ref()
    }

    /// Whether a render is in flight.
    #[must_use]
    pub fn rendering(&self) -> bool {
        self.pending.is_some()
    }

    /// Whether a frame has been shown for the current document, or the
    /// pane lays its content out itself.
    #[must_use]
    pub fn has_frame(&self) -> bool {
        !self.textures.is_empty() || self.text.is_some() || self.content.is_some()
    }

    /// The content the pane lays out itself for the document, when it
    /// offers one: a file list, a grid or a document.
    #[must_use]
    pub fn content(&self) -> Option<&Content> {
        self.content.as_ref()
    }

    /// What the content layout drew in the last frame.
    #[must_use]
    pub fn content_drawn(&self) -> &content::Drawn {
        &self.content_state.drawn
    }

    /// The content layout's state, for the tests: what is folded.
    #[must_use]
    pub fn content_state(&self) -> &content::State {
        &self.content_state
    }

    /// Whether a document is open or on its way.
    #[must_use]
    pub fn has_doc(&self) -> bool {
        self.doc.is_some() || self.out()
    }

    /// Whether the document is with a task and comes back.
    fn out(&self) -> bool {
        self.pending.is_some() || self.choosing.is_some()
    }

    /// Whether a picked part of the document is being read or waits for it.
    #[must_use]
    pub fn choosing(&self) -> bool {
        self.choosing.is_some() || self.wanted.is_some()
    }

    /// The document's page count, when it has pages.
    #[must_use]
    pub fn pages(&self) -> Option<usize> {
        self.pages
    }

    /// The content kind for the pinned-section setting, once a document is
    /// known: paged, text, or image.
    #[must_use]
    pub fn kind(&self) -> Option<&'static str> {
        if !self.has_doc() {
            return None;
        }
        Some(match (self.pages, self.text_layer.is_some()) {
            (Some(_), _) => KIND_PAGES,
            (None, true) => KIND_TEXT,
            (None, false) => KIND_IMAGE,
        })
    }

    /// Whether the content is text the pane lays out.
    #[must_use]
    pub fn is_text(&self) -> bool {
        self.kind() == Some(KIND_TEXT)
    }

    /// Whether the content is a raster without pages: not a table or a
    /// document, which the pane lays out and which has no size of its own.
    #[must_use]
    pub fn is_raster(&self) -> bool {
        self.kind() == Some(KIND_IMAGE) && !self.laid_out
    }

    /// The previewer that opened the document, by its extension's id.
    #[must_use]
    pub fn previewer(&self) -> Option<ExtId> {
        self.previewer
    }

    /// The document's info sections.
    #[must_use]
    pub fn sections(&self) -> &[InfoSection] {
        &self.sections
    }

    /// The document's status facts.
    #[must_use]
    pub fn status(&self) -> &[String] {
        &self.status
    }

    /// The previewer's own controls.
    #[must_use]
    pub fn controls(&self) -> &[PreviewControl] {
        &self.controls
    }

    /// The document's text, one string per page, for find; as far as the
    /// previewer has it (a paged document may fill it page by page).
    #[must_use]
    pub fn text_layer(&self) -> Option<&TextLayer> {
        self.text_layer.as_ref()
    }

    /// The laid-out text frame, when the content is text.
    #[must_use]
    pub fn text_view(&self) -> Option<&TextView> {
        self.text.as_ref().map(|(_, view)| view)
    }

    /// The laid-out text frame, for drawing it.
    pub fn text_view_mut(&mut self) -> Option<&mut TextView> {
        self.text.as_mut().map(|(_, view)| view)
    }

    /// The pixel size of the most recently drawn frame of `page`, if one is
    /// cached; it says the page's aspect.
    #[must_use]
    pub fn frame_size(&self, page: usize) -> Option<(u32, u32)> {
        self.textures
            .iter()
            .filter(|c| c.key.page == page)
            .max_by_key(|c| c.used)
            .map(|c| c.size)
    }

    /// The document's playback control, when it is media.
    #[must_use]
    pub fn transport(&self) -> Option<&dyn Transport> {
        self.transport.as_deref()
    }

    /// What went wrong, if anything.
    #[must_use]
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// The text lines drawn in the last frame.
    #[must_use]
    pub fn drawn_lines(&self) -> &[DrawnLine] {
        &self.drawn
    }

    /// Whether the last frame needed a horizontal scrollbar.
    #[must_use]
    pub fn h_scrollbar(&self) -> bool {
        self.h_scroll
    }

    /// Where the frame was drawn in the last frame.
    #[must_use]
    pub fn frame_rect(&self) -> Option<Rect> {
        self.frame_rect
    }

    /// How far a picture at actual size is panned, in points.
    #[must_use]
    pub fn pan_offset(&self) -> egui::Vec2 {
        self.pan
    }

    /// Sets one of the previewer's controls; the next render reflects it.
    /// While the document is out rendering the change waits for it. The
    /// frames rendered so far stay on screen, stale, until the next one.
    pub fn set_control(&mut self, id: ControlId, value: ControlValue) {
        match self.doc.as_mut() {
            Some(doc) => {
                if let Err(error) = doc.set_control(id, value) {
                    tracing::warn!(%error, control = id.0, "control not set");
                }
                self.controls = doc.controls();
                self.sections = doc.sections();
                self.content = doc.content();
                self.outdate();
            }
            None if self.pending.is_some() || self.choosing.is_some() => {
                self.queued.push((id, value));
            }
            None => {}
        }
    }

    /// Picks the part at `index` of the document's [`PreviewControl::Choice`]
    /// `id`. The toolbar names it from now on and what was shown goes; the
    /// pane's next frame has it read. A part that is still being
    /// read for an earlier choice is given up.
    pub fn choose(&mut self, id: ControlId, index: usize) {
        if !self.has_doc() {
            return;
        }
        let failed = self.error.is_some();
        let Some(current) = self.controls.iter_mut().find_map(|control| match control {
            PreviewControl::Choice {
                id: this, current, ..
            } if *this == id => Some(current),
            _ => None,
        }) else {
            return;
        };
        // The current part again is read again only when it could not be.
        if *current == index && !failed {
            return;
        }
        *current = index;
        self.wanted = Some((id, index));
        if let Some(choosing) = &self.choosing {
            choosing.cancel.cancel();
        }
        self.clear_shown();
    }

    /// Drops what is shown of the document.
    fn clear_shown(&mut self) {
        self.content = None;
        self.text = None;
        self.textures.clear();
        self.error = None;
    }

    /// Hands the document to a task that reads the wanted part, when there
    /// is one and the document is here.
    fn read_wanted(&mut self, ctx: &egui::Context) {
        if self.doc.is_none() {
            return;
        }
        let Some((id, index)) = self.wanted.take() else {
            return;
        };
        let Some(mut doc) = self.doc.take() else {
            return;
        };
        let cancel = CancelToken::new();
        let value = ControlValue::Choice {
            index,
            cancel: cancel.clone(),
        };
        let (tx, rx) = oneshot::channel();
        runtime::handle().spawn_blocking(move || {
            let result = doc.set_control(id, value);
            let _ = tx.send((doc, result));
        });
        self.choosing = Some(Choosing { cancel, rx });
        ctx.request_repaint_after(Duration::from_millis(16));
    }

    /// Takes the document back from the task that read a part, if it is
    /// done, and shows the part, unless another one was picked meanwhile.
    fn poll_choice(&mut self, ctx: &egui::Context) {
        let Some(choosing) = self.choosing.as_mut() else {
            return;
        };
        match choosing.rx.try_recv() {
            Ok((mut doc, result)) => {
                self.choosing = None;
                set_queued(&mut *doc, std::mem::take(&mut self.queued));
                if self.wanted.is_none() {
                    match result {
                        Ok(()) => {
                            self.clear_shown();
                            self.pages = None;
                            self.text_layer = None;
                            self.page = 0;
                            self.content_state = content::State::default();
                            self.part = Some(ctx.cumulative_pass_nr());
                            self.take_facts(&*doc);
                        }
                        Err(error) => self.error = Some(ext::said(&error)),
                    }
                }
                self.doc = Some(doc);
            }
            Err(oneshot::error::TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(16));
            }
            Err(oneshot::error::TryRecvError::Closed) => {
                self.choosing = None;
                self.wanted = None;
                self.transport = None;
                self.error = Some(t!("preview-part-lost"));
            }
        }
    }

    /// Starts playback, or pauses it, and has the picture drawn once more:
    /// it stays where playback stands then.
    pub fn play_pause(&mut self) {
        let Some(transport) = self.transport() else {
            return;
        };
        if transport.playing() {
            transport.pause();
        } else {
            transport.play();
        }
        self.outrun = self.pending.is_some();
        self.outdate();
    }

    /// Marks every frame stale, to be rendered again, and drops the text
    /// layout, which the next request lays out anew.
    fn outdate(&mut self) {
        for cached in &mut self.textures {
            cached.stale = true;
        }
        self.text = None;
    }

    /// The id of the document's control for `gesture`, when it claims it.
    #[must_use]
    pub fn gesture(&self, gesture: Gesture) -> Option<ControlId> {
        self.controls.iter().find_map(|control| match control {
            PreviewControl::Pointer { id, gesture: g, .. } if *g == gesture => Some(*id),
            _ => None,
        })
    }

    /// Whether the document claims any pointer gesture, so the frame has
    /// to sense the pointer.
    #[must_use]
    pub fn claims_pointer(&self) -> bool {
        self.controls
            .iter()
            .any(|control| matches!(control, PreviewControl::Pointer { .. }))
    }

    /// Hands the pointer gestures the document claims to it: the drag's
    /// movement, the unmodified wheel's scroll (the modifier is the pane's
    /// zoom) and a double-click on `response`, the frame.
    pub fn forward_gestures(&mut self, ui: &egui::Ui, response: &egui::Response) {
        if let Some(id) = self.gesture(Gesture::Drag)
            && response.dragged_by(egui::PointerButton::Primary)
        {
            let delta = response.drag_delta();
            if delta != egui::Vec2::ZERO {
                self.set_control(
                    id,
                    ControlValue::Delta {
                        x: delta.x,
                        y: delta.y,
                    },
                );
            }
        }
        if let Some(id) = self.gesture(Gesture::Wheel)
            && response.hovered()
        {
            let delta = ui.input(|i| {
                if i.modifiers.command || i.modifiers.ctrl {
                    egui::Vec2::ZERO
                } else {
                    i.smooth_scroll_delta
                }
            });
            if delta != egui::Vec2::ZERO {
                self.set_control(
                    id,
                    ControlValue::Delta {
                        x: delta.x,
                        y: delta.y,
                    },
                );
            }
        }
        if let Some(id) = self.gesture(Gesture::DoubleClick)
            && response.double_clicked()
        {
            self.set_control(id, ControlValue::Pressed);
        }
    }

    /// The pane's scroll sources for a frame at actual size: all of them,
    /// less the drag and the wheel when the document claims them.
    #[must_use]
    pub fn scroll_source(&self) -> egui::scroll_area::ScrollSource {
        let mut source = egui::scroll_area::ScrollSource::ALL;
        if self.gesture(Gesture::Drag).is_some() {
            source.drag = egui::scroll_area::DragScroll::Never;
        }
        if self.gesture(Gesture::Wheel).is_some() {
            source.mouse_wheel = false;
        }
        source
    }

    /// Takes a finished render or a part that was read back, if any, and
    /// has the wanted part read.
    fn poll(&mut self, ctx: &egui::Context, pane: PaneId) {
        self.poll_choice(ctx);
        self.poll_render(ctx, pane);
        self.read_wanted(ctx);
    }

    /// Takes a finished render back, if any.
    fn poll_render(&mut self, ctx: &egui::Context, pane: PaneId) {
        let Some((key, rx)) = self.pending.as_mut() else {
            return;
        };
        let key = *key;
        match rx.try_recv() {
            Ok((mut doc, result)) => {
                self.pending = None;
                let queued = std::mem::take(&mut self.queued);
                let changed = !queued.is_empty();
                set_queued(&mut *doc, queued);
                if self.wanted.is_some() {
                    // A frame of the part before.
                    self.doc = Some(doc);
                    return;
                }
                // Another page may be shown by now, and keeps its own facts.
                let before =
                    (key.page != self.page).then(|| (self.sections.clone(), self.status.clone()));
                self.take_facts(&*doc);
                self.doc = Some(doc);
                match result {
                    Ok(Frame::Rgba {
                        width,
                        height,
                        data,
                    }) => {
                        let image = egui::ColorImage::from_rgba_unmultiplied(
                            [width as usize, height as usize],
                            &data,
                        );
                        let transparent = image.pixels.iter().any(|p| !p.is_opaque());
                        let texture = ctx.load_texture(
                            format!("preview-{}-{}-{}", pane.0, key.page, key.width),
                            image,
                            TextureOptions::LINEAR,
                        );
                        self.remember(key, texture, (width, height), transparent);
                        self.text = None;
                        self.error = None;
                    }
                    Ok(Frame::Text(block)) => {
                        self.text = Some((key.dark, TextView::new(block)));
                        self.textures.clear();
                        self.error = None;
                    }
                    Ok(Frame::External(_)) => {
                        self.error = Some(t!("preview-external-textures"));
                    }
                    Err(error) if before.is_none() => self.error = Some(ext::said(&error)),
                    Err(_) => {}
                }
                if let Some((sections, status)) = before {
                    (self.sections, self.status) = (sections, status);
                }
                if std::mem::take(&mut self.outrun) || changed {
                    // The frame is of the document before the change: shown
                    // until the next request renders it again.
                    self.outdate();
                }
            }
            Err(oneshot::error::TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(16));
            }
            Err(oneshot::error::TryRecvError::Closed) => {
                self.pending = None;
                self.transport = None;
                self.error = Some(t!("preview-frame-lost"));
            }
        }
    }

    /// Keeps a frame, dropping the least recently drawn one past the cap.
    fn remember(
        &mut self,
        key: RenderKey,
        texture: TextureHandle,
        size: (u32, u32),
        transparent: bool,
    ) {
        self.textures.retain(|c| c.key != key);
        if self.textures.len() >= CACHE
            && let Some(oldest) = self
                .textures
                .iter()
                .enumerate()
                .min_by_key(|(_, c)| c.used)
                .map(|(i, _)| i)
        {
            self.textures.remove(oldest);
        }
        self.tick += 1;
        self.textures.push(Cached {
            key,
            texture,
            size,
            transparent,
            used: self.tick,
            stale: false,
            sections: self.sections.clone(),
            status: self.status.clone(),
        });
    }

    /// Starts a render for `key` on the runtime's blocking pool, unless a
    /// render is in flight, the frame is cached and not stale, or the
    /// content is text already laid out for the theme. `scale` is the
    /// display's.
    pub fn request(&mut self, ctx: &egui::Context, key: RenderKey, scale: f32) {
        if self.pending.is_some() {
            return;
        }
        // Looked at with no render under way: one that was when the language
        // changed is of the language before.
        let language = ext::i18n::language();
        if self.language != language {
            self.outdate();
            self.language = language;
        }
        if self.textures.iter().any(|c| c.key == key && !c.stale) {
            return;
        }
        // Text lays itself out; one render per document and theme is enough.
        if self
            .text
            .as_ref()
            .is_some_and(|(dark, _)| *dark == key.dark)
        {
            return;
        }
        let Some(mut doc) = self.doc.take() else {
            return;
        };
        let req = RenderRequest {
            width: key.width,
            height: key.height,
            scale,
            dark: key.dark,
        };
        let (tx, rx) = oneshot::channel();
        runtime::handle().spawn_blocking(move || {
            let result = doc.render(key.page, req);
            let _ = tx.send((doc, result));
        });
        self.pending = Some((key, rx));
        ctx.request_repaint_after(Duration::from_millis(16));
    }

    /// The cached frame for `key`, marked as drawn.
    pub fn texture(&mut self, key: RenderKey) -> Option<(TextureHandle, (u32, u32))> {
        self.tick += 1;
        let tick = self.tick;
        let cached = self.textures.iter_mut().find(|c| c.key == key)?;
        cached.used = tick;
        Some((cached.texture.clone(), cached.size))
    }

    /// Whether a frame shows over the checkerboard: a picture or an icon
    /// that is transparent somewhere. The frames of the other previewers
    /// keep the pane's background, such as the waveform of a song.
    #[must_use]
    pub fn over_checkerboard(&self, texture: &TextureHandle) -> bool {
        self.previewer.is_some_and(|id| PICTURES.contains(&id))
            && self
                .textures
                .iter()
                .any(|c| c.transparent && c.texture.id() == texture.id())
    }

    /// The most recently drawn frame of `page` at any size, to show while
    /// the right size renders.
    pub fn any_texture(&mut self, page: usize) -> Option<(TextureHandle, (u32, u32))> {
        self.tick += 1;
        let tick = self.tick;
        let cached = self
            .textures
            .iter_mut()
            .filter(|c| c.key.page == page)
            .max_by_key(|c| c.used)?;
        cached.used = tick;
        Some((cached.texture.clone(), cached.size))
    }
}

/// Sets the control changes that waited for the document.
fn set_queued(doc: &mut dyn PreviewDoc, queued: Vec<(ControlId, ControlValue)>) {
    for (id, value) in queued {
        if let Err(error) = doc.set_control(id, value) {
            tracing::warn!(%error, control = id.0, "control not set");
        }
    }
}

/// Byte ranges of the lines of `text`, without their line ends.
fn line_ranges(text: &str) -> Vec<Range<usize>> {
    let mut lines = Vec::new();
    let mut start = 0;
    for (i, b) in text.bytes().enumerate() {
        if b == b'\n' {
            let end = if i > start && text.as_bytes()[i - 1] == b'\r' {
                i - 1
            } else {
                i
            };
            lines.push(start..end);
            start = i + 1;
        }
    }
    if start < text.len() || lines.is_empty() {
        lines.push(start..text.len());
    }
    lines
}

/// The previews of every pane.
#[derive(Debug, Default)]
pub struct Previews {
    slots: HashMap<PaneId, Slot>,
}

impl Previews {
    /// Drops what is shown for the panes `keep` says no to.
    pub fn retain(&mut self, keep: impl Fn(PaneId) -> bool) {
        self.slots.retain(|pane, _| keep(*pane));
    }

    fn slot(&mut self, pane: PaneId) -> &mut Slot {
        self.slots.entry(pane).or_default()
    }

    /// The pane's slot, if it has one.
    #[must_use]
    pub fn get(&self, pane: PaneId) -> Option<&Slot> {
        self.slots.get(&pane)
    }

    /// The pane's slot, for the pane's controls.
    pub fn get_mut(&mut self, pane: PaneId) -> &mut Slot {
        self.slot(pane)
    }

    /// A document arrived for `pane`, about `entry`, opened by
    /// `previewer`.
    pub fn ready(
        &mut self,
        pane: PaneId,
        doc: Box<dyn PreviewDoc>,
        entry: Option<EntryId>,
        previewer: ExtId,
    ) {
        let slot = self.slot(pane);
        if slot.entry != entry {
            slot.reset(entry);
        }
        slot.set_doc(doc);
        slot.previewer = Some(previewer);
    }

    /// No document could be opened for `pane`'s selection.
    pub fn failed(&mut self, pane: PaneId, error: &Error, entry: Option<EntryId>) {
        let slot = self.slot(pane);
        if slot.entry != entry {
            slot.reset(entry);
        }
        slot.capped = None;
        slot.download = None;
        slot.placeholder = None;
        slot.error = Some(ext::said(error));
    }

    /// No previewer claims `pane`'s selection, about `entry`: the pane
    /// shows the File info card, centred; `permissions` is the file's
    /// mode string and `owner:group`, where they could be read.
    pub fn none(&mut self, pane: PaneId, permissions: Option<String>, entry: Option<EntryId>) {
        let slot = self.slot(pane);
        if slot.entry != entry {
            slot.reset(entry);
        }
        slot.doc = None;
        slot.transport = None;
        slot.previewer = None;
        slot.error = None;
        slot.capped = None;
        slot.download = None;
        slot.placeholder = Some(Placeholder {
            empty: false,
            special: None,
            permissions,
        });
    }

    /// `pane`'s selection is a socket, a pipe or a device, or a link to
    /// one, which is never read: the pane shows the File info card with
    /// what the entry is — `kind`, where the platform says — and no
    /// button.
    pub fn special(
        &mut self,
        pane: PaneId,
        kind: Option<SpecialKind>,
        permissions: Option<String>,
        entry: Option<EntryId>,
    ) {
        self.none(pane, permissions, entry);
        if let Some(placeholder) = &mut self.slot(pane).placeholder {
            placeholder.special = Some(kind);
        }
    }

    /// `pane`'s selection is an empty file, which no previewer is given:
    /// the pane shows the File info card with *Move to trash*.
    pub fn empty(&mut self, pane: PaneId, permissions: Option<String>, entry: Option<EntryId>) {
        self.none(pane, permissions, entry);
        if let Some(placeholder) = &mut self.slot(pane).placeholder {
            placeholder.empty = true;
        }
    }

    /// The document just opened for `pane` shows the first `served` bytes
    /// of a remote file of `total` bytes.
    pub fn prefix(&mut self, pane: PaneId, served: u64, total: Option<u64>) {
        self.slot(pane).prefix = Some((served, total));
    }

    /// `pane`'s selection is a remote file of `size` bytes above `cap`,
    /// about `entry`; nothing opens until *Preview this file*. `source`
    /// is the account or host the file is on and the name of its
    /// provider.
    pub fn capped(
        &mut self,
        pane: PaneId,
        size: u64,
        cap: u64,
        source: (Option<String>, Option<String>),
        entry: Option<EntryId>,
    ) {
        let slot = self.slot(pane);
        if slot.entry != entry {
            slot.reset(entry);
        }
        slot.doc = None;
        slot.transport = None;
        slot.previewer = None;
        slot.error = None;
        slot.placeholder = None;
        slot.download = None;
        slot.capped = Some((size, cap));
        (slot.cap_source, slot.cap_provider) = source;
    }

    /// A whole remote file is being fetched for `pane`'s preview, which
    /// is about `entry`: `read` of `total` bytes so far. The size-limit
    /// card, if it was shown, gives way to the download. The report may
    /// come before the pane has laid out anything for the file, and a
    /// stream that stalls sends no second one: the slot is the file's
    /// from here on, so the next layout keeps what was reported.
    pub fn progress(
        &mut self,
        pane: PaneId,
        entry: Option<EntryId>,
        read: u64,
        total: Option<u64>,
    ) {
        let slot = self.slot(pane);
        if slot.entry != entry {
            slot.reset(entry);
        }
        slot.capped = None;
        slot.download = Some((read, total));
    }

    /// The size-limit card's button was pressed: the card goes at once,
    /// and the pane shows the download until the file arrives.
    pub fn fetching(&mut self, pane: PaneId) {
        let slot = self.slot(pane);
        if let Some((size, _)) = slot.capped.take() {
            slot.download = Some((0, Some(size)));
        }
    }

    /// Brings `pane`'s slot up to date with the entry the app is following:
    /// clears it when that changed and takes back a finished render.
    pub fn sync(&mut self, ctx: &egui::Context, pane: PaneId, target: Option<EntryId>) -> &Slot {
        let slot = self.slot(pane);
        if slot.entry != target {
            slot.reset(target);
        }
        slot.poll(ctx, pane);
        slot
    }

    /// Draws `pane`'s content into the space the caller allocated: the
    /// frame fitted to it, text scrolling inside it, or the Portal burst
    /// while it loads; a prefix of a remote file ends in a *Load more* bar
    /// and a file above the cap shows its facts and *Preview anyway*.
    /// Where there is a file and nothing to show for it — no previewer
    /// claims it, a library is missing, the preview failed — the File info
    /// card stands centred with what can be done about it; `around` is
    /// what the card needs to know of the machine. Returns what a button
    /// asked for.
    pub fn content(
        &mut self,
        ui: &mut egui::Ui,
        pane: PaneId,
        target: Option<EntryId>,
        entry: Option<&Entry>,
        text_settings: TextPreview,
        around: &Around<'_>,
    ) -> Option<PreviewAct> {
        let slot = self.slot(pane);
        let shown = entry.filter(|e| Some(e.id) == target);
        // A picked part under an id of its own: it starts at its top.
        let mut part = slot
            .part
            .map(|part| ui.new_child(egui::UiBuilder::new().id_salt(("preview-part", part))));
        let ui = part.as_mut().unwrap_or(ui);
        if let Some((size, cap)) = slot.capped
            && let Some(entry) = shown
        {
            let source = (slot.cap_source.clone(), slot.cap_provider.clone());
            return capped_card(ui, entry, (size, cap), &source, &mut slot.card);
        }
        if let Some(placeholder) = slot.placeholder.as_ref().filter(|_| target.is_some())
            && let Some(entry) = shown
        {
            return no_previewer_card(ui, entry, placeholder, around, &mut slot.card);
        }
        if let Some(Content::MissingLibrary(missing)) = &slot.content
            && let Some(entry) = shown
        {
            return missing_card(ui, entry, missing, around, &mut slot.card);
        }
        if let Some(error) = &slot.error
            && let Some(entry) = shown
        {
            return error_card(ui, entry, error, &mut slot.card);
        }
        let mut act = None;
        if let Some((served, total)) = slot.prefix.filter(|_| slot.doc.is_some()) {
            act = prefix_bar(ui, served, total);
        }
        // Content the pane lays out itself needs no frame.
        if let Some(content) = slot.content.clone() {
            slot.drawn.clear();
            slot.h_scroll = false;
            let body = ui.available_rect_before_wrap();
            slot.frame_rect = Some(body);
            ui.set_clip_rect(body.intersect(ui.clip_rect()));
            let remembered = slot
                .previewer
                .and_then(|id| around.columns.get(id.0))
                .map_or(&[][..], Vec::as_slice);
            let resized = content::draw(
                ui,
                &content,
                &mut slot.content_state,
                around.dates,
                remembered,
            );
            return resized.map(PreviewAct::Columns).or(act);
        }
        let ctx = ui.ctx().clone();
        let body = ui.available_rect_before_wrap();
        let ppp = ctx.pixels_per_point();
        let (width, height) = if slot.actual_size && slot.is_raster() {
            (MAX_ACTUAL, MAX_ACTUAL)
        } else {
            (quantise(body.width(), ppp), quantise(body.height(), ppp))
        };
        let key = RenderKey {
            page: slot.page,
            width,
            height,
            dark: ui.visuals().dark_mode,
        };
        slot.request(&ctx, key, ppp);
        let shown = slot.texture(key).or_else(|| slot.any_texture(slot.page));

        slot.drawn.clear();
        slot.h_scroll = false;
        slot.frame_rect = None;
        ui.set_clip_rect(body.intersect(ui.clip_rect()));
        if let Some((texture, size)) = shown {
            draw_texture(ui, slot, pane, body, &texture, size, ppp);
        } else if let Some((_, view)) = slot.text.as_mut() {
            let (drawn, h_scroll) = draw_text(ui, view, TextOptions::from_settings(text_settings));
            slot.drawn = drawn;
            slot.h_scroll = h_scroll;
            slot.frame_rect = Some(body);
        } else if target.is_some() && slot.error.is_none() {
            draw_loading(ui, around.still, slot.download);
        }
        act
    }
}

/// The side of a square of the checkerboard, in points.
const CHECKER: f32 = 8.0;

/// Draws the checkerboard behind a picture that is transparent somewhere,
/// as far as it is seen, so that a picture far larger than the pane costs
/// no more than the pane.
fn draw_checkerboard(ui: &egui::Ui, rect: Rect) {
    let scheme = theme::scheme(ui);
    let seen = rect.intersect(ui.clip_rect());
    if !seen.is_positive() {
        return;
    }
    ui.painter().rect_filled(seen, 0.0, scheme.bg_card);
    let mut squares = egui::Mesh::default();
    let first = ((seen.min - rect.min) / CHECKER).floor();
    let count = ((seen.max - rect.min) / CHECKER).ceil();
    #[allow(clippy::cast_possible_truncation)] // whole, and as small as the screen is
    for row in first.y as i64..count.y as i64 {
        for column in first.x as i64..count.x as i64 {
            if (row + column) % 2 != 0 {
                #[allow(clippy::cast_precision_loss)]
                let min = rect.min + vec2(column as f32, row as f32) * CHECKER;
                let square = Rect::from_min_size(min, egui::Vec2::splat(CHECKER));
                squares.add_colored_rect(square.intersect(seen), scheme.bg_track);
            }
        }
    }
    ui.painter().add(squares);
}

/// Draws a rendered frame into `body`: fitted and centred, or at actual
/// pixels in a scroll area that pans; the gestures the document claims go
/// to it. While media plays, every frame is rendered again.
fn draw_texture(
    ui: &mut egui::Ui,
    slot: &mut Slot,
    pane: PaneId,
    body: Rect,
    texture: &TextureHandle,
    (w, h): (u32, u32),
    ppp: f32,
) {
    let ctx = ui.ctx().clone();
    let native = vec2(w as f32 / ppp, h as f32 / ppp);
    let checkers = slot.over_checkerboard(texture);
    // The gestures the document claims are sensed under one stable id,
    // so a drag survives the frame being rendered again under it.
    let gestures = slot
        .claims_pointer()
        .then(|| egui::Id::new(("preview-frame", pane)));
    if slot.actual_size && slot.is_raster() {
        // Actual pixels: pan by dragging the picture or with the
        // wheel, scrollbars either way; a document that claims the
        // drag or the wheel gets them instead.
        let source = slot.scroll_source();
        let output = egui::ScrollArea::both()
            .auto_shrink([false, false])
            .scroll_source(source)
            .on_drag_cursor(egui::CursorIcon::Grabbing)
            .show(ui, |ui| {
                let (rect, image) = ui.allocate_exact_size(native, egui::Sense::hover());
                if checkers {
                    draw_checkerboard(ui, rect);
                }
                egui::Image::from_texture(texture).paint_at(ui, rect);
                match gestures {
                    Some(id) => ui.interact(image.rect, id, egui::Sense::click_and_drag()),
                    None => image,
                }
            });
        if output.inner.hovered()
            && !output.inner.dragged()
            && source.drag != egui::scroll_area::DragScroll::Never
        {
            ctx.set_cursor_icon(egui::CursorIcon::Grab);
        }
        slot.pan = output.state.offset;
        slot.frame_rect = Some(output.inner.rect.intersect(output.inner_rect));
        slot.forward_gestures(ui, &output.inner);
    } else {
        let scale = (body.width() / native.x)
            .min(body.height() / native.y)
            .min(1.0);
        let size = native * scale;
        // Centred in the content both ways.
        let rect = Rect::from_center_size(body.center(), size);
        if checkers {
            draw_checkerboard(ui, rect);
        }
        let response = ui.put(
            rect,
            egui::Image::from_texture(texture).fit_to_exact_size(size),
        );
        let response = match gestures {
            Some(id) => ui.interact(response.rect, id, egui::Sense::click_and_drag()),
            None => response,
        };
        slot.frame_rect = Some(response.rect);
        slot.forward_gestures(ui, &response);
    }
    // Media plays: every frame is rendered again while it does.
    if slot.transport().is_some_and(<dyn Transport>::playing) {
        slot.outdate();
        ctx.request_repaint_after(Duration::from_millis(16));
    }
}

/// What the centred card needs to know of the machine it is shown on.
#[derive(Debug, Clone, Copy)]
pub struct Around<'a> {
    /// The home directory, which a path is written from as `~`.
    pub home: &'a std::path::Path,
    /// The per-user plugins folder, where a downloaded library goes.
    pub plugins: &'a std::path::Path,
    /// Whether motion is reduced: the Portal burst stands still.
    pub still: bool,
    /// How dates are written (SPEC.md *Dates*).
    pub dates: format::Dates,
    /// The widths remembered for the columns of a previewer's table, by
    /// the previewer's id.
    pub columns: &'a std::collections::BTreeMap<String, Vec<u16>>,
    /// The plugin that is not there and would show the file, when one is
    /// suggested (specs/plugin-distribution.md §8): the *No previewer*
    /// card says *plugin available* and has its button.
    pub suggestion: Option<&'a app::Suggestion>,
    /// The plugin the card offered, by its id, once it was installed or
    /// switched on and waits for the next start: the card says so and
    /// has **Restart now**.
    pub installed: Option<(&'a str, app::Pending)>,
}

/// `read` of `total` in the unit `total` is written in, `7.7 of 18.4 MiB`;
/// without a total, the bytes read alone.
fn download_text(read: u64, total: Option<u64>) -> String {
    const UNITS: [(&str, u64); 4] = [
        ("GiB", 1 << 30),
        ("MiB", 1 << 20),
        ("KiB", 1 << 10),
        ("B", 1),
    ];
    let Some(total) = total.filter(|total| *total > 0) else {
        return t!("preview-downloading-some", read = format::size(Some(read)));
    };
    let (unit, scale) = UNITS
        .into_iter()
        .find(|(_, scale)| total >= *scale)
        .unwrap_or(("B", 1));
    // Sizes of files: the precision of an f64 is plenty.
    #[allow(clippy::cast_precision_loss)]
    let in_unit = |bytes: u64| bytes as f64 / scale as f64;
    t!(
        "preview-downloading",
        read = number(in_unit(read.min(total)), 1),
        total = format!("{} {unit}", number(in_unit(total), 1))
    )
}

/// The loading state (SPEC.md *Preview*): the Portal burst centred in the
/// content with *Loading preview…* under it — for a local file and for a
/// download alike, never a spinner in a corner. While a whole file is
/// fetched from a remote source, `download` says how far it is: a slim
/// progress line, 220 × 4 px in `accent/focus` on `bg/track`, and
/// *Downloading…  7.7 of 18.4 MiB* under the burst.
fn draw_loading(ui: &mut egui::Ui, still: bool, download: Option<(u64, Option<u64>)>) {
    let rect = ui.available_rect_before_wrap();
    let scheme = theme::scheme(ui);
    let time = ui.input(|i| i.time);
    let centre = rect.center();
    portal::burst(
        ui.painter(),
        centre - vec2(0.0, 24.0),
        time,
        scheme.accent_focus,
        scheme.icon_default,
        still,
    );
    let mut text_y = centre.y + 48.0;
    let text = match download {
        Some((read, total)) => {
            let track = Rect::from_center_size(pos2(centre.x, centre.y + 44.0), vec2(220.0, 4.0));
            ui.painter().rect_filled(track, 2.0, scheme.bg_track);
            // The share fetched; nothing of the line without a size.
            #[allow(clippy::cast_precision_loss)]
            let share = total
                .filter(|total| *total > 0)
                .map_or(0.0, |total| (read as f64 / total as f64).clamp(0.0, 1.0));
            #[allow(clippy::cast_possible_truncation)]
            let filled = Rect::from_min_size(track.min, vec2(track.width() * share as f32, 4.0));
            ui.painter().rect_filled(filled, 2.0, scheme.accent_focus);
            text_y = track.bottom() + 18.0;
            download_text(read, total)
        }
        None => t!("preview-loading"),
    };
    let galley = ui.painter().layout_no_wrap(
        text.clone(),
        FontId::proportional(theme::TEXT_SECONDARY),
        scheme.text_secondary,
    );
    let at = Rect::from_center_size(pos2(centre.x, text_y), galley.size());
    ui.painter().galley(at.min, galley, scheme.text_secondary);
    ui.interact(at, ui.id().with("preview-loading"), egui::Sense::hover())
        .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, text.clone()));
    if !still {
        ui.ctx().request_repaint();
    }
}

/// Why the pane shows the centred card instead of a preview: no previewer
/// claims the file, the file is empty and is given to none, or it is a
/// socket, a pipe or a device and is not read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placeholder {
    /// The file is empty (SPEC.md *An empty file*): the head reads *This
    /// file is empty* and the card's button is *Move to trash*.
    pub empty: bool,
    /// The entry is a socket, a pipe or a device, or a link to one
    /// (SPEC.md *A socket, a pipe or a device*): the head names which,
    /// *Special file* where the platform does not say, and the card has
    /// no button.
    pub special: Option<Option<SpecialKind>>,
    /// The file's mode string and `owner:group`, where they could be read.
    pub permissions: Option<String>,
}

/// The type and the size of `entry`, as the card's head has them under
/// the name; `binary` says no previewer took the file for text.
#[must_use]
pub fn type_and_size(entry: &Entry, binary: bool) -> String {
    let executable = entry.attrs.contains(Attrs::EXECUTABLE);
    let kind = if binary {
        format::binary_type_name(&entry.kind, &entry.name, executable)
    } else {
        format::type_name(&entry.kind, &entry.name, executable)
    };
    match entry.size.filter(|_| entry.kind != EntryKind::Dir) {
        Some(bytes) => format!("{kind}  ·  {}", format::size(Some(bytes))),
        None => kind,
    }
}

/// The folder that holds `entry`, the home directory written `~`.
fn location_of(entry: &Entry, home: &std::path::Path) -> Option<String> {
    let parent = entry.path.parent()?;
    Some(match platform::paths::to_path(&parent) {
        Ok(path) if entry.id.provider.0 == "local" => crate::integration::tilde(&path, home),
        _ => parent.to_string(),
    })
}

/// The rows every centred card has of the file itself: where it is and
/// when it was modified.
fn file_rows(entry: &Entry, home: &std::path::Path, dates: format::Dates) -> Vec<Row> {
    let mut rows = Vec::new();
    if let Some(location) = location_of(entry, home) {
        rows.push(Row::new(t!("preview-location"), location).mono());
    }
    if let Some(modified) = entry.modified {
        rows.push(Row::new(t!("preview-modified"), dates.text(modified)));
    }
    rows
}

/// The card of SPEC.md's *No previewer*: the name and, under it, the type,
/// the size and *no previewer for .bin*; *Location*, *Modified* and
/// *Permissions*; and **Open with…**, its one button. With the hex view
/// loaded no file comes here: it takes what nothing else recognises.
///
/// Where a plugin that is not there would show the file
/// (specs/plugin-distribution.md §8), the head reads *plugin available*
/// in that place and the action row gains **Install 3D Models** after
/// *Open with…* — **Enable 3D Models** for a plugin that is on the disk
/// and disabled. An installed plugin that is loaded shows the file; after
/// **Enable**, or an install that waits for the next start, the head reads
/// *plugin installed, restart Rick to use it* and the button is **Restart
/// now**.
///
/// An empty file has the same card (SPEC.md *An empty file*), whatever
/// previewers are loaded: its head reads *This file is empty*, and its
/// one button is **Move to trash**, a secondary one.
fn no_previewer_card(
    ui: &mut egui::Ui,
    entry: &Entry,
    placeholder: &Placeholder,
    around: &Around<'_>,
    state: &mut info_card::State,
) -> Option<PreviewAct> {
    if let Some(kind) = placeholder.special {
        return special_card(ui, entry, kind, placeholder, around, state);
    }
    let extension = entry
        .name
        .rsplit_once('.')
        .filter(|(stem, ext)| !stem.is_empty() && !ext.is_empty())
        .map(|(_, ext)| ext.to_lowercase());
    // An empty file is given to no previewer, and so to no plugin's.
    let suggestion = around.suggestion.filter(|_| !placeholder.empty);
    let installed = around.installed.filter(|_| !placeholder.empty);
    let why = match (suggestion, installed, extension) {
        _ if placeholder.empty => t!("preview-file-empty"),
        (Some(_), _, _) => t!("preview-plugin-available"),
        (None, Some((_, app::Pending::Installed)), _) => t!("preview-plugin-installed"),
        (None, Some((_, app::Pending::Enabled)), _) => t!("preview-plugin-enabled"),
        (None, None, Some(ext)) => t!("preview-no-previewer-for", extension = ext),
        (None, None, None) => t!("preview-no-previewer-for-type"),
    };
    // An empty file is not called binary for having no text in it.
    let line = format!("{}  ·  {why}", type_and_size(entry, !placeholder.empty));
    let mut rows = file_rows(entry, around.home, around.dates);
    if let Some(permissions) = &placeholder.permissions {
        rows.push(Row::new(t!("permissions"), permissions).mono());
    }
    // The card's one button: with the hex view loaded every file has a
    // previewer, and without it there is nothing to open the bytes with.
    let (action, act) = if placeholder.empty {
        (
            Action {
                glyph: Some(icons::TRASH),
                label: t!("action-move-to-trash"),
                disabled: false,
            },
            PreviewAct::Trash,
        )
    } else {
        (
            Action {
                glyph: Some(icons::FOLDER_OPEN),
                label: t!("preview-open-with"),
                disabled: false,
            },
            PreviewAct::OpenWith,
        )
    };
    let mut actions = vec![action];
    let mut acts = vec![act];
    if let Some(suggestion) = suggestion {
        let (glyph, label, answer, enabled) = crate::suggestion::card_action(suggestion);
        actions.push(Action {
            glyph: Some(glyph),
            label,
            disabled: !enabled,
        });
        acts.push(PreviewAct::Suggestion(answer, suggestion.id.clone()));
    } else if let Some((id, _)) = installed {
        actions.push(Action {
            glyph: None,
            label: t!("extensions-restart-now"),
            disabled: false,
        });
        acts.push(PreviewAct::Suggestion(
            crate::suggestion::Answer::Restart,
            id.to_owned(),
        ));
    }
    let card = Card {
        glyph: icons::for_entry(entry),
        name: &entry.name,
        line: &line,
        rows: &rows,
        actions: &actions,
        no_primary: placeholder.empty,
        ..Card::default()
    };
    let outcome = info_card::show_centred(ui, &card, state, info_card::CENTRED);
    outcome.action.and_then(|index| acts.get(index).cloned())
}

/// What a special file is called: *Socket*, *Pipe*, *Character device*,
/// *Block device*, and *Special file* for one the platform does not name.
#[must_use]
pub fn special_name(kind: Option<SpecialKind>) -> String {
    match kind {
        Some(SpecialKind::Socket) => t!("special-socket"),
        Some(SpecialKind::Pipe) => t!("special-pipe"),
        Some(SpecialKind::CharDevice) => t!("special-char-device"),
        Some(SpecialKind::BlockDevice) => t!("special-block-device"),
        None => t!("type-special-file"),
    }
}

/// The card of SPEC.md's *A socket, a pipe or a device*: the name and,
/// under it, what the entry is and *not read for a preview*; *Location*,
/// *Modified* and *Permissions*. It has no button: there is nothing to
/// open such an entry with, and no plugin is suggested for it.
fn special_card(
    ui: &mut egui::Ui,
    entry: &Entry,
    kind: Option<SpecialKind>,
    placeholder: &Placeholder,
    around: &Around<'_>,
    state: &mut info_card::State,
) -> Option<PreviewAct> {
    let line = format!(
        "{}  ·  {}",
        special_name(kind),
        t!("preview-special-not-read")
    );
    let mut rows = file_rows(entry, around.home, around.dates);
    if let Some(permissions) = &placeholder.permissions {
        rows.push(Row::new(t!("permissions"), permissions).mono());
    }
    let card = Card {
        glyph: icons::for_entry(entry),
        name: &entry.name,
        line: &line,
        rows: &rows,
        ..Card::default()
    };
    info_card::show_centred(ui, &card, state, info_card::CENTRED);
    None
}

/// Whether `text` is an address to open in the browser, not a command.
fn is_address(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

/// The card for a third-party library the previewer could not find
/// (SPEC.md *Third-party libraries*): *Preview* names what is missing;
/// *Destination* is the folder a downloaded library goes into, with a
/// button that opens it; **Download**, which opens the library's page in
/// the browser, **Browse…** and **Retry**. A library installed with a
/// command has the command as its *Install* row and no *Download*. The
/// places that were searched stay folded under *Where Rick looked*.
fn missing_card(
    ui: &mut egui::Ui,
    entry: &Entry,
    missing: &ext::MissingLibrary,
    around: &Around<'_>,
    state: &mut info_card::State,
) -> Option<PreviewAct> {
    let line = type_and_size(entry, false);
    let download = is_address(&missing.install);
    let mut rows = vec![Row::new(
        t!("preview-preview"),
        t!("preview-library-needed", name = missing.name.as_str()),
    )];
    if download {
        let mut destination = Row::new(
            t!("preview-destination"),
            crate::integration::tilde(around.plugins, around.home),
        )
        .mono();
        destination.button = Some((icons::FOLDER_OPEN, t!("preview-open-destination")));
        rows.push(destination);
    } else {
        rows.push(Row::new(t!("preview-install"), missing.install.as_str()).mono());
    }
    let mut actions = Vec::new();
    let mut acts = Vec::new();
    if download {
        actions.push(Action {
            glyph: Some(icons::INSTALL),
            label: t!("preview-download", name = missing.name.as_str()),
            disabled: false,
        });
        acts.push(PreviewAct::Download(missing.install.clone()));
    }
    actions.push(Action {
        glyph: Some(icons::FOLDER_OPEN),
        label: t!("preview-browse"),
        disabled: false,
    });
    acts.push(PreviewAct::Browse {
        setting: missing.setting,
        filters: missing.filters.clone(),
    });
    actions.push(Action {
        glyph: None,
        label: t!("preview-retry"),
        disabled: false,
    });
    acts.push(PreviewAct::Retry);
    let card = Card {
        glyph: icons::for_entry(entry),
        name: &entry.name,
        line: &line,
        rows: &rows,
        actions: &actions,
        looked: Some(missing.detail.as_str()).filter(|detail| !detail.is_empty()),
        ..Card::default()
    };
    let outcome = info_card::show_centred(ui, &card, state, info_card::CENTRED);
    if outcome.row_button.is_some() {
        return Some(PreviewAct::OpenFolder(around.plugins.to_path_buf()));
    }
    outcome.action.and_then(|index| acts.get(index).cloned())
}

/// The card for a preview that failed: one row, *Preview*, holding the
/// message, and **Retry**.
fn error_card(
    ui: &mut egui::Ui,
    entry: &Entry,
    error: &str,
    state: &mut info_card::State,
) -> Option<PreviewAct> {
    let line = type_and_size(entry, false);
    let rows = [Row::new(t!("preview-preview"), error)];
    let actions = [Action {
        glyph: None,
        label: t!("preview-retry"),
        disabled: false,
    }];
    let card = Card {
        glyph: icons::for_entry(entry),
        name: &entry.name,
        line: &line,
        rows: &rows,
        actions: &actions,
        ..Card::default()
    };
    info_card::show_centred(ui, &card, state, info_card::CENTRED)
        .action
        .map(|_| PreviewAct::Retry)
}

/// What a button of the preview's own asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreviewAct {
    /// Serve the next chunk of a remote file shown as a prefix.
    LoadMore,
    /// Open a remote file above the size cap whatever its size.
    PreviewAnyway,
    /// Switch the cap off for the file's source and open the file.
    PreviewAlways,
    /// Open the preview again: a missing library may be there now.
    Retry,
    /// Run *Open with…* on the file.
    OpenWith,
    /// Run *Move to trash* on the file: the empty file's one button.
    Trash,
    /// **Install** or **Enable** on the card of a file a plugin that is
    /// not there would show, or **Restart now** after either: what was
    /// asked, and the plugin's id.
    Suggestion(crate::suggestion::Answer, String),
    /// Open this address, a library's download page, in the browser.
    Download(String),
    /// Show this folder in the system file manager, making it first when
    /// it is not there.
    OpenFolder(std::path::PathBuf),
    /// A table's columns were resized: remember these widths, every
    /// column's but the last, for the previewer that shows the file.
    Columns(Vec<u16>),
    /// Ask for the file of a missing library with a file dialogue and
    /// store the choice into the previewer's setting, then open again.
    Browse {
        /// The extension and the key of the setting that holds the path.
        setting: (types::ExtId, &'static str),
        /// What the dialogue filters for.
        filters: Vec<platform::DialogFilter>,
    },
}

/// The *Load more* bar at the foot of a prefix: takes its row off the
/// bottom of the space, so the content gets what is left above it.
pub fn prefix_bar(ui: &mut egui::Ui, served: u64, total: Option<u64>) -> Option<PreviewAct> {
    let whole = ui.available_rect_before_wrap();
    let bar_h = ui.text_style_height(&egui::TextStyle::Body) + 10.0;
    let bar = Rect::from_min_max(pos2(whole.left(), whole.bottom() - bar_h), whole.max);
    let mut foot = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(bar)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    foot.add_space(6.0);
    foot.weak(match total {
        Some(total) => t!(
            "preview-showing-first-of",
            shown = format::size(Some(served)),
            total = format::size(Some(total))
        ),
        None => t!("preview-showing-first", shown = format::size(Some(served))),
    });
    let act = foot
        .button(t!("preview-load-more"))
        .clicked()
        .then_some(PreviewAct::LoadMore);
    ui.set_max_height((whole.height() - bar_h).max(0.0));
    act
}

/// A size limit in words: whole mebibytes without a fraction, `4 MiB`.
fn limit_text(cap: u64) -> String {
    const MIB: u64 = 1024 * 1024;
    if cap >= MIB && cap.is_multiple_of(MIB) {
        format!("{} MiB", cap / MIB) // i18n: ok
    } else {
        format::size(Some(cap))
    }
}

/// The card for a remote file above the size limit (SPEC.md *Remote
/// sources*): the head reads the name and, under it, the type, the size
/// and the source — the provider's name and the account or host; in place
/// of rows *Not previewed automatically* and a sentence that names the
/// limit; **Preview this file** and, for a source with a connection,
/// **Always preview on ‹source›**, wrapping when the name is long.
fn capped_card(
    ui: &mut egui::Ui,
    entry: &Entry,
    (size, cap): (u64, u64),
    (source, provider): &(Option<String>, Option<String>),
    state: &mut info_card::State,
) -> Option<PreviewAct> {
    let executable = entry.attrs.contains(Attrs::EXECUTABLE);
    let mut line = format!(
        "{}  ·  {}",
        format::type_name(&entry.kind, &entry.name, executable),
        format::size(Some(size))
    );
    let place = match (provider, source) {
        (Some(provider), Some(source)) => Some(format!("{provider}, {source}")),
        (Some(one), None) | (None, Some(one)) => Some(one.clone()),
        (None, None) => None,
    };
    if let Some(place) = place {
        line = format!("{line}  ·  {place}");
    }
    let title = t!("preview-not-previewed");
    let sentence = t!("preview-over-limit", limit = limit_text(cap));
    let mut actions = vec![Action {
        glyph: Some(icons::INSTALL),
        label: t!("preview-preview-this-file"),
        disabled: false,
    }];
    if let Some(source) = source {
        actions.push(Action {
            glyph: None,
            label: t!("preview-always-preview-on", source = source.as_str()),
            disabled: false,
        });
    }
    let card = Card {
        glyph: icons::for_entry(entry),
        name: &entry.name,
        line: &line,
        note: Some((&title, &sentence)),
        actions: &actions,
        ..Card::default()
    };
    match info_card::show_centred(ui, &card, state, info_card::CENTRED_WIDE).action {
        Some(0) => Some(PreviewAct::PreviewAnyway),
        Some(_) => Some(PreviewAct::PreviewAlways),
        None => None,
    }
}

/// Points to pixels, rounded up to the [`QUANTUM`].
#[must_use]
pub fn quantise(points: f32, ppp: f32) -> u32 {
    ((points * ppp / QUANTUM).ceil() * QUANTUM).max(QUANTUM) as u32
}

/// The gutter's width in characters for `lines` lines: at least two digits
/// and a space.
fn gutter_chars(lines: usize) -> usize {
    lines.to_string().len().max(2) + 1
}

/// The measurements one text frame is drawn with.
struct Metrics {
    font: FontId,
    row_h: f32,
    char_w: f32,
    gutter_w: f32,
    text_color: Color32,
    gutter_color: Color32,
    /// Backgrounds of a match and of the current match.
    highlight: Color32,
    current: Color32,
}

impl Metrics {
    fn new(ui: &mut egui::Ui, lines: usize, numbers: bool) -> Self {
        let font = TextStyle::Monospace.resolve(ui.style());
        let (row_h, char_w) = ui.fonts_mut(|f| (f.row_height(&font), f.glyph_width(&font, '0')));
        let char_w = char_w.max(1.0);
        let selection = ui.visuals().selection.bg_fill;
        Self {
            gutter_w: if numbers {
                gutter_chars(lines) as f32 * char_w
            } else {
                0.0
            },
            font,
            row_h: row_h.max(1.0),
            char_w,
            text_color: ui.visuals().text_color(),
            gutter_color: ui.visuals().weak_text_color(),
            highlight: selection.linear_multiply(0.45),
            current: selection,
        }
    }

    /// Paints `text` right-aligned in the gutter of the row at `y`.
    fn gutter(&self, painter: &egui::Painter, left: f32, y: f32, text: &str) {
        painter.text(
            pos2(left + self.gutter_w - self.char_w, y),
            Align2::RIGHT_TOP,
            text,
            self.font.clone(),
            self.gutter_color,
        );
    }
}

/// Draws a text frame into the Ui's available rect, only the visible lines
/// of it. Returns what was drawn and whether a horizontal scrollbar showed.
pub fn draw_text(
    ui: &mut egui::Ui,
    view: &mut TextView,
    options: TextOptions<'_>,
) -> (Vec<DrawnLine>, bool) {
    let metrics = Metrics::new(ui, view.lines.len(), options.numbers);
    if options.wrap {
        (draw_wrapped(ui, view, &metrics, &options), false)
    } else {
        draw_unwrapped(ui, view, &metrics, &options)
    }
}

/// The offset that brings the row at `row_y` into the upper third of a
/// viewport `height` high.
fn offset_for(row_y: f32, height: f32) -> f32 {
    (row_y - height / 3.0).max(0.0)
}

/// Wrap on: lines break anywhere at the text width, the wrap index says
/// which rows each line takes, and only the lines in the viewport are laid
/// out. Continuation rows start at the text column with a mark in the
/// gutter. A line whose real row count differs from the estimate corrects
/// the index for the next frame.
fn draw_wrapped(
    ui: &mut egui::Ui,
    view: &mut TextView,
    m: &Metrics,
    options: &TextOptions<'_>,
) -> Vec<DrawnLine> {
    let avail = ui.available_rect_before_wrap();
    let text_w = (avail.width() - m.gutter_w).max(m.char_w);
    let cols = ((text_w / m.char_w).floor() as u32).max(1);
    let total_h = view.wrap_index(cols).total() as f32 * m.row_h;
    let mut area = egui::ScrollArea::vertical().auto_shrink([false, false]);
    if let Some(line) = options.scroll_to_line {
        let row = view.wrap_index(cols).starts.get(line).copied().unwrap_or(0);
        area = area.vertical_scroll_offset(offset_for(row as f32 * m.row_h, avail.height()));
    }
    let mut drawn = Vec::new();
    area.show_viewport(ui, |ui, viewport| {
        let width = ui.available_width();
        let (rect, _) = ui.allocate_exact_size(
            vec2(width, total_h.max(viewport.height())),
            egui::Sense::hover(),
        );
        let painter = ui.painter_at(ui.clip_rect());
        let first_row = (viewport.min.y / m.row_h).floor().max(0.0) as u32;
        let mut line = view.wrap_index(cols).line_at(first_row);
        let mut fixes = Vec::new();
        while line < view.lines.len() {
            let start_row = view.wrap_index(cols).starts[line];
            let y = rect.top() + start_row as f32 * m.row_h;
            if y > rect.top() + viewport.max.y {
                break;
            }
            let mut job = LayoutJob::default();
            job.wrap.max_width = text_w;
            job.wrap.break_anywhere = true;
            append_line(&mut job, &view.block, &view.lines[line], m, options);
            let galley = ui.fonts_mut(|f| f.layout_job(job));
            let rows = galley.rows.len().max(1);
            let x = rect.left() + m.gutter_w;
            painter.galley(pos2(x, y), galley.clone(), m.text_color);
            if options.numbers {
                m.gutter(&painter, rect.left(), y, &(line + 1).to_string());
                for row in 1..rows {
                    let row_y = y + row as f32 * m.row_h;
                    m.gutter(&painter, rect.left(), row_y, icons::CONTINUATION);
                }
            }
            drawn.push(DrawnLine {
                line,
                rows,
                width: galley.rect.width(),
                x,
                gutter_x: rect.left(),
            });
            if view.wrap_index(cols).rows[line] as usize != rows {
                fixes.push((line, rows as u32));
            }
            line += 1;
        }
        if !fixes.is_empty() {
            let index = view.wrap_index(cols);
            for (line, rows) in fixes {
                index.rows[line] = rows;
            }
            index.dirty = true;
            ui.ctx().request_repaint();
        }
    });
    drawn
}

/// Wrap off: one row per line, the content as wide as the longest line, a
/// scrollbar each way, only the lines in the viewport laid out.
fn draw_unwrapped(
    ui: &mut egui::Ui,
    view: &mut TextView,
    m: &Metrics,
    options: &TextOptions<'_>,
) -> (Vec<DrawnLine>, bool) {
    let avail_h = ui.available_height();
    let total_h = view.lines.len() as f32 * m.row_h;
    let content_w = m.gutter_w + (view.max_cells as f32 + 1.0) * m.char_w;
    let mut area = egui::ScrollArea::both().auto_shrink([false, false]);
    if let Some(line) = options.scroll_to_line {
        area = area.vertical_scroll_offset(offset_for(line as f32 * m.row_h, avail_h));
    }
    let mut drawn = Vec::new();
    let output = area.show_viewport(ui, |ui, viewport| {
        let (rect, _) = ui.allocate_exact_size(
            vec2(
                content_w.max(viewport.width()),
                total_h.max(viewport.height()),
            ),
            egui::Sense::hover(),
        );
        let painter = ui.painter_at(ui.clip_rect());
        let first = (viewport.min.y / m.row_h).floor().max(0.0) as usize;
        let last = ((viewport.max.y / m.row_h).ceil().max(0.0) as usize).min(view.lines.len());
        for line in first..last {
            let y = rect.top() + line as f32 * m.row_h;
            let mut job = LayoutJob::default();
            job.wrap.max_width = f32::INFINITY;
            append_line(&mut job, &view.block, &view.lines[line], m, options);
            let galley = ui.fonts_mut(|f| f.layout_job(job));
            let x = rect.left() + m.gutter_w;
            painter.galley(pos2(x, y), galley.clone(), m.text_color);
            if options.numbers {
                m.gutter(&painter, rect.left(), y, &(line + 1).to_string());
            }
            drawn.push(DrawnLine {
                line,
                rows: galley.rows.len().max(1),
                width: galley.rect.width(),
                x,
                gutter_x: rect.left(),
            });
        }
    });
    let h_scroll = output.content_size.x > output.inner_rect.width() + 0.5;
    (drawn, h_scroll)
}

fn format(font: &FontId, color: Color32, italics: bool, background: Color32) -> TextFormat {
    TextFormat {
        font_id: font.clone(),
        color,
        italics,
        background,
        ..TextFormat::default()
    }
}

/// Appends one line of the block with its spans and the highlights that
/// touch it; gaps take the default colour. The text is cut at every span
/// and highlight edge so each run has one colour and one background.
fn append_line(
    job: &mut LayoutJob,
    block: &TextBlock,
    line: &Range<usize>,
    m: &Metrics,
    options: &TextOptions<'_>,
) {
    let text = &block.text;
    // Spans are sorted; find the first that may touch this line.
    let first_span = block.spans.partition_point(|s| s.end <= line.start);
    let spans = block.spans[first_span..]
        .iter()
        .take_while(|s| s.start < line.end);
    let highlights = options
        .highlights
        .iter()
        .enumerate()
        .filter(|(_, h)| h.start < line.end && h.end > line.start);
    let mut edges: Vec<usize> = vec![line.start, line.end];
    for span in spans.clone() {
        edges.push(span.start.clamp(line.start, line.end));
        edges.push(span.end.clamp(line.start, line.end));
    }
    for (_, h) in highlights.clone() {
        edges.push(h.start.clamp(line.start, line.end));
        edges.push(h.end.clamp(line.start, line.end));
    }
    edges.sort_unstable();
    edges.dedup();
    for pair in edges.windows(2) {
        let (start, end) = (pair[0], pair[1]);
        if start >= end || !text.is_char_boundary(start) || !text.is_char_boundary(end) {
            continue;
        }
        let span = spans.clone().find(|s| s.start <= start && end <= s.end);
        let (color, italic) = span.map_or((m.text_color, false), |s| {
            (
                Color32::from_rgba_unmultiplied(s.color[0], s.color[1], s.color[2], s.color[3]),
                s.italic,
            )
        });
        let highlight = highlights
            .clone()
            .find(|(_, h)| h.start <= start && end <= h.end);
        let background = match highlight {
            Some((i, _)) if options.current == Some(i) => m.current,
            Some(_) => m.highlight,
            None => Color32::TRANSPARENT,
        };
        job.append(
            &text[start..end],
            0.0,
            format(&m.font, color, italic, background),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The card says a previewer's own sentence, without its id before it.
    #[test]
    fn a_preview_that_failed_says_the_sentence_alone() {
        let error = Error::Extension {
            ext: ExtId("preview-sheet"),
            source: "the workbook is encrypted".into(),
        };
        let mut previews = Previews::default();
        previews.failed(PaneId(7), &error, None);
        let said = previews.get(PaneId(7)).and_then(Slot::error);
        assert_eq!(said, Some("the workbook is encrypted"));
    }

    #[test]
    fn a_download_reported_before_the_pane_saw_its_file_is_still_shown() {
        let ctx = egui::Context::default();
        let pane = PaneId(7);
        let file = |key| {
            Some(EntryId {
                provider: types::ProviderId("mem"),
                key,
            })
        };
        let mut previews = Previews::default();
        // The pane shows one file; the selection moves on, and the first
        // bytes of the next file are reported before the pane is laid out
        // again. The stream then stalls, so no second report follows.
        previews.sync(&ctx, pane, file(1));
        previews.progress(pane, file(2), 100, Some(200));
        let slot = previews.sync(&ctx, pane, file(2));
        assert!(slot.downloading(), "the layout keeps the report");
        assert_eq!(slot.download(), Some((100, Some(200))));
        // A report for the file the pane already shows only moves on.
        previews.progress(pane, file(2), 150, Some(200));
        let slot = previews.sync(&ctx, pane, file(2));
        assert_eq!(slot.download(), Some((150, Some(200))));
        // Another file starts from nothing.
        let slot = previews.sync(&ctx, pane, file(3));
        assert!(!slot.downloading());
    }

    #[test]
    fn lines_split_on_newlines_and_keep_a_trailing_line() {
        assert_eq!(line_ranges("a\nbc\n"), [0..1, 2..4]);
        assert_eq!(line_ranges("a\r\nb"), [0..1, 3..4]);
        let empty = line_ranges("");
        assert_eq!((empty.len(), empty[0].clone()), (1, 0..0));
        let one = line_ranges("x");
        assert_eq!((one.len(), one[0].clone()), (1, 0..1));
        let view = TextView::new(TextBlock {
            text: "ab\ncd\nef".to_owned(),
            language: None,
            spans: Vec::new(),
        });
        assert_eq!(view.line_of(0), 0);
        assert_eq!(view.line_of(4), 1);
        assert_eq!(view.line_of(7), 2);
    }

    #[test]
    fn the_wrap_index_counts_rows_per_line_and_finds_lines_by_row() {
        let view = TextView::new(TextBlock {
            text: "short\n0123456789abcdef\n\n\tx\n".to_owned(),
            language: None,
            spans: Vec::new(),
        });
        assert_eq!(view.cells, [5, 16, 0, TAB_COLUMNS + 1]);
        assert_eq!(view.max_cells, 16);
        let index = WrapIndex::new(&view.cells, 6);
        assert_eq!(index.rows, [1, 3, 1, 1]);
        assert_eq!(index.starts, [0, 1, 4, 5, 6]);
        assert_eq!(index.total(), 6);
        assert_eq!(index.line_at(0), 0);
        assert_eq!(index.line_at(1), 1);
        assert_eq!(index.line_at(3), 1);
        assert_eq!(index.line_at(4), 2);
        assert_eq!(index.line_at(5), 3);
        assert_eq!(gutter_chars(7), 3);
        assert_eq!(gutter_chars(200_000), 7);
    }

    #[test]
    fn highlights_cut_a_line_into_runs_with_backgrounds() {
        let block = TextBlock {
            text: "one two three".to_owned(),
            language: None,
            spans: vec![ext::TextSpan {
                start: 4,
                end: 7,
                color: [255, 0, 0, 255],
                bold: false,
                italic: false,
            }],
        };
        let m = Metrics {
            font: FontId::monospace(12.0),
            row_h: 12.0,
            char_w: 6.0,
            gutter_w: 0.0,
            text_color: Color32::WHITE,
            gutter_color: Color32::GRAY,
            highlight: Color32::DARK_BLUE,
            current: Color32::BLUE,
        };
        let highlights = [2..5, 8..13];
        let options = TextOptions {
            highlights: &highlights,
            current: Some(1),
            ..TextOptions::default()
        };
        let mut job = LayoutJob::default();
        append_line(&mut job, &block, &(0..13), &m, &options);
        let runs: Vec<(String, Color32, Color32)> = job
            .sections
            .iter()
            .map(|s| {
                (
                    job.text[s.byte_range.start.0..s.byte_range.end.0].to_owned(),
                    s.format.color,
                    s.format.background,
                )
            })
            .collect();
        assert_eq!(
            runs,
            [
                ("on".to_owned(), Color32::WHITE, Color32::TRANSPARENT),
                ("e ".to_owned(), Color32::WHITE, Color32::DARK_BLUE),
                ("t".to_owned(), Color32::RED, Color32::DARK_BLUE),
                ("wo".to_owned(), Color32::RED, Color32::TRANSPARENT),
                (" ".to_owned(), Color32::WHITE, Color32::TRANSPARENT),
                ("three".to_owned(), Color32::WHITE, Color32::BLUE),
            ]
        );
    }
}
