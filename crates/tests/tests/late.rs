//! Acceptance (issue 391, item 8, specs/plugin-boundary.md §9): the
//! registry takes contributions after the start.
//!
//! A restored tab whose plugin is still being loaded keeps its location,
//! shows its loading state, and lists when the plugin registers after the
//! first frame; `session.toml` kept the location in the meantime. When the
//! plugin fails, or comes without its provider, every tab that waited
//! opens at Home with the note a restored tab has whose provider is not
//! there. What else a plugin brings is there without a restart too: the
//! badges in a folder that is open, the shortcuts, the settings' values,
//! the connections, the side panel's rows, the preview and the thumbnails
//! of a file nothing showed.

use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use app::{App, Awaited, Command, Config, ExtSettings, ExternalSender};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use ext::{
    API_VERSION, Action, ActionCtx, ActionGroup, ActionId, ActionOutcome, Availability, Badge,
    Capabilities, Color, ColumnDef, Connection, ConnectionSchema, ConnectionSection,
    ConnectionSpec, Connector, DecorateCtx, Decoration, Decorator, Extension, Frame, Level,
    Manifest, PanelSection, Platforms, Points, PreviewDoc, Previewer, Prompts, Provider, Registry,
    RenderRequest, SettingField, SettingKind, SettingValue, SettingsSchema, Shortcut, Text, UiHost,
    Version, async_trait,
};
use model::{IconSize, PaneId, SelectionChange, Tab, ViewMode};
use platform::{ConfigDir, Fake};
use runtime::JobRunner;
use tests::local;
use tests::mem::MemProvider;
use types::{CancelToken, Entry, EntryId, EntryKind, Error, ExtId, Location, ProviderId};
use ui_egui::inspector::Info;
use ui_egui::{EguiHost, Intent, RickUi};
use vfs_rick::Virtual;

const STORE: ProviderId = ProviderId("latestore");
const LATE: ExtId = ExtId("late");

/// What the plugin of a test registers.
type Register = Box<dyn Fn(&mut Registry) -> Result<(), Error> + Send + Sync>;

/// A plugin that registers what its test says.
struct Late {
    manifest: Manifest,
    register: Register,
}

impl Late {
    fn new(
        register: impl Fn(&mut Registry) -> Result<(), Error> + Send + Sync + 'static,
    ) -> Arc<Self> {
        Self::named(LATE, register)
    }

    fn named(
        id: ExtId,
        register: impl Fn(&mut Registry) -> Result<(), Error> + Send + Sync + 'static,
    ) -> Arc<Self> {
        Arc::new(Self {
            manifest: Manifest {
                id,
                name: "Late",
                description: "",
                icon: "",
                version: Version::new(0, 1, 0),
                api_version: API_VERSION,
                requires: Capabilities::empty(),
                points: Points::all(),
                platforms: Platforms::ALL,
                previews: &[],
                markers: &[],
                connections: &[ConnectionSpec {
                    provider: STORE,
                    section: ConnectionSection::Cloud,
                    title: "Late store",
                }],
                commands: &[],
            },
            register: Box::new(register),
        })
    }

    /// The plugin with the provider [`store`] made.
    fn with_store(store: &Arc<MemProvider>) -> Arc<Self> {
        let store = Arc::clone(store);
        Self::new(move |reg| {
            reg.provider(Arc::clone(&store) as Arc<dyn Provider>);
            Ok(())
        })
    }
}

impl Extension for Late {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }
    fn register(&self, reg: &mut Registry) -> Result<(), Error> {
        (self.register)(reg)
    }
}

/// A store with an account `acme` that holds two files and a folder.
fn store() -> Arc<MemProvider> {
    let store = MemProvider::new(STORE, Duration::ZERO);
    store.dir("/acme");
    store.dir("/acme/reports");
    store.file("/acme/a.txt", b"a");
    store.file("/acme/b.txt", b"b");
    Arc::new(store)
}

fn acme() -> Location {
    Location::new(STORE, "/acme")
}

/// The plugin while it is being loaded.
fn awaited() -> Vec<Awaited> {
    vec![Awaited {
        id: LATE.0.to_owned(),
        providers: vec![STORE],
        views: Vec::new(),
    }]
}

