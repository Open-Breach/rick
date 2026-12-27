//! The Action extension point: a command the user can invoke.
//!
//! An action has an id, a label, a group that decides where it appears
//! (core menus or an extension's submenu), an icon, an optional place in the
//! context menu, role ([`ActionRole`]) and default shortcut, an availability
//! check against the current selection, and `run`. All but the last two can be read before the
//! extension's code is loaded: `plugin.toml` lists them. `run` is
//! called on the app thread and must return quickly: anything long is spawned
//! as a job through the [`JobRunner`] it receives, and it reports
//! [`ActionOutcome::Started`] with the job's id. An action whose form needs
//! what a job reads first (an archive's contents) returns
//! [`ActionOutcome::Later`] with a [`FormLater`]: the job fills it with the
//! [`Form`] and a [`Continuation`] when it is done, the application shows the
//! form through [`UiHost::form_later`] and runs the continuation with the
//! values. One that shows a text it has to read first (a log) returns
//! [`ActionOutcome::Text`] in the same way.
//!
//! # Worked example
//!
//! An action that counts the selected entries and tells the user.
//!
//! ```
//! use ext::{
//!     Action, ActionCtx, ActionGroup, ActionId, ActionOutcome, Availability, Form, Invocation,
//!     Key, Level, Modifiers, PaneId, Shortcut, Text, UiHost, Values, t,
//! };
//! use runtime::JobRunner;
//! use std::sync::Mutex;
//! use types::{Error, Location, ProviderId};
//!
//! struct CountSelection;
//!
//! impl Action for CountSelection {
//!     fn id(&self) -> ActionId {
//!         ActionId("demo.count")
//!     }
//!
//!     fn label(&self) -> Text {
//!         Text("count-selection")
//!     }
//!
//!     fn group(&self) -> ActionGroup {
//!         // The submenu's label, a key like the action's, and its icon.
//!         ActionGroup::Extension { label: Text("demo-menu"), icon: "STAR" }
//!     }
//!
//!     fn icon(&self) -> &'static str {
//!         "FILES"
//!     }
//!
//!     fn default_shortcut(&self) -> Option<Shortcut> {
//!         Some(Shortcut { modifiers: Modifiers::MOD | Modifiers::SHIFT, key: Key::Char('c') })
//!     }
//!
//!     fn availability(&self, ctx: &ActionCtx) -> Availability {
//!         if ctx.selection.is_empty() {
//!             Availability::Disabled(t!("select-something-first"))
//!         } else {
//!             Availability::Enabled
//!         }
//!     }
//!
//!     fn run(&self, ctx: ActionCtx, _jobs: &JobRunner, ui: &dyn UiHost) -> Result<ActionOutcome, Error> {
//!         ui.notify(Level::Info, &format!("{} entries selected", ctx.selection.len()));
//!         Ok(ActionOutcome::Done)
//!     }
//! }
//!
//! /// A host that records what the action said.
//! #[derive(Default)]
//! struct Recorder(Mutex<Vec<String>>);
//!
//! impl UiHost for Recorder {
//!     fn notify(&self, _level: Level, text: &str) {
//!         self.0.lock().unwrap().push(text.to_owned());
//!     }
//!     fn confirm(&self, _title: &str, _text: &str) -> bool {
//!         true
//!     }
//!     fn prompt(&self, _title: &str, default: &str) -> Option<String> {
//!         Some(default.to_owned())
//!     }
//!     fn show(&self, title: &str, _text: &str) {
//!         self.0.lock().unwrap().push(title.to_owned());
//!     }
//!     fn form(&self, form: Form) -> Option<Values> {
//!         Some(form.defaults())
//!     }
//! }
//!
//! let ctx = ActionCtx {
//!     pane: PaneId(1),
//!     location: Location::new(ProviderId("local"), "/"),
//!     selection: Vec::new(),
//!     invoked_from: Invocation::Palette,
//!     other: None,
//! };
//! assert!(matches!(CountSelection.availability(&ctx), Availability::Disabled(_)));
//!
//! let host = Recorder::default();
//! let outcome = CountSelection.run(ctx, &JobRunner::new(), &host).unwrap();
//! assert!(matches!(outcome, ActionOutcome::Done));
//! assert_eq!(host.0.lock().unwrap()[0], "0 entries selected");
//! ```

