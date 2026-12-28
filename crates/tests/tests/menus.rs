//! Acceptance (issue 60, context menu): the file menu's groups in the
//! spec's order with Open, Edit, Change and Info, the *Copy as* submenu,
//! the empty area's menu with Select all, Refresh and Folder properties,
//! and the card at least 260 px wide. And (issue 391) the entries of a plugin Rick has
//! never heard of, where its actions ask to stand.

use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use platform::{ConfigDir, Fake};
use tests::local;
use ui_egui::{EguiHost, RickUi};

fn harness(start: &Path) -> Harness<'static, RickUi> {
    harness_with(start, Vec::new())
}

fn harness_with(
    start: &Path,
    extensions: Vec<Arc<dyn ext::Extension>>,
) -> Harness<'static, RickUi> {
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let host = Arc::new(EguiHost::new());
    let app = app::App::new(app::Config {
        platform: fake.clone(),
        ui: host.clone(),
        extensions,
        config_dir: Some(fake.config_dir()),
        start: Some(local(start)),
    });
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1200.0, 700.0))
        .build_eframe(move |cc| RickUi::new(app, host, &cc.egui_ctx));
    settle(&mut harness);
    harness
}

/// Runs frames until the app has nothing in flight and a quiet moment
/// passed.
fn settle(harness: &mut Harness<'_, RickUi>) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        for _ in 0..3 {
            harness.step();
        }
        if !harness.state().app().is_busy() {
            std::thread::sleep(Duration::from_millis(50));
            harness.step();
            if !harness.state().app().is_busy() {
                break;
            }
        }
        assert!(Instant::now() < deadline, "did not settle");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Steps frames until `done` holds, within `limit`.
fn step_until(
    harness: &mut Harness<'_, RickUi>,
    limit: Duration,
    mut done: impl FnMut(&Harness<'_, RickUi>) -> bool,
) -> bool {
    let deadline = Instant::now() + limit;
    while !done(harness) {
        if Instant::now() > deadline {
            return false;
        }
        harness.step();
        std::thread::sleep(Duration::from_millis(5));
    }
    true
}

fn click_at(harness: &mut Harness<'_, RickUi>, at: egui::Pos2, button: egui::PointerButton) {
    harness.event(egui::Event::PointerMoved(at));
    harness.step();
    for pressed in [true, false] {
        harness.event(egui::Event::PointerButton {
            pos: at,
            button,
            pressed,
            modifiers: egui::Modifiers::default(),
        });
        harness.step();
    }
    harness.step();
    harness.step();
}

fn tree() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    fs::write(dir.path().join("notes.md"), "# Day one\n").unwrap_or_else(|e| panic!("{e}"));
    fs::write(dir.path().join("plan.txt"), "plan").unwrap_or_else(|e| panic!("{e}"));
    fs::create_dir(dir.path().join("sub")).unwrap_or_else(|e| panic!("{e}"));
    dir
}

/// The vertical centre of the one widget named `label`.
fn y_of(harness: &Harness<'_, RickUi>, label: &str) -> f32 {
    harness.get_by_label(label).rect().center().y
}

#[test]
fn a_files_menu_has_the_groups_in_the_specs_order_on_a_card() {
    let dir = tree();
    let mut harness = harness(dir.path());
    let row = harness.get_by_label("notes.md").rect().center();
    click_at(&mut harness, row, egui::PointerButton::Secondary);
    // Open, Edit with its Copy as submenu, Change with the destructive
    // pair, Info: top to bottom.
    let order = [
        "Open",
        "Cut",
        "Copy",
        "Copy as ⏵",
        "Rename",
        "Move to trash",
        "Delete permanently",
        "Properties",
    ];
    let ys: Vec<f32> = order.iter().map(|l| y_of(&harness, l)).collect();
    assert!(ys.windows(2).all(|w| w[0] < w[1]), "{ys:?}");
    // 30 px entries on a card at least 260 px wide (the entries fill it
    // inside its 7 px padding).
    let properties = harness.get_by_label("Properties").rect();
    assert!(
        (properties.height() - 30.0).abs() < 1.0,
        "{}",
        properties.height()
    );
    assert!(properties.width() > 245.0, "{}", properties.width());
    // The entries' shortcuts are there, read with the key map's spelling.
    harness.get_by_label("Copy as ⏵").hover();
    harness.step();
    harness.step();
    harness.get_by_label_contains("Path and name");
    // Escape closes the menu.
    harness.key_press(egui::Key::Escape);
    harness.step();
    harness.step();
    assert!(harness.query_by_label("Delete permanently").is_none());
}

