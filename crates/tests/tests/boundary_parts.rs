//! A document of several parts behind the C interface
//! (specs/plugin-boundary.md §5): the plugin reads the part that is picked,
//! which may take long, fail or be called off, and the pane shows it as it
//! does a document of its own process. And the picture a document has for
//! the Icons view, which is its own to draw.

use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use app::{App, Command, Config, Event};
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use ext::{
    Content, ControlId, ControlValue, Extension, Frame, Icon, PreviewControl, PreviewDoc,
    Previewer, RenderRequest,
};
use platform::{ConfigDir as _, Fake};
use plugin_probe::parts::{Book, FIRST, NAMES, PART, SIDE, SLOW};
use tests::local;
use types::{CancelToken, EntryKind, Error};
use ui_egui::content::Drawn;
use ui_egui::{EguiHost, Intent, RickUi};

use crate::boundary::{
    REQUEST, host, install_library, library, load, preview, registry, says_the_same,
};

/// Where the probe registers it.
const PREVIEWER: usize = 4;

/// The document of the probe behind the interface.
fn book() -> (tempfile::TempDir, plugins_native::Host, Box<dyn PreviewDoc>) {
    let (dir, host) = host();
    let registry = registry(&host, "probe");
    let previewer: &dyn Previewer = &*registry.previewers()[PREVIEWER];
    let doc = runtime::block_on(preview(previewer, Path::new("/x.parts")));
    let doc = doc.unwrap_or_else(|e| panic!("{e}"));
    (dir, host, doc)
}

fn choose(doc: &mut dyn PreviewDoc, index: usize) -> Result<(), Error> {
    let cancel = CancelToken::new();
    doc.set_control(PART, ControlValue::Choice { index, cancel })
}

/// The part's text, the cells of its table and which part it says it is.
fn shown(doc: &dyn PreviewDoc) -> (String, Vec<Vec<String>>, Vec<String>) {
    let text = doc.text_layer().map(|layer| layer.pages.concat());
    let Some(Content::Grid(grid)) = doc.content() else {
        panic!("no table");
    };
    let cells = grid.cells(0..grid.rows());
    (text.unwrap_or_default(), cells, doc.status())
}

#[test]
fn a_part_that_is_picked_is_read_by_the_plugin() {
    let (_dir, _host, mut there) = book();
    let mut here: Box<dyn PreviewDoc> = Box::new(Book::new());
    says_the_same(&mut *there, &mut *here, "at first");
    // The two texts are equally long, and the second is another one.
    for part in [1, 0, 1, 1] {
        for doc in [&mut there, &mut here] {
            choose(&mut **doc, part).unwrap_or_else(|e| panic!("{e}"));
        }
        assert!(shown(&*there).0.ends_with(NAMES[part]));
        assert_eq!(shown(&*there), shown(&*here));
        says_the_same(&mut *there, &mut *here, NAMES[part]);
    }
    // And the button, which has something to do now.
    let enabled = |doc: &dyn PreviewDoc| {
        let mut controls = doc.controls().into_iter();
        controls.any(|c| matches!(c, PreviewControl::Button { enabled: true, .. }))
    };
    assert!(enabled(&*there));
    for doc in [&mut there, &mut here] {
        doc.set_control(FIRST, ControlValue::Pressed)
            .unwrap_or_else(|e| panic!("{e}"));
    }
    assert!(!enabled(&*there));
    assert_eq!(shown(&*there), shown(&*here));
    says_the_same(&mut *there, &mut *here, "back at the first");
}

/// A document keeps the part it is on when another cannot be read, also when
/// the plugin panics, and goes on.
#[test]
fn a_part_that_cannot_be_read_leaves_the_document_on_the_one_it_had() {
    // The panic is reported for the whole process.
    if !tests::alone(
        "boundary_parts::a_part_that_cannot_be_read_leaves_the_document_on_the_one_it_had",
    ) {
        return;
    }
    let (_dir, _host, mut doc) = book();
    choose(&mut *doc, 1).unwrap_or_else(|e| panic!("{e}"));
    let before = shown(&*doc);
    let controls = doc.controls();
    for (part, why) in [
        (3, "the part is damaged"),
        (4, "the probe panics in a part"),
        (NAMES.len(), &*Error::NotFound.to_string()),
        (usize::MAX, &*Error::NotFound.to_string()),
    ] {
        let failed = choose(&mut *doc, part);
        let failed = failed.err().unwrap_or_else(|| panic!("{part} was read"));
        assert!(format!("{failed} {failed:?}").contains(why), "{failed:?}");
        assert_eq!(shown(&*doc), before);
        assert_eq!(doc.controls(), controls);
    }
    let reported = ext::attention::of("probe").unwrap_or_default();
    assert!(
        reported.contains("the probe panics in a part"),
        "{reported}"
    );
    let unknown = ControlValue::Choice {
        index: 0,
        cancel: CancelToken::new(),
    };
    assert!(doc.set_control(ControlId("none"), unknown).is_err());
    choose(&mut *doc, 0).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(doc.status(), ["part 1"]);
}

