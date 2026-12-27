//! Rick's own types as the structures and names of the contract, and back.
//!
//! Reading never trusts the other side: a time no clock can hold is none, a
//! kind nobody here knows is what the contract reads it as, and what cannot
//! be right in itself (pixels that do not fill the picture, a run of text
//! that ends inside a character) is refused or left out.

use std::ffi::c_void;
use std::io::ErrorKind;

use ext::view::{Cell, CellStyle, Screen, TermColor};
use ext::{
    ActionCtx, ActionRole, Availability, Badge, Buffer, CellValue, CheckOutcome, Color, ColumnId,
    ConnectionSection, Decoration, Depth, Frame, FsChange, Gesture, HunkKind, Icon, Invocation,
    JobKind, Level, LinkKind, MenuPlace, PaneId, Platforms, Points, QueryKind, Reads, RemoveMode,
    RowStatus, TextBlock, TextSpan, TransferMode,
};
use types::{Attrs, Entry, EntryId, EntryKind, Error, ExtId, Mime, Progress, ProviderId, VPath};

use crate::args::{
    Args, Fault, Owned, Pack, bad, location, missing, raw_location, time_of, time_parts,
};
use crate::contract::{
    AVAILABILITY, CELL, ENTRY_KIND, Enumeration, FRAME, FS_CHANGE, INVOCATION, IO, PROGRESS,
    TERM_COLOR, availability, cell, decoration_given, entry_given, entry_kind, error, frame,
    invocation, io, progress, progress_given, screen_flags, span_style, term_color,
};
use crate::link::Link;
use crate::raw::{
    RickActionCtx, RickArray, RickAvailability, RickBytes, RickColumnCell, RickDecoration,
    RickEntry, RickEntryId, RickError, RickFrame, RickLocation, RickProgress, RickScreen,
    RickTermCell, RickTextSpan, Structure, alone, size_field,
};

/// Text the other side lent, with what is not UTF-8 replaced.
///
/// # Safety
///
/// The bytes are there while this reads them.
pub(crate) unsafe fn lossy(bytes: RickBytes) -> String {
    // SAFETY: the caller's word.
    String::from_utf8_lossy(unsafe { bytes.get() }.unwrap_or(&[])).into_owned()
}

pub(crate) fn color_number(color: Color) -> u32 {
    u32::from_le_bytes([color.r, color.g, color.b, color.a])
}

fn color_of(number: u32) -> Color {
    let [r, g, b, a] = number.to_le_bytes();
    Color { r, g, b, a }
}

/// The ids of providers as they come in: a batch names the same one over
/// and over, so the last is remembered and not looked up again.
struct Providers<'l> {
    link: &'l Link,
    last: Option<&'static str>,
}

impl<'l> Providers<'l> {
    fn new(link: &'l Link) -> Self {
        Self { link, last: None }
    }

    /// # Safety
    ///
    /// The bytes are there while this reads them.
    unsafe fn id(&mut self, name: RickBytes) -> Option<ProviderId> {
        // SAFETY: the caller's word.
        let name = unsafe { name.get() }?;
        if name.is_empty() {
            return None;
        }
        if self.last.is_none_or(|last| last.as_bytes() != name) {
            self.last = Some(self.link.name(std::str::from_utf8(name).ok()?)?);
        }
        self.last.map(ProviderId)
    }

    /// # Safety
    ///
    /// As for [`id`](Self::id).
    unsafe fn entry_id(&mut self, raw: RickEntryId) -> Option<EntryId> {
        let key = u128::from(raw.key_high) << 64 | u128::from(raw.key_low);
        // SAFETY: the caller's word.
        Some(EntryId::new(unsafe { self.id(raw.provider) }?, key))
    }
}

fn raw_id(id: EntryId) -> RickEntryId {
    // The two halves of the key.
    #[allow(clippy::cast_possible_truncation)]
    let (key_low, key_high) = (id.key as u64, (id.key >> 64) as u64);
    RickEntryId {
        provider: RickBytes::of(id.provider.0.as_bytes()),
        key_low,
        key_high,
    }
}

// ---------------------------------------------------------------------------
// Entries

/// An entry as the other side reads it, pointing into `entry`.
fn raw_entry(entry: &Entry) -> RickEntry {
    let mut given = 0;
    let mut time = |time: Option<std::time::SystemTime>, bit| {
        time.map_or((0, 0), |time| {
            given |= bit;
            time_parts(time)
        })
    };
    let (created_secs, created_nanos) = time(entry.created, entry_given::CREATED);
    let (modified_secs, modified_nanos) = time(entry.modified, entry_given::MODIFIED);
    let (accessed_secs, accessed_nanos) = time(entry.accessed, entry_given::ACCESSED);
    if entry.size.is_some() {
        given |= entry_given::SIZE;
    }
    if entry.mime.is_some() {
        given |= entry_given::MIME;
    }
    let (kind, target) = match &entry.kind {
        EntryKind::File => (entry_kind::FILE, RickBytes::zero()),
        EntryKind::Dir => (entry_kind::DIR, RickBytes::zero()),
        EntryKind::Symlink { target, broken } => {
            if *broken {
                given |= entry_given::BROKEN;
            }
            (entry_kind::SYMLINK, RickBytes::of(target.as_bytes()))
        }
        EntryKind::Other => (entry_kind::OTHER, RickBytes::zero()),
    };
    RickEntry {
        id: raw_id(entry.id),
        name: RickBytes::of(entry.name.as_bytes()),
        path: RickBytes::of(entry.path.as_bytes()),
        target,
        mime: entry
            .mime
            .as_ref()
            .map_or(RickBytes::zero(), |m| RickBytes::of(m.as_str().as_bytes())),
        size: entry.size.unwrap_or(0),
        created_secs,
        modified_secs,
        accessed_secs,
        created_nanos,
        modified_nanos,
        accessed_nanos,
        attrs: entry.attrs.bits(),
        kind,
        given,
    }
}

