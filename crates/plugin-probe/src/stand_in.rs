//! What stands in for the plugins that have not moved behind the C
//! interface yet (specs/plugin-boundary.md §10): one of each kind of
//! contribution that carries much or is asked often, and a few that fail.
//!
//! The probe registers them when it is built for that interface. The types
//! are public so that a test can ask them directly, which is what a call
//! costs that crosses nothing.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use ext::i18n::FluentValue;
use ext::{
    Action, ActionCtx, ActionGroup, ActionId, ActionOutcome, Availability, Badge, BoxStream,
    Buffer, Capabilities, Cell, CellStyle, CellValue, ChangeStream, Color, ColumnDef, ColumnId,
    Console, ConsoleWaker, ControlId, ControlValue, CopyOptions, DecorateCtx, Decoration,
    Decorator, EntryStream, Filter, Frame, Host, InfoSection, JobRunner, Level, LinkKind,
    ListOptions, PanelSection, PreviewControl, PreviewDoc, Previewer, ProgressSink, Provider,
    Query, QueryKind, ReadHandle, Registry, RemoveMode, RenderRequest, Screen, SearchHit,
    SearchIndex, SearchScope, Shortcut, TermColor, Text, TextLater, TextLayer, Transport, UiHost,
    View, WriteHandle, WriteOptions, async_trait,
};
use futures::StreamExt as _;
use types::{
    Attrs, CancelToken, Entry, EntryId, EntryKind, Error, ExtId, Location, Progress, ProviderId,
};

use crate::commands::Probe;
use crate::past::Past;
use crate::{ID, connects, leads_to};

/// The provider's id.
pub const PROVIDER: ProviderId = ProviderId("probe");

/// How many entries a batch of the provider has, as the local provider's.
pub const BATCH: usize = 1024;

/// How many actions [`Many`] is.
pub const ACTIONS: usize = 100;

/// The column of [`Badges`].
pub const COLUMN: ColumnId = ColumnId("probe.column");

/// Registers all of them.
pub(crate) fn register(reg: &mut Registry) {
    if let Some(host) = reg.host().cloned() {
        let terminals = Terminals(Arc::clone(&host));
        let command = Probe(Arc::clone(&host));
        reg.command(Arc::new(command));
        reg.action(Arc::new(terminals));
        reg.action(Arc::new(Clipboard(Arc::clone(&host))));
        let prompts = reg.prompts().cloned();
        reg.connector(connects::Doors::new(host, prompts));
    }
    reg.translations(&[("en", include_str!("../texts/en.ftl"))]);
    reg.previewer(Arc::new(Films));
    reg.previewer(Arc::new(Broken));
    reg.previewer(Arc::new(Slow));
    reg.previewer(Arc::new(crate::parts::Parts));
    reg.provider(Arc::new(Folders));
    reg.view("probe", Arc::new(Folders));
    reg.provider(Arc::new(crate::drawer::Drawer::default()));
    reg.decorator(Arc::new(Badges));
    reg.decorator(Arc::new(Past::default()));
    reg.search_index(Arc::new(Numbers::new()));
    for action in Many::all() {
        reg.action(Arc::new(action));
    }
    for what in What::ALL {
        reg.action(Arc::new(Does(what)));
    }
}

/// Folders that are not there: `/n/<count>` has that many files, `/sizes`
/// an empty one and one of a size nobody knows, `/half` fails after the
/// first batch and `/panics` panics.
#[derive(Debug)]
pub struct Folders;

/// The file number `n` of a folder.
#[must_use]
pub fn entry(n: u64) -> Entry {
    let time = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000 + n);
    Entry {
        id: EntryId::new(PROVIDER, n.into()),
        name: format!("file-{n:06}.txt"),
        path: format!("/n/file-{n:06}.txt").as_str().into(),
        kind: EntryKind::File,
        size: Some(n),
        created: Some(time),
        modified: Some(time),
        accessed: Some(time),
        attrs: Attrs::empty(),
        mime: None,
    }
}

fn batches(count: u64) -> impl Iterator<Item = Result<Vec<Entry>, Error>> + Send {
    (0..count)
        .step_by(BATCH)
        .map(move |from| Ok((from..count.min(from + BATCH as u64)).map(entry).collect()))
}