struct Window {
    harness: Harness<'static, RickUi>,
    /// Where a loader hands the plugin to the application, as a second
    /// launch hands it its command line.
    loader: ExternalSender,
}

impl Window {
    /// A window over the configuration of `fake`, after its first frames.
    fn new(fake: &Arc<Fake>, extensions: Vec<Arc<dyn Extension>>, awaited: Vec<Awaited>) -> Self {
        let host = Arc::new(EguiHost::new());
        let app = App::with_services(
            Config {
                platform: fake.clone(),
                ui: host.clone(),
                extensions,
                config_dir: Some(fake.config_dir()),
                start: None,
            },
            Prompts::new(),
            Arc::new(ExtSettings::new(&fake.config_dir())),
            awaited,
        );
        let (loader, receiver) = app::external_channel();
        let harness = Harness::builder()
            .with_size(egui::vec2(1200.0, 720.0))
            .build_eframe(move |cc| RickUi::new(app, host, &cc.egui_ctx).with_externals(receiver));
        let mut window = Self { harness, loader };
        window.settle();
        window
    }

    fn app(&self) -> &App {
        self.harness.state().app()
    }

    /// Runs frames until nothing is in flight and a quiet moment passed.
    fn settle(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            for _ in 0..3 {
                self.harness.step();
            }
            if !self.app().is_busy() {
                std::thread::sleep(Duration::from_millis(50));
                self.harness.step();
                if !self.app().is_busy() {
                    return;
                }
            }
            assert!(Instant::now() < deadline, "did not settle");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Runs frames until `done`, or panics with `what`.
    fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while !done(self) {
            assert!(Instant::now() < deadline, "{what}");
            std::thread::sleep(Duration::from_millis(10));
            self.harness.step();
        }
    }

    /// Runs `command` between two frames.
    fn command(&mut self, command: Command) {
        self.loader
            .send(Box::new(move |app, events| app.handle(command, events)));
        self.settle();
    }

    /// The loader hands `plugin` over.
    fn arrive(&mut self, plugin: Arc<Late>) {
        self.hand_over(plugin);
        self.settle();
    }

    /// The same without waiting for what follows from it.
    fn hand_over(&mut self, plugin: Arc<Late>) {
        self.loader.send(Box::new(move |app, events| {
            app.extension_arrived(&*plugin, events);
        }));
        self.harness.step();
    }

    /// Opens the Preview tab.
    fn open_preview(&mut self) {
        let window = self.app().model().focused_window;
        self.command(Command::TogglePreview {
            window,
            fraction: 0.5,
        });
    }

    /// The loader says that the plugin does not load.
    fn fail(&mut self) {
        self.loader
            .send(Box::new(|app, events| app.extension_failed(LATE.0, events)));
        self.settle();
    }

    fn pane(&self) -> PaneId {
        self.app().model().focused
    }

    fn tab(&self) -> &Tab {
        self.app()
            .model()
            .active_tab(self.pane())
            .map_or_else(|| panic!("no tab"), |(_, tab)| tab)
    }

    fn names(&self) -> Vec<String> {
        self.tab().listing.rows().map(|e| e.name.clone()).collect()
    }

    fn id(&self, name: &str) -> EntryId {
        self.tab()
            .entries()
            .find(|e| e.name == name)
            .map_or_else(|| panic!("no {name}"), |e| e.id)
    }

    fn navigate(&mut self, to: Location) {
        let pane = self.pane();
        self.command(Command::Navigate { pane, to });
    }

    fn select(&mut self, name: &str) {
        let (pane, id) = (self.pane(), self.id(name));
        self.command(Command::Select {
            pane,
            change: SelectionChange::Set(vec![id]),
        });
    }

    fn save(&mut self) {
        self.harness
            .state_mut()
            .app_mut()
            .save_session()
            .unwrap_or_else(|e| panic!("{e}"));
    }

    /// No notification is shown.
    fn is_silent(&self) {
        let toasts = self.harness.state().toasts();
        assert!(toasts.is_empty(), "{toasts:?}");
    }