/// An entry of the other side; `None` without an identity, or when one of
/// its paths cannot be read.
///
/// # Safety
///
/// What it points to is there while this reads it.
unsafe fn entry_of(providers: &mut Providers<'_>, raw: &RickEntry) -> Option<Entry> {
    let given = |bit| raw.given & bit != 0;
    let time = |bit, secs, nanos| given(bit).then(|| time_of(secs, nanos)).flatten();
    // SAFETY, here and below: the caller's word.
    let path = |bytes: RickBytes| unsafe { bytes.get() }.map(VPath::from_bytes);
    Some(Entry {
        id: unsafe { providers.entry_id(raw.id) }?,
        name: unsafe { lossy(raw.name) },
        path: path(raw.path)?,
        kind: match ENTRY_KIND.numbered(raw.kind) {
            Some(entry_kind::FILE) => EntryKind::File,
            Some(entry_kind::DIR) => EntryKind::Dir,
            Some(entry_kind::SYMLINK) => EntryKind::Symlink {
                target: path(raw.target)?,
                broken: given(entry_given::BROKEN),
            },
            _ => EntryKind::Other,
        },
        size: given(entry_given::SIZE).then_some(raw.size),
        created: time(entry_given::CREATED, raw.created_secs, raw.created_nanos),
        modified: time(entry_given::MODIFIED, raw.modified_secs, raw.modified_nanos),
        accessed: time(entry_given::ACCESSED, raw.accessed_secs, raw.accessed_nanos),
        // A bit from a newer side goes on to whoever knows it.
        attrs: Attrs::from_bits_retain(raw.attrs),
        mime: given(entry_given::MIME).then(|| Mime::new(unsafe { lossy(raw.mime) })),
    })
}

/// The entries of an array; one that cannot be read is left out.
///
/// # Safety
///
/// The array is one of [`RickEntry`]s that is there while this reads it.
unsafe fn entries_of(link: &Link, array: RickArray) -> Option<Vec<Entry>> {
    if !array.fits(&RickEntry::SHAPE) {
        return None;
    }
    let mut providers = Providers::new(link);
    let entries: Vec<Entry> = (0..array.len)
        .filter_map(|at| {
            // SAFETY: it fits, the index is inside, and the caller's word.
            unsafe { entry_of(&mut providers, &array.element(at)) }
        })
        .collect();
    let lost = array.len - entries.len() as u64;
    if lost > 0 {
        tracing::warn!(lost, "entries of a plugin that cannot be read");
    }
    Some(entries)
}

impl<'a> Pack<'a> {
    /// Entries.
    pub fn entries(&mut self, name: &str, entries: &'a [Entry]) {
        self.structures(name, entries, |_, entry| raw_entry(entry));
    }

    /// Entries that are not needed any more.
    pub fn own_entries(&mut self, name: &str, entries: Vec<Entry>) {
        self.structures(name, &entries, |_, entry| raw_entry(entry));
        self.keep(entries);
    }
}

impl Args<'_> {
    pub(crate) fn array<T: Structure>(&self, name: &str) -> Result<RickArray, Fault> {
        let array = self
            .raw_array(name, &T::SHAPE)
            .ok_or_else(|| missing(name))?;
        if array.fits(&T::SHAPE) {
            Ok(array)
        } else {
            Err(bad(format!("`{name}` is no array of {}", T::SHAPE.name)))
        }
    }

    /// Entries; one that cannot be read is left out.
    ///
    /// # Errors
    ///
    /// [`Fault::Bad`] when there are none to read.
    pub fn entries(&self, name: &str) -> Result<Vec<Entry>, Fault> {
        let array = self.array::<RickEntry>(name)?;
        // SAFETY: an array of entries, lent while these arguments are.
        unsafe { entries_of(self.link(), array) }.ok_or_else(|| missing(name))
    }

    /// One entry, sent as an array of it.
    ///
    /// # Errors
    ///
    /// [`Fault::Bad`] when it is not exactly one that can be read.
    pub fn entry(&self, name: &str) -> Result<Entry, Fault> {
        let entry = <[Entry; 1]>::try_from(self.entries(name)?);
        entry
            .map(|[entry]| entry)
            .map_err(|_| bad(format!("`{name}` is not one entry")))
    }
}

// ---------------------------------------------------------------------------
// Changes