const READ_ONLY: Error = Error::Unsupported("the probe only shows");

#[async_trait]
impl Provider for Folders {
    fn id(&self) -> ProviderId {
        PROVIDER
    }

    fn capabilities(&self, _: &Location) -> Capabilities {
        Capabilities::SEEK
    }

    fn list(&self, loc: &Location, _: ListOptions, _: CancelToken) -> EntryStream {
        let path = loc.path.to_string_lossy();
        let sized = |name: &str, n, size| Entry {
            name: name.to_owned(),
            size,
            ..entry(n)
        };
        match &*path {
            "/sizes" => {
                let entries = vec![sized("empty", 0, Some(0)), sized("unknown", 1, None)];
                futures::stream::iter([Ok(entries)]).boxed()
            }
            "/half" => {
                let gone = Error::NotFound;
                futures::stream::iter(batches(BATCH as u64).chain([Err(gone)])).boxed()
            }
            "/panics" => panic!("the probe panics in a listing"),
            path => {
                let count = path.strip_prefix("/n/").and_then(|n| n.parse().ok());
                futures::stream::iter(batches(count.unwrap_or(0))).boxed()
            }
        }
    }

    async fn stat(&self, loc: &Location) -> Result<Entry, Error> {
        match &*loc.path.to_string_lossy() {
            "/missing" => Err(Error::NotFound),
            _ => Ok(Entry {
                kind: EntryKind::Dir,
                path: loc.path.clone(),
                ..entry(0)
            }),
        }
    }

    async fn open_read(&self, loc: &Location) -> Result<ReadHandle, Error> {
        let text = format!("this is {}", loc.path.to_string_lossy());
        Ok(Box::new(std::io::Cursor::new(text.into_bytes())))
    }

    async fn open_write(&self, _: &Location, _: WriteOptions) -> Result<WriteHandle, Error> {
        Err(READ_ONLY)
    }

    async fn create_dir(&self, _: &Location) -> Result<Entry, Error> {
        Err(READ_ONLY)
    }

    async fn rename(&self, _: &Location, _: &Location) -> Result<Entry, Error> {
        Err(READ_ONLY)
    }

    async fn remove(&self, _: &Location, _: RemoveMode) -> Result<(), Error> {
        Err(READ_ONLY)
    }

    async fn link(&self, _: &Location, _: &Location, _: LinkKind) -> Result<Entry, Error> {
        Err(READ_ONLY)
    }

    async fn copy(
        &self,
        _: &Location,
        _: &Location,
        _: CopyOptions,
        _: ProgressSink,
        _: CancelToken,
    ) -> Result<(), Error> {
        Err(READ_ONLY)
    }

    fn watch(&self, _: &Location) -> Result<ChangeStream, Error> {
        Err(READ_ONLY)
    }
}

/// An index of the files of `/n/2500` by name. What it finds by content has
/// a text beside it. `off` and `on` switch it, and `waits` finds
/// nothing until nobody wants it any more, and is off then.
pub struct Numbers(Arc<Switch>);

struct Switch {
    on: AtomicBool,
    /// Why it is off. Looked up where it registers, when what it registered
    /// before has to be there.
    why: String,
    tell: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
}

impl Switch {
    fn turn(&self, on: bool) {
        self.on.store(on, Ordering::SeqCst);
        let tell = self
            .tell
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some(tell) = tell {
            tell();
        }
    }
}

impl Default for Numbers {
    fn default() -> Self {
        Self::new()
    }
}

impl Numbers {
    /// The index, on.
    #[must_use]
    pub fn new() -> Self {
        Self(Arc::new(Switch {
            on: AtomicBool::new(true),
            why: ext::t!("probe-index-off"),
            tell: Mutex::new(None),
        }))
    }
}

impl SearchIndex for Numbers {
    fn id(&self) -> ExtId {
        ID
    }

    fn availability(&self) -> Availability {
        if self.0.on.load(Ordering::SeqCst) {
            Availability::Enabled
        } else {
            Availability::Disabled(self.0.why.clone())
        }
    }

    fn on_change(&self, tell: Arc<dyn Fn() + Send + Sync>) {
        *self.0.tell.lock().unwrap_or_else(PoisonError::into_inner) = Some(tell);
    }

