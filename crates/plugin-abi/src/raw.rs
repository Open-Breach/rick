//! The C structures, and nothing that runs.
//!
//! What a structure may look like and how it grows is in
//! `specs/plugin-boundary.md` §5. Each is defined through one macro that
//! also writes down its fields, so the committed list
//! (`crates/plugin-abi/protocol.txt`) is made from the same source as the
//! code. A field is added at the end, with the protocol that brings it.

use std::ffi::c_void;

/// How a structure is handed over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum How {
    /// Inside others; never changes.
    Frozen,
    /// By a pointer of its own; its first field is its size.
    Alone,
    /// As an element of an array, whose head says how far apart they are.
    Element,
}

/// One field of a [`Structure`].
#[derive(Debug, Clone, Copy)]
pub struct Field {
    /// The name.
    pub name: &'static str,
    /// The type, as the source spells it.
    pub ty: &'static str,
    /// Where it lies.
    pub offset: usize,
    /// How many bytes it takes.
    pub size: usize,
    /// The protocol that brought it.
    pub since: u32,
}

/// What is written down of a [`Structure`].
#[derive(Debug)]
pub struct Shape {
    /// The name.
    pub name: &'static str,
    /// How it is handed over.
    pub how: How,
    /// The fields, in order.
    pub fields: &'static [Field],
    /// Gives back what a structure nobody read holds; `None` for one that
    /// holds nothing to give back.
    pub give_back: Option<unsafe fn(*const c_void)>,
}

impl Shape {
    /// The protocol that brought the structure.
    #[must_use]
    pub const fn since(&self) -> u32 {
        self.fields[0].since
    }

    /// Its size in the protocol `protocol`, 0 before there was one.
    #[must_use]
    pub const fn size_in(&self, protocol: u32) -> usize {
        let mut size = 0;
        let mut at = 0;
        while at < self.fields.len() {
            let field = &self.fields[at];
            if field.since <= protocol {
                size = field.offset + field.size;
            }
            at += 1;
        }
        size
    }

    /// The size it had in the beginning; nothing smaller is one.
    #[must_use]
    pub const fn least(&self) -> usize {
        self.size_in(self.since())
    }
}

/// A structure of the C interface.
///
/// # Safety
///
/// It is `repr(C)`, has no hidden padding, and all bytes zero is a value of
/// it.
pub unsafe trait Structure: Copy + 'static {
    /// What is written down of it.
    const SHAPE: Shape;

    /// The structure with nothing given.
    #[must_use]
    fn zero() -> Self {
        // SAFETY: the trait's promise: all bytes zero is a value.
        unsafe { std::mem::zeroed() }
    }
}