impl Pack<'_> {
    /// What happened in a folder, as an item of a
    /// [`PROVIDER_WATCH`](crate::contract::PROVIDER_WATCH).
    pub fn change(&mut self, change: FsChange) {
        let (kind, id, entry) = match change {
            FsChange::Created(entry) => ("created", None, Some(entry)),
            FsChange::Removed(id) => ("removed", Some(id), None),
            FsChange::Modified(entry) => ("modified", None, Some(entry)),
            FsChange::Renamed { from, to } => ("renamed", Some(from), Some(to)),
            FsChange::Rescan => ("rescan", None, None),
        };
        self.name("change", kind);
        if let Some(id) = id {
            self.structures("id", [id], |_, id| raw_id(id));
        }
        if let Some(entry) = entry {
            self.own_entries("entry", vec![entry]);
        }
    }
}

impl Args<'_> {
    /// What happened in a folder. What cannot be read says that something
    /// did: the folder is to be listed again.
    #[must_use]
    pub fn change(&self) -> FsChange {
        let read = || {
            let change = match self.name("change", &FS_CHANGE)? {
                "created" => FsChange::Created(self.entry("entry")?),
                "removed" => FsChange::Removed(self.id("id")?),
                "modified" => FsChange::Modified(self.entry("entry")?),
                "renamed" => FsChange::Renamed {
                    from: self.id("id")?,
                    to: self.entry("entry")?,
                },
                _ => FsChange::Rescan,
            };
            Ok::<_, Fault>(change)
        };
        read().unwrap_or(FsChange::Rescan)
    }

    /// One id, sent as an array of it.
    fn id(&self, name: &str) -> Result<EntryId, Fault> {
        let array = self.array::<RickEntryId>(name)?;
        if array.len != 1 {
            return Err(bad(format!("`{name}` is not one id")));
        }
        // SAFETY: an array of ids with one element, lent while these
        // arguments are, and what it points to with it.
        let id = unsafe { Providers::new(self.link()).entry_id(array.element(0)) };
        id.ok_or_else(|| bad(format!("`{name}` cannot be read")))
    }
}

// ---------------------------------------------------------------------------
// Decorations

/// Decorations by entry, as a decorator gives them.
pub type Decorations = Vec<(EntryId, Decoration)>;

impl Pack<'_> {
    /// Decorations.
    pub fn decorations(&mut self, name: &str, decorations: Decorations) {
        self.structures(name, &decorations, |pack, (id, decoration)| {
            let cells = decoration.cells.iter().map(raw_cell).collect();
            let badge = decoration.badge;
            RickDecoration {
                id: raw_id(*id),
                cells: pack.array::<RickColumnCell>(cells),
                badge_glyph: badge.map_or(RickBytes::zero(), |b| RickBytes::of(b.glyph.as_bytes())),
                badge_color: badge.map_or(0, |b| color_number(b.color)),
                tint: decoration.tint.map_or(0, color_number),
                given: if badge.is_some() {
                    decoration_given::BADGE
                } else {
                    0
                } | if decoration.tint.is_some() {
                    decoration_given::TINT
                } else {
                    0
                },
                reserved: 0,
            }
        });
        self.keep(decorations);
    }
}

fn raw_cell((column, value): &(ColumnId, CellValue)) -> RickColumnCell {
    let (kind, text, number) = match value {
        CellValue::Text(text) => (cell::TEXT, RickBytes::of(text.as_bytes()), 0),
        CellValue::Number(number) => (cell::NUMBER, RickBytes::zero(), *number),
        CellValue::Pending => (cell::PENDING, RickBytes::zero(), 0),
    };
    RickColumnCell {
        column: RickBytes::of(column.0.as_bytes()),
        text,
        number,
        kind,
        reserved: 0,
    }
}

impl Args<'_> {
    /// Decorations. What names more than a side may make this one remember
    /// is left out.
    ///
    /// # Errors
    ///
    /// [`Fault::Bad`] when there are none to read.
    pub fn decorations(&self, name: &str) -> Result<Decorations, Fault> {
        let array = self.array::<RickDecoration>(name)?;
        let link = self.link();
        let mut providers = Providers::new(link);
        // SAFETY: an array of decorations, lent while these arguments are;
        // the same holds for what each of them points to.
        let decoration = |at| unsafe {
            let raw: RickDecoration = array.element(at);
            let id = providers.entry_id(raw.id)?;
            let given = |bit| raw.given & bit != 0;
            let badge = || {
                let glyph = link.name(std::str::from_utf8(raw.badge_glyph.get()?).ok()?)?;
                let color = color_of(raw.badge_color);
                Some(Badge { glyph, color })
            };
            let mut decoration = Decoration {
                badge: given(decoration_given::BADGE).then(badge).flatten(),
                tint: given(decoration_given::TINT).then(|| color_of(raw.tint)),
                ..Decoration::default()
            };
            if raw.cells.fits(&RickColumnCell::SHAPE) {
                for at in 0..raw.cells.len {
                    let raw: RickColumnCell = raw.cells.element(at);
                    let column = std::str::from_utf8(raw.column.get().unwrap_or(&[]));
                    let Some(column) = column.ok().and_then(|c| link.name(c)) else {
                        continue;
                    };
                    let value = match CELL.numbered(raw.kind) {
                        Some(cell::NUMBER) => CellValue::Number(raw.number),
                        Some(cell::PENDING) => CellValue::Pending,
                        _ => CellValue::Text(lossy(raw.text)),
                    };
                    decoration.cells.push((ColumnId(column), value));
                }
            }
            Some((id, decoration))
        };
        Ok((0..array.len).filter_map(decoration).collect())
    }
}

