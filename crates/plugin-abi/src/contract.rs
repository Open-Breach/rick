//! What crosses by name: the enumerations and flags, the records, and the
//! calls with their arguments.
//!
//! These tables are the contract. A side looks a call up here before it
//! answers it, checks what it was handed against the keys, and finds here
//! what the other side can understand by its protocol. How each of them may
//! grow is in `specs/plugin-boundary.md` §6: a line is added with the
//! protocol that brings it, and none is changed or taken away. The
//! committed list (`crates/plugin-abi/protocol.txt`) is made from them.

use crate::raw::{
    RickActionCtx, RickAvailability, RickBlock, RickBytes, RickComparedRow, RickDecoration,
    RickEntry, RickEntryId, RickFrame, RickHunk, RickListedEntry, RickPreviewRow, RickProgress,
    RickScreen, RickTableRow, Shape, Structure as _,
};

/// The protocol this side speaks. It goes up by one with every addition.
pub const PROTOCOL: u32 = 2;

/// The oldest protocol this side still works with.
pub const PROTOCOL_MIN: u32 = 1;

/// The function a plugin library exports, with the generation of the C
/// interface in its name.
pub const ENTRY_POINT: &str = "rick_plugin_entry_v1";

/// The most entries in one batch.
pub const BATCH: usize = 1024;

/// One variant of an [`Enumeration`], or one bit of [`Flags`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Variant {
    /// The name an argument carries.
    pub name: &'static str,
    /// The number a structure carries.
    pub number: u32,
    /// The protocol that brought it.
    pub since: u32,
}

/// What a variant nobody here knows is taken for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unknown {
    /// For this one.
    Reads(&'static str),
    /// For nothing: what carries it is refused as *unsupported*.
    Refused,
    /// For nothing, and passed over: what carries it is not given, or one
    /// less in a list.
    PassedOver,
}

/// A choice of one. As an argument it travels by name, in a structure by
/// number; 0 is never one.
#[derive(Debug)]
pub struct Enumeration {
    /// What it is.
    pub name: &'static str,
    /// The variants.
    pub variants: &'static [Variant],
    /// What an unknown one is read as.
    pub unknown: Unknown,
}

impl Enumeration {
    /// The variant with this name, or what an unknown one is read as.
    #[must_use]
    pub fn named(&self, name: &str) -> Option<&'static Variant> {
        let find = |name: &str| self.variants.iter().find(|v| v.name == name);
        find(name).or_else(|| match self.unknown {
            Unknown::Reads(other) => find(other),
            Unknown::Refused | Unknown::PassedOver => None,
        })
    }

    /// The number of the variant with this number, or of the one an unknown
    /// one is read as. `None` for 0, which stands for nothing.
    #[must_use]
    pub fn numbered(&self, number: u32) -> Option<u32> {
        if number == 0 {
            return None;
        }
        match self.variants.iter().find(|v| v.number == number) {
            Some(known) => Some(known.number),
            None => match self.unknown {
                Unknown::Reads(other) => self.named(other).map(|v| v.number),
                Unknown::Refused | Unknown::PassedOver => None,
            },
        }
    }

    /// The variant `name` as a side with `protocol` understands it: itself,
    /// or what that side would read an unknown one as.
    #[must_use]
    pub fn for_protocol(&self, name: &str, protocol: u32) -> Option<&'static Variant> {
        let variant = self.variants.iter().find(|v| v.name == name)?;
        if variant.since <= protocol {
            return Some(variant);
        }
        match self.unknown {
            Unknown::Reads(other) => self.named(other),
            Unknown::Refused | Unknown::PassedOver => None,
        }
    }
}

/// Any number of yes and no in one number. A bit nobody here knows is left
/// out.
#[derive(Debug)]
pub struct Flags {
    /// What they are.
    pub name: &'static str,
    /// The bits.
    pub bits: &'static [Variant],
}