#[test]
fn the_empty_areas_menu_selects_all_refreshes_and_opens_the_folders_properties() {
    let dir = tree();
    let mut harness = harness(dir.path());
    let pane = harness.state().app().model().focused;
    let tab = harness
        .state()
        .app()
        .model()
        .active_tab(pane)
        .map_or_else(|| panic!("no tab"), |(id, _)| id);
    let toolbar = harness
        .state()
        .toolbar_row(tab)
        .unwrap_or_else(|| panic!("no toolbar"));
    let last = harness.get_by_label("sub").rect();
    let empty = egui::pos2(toolbar.center().x, last.bottom() + 120.0);
    click_at(&mut harness, empty, egui::PointerButton::Secondary);
    for label in [
        "New folder",
        "New file",
        "Select all",
        "Refresh",
        "Folder properties",
    ] {
        harness.get_by_label(label);
    }
    assert!(harness.query_by_label("Rename").is_none(), "a file's entry");
    let select_all = harness.get_by_label("Select all").rect().center();
    click_at(&mut harness, select_all, egui::PointerButton::Primary);
    settle(&mut harness);
    assert_eq!(
        harness
            .state()
            .app()
            .model()
            .active_tab(pane)
            .map(|(_, t)| t.selection.len()),
        Some(3)
    );
    // Folder properties: the dialogue of the folder itself.
    click_at(&mut harness, empty, egui::PointerButton::Secondary);
    let properties = harness.get_by_label("Folder properties").rect().center();
    click_at(&mut harness, properties, egui::PointerButton::Primary);
    let name = dir
        .path()
        .file_name()
        .map_or_default(|n| n.to_string_lossy().into_owned());
    assert!(
        step_until(&mut harness, Duration::from_secs(5), |h| {
            h.state()
                .properties()
                .info()
                .is_some_and(|info| info.entry.name == name)
        }),
        "the folder's Properties dialogue"
    );
}

/// How many entries each run of an action was given, with its id.
type Ran = Arc<Mutex<Vec<(&'static str, usize)>>>;

/// An action that is always there and only notes that it ran.
struct Declared {
    id: &'static str,
    label: &'static str,
    icon: &'static str,
    group: ext::ActionGroup,
    place: Option<ext::MenuPlace>,
    role: Option<ext::ActionRole>,
    ran: Ran,
    together: Option<Arc<Questions>>,
}

/// Answers for all actions of a plugin at once, and counts how often.
/// The switch is that of [`Now`].
#[derive(Default)]
struct Questions(AtomicUsize, AtomicBool);

/// An action that applies while its switch is on, and answers for itself.
struct Now(Arc<Questions>);

impl ext::Action for Now {
    fn id(&self) -> ext::ActionId {
        ext::ActionId("s.now")
    }
    fn label(&self) -> ext::Text {
        ext::Text("Now and then")
    }
    fn group(&self) -> ext::ActionGroup {
        ext::ActionGroup::Core
    }
    fn menu_place(&self) -> Option<ext::MenuPlace> {
        Some(ext::MenuPlace::Change)
    }
    fn default_shortcut(&self) -> Option<ext::Shortcut> {
        None
    }
    fn availability(&self, _: &ext::ActionCtx) -> ext::Availability {
        if self.0.1.load(Ordering::Relaxed) {
            ext::Availability::Enabled
        } else {
            ext::Availability::Hidden
        }
    }
    fn run(
        &self,
        _: ext::ActionCtx,
        _: &ext::JobRunner,
        _: &dyn ext::UiHost,
    ) -> Result<ext::ActionOutcome, types::Error> {
        Ok(ext::ActionOutcome::Done)
    }
}

impl ext::Together for Questions {
    fn availabilities(
        &self,
        actions: &[ext::ActionId],
        _: &ext::ActionCtx,
    ) -> Vec<ext::Availability> {
        self.0.fetch_add(1, Ordering::Relaxed);
        vec![ext::Availability::Enabled; actions.len()]
    }
}

impl ext::Action for Declared {
    fn id(&self) -> ext::ActionId {
        ext::ActionId(self.id)
    }
    fn label(&self) -> ext::Text {
        ext::Text(self.label)
    }
    fn group(&self) -> ext::ActionGroup {
        self.group
    }
    fn icon(&self) -> &'static str {
        self.icon
    }
    fn menu_place(&self) -> Option<ext::MenuPlace> {
        self.place
    }
    /// In the application menu, too, where the questions are counted.
    fn app_menu(&self) -> bool {
        self.together.is_some()
    }
    fn role(&self) -> Option<ext::ActionRole> {
        self.role
    }
    fn default_shortcut(&self) -> Option<ext::Shortcut> {
        None
    }
    fn availability(&self, _ctx: &ext::ActionCtx) -> ext::Availability {
        assert!(self.together.is_none(), "{} asked by itself", self.id);
        ext::Availability::Enabled
    }
    fn together(&self) -> Option<Arc<dyn ext::Together>> {
        self.together.clone().map(|together| together as _)
    }
    fn run(
        &self,
        ctx: ext::ActionCtx,
        _jobs: &ext::JobRunner,
        _ui: &dyn ext::UiHost,
    ) -> Result<ext::ActionOutcome, types::Error> {
        self.ran
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((self.id, ctx.selection.len()));
        Ok(ext::ActionOutcome::Done)
    }
}