// ---------------------------------------------------------------------------
// Actions

impl<'a> Pack<'a> {
    /// What an action is asked about or run for.
    pub fn action_ctx(&mut self, name: &str, ctx: &'a ActionCtx) {
        self.structure(name, |pack| RickActionCtx {
            size: size_field::<RickActionCtx>(),
            invoked_from: match ctx.invoked_from {
                Invocation::ContextMenu => invocation::CONTEXT_MENU,
                Invocation::Palette => invocation::PALETTE,
                Invocation::Shortcut => invocation::SHORTCUT,
                Invocation::Menu => invocation::MENU,
                Invocation::Script => invocation::SCRIPT,
            },
            pane: ctx.pane.0,
            location: raw_location(&ctx.location),
            other: ctx
                .other
                .as_ref()
                .map_or(RickLocation::zero(), raw_location),
            selection: pack.array(ctx.selection.iter().map(raw_entry).collect()),
        });
    }

    /// Whether each of the actions asked about can run.
    pub fn availabilities(&mut self, name: &str, answers: Vec<Availability>) {
        self.structures(name, &answers, |_, answer| {
            let (state, reason) = match answer {
                Availability::Hidden => (availability::HIDDEN, ""),
                Availability::Disabled(why) => (availability::DISABLED, why.as_str()),
                Availability::Enabled => (availability::ENABLED, ""),
            };
            RickAvailability {
                reason: RickBytes::of(reason.as_bytes()),
                state,
                reserved: 0,
            }
        });
        self.keep(answers);
    }
}

impl Args<'_> {
    /// What an action is asked about or run for.
    ///
    /// # Errors
    ///
    /// [`Fault::Bad`] when it is none.
    pub fn action_ctx(&mut self, name: &str) -> Result<ActionCtx, Fault> {
        let raw = self.structure::<RickActionCtx>(name)?;
        let link = self.link();
        // SAFETY: what the structure points to is lent like the arguments.
        let (at, other, selection) = unsafe {
            (
                location(link, raw.location),
                location(link, raw.other),
                entries_of(link, raw.selection),
            )
        };
        Ok(ActionCtx {
            pane: PaneId(raw.pane),
            location: at.map_err(bad)?.ok_or_else(|| bad("no location"))?,
            selection: selection.ok_or_else(|| bad("no selection"))?,
            invoked_from: match INVOCATION.numbered(raw.invoked_from) {
                Some(invocation::CONTEXT_MENU) => Invocation::ContextMenu,
                Some(invocation::PALETTE) => Invocation::Palette,
                Some(invocation::SHORTCUT) => Invocation::Shortcut,
                Some(invocation::SCRIPT) => Invocation::Script,
                _ => Invocation::Menu,
            },
            other: other.map_err(bad)?,
        })
    }

    /// Whether each of the actions asked about can run.
    ///
    /// # Errors
    ///
    /// [`Fault::Bad`] when there is no answer to read.
    pub fn availabilities(&self, name: &str) -> Result<Vec<Availability>, Fault> {
        let array = self.array::<RickAvailability>(name)?;
        let answer = |at| {
            // SAFETY: it fits, the index is inside, and it is lent like the
            // arguments, with the reason in it.
            let raw: RickAvailability = unsafe { array.element(at) };
            match AVAILABILITY.numbered(raw.state) {
                Some(availability::ENABLED) => Availability::Enabled,
                // SAFETY: as above.
                Some(availability::DISABLED) => {
                    Availability::Disabled(unsafe { lossy(raw.reason) })
                }
                _ => Availability::Hidden,
            }
        };
        Ok((0..array.len).map(answer).collect())
    }
}

// ---------------------------------------------------------------------------
// Pages

/// Gives back the pixels of a frame nobody read.
///
/// # Safety
///
/// `ptr` points to a [`RickFrame`] the other side handed over, whose pixels
/// were not taken.
pub(crate) unsafe fn give_back_frame(ptr: *const c_void) {
    // SAFETY: the caller's word.
    if let Some(raw) = unsafe { alone::<RickFrame>(ptr) } {
        drop(Owned(raw.pixels));
    }
}

impl Pack<'_> {
    /// A page as it was drawn.
    pub fn frame(&mut self, name: &str, drawn: Frame) {
        let empty = RickFrame {
            size: size_field::<RickFrame>(),
            ..RickFrame::zero()
        };
        match drawn {
            Frame::Rgba {
                width,
                height,
                data,
            } => self.structure(name, |pack| RickFrame {
                kind: frame::PIXELS,
                width,
                height,
                pixels: pack.raw_buffer(data),
                ..empty
            }),
            Frame::Text(block) => self.structure(name, |pack| {
                let spans = block.spans.iter().map(raw_span).collect();
                RickFrame {
                    kind: frame::TEXT,
                    text: pack.text_bytes(block.text),
                    language: pack.text_bytes(block.language.unwrap_or_default()),
                    spans: pack.array::<RickTextSpan>(spans),
                    ..empty
                }
            }),
            Frame::External(_) => self.fail(Fault::Failed(Error::Unsupported(
                "a texture does not leave its side",
            ))),
        }
    }
}