use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};

use runtime::{JobRunner, oneshot};
use types::{Entry, Error, JobId, Location};

use crate::form::{Form, Values};
use crate::hash::Hashes;
use crate::i18n::Text;
use crate::view::View;

/// Identity of a pane in a window; `app` assigns them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PaneId(pub u64);

/// Identity of an action: `"core.copy"`, `"git.commit"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ActionId(pub &'static str);

/// Where an action appears.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ActionGroup {
    /// The core menus and the top of the context menu, where the action's
    /// [`MenuPlace`] says.
    Core,
    /// A submenu of its own in the extensions' part of the context menu and
    /// of the application menu. In the context menu a group with one entry
    /// to show is that entry and no submenu.
    Extension {
        /// What the submenu reads: a Fluent key, read live. The key is also
        /// what the group is known by. Actions with the same one share the
        /// submenu, and the submenus stand in the order of their keys, so
        /// they keep their places when the language changes.
        label: Text,
        /// The submenu's icon, by its name in the Phosphor set as
        /// [`Manifest::icon`](crate::Manifest::icon) takes it; empty for
        /// none, which is the puzzle piece in the application menu.
        icon: &'static str,
    },
}

/// The places among Rick's own entries of the context menu that an action
/// of [`ActionGroup::Core`] can ask for. Actions that ask for the same one
/// stand there in the order they were registered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MenuPlace {
    /// It opens the folder in something else, as a console does: with the
    /// ways to open an entry, after *Open containing folder*, and on the
    /// empty area before *Open in system file manager*.
    Folder,
    /// It opens the selection in a view of Rick's own, as a comparison does:
    /// with the ways to open an entry, before *Open in system file manager*.
    /// Not on the empty area.
    Open,
    /// It changes the selection, as a bulk rename does: after *Rename*. Not
    /// on the empty area.
    Change,
}

impl MenuPlace {
    /// The place's name, as `plugin.toml` spells it: `folder`, `open` or
    /// `change`.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Folder => "folder",
            Self::Open => "open",
            Self::Change => "change",
        }
    }

    /// The place with this [`name`](Self::name); `None` for one this Rick
    /// does not know.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        [Self::Folder, Self::Open, Self::Change]
            .into_iter()
            .find(|place| place.name() == name)
    }
}

/// Something Rick does itself, or not at all, unless an action says that it
/// is the one for it ([`Action::role`]). Where several say so the one
/// registered first is taken, and of those for [`Run`](Self::Run) the first
/// that is `Enabled` for the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ActionRole {
    /// It renames a selection of several entries: what *Rename* runs then.
    RenameSeveral,
    /// It opens a console in the folder it is run in: where an executable
    /// script the user chose to run is started. The script is the selection
    /// and [`Invocation::Script`] says so. A view with a console the action
    /// returns is handed the line that starts the script; an action that
    /// opens a console elsewhere starts the script there itself.
    Console,
    /// It starts a program: what Enter and a double-click do on a local file
    /// it is `Enabled` for, before Rick looks at the file itself. Rick asks
    /// first where the file goes by the name of a document.
    Run,
    /// It puts trashed items back: what Enter and a double-click do in the
    /// Trash, where nothing opens.
    Restore,
}

impl ActionRole {
    /// The role's name, as `plugin.toml` spells it: `rename-several`,
    /// `console`, `run` or `restore`.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::RenameSeveral => "rename-several",
            Self::Console => "console",
            Self::Run => "run",
            Self::Restore => "restore",
        }
    }

    /// The role with this [`name`](Self::name); `None` for one this Rick
    /// does not know.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        [Self::RenameSeveral, Self::Console, Self::Run, Self::Restore]
            .into_iter()
            .find(|role| role.name() == name)
    }
}

/// Whether an action can run for the current context.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Availability {
    /// Not shown at all.
    Hidden,
    /// Shown greyed out, with the reason as tooltip, in the language in
    /// use.
    Disabled(String),
    /// Ready to run.
    Enabled,
}

/// How the user invoked an action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Invocation {
    /// From the right-click menu.
    ContextMenu,
    /// From the command palette.
    Palette,
    /// From its keyboard shortcut.
    Shortcut,
    /// From the application menu.
    Menu,
    /// By Rick, to run the executable script that is selected, as the user
    /// chose: only for an action with the role [`ActionRole::Console`].
    Script,
}