    /// The locations of the tabs, as `session.toml` holds them.
    fn on_disk(&self) -> Vec<Location> {
        let text = fs::read_to_string(self.app().session_path()).unwrap_or_default();
        let session: model::Session = toml::from_str(&text).unwrap_or_default();
        session
            .windows
            .iter()
            .flat_map(|w| &w.workspaces)
            .flat_map(|ws| &ws.panes)
            .flat_map(|pane| &pane.tabs)
            .map(|tab| tab.location.clone())
            .collect()
    }

    /// The locations of the tabs in the model, tab by tab.
    fn locations(&self) -> Vec<(Location, Option<String>)> {
        let model = self.app().model();
        model
            .all_panes()
            .iter()
            .filter_map(|pane| model.active_tab(*pane))
            .map(|(_, tab)| (tab.location.clone(), tab.note.clone()))
            .collect()
    }
}

fn fake() -> Arc<Fake> {
    Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")))
}

/// Leaves a session behind whose focused tab is in the store with `b.txt`
/// selected, beside `others`.
fn leave_a_tab_in_the_store(fake: &Arc<Fake>, others: &[Location]) {
    let mut window = Window::new(fake, vec![Late::with_store(&store())], Vec::new());
    for (at, location) in others.iter().enumerate() {
        if at == 0 {
            window.navigate(location.clone());
        } else {
            window.command(Command::NewTab(location.clone()));
        }
    }
    if others.is_empty() {
        window.navigate(acme());
    } else {
        window.command(Command::NewTab(acme()));
    }
    window.select("b.txt");
    window.save();
}

fn home(fake: &Fake) -> Location {
    local(&fake.home_dir())
}

/// The acceptance test of issue 391.
#[test]
fn a_restored_tab_waits_for_its_plugin_and_lists_when_it_comes() {
    let fake = fake();
    leave_a_tab_in_the_store(&fake, &[]);

    let mut window = Window::new(&fake, Vec::new(), awaited());
    assert_eq!(window.tab().location, acme(), "the tab waits where it was");
    assert_eq!(window.tab().note, None);
    assert_eq!(window.tab().failure, None);
    assert!(!window.tab().listing.complete);
    assert!(
        window.harness.query_by_label("Reading folder…").is_some(),
        "it shows its loading state"
    );
    window.is_silent();

    // The session is written while it waits, for a change of its own.
    let writes = window.app().session_writes();
    let pane = window.pane();
    window.command(Command::SetView {
        pane,
        mode: ViewMode::List,
    });
    window.until("the session is written", |w| {
        w.app().session_writes() > writes
    });
    assert_eq!(window.on_disk(), [acme()]);
    // F5 finds nothing to list and says nothing.
    window.command(Command::Refresh(pane));
    window.is_silent();

    window.arrive(Late::with_store(&store()));
    assert_eq!(window.names(), ["reports", "a.txt", "b.txt"]);
    assert_eq!(window.tab().location, acme());
    assert_eq!(window.tab().note, None);
    assert!(window.tab().listing.complete);
    let selected: Vec<&str> = window.tab().selected().map(|e| e.name.as_str()).collect();
    assert_eq!(selected, ["b.txt"], "the selection came along");
    assert!(window.harness.query_by_label("Reading folder…").is_none());
    window.is_silent();
}

/// Every tab that waited goes Home with a note, those that are not shown
/// too, and the others stay.
#[test]
fn tabs_open_at_home_when_their_plugin_fails() {
    let fake = fake();
    let folder = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let reports = Location::new(STORE, "/acme/reports");
    leave_a_tab_in_the_store(&fake, &[reports.clone(), local(folder.path())]);

    let mut window = Window::new(&fake, Vec::new(), awaited());
    assert_eq!(
        window.locations(),
        [
            (reports, None),
            (local(folder.path()), None),
            (acme(), None)
        ]
    );
    window.fail();
    let note = |path: &str| {
        Some(format!(
            "latestore is not available; opened Home instead of {path}"
        ))
    };
    assert_eq!(
        window.locations(),
        [
            (home(&fake), note("/acme/reports")),
            (local(folder.path()), None),
            (home(&fake), note("/acme")),
        ]
    );
    assert!(window.tab().listing.complete, "Home is listed");
    assert_eq!(window.tab().history.back.len(), 0);
    // As without the wait: nothing but the notes.
    window.is_silent();
}

