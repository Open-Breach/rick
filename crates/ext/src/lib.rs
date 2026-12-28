//! The extension API: everything an extension sees, and nothing else.
//!
//! Rick is a small kernel with five extension points. Each is a trait in this
//! crate, small enough for one screen, that returns data or jobs and never
//! draws:
//!
//! | Point | Trait | Answers |
//! | --- | --- | --- |
//! | Provider | [`Provider`] | where files come from |
//! | Decorator | [`Decorator`] | status on entries or a directory |
//! | Action | [`Action`] | a function for a selection or location |
//! | Previewer | [`Previewer`] | rendering a file type |
//! | `SearchIndex` | [`SearchIndex`] | querying a file search index |
//!
//! A packaged feature implements [`Extension`]: a [`Manifest`] and a
//! `register` method that contributes to any of the five points through the
//! [`Registry`]. Built-ins register exactly like plugins, which carry a copy
//! of this crate and reach Rick through the crates `plugin-sdk` and
//! `plugins-native` (specs/plugin-boundary.md). [`API_VERSION`] counts the
//! changes of the contract. The registry is also the extension context: it lends the
//! host's services ([`Host`], [`Registry::host`]) to an extension while it
//! registers, and takes a provider for a virtual location,
//! `rick://<name>`, through [`Registry::view`]. A provider reached over a
//! network registers a [`Connector`] beside itself ([`Registry::connector`]):
//! the fields of its *Add connection…* dialogue and the calls behind
//! *Connect*, *Disconnect* and *Remove* on its rows in the side panel
//! ([`connection`]).
//!
//! Every string an extension shows the user goes through [`t!`] with a
//! Fluent key ([`i18n`]): the extension bundles its translation files and
//! hands them to [`Registry::translations`], and a label the registry keeps
//! (a setting's, a connection field's) is a [`Text`] key read live. A setting,
//! a connection's field and a field of a form are described alike, by a
//! [`Field`] ([`field`]).
//!
//! Each module's documentation carries a worked example of its extension
//! point; [`registry`] shows how one extension contributes to two of them,
//! [`cli`] how a plugin adds a subcommand to the `rick` command line. How a
//! library becomes a plugin is in the documentation of `plugin-sdk`.
//!
//! Async trait methods use [`macro@async_trait`] so the traits stay usable as
//! `dyn` objects (`Arc<dyn Provider>`), which native `async fn` in traits
//! does not allow yet; streamed results are [`BoxStream`]s.

#![forbid(unsafe_code)]
// The spec fixes these names (`ActionCtx`, `SearchHit`, `PreviewDoc`, …) and
// the module split mirrors the five extension points.
#![allow(clippy::module_name_repetitions)]

pub mod action;
pub mod attention;
mod buffer;
pub mod cli;
pub mod connection;
pub mod decorator;
pub mod field;
pub mod form;
pub mod hash;
pub mod host;
pub mod i18n;
pub mod permission;
pub mod preview;
pub mod provider;
pub mod registry;
pub mod said;
pub mod search;
pub mod terminal;
pub mod view;

pub use action::{
    Action, ActionCtx, ActionGroup, ActionId, ActionOutcome, ActionRole, Availability,
    Continuation, FormLater, FormLaterSender, FormLaterState, Invocation, Key, Level, MenuPlace,
    Modifiers, PaneId, Selector, Shortcut, ShortcutParseError, TextLater, TextLaterSender,
    Together, UiHost, UndoCommand, availabilities,
};
pub use async_trait::async_trait;
pub use buffer::Buffer;
pub use cli::{CliCommand, CliCtx, CliOutcome, CommandSpec};
pub use connection::{
    CHECK_TIMEOUT, CheckOutcome, Connection, ConnectionCheck, ConnectionForm, ConnectionReaction,
    ConnectionSchema, ConnectionSection, ConnectionSpec, ConnectionTest, ConnectionTestForm,
    Connector, secret_key,
};
pub use decorator::{
    Badge, CellValue, Color, ColumnDef, ColumnId, DecorateCtx, Decoration, Decorator, PanelSection,
    TimePoint, Timeline,
};
pub use field::{Field, FieldKind, Label, Value};
pub use form::{ANYWAY, Form, Header, HeaderIcon, Preview, PreviewRow, Values};
pub use futures::stream::BoxStream;
pub use hash::{Algorithm, Digests, Hashes};
pub use host::{DialogFilter, ElevatedOutput, Host, TrashedItem};
pub use i18n::Text;
pub use preview::{
    Block, Content, ControlId, ControlValue, Document, FALLBACK_SCORE, Frame, Gesture, Grid, Icon,
    Image, InfoSection, Inline, Listing, ListingEntry, MissingLibrary, PreviewControl, PreviewDoc,
    Previewer, Reads, RenderRequest, Style, TextBlock, TextLayer, TextSpan, TextureId, Transport,
    blocking, read_bytes,
};
pub use provider::{
    Capabilities, ChangeStream, CopyOptions, Depth, EntryStream, FsChange, LinkKind, ListOptions,
    Provider, ReadHandle, RemoveMode, SourceProperties, TransferMode, WriteHandle, WriteOptions,
};
pub use registry::{
    API_VERSION, CONTRIBUTION_KINDS, Extension, Manifest, Platforms, Points, Registry,
    SettingsSchema, SettingsStore,
};
pub use runtime::{Conflicts, JobCtx, JobKind, JobRunner, JobTitle, ProgressSink, Prompts};
pub use said::{said, said_io};
pub use search::{Filter, Query, QueryKind, SearchHit, SearchIndex, SearchScope};
pub use semver::Version;
pub use view::{
    Cell, CellStyle, Compare, Console, ConsoleWaker, Diff, FolderDiff, FolderRow, Hunk, HunkKind,
    RowStatus, Screen, Side, TermColor, TextDiff, View,
};

/// The job system, re-exported so an extension depends on `ext`, `types`
/// and, for plain system calls, `sys` only: an extension that calls into a
/// synchronous library does so through `runtime::blocking`, which uses Rick's
/// threads in a plugin too.
pub use runtime;