/// What an action sees when asked whether it can run, and when it runs.
#[derive(Debug, Clone)]
pub struct ActionCtx {
    /// The pane the action was invoked in.
    pub pane: PaneId,
    /// The pane's current location.
    pub location: Location,
    /// The selected entries, possibly empty.
    pub selection: Vec<Entry>,
    /// How the user got here.
    pub invoked_from: Invocation,
    /// The location of the other explorer pane of the window, when there is
    /// one: what Compare puts beside the pane's own folder.
    pub other: Option<Location>,
}

/// What `run` produced.
pub enum ActionOutcome {
    /// Finished synchronously.
    Done,
    /// A job was spawned; the UI follows it by id.
    Started(JobId),
    /// Finished, and can be undone.
    Undoable(Box<dyn UndoCommand>),
    /// Change the pane's selection: the application applies the selector
    /// to the pane's rows.
    Select(Selector),
    /// Open this in a tab of its own, next to the pane's active tab.
    View(View),
    /// Show the Hash dialogue on this slot, which the job the action
    /// spawned fills; the UI polls it.
    Hashes(Arc<Hashes>),
    /// Take the pane to this location, as a click on a side-panel row
    /// does: what an action that opens a view of its own returns (the
    /// installer's Installed Apps).
    Navigate(Location),
    /// A job of the action is reading what its form needs; the form and
    /// the rest of the action arrive through the receiver when the job is
    /// done. The application shows the form through
    /// [`UiHost::form_later`] and runs the [`Continuation`] with the values.
    /// Nothing arrives when the job fails or is cancelled.
    Later(FormLater),
    /// A text the action is reading in the background; the application shows
    /// it as [`UiHost::show`] does when it arrives, and an error as it
    /// shows one of [`run`](Action::run).
    Text(TextLater),
}

impl fmt::Debug for ActionOutcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Done => f.write_str("Done"),
            Self::Started(id) => f.debug_tuple("Started").field(id).finish(),
            Self::Undoable(cmd) => f.debug_tuple("Undoable").field(&cmd.label()).finish(),
            Self::Select(selector) => f
                .debug_struct("Select")
                .field("replace", &selector.replace)
                .finish_non_exhaustive(),
            Self::View(view) => f.debug_tuple("View").field(view).finish(),
            Self::Hashes(hashes) => f.debug_tuple("Hashes").field(hashes).finish(),
            Self::Navigate(to) => f.debug_tuple("Navigate").field(to).finish(),
            Self::Later(_) => f.write_str("Later"),
            Self::Text(_) => f.write_str("Text"),
        }
    }
}

/// What runs on the app thread once a form asked for later is answered.
type ContinuationFn = Box<dyn FnOnce(Option<Values>) -> Result<ActionOutcome, Error> + Send>;

/// The rest of an action after a form it asked for later: what runs, on
/// the app thread, with the form's values once the user confirmed, or
/// with `None` when the dialogue was dismissed. It is built where the form
/// is, inside the job that finished, and runs once; clones share that one
/// run, so a command carrying it stays `Clone`.
#[derive(Clone)]
pub struct Continuation {
    label: String,
    run: Arc<Mutex<Option<ContinuationFn>>>,
}

impl Continuation {
    /// The rest of the action labelled `label` (the action's label, for
    /// the error the UI shows when it fails).
    pub fn new(
        label: impl Into<String>,
        run: impl FnOnce(Option<Values>) -> Result<ActionOutcome, Error> + Send + 'static,
    ) -> Self {
        Self {
            label: label.into(),
            run: Arc::new(Mutex::new(Some(Box::new(run)))),
        }
    }

    /// The action's label.
    #[must_use]
    pub fn label(&self) -> &str {
        &self.label
    }

    /// Runs the rest of the action with the form's values, `None` when the
    /// dialogue was dismissed. The second run finds nothing left to do.
    ///
    /// # Errors
    ///
    /// What the action's rest returns; `Error::Unsupported` when it ran
    /// already.
    pub fn run(&self, values: Option<Values>) -> Result<ActionOutcome, Error> {
        let run = self
            .run
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        match run {
            Some(run) => run(values),
            None => Err(Error::Unsupported("the rest of the action ran already")),
        }
    }
}