fn raw_span(span: &TextSpan) -> RickTextSpan {
    RickTextSpan {
        start: span.start as u64,
        end: span.end as u64,
        color: u32::from_le_bytes(span.color),
        style: if span.bold { span_style::BOLD } else { 0 }
            | if span.italic { span_style::ITALIC } else { 0 },
    }
}

impl Args<'_> {
    /// A page as it was drawn. Its pixels stay where they are.
    ///
    /// # Errors
    ///
    /// [`Fault::Bad`] when it is none, or its pixels do not fill it, and
    /// *unsupported* for a kind from a newer side.
    pub fn frame(&mut self, name: &str) -> Result<Frame, Fault> {
        let raw = self.structure::<RickFrame>(name)?;
        // Taken whatever the frame is, so it is given back.
        let pixels = Owned(raw.pixels);
        match FRAME.numbered(raw.kind) {
            Some(frame::PIXELS) => {
                let data = Buffer::new(pixels);
                let bytes = u64::from(raw.width) * u64::from(raw.height);
                if bytes.checked_mul(4) != Some(data.len() as u64) {
                    return Err(bad("pixels that do not fill the page"));
                }
                Ok(Frame::Rgba {
                    width: raw.width,
                    height: raw.height,
                    data,
                })
            }
            Some(frame::TEXT) => {
                // SAFETY: lent like the arguments.
                let (text, language) = unsafe { (lossy(raw.text), lossy(raw.language)) };
                // SAFETY: as above.
                let spans = unsafe { spans_of(&text, raw.spans) };
                Ok(Frame::Text(TextBlock {
                    text,
                    language: (!language.is_empty()).then_some(language),
                    spans,
                }))
            }
            _ => Err(Fault::Failed(Error::Unsupported(
                "the page is of a kind this side does not know",
            ))),
        }
    }
}

/// The coloured runs of `text`, those that lie in it, one after the other.
///
/// # Safety
///
/// The array is one of [`RickTextSpan`]s that is there while this reads it.
unsafe fn spans_of(text: &str, array: RickArray) -> Vec<TextSpan> {
    if !array.fits(&RickTextSpan::SHAPE) {
        return Vec::new();
    }
    let mut end = 0;
    let span = |at| {
        // SAFETY: it fits, the index is inside, and the caller's word.
        let raw: RickTextSpan = unsafe { array.element(at) };
        let span = TextSpan {
            start: usize::try_from(raw.start).ok()?,
            end: usize::try_from(raw.end).ok()?,
            color: raw.color.to_le_bytes(),
            bold: raw.style & span_style::BOLD != 0,
            italic: raw.style & span_style::ITALIC != 0,
        };
        if span.start < end || text.get(span.start..span.end).is_none() {
            return None;
        }
        end = span.end;
        Some(span)
    };
    (0..array.len).filter_map(span).collect()
}

// ---------------------------------------------------------------------------
// Terminals

/// A console as it is at one moment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsoleState {
    /// Counts the console's changes.
    pub number: u64,
    /// What it shows.
    pub screen: Screen,
    /// Its title.
    pub title: String,
    /// The shell's folder.
    pub cwd: Option<VPath>,
    /// What the shell ended with.
    pub exit_status: Option<i32>,
}

pub(crate) fn raw_color(color: TermColor) -> u32 {
    match color {
        TermColor::Default => term_color::DEFAULT << 24,
        TermColor::Indexed(at) => term_color::INDEXED << 24 | u32::from(at),
        TermColor::Rgb(r, g, b) => term_color::RGB << 24 | u32::from_le_bytes([r, g, b, 0]),
    }
}

fn term_color_of(number: u32) -> TermColor {
    let [r, g, b, kind] = number.to_le_bytes();
    match TERM_COLOR.numbered(kind.into()) {
        Some(term_color::INDEXED) => TermColor::Indexed(r),
        Some(term_color::RGB) => TermColor::Rgb(r, g, b),
        _ => TermColor::Default,
    }
}

impl Pack<'_> {
    /// A console.
    pub fn console(&mut self, name: &str, state: ConsoleState) {
        self.structure(name, |pack| {
            let screen = state.screen;
            let cells = screen.cells.iter().map(|cell| RickTermCell {
                ch: cell.ch.into(),
                fg: raw_color(cell.fg),
                bg: raw_color(cell.bg),
                style: cell.style.bits().into(),
            });
            let flag = |on: bool, bit| if on { bit } else { 0 };
            let (cursor_col, cursor_row) = screen.cursor.unwrap_or_default();
            RickScreen {
                size: size_field::<RickScreen>(),
                flags: flag(screen.cursor.is_some(), screen_flags::CURSOR)
                    | flag(screen.application_cursor, screen_flags::APPLICATION_CURSOR)
                    | flag(state.exit_status.is_some(), screen_flags::EXITED)
                    | flag(state.cwd.is_some(), screen_flags::CWD),
                number: state.number,
                scrollback: screen.scrollback as u64,
                cells: pack.array(cells.collect()),
                cols: screen.cols,
                rows: screen.rows,
                cursor_col,
                cursor_row,
                title: pack.text_bytes(state.title),
                cwd: pack.path_bytes(state.cwd.unwrap_or_default()),
                exit_status: state.exit_status.unwrap_or(0),
                reserved: 0,
            }
        });
    }
}