/// A plugin nobody knows, with an action for each place and two submenus;
/// the one without a place renames several entries.
struct Stranger(ext::Manifest, Ran, &'static str, Option<Arc<Questions>>);

impl Stranger {
    fn new(ran: &Ran) -> Self {
        Self::renaming_as("s.unplaced", ran)
    }

    /// With `id` for the action that renames several entries.
    fn renaming_as(id: &'static str, ran: &Ran) -> Self {
        let manifest = ext::Manifest {
            id: types::ExtId("stranger"),
            name: "Stranger",
            description: "",
            icon: "",
            version: ext::Version::new(0, 1, 0),
            api_version: ext::API_VERSION,
            requires: ext::Capabilities::empty(),
            points: ext::Points::ACTION,
            platforms: ext::Platforms::ALL,
            previews: &[],
            markers: &[],
            permissions: &[],
            connections: &[],
            commands: &[],
        };
        Self(manifest, Arc::clone(ran), id, None)
    }
}

impl ext::Extension for Stranger {
    fn manifest(&self) -> &ext::Manifest {
        &self.0
    }
    fn register(&self, reg: &mut ext::Registry) -> Result<(), types::Error> {
        use ext::{ActionGroup, MenuPlace, Text};
        let tools = ActionGroup::Extension {
            label: Text("Tools"),
            icon: "WRENCH",
        };
        let alone = ActionGroup::Extension {
            label: Text("Alone"),
            icon: "ROCKET",
        };
        for (id, label, icon, group, place) in [
            (self.2, "Unplaced", "STAR", ActionGroup::Core, None),
            (
                "s.change",
                "Shuffle",
                "STAR",
                ActionGroup::Core,
                Some(MenuPlace::Change),
            ),
            (
                "s.open",
                "Look at",
                "STAR",
                ActionGroup::Core,
                Some(MenuPlace::Open),
            ),
            (
                "s.folder",
                "Go in",
                "STAR",
                ActionGroup::Core,
                Some(MenuPlace::Folder),
            ),
            ("s.one", "First tool", "", tools, None),
            // A place is not asked of an action with a submenu.
            ("s.two", "Second tool", "", tools, Some(MenuPlace::Open)),
            ("s.alone", "Lift off", "", alone, None),
        ] {
            reg.action(Arc::new(Declared {
                id,
                label,
                icon,
                group,
                place,
                role: (id == self.2).then_some(ext::ActionRole::RenameSeveral),
                ran: Arc::clone(&self.1),
                together: self.3.clone(),
            }));
        }
        if let Some(questions) = &self.3 {
            reg.action(Arc::new(Now(Arc::clone(questions))));
        }
        Ok(())
    }
}

/// A plugin whose one entry has a very long name.
struct Wordy(Stranger);

const WORDY: &str = "Turn everything in this folder into one very long list of the names of all \
                     the things that are in it";

impl ext::Extension for Wordy {
    fn manifest(&self) -> &ext::Manifest {
        self.0.manifest()
    }
    fn register(&self, reg: &mut ext::Registry) -> Result<(), types::Error> {
        reg.action(Arc::new(Declared {
            id: "s.wordy",
            label: WORDY,
            icon: "STAR",
            group: ext::ActionGroup::Core,
            place: Some(ext::MenuPlace::Open),
            role: None,
            ran: Arc::clone(&self.0.1),
            together: None,
        }));
        Ok(())
    }
}

/// A menu is as wide as its longest entry needs and no label of Rick's own
/// is cut; only a name from outside is, where the card would grow past
/// 400 px (specs/gui-look.md *Controls*).
#[test]
fn a_menu_is_as_wide_as_it_needs_and_only_a_name_from_outside_is_cut() {
    fn cut(shape: &egui::Shape, within: egui::Rect, found: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(text) if within.contains(text.pos) && text.galley.elided => {
                found.push(text.galley.job.text.clone());
            }
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| cut(s, within, found)),
            _ => {}
        }
    }
    let dir = tree();
    for wordy in [false, true] {
        let extensions: Vec<Arc<dyn ext::Extension>> = if wordy {
            vec![Arc::new(Wordy(Stranger::new(&Ran::default())))]
        } else {
            Vec::new()
        };
        let mut harness = harness_with(dir.path(), extensions);
        let row = harness.get_by_label("notes.md").rect().center();
        click_at(&mut harness, row, egui::PointerButton::Secondary);
        let first = harness.get_by_label("Open").rect();
        let last = harness.get_by_label("Properties").rect();
        let mut found = Vec::new();
        for clipped in &harness.output().shapes {
            cut(&clipped.shape, first.union(last), &mut found);
        }
        // The entries fill the card inside its 7 px padding.
        if wordy {
            assert!((first.width() - 386.0).abs() < 1.0, "{first:?}");
            assert_eq!(found.len(), 1, "{found:?}");
            assert!(found[0].ends_with(WORDY), "{found:?}");
        } else {
            assert!(first.width() < 385.0, "{first:?}");
            assert_eq!(found, Vec::<String>::new());
        }
    }
}

/// The text of the row the entry named `label` is painted as, icon first.
fn painted(harness: &Harness<'_, RickUi>, label: &str) -> String {
    fn walk(shape: &egui::Shape, at: egui::Rect, label: &str, found: &mut Option<String>) {
        match shape {
            egui::Shape::Text(text)
                if at.contains(text.pos + egui::vec2(1.0, 1.0))
                    && text.galley.job.text.ends_with(label) =>
            {
                *found = Some(text.galley.job.text.clone());
            }
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    walk(shape, at, label, found);
                }
            }
            _ => {}
        }
    }
    let at = harness.get_by_label_contains(label).rect();
    let mut found = None;
    for clipped in &harness.output().shapes {
        walk(&clipped.shape, at, label, &mut found);
    }
    found.unwrap_or_else(|| panic!("{label} is not painted"))
}

