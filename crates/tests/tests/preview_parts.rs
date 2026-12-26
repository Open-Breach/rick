//! Acceptance (issue 401): a document of several parts — sheets, tables,
//! chapters — has a menu button in the preview's toolbar that names the part
//! shown and lists the others. A part is read off the UI thread, a choice
//! made meanwhile cancels it, every part starts at its top, and a document
//! without the control looks as it did.

use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use ext::{
    API_VERSION, Capabilities, Content, ControlId, ControlValue, Extension, Frame, Grid,
    InfoSection, Manifest, Platforms, Points, PreviewControl, PreviewDoc, Previewer, Provider,
    Registry, RenderRequest, Text, TextBlock, TextLayer, Transport, async_trait,
};
use model::SelectionChange;
use platform::{ConfigDir, Fake};
use tests::local;
use types::{CancelToken, Entry, EntryKind, Error, ExtId, Location};
use ui_egui::content::Drawn;
use ui_egui::keys::Intent;
use ui_egui::{EguiHost, RickUi};

const SHEET: ControlId = ControlId("parts.sheet");

/// The parts of `book.parts`, in order. *Slow* takes a second to read and
/// *Broken* cannot be read.
const NAMES: [&str; 5] = [
    "Income",
    "Costs",
    "Slow",
    "Broken",
    "The very long name of a sheet that no toolbar has the room to show in full",
];

/// What became of every part that was asked for.
type Log = Arc<Mutex<Vec<(usize, &'static str)>>>;

/// The previewer of the test: a `.parts` file has five grids, a `.single`
/// file one and no control.
struct Parts {
    manifest: Manifest,
    log: Log,
}

impl Parts {
    fn new(log: Log) -> Self {
        Self {
            manifest: Manifest {
                id: ExtId("parts"),
                name: "Parts",
                description: "",
                icon: "",
                version: ext::Version::new(0, 1, 0),
                api_version: API_VERSION,
                requires: Capabilities::empty(),
                points: Points::PREVIEWER,
                platforms: Platforms::ALL,
                previews: &[],
                markers: &[],
                connections: &[],
                commands: &[],
            },
            log,
        }
    }
}

impl Extension for Parts {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }
    fn register(&self, reg: &mut Registry) -> Result<(), Error> {
        reg.previewer(Arc::new(PartsPreviewer {
            log: Arc::clone(&self.log),
        }));
        Ok(())
    }
}

struct PartsPreviewer {
    log: Log,
}

#[async_trait]
impl Previewer for PartsPreviewer {
    fn id(&self) -> ExtId {
        ExtId("parts")
    }
    fn score(&self, entry: &Entry, _sniff: &[u8]) -> u8 {
        let ours = Path::new(&entry.name)
            .extension()
            .is_some_and(|ext| ext == "parts" || ext == "single");
        u8::from(entry.kind == EntryKind::File && ours) * 250
    }
    async fn open(
        &self,
        loc: &Location,
        _provider: Arc<dyn Provider>,
        _cancel: CancelToken,
    ) -> Result<Box<dyn PreviewDoc>, Error> {
        let several = loc.path.to_string_lossy().ends_with(".parts");
        Ok(Box::new(Book {
            log: Arc::clone(&self.log),
            names: NAMES.map(str::to_owned).into(),
            several,
            current: 0,
        }))
    }
}

struct Book {
    log: Log,
    names: Arc<[String]>,
    several: bool,
    current: usize,
}

/// A grid of 200 rows whose cells say which part they are of.
struct Sheet {
    header: Vec<String>,
}

impl Grid for Sheet {
    fn header(&self) -> &[String] {
        &self.header
    }
    fn rows(&self) -> usize {
        200
    }
    fn cells(&self, range: std::ops::Range<usize>) -> Vec<Vec<String>> {
        range
            .map(|row| vec![format!("{} {row}", self.header[0]), row.to_string()])
            .collect()
    }
}