    fn scope(&self) -> SearchScope {
        SearchScope::Under(Location::new(PROVIDER, "/n"))
    }

    fn query(
        &self,
        q: &Query,
        _: CancelToken,
    ) -> BoxStream<'static, Result<Vec<SearchHit>, Error>> {
        struct Off(Arc<Switch>);
        impl Drop for Off {
            fn drop(&mut self) {
                self.0.turn(false);
            }
        }
        if !matches!(&q.root, Some(root) if self.scope().covers(root)) {
            return futures::stream::iter([Err(Error::NotFound)]).boxed();
        }
        match &*q.text {
            "on" | "off" => {
                self.0.turn(q.text == "on");
                futures::stream::empty().boxed()
            }
            "waits" => {
                let off = Off(Arc::clone(&self.0));
                let never = async move {
                    let _off = off;
                    std::future::pending().await
                };
                futures::stream::once(never).boxed()
            }
            text => {
                let least = q.filters.iter().find_map(|filter| match filter {
                    Filter::MinSize(least) => Some(*least),
                    _ => None,
                });
                let snippet = (q.kind != QueryKind::Name).then(|| format!("a {text} in it"));
                let hits = (least.unwrap_or(0)..2500).map(entry);
                let hits = hits.filter(|entry| entry.name.contains(text));
                let hits = hits.map(|entry| SearchHit {
                    entry,
                    snippet: snippet.clone(),
                });
                // All at once, which is more than goes over in one piece.
                futures::stream::iter([Ok(hits.collect())]).boxed()
            }
        }
    }
}

/// Gives every entry of [`Folders`] a badge and a number: the even ones at
/// once, the odd ones from a job. It panics over `/panics`.
#[derive(Debug)]
pub struct Badges;

fn badge(entry: &Entry, value: CellValue) -> (EntryId, Decoration) {
    let decoration = Decoration {
        badge: Some(Badge {
            glyph: "P",
            color: Color {
                r: 200,
                g: 80,
                b: 40,
                a: 255,
            },
        }),
        tint: None,
        cells: [(COLUMN, value)].into_iter().collect(),
    };
    (entry.id, decoration)
}

fn number(entry: &Entry) -> CellValue {
    CellValue::Number(i64::try_from(entry.id.key).unwrap_or(0))
}

impl Decorator for Badges {
    fn id(&self) -> ExtId {
        ID
    }

    fn applies_to(&self, loc: &Location) -> bool {
        loc.provider == PROVIDER
    }

    fn columns(&self) -> &[ColumnDef] {
        const COLUMNS: &[ColumnDef] = &[ColumnDef {
            id: COLUMN,
            label: Text("probe-column"),
        }];
        COLUMNS
    }

    fn decorate(&self, entries: &[Entry], ctx: &DecorateCtx) -> Vec<(EntryId, Decoration)> {
        assert!(
            &*ctx.location.path.to_string_lossy() != "/panics",
            "the probe panics in a decorator"
        );
        let odd = |entry: &Entry| entry.id.key % 2 == 1;
        let later: Vec<Entry> = entries.iter().filter(|e| odd(e)).cloned().collect();
        if !later.is_empty() {
            let publish = ctx.clone();
            ctx.jobs.spawn(move |_| async move {
                publish.publish(later.iter().map(|e| badge(e, number(e))).collect());
                Ok::<_, Error>(())
            });
        }
        let now = |entry| {
            let value = if odd(entry) {
                CellValue::Pending
            } else {
                number(entry)
            };
            badge(entry, value)
        };
        entries.iter().map(now).collect()
    }

    fn panel(&self, _: &Entry) -> Option<PanelSection> {
        None
    }

    fn invalidates_on(&self, loc: &Location) -> Vec<Location> {
        vec![Location::new(PROVIDER, "/index"), loc.clone()]
    }

    fn invalidate(&self, loc: &Location) {
        tracing::debug!(path = %loc.path.to_string_lossy(), "probe: invalidated");
    }
}

/// One of many actions, enabled for a selection of more entries than its
/// number.
#[derive(Debug)]
pub struct Many(usize, ActionId);