impl Args<'_> {
    /// A console.
    ///
    /// # Errors
    ///
    /// [`Fault::Bad`] when it is none, or its cells do not fill it.
    pub fn console(&mut self, name: &str) -> Result<ConsoleState, Fault> {
        let raw = self.structure::<RickScreen>(name)?;
        let flag = |bit| raw.flags & bit != 0;
        if !raw.cells.fits(&RickTermCell::SHAPE)
            || raw.cells.len != u64::from(raw.cols) * u64::from(raw.rows)
        {
            return Err(bad("cells that do not fill the screen"));
        }
        let cells = (0..raw.cells.len)
            .map(|at| {
                // SAFETY: it fits, the index is inside, and it is lent like
                // the arguments.
                let cell: RickTermCell = unsafe { raw.cells.element(at) };
                Cell {
                    ch: char::from_u32(cell.ch).unwrap_or(char::REPLACEMENT_CHARACTER),
                    fg: term_color_of(cell.fg),
                    bg: term_color_of(cell.bg),
                    style: CellStyle::from_bits_truncate(cell.style.to_le_bytes()[0]),
                }
            })
            .collect();
        let cursor = flag(screen_flags::CURSOR)
            .then_some((raw.cursor_col, raw.cursor_row))
            .filter(|(col, row)| *col < raw.cols && *row < raw.rows);
        // SAFETY: lent like the arguments.
        let (title, cwd) = unsafe { (lossy(raw.title), raw.cwd.get()) };
        Ok(ConsoleState {
            number: raw.number,
            screen: Screen {
                cols: raw.cols,
                rows: raw.rows,
                cells,
                cursor,
                scrollback: usize::try_from(raw.scrollback).unwrap_or(usize::MAX),
                application_cursor: flag(screen_flags::APPLICATION_CURSOR),
            },
            title,
            cwd: cwd
                .filter(|_| flag(screen_flags::CWD))
                .map(VPath::from_bytes),
            exit_status: flag(screen_flags::EXITED).then_some(raw.exit_status),
        })
    }
}

// ---------------------------------------------------------------------------
// Progress and errors

pub(crate) fn pack_progress(pack: &mut Pack<'_>, progress: &Progress) {
    pack.structure("progress", |pack| {
        let empty = RickProgress {
            size: size_field::<RickProgress>(),
            ..RickProgress::zero()
        };
        let counted = |kind, done, total: Option<u64>| RickProgress {
            kind,
            done,
            total: total.unwrap_or(0),
            given: if total.is_some() {
                progress_given::TOTAL
            } else {
                0
            },
            ..empty
        };
        match progress {
            Progress::Items { done, total } => counted(progress::ITEMS, *done, *total),
            Progress::Bytes { done, total } => counted(progress::BYTES, *done, *total),
            Progress::Message(message) => RickProgress {
                kind: progress::MESSAGE,
                message: pack.text_bytes(message.clone()),
                ..empty
            },
        }
    });
}

pub(crate) fn read_progress(args: &mut Args<'_>) -> Result<Progress, Fault> {
    let raw = args.structure::<RickProgress>("progress")?;
    let total = (raw.given & progress_given::TOTAL != 0).then_some(raw.total);
    let done = raw.done;
    Ok(match PROGRESS.numbered(raw.kind) {
        Some(progress::ITEMS) => Progress::Items { done, total },
        Some(progress::BYTES) => Progress::Bytes { done, total },
        // SAFETY: lent like the arguments.
        _ => Progress::Message(unsafe { lossy(raw.message) }),
    })
}