/// Issue 391: *Rename* on several entries is the action whose role that is,
/// by whatever id; on one entry it stays the edit in the list.
#[test]
fn renaming_several_entries_is_the_action_that_says_it_does_that() {
    let dir = tree();
    let ran = Ran::default();
    let mut harness = harness_with(dir.path(), vec![Arc::new(Stranger::new(&ran))]);
    let row = harness.get_by_label("notes.md").rect().center();
    click_at(&mut harness, row, egui::PointerButton::Primary);
    harness.key_press(egui::Key::F2);
    harness.step();
    harness.step();
    let seen = || ran.lock().unwrap_or_else(PoisonError::into_inner).clone();
    assert_eq!(seen(), [], "one entry is renamed in the list");
    harness.key_press(egui::Key::Escape);
    harness.step();
    harness.step();
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.step();
    harness.step();
    harness.key_press(egui::Key::F2);
    harness.step();
    harness.step();
    assert_eq!(seen(), [("s.unplaced", 3)]);
}

/// An action for that role under the id of Rick's own *Rename* is not handed
/// to itself for ever: Rick's own runs, as without a plugin.
#[test]
fn an_action_that_renames_under_ricks_own_id_does_not_go_round_in_circles() {
    let dir = tree();
    let ran = Ran::default();
    let stranger = Stranger::renaming_as("core.rename", &ran);
    let mut harness = harness_with(dir.path(), vec![Arc::new(stranger)]);
    let row = harness.get_by_label("notes.md").rect().center();
    click_at(&mut harness, row, egui::PointerButton::Primary);
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.step();
    harness.step();
    harness.key_press(egui::Key::F2);
    harness.step();
    harness.step();
    let seen = ran.lock().unwrap_or_else(PoisonError::into_inner).clone();
    assert_eq!(seen, []);
}

/// Issue 391: what an extension's actions declare is all Rick needs to list
/// them. The plugin here is known to no table of Rick's.
#[test]
fn a_plugin_nobody_knows_has_its_entries_where_it_asks_for_them() {
    use ui_egui::icons;
    let dir = tree();
    let mut harness = harness_with(dir.path(), vec![Arc::new(Stranger::new(&Ran::default()))]);
    let row = harness.get_by_label("notes.md").rect().center();
    click_at(&mut harness, row, egui::PointerButton::Secondary);
    let order = [
        "Open",
        "Go in",
        "Look at",
        "Open in system file manager",
        "Cut",
        "Rename",
        "Shuffle",
        "Move to trash",
        "Lift off",
        "Tools ⏵",
        "Properties",
    ];
    let ys: Vec<f32> = order.iter().map(|l| y_of(&harness, l)).collect();
    assert!(ys.windows(2).all(|w| w[0] < w[1]), "{ys:?}");
    // The icon each declares; a group of one shows the group's.
    let glyph = icons::declared;
    assert_eq!(
        painted(&harness, "Go in"),
        format!("{}Go in", glyph("STAR"))
    );
    assert_eq!(
        painted(&harness, "Lift off"),
        format!("{}Lift off", glyph("ROCKET"))
    );
    assert_eq!(
        painted(&harness, "Tools"),
        format!("{}Tools", glyph("WRENCH"))
    );
    assert!(harness.query_by_label("Unplaced").is_none());
    assert!(harness.query_by_label("Second tool").is_none());
    harness.get_by_label("Tools ⏵").hover();
    harness.step();
    harness.step();
    assert!(y_of(&harness, "First tool") < y_of(&harness, "Second tool"));
    harness.key_press(egui::Key::Escape);
    harness.step();
    harness.key_press(egui::Key::Escape);
    harness.step();
    harness.step();
    assert!(harness.query_by_label("Go in").is_none(), "closed");

    // The empty area: only what opens the folder, and the submenus.
    let below = harness.get_by_label("sub").rect().center() + egui::vec2(0.0, 120.0);
    click_at(&mut harness, below, egui::PointerButton::Secondary);
    let order = [
        "Select all",
        "Go in",
        "Open in system file manager",
        "Refresh",
        "Lift off",
        "Tools ⏵",
        "Folder properties",
    ];
    let ys: Vec<f32> = order.iter().map(|l| y_of(&harness, l)).collect();
    assert!(ys.windows(2).all(|w| w[0] < w[1]), "{ys:?}");
    for label in ["Look at", "Shuffle"] {
        assert!(harness.query_by_label(label).is_none(), "{label}");
    }
}

/// A shell on `start` with a plugin that answers for its actions together,
/// and what counts its questions.
fn asked_harness(start: &Path) -> (Harness<'static, RickUi>, Arc<Questions>) {
    let questions = Arc::new(Questions::default());
    let mut plugin = Stranger::new(&Ran::default());
    plugin.3 = Some(Arc::clone(&questions));
    (harness_with(start, vec![Arc::new(plugin)]), questions)
}

/// More frames than a menu has reasons to ask again: the folder's watch may
/// still report the files the test has just written, a few times at most.
const FRAMES: usize = 30;
const FEW: usize = 6;

fn some_frames(harness: &mut Harness<'_, RickUi>) {
    for _ in 0..FRAMES {
        harness.step();
    }
}