impl Many {
    /// All [`ACTIONS`] of them. Their ids are made once in a process.
    pub fn all() -> impl Iterator<Item = Self> {
        static IDS: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
        (0..ACTIONS).map(|n| {
            let mut ids = IDS.lock().unwrap_or_else(PoisonError::into_inner);
            if ids.len() == n {
                ids.push(Box::leak(format!("probe.many.{n}").into_boxed_str()));
            }
            Self(n, ActionId(ids[n]))
        })
    }
}

fn group() -> ActionGroup {
    ActionGroup::Extension {
        label: Text("probe-group"),
        icon: "TEST_TUBE",
    }
}

impl Action for Many {
    fn id(&self) -> ActionId {
        self.1
    }

    fn label(&self) -> Text {
        Text("probe-many")
    }

    fn group(&self) -> ActionGroup {
        group()
    }

    fn default_shortcut(&self) -> Option<Shortcut> {
        None
    }

    fn availability(&self, ctx: &ActionCtx) -> Availability {
        if ctx.selection.len() > self.0 {
            Availability::Enabled
        } else {
            Availability::Disabled(format!("select {} entries", self.0 + 1))
        }
    }

    fn run(&self, _: ActionCtx, _: &JobRunner, _: &dyn UiHost) -> Result<ActionOutcome, Error> {
        Ok(ActionOutcome::Done)
    }
}

/// Opens the user's terminal, with a command and without.
struct Terminals(Arc<dyn Host>);

impl Action for Terminals {
    fn id(&self) -> ActionId {
        ActionId("probe.terminal")
    }

    fn label(&self) -> Text {
        Text("probe-does")
    }

    fn group(&self) -> ActionGroup {
        group()
    }

    fn default_shortcut(&self) -> Option<Shortcut> {
        None
    }

    fn availability(&self, _: &ActionCtx) -> Availability {
        Availability::Enabled
    }

    fn run(&self, _: ActionCtx, _: &JobRunner, _: &dyn UiHost) -> Result<ActionOutcome, Error> {
        let dir = std::env::temp_dir();
        let command = ["echo".to_owned(), "it's me".to_owned()];
        self.0.open_terminal(&dir, Some(&command))?;
        self.0.open_terminal(&dir, None)?;
        Ok(ActionOutcome::Done)
    }
}

/// Shows the text on the user's clipboard once it was read.
struct Clipboard(Arc<dyn Host>);

impl Action for Clipboard {
    fn id(&self) -> ActionId {
        ActionId("probe.clipboard")
    }

    fn label(&self) -> Text {
        Text("probe-does")
    }

    fn group(&self) -> ActionGroup {
        group()
    }

    fn default_shortcut(&self) -> Option<Shortcut> {
        None
    }

    fn availability(&self, _: &ActionCtx) -> Availability {
        Availability::Enabled
    }

    fn run(&self, _: ActionCtx, _: &JobRunner, _: &dyn UiHost) -> Result<ActionOutcome, Error> {
        let host = Arc::clone(&self.0);
        let (arrived, later) = TextLater::channel();
        ext::runtime::handle().spawn(async move {
            // Without a text nothing is sent, and nothing shown.
            let text = ext::blocking(move || host.clipboard_text()).await;
            if let Some(text) = text.transpose() {
                let _ = arrived.send(text.map(|text| ("Clipboard".to_owned(), text)));
            }
        });
        Ok(ActionOutcome::Text(later))
    }
}

/// What [`Does`] does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum What {
    /// Opens [`Grid`].
    Console,
    /// Asks for a name and greets it.
    Ask,
    /// Counts to three in a job that can be paused.
    Count,
    /// Starts a job that panics.
    Lose,
    /// Panics itself.
    Panic,
    /// Starts a job that never lets its thread go and only looks at its
    /// flag, until it is cancelled.
    Spin,
    /// Says that the plugin needs attention.
    Report,
    /// Takes that back.
    Recover,
    /// Shows a form.
    Form,
    /// Leads to a step that can be undone.
    Undo,
    /// Compares two folders.
    Compare,
    /// Asks about two names that are taken.
    Clash,
    /// Shows a form once a job has run.
    Later,
}