/// The kinds of I/O error Rust and the contract both have.
pub(crate) const IO_KINDS: &[(ErrorKind, u32)] = &[
    (ErrorKind::Other, io::OTHER),
    (ErrorKind::NotFound, io::NOT_FOUND),
    (ErrorKind::PermissionDenied, io::PERMISSION_DENIED),
    (ErrorKind::ConnectionRefused, io::CONNECTION_REFUSED),
    (ErrorKind::ConnectionReset, io::CONNECTION_RESET),
    (ErrorKind::HostUnreachable, io::HOST_UNREACHABLE),
    (ErrorKind::NetworkUnreachable, io::NETWORK_UNREACHABLE),
    (ErrorKind::ConnectionAborted, io::CONNECTION_ABORTED),
    (ErrorKind::NotConnected, io::NOT_CONNECTED),
    (ErrorKind::AddrInUse, io::ADDR_IN_USE),
    (ErrorKind::AddrNotAvailable, io::ADDR_NOT_AVAILABLE),
    (ErrorKind::NetworkDown, io::NETWORK_DOWN),
    (ErrorKind::BrokenPipe, io::BROKEN_PIPE),
    (ErrorKind::AlreadyExists, io::ALREADY_EXISTS),
    (ErrorKind::WouldBlock, io::WOULD_BLOCK),
    (ErrorKind::NotADirectory, io::NOT_A_DIRECTORY),
    (ErrorKind::IsADirectory, io::IS_A_DIRECTORY),
    (ErrorKind::DirectoryNotEmpty, io::DIRECTORY_NOT_EMPTY),
    (ErrorKind::ReadOnlyFilesystem, io::READ_ONLY_FILESYSTEM),
    (
        ErrorKind::StaleNetworkFileHandle,
        io::STALE_NETWORK_FILE_HANDLE,
    ),
    (ErrorKind::InvalidInput, io::INVALID_INPUT),
    (ErrorKind::InvalidData, io::INVALID_DATA),
    (ErrorKind::TimedOut, io::TIMED_OUT),
    (ErrorKind::WriteZero, io::WRITE_ZERO),
    (ErrorKind::StorageFull, io::STORAGE_FULL),
    (ErrorKind::NotSeekable, io::NOT_SEEKABLE),
    (ErrorKind::QuotaExceeded, io::QUOTA_EXCEEDED),
    (ErrorKind::FileTooLarge, io::FILE_TOO_LARGE),
    (ErrorKind::ResourceBusy, io::RESOURCE_BUSY),
    (ErrorKind::ExecutableFileBusy, io::EXECUTABLE_FILE_BUSY),
    (ErrorKind::Deadlock, io::DEADLOCK),
    (ErrorKind::CrossesDevices, io::CROSSES_DEVICES),
    (ErrorKind::TooManyLinks, io::TOO_MANY_LINKS),
    (ErrorKind::InvalidFilename, io::INVALID_FILENAME),
    (ErrorKind::ArgumentListTooLong, io::ARGUMENT_LIST_TOO_LONG),
    (ErrorKind::Interrupted, io::INTERRUPTED),
    (ErrorKind::Unsupported, io::UNSUPPORTED),
    (ErrorKind::UnexpectedEof, io::UNEXPECTED_EOF),
    (ErrorKind::OutOfMemory, io::OUT_OF_MEMORY),
];

/// The numbers and texts of an error: its kind, the kind of its I/O error,
/// the message, and the extension it comes from.
pub(crate) fn error_parts(of: &Error) -> (u32, u32, String, String) {
    let plain = |kind| (kind, 0, String::new(), String::new());
    match of {
        Error::NotFound => plain(error::NOT_FOUND),
        Error::PermissionDenied => plain(error::PERMISSION_DENIED),
        Error::Cancelled => plain(error::CANCELLED),
        Error::Unsupported(what) => (error::UNSUPPORTED, 0, (*what).to_owned(), String::new()),
        Error::Io(e) => {
            let known = IO_KINDS.iter().find(|(kind, _)| *kind == e.kind());
            let number = known.map_or(io::OTHER, |(_, number)| *number);
            (error::IO, number, e.to_string(), String::new())
        }
        Error::Extension { ext, source } => {
            (error::EXTENSION, 0, source.to_string(), ext.0.to_owned())
        }
    }
}

/// Reads why something failed.
///
/// # Safety
///
/// `ptr` is null or points to an error the other side lends.
pub(crate) unsafe fn fault(link: &Link, ptr: *const RickError) -> Fault {
    // SAFETY: the caller's word, here and for its texts.
    let Some(raw) = (unsafe { alone::<RickError>(ptr.cast()) }) else {
        return bad("an error without a reason");
    };
    // SAFETY: as above.
    let (message, extension) = unsafe { (lossy(raw.message), lossy(raw.extension)) };
    Fault::Failed(match raw.kind {
        error::NOT_FOUND => Error::NotFound,
        error::PERMISSION_DENIED => Error::PermissionDenied,
        error::CANCELLED => Error::Cancelled,
        error::UNSUPPORTED => Error::Unsupported(
            link.name(&message)
                .filter(|m| !m.is_empty())
                .unwrap_or("the other side cannot do this"),
        ),
        error::EXTENSION => match link.name(&extension) {
            Some(ext) => Error::Extension {
                ext: ExtId(ext),
                source: message.into(),
            },
            None => Error::Io(std::io::Error::other(message)),
        },
        error::UNKNOWN_CALL => return Fault::UnknownCall,
        error::PANICKED => return Fault::Panicked(message),
        error::BAD_CALL => return Fault::Bad(message),
        _ => {
            let number = IO.numbered(raw.io).unwrap_or(io::OTHER);
            let kind = IO_KINDS.iter().find(|(_, known)| *known == number);
            let kind = kind.map_or(ErrorKind::Other, |(kind, _)| *kind);
            Error::Io(if message.is_empty() {
                kind.into()
            } else {
                std::io::Error::new(kind, message)
            })
        }
    })
}

// ---------------------------------------------------------------------------
// Names