/// How often `counter` counts while `steps` go on.
fn asked_during(
    harness: &mut Harness<'_, RickUi>,
    counter: &AtomicUsize,
    steps: impl FnOnce(&mut Harness<'_, RickUi>),
) -> usize {
    let before = counter.load(Ordering::Relaxed);
    steps(harness);
    counter.load(Ordering::Relaxed) - before
}

/// The plugin is asked while `steps` go on, but not in each of their
/// frames.
fn asked_a_few_times(
    harness: &mut Harness<'_, RickUi>,
    questions: &Questions,
    steps: impl FnOnce(&mut Harness<'_, RickUi>),
) {
    let asked = asked_during(harness, &questions.0, steps);
    assert!((1..=FEW).contains(&asked), "asked {asked} times");
}

/// A plugin that answers for its actions together is asked once about what
/// a context menu is for, however many actions it has and however long the
/// menu is open, and never about one of them: behind the C interface each
/// question brings the whole selection along (issues 392 and 393). A menu
/// that is opened again asks again.
#[test]
fn a_context_menu_asks_a_plugin_when_it_opens_and_not_in_every_frame() {
    let dir = tree();
    let (mut harness, questions) = asked_harness(dir.path());
    let row = harness.get_by_label("notes.md").rect().center();
    click_at(&mut harness, row, egui::PointerButton::Primary);
    some_frames(&mut harness);

    let secondary = egui::PointerButton::Secondary;
    let open = |h: &mut Harness<'_, RickUi>| {
        click_at(h, row, secondary);
        some_frames(h);
    };
    asked_a_few_times(&mut harness, &questions, open);
    for label in ["Go in", "Look at", "Shuffle", "Lift off", "Tools ⏵"] {
        harness.get_by_label(label);
    }
    let asked = asked_during(&mut harness, &questions.0, some_frames);
    assert!(asked <= FEW, "asked {asked} times by an open menu");

    // Under the open menu the selection becomes another one: the answers
    // were about the one before.
    let pane = harness.state().app().model().focused;
    let select_all = |h: &mut Harness<'_, RickUi>| {
        let all = app::Command::Select {
            pane,
            change: model::SelectionChange::All,
        };
        h.state_mut().app_mut().handle(all, &mut Vec::new());
        some_frames(h);
        h.get_by_label("Look at");
    };
    asked_a_few_times(&mut harness, &questions, select_all);

    harness.key_press(egui::Key::Escape);
    some_frames(&mut harness);
    assert!(harness.query_by_label("Look at").is_none(), "closed");
    asked_a_few_times(&mut harness, &questions, open);

    // The menu of the empty area is about the folder alone.
    harness.key_press(egui::Key::Escape);
    some_frames(&mut harness);
    let below = harness.get_by_label("notes.md").rect().center() + egui::vec2(0.0, 250.0);
    let open = |h: &mut Harness<'_, RickUi>| {
        click_at(h, below, secondary);
        some_frames(h);
        h.get_by_label("Tools ⏵");
    };
    asked_a_few_times(&mut harness, &questions, open);
}

/// An action of Rick's own process costs nothing to ask: it is asked in
/// every frame, so what it says while the menu is open is what it shows.
#[test]
fn an_open_menu_follows_what_an_action_without_a_boundary_says() {
    let dir = tree();
    let (mut harness, questions) = asked_harness(dir.path());
    let row = harness.get_by_label("notes.md").rect().center();
    click_at(&mut harness, row, egui::PointerButton::Secondary);
    some_frames(&mut harness);
    assert!(harness.query_by_label("Now and then").is_none());
    questions.1.store(true, Ordering::Relaxed);
    harness.step();
    harness.step();
    harness.get_by_label("Now and then");
}

/// The application menu and the command list ask as a context menu does.
#[test]
fn the_application_menu_and_the_command_list_ask_a_plugin_when_they_open() {
    let dir = tree();
    let (mut harness, questions) = asked_harness(dir.path());
    let burger = harness.get_by_label("Menu").rect().center();
    let open = |h: &mut Harness<'_, RickUi>| {
        click_at(h, burger, egui::PointerButton::Primary);
        some_frames(h);
        h.get_by_label("Unplaced");
    };
    asked_a_few_times(&mut harness, &questions, open);
    harness.key_press(egui::Key::Escape);
    some_frames(&mut harness);
    asked_a_few_times(&mut harness, &questions, open);
    harness.key_press(egui::Key::Escape);
    some_frames(&mut harness);

    let commands = |h: &mut Harness<'_, RickUi>| {
        h.key_press_modifiers(
            egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
            egui::Key::P,
        );
        some_frames(h);
        h.event(egui::Event::Text("shuf".to_owned()));
        some_frames(h);
        assert_eq!(h.state().search_text(), ">shuf");
    };
    asked_a_few_times(&mut harness, &questions, commands);
    harness.key_press(egui::Key::Escape);
    some_frames(&mut harness);
    asked_a_few_times(&mut harness, &questions, commands);
}

/// A shell with the Git extension on `start`, in a window of `size`.
fn git_harness(start: &Path, size: egui::Vec2) -> Harness<'static, RickUi> {
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let host = Arc::new(EguiHost::new());
    let app = app::App::new(app::Config {
        platform: fake.clone(),
        ui: host.clone(),
        extensions: vec![Arc::new(ext_git::GitExtension::new())],
        config_dir: Some(fake.config_dir()),
        start: Some(local(start)),
    });
    let mut harness = Harness::builder()
        .with_size(size)
        .build_eframe(move |cc| RickUi::new(app, host, &cc.egui_ctx));
    settle(&mut harness);
    harness
}

/// A Git working tree with one file, `notes.md`.
fn repository() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let output = std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(dir.path())
        .output()
        .unwrap_or_else(|e| panic!("git: {e}"));
    assert!(
        output.status.success(),
        "git init: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    fs::write(dir.path().join("notes.md"), "# Day one\n").unwrap_or_else(|e| panic!("{e}"));
    dir
}