macro_rules! numbers {
    ($(
        $(#[$meta:meta])*
        $table:ident $module:ident = $name:literal, unknown $unknown:expr, {
            $( $(#[$vmeta:meta])* $since:literal $variant:ident = $number:literal $spelled:literal, )*
        }
    )*) => {
        $(
            $(#[$meta])*
            pub const $table: Enumeration = Enumeration {
                name: $name,
                variants: &[$( Variant { name: $spelled, number: $number, since: $since }, )*],
                unknown: $unknown,
            };
            #[doc = concat!("The numbers of [`", stringify!($table), "`].")]
            pub mod $module {
                $( $(#[$vmeta])* pub const $variant: u32 = $number; )*
            }
        )*
        /// Every enumeration, for the committed list.
        pub const ENUMERATIONS: &[&Enumeration] = &[$( &$table, )*];
    };
}

macro_rules! flags {
    ($(
        $(#[$meta:meta])*
        $table:ident $module:ident = $name:literal {
            $( $(#[$bmeta:meta])* $since:literal $bit:ident = $number:literal $spelled:literal, )*
        }
    )*) => {
        $(
            $(#[$meta])*
            pub const $table: Flags = Flags {
                name: $name,
                bits: &[$( Variant { name: $spelled, number: $number, since: $since }, )*],
            };
            #[doc = concat!("The bits of [`", stringify!($table), "`].")]
            pub mod $module {
                $( $(#[$bmeta])* pub const $bit: u32 = $number; )*
            }
        )*
        /// All flags, for the committed list.
        pub const FLAGS: &[&Flags] = &[$( &$table, )*];
    };
}

numbers! {
    /// The type of an argument.
    ARG arg = "argument", unknown Unknown::Refused, {
        /// Nothing: a value that may be missing, and is.
        1 NOTHING = 1 "nothing",
        /// Yes as 1, no as 0.
        1 BOOL = 2 "bool",
        /// A whole number.
        1 UINT = 3 "uint",
        /// A whole number with a sign.
        1 INT = 4 "int",
        /// A floating point number.
        1 FLOAT = 5 "float",
        /// Text, UTF-8.
        1 TEXT = 6 "text",
        /// Bytes.
        1 BYTES = 7 "bytes",
        /// A path: raw bytes on Unix, WTF-8 on Windows.
        1 PATH = 8 "path",
        /// A point in time.
        1 TIME = 9 "time",
        /// A location.
        1 LOCATION = 10 "location",
        /// An object of the sender, given to the receiver.
        1 HANDLE = 11 "handle",
        /// A buffer, given to the receiver.
        1 BUFFER = 12 "buffer",
        /// One structure that begins with its size.
        1 STRUCTURE = 13 "structure",
        /// An array of structures.
        1 STRUCTURES = 14 "structures",
        /// An array of arguments without keys.
        1 LIST = 15 "list",
        /// An array of arguments.
        1 RECORD = 16 "record",
    }

    /// What an event says. One that is not known is ignored, so no new one
    /// may ever end a call.
    EVENT event = "event", unknown Unknown::Refused, {
        /// An item, or something said later.
        1 ITEM = 1 "item",
        /// How far the call is.
        1 PROGRESS = 2 "progress",
        /// The call ended with its result.
        1 DONE = 3 "done",
        /// The call ended with an error.
        1 FAILED = 4 "failed",
        /// The object changed; the number is the receiver's handle of it.
        1 CHANGED = 5 "changed",
    }

    /// Why something failed.
    ERROR error = "error", unknown Unknown::Reads("io"), {
        /// There is no such thing.
        1 NOT_FOUND = 1 "not-found",
        /// It is not allowed.
        1 PERMISSION_DENIED = 2 "permission-denied",
        /// Somebody ended it.
        1 CANCELLED = 3 "cancelled",
        /// The other side cannot do it.
        1 UNSUPPORTED = 4 "unsupported",
        /// An I/O error; its kind is an [`IO`].
        1 IO = 5 "io",
        /// An error of an extension.
        1 EXTENSION = 6 "extension",
        /// The other side does not know the call.
        1 UNKNOWN_CALL = 7 "unknown-call",
        /// The other side panicked.
        1 PANICKED = 8 "panicked",
        /// What the other side was handed is not what the call takes.
        1 BAD_CALL = 9 "bad-call",
    }

    /// The kind of an I/O error, in Rick's own numbers: Rust has none.
    IO io = "io-error", unknown Unknown::Reads("other"), {
        /// Anything else.
        1 OTHER = 1 "other",
        /// Not found.
        1 NOT_FOUND = 2 "not-found",
        /// Permission denied.
        1 PERMISSION_DENIED = 3 "permission-denied",
        /// Connection refused.
        1 CONNECTION_REFUSED = 4 "connection-refused",
        /// Connection reset.
        1 CONNECTION_RESET = 5 "connection-reset",
        /// Host unreachable.
        1 HOST_UNREACHABLE = 6 "host-unreachable",
        /// Network unreachable.
        1 NETWORK_UNREACHABLE = 7 "network-unreachable",
        /// Connection aborted.
        1 CONNECTION_ABORTED = 8 "connection-aborted",
        /// Not connected.
        1 NOT_CONNECTED = 9 "not-connected",
        /// Address in use.
        1 ADDR_IN_USE = 10 "address-in-use",
        /// Address not available.
        1 ADDR_NOT_AVAILABLE = 11 "address-not-available",
        /// Network down.
        1 NETWORK_DOWN = 12 "network-down",
        /// Broken pipe.
        1 BROKEN_PIPE = 13 "broken-pipe",
        /// Something is there already.
        1 ALREADY_EXISTS = 14 "already-exists",
        /// It would have to wait.
        1 WOULD_BLOCK = 15 "would-block",
        /// Not a folder.
        1 NOT_A_DIRECTORY = 16 "not-a-directory",
        /// A folder.
        1 IS_A_DIRECTORY = 17 "is-a-directory",
        /// The folder is not empty.
        1 DIRECTORY_NOT_EMPTY = 18 "directory-not-empty",
        /// The file system is read-only.
        1 READ_ONLY_FILESYSTEM = 19 "read-only-filesystem",
        /// The network file handle is stale.
        1 STALE_NETWORK_FILE_HANDLE = 20 "stale-network-file-handle",
        /// An argument is not valid.
        1 INVALID_INPUT = 21 "invalid-input",
        /// The data is not valid.
        1 INVALID_DATA = 22 "invalid-data",
        /// It took too long.
        1 TIMED_OUT = 23 "timed-out",
        /// Nothing more could be written.
        1 WRITE_ZERO = 24 "write-zero",
        /// The storage is full.
        1 STORAGE_FULL = 25 "storage-full",
        /// It cannot be searched.
        1 NOT_SEEKABLE = 26 "not-seekable",
        /// The quota is used up.
        1 QUOTA_EXCEEDED = 27 "quota-exceeded",
        /// The file is too large.
        1 FILE_TOO_LARGE = 28 "file-too-large",
        /// The resource is busy.
        1 RESOURCE_BUSY = 29 "resource-busy",
        /// The program is running.
        1 EXECUTABLE_FILE_BUSY = 30 "executable-file-busy",
        /// It would have locked up.
        1 DEADLOCK = 31 "deadlock",
        /// The two places lie on different devices.
        1 CROSSES_DEVICES = 32 "crosses-devices",
        /// Too many links.
        1 TOO_MANY_LINKS = 33 "too-many-links",
        /// The name is not valid.
        1 INVALID_FILENAME = 34 "invalid-filename",
        /// The list of arguments is too long.
        1 ARGUMENT_LIST_TOO_LONG = 35 "argument-list-too-long",
        /// It was interrupted.
        1 INTERRUPTED = 36 "interrupted",
        /// Not supported.
        1 UNSUPPORTED = 37 "unsupported",
        /// The file ended too early.
        1 UNEXPECTED_EOF = 38 "unexpected-eof",
        /// Out of memory.
        1 OUT_OF_MEMORY = 39 "out-of-memory",
    }

    /// A pool of the host.
    POOL pool = "pool", unknown Unknown::Refused, {
        /// For calls that wait.
        1 BLOCKING = 1 "blocking",
        /// For work that keeps a core busy.
        1 COMPUTE = 2 "compute",
    }

    /// What an entry is.
    ENTRY_KIND entry_kind = "entry-kind", unknown Unknown::Reads("other"), {
        /// A file.
        1 FILE = 1 "file",
        /// A folder.
        1 DIR = 2 "dir",
        /// A symbolic link.
        1 SYMLINK = 3 "symlink",
        /// Something else.
        1 OTHER = 4 "other",
    }

    /// The content of a column's cell.
    CELL cell = "cell", unknown Unknown::Reads("text"), {
        /// Text.
        1 TEXT = 1 "text",
        /// A number.
        1 NUMBER = 2 "number",
        /// Not known yet; it is said later.
        1 PENDING = 3 "pending",
    }

    /// How an action was invoked.
    INVOCATION invocation = "invocation", unknown Unknown::Reads("menu"), {
        /// From the context menu.
        1 CONTEXT_MENU = 1 "context-menu",
        /// From the palette.
        1 PALETTE = 2 "palette",
        /// By its shortcut.
        1 SHORTCUT = 3 "shortcut",
        /// From the application menu.
        1 MENU = 4 "menu",
        /// To run a script in its console.
        1 SCRIPT = 5 "script",
    }

    /// Whether an action can run.
    AVAILABILITY availability = "availability", unknown Unknown::Reads("hidden"), {
        /// It is not shown.
        1 HIDDEN = 1 "hidden",
        /// It is shown greyed out.
        1 DISABLED = 2 "disabled",
        /// It can.
        1 ENABLED = 3 "enabled",
    }

    /// What a drawn page is.
    FRAME frame = "frame", unknown Unknown::Refused, {
        /// Pixels.
        1 PIXELS = 1 "pixels",
        /// Text.
        1 TEXT = 2 "text",
    }

    /// A colour of a terminal.
    TERM_COLOR term_color = "term-color", unknown Unknown::Reads("default"), {
        /// The theme's.
        1 DEFAULT = 1 "default",
        /// One of the 256.
        1 INDEXED = 2 "indexed",
        /// Any.
        1 RGB = 3 "rgb",
    }

    /// What progress is counted in.
    PROGRESS progress = "progress", unknown Unknown::Reads("message"), {
        /// Items.
        1 ITEMS = 1 "items",
        /// Bytes.
        1 BYTES = 2 "bytes",
        /// Nothing: it is told in words.
        1 MESSAGE = 3 "message",
    }

    /// The level of a log record.
    LOG log = "log-level", unknown Unknown::Reads("info"), {
        /// Something failed.
        1 ERROR = 1 "error",
        /// Something to look at.
        1 WARN = 2 "warn",
        /// Something to know.
        1 INFO = 3 "info",
        /// For whoever looks for a mistake.
        1 DEBUG = 4 "debug",
        /// Everything.
        1 TRACE = 5 "trace",
    }

    /// The severity of a notification.
    LEVEL level = "level", unknown Unknown::Reads("info"), {
        /// Something to know.
        1 INFO = 1 "info",
        /// Something to look at.
        1 WARNING = 2 "warning",
        /// Something failed.
        1 ERROR = 3 "error",
    }

    /// What a job does.
    JOB job = "job-kind", unknown Unknown::Reads("other"), {
        /// Something else.
        1 OTHER = 1 "other",
        /// It copies.
        1 COPY = 2 "copy",
        /// It moves.
        1 MOVE = 3 "move",
        /// It packs or unpacks.
        1 ARCHIVE = 4 "archive",
        /// It downloads.
        1 DOWNLOAD = 5 "download",
    }

    /// How deep a listing goes. Refused when unknown: one that goes no
    /// deeper than asked would look complete.
    DEPTH depth = "depth", unknown Unknown::Refused, {
        /// The folder itself.
        1 ONE = 1 "one",
        /// Everything below it.
        1 UNLIMITED = 2 "unlimited",
    }

    /// What a search looks at. Refused when unknown: what it found would
    /// look like what was asked for.
    QUERY_KIND query_kind = "query-kind", unknown Unknown::Refused, {
        /// The names.
        2 NAME = 1 "name",
        /// What the files hold.
        2 CONTENT = 2 "content",
        /// Either.
        2 BOTH = 3 "both",
    }

    /// What becomes of an entry that is removed. Refused when unknown: one
    /// is for good.
    REMOVE_MODE remove_mode = "remove-mode", unknown Unknown::Refused, {
        /// It goes to the trash.
        2 TRASH = 1 "trash",
        /// It is gone for good.
        2 PERMANENT = 2 "permanent",
    }

    /// Which kind of link is made.
    LINK_KIND link_kind = "link-kind", unknown Unknown::Refused, {
        /// A symbolic link.
        2 SYMBOLIC = 1 "symbolic",
        /// A hard link.
        2 HARD = 2 "hard",
        /// A junction of NTFS.
        2 JUNCTION = 3 "junction",
        /// A shortcut of Windows.
        2 SHORTCUT = 4 "shortcut",
    }

    /// Whether entries are gone from where they were.
    TRANSFER_MODE transfer_mode = "transfer-mode", unknown Unknown::Refused, {
        /// They are.
        2 MOVE = 1 "move",
        /// They are there twice.
        2 COPY = 2 "copy",
    }

    /// What happened in a folder that is watched. An unknown one is a reason
    /// to list it again.
    FS_CHANGE fs_change = "fs-change", unknown Unknown::Reads("rescan"), {
        /// An entry is new.
        2 CREATED = 1 "created",
        /// An entry is gone.
        2 REMOVED = 2 "removed",
        /// An entry is another now.
        2 MODIFIED = 3 "modified",
        /// An entry has a new name.
        2 RENAMED = 4 "renamed",
        /// Too much to say what: the folder is to be listed again.
        2 RESCAN = 5 "rescan",
    }

    /// How much of a file a previewer reads.
    READS reads = "reads", unknown Unknown::Reads("whole"), {
        /// All of it.
        1 WHOLE = 1 "whole",
        /// The start is enough.
        1 PREFIX = 2 "prefix",
    }

    /// Where an action is shown.
    GROUP group = "group", unknown Unknown::Reads("extension"), {
        /// Among Rick's own.
        1 CORE = 1 "core",
        /// In a submenu of its extension.
        1 EXTENSION = 2 "extension",
    }

    /// What an action led to. Refused when unknown: what was to be shown
    /// would be missing without a word.
    OUTCOME outcome = "outcome", unknown Unknown::Refused, {
        /// Nothing more.
        1 DONE = 1 "done",
        /// A job.
        1 STARTED = 2 "started",
        /// A terminal to show.
        1 CONSOLE = 3 "console",
        /// Something that can be undone.
        2 UNDOABLE = 4 "undoable",
        /// A comparison to show.
        2 COMPARE = 5 "compare",
        /// A form to show once a job has what it asks about.
        2 LATER = 6 "later",
        /// The pane goes to a location.
        2 NAVIGATE = 7 "navigate",
        /// Rows of the pane are selected.
        2 SELECT = 8 "select",
        /// A text to show once it was read.
        2 TEXT = 9 "text",
    }

    /// The part of Rick's own menu an action is shown in.
    MENU_PLACE menu_place = "menu-place", unknown Unknown::PassedOver, {
        /// Beside what makes something in the folder.
        1 FOLDER = 1 "folder",
        /// Beside *Open*.
        1 OPEN = 2 "open",
        /// Beside what changes the entries.
        1 CHANGE = 3 "change",
    }

    /// Something Rick has an action do for it.
    ROLE role = "role", unknown Unknown::PassedOver, {
        /// It renames several entries.
        1 RENAME_SEVERAL = 1 "rename-several",
        /// It opens a console.
        1 CONSOLE = 2 "console",
        /// It runs a program.
        1 RUN = 3 "run",
        /// It takes entries out of the trash.
        1 RESTORE = 4 "restore",
    }

    /// What a plugin's manifest says it adds.
    POINT point = "point", unknown Unknown::PassedOver, {
        /// Providers.
        1 PROVIDER = 1 "provider",
        /// Decorators.
        1 DECORATOR = 2 "decorator",
        /// Actions.
        1 ACTION = 3 "action",
        /// Previewers.
        1 PREVIEWER = 4 "previewer",
        /// Search indexes.
        1 SEARCH_INDEX = 5 "search-index",
    }

    /// Where a plugin runs.
    PLATFORM platform = "platform", unknown Unknown::PassedOver, {
        /// Linux.
        1 LINUX = 1 "linux",
        /// macOS.
        1 MACOS = 2 "macos",
        /// Windows.
        1 WINDOWS = 3 "windows",
    }

    /// A glyph beside a document's facts.
    ICON icon = "icon", unknown Unknown::Reads("info"), {
        /// General.
        1 INFO = 1 "info",
        /// Of a camera.
        1 CAMERA = 2 "camera",
        /// Of version control.
        1 BRANCH = 3 "branch",
        /// Of audio and video.
        1 FILM = 4 "film",
        /// Labels.
        1 TAG = 5 "tag",
        /// Setting out nicely.
        1 PRETTY_PRINT = 6 "pretty-print",
        /// Upper and lower case.
        1 TEXT_CASE = 7 "text-case",
        /// Line numbers.
        1 LINE_NUMBERS = 8 "line-numbers",
        /// Wrapping long lines.
        1 WRAP = 9 "wrap",
        /// Fitting the view.
        1 FIT = 10 "fit",
        /// The size it has.
        1 ACTUAL_SIZE = 11 "actual-size",
        /// The one before.
        1 PREVIOUS = 12 "previous",
        /// The one after.
        1 NEXT = 13 "next",
        /// Turning.
        1 ROTATE = 14 "rotate",
        /// Larger.
        1 ZOOM_IN = 15 "zoom-in",
        /// Smaller.
        1 ZOOM_OUT = 16 "zoom-out",
        /// The finished look rather than the source.
        1 RENDERED = 17 "rendered",
    }

    /// What a control of a document is.
    CONTROL_KIND control_kind = "control-kind", unknown Unknown::PassedOver, {
        /// On or off.
        2 TOGGLE = 1 "toggle",
        /// A gesture over the content that the document takes for itself.
        2 POINTER = 2 "pointer",
        /// Pressed, and no more.
        2 BUTTON = 3 "button",
        /// One of the document's parts, picked from a list.
        2 CHOICE = 4 "choice",
    }

    /// What the pointer does over the content of a document.
    GESTURE gesture = "gesture", unknown Unknown::PassedOver, {
        /// A drag with the primary button.
        2 DRAG = 1 "drag",
        /// The wheel, or a scroll with two fingers.
        2 WHEEL = 2 "wheel",
        /// Two clicks.
        2 DOUBLE_CLICK = 3 "double-click",
    }

    /// What a block of a document is. An unknown one shows the text it has.
    BLOCK block = "block", unknown Unknown::Reads("paragraph"), {
        /// Running text.
        2 PARAGRAPH = 1 "paragraph",
        /// A heading.
        2 HEADING = 2 "heading",
        /// A list with bullets.
        2 LIST = 3 "list",
        /// A list with numbers.
        2 NUMBERED_LIST = 4 "numbered-list",
        /// Preformatted code.
        2 CODE = 5 "code",
        /// A quotation.
        2 QUOTE = 6 "quote",
        /// A table.
        2 TABLE = 7 "table",
        /// A picture on its own.
        2 IMAGE = 8 "image",
        /// A horizontal rule.
        2 RULE = 9 "rule",
    }

    /// What a part of a line is.
    INLINE inline = "inline", unknown Unknown::Reads("text"), {
        /// Text in one style.
        2 TEXT = 1 "text",
        /// A link.
        2 LINK = 2 "link",
        /// A picture.
        2 IMAGE = 3 "image",
        /// A new line.
        2 BREAK = 4 "break",
    }

    /// What a field of a form is, or a setting. An unknown one asks for its
    /// text.
    FIELD_KIND field_kind = "field-kind", unknown Unknown::Reads("text"), {
        /// A line of text.
        2 TEXT = 1 "text",
        /// A whole number.
        2 INTEGER = 2 "integer",
        /// A checkbox.
        2 CHECK = 3 "check",
        /// One of a list.
        2 CHOICE = 4 "choice",
        /// One of a few, side by side.
        2 SEGMENTED = 5 "segmented",
        /// Text that is not shown.
        2 SECRET = 6 "secret",
        /// The path of a folder.
        2 FOLDER = 7 "folder",
        /// The path of a file.
        2 FILE = 8 "file",
        /// The fields that follow belong together.
        2 SECTION = 9 "section",
        /// They do, and can be folded away.
        2 DISCLOSURE = 10 "disclosure",
        /// The place of the preview.
        2 PREVIEW = 11 "preview",
    }

    /// How a stretch of one text relates to that of another.
    HUNK hunk = "hunk", unknown Unknown::Reads("replace"), {
        /// The same lines.
        2 EQUAL = 1 "equal",
        /// Lines on the left only.
        2 DELETE = 2 "delete",
        /// Lines on the right only.
        2 INSERT = 3 "insert",
        /// Other lines.
        2 REPLACE = 4 "replace",
    }

    /// How a name in one folder relates to the same name in another.
    DIFFERENCE difference = "difference", unknown Unknown::Reads("changed"), {
        /// The same.
        2 SAME = 1 "same",
        /// On the right only.
        2 ADDED = 2 "added",
        /// On the left only.
        2 REMOVED = 3 "removed",
        /// On both sides, and not the same.
        2 CHANGED = 4 "changed",
    }

    /// What becomes of an entry whose name is taken. An unknown answer
    /// touches nothing.
    RESOLUTION resolution = "resolution", unknown Unknown::Reads("cancel"), {
        /// It is left out.
        2 SKIP = 1 "skip",
        /// It takes the place of what is there.
        2 OVERWRITE = 2 "overwrite",
        /// It gets another name.
        2 RENAME = 3 "rename",
        /// The job ends.
        2 CANCEL = 4 "cancel",
    }

    /// The section of the side panel a kind of connection is added in.
    CONNECTION_SECTION connection_section = "connection-section", unknown Unknown::PassedOver, {
        /// Hosts reached over a network protocol.
        2 NETWORK = 1 "network",
        /// Accounts of an object store.
        2 CLOUD = 2 "cloud",
    }

    /// How one check of a connection test ended. An unknown one shows its
    /// detail.
    CHECK_OUTCOME check_outcome = "check-outcome", unknown Unknown::Reads("info"), {
        /// It passed.
        2 PASSED = 1 "passed",
        /// It failed.
        2 FAILED = 2 "failed",
        /// It did not pass, and that is no failure.
        2 INFO = 3 "info",
        /// It was not run.
        2 NOT_RUN = 4 "not-run",
    }

    /// What kind of answer a question wants. Refused when unknown: the user
    /// would be asked something else.
    QUESTION_KIND question_kind = "question-kind", unknown Unknown::Refused, {
        /// One of a few options.
        2 CHOICE = 1 "choice",
        /// A secret, typed masked.
        2 SECRET = 2 "secret",
    }
}

flags! {
    /// What the receiver has to do with an argument.
    MARKS marks = "marks" {
        /// Refuse the call when it does not know the argument.
        1 MUST_BE_UNDERSTOOD = 1 "must-be-understood",
        /// Never log it.
        1 SECRET = 2 "secret",
    }

    /// The attributes of an entry.
    ATTRS attrs = "attributes" {
        /// Hidden.
        1 HIDDEN = 1 "hidden",
        /// Of the system.
        1 SYSTEM = 2 "system",
        /// Read-only.
        1 READONLY = 4 "readonly",
        /// It can be executed.
        1 EXECUTABLE = 8 "executable",
    }

    /// What is given of an entry.
    ENTRY_GIVEN entry_given = "entry-given" {
        /// The size.
        1 SIZE = 1 "size",
        /// When it was created.
        1 CREATED = 2 "created",
        /// When it was modified.
        1 MODIFIED = 4 "modified",
        /// When it was accessed.
        1 ACCESSED = 8 "accessed",
        /// The media type.
        1 MIME = 16 "mime",
        /// The link leads nowhere.
        1 BROKEN = 32 "broken",
    }

    /// What is given of a decoration.
    DECORATION_GIVEN decoration_given = "decoration-given" {
        /// The badge.
        1 BADGE = 1 "badge",
        /// The name's colour.
        1 TINT = 2 "tint",
    }

    /// What is given of progress.
    PROGRESS_GIVEN progress_given = "progress-given" {
        /// The total.
        1 TOTAL = 1 "total",
    }

    /// The style of a run of text.
    SPAN_STYLE span_style = "span-style" {
        /// Bold.
        1 BOLD = 1 "bold",
        /// Italic.
        1 ITALIC = 2 "italic",
    }

    /// What holds for a terminal's screen.
    SCREEN_FLAGS screen_flags = "screen-flags" {
        /// The cursor is shown.
        1 CURSOR = 1 "cursor",
        /// The arrow keys send what applications want.
        1 APPLICATION_CURSOR = 2 "application-cursor",
        /// The shell has ended.
        1 EXITED = 4 "exited",
        /// Its folder is known.
        1 CWD = 8 "cwd",
    }

    /// The style of a terminal's cell.
    CELL_STYLE cell_style = "cell-style" {
        /// Bold.
        1 BOLD = 1 "bold",
        /// Faint.
        1 DIM = 2 "dim",
        /// Italic.
        1 ITALIC = 4 "italic",
        /// Underlined.
        1 UNDERLINE = 8 "underline",
        /// Colours swapped.
        1 INVERSE = 16 "inverse",
        /// Struck through.
        1 STRIKE = 32 "strike",
    }

    /// What a provider can do.
    CAPABILITIES capabilities = "capabilities" {
        /// Write.
        1 WRITE = 1 "write",
        /// Move to the trash.
        1 TRASH = 2 "trash",
        /// Rename.
        1 RENAME = 4 "rename",
        /// Make links.
        1 SYMLINK = 8 "symlink",
        /// Share blocks when it copies.
        1 REFLINK = 16 "reflink",
        /// Tell of changes.
        1 WATCH = 32 "watch",
        /// Read from the middle of a file.
        1 SEEK = 64 "seek",
        /// Set permissions.
        1 PERMISSIONS = 128 "permissions",
        /// Move and copy by itself.
        1 NATIVE_TRANSFER = 256 "native-transfer",
        /// Make junctions.
        1 JUNCTION = 512 "junction",
        /// Make shortcuts.
        1 SHORTCUT = 1024 "shortcut",
        /// It is far away.
        1 REMOTE = 2048 "remote",
        /// Create folders.
        1 CREATE_DIR = 4096 "create-dir",
        /// Create files.
        1 CREATE_FILE = 8192 "create-file",
        /// Search below a folder.
        1 SEARCH_SUBTREE = 16384 "search-subtree",
        /// Download.
        1 DOWNLOAD = 32768 "download",
    }

    /// Which fields of an entry of an archive are given.
    LISTED_GIVEN listed_given = "listed-given" {
        /// The size.
        2 SIZE = 1 "size",
        /// The size in the archive.
        2 COMPRESSED = 2 "compressed",
        /// When it was modified.
        2 MODIFIED = 4 "modified",
        /// Its content is encrypted.
        2 ENCRYPTED = 8 "encrypted",
        /// A link that leads nowhere.
        2 BROKEN = 16 "broken",
    }

    /// How text in a document looks.
    INLINE_STYLE inline_style = "inline-style" {
        /// Bold.
        2 BOLD = 1 "bold",
        /// Italic.
        2 ITALIC = 2 "italic",
        /// Code.
        2 CODE = 4 "code",
        /// Struck through.
        2 STRIKETHROUGH = 8 "strikethrough",
    }

    /// What holds for a row of a form's preview.
    PREVIEW_ROW preview_row = "preview-row" {
        /// It has a problem.
        2 PROBLEM = 1 "problem",
        /// The user may decide to pass over it.
        2 OVERRIDABLE = 2 "overridable",
    }

    /// What is given of one side of a comparison.
    COMPARED_GIVEN compared_given = "compared-given" {
        /// It is a folder.
        2 DIR = 1 "dir",
        /// The size.
        2 SIZE = 2 "size",
        /// When it was modified.
        2 MODIFIED = 4 "modified",
    }
}

/// The type of an argument, as far as the contract says it.
#[derive(Debug, Clone, Copy)]
pub enum Type {
    /// Yes or no.
    Bool,
    /// A whole number.
    Uint,
    /// A whole number with a sign.
    Int,
    /// A floating point number.
    Float,
    /// Text.
    Text,
    /// Bytes.
    Bytes,
    /// A path.
    Path,
    /// A point in time.
    Time,
    /// A location.
    Location,
    /// An object, given to the receiver.
    Handle,
    /// A buffer, given to the receiver.
    Buffer,
    /// One of an enumeration, by name.
    Name(&'static Enumeration),
    /// A number of flags.
    Flags(&'static Flags),
    /// One structure that begins with its size.
    Structure(&'static Shape),
    /// An array of structures.
    Structures(&'static Shape),
    /// A list.
    List(&'static Type),
    /// A record.
    Record(&'static Record),
}

/// An argument of a call, or a field of a record.
#[derive(Debug, Clone, Copy)]
pub struct Key {
    /// The key.
    pub name: &'static str,
    /// What it carries.
    pub ty: Type,
    /// Whether it has to be there. One that need not be may also carry
    /// *nothing*, which says that there is none; that it is missing says
    /// only that the sender did not mention it.
    pub needed: bool,
    /// [`MARKS`] it is sent with.
    pub marks: u32,
    /// The protocol that brought it.
    pub since: u32,
}

impl Key {
    /// This key, with the mark that a receiver who does not know it has to
    /// refuse the call.
    #[must_use]
    pub const fn must(mut self) -> Self {
        self.marks |= marks::MUST_BE_UNDERSTOOD;
        self
    }

    /// This key, with the mark that its value is never logged.
    #[must_use]
    pub const fn secret(mut self) -> Self {
        self.marks |= marks::SECRET;
        self
    }

    /// This key, brought by a later protocol than the first.
    #[must_use]
    pub const fn from(mut self, protocol: u32) -> Self {
        self.since = protocol;
        self
    }
}

const fn need(name: &'static str, ty: Type) -> Key {
    Key {
        name,
        ty,
        needed: true,
        marks: 0,
        since: 1,
    }
}

const fn may(name: &'static str, ty: Type) -> Key {
    Key {
        needed: false,
        ..need(name, ty)
    }
}

/// A list of keys with a name of its own.
#[derive(Debug)]
pub struct Record {
    /// What it is.
    pub name: &'static str,
    /// Its fields.
    pub keys: &'static [Key],
}

/// How a call is answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Before it returns, without waiting.
    Immediate,
    /// Before it returns, and that may take long: only from a worker.
    Blocking,
    /// Through events.
    Started,
}

/// A call by name.
#[derive(Debug)]
pub struct Call {
    /// The name.
    pub name: &'static str,
    /// How it is answered.
    pub kind: Kind,
    /// Whether its items wait for credit.
    pub stream: bool,
    /// The protocol that brought it.
    pub since: u32,
    /// What it takes.
    pub takes: &'static [Key],
    /// What it answers at once.
    pub gives: &'static [Key],
    /// What each item carries.
    pub items: &'static [Key],
    /// What it ends with.
    pub ends: &'static [Key],
}

const IMMEDIATE: Call = Call {
    name: "",
    kind: Kind::Immediate,
    stream: false,
    since: 1,
    takes: &[],
    gives: &[],
    items: &[],
    ends: &[],
};
const STARTED: Call = Call {
    kind: Kind::Started,
    ..IMMEDIATE
};

const ENTRIES: Type = Type::Structures(&RickEntry::SHAPE);
const TEXTS: Type = Type::List(&Type::Text);
const LINES: Type = Type::Structures(&RickBytes::SHAPE);
const VALUES: Type = Type::List(&Type::Record(&VALUE));

/// What an action led to. The outcome says which of the others is there.
const OUTCOMES: &[Key] = &[
    need("outcome", Type::Name(&OUTCOME)),
    may("job", Type::Uint),
    may("console", Type::Handle),
    may("undo", Type::Record(&UNDO)).from(2),
    may("compare", Type::Record(&COMPARE)).from(2),
    may("later", Type::Handle).from(2),
    may("navigate", Type::Location).from(2),
    may("select", Type::Record(&SELECT)).from(2),
    may("text", Type::Handle).from(2),
];

/// The same for the rest of an action, which came later.
const OUTCOMES_AGAIN: [Key; OUTCOMES.len()] = {
    let mut keys = [need("", Type::Bool); OUTCOMES.len()];
    let mut at = 0;
    while at < keys.len() {
        keys[at] = OUTCOMES[at].from(2);
        at += 1;
    }
    keys
};

/// The same for a command: either what it `says` on the caller's terminal
/// is there, or an outcome.
const COMMAND_OUTCOMES: [Key; OUTCOMES.len() + 1] = {
    let mut keys = [may("says", Type::Text).from(2); OUTCOMES.len() + 1];
    let mut at = 0;
    while at < OUTCOMES.len() {
        keys[at] = OUTCOMES[at].from(2);
        keys[at].needed = false;
        at += 1;
    }
    keys
};

/// What a *progress* event carries.
pub const PROGRESS_EVENT: &[Key] = &[need("progress", Type::Structure(&RickProgress::SHAPE))];

macro_rules! records {
    ($( $(#[$meta:meta])* $name:ident = $spelled:literal [$($key:expr),* $(,)?]; )*) => {
        $( $(#[$meta])* pub const $name: Record = Record { name: $spelled, keys: &[$($key),*] }; )*
        /// Every record, for the committed list.
        pub const RECORDS: &[&Record] = &[$( &$name, )*];
    };
}

records! {
    /// What an extension declares about itself.
    MANIFEST = "manifest" [
        need("id", Type::Text),
        need("name", Type::Text),
        need("description", Type::Text),
        need("icon", Type::Text),
        need("version", Type::Text),
        need("requires", Type::Flags(&CAPABILITIES)),
        need("points", Type::List(&Type::Name(&POINT))),
        need("platforms", Type::List(&Type::Name(&PLATFORM))),
        need("previews", TEXTS),
        need("markers", TEXTS),
        may("commands", Type::List(&Type::Record(&COMMAND_SPEC))).from(2),
        may("connections", Type::List(&Type::Record(&CONNECTION_KIND))).from(2),
        may("permissions", TEXTS).from(2),
    ];
    /// A subcommand of the command line, with its line in the help.
    COMMAND_SPEC = "command-spec" [
        need("name", Type::Text).from(2),
        need("help", Type::Text).from(2),
    ];
    /// A translation file.
    TRANSLATION = "translation" [
        need("language", Type::Text),
        need("source", Type::Text),
    ];
    /// Any of the things a plugin adds. The one that is there says what it
    /// is; a receiver that knows none of its keys skips it.
    CONTRIBUTION = "contribution" [
        may("previewer", Type::Record(&PREVIEWER)),
        may("action", Type::Record(&ACTION)),
        may("provider", Type::Record(&PROVIDER)),
        may("view", Type::Record(&VIEW)),
        may("decorator", Type::Record(&DECORATOR)),
        may("setting", Type::Record(&FIELD)).from(2),
        may("search_index", Type::Record(&SEARCH_INDEX)).from(2),
        may("command", Type::Record(&COMMAND)).from(2),
        may("connector", Type::Record(&CONNECTOR)).from(2),
    ];
    /// A field of a form, or a setting of the plugin's own for the Settings
    /// screen. Its kind says which of the others it has; `text`, `number`,
    /// `on` and `selected` are what it begins with. The `hint` stands in an
    /// empty text, and under the label of fields that are folded away. The
    /// field is called by the `label`, or by what `label_key` stands for in
    /// the language in use.
    FIELD = "field" [
        need("key", Type::Text).from(2),
        need("kind", Type::Name(&FIELD_KIND)).from(2),
        may("label", Type::Text).from(2),
        may("label_key", Type::Text).from(2),
        may("text", Type::Text).from(2),
        may("hint", Type::Text).from(2),
        may("number", Type::Int).from(2),
        may("min", Type::Int).from(2),
        may("max", Type::Int).from(2),
        may("on", Type::Bool).from(2),
        may("options", TEXTS).from(2),
        may("selected", Type::Uint).from(2),
        may("filters", Type::List(&Type::Record(&FILE_FILTER))).from(2),
        may("title", Type::Text).from(2),
        may("card", Type::Bool).from(2),
        may("counted", Type::Bool).from(2),
        may("mono", Type::Bool).from(2),
        may("required", Type::Bool).from(2),
        may("warning", Type::Text).from(2),
        may("clipboard", Type::Text).from(2),
    ];
    /// The value of a field: the one of the four that is there. What was
    /// typed may be a secret.
    VALUE = "value" [
        need("key", Type::Text).from(2),
        may("text", Type::Text).secret().from(2),
        may("number", Type::Int).from(2),
        may("on", Type::Bool).from(2),
        may("selected", Type::Uint).from(2),
    ];
    /// A dialogue an action asks something with. The `preview` answers
    /// [`FORM_PREVIEW`] for as long as the dialogue is there.
    FORM = "form" [
        need("title", Type::Text).from(2),
        need("ok", Type::Text).from(2),
        need("fields", Type::List(&Type::Record(&FIELD))).from(2),
        may("header", Type::Record(&HEADER)).from(2),
        may("note", Type::Text).from(2),
        may("preview_title", Type::Text).from(2),
        may("preview", Type::Handle).from(2),
    ];
    /// What stands over a form: the `glyph` of an icon, or a `letter` in a
    /// colour made from the `seed`, or an `image`, which is a PNG or an SVG.
    HEADER = "header" [
        may("glyph", Type::Text).from(2),
        may("letter", Type::Text).from(2),
        may("seed", Type::Text).from(2),
        may("image", Type::Bytes).from(2),
        may("svg", Type::Bool).from(2),
        may("title", Type::Text).from(2),
        may("pill", Type::Text).from(2),
        may("subtitle", Type::Text).from(2),
    ];
    /// A step that can be undone, and done again after that.
    UNDO = "undo" [
        need("object", Type::Handle).from(2),
        need("label", Type::Text).from(2),
    ];
    /// A comparison, whose result is asked for with [`COMPARE_RESULT`].
    COMPARE = "compare" [
        need("object", Type::Handle).from(2),
        need("title", Type::Text).from(2),
        need("left", Type::Text).from(2),
        need("right", Type::Text).from(2),
    ];
    /// The rows of the pane an action wants selected, in the place of the
    /// selection or beside it. The object answers [`SELECT_MATCHES`].
    SELECT = "select" [
        need("object", Type::Handle).from(2),
        need("replace", Type::Bool).from(2),
    ];
    /// Two texts line by line; the hunks cover all lines of both.
    TEXT_DIFF = "text-diff" [
        need("left", LINES).from(2),
        need("right", LINES).from(2),
        need("hunks", Type::Structures(&RickHunk::SHAPE)).from(2),
    ];
    /// Two folders name by name.
    FOLDER_DIFF = "folder-diff" [
        need("left", Type::Location).from(2),
        need("right", Type::Location).from(2),
        need("rows", Type::Structures(&RickComparedRow::SHAPE)).from(2),
    ];
    /// One of two entries that want the same name.
    CONFLICT_SIDE = "conflict-side" [
        need("is_dir", Type::Bool).from(2),
        may("size", Type::Uint).from(2),
        may("modified", Type::Time).from(2),
    ];
    /// A previewer.
    PREVIEWER = "previewer" [
        need("object", Type::Handle),
        need("reads", Type::Name(&READS)),
    ];
    /// An action. The plugin's object 0 answers for all of them.
    ACTION = "action" [
        need("id", Type::Text),
        need("label", Type::Text),
        need("group", Type::Name(&GROUP)),
        may("group_label", Type::Text),
        may("group_icon", Type::Text),
        need("icon", Type::Text),
        may("menu_place", Type::Name(&MENU_PLACE)),
        need("app_menu", Type::Bool),
        may("role", Type::Name(&ROLE)),
        may("shortcut", Type::Text),
    ];
    /// A provider.
    PROVIDER = "provider" [
        need("object", Type::Handle),
        need("id", Type::Text),
    ];
    /// A view: a provider behind a name of Rick's own.
    VIEW = "view" [
        need("object", Type::Handle),
        need("id", Type::Text),
        need("name", Type::Text),
    ];
    /// A decorator. It says *changed* when it applies elsewhere, is
    /// invalidated by something else or has another panel than before.
    /// `timelines` says that it knows earlier states of folders, and
    /// `without_entries` that it is handed none to decorate.
    DECORATOR = "decorator" [
        need("object", Type::Handle),
        need("id", Type::Text),
        need("columns", Type::List(&Type::Record(&COLUMN))),
        may("timelines", Type::Bool).from(2),
        may("without_entries", Type::Bool).from(2),
    ];
    /// A section of the info panel.
    PANEL = "panel" [
        need("title", Type::Text).from(2),
        need("rows", Type::List(&Type::Record(&ROW))).from(2),
    ];
    /// An earlier state of a folder, which lies at `at`.
    TIME_POINT = "time-point" [
        need("time", Type::Time).from(2),
        need("label", Type::Text).from(2),
        need("source", Type::Text).from(2),
        need("at", Type::Location).from(2),
    ];
    /// A search index: of the whole machine, or of what lies `under` a
    /// location, which every query's root must lie in. It says *changed* when
    /// its availability did.
    SEARCH_INDEX = "search-index" [
        need("object", Type::Handle).from(2),
        need("id", Type::Text).from(2),
        may("under", Type::Location).from(2),
    ];
    /// What runs a subcommand of the command line, one of those the
    /// manifest declares.
    COMMAND = "command" [
        need("object", Type::Handle).from(2),
        need("name", Type::Text).from(2),
    ];
    /// A volume that is mounted. What is `free` is missing where the system
    /// does not say; `app_image` is the mount of a running AppImage.
    VOLUME = "volume" [
        need("mount_point", Type::Path).from(2),
        may("free", Type::Uint).from(2),
        need("app_image", Type::Bool).from(2),
    ];
    /// A column a decorator adds.
    COLUMN = "column" [
        need("id", Type::Text),
        need("label", Type::Text),
    ];
    /// An argument of a translated text: its name, and one of the two.
    TEXT_ARGUMENT = "text-argument" [
        need("name", Type::Text),
        may("text", Type::Text),
        may("number", Type::Float),
    ];
    /// Rows behind one badge of a document.
    SECTION = "section" [
        need("id", Type::Text),
        need("title", Type::Text),
        need("icon", Type::Name(&ICON)),
        need("rows", Type::List(&Type::Record(&ROW))),
    ];
    /// One such row.
    ROW = "row" [
        need("name", Type::Text),
        need("value", Type::Text),
    ];
    /// What a document says of itself. What is missing is as it was;
    /// *nothing* says that there is none now.
    FACTS = "facts" [
        may("pages", Type::Uint),
        may("text", TEXTS),
        may("sections", Type::List(&Type::Record(&SECTION))),
        may("status", TEXTS),
        may("controls", Type::List(&Type::Record(&CONTROL))).from(2),
        may("content", Type::Record(&CONTENT)).from(2),
        may("playback", Type::Handle).from(2),
    ];
    /// A control of a document in the pane's toolbar. One of a kind the
    /// receiver does not know is left out. The `label` of a choice is the key
    /// of its text, and of its `names` the `current` one is shown; it is
    /// picked with [`DOCUMENT_CHOOSE`].
    CONTROL = "control" [
        need("id", Type::Text).from(2),
        may("kind", Type::Name(&CONTROL_KIND)).from(2),
        need("label", Type::Text).from(2),
        may("icon", Type::Name(&ICON)).from(2),
        may("on", Type::Bool).from(2),
        may("gesture", Type::Name(&GESTURE)).from(2),
        may("enabled", Type::Bool).from(2),
        may("names", TEXTS).from(2),
        may("current", Type::Uint).from(2),
    ];
    /// What the pane lays out itself. The one that is there says what it
    /// is; for one the receiver does not know it shows the text that is
    /// drawn.
    CONTENT = "content" [
        may("listing", Type::Record(&LISTING)).from(2),
        may("grid", Type::Record(&GRID)).from(2),
        may("document", Type::Record(&DOCUMENT)).from(2),
        may("missing_library", Type::Record(&MISSING_LIBRARY)).from(2),
    ];
    /// What an archive holds.
    LISTING = "listing" [
        need("entries", Type::Structures(&RickListedEntry::SHAPE)).from(2),
        need("stats", Type::Text).from(2),
        need("truncated", Type::Bool).from(2),
    ];
    /// A table, whose rows are asked for with [`GRID_CELLS`].
    GRID = "grid" [
        need("object", Type::Handle).from(2),
        need("header", TEXTS).from(2),
        need("rows", Type::Uint).from(2),
    ];
    /// Text with headings, lists and pictures.
    DOCUMENT = "document" [
        need("blocks", Type::Structures(&RickBlock::SHAPE)).from(2),
        need("pictures", Type::List(&Type::Buffer)).from(2),
    ];
    /// A library the previewer needs and did not find.
    MISSING_LIBRARY = "missing-library" [
        need("name", Type::Text).from(2),
        need("install", Type::Text).from(2),
        need("extension", Type::Text).from(2),
        need("setting", Type::Text).from(2),
        need("filters", Type::List(&Type::Record(&FILE_FILTER))).from(2),
        need("detail", Type::Text).from(2),
    ];
    /// The files a dialogue offers.
    FILE_FILTER = "file-filter" [
        need("name", Type::Text).from(2),
        need("extensions", TEXTS).from(2),
    ];
    /// A kind of connection the plugin adds to *Connect…*. One for a section
    /// the receiver does not know is left out.
    CONNECTION_KIND = "connection-kind" [
        need("provider", Type::Text).from(2),
        may("section", Type::Name(&CONNECTION_SECTION)).from(2),
        need("title", Type::Text).from(2),
    ];
    /// How the connections of a provider are made and kept. It says
    /// *changed* when one of them was opened or closed.
    CONNECTOR = "connector" [
        need("object", Type::Handle).from(2),
        need("provider", Type::Text).from(2),
    ];
    /// A connection as Rick keeps it: its name and the texts of its fields.
    /// The secrets are in the keychain ([`DESKTOP_GET_SECRET`]).
    CONNECTION = "connection" [
        need("name", Type::Text).from(2),
        need("settings", VALUES).from(2),
    ];
    /// One check of a connection test.
    CHECK = "check" [
        need("label", Type::Text).from(2),
        need("outcome", Type::Name(&CHECK_OUTCOME)).from(2),
        may("detail", Type::Text).from(2),
    ];
    /// Something in the trash: where it was, and where it lies now.
    TRASHED_ITEM = "trashed-item" [
        need("original", Type::Path).from(2),
        need("trashed", Type::Path).from(2),
        need("deleted_at", Type::Time).from(2),
    ];
}

macro_rules! calls {
    ($( $(#[$meta:meta])* $name:ident = $call:expr; )*) => {
        $( $(#[$meta])* pub const $name: Call = $call; )*
        /// Every call, for the committed list.
        pub const CALLS: &[&Call] = &[$( &$name, )*];
    };
}

calls! {
    // What the host answers about itself: its object 0.

    /// A log record of the plugin.
    HOST_LOG = Call {
        name: "host.log",
        takes: &[
            need("level", Type::Name(&LOG)),
            need("target", Type::Text),
            need("message", Type::Text),
        ],
        ..IMMEDIATE
    };
    /// A text in the language in use.
    HOST_TRANSLATE = Call {
        name: "host.translate",
        takes: &[
            need("key", Type::Text),
            may("args", Type::List(&Type::Record(&TEXT_ARGUMENT))),
        ],
        gives: &[need("text", Type::Text)],
        ..IMMEDIATE
    };

    /// Adds a translation file of the plugin while it registers, so that a
    /// text of it is there for whatever the plugin starts then. What it
    /// registers has the same files.
    HOST_TEXTS = Call {
        name: "host.texts",
        since: 2,
        takes: &[need("language", Type::Text).from(2), need("source", Type::Text).from(2)],
        ..IMMEDIATE
    };
    /// Says that the plugin needs the user's attention, and why; without a
    /// reason it does not any more.
    HOST_ATTENTION = Call {
        name: "host.attention",
        takes: &[need("extension", Type::Text), may("reason", Type::Text)],
        ..IMMEDIATE
    };

    // The settings, which the host lends when the plugin registers.

    /// The value of a setting, as a [`VALUE`] has it; none for one nobody
    /// declared.
    SETTINGS_GET = Call {
        name: "settings.get",
        since: 2,
        takes: &[need("extension", Type::Text).from(2), need("key", Type::Text).from(2)],
        gives: &[
            may("text", Type::Text).from(2),
            may("number", Type::Int).from(2),
            may("on", Type::Bool).from(2),
            may("selected", Type::Uint).from(2),
        ],
        ..IMMEDIATE
    };
    /// Stores one of the same and writes the extension's file.
    SETTINGS_SET = Call {
        name: "settings.set",
        kind: Kind::Blocking,
        since: 2,
        takes: &[
            need("extension", Type::Text).from(2),
            need("key", Type::Text).from(2),
            may("text", Type::Text).from(2),
            may("number", Type::Int).from(2),
            may("on", Type::Bool).from(2),
            may("selected", Type::Uint).from(2),
        ],
        ..IMMEDIATE
    };

    // The user's desktop, which the host lends when the plugin registers.

    /// Opens the user's terminal in a folder, with a command when one is
    /// given: the program and its arguments.
    DESKTOP_OPEN_TERMINAL = Call {
        name: "desktop.open_terminal",
        since: 2,
        takes: &[need("dir", Type::Path).from(2), may("command", TEXTS).from(2)],
        ..IMMEDIATE
    };
    /// The secret under a key of the keychain; none when there is none. The
    /// one of a connection's field is under `provider/connection/field`.
    DESKTOP_GET_SECRET = Call {
        name: "desktop.get_secret",
        kind: Kind::Blocking,
        since: 2,
        takes: &[need("key", Type::Text).from(2)],
        gives: &[may("secret", Type::Text).secret().from(2)],
        ..IMMEDIATE
    };
    /// Stores one there.
    DESKTOP_STORE_SECRET = Call {
        name: "desktop.store_secret",
        kind: Kind::Blocking,
        since: 2,
        takes: &[
            need("key", Type::Text).from(2),
            need("secret", Type::Text).secret().from(2),
        ],
        ..IMMEDIATE
    };

    // The questions, which the host lends when the plugin registers.

    /// Asks the user, where no action runs that could: `options` belong to a
    /// choice, `default` is the one the Enter key picks, and `remember` offers
    /// to keep a secret, beginning with yes or no. A `warning` is to be read
    /// twice. It ends with the `choice`, or with the `secret` and whether to
    /// `remember` it, or with none of them when the user dismissed it.
    PROMPTS_ASK = Call {
        name: "prompts.ask",
        since: 2,
        takes: &[
            need("title", Type::Text).from(2),
            need("text", Type::Text).from(2),
            need("kind", Type::Name(&QUESTION_KIND)).must().from(2),
            may("options", TEXTS).from(2),
            may("default", Type::Uint).from(2),
            may("remember", Type::Bool).from(2),
            may("warning", Type::Bool).from(2),
        ],
        ends: &[
            may("choice", Type::Uint).from(2),
            may("secret", Type::Text).secret().from(2),
            may("remember", Type::Bool).from(2),
        ],
        ..STARTED
    };

    /// The mounted volumes.
    DESKTOP_VOLUMES = Call {
        name: "desktop.volumes",
        kind: Kind::Blocking,
        since: 2,
        gives: &[need("volumes", Type::List(&Type::Record(&VOLUME))).from(2)],
        ..IMMEDIATE
    };
    /// Starts a program with its arguments in a folder, detached from Rick.
    DESKTOP_RUN_DETACHED = Call {
        name: "desktop.run_detached",
        since: 2,
        takes: &[
            need("program", Type::Path).from(2),
            need("args", Type::List(&Type::Path)).from(2),
            need("dir", Type::Path).from(2),
        ],
        ..IMMEDIATE
    };
    /// Runs a program with its arguments as the administrator, through the
    /// system's own prompt, and answers what it wrote once it has ended;
    /// without a code when it did not end by itself.
    DESKTOP_RUN_ELEVATED = Call {
        name: "desktop.run_elevated",
        kind: Kind::Blocking,
        since: 2,
        takes: &[
            need("program", Type::Path).from(2),
            need("args", Type::List(&Type::Path)).from(2),
        ],
        gives: &[
            may("code", Type::Int).from(2),
            need("stdout", Type::Bytes).from(2),
            need("stderr", Type::Bytes).from(2),
        ],
        ..IMMEDIATE
    };
    /// The text on the clipboard; none when it holds something else. The
    /// program that owns it may take its time.
    DESKTOP_CLIPBOARD_TEXT = Call {
        name: "desktop.clipboard_text",
        kind: Kind::Blocking,
        since: 2,
        gives: &[may("text", Type::Text).secret().from(2)],
        ..IMMEDIATE
    };
    /// Moves an entry of this machine to the trash.
    DESKTOP_TRASH = Call {
        name: "desktop.trash",
        kind: Kind::Blocking,
        since: 2,
        takes: &[need("path", Type::Path).from(2)],
        gives: &[need("item", Type::Record(&TRASHED_ITEM)).from(2)],
        ..IMMEDIATE
    };
    /// What is in the trash and can be put back.
    DESKTOP_LIST_TRASH = Call {
        name: "desktop.list_trash",
        kind: Kind::Blocking,
        since: 2,
        gives: &[need("items", Type::List(&Type::Record(&TRASHED_ITEM))).from(2)],
        ..IMMEDIATE
    };
    /// Puts something from the trash back where it was. What is there now
    /// is not replaced.
    DESKTOP_RESTORE_TRASHED = Call {
        name: "desktop.restore_trashed",
        kind: Kind::Blocking,
        since: 2,
        takes: &[need("item", Type::Record(&TRASHED_ITEM)).from(2)],
        ..IMMEDIATE
    };
    /// Deletes something in the trash for good.
    DESKTOP_DELETE_TRASHED = Call {
        name: "desktop.delete_trashed",
        kind: Kind::Blocking,
        since: 2,
        takes: &[need("item", Type::Record(&TRASHED_ITEM)).from(2)],
        ..IMMEDIATE
    };
    /// Deletes everything in the trash for good.
    DESKTOP_EMPTY_TRASH = Call {
        name: "desktop.empty_trash",
        kind: Kind::Blocking,
        since: 2,
        ..IMMEDIATE
    };

    // A list of jobs, which the host lends with an action or a listing.

    /// Enters a job in the list and gives its id. The list starts
    /// [`JOB_RUN`] on it next.
    JOBS_START = Call {
        name: "jobs.start",
        takes: &[
            need("title", Type::Text),
            need("kind", Type::Name(&JOB)),
            need("pausable", Type::Bool),
            need("job", Type::Handle),
        ],
        gives: &[need("id", Type::Uint)],
        ..IMMEDIATE
    };

    // The user interface, while an action runs, on the thread it runs on.

    /// Shows a notification.
    UI_NOTIFY = Call {
        name: "ui.notify",
        takes: &[need("level", Type::Name(&LEVEL)), need("text", Type::Text)],
        ..IMMEDIATE
    };
    /// Shows a text.
    UI_SHOW = Call {
        name: "ui.show",
        takes: &[need("title", Type::Text), need("text", Type::Text)],
        ..IMMEDIATE
    };
    /// Asks a yes or no question. *No* may also mean that the action is run
    /// again with the answer.
    UI_CONFIRM = Call {
        name: "ui.confirm",
        takes: &[need("title", Type::Text), need("text", Type::Text)],
        gives: &[need("yes", Type::Bool)],
        ..IMMEDIATE
    };
    /// Asks for a line of text; the same holds for no answer.
    UI_PROMPT = Call {
        name: "ui.prompt",
        takes: &[need("title", Type::Text), need("text", Type::Text)],
        gives: &[may("text", Type::Text)],
        ..IMMEDIATE
    };
    /// Asks with a form; the same holds for no answer.
    UI_FORM = Call {
        name: "ui.form",
        since: 2,
        takes: &[need("form", Type::Record(&FORM)).from(2)],
        gives: &[may("values", VALUES).from(2)],
        ..IMMEDIATE
    };

    // What a form asks the plugin while it is shown.

    /// The rows of its preview for what is typed so far.
    FORM_PREVIEW = Call {
        name: "form.preview",
        since: 2,
        takes: &[need("values", VALUES).from(2)],
        gives: &[need("rows", Type::Structures(&RickPreviewRow::SHAPE)).from(2)],
        ..IMMEDIATE
    };

    // A provider, of either side.

    /// What it can do with a location.
    PROVIDER_CAPABILITIES = Call {
        name: "provider.capabilities",
        takes: &[need("at", Type::Location)],
        gives: &[need("capabilities", Type::Flags(&CAPABILITIES))],
        ..IMMEDIATE
    };
    /// Why it cannot do something there.
    PROVIDER_REASON = Call {
        name: "provider.reason",
        takes: &[
            need("at", Type::Location),
            need("capability", Type::Flags(&CAPABILITIES)),
        ],
        gives: &[may("text", Type::Text)],
        ..IMMEDIATE
    };
    /// Where the location lies on this machine.
    PROVIDER_LOCAL_PATH = Call {
        name: "provider.local_path",
        takes: &[need("at", Type::Location)],
        gives: &[may("path", Type::Path)],
        ..IMMEDIATE
    };
    /// How previews treat the location.
    PROVIDER_SOURCE = Call {
        name: "provider.source",
        takes: &[need("at", Type::Location)],
        gives: &[may("preview_cap", Type::Uint), need("preview_always", Type::Bool)],
        ..IMMEDIATE
    };
    /// Lists a folder.
    PROVIDER_LIST = Call {
        name: "provider.list",
        stream: true,
        takes: &[
            need("at", Type::Location),
            need("hidden", Type::Bool).must(),
            need("system", Type::Bool).must(),
            need("depth", Type::Name(&DEPTH)).must(),
        ],
        items: &[need("entries", ENTRIES)],
        ..STARTED
    };
    /// Looks one entry up.
    PROVIDER_STAT = Call {
        name: "provider.stat",
        takes: &[need("at", Type::Location)],
        ends: &[need("entry", ENTRIES)],
        ..STARTED
    };
    /// Opens a file for reading.
    PROVIDER_OPEN_READ = Call {
        name: "provider.open_read",
        takes: &[need("at", Type::Location), need("offset", Type::Uint).must()],
        ends: &[need("reader", Type::Handle)],
        ..STARTED
    };
    /// Reads on; no bytes at the end of the file.
    READER_READ = Call {
        name: "reader.read",
        takes: &[need("max", Type::Uint)],
        ends: &[need("bytes", Type::Buffer)],
        ..STARTED
    };

    // What changes something at a provider.

    /// What is wrong with the name of a folder that would be made at a
    /// location; nothing when it can be made.
    PROVIDER_NAME_PROBLEM = Call {
        name: "provider.name_problem",
        since: 2,
        takes: &[need("at", Type::Location).from(2)],
        gives: &[may("text", Type::Text).from(2)],
        ..IMMEDIATE
    };
    /// Opens a file for writing, from its start. The `writer` has made the
    /// file once [`WRITER_FINISH`] has ended; one that is given back before
    /// gives it up, and nothing is left of it.
    PROVIDER_OPEN_WRITE = Call {
        name: "provider.open_write",
        since: 2,
        takes: &[
            need("at", Type::Location).from(2),
            need("overwrite", Type::Bool).must().from(2),
        ],
        ends: &[need("writer", Type::Handle).from(2)],
        ..STARTED
    };
    /// Writes all of these bytes after the ones before. It ends when there
    /// is room for more. After an error, and after a write that was
    /// cancelled, nothing more can be written and nothing finished.
    WRITER_WRITE = Call {
        name: "writer.write",
        since: 2,
        takes: &[need("bytes", Type::Buffer).from(2)],
        ..STARTED
    };
    /// Brings what was written so far to where it goes.
    WRITER_FLUSH = Call {
        name: "writer.flush",
        since: 2,
        ..STARTED
    };
    /// Finishes the file. How this ends is whether the file is there.
    WRITER_FINISH = Call {
        name: "writer.finish",
        since: 2,
        ..STARTED
    };
    /// Makes a folder.
    PROVIDER_CREATE_DIR = Call {
        name: "provider.create_dir",
        since: 2,
        takes: &[need("at", Type::Location).from(2)],
        ends: &[need("entry", ENTRIES).from(2)],
        ..STARTED
    };
    /// Gives an entry another name or place. Nothing is replaced.
    PROVIDER_RENAME = Call {
        name: "provider.rename",
        since: 2,
        takes: &[need("from", Type::Location).from(2), need("to", Type::Location).from(2)],
        ends: &[need("entry", ENTRIES).from(2)],
        ..STARTED
    };
    /// Removes an entry.
    PROVIDER_REMOVE = Call {
        name: "provider.remove",
        since: 2,
        takes: &[
            need("at", Type::Location).from(2),
            need("mode", Type::Name(&REMOVE_MODE)).must().from(2),
        ],
        ..STARTED
    };
    /// Makes a link at a location that leads to `target`.
    PROVIDER_LINK = Call {
        name: "provider.link",
        since: 2,
        takes: &[
            need("target", Type::Location).from(2),
            need("at", Type::Location).from(2),
            need("kind", Type::Name(&LINK_KIND)).must().from(2),
        ],
        ends: &[need("entry", ENTRIES).from(2)],
        ..STARTED
    };
    /// Copies a file within the provider and says how far it is. It cleans
    /// up after itself when it is cancelled, and ends then.
    PROVIDER_COPY = Call {
        name: "provider.copy",
        since: 2,
        takes: &[
            need("from", Type::Location).from(2),
            need("to", Type::Location).from(2),
            need("overwrite", Type::Bool).must().from(2),
        ],
        ..STARTED
    };
    /// Brings entries into the folder `to` on the provider's side, as
    /// [`PROVIDER_COPY`] does one. *Unsupported* before anything was done
    /// means that Rick is to do it itself.
    PROVIDER_TRANSFER = Call {
        name: "provider.transfer",
        since: 2,
        takes: &[
            need("items", Type::List(&Type::Location)).from(2),
            need("to", Type::Location).from(2),
            need("mode", Type::Name(&TRANSFER_MODE)).must().from(2),
        ],
        ..STARTED
    };
    /// Says what happens in a folder, until it is cancelled. What happens
    /// while no item may be sent is not kept: one *rescan* stands for all
    /// of it. An `entry` is as it is now, `id` the one that is gone or had
    /// the old name.
    PROVIDER_WATCH = Call {
        name: "provider.watch",
        since: 2,
        stream: true,
        takes: &[need("at", Type::Location).from(2)],
        items: &[
            need("change", Type::Name(&FS_CHANGE)).from(2),
            may("id", Type::Structures(&RickEntryId::SHAPE)).from(2),
            may("entry", ENTRIES).from(2),
        ],
        ..STARTED
    };

    // What the plugin answers about itself: its object 0.

    /// Registers the plugin. Asked once, before anything else.
    PLUGIN_REGISTER = Call {
        name: "plugin.register",
        takes: &[
            need("log", Type::Name(&LOG)),
            may("config_dir", Type::Path).from(2),
            may("home_dir", Type::Path).from(2),
            may("settings", Type::Handle).from(2),
            may("desktop", Type::Handle).from(2),
            may("prompts", Type::Handle).from(2),
        ],
        gives: &[
            need("manifest", Type::Record(&MANIFEST)),
            need("contributions", Type::List(&Type::Record(&CONTRIBUTION))),
            need("translations", Type::List(&Type::Record(&TRANSLATION))),
        ],
        ..IMMEDIATE
    };

    // A previewer and its documents.

    /// How well it handles a file.
    PREVIEWER_SCORE = Call {
        name: "previewer.score",
        takes: &[need("entry", ENTRIES), need("sniff", Type::Bytes)],
        gives: &[need("score", Type::Uint)],
        ..IMMEDIATE
    };
    /// Opens a file.
    PREVIEWER_OPEN = Call {
        name: "previewer.open",
        takes: &[need("at", Type::Location), need("provider", Type::Handle)],
        ends: &[
            need("document", Type::Handle),
            need("facts", Type::Record(&FACTS)),
        ],
        ..STARTED
    };
    /// Draws a page.
    DOCUMENT_RENDER = Call {
        name: "document.render",
        kind: Kind::Blocking,
        takes: &[
            need("page", Type::Uint),
            need("width", Type::Uint),
            need("height", Type::Uint),
            need("scale", Type::Float),
            need("dark", Type::Bool),
        ],
        gives: &[
            need("frame", Type::Structure(&RickFrame::SHAPE)),
            need("facts", Type::Record(&FACTS)),
        ],
        ..IMMEDIATE
    };
    /// Sets a control: a toggle to `on`, a drag or the wheel by what it
    /// moved in points, `x` rightwards and `y` downwards. With none of them
    /// it was pressed.
    DOCUMENT_SET_CONTROL = Call {
        name: "document.set_control",
        since: 2,
        takes: &[
            need("id", Type::Text).from(2),
            may("on", Type::Bool).from(2),
            may("x", Type::Float).from(2),
            may("y", Type::Float).from(2),
        ],
        gives: &[need("facts", Type::Record(&FACTS)).from(2)],
        ..IMMEDIATE
    };
    /// Asks for what changed with a call that failed: a page that cannot be
    /// drawn may be described none the less.
    DOCUMENT_FACTS = Call {
        name: "document.facts",
        since: 2,
        gives: &[need("facts", Type::Record(&FACTS)).from(2)],
        ..IMMEDIATE
    };
    /// The preview was cancelled after it had opened. What the document reads
    /// or draws, now or later, ends as it does with a cancelled opening. May
    /// come while a page is drawn.
    DOCUMENT_CANCEL = Call {
        name: "document.cancel",
        since: 2,
        ..IMMEDIATE
    };
    /// Shows another part of the document: the one at `index` of the `names`
    /// of the choice `id`. Reading it may take long; a call that is cancelled
    /// or fails leaves the document on the part it had.
    DOCUMENT_CHOOSE = Call {
        name: "document.choose",
        since: 2,
        takes: &[need("id", Type::Text).from(2), need("index", Type::Uint).from(2)],
        ends: &[need("facts", Type::Record(&FACTS)).from(2)],
        ..STARTED
    };
    /// Draws its picture for the Icons view, in a square of this size. A side
    /// that does not know this draws the first page.
    DOCUMENT_THUMBNAIL = Call {
        name: "document.thumbnail",
        kind: Kind::Blocking,
        since: 2,
        takes: &[
            need("width", Type::Uint).from(2),
            need("height", Type::Uint).from(2),
            need("scale", Type::Float).from(2),
            need("dark", Type::Bool).from(2),
        ],
        gives: &[
            need("frame", Type::Structure(&RickFrame::SHAPE)).from(2),
            need("facts", Type::Record(&FACTS)).from(2),
        ],
        ..IMMEDIATE
    };
    /// The rows of a table from `start` to before `end`.
    GRID_CELLS = Call {
        name: "grid.cells",
        since: 2,
        takes: &[need("start", Type::Uint).from(2), need("end", Type::Uint).from(2)],
        gives: &[need("rows", Type::Structures(&RickTableRow::SHAPE)).from(2)],
        ..IMMEDIATE
    };
    // The playback of a document, which may be used while a frame is drawn.

    /// Where it stands: the position and the length, where it is known, in
    /// nanoseconds, the volume from 0 to 1 and the speed as a factor.
    PLAYBACK_STATE = Call {
        name: "playback.state",
        since: 2,
        gives: &[
            need("playing", Type::Bool).from(2),
            need("position", Type::Uint).from(2),
            may("duration", Type::Uint).from(2),
            need("volume", Type::Float).from(2),
            need("speed", Type::Float).from(2),
            need("looping", Type::Bool).from(2),
        ],
        ..IMMEDIATE
    };
    /// Changes what is given: plays or pauses, goes to a position, sets the
    /// volume, the speed and whether it starts over at the end.
    PLAYBACK_SET = Call {
        name: "playback.set",
        since: 2,
        takes: &[
            may("playing", Type::Bool).from(2),
            may("position", Type::Uint).from(2),
            may("volume", Type::Float).from(2),
            may("speed", Type::Float).from(2),
            may("looping", Type::Bool).from(2),
        ],
        ..IMMEDIATE
    };
    /// Pauses and goes on by one frame.
    PLAYBACK_STEP = Call {
        name: "playback.step",
        since: 2,
        ..IMMEDIATE
    };

    // The actions: its object 0 again, so one question covers all.

    /// Whether each of them applies.
    ACTIONS_AVAILABILITY = Call {
        name: "actions.availability",
        takes: &[
            need("context", Type::Structure(&RickActionCtx::SHAPE)),
            need("actions", TEXTS),
        ],
        gives: &[need("answers", Type::Structures(&RickAvailability::SHAPE))],
        ..IMMEDIATE
    };
    /// Runs one.
    ACTIONS_RUN = Call {
        name: "actions.run",
        takes: &[
            need("context", Type::Structure(&RickActionCtx::SHAPE)),
            need("action", Type::Text),
            need("jobs", Type::Handle),
            need("ui", Type::Handle),
        ],
        gives: OUTCOMES,
        ..IMMEDIATE
    };

    // A command.

    /// Runs it, like an action: with what was typed after its name, in the
    /// folder it was typed in, for the pane that has the focus and shows
    /// `location`. An error is for the caller's terminal, too.
    COMMAND_RUN = Call {
        name: "command.run",
        since: 2,
        takes: &[
            need("args", TEXTS).from(2),
            need("cwd", Type::Path).from(2),
            need("pane", Type::Uint).from(2),
            need("location", Type::Location).from(2),
            need("jobs", Type::Handle).from(2),
            need("ui", Type::Handle).from(2),
        ],
        gives: &COMMAND_OUTCOMES,
        ..IMMEDIATE
    };

    // What an action may lead to.

    /// Takes the step back, in a job.
    UNDO_UNDO = Call {
        name: "undo.undo",
        since: 2,
        takes: &[need("jobs", Type::Handle).from(2)],
        ..IMMEDIATE
    };
    /// Does it again.
    UNDO_REDO = Call {
        name: "undo.redo",
        since: 2,
        takes: &[need("jobs", Type::Handle).from(2)],
        ..IMMEDIATE
    };
    /// What a comparison found, once it is there: one of the first three, or
    /// why there is none.
    COMPARE_RESULT = Call {
        name: "compare.result",
        since: 2,
        ends: &[
            may("text", Type::Record(&TEXT_DIFF)).from(2),
            may("folders", Type::Record(&FOLDER_DIFF)).from(2),
            may("identical", Type::Bool).from(2),
            may("error", Type::Text).from(2),
        ],
        ..STARTED
    };
    /// The form an action asks with later, once it is there, and the rest of
    /// the action, whose object answers [`REST_RUN`]. Without them the job
    /// that was to bring them has ended.
    LATER_FORM = Call {
        name: "later.form",
        since: 2,
        ends: &[
            may("form", Type::Record(&FORM)).from(2),
            may("label", Type::Text).from(2),
            may("rest", Type::Handle).from(2),
        ],
        ..STARTED
    };
    /// The text an action shows later, once it was read. Without one there
    /// is nothing to show.
    LATER_TEXT = Call {
        name: "later.text",
        since: 2,
        ends: &[may("title", Type::Text).from(2), may("text", Type::Text).from(2)],
        ..STARTED
    };
    /// Runs the rest of an action, once, with the values of its form; with
    /// none when the user closed it.
    REST_RUN = Call {
        name: "rest.run",
        since: 2,
        takes: &[may("values", VALUES).from(2)],
        gives: &OUTCOMES_AGAIN,
        ..IMMEDIATE
    };

    /// Whether an action wants this row of the pane selected.
    SELECT_MATCHES = Call {
        name: "select.matches",
        since: 2,
        takes: &[need("entry", ENTRIES).from(2)],
        gives: &[need("yes", Type::Bool).from(2)],
        ..IMMEDIATE
    };

    // A job of the plugin in a list of the host.

    /// Follows the job to its end; ending the call cancels the job. Its
    /// items are questions about a name that is taken: `source` wants the
    /// name of `target`, `proposed` is free, it is the question number
    /// `position` of `of` where the job counted them, and `remaining` may
    /// follow. The job waits for a [`JOB_ANSWER`] to each.
    JOB_RUN = Call {
        name: "job.run",
        items: &[
            may("question", Type::Uint).from(2),
            may("source", Type::Location).from(2),
            may("target", Type::Location).from(2),
            may("existing", Type::Record(&CONFLICT_SIDE)).from(2),
            may("incoming", Type::Record(&CONFLICT_SIDE)).from(2),
            may("proposed", Type::Text).from(2),
            may("position", Type::Uint).from(2),
            may("of", Type::Uint).from(2),
            may("remaining", Type::Uint).from(2),
        ],
        ..STARTED
    };
    /// Answers a question of the job; `name` is the new one.
    JOB_ANSWER = Call {
        name: "job.answer",
        since: 2,
        takes: &[
            need("question", Type::Uint).from(2),
            need("resolution", Type::Name(&RESOLUTION)).from(2),
            may("name", Type::Text).from(2),
            need("all", Type::Bool).from(2),
        ],
        ..IMMEDIATE
    };
    /// Pauses or resumes it.
    JOB_PAUSE = Call {
        name: "job.pause",
        takes: &[need("paused", Type::Bool)],
        ..IMMEDIATE
    };

    // A decorator.

    /// Whether it decorates a location.
    DECORATOR_APPLIES_TO = Call {
        name: "decorator.applies_to",
        takes: &[need("at", Type::Location)],
        gives: &[need("yes", Type::Bool)],
        ..IMMEDIATE
    };
    /// Decorates entries: what it knows at once, and the rest as items.
    DECORATOR_DECORATE = Call {
        name: "decorator.decorate",
        takes: &[
            need("at", Type::Location),
            need("entries", ENTRIES),
            need("jobs", Type::Handle),
        ],
        gives: &[need("decorations", Type::Structures(&RickDecoration::SHAPE))],
        items: &[need("decorations", Type::Structures(&RickDecoration::SHAPE))],
        ..STARTED
    };
    /// Forgets what it knows of a location.
    DECORATOR_INVALIDATE = Call {
        name: "decorator.invalidate",
        takes: &[need("at", Type::Location)],
        ..IMMEDIATE
    };
    /// Whose changes make its answers old.
    DECORATOR_INVALIDATED_BY = Call {
        name: "decorator.invalidated_by",
        takes: &[need("at", Type::Location)],
        gives: &[need("locations", Type::List(&Type::Location))],
        ..IMMEDIATE
    };
    /// Its section of the info panel for an entry, if it has one. The answer
    /// may be kept until the decorator says *changed* or is told to forget
    /// something.
    DECORATOR_PANEL = Call {
        name: "decorator.panel",
        since: 2,
        takes: &[need("entry", ENTRIES).from(2)],
        gives: &[may("panel", Type::Record(&PANEL)).from(2)],
        ..IMMEDIATE
    };
    /// The earlier states of a folder it knows, and in `live` where the
    /// folder is today; without it there are none.
    DECORATOR_TIMELINE = Call {
        name: "decorator.timeline",
        kind: Kind::Blocking,
        since: 2,
        takes: &[need("at", Type::Location).from(2)],
        gives: &[
            may("live", Type::Location).from(2),
            may("points", Type::List(&Type::Record(&TIME_POINT))).from(2),
        ],
        ..IMMEDIATE
    };

    // A search index. It says *changed* when its availability did.

    /// Whether it can be asked: one answer.
    SEARCH_AVAILABILITY = Call {
        name: "search.availability",
        since: 2,
        gives: &[need("availability", Type::Structures(&RickAvailability::SHAPE)).from(2)],
        ..IMMEDIATE
    };
    /// Looks for `text`, below `root` where one is given. All that follows
    /// `kind` narrows what is found, and each must hold: every one of the
    /// `extensions`, without the dot; no fewer bytes than `min_size` and no
    /// more than `max_size`; modified after and before a time; nothing
    /// hidden and nothing in a hidden folder; no entry with a name in
    /// `skip_names` and nothing below one. The `snippets` are the text around
    /// what was found in each of the entries, empty where there is none; they
    /// are left out when no entry has one.
    SEARCH_QUERY = Call {
        name: "search.query",
        since: 2,
        stream: true,
        takes: &[
            need("text", Type::Text).from(2),
            may("root", Type::Location).must().from(2),
            need("kind", Type::Name(&QUERY_KIND)).must().from(2),
            may("extensions", TEXTS).must().from(2),
            may("min_size", Type::Uint).must().from(2),
            may("max_size", Type::Uint).must().from(2),
            may("modified_after", Type::Time).must().from(2),
            may("modified_before", Type::Time).must().from(2),
            may("no_hidden", Type::Bool).must().from(2),
            may("skip_names", TEXTS).must().from(2),
        ],
        items: &[need("entries", ENTRIES).from(2), may("snippets", TEXTS).from(2)],
        ..STARTED
    };

    // A connector. It says *changed* when a connection was opened or closed.

    /// The fields of its dialogue, as they are now. `title` is a key of the
    /// plugin's texts.
    CONNECTOR_SCHEMA = Call {
        name: "connector.schema",
        since: 2,
        gives: &[
            need("title", Type::Text).from(2),
            need("fields", Type::List(&Type::Record(&FIELD))).from(2),
        ],
        ..IMMEDIATE
    };
    /// Hands it the connections as they are kept, all of them each time.
    CONNECTOR_UPDATE = Call {
        name: "connector.update",
        since: 2,
        takes: &[need("connections", Type::List(&Type::Record(&CONNECTION))).from(2)],
        ..IMMEDIATE
    };
    /// Opens or verifies a connection.
    CONNECTOR_CONNECT = Call {
        name: "connector.connect",
        since: 2,
        takes: &[need("name", Type::Text).from(2)],
        ..STARTED
    };
    /// Closes one.
    CONNECTOR_DISCONNECT = Call {
        name: "connector.disconnect",
        since: 2,
        takes: &[need("name", Type::Text).from(2)],
        ..IMMEDIATE
    };
    /// Whether one is open.
    CONNECTOR_IS_CONNECTED = Call {
        name: "connector.is_connected",
        since: 2,
        takes: &[need("name", Type::Text).from(2)],
        gives: &[need("yes", Type::Bool).from(2)],
        ..IMMEDIATE
    };
    /// What the dialogue does after an edit, for the texts of its fields as
    /// they stand, those `edited` by hand and the one just `changed`. The
    /// input is `settled` when it is whole. No secret is among them. The
    /// answer has texts by field: to `fill` in where nothing was typed, to
    /// `rewrite` what was, and `notes` to show beside a field.
    CONNECTOR_REACT = Call {
        name: "connector.react",
        since: 2,
        takes: &[
            need("values", VALUES).from(2),
            need("edited", TEXTS).from(2),
            may("changed", Type::Text).from(2),
            need("settled", Type::Bool).from(2),
        ],
        gives: &[
            may("fill", VALUES).from(2),
            may("rewrite", VALUES).from(2),
            may("notes", VALUES).from(2),
        ],
        ..IMMEDIATE
    };
    /// What its test checks; nothing when it has none.
    CONNECTOR_CHECKS = Call {
        name: "connector.checks",
        since: 2,
        gives: &[need("labels", TEXTS).from(2)],
        ..IMMEDIATE
    };
    /// Tests what is typed, the secrets included, before it is saved. With
    /// the `name` of a connection that is there, a secret that is not given
    /// stands for the one in the keychain. A cancelled one ends soon, with
    /// what it has found.
    CONNECTOR_TEST = Call {
        name: "connector.test",
        since: 2,
        takes: &[may("name", Type::Text).from(2), need("values", VALUES).from(2)],
        ends: &[
            need("checks", Type::List(&Type::Record(&CHECK))).from(2),
            need("good", Type::Bool).from(2),
        ],
        ..STARTED
    };

    // A terminal. It says *changed* when its screen did.

    /// Its screen, `back` lines up; none when it is still the one with the
    /// number `last`.
    CONSOLE_SCREEN = Call {
        name: "console.screen",
        takes: &[need("back", Type::Uint), may("last", Type::Uint)],
        gives: &[may("screen", Type::Structure(&RickScreen::SHAPE))],
        ..IMMEDIATE
    };
    /// Types.
    CONSOLE_WRITE = Call {
        name: "console.write",
        takes: &[need("bytes", Type::Bytes)],
        ..IMMEDIATE
    };
    /// Sets its size.
    CONSOLE_RESIZE = Call {
        name: "console.resize",
        takes: &[need("cols", Type::Uint), need("rows", Type::Uint)],
        ..IMMEDIATE
    };
    /// Whether a program other than the shell has it right now; nothing
    /// when it cannot tell. No change of the screen goes with that.
    CONSOLE_FOREGROUND = Call {
        name: "console.foreground",
        gives: &[may("busy", Type::Bool)],
        ..IMMEDIATE
    };
}

/// The call with this name.
#[must_use]
pub fn call(name: &[u8]) -> Option<&'static Call> {
    static BY_NAME: std::sync::LazyLock<std::collections::HashMap<&[u8], &Call>> =
        std::sync::LazyLock::new(|| CALLS.iter().map(|c| (c.name.as_bytes(), *c)).collect());
    BY_NAME.get(name).copied()
}