impl What {
    /// Each of them.
    pub const ALL: [Self; 13] = [
        Self::Console,
        Self::Ask,
        Self::Count,
        Self::Lose,
        Self::Panic,
        Self::Spin,
        Self::Report,
        Self::Recover,
        Self::Form,
        Self::Undo,
        Self::Compare,
        Self::Clash,
        Self::Later,
    ];
}

/// An action that does one thing.
#[derive(Debug)]
pub struct Does(pub What);

impl Action for Does {
    fn id(&self) -> ActionId {
        ActionId(match self.0 {
            What::Console => "probe.console",
            What::Ask => "probe.ask",
            What::Count => "probe.count",
            What::Lose => "probe.lose",
            What::Panic => "probe.panic",
            What::Spin => "probe.spin",
            What::Report => "probe.report",
            What::Recover => "probe.recover",
            What::Form => "probe.form",
            What::Undo => "probe.undo",
            What::Compare => "probe.compare",
            What::Clash => "probe.clash",
            What::Later => "probe.later",
        })
    }

    fn label(&self) -> Text {
        Text("probe-does")
    }

    fn group(&self) -> ActionGroup {
        group()
    }

    fn app_menu(&self) -> bool {
        self.0 == What::Console
    }

    fn default_shortcut(&self) -> Option<Shortcut> {
        (self.0 == What::Ask)
            .then(|| "Ctrl+Alt+Shift+P".parse().ok())
            .flatten()
    }

    fn availability(&self, _: &ActionCtx) -> Availability {
        Availability::Enabled
    }

    fn run(&self, _: ActionCtx, jobs: &JobRunner, ui: &dyn UiHost) -> Result<ActionOutcome, Error> {
        match self.0 {
            What::Console => Ok(ActionOutcome::View(View::Console(
                Arc::new(Grid::default()),
            ))),
            What::Ask => {
                let Some(name) = ui.prompt("Who?", "nobody") else {
                    return Err(Error::Cancelled);
                };
                if ui.confirm("Greet?", &name) {
                    let args = [("name", FluentValue::from(name)), ("n", 2.into())];
                    ui.notify(Level::Warning, &ext::i18n::lookup("probe-hello", &args));
                }
                Ok(ActionOutcome::Done)
            }
            What::Count => {
                let job = jobs.spawn_pausable("Probe: count", |ctx| async move {
                    for n in 1..=3 {
                        tokio::time::sleep(Duration::from_millis(50)).await;
                        ctx.pause.wait().await;
                        ctx.progress.report(Progress::Items {
                            done: n,
                            total: Some(3),
                        });
                    }
                    Ok::<_, Error>(())
                });
                Ok(ActionOutcome::Started(job.id))
            }
            What::Lose => {
                let job = jobs.spawn_named("Probe: lose", |_| lose());
                Ok(ActionOutcome::Started(job.id))
            }
            What::Panic => panic!("the probe panics in an action"),
            What::Spin => {
                let job = jobs.spawn_named("Probe: spin", |ctx| async move {
                    while !ctx.cancel.is_cancelled() {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    Err::<(), _>(Error::Cancelled)
                });
                Ok(ActionOutcome::Started(job.id))
            }
            What::Report => {
                ext::attention::report(ID, "the probe misses its helper");
                Ok(ActionOutcome::Done)
            }
            What::Recover => {
                ext::attention::clear(ID);
                Ok(ActionOutcome::Done)
            }
            What::Form => Ok(leads_to::ask(ui)),
            What::Undo => Ok(leads_to::undoable()),
            What::Compare => Ok(leads_to::compare(jobs)),
            What::Clash => Ok(leads_to::clash(jobs)),
            What::Later => Ok(leads_to::later(jobs)),
        }
    }
}

fn lose() -> impl Future<Output = Result<(), Error>> {
    std::future::poll_fn(|_| panic!("the probe panics in a job"))
}

/// A terminal of 200 × 50 cells in many colours, whose first line is what
/// was typed.
#[derive(Default)]
pub struct Grid {
    typed: Mutex<String>,
    size: Mutex<Option<(u16, u16)>>,
    changes: AtomicU64,
    waker: Mutex<Option<ConsoleWaker>>,
}

impl std::fmt::Debug for Grid {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Grid").finish_non_exhaustive()
    }
}