/// The room a menu card has: the window, inside the frame Rick draws
/// around it, less 8 px at its top and at its bottom.
fn room(harness: &Harness<'_, RickUi>) -> egui::Rect {
    harness
        .state()
        .framed_content()
        .unwrap_or_else(|| harness.ctx.content_rect())
        .shrink2(egui::vec2(0.0, 8.0))
}

/// The rectangle of the one entry named `label`, wherever its card has
/// scrolled it to.
fn entry(harness: &Harness<'_, RickUi>, label: &str) -> egui::Rect {
    harness.get_by_label(label).rect()
}

/// Whether the entry named `label` is shown whole in `room`.
fn shown(harness: &Harness<'_, RickUi>, label: &str, room: egui::Rect) -> bool {
    let rect = entry(harness, label);
    rect.top() >= room.top() && rect.bottom() <= room.bottom()
}

/// The entries of the submenu open beside the entry at `row`: the menu
/// entries that start just right of its card.
fn submenu_entries(harness: &Harness<'_, RickUi>, row: egui::Rect) -> Vec<egui::Rect> {
    harness
        .query_all_by_role(egui::accesskit::Role::Button)
        .map(|n| n.rect())
        .filter(|r| {
            r.left() > row.right()
                && r.left() < row.right() + 40.0
                && (r.height() - 30.0).abs() < 1.0
        })
        .collect()
}

/// Rolls the wheel by `dy` points with the pointer at `at`.
fn wheel(harness: &mut Harness<'_, RickUi>, at: egui::Pos2, dy: f32) {
    harness.event(egui::Event::PointerMoved(at));
    harness.step();
    harness.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, dy),
        modifiers: egui::Modifiers::default(),
        phase: egui::TouchPhase::Move,
    });
    for _ in 0..12 {
        harness.step();
    }
}

/// The entries of a file's menu in a Git folder, top to bottom, as far
/// as this test names them.
const ENTRIES: [&str; 9] = [
    "Open",
    "Cut",
    "Copy",
    "Copy as ⏵",
    "Rename",
    "Move to trash",
    "Delete permanently",
    "Git ⏵",
    "Properties",
];

/// Acceptance (issue 219, item 4; SPEC.md *A menu that does not fit*): in
/// a window 400 px tall the context menu of a file in a Git folder has
/// more entries than room. Its card is as tall as fits, 8 px clear of the
/// window's top and bottom edges, and the entries scroll: every one of
/// them can be brought into the card. The *Copy as* submenu is shown
/// whole, in the same room.
#[test]
fn a_context_menu_taller_than_the_window_scrolls_8_px_clear_of_its_edges() {
    let dir = repository();
    // Wide enough for the submenus at the right in any font.
    let mut harness = git_harness(dir.path(), egui::vec2(1400.0, 400.0));
    let room = room(&harness);
    let row = harness.get_by_label("notes.md").rect().center();
    click_at(&mut harness, row, egui::PointerButton::Secondary);
    harness.step();

    // More entries than fit: the first is shown, the last is not.
    let ys: Vec<f32> = ENTRIES.iter().map(|l| y_of(&harness, l)).collect();
    assert!(ys.windows(2).all(|w| w[0] < w[1]), "{ys:?}");
    let first = entry(&harness, "Open");
    let last = entry(&harness, "Properties");
    assert!(
        last.bottom() - first.top() > room.height(),
        "the menu is taller than its room: {first:?} to {last:?} in {room:?}"
    );
    assert!(shown(&harness, "Open", room));
    assert!(!shown(&harness, "Properties", room), "{last:?} in {room:?}");

    // The card is as tall as fits: its first entry sits under the card's
    // padding and border, 8 px below the window's top edge.
    assert!(
        (first.top() - room.top() - 8.0).abs() < 1.5,
        "the card starts 8 px under the window's edge: {first:?} in {room:?}"
    );

    // The wheel brings the last entry in, and the first leaves; the card
    // ends 8 px over the window's bottom edge.
    let over = egui::pos2(first.center().x, room.center().y);
    wheel(&mut harness, over, -2000.0);
    assert!(shown(&harness, "Properties", room), "scrolled to the end");
    assert!(!shown(&harness, "Open", room), "the first entry left");
    let last = entry(&harness, "Properties");
    assert!(
        (room.bottom() - last.bottom() - 8.0).abs() < 1.5,
        "the card ends 8 px over the window's edge: {last:?} in {room:?}"
    );
    // Every entry between was passed on the way: each can be shown.
    for label in ENTRIES {
        wheel(&mut harness, over, 2000.0);
        let mut found = shown(&harness, label, room);
        for _ in 0..40 {
            if found {
                break;
            }
            wheel(&mut harness, over, -30.0);
            found = shown(&harness, label, room);
        }
        assert!(found, "{label} can be scrolled into the card");
    }

    // The submenu of *Copy as*, the entry shown: all of it in the room.
    let copy_as = entry(&harness, "Copy as ⏵");
    harness.get_by_label("Copy as ⏵").hover();
    for _ in 0..4 {
        harness.step();
    }
    harness.get_by_label_contains("Path and name");
    let entries = submenu_entries(&harness, copy_as);
    assert_eq!(entries.len(), 3, "Name, Path, Path and name: {entries:?}");
    for rect in entries {
        assert!(
            rect.top() >= room.top() && rect.bottom() <= room.bottom(),
            "an entry of Copy as is shown: {rect:?} in {room:?}"
        );
    }

    // Escape closes the menu.
    harness.key_press(egui::Key::Escape);
    harness.step();
    harness.step();
    assert!(harness.query_by_label("Delete permanently").is_none());
}