impl fmt::Debug for Continuation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Continuation")
            .field("label", &self.label)
            .finish_non_exhaustive()
    }
}

/// Where a job sends the form it read the contents for, with the rest of
/// the action; dropping it unfilled (the job failed or was cancelled)
/// shows nothing.
pub type FormLaterSender = oneshot::Sender<(Form, Continuation)>;

/// A form an action shows once a job of its finishes, with the rest of the
/// action: the receiving end of [`FormLater::channel`], carried by
/// [`ActionOutcome::Later`] and watched by the application.
#[derive(Debug)]
pub struct FormLater(oneshot::Receiver<(Form, Continuation)>);

/// What a look at a [`FormLater`] finds.
#[derive(Debug)]
// The form is handed over once; boxing it would buy nothing.
#[allow(clippy::large_enum_variant)]
pub enum FormLaterState {
    /// The job is still at work.
    Pending,
    /// The form and the rest of the action arrived.
    Ready(Form, Continuation),
    /// Nothing will arrive: the job failed or was cancelled.
    Gone,
}

impl FormLater {
    /// A sender for the job and the receiver for the outcome.
    #[must_use]
    pub fn channel() -> (FormLaterSender, Self) {
        let (tx, rx) = oneshot::channel();
        (tx, Self(rx))
    }

    /// What has arrived so far, without waiting.
    pub fn try_take(&mut self) -> FormLaterState {
        match self.0.try_recv() {
            Ok((form, then)) => FormLaterState::Ready(form, then),
            Err(oneshot::error::TryRecvError::Empty) => FormLaterState::Pending,
            Err(oneshot::error::TryRecvError::Closed) => FormLaterState::Gone,
        }
    }

    /// Waits for the form; `None` when the job failed or was cancelled.
    pub async fn wait(self) -> Option<(Form, Continuation)> {
        self.0.await.ok()
    }
}

/// Where the text an action shows later goes, its title first, or why there
/// is none; dropping it unfilled shows nothing.
pub type TextLaterSender = oneshot::Sender<Result<(String, String), Error>>;

/// A text an action shows once it has been read: the receiving end of
/// [`TextLater::channel`], carried by [`ActionOutcome::Text`].
#[derive(Debug)]
pub struct TextLater(oneshot::Receiver<Result<(String, String), Error>>);

impl TextLater {
    /// A sender for what reads the text and the receiver for the outcome.
    #[must_use]
    pub fn channel() -> (TextLaterSender, Self) {
        let (tx, rx) = oneshot::channel();
        (tx, Self(rx))
    }

    /// Waits for the title and the text; `None` when none comes.
    ///
    /// # Errors
    ///
    /// Why the text could not be read.
    pub async fn wait(self) -> Result<Option<(String, String)>, Error> {
        self.0.await.ok().transpose()
    }
}

/// Which rows of the pane an action wants selected.
#[derive(Clone)]
pub struct Selector {
    /// Whether a row is wanted.
    pub matches: Arc<dyn Fn(&Entry) -> bool + Send + Sync>,
    /// Replace the selection with the matches, or add them to it.
    pub replace: bool,
}

impl fmt::Debug for Selector {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Selector")
            .field("replace", &self.replace)
            .finish_non_exhaustive()
    }
}

bitflags::bitflags! {
    /// Modifier keys of a shortcut. `MOD` is Ctrl on Linux and Windows and
    /// Cmd on macOS.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
    pub struct Modifiers: u8 {
        /// Ctrl, or Cmd on macOS.
        const MOD = 1;
        /// Shift.
        const SHIFT = 2;
        /// Alt, or Option on macOS.
        const ALT = 4;
    }
}

/// The non-modifier part of a shortcut.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Key {
    /// A printable character, lower case for letters.
    Char(char),
    /// A function key, 1 to 24.
    F(u8),
    /// Enter / Return.
    Enter,
    /// Escape.
    Escape,
    /// Tab.
    Tab,
    /// Backspace.
    Backspace,
    /// Delete.
    Delete,
    /// Insert.
    Insert,
    /// Home.
    Home,
    /// End.
    End,
    /// Page Up.
    PageUp,
    /// Page Down.
    PageDown,
    /// Arrow up.
    Up,
    /// Arrow down.
    Down,
    /// Arrow left.
    Left,
    /// Arrow right.
    Right,
    /// Space.
    Space,
}