/// The same for a plugin that comes but is refused, which is told, and for
/// one that comes without the provider its manifest named.
#[test]
fn a_plugin_that_comes_without_its_provider_ends_the_wait() {
    for (plugin, toasts) in [
        (
            Late::new(|_| Err(Error::Unsupported("no key"))),
            vec![(
                Level::Error,
                "Extension late refused: unsupported: no key".to_owned(),
            )],
        ),
        (Late::new(|_| Ok(())), Vec::new()),
    ] {
        let fake = fake();
        leave_a_tab_in_the_store(&fake, &[]);
        let mut window = Window::new(&fake, Vec::new(), awaited());
        window.arrive(plugin);
        assert_eq!(window.tab().location, home(&fake));
        assert!(window.tab().note.is_some());
        assert_eq!(window.harness.state().toasts(), toasts);
    }
}

/// Going to a place of the plugin while it is loaded waits as well, and a
/// tab that has left it is not moved.
#[test]
fn a_tab_waits_wherever_it_came_from_and_only_while_it_is_there() {
    let fake = fake();
    let mut window = Window::new(&fake, Vec::new(), awaited());
    window.navigate(local(&fake.home_dir().join("nowhere")));
    assert!(window.tab().failure.is_some());
    window.navigate(acme());
    assert_eq!(window.tab().failure, None, "that was the folder before");
    assert!(!window.tab().listing.complete);
    window.is_silent();
    let folder = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    window.navigate(local(folder.path()));
    window.fail();
    assert_eq!(window.tab().location, local(folder.path()));
    assert_eq!(window.tab().note, None);
    // Back does not lead to where nothing is.
    assert!(
        window
            .tab()
            .history
            .back
            .iter()
            .all(|step| step.location != acme())
    );
}

/// What does not list goes as well: the Preview tab's own location, from
/// which a window opens, and the steps back of a tab that was closed.
#[test]
fn nothing_leads_to_a_plugin_that_failed() {
    let fake = fake();
    leave_a_tab_in_the_store(&fake, &[]);
    let mut window = Window::new(&fake, Vec::new(), awaited());
    window.open_preview();
    let folder = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    window.command(Command::NewTab(acme()));
    window.navigate(local(folder.path()));
    let model = window.app().model();
    let closed = model
        .active_tab(model.focused)
        .map_or_else(|| panic!("no tab"), |(id, _)| id);
    window.command(Command::CloseTab(closed));
    window.fail();

    let model = window.app().model();
    let left: Vec<&Location> = model
        .panes()
        .flat_map(|(_, pane)| pane.tabs())
        .filter_map(|id| Some(&model.tab(*id)?.location))
        .collect();
    assert_eq!(left.len(), 2);
    assert!(left.iter().all(|at| **at == home(&fake)), "{left:?}");

    let into = model.focused_window;
    window.command(Command::ReopenWorkspace(into));
    assert_eq!(window.tab().location, local(folder.path()));
    assert_eq!(window.tab().history.back.len(), 0);
}

/// A layout opened while the plugin is loaded waits as the session does.
#[test]
fn the_tabs_of_a_layout_wait_too() {
    let fake = fake();
    {
        let mut window = Window::new(&fake, vec![Late::with_store(&store())], Vec::new());
        window.navigate(acme());
        window.command(Command::SaveLayout("Work".into()));
    }
    let mut window = Window::new(&fake, Vec::new(), awaited());
    window.command(Command::SwitchLayout(Some("Work".into())));
    assert_eq!(window.tab().location, acme());
    assert_eq!(window.tab().note, None);
    window.arrive(Late::with_store(&store()));
    assert_eq!(window.names(), ["reports", "a.txt", "b.txt"]);
}