/// Issue 219, item 4: a submenu taller than its room scrolls as its menu
/// does and keeps the same 8 px, and a menu that fits is where it was —
/// under the pointer, with no scrolling.
#[test]
fn a_submenu_scrolls_too_and_a_menu_that_fits_is_placed_as_before() {
    let dir = repository();

    // A window with room for the whole menu: the card opens at the
    // pointer, as it always did.
    let mut tall = git_harness(dir.path(), egui::vec2(900.0, 900.0));
    let row = tall.get_by_label("notes.md").rect().center();
    click_at(&mut tall, row, egui::PointerButton::Secondary);
    tall.step();
    let first = entry(&tall, "Open");
    assert!(
        (first.top() - row.y - 8.0).abs() < 1.5 && (first.left() - row.x - 8.0).abs() < 1.5,
        "the card hangs from the pointer: {first:?} at {row:?}"
    );
    let whole = room(&tall);
    for label in ENTRIES {
        assert!(shown(&tall, label, whole), "{label} without scrolling");
    }

    // A low window: the Git submenu has more entries than room.
    let mut low = git_harness(dir.path(), egui::vec2(1400.0, 260.0));
    let room = room(&low);
    let row = low.get_by_label("notes.md").rect().center();
    click_at(&mut low, row, egui::PointerButton::Secondary);
    low.step();
    let over = egui::pos2(entry(&low, "Open").center().x, room.center().y);
    let mut found = shown(&low, "Git ⏵", room);
    for _ in 0..60 {
        if found {
            break;
        }
        wheel(&mut low, over, -30.0);
        found = shown(&low, "Git ⏵", room);
    }
    assert!(found, "Git can be scrolled into the card");
    let git = entry(&low, "Git ⏵");
    low.get_by_label("Git ⏵").hover();
    for _ in 0..4 {
        low.step();
    }
    let entries = submenu_entries(&low, git);
    assert!(entries.len() > 3, "the Git submenu is open: {entries:?}");
    let top = entries
        .iter()
        .map(egui::Rect::top)
        .fold(f32::INFINITY, f32::min);
    let bottom = entries
        .iter()
        .map(egui::Rect::bottom)
        .fold(f32::NEG_INFINITY, f32::max);
    assert!(
        bottom - top > room.height(),
        "the submenu is taller than its room: {top} to {bottom} in {room:?}"
    );
    assert!(
        (top - room.top() - 8.0).abs() < 1.5,
        "the submenu's card starts 8 px under the window's edge: {top} in {room:?}"
    );
    // The wheel over the submenu brings its last entry in.
    let inside = egui::pos2(entries[0].center().x, room.center().y);
    wheel(&mut low, inside, -2000.0);
    let bottom = submenu_entries(&low, git)
        .iter()
        .map(egui::Rect::bottom)
        .fold(f32::NEG_INFINITY, f32::max);
    assert!(
        (room.bottom() - bottom - 8.0).abs() < 1.5,
        "the submenu's card ends 8 px over the window's edge: {bottom} in {room:?}"
    );
}

/// A shell with the plugins that add entries to a file's menu — Git,
/// Compress, Compare, Rename and the terminal — on `start`, in a window
/// of `size`: a menu with more entries than the Git one alone has.
fn busy_harness(start: &Path, size: egui::Vec2) -> Harness<'static, RickUi> {
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let host = Arc::new(EguiHost::new());
    let app = app::App::new(app::Config {
        platform: fake.clone(),
        ui: host.clone(),
        extensions: vec![
            Arc::new(ext_git::GitExtension::new()),
            Arc::new(ext_action_compress::CompressExtension::new()),
            Arc::new(ext_action_compare::CompareExtension::new()),
            Arc::new(ext_action_rename::RenameExtension::new()),
            Arc::new(ext_action_terminal::TerminalExtension::new()),
        ],
        config_dir: Some(fake.config_dir()),
        start: Some(local(start)),
    });
    let mut harness = Harness::builder()
        .with_size(size)
        .build_eframe(move |cc| RickUi::new(app, host, &cc.egui_ctx));
    settle(&mut harness);
    harness
}