/// A keyboard shortcut.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Shortcut {
    /// Modifier keys held.
    pub modifiers: Modifiers,
    /// The key pressed.
    pub key: Key,
}

impl Shortcut {
    /// The spec's text form, e.g. `Mod+Shift+C`, `F2`, `Alt+Left`, `Mod+,`.
    /// Letters are upper case; `+` and `-` are written `Plus` and `Minus`.
    #[must_use]
    pub fn text(&self) -> String {
        self.to_string()
    }
}

impl fmt::Display for Shortcut {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.modifiers.contains(Modifiers::MOD) {
            f.write_str("Mod+")?;
        }
        if self.modifiers.contains(Modifiers::SHIFT) {
            f.write_str("Shift+")?;
        }
        if self.modifiers.contains(Modifiers::ALT) {
            f.write_str("Alt+")?;
        }
        match self.key {
            Key::Char('+') => f.write_str("Plus"),
            Key::Char('-') => f.write_str("Minus"),
            Key::Char(c) => write!(f, "{}", c.to_ascii_uppercase()),
            Key::F(n) => write!(f, "F{n}"),
            Key::Enter => f.write_str("Enter"),
            Key::Escape => f.write_str("Escape"),
            Key::Tab => f.write_str("Tab"),
            Key::Backspace => f.write_str("Backspace"),
            Key::Delete => f.write_str("Delete"),
            Key::Insert => f.write_str("Insert"),
            Key::Home => f.write_str("Home"),
            Key::End => f.write_str("End"),
            Key::PageUp => f.write_str("PageUp"),
            Key::PageDown => f.write_str("PageDown"),
            Key::Up => f.write_str("Up"),
            Key::Down => f.write_str("Down"),
            Key::Left => f.write_str("Left"),
            Key::Right => f.write_str("Right"),
            Key::Space => f.write_str("Space"),
        }
    }
}

/// Why a shortcut text did not parse.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ShortcutParseError {
    /// The text has no key, e.g. `Mod+`.
    #[error("no key in shortcut")]
    NoKey,
    /// A part is neither a modifier nor a key.
    #[error("unknown key or modifier `{0}`")]
    Unknown(String),
}

impl std::str::FromStr for Shortcut {
    type Err = ShortcutParseError;

    /// Parses the text form. `Ctrl` and `Cmd` are accepted for `Mod`,
    /// `Option` for `Alt`; key names are matched ignoring case; a single
    /// character stands for itself, so `Mod+,` and `Mod+Comma` are the same.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let mut modifiers = Modifiers::empty();
        let mut key = None;
        // A trailing `+` is the key itself ("Mod++").
        let body = text.trim();
        let parts: Vec<&str> = if let Some(stem) = body.strip_suffix("++") {
            stem.split('+').chain(std::iter::once("+")).collect()
        } else {
            body.split('+').collect()
        };
        for part in parts {
            let part = part.trim();
            if part.is_empty() {
                continue;
            }
            match part.to_ascii_lowercase().as_str() {
                "mod" | "ctrl" | "cmd" | "control" | "command" => modifiers |= Modifiers::MOD,
                "shift" => modifiers |= Modifiers::SHIFT,
                "alt" | "option" => modifiers |= Modifiers::ALT,
                lower => {
                    if key.is_some() {
                        return Err(ShortcutParseError::Unknown(part.to_owned()));
                    }
                    key = Some(parse_key(lower, part)?);
                }
            }
        }
        key.map(|key| Shortcut { modifiers, key })
            .ok_or(ShortcutParseError::NoKey)
    }
}