/// A view under `rick://` is waited for by its name, and one nobody waited
/// for lists where it was found missing.
#[test]
fn a_view_lists_when_it_comes() {
    let fake = fake();
    let place = Location::new(ProviderId::RICK, "/acme");
    let plugin = || {
        Late::new(|reg| {
            reg.view("acme", store() as Arc<dyn Provider>);
            Ok(())
        })
    };
    let mut window = Window::new(
        &fake,
        Vec::new(),
        vec![Awaited {
            id: LATE.0.to_owned(),
            providers: Vec::new(),
            views: vec!["acme".to_owned()],
        }],
    );
    window.navigate(place.clone());
    assert!(!window.tab().listing.complete);
    assert_eq!(window.tab().failure, None);
    window.arrive(plugin());
    assert_eq!(window.names(), ["reports", "a.txt", "b.txt"]);

    let mut window = Window::new(&self::fake(), Vec::new(), Vec::new());
    window.navigate(place);
    assert!(window.tab().failure.is_some());
    window.arrive(plugin());
    assert_eq!(window.names(), ["reports", "a.txt", "b.txt"]);
    assert_eq!(window.tab().failure, None);
}

/// A plugin may bring a view with the badges for it, as the trash does:
/// a pane that shows it already asks about each entry once.
#[test]
fn a_view_that_comes_with_its_badges_is_decorated_once() {
    let mut window = Window::new(&fake(), Vec::new(), Vec::new());
    window.navigate(Location::new(ProviderId::RICK, "/acme"));
    let badges = Arc::new(Badges::of(ProviderId::RICK));
    let theirs = Arc::clone(&badges);
    window.arrive(Late::new(move |reg| {
        reg.view("acme", store() as Arc<dyn Provider>);
        reg.decorator(Arc::clone(&theirs) as Arc<dyn Decorator>);
        Ok(())
    }));
    assert_eq!(window.names(), ["reports", "a.txt", "b.txt"]);
    assert_eq!(window.tab().decorations.len(), 3);
    assert_eq!(badges.asked.load(Ordering::SeqCst), 3);
}

/// A pinned file is a folder in the Favorites while nothing can examine
/// it, and a file when its plugin comes.
#[test]
fn the_favorites_know_a_pinned_file_when_its_plugin_comes() {
    let mut window = Window::new(&fake(), Vec::new(), awaited());
    window.command(Command::Pin {
        items: vec![Location::new(STORE, "/acme/a.txt")],
        at: None,
    });
    window.navigate(Virtual::Favorites.location());
    let kind = |w: &Window| {
        let mut entries = w.tab().entries().filter(|e| e.name == "a.txt");
        entries.next().map(|e| e.kind.clone())
    };
    assert_eq!(kind(&window), Some(EntryKind::Dir));
    window.arrive(Late::with_store(&store()));
    window.until("it is a file", |w| kind(w) == Some(EntryKind::File));
}

/// Badges every entry of a provider and counts what it was asked about.
struct Badges {
    provider: ProviderId,
    asked: AtomicUsize,
}

impl Badges {
    fn of(provider: ProviderId) -> Self {
        Self {
            provider,
            asked: AtomicUsize::new(0),
        }
    }
}

impl Decorator for Badges {
    fn id(&self) -> ExtId {
        LATE
    }
    fn applies_to(&self, loc: &Location) -> bool {
        loc.provider == self.provider
    }
    fn columns(&self) -> &[ColumnDef] {
        &[]
    }
    fn decorate(&self, entries: &[Entry], _: &DecorateCtx) -> Vec<(EntryId, Decoration)> {
        self.asked.fetch_add(entries.len(), Ordering::SeqCst);
        entries
            .iter()
            .map(|entry| {
                let decoration = Decoration {
                    badge: Some(Badge {
                        glyph: "L",
                        color: Color::rgb(0x2E, 0x7D, 0x32),
                    }),
                    ..Decoration::default()
                };
                (entry.id, decoration)
            })
            .collect()
    }
    fn panel(&self, _: &Entry) -> Option<PanelSection> {
        None
    }
    fn invalidates_on(&self, _: &Location) -> Vec<Location> {
        Vec::new()
    }
    fn invalidate(&self, _: &Location) {}
}

/// An action with a shortcut of its own.
struct Greet;