#[test]
fn a_part_that_is_called_off_is_no_longer_read() {
    let (_dir, _host, mut doc) = book();
    let cancel = CancelToken::new();
    let slow = |cancel: &CancelToken| ControlValue::Choice {
        index: 2,
        cancel: cancel.clone(),
    };
    let began = Instant::now();
    std::thread::scope(|scope| {
        let read = scope.spawn(|| doc.set_control(PART, slow(&cancel)));
        std::thread::sleep(Duration::from_millis(50));
        assert!(!read.is_finished());
        cancel.cancel();
        let read = read.join().unwrap_or_else(|_| panic!("a panic"));
        assert!(matches!(read, Err(Error::Cancelled)), "{read:?}");
    });
    assert!(began.elapsed() < SLOW, "it was waited for");
    // One called off before it began is not read either.
    let read = doc.set_control(PART, slow(&cancel));
    assert!(matches!(read, Err(Error::Cancelled)), "{read:?}");
    assert!(began.elapsed() < SLOW);
    assert_eq!(doc.status(), ["part 1"]);
    // And read to its end when nobody does.
    choose(&mut *doc, 2).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(shown(&*doc).0, "the text of Slow");
}

#[test]
fn the_icons_view_gets_the_picture_a_document_draws_for_it() {
    let (_dir, host, mut doc) = book();
    for dark in [true, false] {
        let request = RenderRequest { dark, ..REQUEST };
        let there = doc.thumbnail(request).unwrap_or_else(|e| panic!("{e}"));
        let here = Book::new().thumbnail(request);
        assert!(matches!(there, Frame::Rgba { width: SIDE, .. }));
        assert_eq!(there, here.unwrap_or_else(|e| panic!("{e}")));
    }
    // It says why it has none; its page is no stand-in then.
    let small = RenderRequest {
        width: 1,
        ..REQUEST
    };
    let none = doc.thumbnail(small).err();
    let none = none.unwrap_or_else(|| panic!("a picture"));
    assert!(none.to_string().contains("no picture that small"));
    // One that draws none of its own has its first page.
    let registry = registry(&host, "probe");
    let film = runtime::block_on(preview(&*registry.previewers()[1], Path::new("/x.film")));
    let mut film = film.unwrap_or_else(|e| panic!("{e}"));
    let first = film.render(0, REQUEST).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(film.thumbnail(REQUEST).ok(), Some(first));
}

/// A window on a folder with `book.parts`, the preview pane open.
fn window(
    dir: &Path,
    fake: &Arc<Fake>,
    plugins: Vec<Arc<dyn Extension>>,
) -> Harness<'static, RickUi> {
    let host = Arc::new(EguiHost::new());
    let app = App::new(Config {
        platform: fake.clone(),
        ui: host.clone(),
        extensions: plugins,
        config_dir: Some(fake.config_dir()),
        start: Some(local(dir)),
    });
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1200.0, 700.0))
        .with_step_dt(1.0 / 60.0)
        .build_eframe(move |cc| {
            let mut ui = RickUi::new(app, host, &cc.egui_ctx);
            ui.set_inspector_width(560.0);
            ui
        });
    until(&mut harness, "the folder is listed", |h| {
        !h.state().app().is_busy() && entry(h).is_some()
    });
    let pane = harness.state().app().model().focused;
    if !harness.state().inspector_open() {
        harness.state_mut().queue(Intent::ToggleInspector, pane);
        harness.step();
    }
    harness
}