fn parse_key(lower: &str, original: &str) -> Result<Key, ShortcutParseError> {
    Ok(match lower {
        "enter" | "return" => Key::Enter,
        "escape" | "esc" => Key::Escape,
        "tab" => Key::Tab,
        "backspace" => Key::Backspace,
        "delete" | "del" => Key::Delete,
        "insert" | "ins" => Key::Insert,
        "home" => Key::Home,
        "end" => Key::End,
        "pageup" | "pgup" => Key::PageUp,
        "pagedown" | "pgdn" => Key::PageDown,
        "up" => Key::Up,
        "down" => Key::Down,
        "left" => Key::Left,
        "right" => Key::Right,
        "space" => Key::Space,
        "plus" => Key::Char('+'),
        "minus" => Key::Char('-'),
        "comma" => Key::Char(','),
        "period" => Key::Char('.'),
        "backslash" => Key::Char('\\'),
        "slash" => Key::Char('/'),
        "backtick" | "grave" => Key::Char('`'),
        _ => {
            if let Some(n) = lower.strip_prefix('f')
                && let Ok(n) = n.parse::<u8>()
                && (1..=24).contains(&n)
            {
                return Ok(Key::F(n));
            }
            let mut chars = original.chars();
            match (chars.next(), chars.next()) {
                (Some(c), None) if !c.is_whitespace() => Key::Char(c.to_ascii_lowercase()),
                _ => return Err(ShortcutParseError::Unknown(original.to_owned())),
            }
        }
    })
}

/// Severity of a notification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Level {
    /// Informational.
    Info,
    /// Something to look at.
    Warning,
    /// Something failed.
    Error,
}

/// What an action may ask of the UI while it runs on the app thread.
pub trait UiHost: Send + Sync {
    /// Shows a transient notification.
    fn notify(&self, level: Level, text: &str);

    /// Asks a yes/no question and blocks for the answer.
    fn confirm(&self, title: &str, text: &str) -> bool;

    /// Asks for a line of text and blocks for it; `None` when dismissed.
    fn prompt(&self, title: &str, default: &str) -> Option<String>;

    /// Shows a read-only text, such as a log, under `title`; returns at
    /// once.
    fn show(&self, title: &str, text: &str);

    /// Shows a form and blocks for its values; `None` when dismissed. A
    /// host that cannot block runs the action again with the values once
    /// the user confirmed, the way it does for `prompt`.
    fn form(&self, form: Form) -> Option<Values>;

    /// Shows the form a job of an action finished with, and runs the rest
    /// of the action with its values. A host that blocks shows the form at
    /// once and returns the continuation's outcome; a host that cannot
    /// block keeps the form and the continuation for its next frame,
    /// returns `None`, and hands the values to the application later,
    /// which runs the continuation (`app`'s `Command::Continue`). `pane` is
    /// where the action ran.
    fn form_later(
        &self,
        pane: PaneId,
        form: Form,
        then: Continuation,
    ) -> Option<Result<ActionOutcome, Error>> {
        let _ = pane;
        Some(then.run(self.form(form)))
    }
}

/// A command the user can invoke.
pub trait Action: Send + Sync + 'static {
    /// Unique id.
    fn id(&self) -> ActionId;

    /// The text shown in menus and the palette: a Fluent key, read live.
    fn label(&self) -> Text;

    /// Where the action appears.
    fn group(&self) -> ActionGroup;

    /// The icon of its entry in the menus, by its name in the Phosphor set
    /// as [`Manifest::icon`](crate::Manifest::icon) takes it; empty for
    /// none.
    fn icon(&self) -> &'static str {
        ""
    }

    /// Its place among Rick's own entries of the context menu, for an action
    /// of [`ActionGroup::Core`]; `None` leaves it to the palette and its
    /// shortcut. Not asked of an action with a submenu of its own.
    fn menu_place(&self) -> Option<MenuPlace> {
        None
    }

    /// Whether the action belongs in the application menu (the burger
    /// menu) too, under its extension's submenu: an action that opens a
    /// view of its own, which no selection leads to, like the installer's
    /// Installed Apps. It is listed there when [`availability`] says
    /// `Enabled` for the focused pane, like everywhere else.
    ///
    /// [`availability`]: Action::availability
    fn app_menu(&self) -> bool {
        false
    }

    /// What Rick hands over to this action, besides its place in the menus
    /// and the palette; `None` for nothing.
    fn role(&self) -> Option<ActionRole> {
        None
    }

    /// The shortcut bound unless the user rebinds it.
    fn default_shortcut(&self) -> Option<Shortcut>;

    /// Whether the action applies to `ctx`.
    fn availability(&self, ctx: &ActionCtx) -> Availability;

    /// What answers [`availability`](Self::availability) for all actions of
    /// the extension at once, for an extension where each question costs as
    /// much as all of them: one behind the plugin boundary is handed the
    /// whole selection with it. `None`, the default, has each asked by
    /// itself. See [`availabilities`].
    fn together(&self) -> Option<Arc<dyn Together>> {
        None
    }

    /// Runs on the app thread; anything long is spawned as a job through
    /// `jobs`.
    ///
    /// # Errors
    ///
    /// Returns the error the UI should show; a job's own failure arrives
    /// through the job instead.
    fn run(
        &self,
        ctx: ActionCtx,
        jobs: &JobRunner,
        ui: &dyn UiHost,
    ) -> Result<ActionOutcome, Error>;
}