impl Grid {
    fn changed(&self) {
        self.changes.fetch_add(1, Ordering::AcqRel);
        let waker = self.waker.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(waker) = waker.clone() {
            waker();
        }
    }
}

impl Console for Grid {
    fn title(&self) -> String {
        "Probe".to_owned()
    }

    fn screen(&self, scrolled_back: usize) -> Screen {
        let size = *self.size.lock().unwrap_or_else(PoisonError::into_inner);
        let (cols, rows) = size.unwrap_or((200, 50));
        let typed = self.typed.lock().unwrap_or_else(PoisonError::into_inner);
        let mut typed = typed.chars();
        let cells = (0..u32::from(cols) * u32::from(rows)).map(|n| {
            let color = u8::try_from(n % 251).unwrap_or(0);
            Cell {
                ch: typed.next().unwrap_or('x'),
                fg: TermColor::Rgb(color, 255 - color, 128),
                bg: TermColor::Indexed(color),
                style: CellStyle::BOLD,
            }
        });
        Screen {
            cols,
            rows,
            cells: cells.collect(),
            cursor: Some((3, 0)),
            scrollback: scrolled_back,
            application_cursor: false,
        }
    }

    fn write(&self, bytes: &[u8]) {
        let mut typed = self.typed.lock().unwrap_or_else(PoisonError::into_inner);
        typed.push_str(&String::from_utf8_lossy(bytes));
        drop(typed);
        self.changed();
    }

    fn resize(&self, cols: u16, rows: u16) {
        *self.size.lock().unwrap_or_else(PoisonError::into_inner) = Some((cols, rows));
        self.changed();
    }

    fn exit_status(&self) -> Option<i32> {
        let typed = self.typed.lock().unwrap_or_else(PoisonError::into_inner);
        typed.contains("exit").then_some(0)
    }

    fn foreground_job(&self) -> Option<bool> {
        let typed = self.typed.lock().unwrap_or_else(PoisonError::into_inner);
        Some(typed.contains("sleep"))
    }

    fn set_waker(&self, waker: ConsoleWaker) {
        *self.waker.lock().unwrap_or_else(PoisonError::into_inner) = Some(waker);
    }

    fn generation(&self) -> u64 {
        self.changes.load(Ordering::Acquire)
    }
}

pub(crate) fn ends_with(entry: &Entry, extension: &str) -> u8 {
    let found = std::path::Path::new(&entry.name).extension();
    if found.is_some_and(|e| e == extension) {
        255
    } else {
        0
    }
}

/// Previews `*.film` files: a picture of the size asked for, drawn before.
#[derive(Debug)]
pub struct Films;

#[async_trait]
impl Previewer for Films {
    fn id(&self) -> ExtId {
        ID
    }

    fn score(&self, entry: &Entry, _: &[u8]) -> u8 {
        ends_with(entry, "film")
    }

    async fn open(
        &self,
        _: &Location,
        _: Arc<dyn Provider>,
        _: CancelToken,
    ) -> Result<Box<dyn PreviewDoc>, Error> {
        Ok(Box::new(Film::default()))
    }
}

/// The document of [`Films`].
#[derive(Debug, Default)]
pub struct Film {
    picture: Option<(u32, u32, Buffer)>,
    reel: Arc<Reel>,
}

/// The playback of a [`Film`]: a minute long, moved by nothing but a jump
/// and a step of a second. A jump past the end tears it, and the film has no
/// playback from then on. At speed 0 a frame is drawn only once it plays.
#[derive(Debug)]
pub struct Reel(Mutex<Turning>);

#[derive(Debug)]
struct Turning {
    playing: bool,
    position: Duration,
    volume: f32,
    speed: f32,
    looping: bool,
}

const MINUTE: Duration = Duration::from_mins(1);

impl Default for Reel {
    fn default() -> Self {
        Self(Mutex::new(Turning {
            playing: false,
            position: Duration::ZERO,
            volume: 1.0,
            speed: 1.0,
            looping: false,
        }))
    }
}