impl Action for Greet {
    fn id(&self) -> ActionId {
        ActionId("late.greet")
    }
    fn label(&self) -> String {
        "Greet".to_owned()
    }
    fn group(&self) -> ActionGroup {
        ActionGroup::Core
    }
    fn default_shortcut(&self) -> Option<Shortcut> {
        "Mod+Alt+J".parse().ok()
    }
    fn availability(&self, _: &ActionCtx) -> Availability {
        Availability::Enabled
    }
    fn run(&self, _: ActionCtx, _: &JobRunner, ui: &dyn UiHost) -> Result<ActionOutcome, Error> {
        ui.notify(Level::Info, "hello");
        Ok(ActionOutcome::Done)
    }
}

/// Shows the files it scores, by their first bytes alone, as the plugin
/// for icons does.
struct Shows {
    id: ExtId,
    begins: &'static [u8],
    score: u8,
    opened: AtomicUsize,
    /// Its document waits while this is set.
    held: AtomicBool,
}

impl Shows {
    fn new(id: ExtId, begins: &'static [u8], score: u8) -> Arc<Self> {
        Arc::new(Self {
            id,
            begins,
            score,
            opened: AtomicUsize::new(0),
            held: AtomicBool::new(false),
        })
    }

    fn opened(&self) -> usize {
        self.opened.load(Ordering::SeqCst)
    }

    /// The plugin that registers it.
    fn plugin(self: &Arc<Self>) -> Arc<Late> {
        let this = Arc::clone(self);
        Late::named(self.id, move |reg| {
            reg.previewer(Arc::clone(&this) as Arc<dyn Previewer>);
            Ok(())
        })
    }
}

#[async_trait]
impl Previewer for Shows {
    fn id(&self) -> ExtId {
        self.id
    }
    fn score(&self, entry: &Entry, sniff: &[u8]) -> u8 {
        u8::from(entry.kind == EntryKind::File && sniff.starts_with(self.begins)) * self.score
    }
    async fn open(
        &self,
        _: &Location,
        _: Arc<dyn Provider>,
        _: CancelToken,
    ) -> Result<Box<dyn PreviewDoc>, Error> {
        self.opened.fetch_add(1, Ordering::SeqCst);
        while self.held.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        Ok(Box::new(Picture))
    }
}

struct Picture;

impl PreviewDoc for Picture {
    fn pages(&self) -> Option<usize> {
        None
    }
    fn render(&mut self, _: usize, _: RenderRequest) -> Result<Frame, Error> {
        Ok(Frame::Rgba {
            width: 2,
            height: 2,
            data: vec![0x80; 16].into(),
        })
    }
    fn text_layer(&self) -> Option<&ext::TextLayer> {
        None
    }
    fn sections(&self) -> Vec<ext::InfoSection> {
        Vec::new()
    }
    fn status(&self) -> Vec<String> {
        Vec::new()
    }
    fn controls(&self) -> Vec<ext::PreviewControl> {
        Vec::new()
    }
    fn set_control(&mut self, _: ext::ControlId, _: ext::ControlValue) -> Result<(), Error> {
        Ok(())
    }
    fn transport(&mut self) -> Option<&mut dyn ext::Transport> {
        None
    }
}

/// Remembers the connections it was told.
#[derive(Default)]
struct Accounts(Mutex<Vec<String>>);

#[async_trait]
impl Connector for Accounts {
    fn provider(&self) -> ProviderId {
        STORE
    }
    fn schema(&self) -> ConnectionSchema {
        ConnectionSchema {
            title: Text("Late store"),
            fields: Vec::new(),
        }
    }
    fn update(&self, connections: Vec<Connection>) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) =
            connections.into_iter().map(|c| c.name).collect();
    }
    async fn connect(&self, _: &str) -> Result<(), Error> {
        Ok(())
    }
    fn disconnect(&self, _: &str) {}
    fn is_connected(&self, _: &str) -> bool {
        true
    }
}

/// A folder with a file nothing shows and a folder with one file.
fn folder() -> tempfile::TempDir {
    let folder = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let write = |path: &Path| fs::write(path, "late").unwrap_or_else(|e| panic!("{e}"));
    write(&folder.path().join("a.late"));
    fs::create_dir(folder.path().join("sub")).unwrap_or_else(|e| panic!("{e}"));
    write(&folder.path().join("sub/inner.txt"));
    folder
}