impl PreviewDoc for Book {
    fn pages(&self) -> Option<usize> {
        None
    }
    fn render(&mut self, _page: usize, _req: RenderRequest) -> Result<Frame, Error> {
        Ok(Frame::Text(TextBlock {
            text: self.names[self.current].clone(),
            language: None,
            spans: Vec::new(),
        }))
    }
    fn text_layer(&self) -> Option<&TextLayer> {
        None
    }
    fn content(&self) -> Option<Content> {
        Some(Content::Grid(Arc::new(Sheet {
            header: vec![self.names[self.current].clone(), "Row".to_owned()],
        })))
    }
    fn sections(&self) -> Vec<InfoSection> {
        Vec::new()
    }
    fn status(&self) -> Vec<String> {
        vec![format!("sheet {}", self.current + 1)]
    }
    fn controls(&self) -> Vec<PreviewControl> {
        if !self.several {
            return Vec::new();
        }
        vec![PreviewControl::Choice {
            id: SHEET,
            label: Text("Sheet"),
            names: Arc::clone(&self.names),
            current: self.current,
        }]
    }
    fn set_control(&mut self, id: ControlId, value: ControlValue) -> Result<(), Error> {
        let (SHEET, ControlValue::Choice { index, cancel }) = (id, value) else {
            return Err(Error::Unsupported("no such control"));
        };
        let end = |what| {
            self.log
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push((index, what));
        };
        if self.names[index] == "Slow" {
            let started = Instant::now();
            while started.elapsed() < Duration::from_secs(1) {
                if cancel.is_cancelled() {
                    end("cancelled");
                    return Err(Error::Cancelled);
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        if self.names[index] == "Broken" {
            end("failed");
            return Err(Error::Unsupported("the sheet is damaged"));
        }
        end("read");
        self.current = index;
        Ok(())
    }
    fn transport(&mut self) -> Option<&mut dyn Transport> {
        None
    }
}

/// A window on a folder with `book.parts`, `other.parts` and `one.single`,
/// the preview pane `width` wide.
fn window(dir: &Path, width: f32) -> (Harness<'static, RickUi>, Log) {
    for name in ["book.parts", "other.parts", "one.single"] {
        fs::write(dir.join(name), b"parts").unwrap_or_else(|e| panic!("{e}"));
    }
    let log = Log::default();
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let host = Arc::new(EguiHost::new());
    let app = app::App::new(app::Config {
        platform: fake.clone(),
        ui: host.clone(),
        extensions: vec![Arc::new(Parts::new(Arc::clone(&log)))],
        config_dir: Some(fake.config_dir()),
        start: Some(local(dir)),
    });
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1200.0, 700.0))
        .with_pixels_per_point(1.0)
        .with_step_dt(1.0 / 60.0)
        .build_eframe(move |cc| {
            let mut ui = RickUi::new(app, host, &cc.egui_ctx);
            ui.set_inspector_width(width);
            ui
        });
    until(&mut harness, "the folder is listed", |h| {
        !h.state().app().is_busy() && find(h, "book.parts").is_some()
    });
    if !harness.state().inspector_open() {
        let pane = harness.state().app().model().focused;
        harness.state_mut().queue(Intent::ToggleInspector, pane);
        harness.step();
    }
    (harness, log)
}

/// Steps until `done`, at most ten seconds.
fn until(
    harness: &mut Harness<'_, RickUi>,
    what: &str,
    done: impl Fn(&Harness<'_, RickUi>) -> bool,
) {
    let started = Instant::now();
    loop {
        harness.step();
        if done(harness) {
            return;
        }
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "not so: {what}"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn find(harness: &Harness<'_, RickUi>, name: &str) -> Option<types::EntryId> {
    let model = harness.state().app().model();
    model
        .active_tab(model.focused)
        .and_then(|(_, tab)| tab.listing.rows().find(|e| e.name == name).map(|e| e.id))
}

fn select(harness: &mut Harness<'_, RickUi>, name: &str) {
    let pane = harness.state().app().model().focused;
    let id = find(harness, name).unwrap_or_else(|| panic!("no entry {name}"));
    harness.state_mut().app_mut().handle(
        app::Command::Select {
            pane,
            change: SelectionChange::Set(vec![id]),
        },
        &mut Vec::new(),
    );
    until(harness, name, |h| {
        slot(h).entry() == Some(id) && slot(h).has_frame()
    });
    harness.step();
}

fn slot<'a>(harness: &'a Harness<'_, RickUi>) -> &'a ui_egui::preview::Slot {
    let pane = harness.state().app().model().focused;
    harness
        .state()
        .previews()
        .get(pane)
        .unwrap_or_else(|| panic!("no slot"))
}

/// The first title of the grid the pane drew in the last frame.
fn drawn(harness: &Harness<'_, RickUi>) -> Option<String> {
    match slot(harness).content_drawn() {
        Drawn::Grid { header, rows: 200 } => header.first().cloned(),
        _ => None,
    }
}

/// The name on the control's button.
fn named(harness: &Harness<'_, RickUi>) -> Option<String> {
    harness
        .get_by_role_and_label(Role::ComboBox, "Sheet")
        .accesskit_node()
        .value()
}

/// Picks `name` from the menu the control's button opens.
fn pick(harness: &mut Harness<'_, RickUi>, name: &str) {
    harness
        .get_by_role_and_label(Role::ComboBox, "Sheet")
        .click();
    harness.step();
    harness.step();
    harness.step();
    harness.get_by_role_and_label(Role::CheckBox, name).click();
    harness.step();
}

/// How far the first row in view stands below the header: nothing at the
/// top.
fn scrolled(harness: &Harness<'_, RickUi>) -> (f32, bool) {
    let table = slot(harness)
        .content_state()
        .table
        .clone()
        .unwrap_or_else(|| panic!("a table"));
    let first = table.first_row.unwrap_or_else(|| panic!("rows"));
    // By its whole name: the file list has *Today 09:30* in the morning.
    let title = drawn(harness).unwrap_or_else(|| panic!("no grid"));
    let top = harness.query_all_by_label(&format!("{title} 0")).count() > 0;
    (first.top() - table.header.bottom(), top)
}

fn log_of(log: &Log) -> Vec<(usize, &'static str)> {
    log.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

#[test]
fn a_document_of_several_grids_switches_between_them_and_each_starts_at_its_top() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let (mut harness, log) = window(dir.path(), 500.0);
    select(&mut harness, "book.parts");
    assert_eq!(drawn(&harness).as_deref(), Some("Income"));
    assert_eq!(named(&harness).as_deref(), Some("Income"));
    assert!(log_of(&log).is_empty(), "nothing is read again");

    // The first grid is scrolled down.
    let content = harness
        .state()
        .preview_rects()
        .content
        .unwrap_or_else(|| panic!("content"));
    harness.hover_at(content.center());
    harness.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -900.0),
        phase: egui::TouchPhase::Move,
        modifiers: egui::Modifiers::NONE,
    });
    for _ in 0..40 {
        harness.step();
    }
    assert!(!scrolled(&harness).1, "the first row is out of view");

    for (name, status) in [("Costs", "sheet 2"), ("Income", "sheet 1")] {
        pick(&mut harness, name);
        until(&mut harness, name, |h| drawn(h).as_deref() == Some(name));
        harness.step();
        assert_eq!(named(&harness).as_deref(), Some(name));
        let (gap, top) = scrolled(&harness);
        assert!(gap.abs() < 0.1 && top, "{name} starts at its top: {gap}");
        assert_eq!(slot(&harness).status(), [status]);
        assert!(
            harness.query_by_label(&format!("{name} 3")).is_some(),
            "the rows of {name}"
        );
    }
    assert_eq!(log_of(&log), [(1, "read"), (0, "read")]);

    // The choice is not kept for the next file, nor for this one.
    pick(&mut harness, "Costs");
    until(&mut harness, "Costs again", |h| {
        drawn(h).as_deref() == Some("Costs")
    });
    select(&mut harness, "other.parts");
    assert_eq!(named(&harness).as_deref(), Some("Income"));
    select(&mut harness, "book.parts");
    assert_eq!(named(&harness).as_deref(), Some("Income"));
}

#[test]
fn a_slow_part_holds_up_no_frame_and_another_choice_cancels_it() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let (mut harness, log) = window(dir.path(), 500.0);
    select(&mut harness, "book.parts");