impl Reel {
    fn now(&self) -> MutexGuard<'_, Turning> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether a frame waits for it.
    fn stands(&self) -> bool {
        let now = self.now();
        now.speed <= 0.0 && !now.playing
    }
}

impl Transport for Reel {
    fn play(&self) {
        self.now().playing = true;
    }

    fn pause(&self) {
        self.now().playing = false;
    }

    fn seek(&self, to: Duration) {
        self.now().position = to;
    }

    fn position(&self) -> Duration {
        self.now().position
    }

    fn duration(&self) -> Option<Duration> {
        Some(MINUTE)
    }

    fn playing(&self) -> bool {
        self.now().playing
    }

    fn volume(&self) -> f32 {
        self.now().volume
    }

    fn set_volume(&self, volume: f32) {
        self.now().volume = volume;
    }

    fn speed(&self) -> f32 {
        self.now().speed
    }

    fn set_speed(&self, speed: f32) {
        self.now().speed = speed;
    }

    fn step(&self) {
        let mut now = self.now();
        now.playing = false;
        now.position += Duration::from_secs(1);
    }

    fn looping(&self) -> bool {
        self.now().looping
    }

    fn set_looping(&self, on: bool) {
        self.now().looping = on;
    }
}

impl PreviewDoc for Film {
    fn pages(&self) -> Option<usize> {
        Some(1)
    }

    fn render(&mut self, page: usize, req: RenderRequest) -> Result<Frame, Error> {
        let (width, height) = (req.width, req.height);
        if page > 0 {
            return Err(Error::NotFound);
        }
        let until = Instant::now() + Duration::from_secs(10);
        while self.reel.stands() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(1));
        }
        if self
            .picture
            .as_ref()
            .is_none_or(|(w, h, _)| (*w, *h) != (width, height))
        {
            let bytes = u64::from(width) * u64::from(height) * 4;
            let bytes = usize::try_from(bytes).map_err(|_| READ_ONLY)?;
            self.picture = Some((width, height, vec![127_u8; bytes].into()));
        }
        let data = self
            .picture
            .as_ref()
            .map(|f| f.2.clone())
            .unwrap_or_default();
        Ok(Frame::Rgba {
            width,
            height,
            data,
        })
    }

    fn text_layer(&self) -> Option<&TextLayer> {
        None
    }

    fn sections(&self) -> Vec<InfoSection> {
        Vec::new()
    }

    fn status(&self) -> Vec<String> {
        vec!["Film".to_owned()]
    }

    fn controls(&self) -> Vec<PreviewControl> {
        Vec::new()
    }

    fn set_control(&mut self, _: ControlId, _: ControlValue) -> Result<(), Error> {
        Err(READ_ONLY)
    }

    fn transport(&self) -> Option<Arc<dyn Transport>> {
        let reel = Arc::clone(&self.reel);
        (reel.position() <= MINUTE).then_some(reel as _)
    }
}

/// Previews `*.broken` files by panicking.
#[derive(Debug)]
pub struct Broken;

#[async_trait]
impl Previewer for Broken {
    fn id(&self) -> ExtId {
        ID
    }

    fn score(&self, entry: &Entry, _: &[u8]) -> u8 {
        ends_with(entry, "broken")
    }

    async fn open(
        &self,
        _: &Location,
        _: Arc<dyn Provider>,
        _: CancelToken,
    ) -> Result<Box<dyn PreviewDoc>, Error> {
        panic!("the probe panics in a preview")
    }
}

/// How long [`Slow`] works.
pub const SLOW: Duration = Duration::from_millis(500);

/// Previews `*.slow` files by work on another thread that does not look at
/// the token, as many a decoder.
#[derive(Debug)]
pub struct Slow;

#[async_trait]
impl Previewer for Slow {
    fn id(&self) -> ExtId {
        ID
    }

    fn score(&self, entry: &Entry, _: &[u8]) -> u8 {
        ends_with(entry, "slow")
    }

    async fn open(
        &self,
        _: &Location,
        _: Arc<dyn Provider>,
        cancel: CancelToken,
    ) -> Result<Box<dyn PreviewDoc>, Error> {
        ext::blocking(|| {
            std::thread::sleep(SLOW);
            Ok(())
        })
        .await?;
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        Ok(Box::new(Film::default()))
    }
}