macro_rules! structures {
    ($(
        $(#[$meta:meta])*
        $how:ident $name:ident $(gives back $give:path)? {
            $( $(#[$fmeta:meta])* $since:literal $field:ident : $ty:ty, )*
        }
    )*) => {
        $(
            $(#[$meta])*
            #[repr(C)]
            #[derive(Clone, Copy)]
            pub struct $name {
                $( $(#[$fmeta])* pub $field: $ty, )*
            }

            // SAFETY: `repr(C)`; every field is an integer, a pointer, an
            // optional function or a structure of those, for which zero is
            // a value; a test checks that no byte lies between fields.
            unsafe impl Structure for $name {
                const SHAPE: Shape = Shape {
                    name: stringify!($name),
                    how: How::$how,
                    fields: &[$( Field {
                        name: stringify!($field),
                        ty: stringify!($ty),
                        offset: std::mem::offset_of!($name, $field),
                        size: size_of::<$ty>(),
                        since: $since,
                    }, )*],
                    give_back: structures!(@give $($give)?),
                };
            }
        )*

        /// Every structure, for the committed list.
        pub const STRUCTURES: &[(&Shape, usize, usize)] = &[
            $( (&<$name as Structure>::SHAPE, size_of::<$name>(), align_of::<$name>()), )*
        ];
    };
    (@give) => { None };
    (@give $give:path) => { Some($give) };
}

macro_rules! functions {
    ($(
        $(#[$meta:meta])*
        $since:literal $name:ident = ($($arg:ident: $ty:ty),*) $(-> $ret:ty)?;
    )*) => {
        $( $(#[$meta])* pub type $name = unsafe extern "C" fn($($arg: $ty),*) $(-> $ret)?; )*

        /// Every function type with what it takes and gives, and the
        /// protocol that brought it, for the committed list.
        pub const FUNCTIONS: &[(&str, &str, u32)] = &[$( (
            stringify!($name),
            concat!("(", $(stringify!($arg: $ty), ", ",)* ")" $(, " -> ", stringify!($ret))?),
            $since,
        ), )*];
    };
}

functions! {
    /// The other side's `call`.
    1 CallFn = (to: *const RickPeer, object: u64, name: RickBytes, args: RickArray) -> *const RickAnswer;
    /// The other side's `start`.
    1 StartFn = (
        to: *const RickPeer, object: u64, number: u64, name: RickBytes, args: RickArray
    ) -> *const RickAnswer;
    /// The other side's `event`.
    1 EventFn = (
        to: *const RickPeer, kind: u32, number: u64, args: RickArray, error: *const RickError
    );
    /// The other side's `cancel` and `release`.
    1 NumberFn = (to: *const RickPeer, number: u64);
    /// The other side's `credit`.
    1 CreditFn = (to: *const RickPeer, number: u64, more: u64);
    /// Something to run on a pool of the host.
    1 TaskFn = (data: *mut c_void);
    /// The host's `run`.
    1 RunFn = (to: *const RickPeer, pool: u32, task: TaskFn, data: *mut c_void) -> u32;
    /// Frees an answer.
    1 FreeFn = (answer: *const RickAnswer);
    /// Gives a buffer back.
    1 GiveBackFn = (owner: *mut c_void);
    /// The one function a plugin library exports.
    1 EntryFn = (host: *const RickPeer) -> *const RickPeer;
}

structures! {
    /// Bytes, or text in UTF-8 without a zero at its end. `ptr` may be null
    /// when `len` is 0.
    Frozen RickBytes {
        /// The first byte.
        1 ptr: *const u8,
        /// How many.
        1 len: u64,
    }

    /// The head of an array.
    Frozen RickArray {
        /// The first element; may be null when `len` is 0.
        1 ptr: *const c_void,
        /// How many.
        1 len: u64,
        /// From one element to the next, in bytes.
        1 stride: u64,
    }

    /// Where something is. An empty provider stands for no location.
    Frozen RickLocation {
        /// The provider's id.
        1 provider: RickBytes,
        /// The path: raw bytes on Unix, WTF-8 on Windows.
        1 path: RickBytes,
    }

    /// The identity of an entry. The key 0 is one like any other.
    Frozen RickEntryId {
        /// The provider's id.
        1 provider: RickBytes,
        /// The lower half of the key.
        1 key_low: u64,
        /// The upper half.
        1 key_high: u64,
    }

    /// Memory with an owner, kept until it is given back, once, from any
    /// thread.
    Frozen RickBuffer {
        /// The first byte.
        1 ptr: *const u8,
        /// How many.
        1 len: u64,
        /// What `give_back` is called with.
        1 owner: *mut c_void,
        /// Gives the memory back.
        1 give_back: Option<GiveBackFn>,
    }

    /// What one side offers the other. The host's and the plugin's are the
    /// same structure.
    Alone RickPeer {
        /// The structure's size.
        1 size: u32,
        /// The protocol this side speaks.
        1 protocol: u32,
        /// The oldest protocol it can work with.
        1 protocol_min: u32,
        /// Zero.
        1 reserved: u32,
        /// This side's own.
        1 state: *const c_void,
        /// A named call, answered before it returns. Null stands for an
        /// answer without arguments.
        1 call: Option<CallFn>,
        /// A named call answered later through `event`. What is known at
        /// once comes with the answer; after an error no event follows.
        1 start: Option<StartFn>,
        /// Something about a call this side started, or that an object
        /// changed whose handle it holds.
        1 event: Option<EventFn>,
        /// Ends a call the other side started here.
        1 cancel: Option<NumberFn>,
        /// Lets such a call send more items.
        1 credit: Option<CreditFn>,
        /// Gives an object of this side back.
        1 release: Option<NumberFn>,
        /// Runs a function on a pool; the host's only. 0 when it was not
        /// taken, and never will be run.
        1 run: Option<RunFn>,
    }

    /// The answer to a call. The caller frees it once.
    Alone RickAnswer {
        /// The structure's size.
        1 size: u32,
        /// Zero.
        1 reserved: u32,
        /// The arguments, each a [`RickArg`].
        1 args: RickArray,
        /// Why there is no answer; null when there is one.
        1 error: *const RickError,
        /// Frees the answer with all it points to, but no handle or buffer
        /// in it: those are the caller's.
        1 free: Option<FreeFn>,
    }

    /// Why something failed.
    Alone RickError {
        /// The structure's size.
        1 size: u32,
        /// The number of an [`ERROR`](crate::contract::ERROR).
        1 kind: u32,
        /// The number of an [`IO`](crate::contract::IO), for an I/O error.
        1 io: u32,
        /// Zero.
        1 reserved: u32,
        /// What to tell the user.
        1 message: RickBytes,
        /// The extension it comes from, for an error of an extension.
        1 extension: RickBytes,
    }

    /// One argument of a call.
    Element RickArg {
        /// Its key; empty in a list.
        1 key: RickBytes,
        /// Its type, the number of an [`ARG`](crate::contract::ARG).
        1 kind: u32,
        /// [`MARKS`](crate::contract::MARKS).
        1 marks: u32,
        /// The value.
        1 value: RickValue,
    }

    /// An entry of a folder.
    Element RickEntry {
        /// Its identity.
        1 id: RickEntryId,
        /// The name shown, UTF-8.
        1 name: RickBytes,
        /// The path in its provider.
        1 path: RickBytes,
        /// Where a symbolic link leads; may be empty for one that could not
        /// be read.
        1 target: RickBytes,
        /// The media type.
        1 mime: RickBytes,
        /// The size in bytes.
        1 size: u64,
        /// Seconds since 1970, rounded down.
        1 created_secs: i64,
        /// Seconds since 1970, rounded down.
        1 modified_secs: i64,
        /// Seconds since 1970, rounded down.
        1 accessed_secs: i64,
        /// Nanoseconds on top.
        1 created_nanos: u32,
        /// Nanoseconds on top.
        1 modified_nanos: u32,
        /// Nanoseconds on top.
        1 accessed_nanos: u32,
        /// [`ATTRS`](crate::contract::ATTRS).
        1 attrs: u32,
        /// The number of an [`ENTRY_KIND`](crate::contract::ENTRY_KIND).
        1 kind: u32,
        /// Which are given, [`ENTRY_GIVEN`](crate::contract::ENTRY_GIVEN).
        1 given: u32,
    }

    /// What a decorator says of an entry.
    Element RickDecoration {
        /// The entry.
        1 id: RickEntryId,
        /// Its cells, each a [`RickColumnCell`].
        1 cells: RickArray,
        /// The badge's glyph.
        1 badge_glyph: RickBytes,
        /// The badge's colour, `r | g << 8 | b << 16 | a << 24`.
        1 badge_color: u32,
        /// The name's colour.
        1 tint: u32,
        /// Which are given,
        /// [`DECORATION_GIVEN`](crate::contract::DECORATION_GIVEN).
        1 given: u32,
        /// Zero.
        1 reserved: u32,
    }

    /// The content of a column a decorator adds.
    Element RickColumnCell {
        /// The column's id.
        1 column: RickBytes,
        /// Its text.
        1 text: RickBytes,
        /// Its number.
        1 number: i64,
        /// The number of a [`CELL`](crate::contract::CELL).
        1 kind: u32,
        /// Zero.
        1 reserved: u32,
    }

    /// What an action is asked about or run for.
    Alone RickActionCtx {
        /// The structure's size.
        1 size: u32,
        /// The number of an [`INVOCATION`](crate::contract::INVOCATION).
        1 invoked_from: u32,
        /// The pane.
        1 pane: u64,
        /// Its folder.
        1 location: RickLocation,
        /// The other pane's, or none.
        1 other: RickLocation,
        /// The entries selected, each a [`RickEntry`].
        1 selection: RickArray,
    }

    /// Whether an action can run.
    Element RickAvailability {
        /// Why not, for one that is disabled.
        1 reason: RickBytes,
        /// The number of an [`AVAILABILITY`](crate::contract::AVAILABILITY).
        1 state: u32,
        /// Zero.
        1 reserved: u32,
    }

    /// A page drawn.
    Alone RickFrame gives back crate::convert::give_back_frame {
        /// The structure's size.
        1 size: u32,
        /// The number of a [`FRAME`](crate::contract::FRAME).
        1 kind: u32,
        /// Pixels across.
        1 width: u32,
        /// Pixels down.
        1 height: u32,
        /// RGBA, row by row.
        1 pixels: RickBuffer,
        /// The text.
        1 text: RickBytes,
        /// Its syntax; empty for none.
        1 language: RickBytes,
        /// Its coloured runs, each a [`RickTextSpan`].
        1 spans: RickArray,
    }

    /// A coloured run of text.
    Element RickTextSpan {
        /// The first byte.
        1 start: u64,
        /// The byte past the last.
        1 end: u64,
        /// The colour, `r | g << 8 | b << 16 | a << 24`.
        1 color: u32,
        /// [`SPAN_STYLE`](crate::contract::SPAN_STYLE).
        1 style: u32,
    }

    /// The screen of a terminal.
    Alone RickScreen {
        /// The structure's size.
        1 size: u32,
        /// [`SCREEN_FLAGS`](crate::contract::SCREEN_FLAGS).
        1 flags: u32,
        /// Counts its changes; names this state of it.
        1 number: u64,
        /// Lines above it.
        1 scrollback: u64,
        /// `rows` times `cols` cells, each a [`RickTermCell`].
        1 cells: RickArray,
        /// Cells across.
        1 cols: u16,
        /// Cells down.
        1 rows: u16,
        /// The cursor's column.
        1 cursor_col: u16,
        /// The cursor's row.
        1 cursor_row: u16,
        /// The title.
        1 title: RickBytes,
        /// The shell's folder, a path.
        1 cwd: RickBytes,
        /// What the shell ended with.
        1 exit_status: i32,
        /// Zero.
        1 reserved: u32,
    }

    /// One cell of a terminal's screen.
    Element RickTermCell {
        /// The character.
        1 ch: u32,
        /// Its colour: the number of a
        /// [`TERM_COLOR`](crate::contract::TERM_COLOR) `<< 24`, with the
        /// index or `r | g << 8 | b << 16`.
        1 fg: u32,
        /// The colour behind it.
        1 bg: u32,
        /// [`CELL_STYLE`](crate::contract::CELL_STYLE).
        1 style: u32,
    }

    /// How far a job is.
    Alone RickProgress {
        /// The structure's size.
        1 size: u32,
        /// The number of a [`PROGRESS`](crate::contract::PROGRESS).
        1 kind: u32,
        /// What is done.
        1 done: u64,
        /// Of how much.
        1 total: u64,
        /// The message.
        1 message: RickBytes,
        /// Which are given,
        /// [`PROGRESS_GIVEN`](crate::contract::PROGRESS_GIVEN).
        1 given: u32,
        /// Zero.
        1 reserved: u32,
    }

    /// A row of a table.
    Element RickTableRow {
        /// Its cells, each [`RickBytes`] of text.
        2 cells: RickArray,
    }

    /// An entry of an archive.
    Element RickListedEntry {
        /// The name shown.
        2 name: RickBytes,
        /// The path in the archive, UTF-8 with `/` between its parts.
        2 path: RickBytes,
        /// Where a symbolic link leads.
        2 target: RickBytes,
        /// The size in bytes.
        2 size: u64,
        /// The size in the archive.
        2 compressed: u64,
        /// Seconds since 1970, rounded down.
        2 modified_secs: i64,
        /// What comes on top of the seconds.
        2 modified_nanos: u32,
        /// How deep it lies; 0 at the top.
        2 depth: u32,
        /// The number of an [`ENTRY_KIND`](crate::contract::ENTRY_KIND).
        2 kind: u32,
        /// [`LISTED_GIVEN`](crate::contract::LISTED_GIVEN).
        2 given: u32,
    }

    /// A part of a line of a document.
    Element RickInline {
        /// The number of an [`INLINE`](crate::contract::INLINE).
        2 kind: u32,
        /// [`INLINE_STYLE`](crate::contract::INLINE_STYLE), for text.
        2 style: u32,
        /// The text; of a picture what stands for it.
        2 text: RickBytes,
        /// Where a link leads, or a picture comes from, as written.
        2 target: RickBytes,
        /// Which of the document's pictures it is, counted from 1; 0 when
        /// it was not read.
        2 picture: u64,
    }

    /// A block of a document. Its kind says which fields it has.
    Element RickBlock {
        /// The number of a [`BLOCK`](crate::contract::BLOCK).
        2 kind: u32,
        /// Of a heading, 1 to 6.
        2 level: u32,
        /// The first number of a list with numbers.
        2 start: u64,
        /// Code.
        2 text: RickBytes,
        /// Its language; empty for none.
        2 language: RickBytes,
        /// The parts of a heading or a paragraph, or the one picture, each
        /// a [`RickInline`].
        2 inlines: RickArray,
        /// The blocks of a quotation, each a [`RickBlock`].
        2 blocks: RickArray,
        /// The items of a list, each a [`RickArray`] of [`RickBlock`]s.
        2 items: RickArray,
        /// The titles of a table's columns, each a [`RickArray`] of
        /// [`RickInline`]s; empty for a table without them.
        2 header: RickArray,
        /// The rows of a table, each a [`RickArray`] of cells, and those
        /// each a [`RickArray`] of [`RickInline`]s.
        2 rows: RickArray,
    }

    /// A row of a form's preview.
    Element RickPreviewRow {
        /// What is there now.
        2 from: RickBytes,
        /// What it becomes.
        2 to: RickBytes,
        /// Why it cannot.
        2 problem: RickBytes,
        /// [`PREVIEW_ROW`](crate::contract::PREVIEW_ROW).
        2 flags: u32,
        /// Zero.
        2 reserved: u32,
    }

    /// A stretch of two texts that are compared.
    Element RickHunk {
        /// The first line on the left.
        2 left_start: u64,
        /// The line past the last.
        2 left_end: u64,
        /// The first line on the right.
        2 right_start: u64,
        /// The line past the last.
        2 right_end: u64,
        /// The number of a [`HUNK`](crate::contract::HUNK).
        2 kind: u32,
        /// Zero.
        2 reserved: u32,
    }

    /// A name in two folders that are compared.
    Element RickComparedRow {
        /// The name.
        2 name: RickBytes,
        /// The entry on the left, one [`RickComparedSide`] or none.
        2 left: RickArray,
        /// The entry on the right, the same.
        2 right: RickArray,
        /// The number of a [`DIFFERENCE`](crate::contract::DIFFERENCE).
        2 status: u32,
        /// Zero.
        2 reserved: u32,
    }

    /// An entry of one of the two.
    Element RickComparedSide {
        /// Where it is.
        2 location: RickLocation,
        /// The size in bytes.
        2 size: u64,
        /// Seconds since 1970, rounded down.
        2 modified_secs: i64,
        /// Nanoseconds on top.
        2 modified_nanos: u32,
        /// [`COMPARED_GIVEN`](crate::contract::COMPARED_GIVEN).
        2 given: u32,
    }
}

/// The value of a [`RickArg`]; its `kind` says which. The rest is zero.
#[repr(C)]
#[derive(Clone, Copy)]
pub union RickValue {
    /// A whole number, *yes* as 1, or a handle.
    pub uint: u64,
    /// A whole number with a sign.
    pub int: i64,
    /// A floating point number.
    pub float: f64,
    /// Seconds since 1970, rounded down, and nanoseconds on top.
    pub time: [i64; 2],
    /// Text, bytes or a path.
    pub bytes: RickBytes,
    /// A location.
    pub location: RickLocation,
    /// A buffer.
    pub buffer: RickBuffer,
    /// A list, a record, or structures.
    pub array: RickArray,
    /// One structure that begins with its size.
    pub structure: *const c_void,
}

impl RickBytes {
    /// The bytes of `of`, lent for as long as it lives.
    #[must_use]
    pub fn of(of: &[u8]) -> Self {
        Self {
            ptr: of.as_ptr(),
            len: of.len() as u64,
        }
    }

    /// The bytes; `None` for a null pointer with a length, or one no slice
    /// can have.
    ///
    /// # Safety
    ///
    /// The bytes are there and do not change for `'a`.
    #[must_use]
    pub unsafe fn get<'a>(self) -> Option<&'a [u8]> {
        if self.len == 0 {
            return Some(&[]);
        }
        let len = usize::try_from(self.len).ok()?;
        if self.ptr.is_null() || isize::try_from(len).is_err() {
            return None;
        }
        // SAFETY: not null, a length a slice may have, and the caller's
        // word for the rest.
        Some(unsafe { std::slice::from_raw_parts(self.ptr, len) })
    }
}

impl RickArray {
    /// The head of `elements`, lent for as long as they live.
    #[must_use]
    pub fn of<T: Structure>(elements: &[T]) -> Self {
        Self {
            ptr: elements.as_ptr().cast(),
            len: elements.len() as u64,
            stride: size_of::<T>() as u64,
        }
    }

    /// Whether elements of `shape` can be read from it.
    #[must_use]
    pub fn fits(&self, shape: &Shape) -> bool {
        if self.len == 0 {
            return true;
        }
        let whole = self.len.checked_mul(self.stride);
        !self.ptr.is_null()
            && self.stride >= shape.least() as u64
            && whole.is_some_and(|bytes| isize::try_from(bytes).is_ok())
    }

    /// The element at `at`; what the other side's elements do not have is
    /// zero.
    ///
    /// # Safety
    ///
    /// The array [`fits`](Self::fits) the shape of `T`, `at` is less than
    /// its length, and its elements are there.
    #[must_use]
    pub unsafe fn element<T: Structure>(&self, at: u64) -> T {
        let mut element = T::zero();
        // Both fit, since the whole array's size does.
        #[allow(clippy::cast_possible_truncation)]
        let (at, stride) = (at as usize, self.stride as usize);
        // SAFETY: inside the array by the caller's word; as many bytes are
        // copied as both the element and `T` have.
        unsafe {
            std::ptr::copy_nonoverlapping(
                self.ptr.cast::<u8>().add(at * stride),
                (&raw mut element).cast::<u8>(),
                stride.min(size_of::<T>()),
            );
        }
        element
    }
}

/// Reads a structure that begins with its size; what the other side's does
/// not have is zero. `None` for a null pointer and for one smaller than it
/// ever was.
///
/// # Safety
///
/// `ptr` is null or points to a structure of the interface that is handed
/// over [`Alone`](How::Alone), with as many bytes as its size says.
#[must_use]
pub unsafe fn alone<T: Structure>(ptr: *const c_void) -> Option<T> {
    if ptr.is_null() {
        return None;
    }
    // SAFETY: the first field of such a structure is its size.
    let size = unsafe { ptr.cast::<u32>().read_unaligned() } as usize;
    if size < const { T::SHAPE.least() } {
        return None;
    }
    let mut whole = T::zero();
    // SAFETY: as many bytes are copied as both have.
    unsafe {
        std::ptr::copy_nonoverlapping(
            ptr.cast::<u8>(),
            (&raw mut whole).cast::<u8>(),
            size.min(size_of::<T>()),
        );
    }
    Some(whole)
}

/// The size of `T` as its first field says it.
#[must_use]
pub const fn size_field<T: Structure>() -> u32 {
    // No structure comes near 4 GiB.
    #[allow(clippy::cast_possible_truncation)]
    let size = size_of::<T>() as u32;
    size
}

#[cfg(test)]
#[allow(clippy::items_after_statements)]
mod tests {
    use super::*;

    #[test]
    fn no_structure_has_a_gap_without_a_name() {
        for (shape, size, align) in STRUCTURES {
            let mut end = 0;
            for field in shape.fields {
                assert_eq!(field.offset, end, "{}.{}", shape.name, field.name);
                end += field.size;
            }
            assert_eq!(end, *size, "{} has a gap at its end", shape.name);
            assert!(size % align == 0 && *align <= 8, "{}", shape.name);
            let mut since = shape.since();
            for field in shape.fields {
                assert!(field.since >= since, "{}.{}", shape.name, field.name);
                since = field.since;
            }
            let sized = shape.fields[0].name == "size" && shape.fields[0].ty == "u32";
            assert_eq!(sized, shape.how == How::Alone, "{}", shape.name);
        }
        assert_eq!(size_of::<RickValue>(), 32);
    }

    /// A structure as it may look some protocols on.
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Longer {
        now: RickAvailability,
        later: u64,
    }

    #[test]
    fn elements_are_read_across_versions_by_their_distance() {
        let cell = |state| RickAvailability {
            reason: RickBytes::of(b"why"),
            state,
            reserved: 0,
        };
        // Written by a newer side: longer elements.
        let longer = [1, 2, 3].map(|state| Longer {
            now: cell(state),
            later: u64::MAX,
        });
        let array = RickArray {
            ptr: longer.as_ptr().cast(),
            len: 3,
            stride: size_of::<Longer>() as u64,
        };
        assert!(array.fits(&RickAvailability::SHAPE));
        for at in 0..3u32 {
            // SAFETY: the array above, inside its length.
            let read: RickAvailability = unsafe { array.element(at.into()) };
            assert_eq!(read.state, at + 1);
        }

        // Written by an older side: what it did not have reads as zero.
        structures! {
            /// The element of some protocols on.
            Element Newer {
                /// As before.
                1 reason: RickBytes,
                /// As before.
                1 state: u32,
                /// As before.
                1 reserved: u32,
                /// New.
                7 later: u64,
            }
        }
        assert_eq!(STRUCTURES.len(), 1);
        assert_eq!(Newer::SHAPE.least(), size_of::<RickAvailability>());
        assert_eq!(Newer::SHAPE.size_in(7), size_of::<Newer>());
        let older = [cell(1), cell(2)];
        let array = RickArray::of(&older);
        assert!(array.fits(&Newer::SHAPE));
        // SAFETY: as above.
        let read: Newer = unsafe { array.element(1) };
        assert_eq!((read.state, read.later), (2, 0));
    }

    #[test]
    fn arrays_that_cannot_be_right_are_refused() {
        let shape = &RickAvailability::SHAPE;
        let good = RickArray::of(&[RickAvailability::zero(); 2]);
        assert!(good.fits(shape));
        let none = RickArray::zero();
        assert!(none.fits(shape), "null is fine for nothing");
        assert!(!RickArray { len: 1, ..none }.fits(shape), "null");
        assert!(!RickArray { stride: 0, ..good }.fits(shape), "no distance");
        assert!(!RickArray { stride: 23, ..good }.fits(shape), "too close");
        let len = u64::MAX;
        assert!(!RickArray { len, ..good }.fits(shape), "too many");
        let len = 1;
        let ptr = std::ptr::null();
        // SAFETY: null with a length is refused before anything is read.
        assert!(unsafe { RickBytes { ptr, len }.get() }.is_none());
        // SAFETY: no byte is read.
        assert_eq!(unsafe { RickBytes { ptr, len: 0 }.get() }, Some(&[][..]));
    }

    #[test]
    fn a_structure_alone_is_read_by_its_size() {
        let mut error = RickError {
            size: size_field::<RickError>(),
            kind: 5,
            ..RickError::zero()
        };
        let ptr = (&raw const error).cast();
        // SAFETY: a structure with its size.
        let read = unsafe { alone::<RickError>(ptr) };
        assert_eq!(read.map(|e| e.kind), Some(5));

        // One from a newer side is longer; the rest is not looked at.
        #[repr(C)]
        struct Newer(RickError, [u64; 4]);
        error.size += 32;
        let newer = Newer(error, [u64::MAX; 4]);
        // SAFETY: as above.
        let read = unsafe { alone::<RickError>((&raw const newer).cast()) };
        assert_eq!(read.map(|e| e.kind), Some(5));

        // Smaller than it ever was: not one.
        error.size = 8;
        let ptr = (&raw const error).cast();
        // SAFETY: only the size is read.
        assert!(unsafe { alone::<RickError>(ptr) }.is_none());
        // SAFETY: null is looked at first.
        assert!(unsafe { alone::<RickError>(std::ptr::null()) }.is_none());
    }
}