    pick(&mut harness, "Slow");
    let started = Instant::now();
    let mut slowest = Duration::ZERO;
    for _ in 0..10 {
        let frame = Instant::now();
        harness.step();
        slowest = slowest.max(frame.elapsed());
    }
    assert!(slot(&harness).choosing(), "it is still being read");
    assert!(
        slowest < Duration::from_millis(500),
        "a frame waited for the part: {slowest:?}"
    );
    assert!(
        slot(&harness).content().is_none(),
        "nothing of the old part"
    );
    assert_eq!(named(&harness).as_deref(), Some("Slow"), "named at once");
    assert!(
        harness.query_by_label("Loading preview…").is_some(),
        "the loading state shows meanwhile"
    );

    // Another choice, twice: only the last is shown, and the slow one ends
    // long before its second is over.
    pick(&mut harness, "Income");
    pick(&mut harness, "Costs");
    until(&mut harness, "Costs", |h| {
        assert_ne!(
            slot(h).content().map(|_| drawn(h)),
            Some(Some("Slow".to_owned())),
            "the cancelled part is never shown"
        );
        !slot(h).choosing() && drawn(h).as_deref() == Some("Costs")
    });
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "the slow part was waited for"
    );
    let log = log_of(&log);
    assert_eq!(log.first(), Some(&(2, "cancelled")), "{log:?}");
    assert_eq!(log.last(), Some(&(1, "read")), "{log:?}");
}