/// Answers for several actions of one extension with one question
/// ([`Action::together`]).
pub trait Together: Send + Sync {
    /// Whether each of `actions` applies to `ctx`, in their order.
    fn availabilities(&self, actions: &[ActionId], ctx: &ActionCtx) -> Vec<Availability>;
}

/// Whether each of `actions` applies to `ctx`, in their order. The actions
/// that are answered [`together`](Action::together) are asked about with one
/// question, the others one by one: how a menu asks for all it may show.
#[must_use]
pub fn availabilities(actions: &[Arc<dyn Action>], ctx: &ActionCtx) -> Vec<Availability> {
    type Asked = (Arc<dyn Together>, Vec<usize>);
    let mut groups: Vec<Asked> = Vec::new();
    let mut answers: Vec<Availability> = actions
        .iter()
        .enumerate()
        .map(|(at, action)| match action.together() {
            None => action.availability(ctx),
            Some(together) => {
                match groups.iter_mut().find(|g| Arc::ptr_eq(&g.0, &together)) {
                    Some((_, members)) => members.push(at),
                    None => groups.push((together, vec![at])),
                }
                // Stays when the extension answers for fewer than asked.
                Availability::Hidden
            }
        })
        .collect();
    for (together, members) in groups {
        let ids: Vec<ActionId> = members.iter().map(|at| actions[*at].id()).collect();
        for (at, answer) in members.iter().zip(together.availabilities(&ids, ctx)) {
            answers[*at] = answer;
        }
    }
    answers
}

/// A reversible step on the undo stack.
pub trait UndoCommand: Send {
    /// Reverts the step.
    ///
    /// # Errors
    ///
    /// Fails when the state has moved on and the step cannot be reverted.
    fn undo(&self, jobs: &JobRunner) -> Result<(), Error>;

    /// Applies the step again after an undo.
    ///
    /// # Errors
    ///
    /// Fails when the step cannot be applied again.
    fn redo(&self, jobs: &JobRunner) -> Result<(), Error>;

    /// Text for the Undo and Redo menu items.
    fn label(&self) -> String;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sc(modifiers: Modifiers, key: Key) -> Shortcut {
        Shortcut { modifiers, key }
    }

    #[test]
    fn shortcut_text_round_trips() {
        let cases = [
            (
                "Mod+Shift+C",
                sc(Modifiers::MOD | Modifiers::SHIFT, Key::Char('c')),
            ),
            ("F2", sc(Modifiers::empty(), Key::F(2))),
            ("Alt+Left", sc(Modifiers::ALT, Key::Left)),
            ("Mod+,", sc(Modifiers::MOD, Key::Char(','))),
            ("Mod+Plus", sc(Modifiers::MOD, Key::Char('+'))),
            ("Mod+Minus", sc(Modifiers::MOD, Key::Char('-'))),
            ("Mod+\\", sc(Modifiers::MOD, Key::Char('\\'))),
            ("Mod+`", sc(Modifiers::MOD, Key::Char('`'))),
            (
                "Mod+Shift+Home",
                sc(Modifiers::MOD | Modifiers::SHIFT, Key::Home),
            ),
            ("Delete", sc(Modifiers::empty(), Key::Delete)),
            ("Mod+1", sc(Modifiers::MOD, Key::Char('1'))),
            ("Space", sc(Modifiers::empty(), Key::Space)),
        ];
        for (text, shortcut) in cases {
            assert_eq!(text.parse::<Shortcut>().ok(), Some(shortcut), "{text}");
            assert_eq!(shortcut.text(), text, "{text}");
        }
    }