/// The folders that are open get the plugin's badges, in the subfolders
/// expanded in Tree view too, without being listed again.
#[test]
fn an_open_folder_gets_the_badges_of_a_plugin_that_comes() {
    let folder = folder();
    let mut window = Window::new(&fake(), Vec::new(), Vec::new());
    window.navigate(local(folder.path()));
    let pane = window.pane();
    window.command(Command::SetView {
        pane,
        mode: ViewMode::Tree,
    });
    let sub = window.id("sub");
    window.command(Command::TreeExpand { pane, id: sub });
    assert!(window.tab().decorations.is_empty());

    let badges = Arc::new(Badges::of(ProviderId::LOCAL));
    let theirs = Arc::clone(&badges);
    window.arrive(Late::new(move |reg| {
        reg.decorator(Arc::clone(&theirs) as Arc<dyn Decorator>);
        Ok(())
    }));
    for name in ["a.late", "sub", "inner.txt"] {
        let id = window.id(name);
        let badge = window.tab().decorations.get(&id).map(|d| d.badge.is_some());
        assert_eq!(badge, Some(true), "{name}");
    }
    assert_eq!(
        badges.asked.load(Ordering::SeqCst),
        3,
        "each asked about once"
    );

    // And it stays one of the pane's decorators.
    fs::write(folder.path().join("new.txt"), "x").unwrap_or_else(|e| panic!("{e}"));
    window.until("the new file is badged", |w| {
        w.tab()
            .entries()
            .find(|e| e.name == "new.txt")
            .is_some_and(|e| w.tab().decorations.contains_key(&e.id))
    });
}

/// The rest of what a plugin brings is there as if it had been there at
/// the start.
#[test]
fn actions_settings_and_connections_of_a_plugin_that_comes_are_there() {
    let fake = fake();
    let config = fake.config_dir();
    fs::create_dir_all(&config).unwrap_or_else(|e| panic!("{e}"));
    fs::write(
        config.join("rick.toml"),
        "[[connections]]\nprovider = \"latestore\"\nname = \"acme\"\n",
    )
    .unwrap_or_else(|e| panic!("{e}"));
    fs::write(config.join("late.toml"), "limit = 7\n").unwrap_or_else(|e| panic!("{e}"));
    let mut window = Window::new(&fake, Vec::new(), awaited());
    assert_eq!(window.app().model().cloud.len(), 0);

    let (accounts, store) = (Arc::new(Accounts::default()), store());
    let theirs = Arc::clone(&accounts);
    window.arrive(Late::new(move |reg| {
        reg.provider(Arc::clone(&store) as Arc<dyn Provider>);
        reg.connector(Arc::clone(&theirs) as Arc<dyn Connector>);
        reg.action(Arc::new(Greet));
        reg.settings(SettingsSchema {
            ext: LATE,
            fields: vec![SettingField {
                key: "limit",
                label: Text("Limit"),
                kind: SettingKind::Integer {
                    default: 5,
                    min: 1,
                    max: 10,
                },
            }],
        });
        Ok(())
    }));
    let app = window.app();
    assert_eq!(
        *accounts.0.lock().unwrap_or_else(PoisonError::into_inner),
        ["acme"],
        "the connector knows its connections"
    );
    assert_eq!(
        app.ext_settings().get(LATE.0, "limit"),
        Some(SettingValue::Integer(7)),
        "the value of the settings file"
    );
    assert_eq!(app.model().cloud_providers, [STORE]);
    let rows: Vec<&str> = app.model().cloud.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(rows, ["acme"], "the side panel lists its account");
    assert_eq!(app.plugin_schemes(LATE.0), ["latestore://"]);
    assert_eq!(
        app.action_extension(ActionId("late.greet")).map(|m| m.id),
        Some(LATE)
    );
    assert!(
        window
            .harness
            .state()
            .keys()
            .text_for(Intent::Action(ActionId("late.greet")))
            .is_some()
    );
    window.harness.key_press_modifiers(
        egui::Modifiers::COMMAND | egui::Modifiers::ALT,
        egui::Key::J,
    );
    window.settle();
    assert_eq!(
        window.harness.state().toasts(),
        [(Level::Info, "hello".to_owned())],
        "its shortcut runs it"
    );
}