/// One of Rick's own enumerations that travels by name.
pub trait Named: Copy + PartialEq + Sized + 'static {
    /// The enumeration of the contract.
    const OF: &'static Enumeration;
    /// Each variant with its number there.
    const EACH: &'static [(Self, u32)];

    /// The name of this one.
    #[must_use]
    fn name(self) -> &'static str {
        let number = Self::EACH.iter().find(|(each, _)| *each == self);
        let of = |number| Self::OF.variants.iter().find(|v| v.number == number);
        number
            .and_then(|(_, number)| of(*number))
            .map_or("", |v| v.name)
    }

    /// The number of this one, for a structure.
    #[must_use]
    fn number(self) -> u32 {
        let number = Self::EACH.iter().find(|(each, _)| *each == self);
        number.map_or(0, |(_, number)| *number)
    }

    /// The one with this name, or what the contract reads an unknown one as.
    #[must_use]
    fn named(name: &str) -> Option<Self> {
        Self::numbered(Self::OF.named(name)?.number)
    }

    /// The same for the number in a structure.
    #[must_use]
    fn numbered(number: u32) -> Option<Self> {
        let number = Self::OF.numbered(number)?;
        let found = Self::EACH.iter().find(|(_, each)| *each == number);
        found.map(|(each, _)| *each)
    }
}

macro_rules! named {
    ($($type:ty = $table:ident $module:ident { $($variant:ident $number:ident,)* })*) => {$(
        impl Named for $type {
            const OF: &'static Enumeration = &crate::contract::$table;
            const EACH: &'static [(Self, u32)] = &[
                $((<$type>::$variant, crate::contract::$module::$number),)*
            ];
        }
    )*};
}

named! {
    Level = LEVEL level { Info INFO, Warning WARNING, Error ERROR, }
    JobKind = JOB job {
        Other OTHER, Copy COPY, Move MOVE, Archive ARCHIVE, Download DOWNLOAD,
    }
    Depth = DEPTH depth { One ONE, Unlimited UNLIMITED, }
    QueryKind = QUERY_KIND query_kind { Name NAME, Content CONTENT, Both BOTH, }
    Reads = READS reads { Whole WHOLE, Prefix PREFIX, }
    RemoveMode = REMOVE_MODE remove_mode { Trash TRASH, Permanent PERMANENT, }
    LinkKind = LINK_KIND link_kind {
        Symbolic SYMBOLIC, Hard HARD, Junction JUNCTION, Shortcut SHORTCUT,
    }
    TransferMode = TRANSFER_MODE transfer_mode { Move MOVE, Copy COPY, }
    Icon = ICON icon {
        Info INFO, Camera CAMERA, Branch BRANCH, Film FILM, Tag TAG,
        PrettyPrint PRETTY_PRINT, TextCase TEXT_CASE, LineNumbers LINE_NUMBERS,
        Wrap WRAP, Fit FIT, ActualSize ACTUAL_SIZE, Previous PREVIOUS,
        Next NEXT, Rotate ROTATE, ZoomIn ZOOM_IN, ZoomOut ZOOM_OUT,
        Rendered RENDERED,
    }
    Gesture = GESTURE gesture {
        Drag DRAG, Wheel WHEEL, DoubleClick DOUBLE_CLICK,
    }
    HunkKind = HUNK hunk {
        Equal EQUAL, Delete DELETE, Insert INSERT, Replace REPLACE,
    }
    RowStatus = DIFFERENCE difference {
        Same SAME, Added ADDED, Removed REMOVED, Changed CHANGED,
    }
    MenuPlace = MENU_PLACE menu_place {
        Folder FOLDER, Open OPEN, Change CHANGE,
    }
    ActionRole = ROLE role {
        RenameSeveral RENAME_SEVERAL, Console CONSOLE, Run RUN, Restore RESTORE,
    }
    Points = POINT point {
        PROVIDER PROVIDER, DECORATOR DECORATOR, ACTION ACTION,
        PREVIEWER PREVIEWER, SEARCH_INDEX SEARCH_INDEX,
    }
    Platforms = PLATFORM platform {
        LINUX LINUX, MACOS MACOS, WINDOWS WINDOWS,
    }
    ConnectionSection = CONNECTION_SECTION connection_section {
        Network NETWORK, Cloud CLOUD,
    }
    CheckOutcome = CHECK_OUTCOME check_outcome {
        Passed PASSED, Failed FAILED, Info INFO, NotRun NOT_RUN,
    }
    tracing::Level = LOG log {
        ERROR ERROR, WARN WARN, INFO INFO, DEBUG DEBUG, TRACE TRACE,
    }
}

impl Pack<'_> {
    /// One of Rick's own enumerations.
    pub fn named<T: Named>(&mut self, name: &str, value: T) {
        self.name(name, value.name());
    }
}

impl Args<'_> {
    /// One of Rick's own enumerations.
    ///
    /// # Errors
    ///
    /// *Unsupported* for one this side does not know and may not guess.
    pub fn named<T: Named>(&self, name: &str) -> Result<T, Fault> {
        T::named(self.some_text(name)?).ok_or(Fault::Failed(Error::Unsupported(
            "a newer side asks for something this one does not know",
        )))
    }
}