    #[test]
    fn shortcut_parsing_accepts_aliases_and_rejects_nonsense() {
        assert_eq!(
            "ctrl+shift+n".parse::<Shortcut>().ok(),
            Some(sc(Modifiers::MOD | Modifiers::SHIFT, Key::Char('n')))
        );
        assert_eq!(
            "Cmd+Option+Up".parse::<Shortcut>().ok(),
            Some(sc(Modifiers::MOD | Modifiers::ALT, Key::Up))
        );
        assert_eq!(
            "Mod+Comma".parse::<Shortcut>().ok(),
            Some(sc(Modifiers::MOD, Key::Char(',')))
        );
        assert_eq!(
            "Mod++".parse::<Shortcut>().ok(),
            Some(sc(Modifiers::MOD, Key::Char('+')))
        );
        assert_eq!("Mod+".parse::<Shortcut>(), Err(ShortcutParseError::NoKey));
        assert_eq!(
            "Mod+Bogus".parse::<Shortcut>(),
            Err(ShortcutParseError::Unknown("Bogus".to_owned()))
        );
        assert_eq!(
            "Mod+A+B".parse::<Shortcut>(),
            Err(ShortcutParseError::Unknown("B".to_owned()))
        );
        assert_eq!(
            "F25".parse::<Shortcut>(),
            Err(ShortcutParseError::Unknown("F25".to_owned()))
        );
    }

    #[test]
    fn places_and_roles_are_found_by_the_name_they_have() {
        for place in [MenuPlace::Folder, MenuPlace::Open, MenuPlace::Change] {
            assert_eq!(MenuPlace::named(place.name()), Some(place));
        }
        for role in [
            ActionRole::RenameSeveral,
            ActionRole::Console,
            ActionRole::Run,
            ActionRole::Restore,
        ] {
            assert_eq!(ActionRole::named(role.name()), Some(role));
        }
        assert_eq!(MenuPlace::named("nowhere"), None);
        assert_eq!(ActionRole::named(""), None);
    }

    /// An action that is enabled, alone or together with the others.
    struct Asked(ActionId, Option<Arc<Desk>>);

    /// Counts the questions; disables every other action it is asked for.
    #[derive(Default)]
    struct Desk(std::sync::atomic::AtomicUsize);

    impl Together for Desk {
        fn availabilities(&self, actions: &[ActionId], _ctx: &ActionCtx) -> Vec<Availability> {
            self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            actions
                .iter()
                .map(|id| Availability::Disabled(id.0.to_owned()))
                .collect()
        }
    }

    impl Action for Asked {
        fn id(&self) -> ActionId {
            self.0
        }
        fn label(&self) -> Text {
            Text("asked")
        }
        fn group(&self) -> ActionGroup {
            ActionGroup::Core
        }
        fn default_shortcut(&self) -> Option<Shortcut> {
            None
        }
        fn availability(&self, _ctx: &ActionCtx) -> Availability {
            Availability::Enabled
        }
        fn together(&self) -> Option<Arc<dyn Together>> {
            self.1.clone().map(|desk| desk as Arc<dyn Together>)
        }
        fn run(
            &self,
            _ctx: ActionCtx,
            _jobs: &JobRunner,
            _ui: &dyn UiHost,
        ) -> Result<ActionOutcome, Error> {
            Ok(ActionOutcome::Done)
        }
    }

    #[test]
    fn actions_answered_together_are_asked_about_once() {
        let desk = Arc::new(Desk::default());
        let actions: Vec<Arc<dyn Action>> = vec![
            Arc::new(Asked(ActionId("a"), Some(Arc::clone(&desk)))),
            Arc::new(Asked(ActionId("alone"), None)),
            Arc::new(Asked(ActionId("b"), Some(Arc::clone(&desk)))),
        ];
        let ctx = ActionCtx {
            pane: PaneId(1),
            location: Location::new(types::ProviderId::LOCAL, "/"),
            selection: Vec::new(),
            invoked_from: Invocation::ContextMenu,
            other: None,
        };
        assert_eq!(
            availabilities(&actions, &ctx),
            [
                Availability::Disabled("a".to_owned()),
                Availability::Enabled,
                Availability::Disabled("b".to_owned()),
            ]
        );
        assert_eq!(desk.0.load(std::sync::atomic::Ordering::Relaxed), 1);
    }
}