/// The preview that found nobody to show the file is opened again, and
/// the thumbnail that found nobody to draw it is asked for again.
#[test]
fn a_file_nothing_showed_is_shown_by_a_plugin_that_comes() {
    let folder = folder();
    let mut window = Window::new(&fake(), Vec::new(), Vec::new());
    window.navigate(local(folder.path()));
    let pane = window.pane();
    window.command(Command::SetView {
        pane,
        mode: ViewMode::Icons(IconSize::Medium),
    });
    window.open_preview();
    window.select("a.late");
    window.until("the card says that nothing shows it", |w| {
        w.harness
            .query_by_label_contains("no previewer for .late")
            .is_some()
    });
    assert_eq!(window.harness.state().thumbnails().ready(), 0);

    window.arrive(Shows::new(LATE, b"late", 200).plugin());
    window.until("the preview shows it", |w| {
        w.harness
            .query_by_label_contains("no previewer for .late")
            .is_none()
            && w.harness.state().preview_info() == Info::Unpinned
    });
    window.until("the thumbnail is drawn", |w| {
        w.harness.state().thumbnails().ready() == 1
    });
}

const PLAIN: ExtId = ExtId("plain");

/// A window with the preview of `a.late` open, in `plain`'s hands.
fn previewed(folder: &Path, plain: &Arc<Shows>) -> Window {
    let mut window = Window::new(&fake(), vec![plain.plugin()], Vec::new());
    window.navigate(local(folder));
    window.open_preview();
    window.select("a.late");
    window.until("it is open", |_| plain.opened() == 1);
    window
}

/// A plugin that knows the file by its content takes the preview over from
/// one that shows it for want of a better.
#[test]
fn a_previewer_that_comes_takes_over_what_it_shows_better() {
    let folder = folder();
    let plain = Shows::new(PLAIN, b"", 40);
    let mut window = previewed(folder.path(), &plain);
    let worse = Shows::new(ExtId("worse"), b"", 20);
    window.arrive(worse.plugin());
    let better = Shows::new(LATE, b"late", 200);
    window.arrive(better.plugin());
    window.until("the better one opens it", |_| better.opened() == 1);
    assert_eq!((plain.opened(), worse.opened()), (1, 0));
}

/// The same when the preview was still being opened.
#[test]
fn a_preview_under_way_is_opened_again_by_a_better_previewer() {
    let folder = folder();
    let plain = Shows::new(PLAIN, b"", 40);
    plain.held.store(true, Ordering::SeqCst);
    let mut window = Window::new(&fake(), vec![plain.plugin()], Vec::new());
    window.navigate(local(folder.path()));
    window.open_preview();
    let (pane, id) = (window.pane(), window.id("a.late"));
    window.loader.send(Box::new(move |app, events| {
        let change = SelectionChange::Set(vec![id]);
        app.handle(Command::Select { pane, change }, events);
    }));
    window.until("it is being opened", |_| plain.opened() == 1);
    let better = Shows::new(LATE, b"late", 200);
    window.hand_over(better.plugin());
    assert_eq!(better.opened(), 0);
    plain.held.store(false, Ordering::SeqCst);
    window.until("the better one opens it", |_| better.opened() == 1);
    window.settle();
    assert_eq!((plain.opened(), better.opened()), (1, 1));
}

/// A previewer the user named stays, whatever comes.
#[test]
fn a_previewer_the_user_named_keeps_the_preview() {
    let folder = folder();
    let plain = Shows::new(PLAIN, b"", 40);
    let mut window = previewed(folder.path(), &plain);
    let pane = window.pane();
    window.command(Command::PreviewWith {
        pane,
        previewer: PLAIN,
    });
    window.until("it is opened with it", |_| plain.opened() == 2);
    window.settle();
    let better = Shows::new(LATE, b"late", 200);
    window.arrive(better.plugin());
    assert_eq!((plain.opened(), better.opened()), (2, 0));
}