fn until(
    harness: &mut Harness<'_, RickUi>,
    what: &str,
    done: impl Fn(&Harness<'_, RickUi>) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        harness.step();
        if done(harness) {
            return;
        }
        assert!(Instant::now() < deadline, "not so: {what}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// The one file in the folder.
fn entry(harness: &Harness<'_, RickUi>) -> Option<types::EntryId> {
    let model = harness.state().app().model();
    let (_, tab) = model.active_tab(model.focused)?;
    let file = tab.listing.rows().find(|e| e.kind == EntryKind::File);
    file.map(|e| e.id)
}

fn slot<'a>(harness: &'a Harness<'_, RickUi>) -> &'a ui_egui::preview::Slot {
    let pane = harness.state().app().model().focused;
    let slot = harness.state().previews().get(pane);
    slot.unwrap_or_else(|| panic!("no slot"))
}

/// The name of the part whose table the pane drew.
fn drawn(harness: &Harness<'_, RickUi>) -> Option<String> {
    match slot(harness).content_drawn() {
        Drawn::Grid { header, .. } => header.first().cloned(),
        _ => None,
    }
}

fn pick(harness: &mut Harness<'_, RickUi>, name: &str) {
    harness
        .get_by_role_and_label(Role::ComboBox, "Part")
        .click();
    harness.run_steps(3);
    harness.get_by_role_and_label(Role::CheckBox, name).click();
    harness.step();
}

/// In the window: a part of a plugin's document holds up no frame while it
/// is read, another choice calls it off, and *Copy* is there for its text; a
/// part that cannot be read says why, and the button and the picture for the
/// Icons view are the plugin's too.
#[test]
fn the_pane_reads_a_part_of_a_plugins_document_beside_the_window() {
    let plugins = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    install_library(plugins.path(), library("plugin_probe"));
    let loaded = load(plugins.path());
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    fs::write(dir.path().join("book.parts"), "parts").unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = window(dir.path(), &fake, loaded.extensions());
    let pane = harness.state().app().model().focused;
    let id = entry(&harness).unwrap_or_else(|| panic!("no file"));
    let change = model::SelectionChange::Set(vec![id]);
    let app = harness.state_mut().app_mut();
    app.handle(Command::Select { pane, change }, &mut Vec::new());
    until(&mut harness, "the first part", |h| {
        drawn(h).as_deref() == Some("Dawn")
    });

    pick(&mut harness, "Slow");
    let began = Instant::now();
    let mut slowest = Duration::ZERO;
    for _ in 0..10 {
        let frame = Instant::now();
        harness.step();
        slowest = slowest.max(frame.elapsed());
    }
    assert!(slot(&harness).choosing(), "it is still being read");
    assert!(slowest < SLOW / 4, "a frame waited for it: {slowest:?}");
    assert!(harness.query_by_label("Loading preview…").is_some());
    pick(&mut harness, "Dusk");
    until(&mut harness, "the other part", |h| {
        !slot(h).choosing() && drawn(h).as_deref() == Some("Dusk")
    });
    assert!(began.elapsed() < SLOW, "the slow part was waited for");

    let content = harness.state().inspector_rect();
    let content = content.unwrap_or_else(|| panic!("no pane"));
    harness
        .query_all_by_label("Copy")
        .find(|node| content.contains(node.rect().center()))
        .unwrap_or_else(|| panic!("no Copy"))
        .click();
    until(&mut harness, "something is copied", |_| {
        fake.clipboard_text().is_some()
    });
    assert_eq!(fake.clipboard_text().as_deref(), Some("parts"));

    pick(&mut harness, "Broken");
    until(&mut harness, "the reason", |h| slot(h).error().is_some());
    let error = slot(&harness).error().unwrap_or_default().to_owned();
    assert!(error.contains("the part is damaged"), "{error}");
    pick(&mut harness, "Dawn");
    until(&mut harness, "the first part again", |h| {
        drawn(h).as_deref() == Some("Dawn")
    });
    assert_eq!(slot(&harness).error(), None);

    // The button beside it.
    pick(&mut harness, "Dusk");
    until(&mut harness, "the other part again", |h| {
        drawn(h).as_deref() == Some("Dusk")
    });
    harness.step();
    harness
        .get_by_label(ui_egui::icons::for_icon(Icon::Previous))
        .click();
    until(&mut harness, "the first part once more", |h| {
        drawn(h).as_deref() == Some("Dawn")
    });

    // And the Icons view has the picture of the document.
    let mut events = Vec::new();
    let app = harness.state_mut().app_mut();
    app.handle(Command::Thumbnail { pane, id, size: 96 }, &mut events);
    let deadline = Instant::now() + Duration::from_secs(20);
    let picture = loop {
        app.poll(&mut events);
        let answers = events.drain(..).find_map(|event| match event {
            Event::Thumbnail {
                id: of,
                size: 96,
                frame,
            } if of == id => Some(frame),
            _ => None,
        });
        if let Some(frame) = answers {
            break frame;
        }
        assert!(Instant::now() < deadline, "no answer");
        std::thread::sleep(Duration::from_millis(2));
    };
    assert!(
        matches!(picture, Some(Frame::Rgba { width: SIDE, .. })),
        "{picture:?}"
    );
}