/// A menu takes the room the window has (SPEC.md *A menu that does not
/// fit*: "a menu card taller than the room it has is as tall as fits").
/// With five plugins a file's menu is some 680 px tall. Its card was held
/// to the 400 px an area is offered before its content is known: it
/// scrolled in a window that had room for all of it, and in a lower
/// window it was smaller than the room it had.
#[test]
fn a_menu_with_many_entries_takes_the_room_the_window_has() {
    let dir = repository();

    // Room for the whole menu: all of it is shown, hanging from the
    // pointer, and nothing scrolls.
    let mut tall = busy_harness(dir.path(), egui::vec2(900.0, 1000.0));
    let whole = room(&tall);
    let row = tall.get_by_label("notes.md").rect().center();
    click_at(&mut tall, row, egui::PointerButton::Secondary);
    tall.step();
    let first = entry(&tall, "Open");
    let last = entry(&tall, "Properties");
    assert!(
        last.bottom() - first.top() > 420.0,
        "a menu taller than 400 px: {first:?} to {last:?}"
    );
    assert!(
        (first.top() - row.y - 8.0).abs() < 1.5,
        "the card hangs from the pointer: {first:?} at {row:?}"
    );
    assert!(shown(&tall, "Open", whole) && shown(&tall, "Properties", whole));
    wheel(
        &mut tall,
        egui::pos2(first.center().x, first.bottom() + 60.0),
        -2000.0,
    );
    assert_eq!(
        entry(&tall, "Open"),
        first,
        "the whole menu is in its card: the wheel moves nothing"
    );

    // Less room than the menu needs, and more than 400 px of it: the
    // card takes all of it, 8 px clear of the window's edges.
    let mut low = busy_harness(dir.path(), egui::vec2(900.0, 600.0));
    let room = room(&low);
    assert!(room.height() > 500.0, "{room:?}");
    let row = low.get_by_label("notes.md").rect().center();
    click_at(&mut low, row, egui::PointerButton::Secondary);
    low.step();
    let first = entry(&low, "Open");
    assert!(
        (first.top() - room.top() - 8.0).abs() < 1.5,
        "the card starts 8 px under the window's edge: {first:?} in {room:?}"
    );
    wheel(
        &mut low,
        egui::pos2(first.center().x, room.center().y),
        -2000.0,
    );
    let last = entry(&low, "Properties");
    assert!(
        (room.bottom() - last.bottom() - 8.0).abs() < 1.5,
        "the card ends 8 px over the window's edge: {last:?} in {room:?}"
    );
}

/// Issue 219, item 4: the application menu is a card of the same kind. In
/// a window too low for its entries it is as tall as fits, 8 px clear of
/// the window's edges, and scrolls to *About Rick*.
#[test]
fn the_application_menu_scrolls_in_a_low_window() {
    let dir = tree();
    let mut harness = git_harness(dir.path(), egui::vec2(900.0, 200.0));
    let room = room(&harness);
    harness.get_by_label("Menu").click();
    for _ in 0..4 {
        harness.step();
    }
    let first = entry(&harness, "New window");
    let last = entry(&harness, "About Rick");
    assert!(
        last.bottom() - first.top() > room.height(),
        "the menu is taller than its room: {first:?} to {last:?} in {room:?}"
    );
    assert!(
        (first.top() - room.top() - 7.0).abs() < 1.5,
        "the card starts 8 px under the window's edge: {first:?} in {room:?}"
    );
    assert!(!shown(&harness, "About Rick", room));
    wheel(
        &mut harness,
        egui::pos2(first.center().x, room.center().y),
        -2000.0,
    );
    let last = entry(&harness, "About Rick");
    assert!(shown(&harness, "About Rick", room), "{last:?} in {room:?}");
    assert!(
        (room.bottom() - last.bottom() - 7.0).abs() < 1.5,
        "the card ends 8 px over the window's edge: {last:?} in {room:?}"
    );
}

/// The list of the address bar's folded ancestors is the menu card every
/// menu is (SPEC.md *Context menu* and *Sizes*): 260 px wide, or up to
/// 400 px for a long name, as the system's folder for temporary files has
/// on macOS; a folder to an entry, each 30 px high. It was the toolkit's plain menu, as narrow
/// as its longest name. Choosing a folder goes there.
#[test]
fn the_folded_ancestors_are_listed_on_the_menu_card() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let deep = dir.path().join("alpha/bravo/charlie/delta/echo");
    fs::create_dir_all(&deep).unwrap_or_else(|e| panic!("{e}"));
    // A window too narrow for the whole path: its ancestors fold.
    let mut harness = git_harness(&deep, egui::vec2(560.0, 600.0));
    let chevron = harness.get_by_label("Hidden ancestors").rect().center();
    click_at(&mut harness, chevron, egui::PointerButton::Primary);
    harness.step();
    harness.step();

    // The temporary folder is one of them, and its entry is a card's.
    let name = dir.path().file_name().map_or_else(
        || panic!("the folder has a name"),
        |n| n.to_string_lossy().into_owned(),
    );
    let entries: Vec<egui::Rect> = harness
        .query_all_by_role(egui::accesskit::Role::Button)
        .map(|n| n.rect())
        .filter(|r| (r.height() - 30.0).abs() < 1.0 && (244.0..388.0).contains(&r.width()))
        .collect();
    assert!(entries.len() >= 2, "the folded ancestors: {entries:?}");
    assert!(
        entries
            .iter()
            .all(|r| (r.width() - entries[0].width()).abs() < 0.5),
        "of one width: {entries:?}"
    );
    assert!(
        entries
            .windows(2)
            .all(|w| (w[0].left() - w[1].left()).abs() < 0.5
                && (w[1].top() - w[0].bottom()).abs() < 0.5),
        "one under the other, at one edge: {entries:?}"
    );
    let folder = harness.get_by_label(&name).rect();
    assert!(
        entries
            .iter()
            .any(|e| (e.center() - folder.center()).length() < 0.5),
        "{name} is an entry of the card: {folder:?} among {entries:?}"
    );

    // Choosing it goes there, and the list closes.
    click_at(&mut harness, folder.center(), egui::PointerButton::Primary);
    settle(&mut harness);
    let model = harness.state().app().model();
    let location = model
        .active_tab(model.focused)
        .map_or_else(|| panic!("no tab"), |(_, tab)| tab.location.clone());
    assert_eq!(location, local(dir.path()));
}