#[test]
fn a_slow_part_comes_in_and_is_given_up_when_another_file_is_selected() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let (mut harness, log) = window(dir.path(), 500.0);
    select(&mut harness, "book.parts");
    pick(&mut harness, "Slow");
    until(&mut harness, "Slow", |h| {
        drawn(h).as_deref() == Some("Slow")
    });

    select(&mut harness, "other.parts");
    pick(&mut harness, "Slow");
    harness.step();
    assert!(slot(&harness).choosing());
    select(&mut harness, "one.single");
    until(&mut harness, "the reading ends", |_| {
        log_of(&log).len() == 2
    });
    assert_eq!(log_of(&log), [(2, "read"), (2, "cancelled")]);
    assert_eq!(drawn(&harness).as_deref(), Some("Income"));
}

#[test]
fn a_part_that_cannot_be_read_shows_the_error_and_the_others_stay_to_pick() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let (mut harness, _) = window(dir.path(), 500.0);
    select(&mut harness, "book.parts");
    pick(&mut harness, "Broken");
    until(&mut harness, "the error", |h| slot(h).error().is_some());
    harness.step();
    assert!(
        harness
            .query_by_label_contains("the sheet is damaged")
            .is_some(),
        "the card says what is wrong"
    );
    assert_eq!(named(&harness).as_deref(), Some("Broken"));
    // The sheet that is not there is no picture to fit.
    assert!(harness.query_by_label("Fit").is_none());
    // The part before is there again when it is picked.
    pick(&mut harness, "Income");
    until(&mut harness, "Income", |h| {
        drawn(h).as_deref() == Some("Income")
    });
    assert_eq!(slot(&harness).error(), None);
    assert!(
        !harness
            .get_by_role_and_label(Role::ComboBox, "Sheet")
            .accesskit_node()
            .is_focused(),
        "the pointer leaves the keyboard with the file list"
    );
}

#[test]
fn the_menu_is_used_from_the_keyboard() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let (mut harness, _) = window(dir.path(), 500.0);
    select(&mut harness, "book.parts");
    // Tab goes to the button.
    let on_button = |h: &Harness<'_, RickUi>| {
        h.get_by_role_and_label(Role::ComboBox, "Sheet")
            .accesskit_node()
            .is_focused()
    };
    for _ in 0..200 {
        if on_button(&harness) {
            break;
        }
        harness.key_press(egui::Key::Tab);
        harness.step();
        harness.step();
    }
    assert!(on_button(&harness), "Tab reaches the control");

    harness.key_press(egui::Key::Enter);
    for _ in 0..4 {
        harness.step();
    }
    for _ in 0..2 {
        harness.key_press(egui::Key::ArrowDown);
        harness.step();
        harness.step();
    }
    harness.key_press(egui::Key::Enter);
    until(&mut harness, "Costs", |h| {
        drawn(h).as_deref() == Some("Costs")
    });
    assert!(
        harness
            .query_by_role_and_label(Role::CheckBox, "Broken")
            .is_none(),
        "the menu is closed"
    );
    assert!(on_button(&harness), "the keyboard is back on the control");
}

#[test]
fn a_long_name_is_cut_and_the_toolbar_keeps_its_buttons() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    for width in [500.0, 260.0] {
        let (mut harness, _) = window(dir.path(), width);
        select(&mut harness, "book.parts");
        pick(&mut harness, NAMES[4]);
        until(&mut harness, "the long one", |h| {
            drawn(h).as_deref() == Some(NAMES[4])
        });
        let button = harness
            .get_by_role_and_label(Role::ComboBox, "Sheet")
            .rect();
        let info = harness.get_by_label("File info").rect();
        assert!(button.width() <= 180.5, "{width}: {button:?}");
        assert!(
            button.right() <= info.left(),
            "{width}: {button:?} runs into {info:?}"
        );
    }
}

#[test]
fn a_document_without_the_control_has_no_button() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let (mut harness, _) = window(dir.path(), 500.0);
    select(&mut harness, "one.single");
    assert_eq!(drawn(&harness).as_deref(), Some("Income"));
    assert!(
        harness
            .query_by_role_and_label(Role::ComboBox, "Sheet")
            .is_none()
    );
    let labels: Vec<&str> = harness
        .state()
        .preview_toolbar()
        .iter()
        .map(|item| item.label.as_str())
        .collect();
    // *Copy* is there for every table without a text of its own, and *Fit*
    // and *1:1* for pictures alone.
    assert_eq!(labels, ["File", "Copy"]);
}
