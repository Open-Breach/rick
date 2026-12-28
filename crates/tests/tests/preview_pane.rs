//! Acceptance (preview pane layout): the Preview tab's toolbar, status bar
//! and File info card; wrap, line numbers and pretty print; the card
//! hanging under the info button, pinned per previewer and surviving files
//! and restarts; the centred card where there is nothing to show, and the
//! empty state; the pane's width never set by its content; and the Git
//! section only inside a work tree.

use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use ext::{
    Capabilities, ControlId, ControlValue, Extension, Frame, InfoSection, Manifest, Platforms,
    Points, PreviewControl, PreviewDoc, Previewer, Provider, Registry, RenderRequest, TextLayer,
    Transport, async_trait,
};
use model::SelectionChange;
use platform::{Clipboard as _, ConfigDir, Fake};
use tests::{local, media};
use types::{CancelToken, Entry, Error, ExtId, Location};
use ui_egui::keys::Intent;
use ui_egui::{EguiHost, RickUi, icons};

/// The four previewers.
fn previewers() -> Vec<Arc<dyn Extension>> {
    vec![
        Arc::new(ext_preview_text::TextPreview::new()),
        Arc::new(ext_preview_code::CodePreview::new()),
        Arc::new(ext_preview_image::ImagePreview::new()),
        Arc::new(ext_preview_pdf::PdfPreview::new()),
    ]
}

/// A window on `start`, sharing `fake` (and so its settings file) with
/// earlier windows, with the Preview tab open in a pane `pane_width` wide.
fn window(
    fake: &Arc<Fake>,
    start: &Path,
    size: egui::Vec2,
    pane_width: f32,
    extensions: Vec<Arc<dyn Extension>>,
) -> Harness<'static, RickUi> {
    let host = Arc::new(EguiHost::new());
    let app = app::App::new(app::Config {
        platform: fake.clone(),
        ui: host.clone(),
        extensions,
        config_dir: Some(fake.config_dir()),
        start: Some(local(start)),
    });
    let mut harness = Harness::builder()
        .with_size(size)
        .with_pixels_per_point(1.0)
        .build_eframe(move |cc| {
            let mut ui = RickUi::new(app, host, &cc.egui_ctx);
            ui.set_inspector_width(pane_width);
            ui
        });
    settle(&mut harness);
    // A restored session brings the Preview tab back; open it otherwise.
    if !harness.state().inspector_open() {
        let pane = harness.state().app().model().focused;
        harness.state_mut().queue(Intent::ToggleInspector, pane);
        harness.step();
    }
    harness.step();
    harness.step();
    assert!(harness.state().inspector_open());
    harness
}

fn settle(harness: &mut Harness<'_, RickUi>) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        for _ in 0..3 {
            harness.step();
        }
        if !harness.state().app().is_busy() {
            std::thread::sleep(Duration::from_millis(30));
            harness.step();
            if !harness.state().app().is_busy() {
                break;
            }
        }
        assert!(Instant::now() < deadline, "did not settle");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Selects `name` in the focused pane and steps until its preview has a
/// frame.
fn select(harness: &mut Harness<'_, RickUi>, name: &str) {
    let pane = harness.state().app().model().focused;
    let id = harness
        .state()
        .app()
        .model()
        .active_tab(pane)
        .and_then(|(_, t)| t.listing.rows().find(|e| e.name == name).map(|e| e.id))
        .unwrap_or_else(|| panic!("no entry {name}"));
    harness.state_mut().app_mut().handle(
        app::Command::Select {
            pane,
            change: SelectionChange::Set(vec![id]),
        },
        &mut Vec::new(),
    );
    let started = Instant::now();
    loop {
        harness.step();
        let slot = harness.state().previews().get(pane);
        if slot.is_some_and(|s| s.has_frame() || s.error().is_some()) {
            break;
        }
        // The rects say whether the Preview tab was drawn at all: they are
        // set by the pane's draw and stay `None` while it never ran.
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "{name}: no frame: {slot:?}; follows {:?}, preview pane {:?}, target {:?}, \
             inspector open {}, rects {:?}",
            harness.state().app().model().preview_follows(),
            harness.state().app().preview_pane(),
            harness.state().app().preview_target(),
            harness.state().inspector_open(),
            harness.state().preview_rects(),
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    harness.step();
    harness.step();
}

fn toolbar_item(harness: &Harness<'_, RickUi>, label: &str) -> Option<bool> {
    harness
        .state()
        .preview_toolbar()
        .iter()
        .find(|item| item.label == label)
        .unwrap_or_else(|| {
            panic!(
                "no toolbar item {label}: {:?}",
                harness.state().preview_toolbar()
            )
        })
        .on
}

/// The labels of the File info card's rows, in order.
fn field_labels(harness: &Harness<'_, RickUi>) -> Vec<String> {
    harness
        .state()
        .preview_fields()
        .iter()
        .map(|(label, _)| label.clone())
        .collect()
}

/// Clicks *Copy* in the preview pane's toolbar. The button is named
/// *Copy*, and *Copied* for a moment after a click (SPEC.md *Copy
/// buttons*).
fn click_copy(harness: &mut Harness<'_, RickUi>) {
    let pane_rect = harness
        .state()
        .inspector_rect()
        .unwrap_or_else(|| panic!("pane"));
    harness
        .query_all_by_label("Copy")
        .chain(harness.query_all_by_label("Copied"))
        .find(|node| pane_rect.contains(node.rect().center()))
        .unwrap_or_else(|| panic!("no Copy in the pane"))
        .click();
}

/// The value of the File info card's row `label`.
fn field(harness: &Harness<'_, RickUi>, label: &str) -> String {
    harness
        .state()
        .preview_fields()
        .iter()
        .find(|(l, _)| l == label)
        .map_or_else(
            || panic!("no field {label}: {:?}", harness.state().preview_fields()),
            |(_, value)| value.clone(),
        )
}

/// Clicks the widget labelled `glyph` inside the preview pane; the same
/// glyph or name may serve elsewhere in the window.
fn click_in_pane(harness: &mut Harness<'_, RickUi>, glyph: &str) {
    let pane_rect = harness
        .state()
        .inspector_rect()
        .unwrap_or_else(|| panic!("pane"));
    harness
        .get_all_by_label(glyph)
        .find(|node| pane_rect.contains(node.rect().center()))
        .unwrap_or_else(|| panic!("no {glyph:?} in the pane"))
        .click();
}

/// Hovers the widget labelled `glyph` and steps until `label` shows: the
/// overlay comes after egui's tooltip delay.
fn hover_until(harness: &mut Harness<'_, RickUi>, glyph: &str, label: &str) {
    let started = Instant::now();
    // One move, then the pointer stays still: egui shows a tooltip only
    // after the pointer has rested for the delay.
    harness.get_by_label(glyph).hover();
    loop {
        harness.step();
        if harness.query_by_label(label).is_some() {
            return;
        }
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "hovering {glyph:?} never showed {label:?}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn settings_text(harness: &Harness<'_, RickUi>) -> String {
    fs::read_to_string(harness.state().app().settings_path()).unwrap_or_default()
}

fn wait_settings(harness: &mut Harness<'_, RickUi>, needle: &str) -> String {
    let started = Instant::now();
    loop {
        settle(harness);
        let text = settings_text(harness);
        if text.contains(needle) {
            return text;
        }
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "settings never got {needle:?}: {text}"
        );
    }
}

/// No "Inspector"; the toolbar has the file icon, Line numbers on and Wrap
/// off; the status bar reads language, encoding and lines; toggling Wrap
/// writes the setting and the next file opens wrapped.
#[test]
fn a_text_file_shows_its_toolbar_and_status_and_wrap_is_remembered() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    fs::write(dir.path().join("notes.txt"), "Hello\nworld\n").unwrap_or_else(|e| panic!("{e}"));
    fs::write(dir.path().join("other.txt"), "one\ntwo\nthree\n").unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = window(
        &fake,
        dir.path(),
        egui::vec2(1200.0, 700.0),
        320.0,
        previewers(),
    );
    select(&mut harness, "notes.txt");

    assert!(
        harness.query_by_label_contains("Inspector").is_none(),
        "the word Inspector appears nowhere"
    );
    // The file icon sits in the pane's toolbar (and in the list row).
    let pane_rect = harness
        .state()
        .inspector_rect()
        .unwrap_or_else(|| panic!("pane"));
    assert!(
        harness
            .get_all_by_label(icons::by_extension("notes.txt"))
            .any(|node| pane_rect.contains(node.rect().center())),
        "the file icon is in the pane's toolbar"
    );
    let labels: Vec<&str> = harness
        .state()
        .preview_toolbar()
        .iter()
        .map(|i| i.label.as_str())
        .collect();
    assert_eq!(
        labels,
        ["File", "Line numbers", "Word wrap", "Copy"],
        "the text controls, then Copy closing the middle group"
    );
    assert_eq!(toolbar_item(&harness, "Line numbers"), Some(true));
    assert_eq!(toolbar_item(&harness, "Word wrap"), Some(false));
    assert_eq!(
        harness.state().preview_status(),
        "Plain text · UTF-8 · 2 lines"
    );

    harness.get_by_label(icons::WRAP).click();
    harness.step();
    harness.step();
    assert_eq!(toolbar_item(&harness, "Word wrap"), Some(true));
    let text = wait_settings(&mut harness, "wrap = true");
    assert!(text.contains("[preview.text]"), "{text}");
    assert!(text.contains("line_numbers = true"), "{text}");

    select(&mut harness, "other.txt");
    assert_eq!(
        toolbar_item(&harness, "Word wrap"),
        Some(true),
        "the default changed"
    );
    assert_eq!(
        harness.state().preview_status(),
        "Plain text · UTF-8 · 3 lines"
    );
}

/// Pretty print is off for every newly shown file and never written down.
#[test]
fn pretty_print_starts_off_for_every_file() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    fs::write(
        dir.path().join("data.json"),
        r#"{"a":[1,2,3],"b":{"c":true}}"#,
    )
    .unwrap_or_else(|e| panic!("{e}"));
    fs::write(dir.path().join("more.json"), r#"{"x":1}"#).unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = window(
        &fake,
        dir.path(),
        egui::vec2(1200.0, 700.0),
        320.0,
        previewers(),
    );
    let pane = harness.state().app().model().focused;
    select(&mut harness, "data.json");
    assert_eq!(toolbar_item(&harness, "Pretty print"), Some(false));
    let raw_lines = harness
        .state()
        .previews()
        .get(pane)
        .map_or(0, |s| s.drawn_lines().len());
    assert_eq!(raw_lines, 1, "one minified line");
    assert_eq!(harness.state().preview_status(), "JSON · UTF-8 · 1 lines");

    harness.get_by_label(icons::PRETTY_PRINT).click();
    let started = Instant::now();
    loop {
        harness.step();
        if toolbar_item(&harness, "Pretty print") == Some(true)
            && harness
                .state()
                .previews()
                .get(pane)
                .is_some_and(|s| s.drawn_lines().len() > 1)
        {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "pretty print never showed"
        );
        std::thread::sleep(Duration::from_millis(2));
    }

    select(&mut harness, "more.json");
    assert_eq!(
        toolbar_item(&harness, "Pretty print"),
        Some(false),
        "off again"
    );
    settle(&mut harness);
    assert!(
        !settings_text(&harness).contains("pretty"),
        "never remembered"
    );
}

/// Wrap off: a 400-character line is one row wider than the pane behind a
/// horizontal scrollbar. Wrap on: several rows, no horizontal scrollbar,
/// every row starting at the text column past the gutter.
#[test]
fn wrap_off_scrolls_sideways_and_wrap_on_breaks_at_the_pane_width() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let long: String = (0..400u32)
        .map(|i| char::from(b'a' + u8::try_from(i % 26).unwrap_or(0)))
        .collect();
    fs::write(dir.path().join("long.txt"), format!("{long}\nshort\n"))
        .unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = window(
        &fake,
        dir.path(),
        egui::vec2(1100.0, 700.0),
        300.0,
        previewers(),
    );
    let pane = harness.state().app().model().focused;
    select(&mut harness, "long.txt");

    let slot = harness
        .state()
        .previews()
        .get(pane)
        .unwrap_or_else(|| panic!("slot"));
    let content = harness
        .state()
        .preview_rects()
        .content
        .unwrap_or_else(|| panic!("content"));
    assert!(content.width() <= 304.0, "{content:?}");
    let first = slot
        .drawn_lines()
        .iter()
        .find(|l| l.line == 0)
        .unwrap_or_else(|| panic!("line 0 not drawn: {:?}", slot.drawn_lines()));
    assert_eq!(first.rows, 1, "one row with wrap off");
    assert!(
        first.width > content.width(),
        "{first:?} wider than {content:?}"
    );
    assert!(slot.h_scrollbar(), "a horizontal scrollbar");
    assert!(first.x > first.gutter_x, "a gutter before the text");

    harness.get_by_label(icons::WRAP).click();
    harness.step();
    harness.step();
    harness.step();
    let slot = harness
        .state()
        .previews()
        .get(pane)
        .unwrap_or_else(|| panic!("slot"));
    let first = slot
        .drawn_lines()
        .iter()
        .find(|l| l.line == 0)
        .unwrap_or_else(|| panic!("line 0 not drawn: {:?}", slot.drawn_lines()));
    assert!(first.rows > 1, "{first:?} wraps");
    assert!(first.width <= content.width(), "{first:?} fits {content:?}");
    assert!(!slot.h_scrollbar(), "no horizontal scrollbar with wrap on");
    for line in slot.drawn_lines() {
        assert!(
            line.x > line.gutter_x + 8.0,
            "{line:?}: every row starts at the text column, past the gutter"
        );
        assert!(
            (line.x - first.x).abs() < 0.5,
            "{line:?} shares the text column"
        );
    }
}

/// With wrap on, a 200 000-line file costs each frame under 16.6 ms: the
/// frame that toggles wrap and the first three scroll frames. Release
/// builds on Linux assert; others print.
#[test]
#[ignore = "timing; run with --ignored in release"]
fn two_hundred_thousand_wrapped_lines_keep_every_frame_under_the_budget() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let mut text = String::with_capacity(200_000 * 40);
    for i in 0..200_000u32 {
        text.push_str("line ");
        text.push_str(&i.to_string());
        text.push(' ');
        text.push_str(&"x".repeat((i % 97) as usize));
        text.push('\n');
    }
    fs::write(dir.path().join("big.log"), text).unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = window(
        &fake,
        dir.path(),
        egui::vec2(1200.0, 800.0),
        360.0,
        previewers(),
    );
    let pane = harness.state().app().model().focused;
    select(&mut harness, "big.log");
    let content = harness
        .state()
        .preview_rects()
        .content
        .unwrap_or_else(|| panic!("content"));

    let mut worsts = Vec::new();
    for run in 0..tests::bench::runs() {
        if run > 0 {
            // Wrap off again, so the next run toggles it on from the start.
            harness.get_by_label(icons::WRAP).click();
            harness.step();
            harness.step();
            assert_eq!(toolbar_item(&harness, "Word wrap"), Some(false));
        }
        harness.get_by_label(icons::WRAP).click();
        let started = Instant::now();
        harness.step();
        let mut frames = vec![("toggle wrap", started.elapsed())];
        harness.step();
        assert_eq!(toolbar_item(&harness, "Word wrap"), Some(true));
        harness.event(egui::Event::PointerMoved(content.center()));
        harness.step();
        for i in 0..3 {
            harness.event(egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -400.0),
                phase: egui::TouchPhase::Move,
                modifiers: egui::Modifiers::default(),
            });
            let started = Instant::now();
            harness.step();
            frames.push((["scroll 1", "scroll 2", "scroll 3"][i], started.elapsed()));
        }
        let drawn = harness
            .state()
            .previews()
            .get(pane)
            .map_or(0, |s| s.drawn_lines().len());
        println!("200k lines wrapped: {frames:?}; {drawn} lines laid out in the last frame");
        assert!(
            drawn > 0 && drawn < 400,
            "only the visible lines are laid out: {drawn}"
        );
        worsts.push(
            frames
                .iter()
                .map(|(_, took)| *took)
                .max()
                .unwrap_or_default(),
        );
    }
    tests::bench::record("wrap-frame", &worsts);
}

/// One card for a photo's facts (SPEC.md *File info card*): its rows are
/// the previewer's fields with *Modified* after *Size*; hovering the info
/// button hangs the card under it with the first five and *Show all n
/// fields*; the pin, or a click on the button, pins it above the content,
/// which moves down; the pin is the previewer's, so another photo keeps it
/// and so does a restart; a click unpins.
#[test]
#[allow(clippy::too_many_lines)]
fn the_file_info_card_hovers_pins_and_the_pin_survives_files_and_restarts() {
    use ui_egui::inspector::Info;
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    fs::write(dir.path().join("a.jpg"), media::photo_jpeg(80, 60))
        .unwrap_or_else(|e| panic!("{e}"));
    fs::write(dir.path().join("b.jpg"), media::photo_jpeg(60, 80))
        .unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = window(
        &fake,
        dir.path(),
        egui::vec2(1200.0, 700.0),
        440.0,
        previewers(),
    );
    select(&mut harness, "a.jpg");

    assert_eq!(harness.state().preview_info(), Info::Unpinned);
    let labels = field_labels(&harness);
    assert_eq!(
        labels[..4],
        ["Format", "Dimensions", "Size", "Modified"],
        "the pane supplies Modified after Size: {labels:?}"
    );
    assert_eq!(field(&harness, "Camera"), "Rick Cameras");
    assert_eq!(field(&harness, "Dimensions"), "80 × 60");
    // As the Date format setting writes it: smart with the time, and the
    // picture was written a moment ago.
    let modified = field(&harness, "Modified");
    assert!(modified.starts_with("Today "), "{modified}");
    assert_eq!(modified.len(), "Today 17:29".len(), "{modified}");
    assert!(
        harness.state().preview_rects().panel.is_none(),
        "nothing pinned yet"
    );
    assert!(
        harness.query_by_label("Rick Cameras").is_none(),
        "the rows are hidden until the button is hovered"
    );

    // Hover: the card hangs under the button, inside the pane, with the
    // name, the type and the size in its head, five rows and the line
    // that unfolds the rest.
    let all = labels.len();
    hover_until(&mut harness, "File info", "Rick Cameras");
    assert!(
        harness
            .query_all_by_label_contains("JPEG image  ·  ")
            .next()
            .is_some(),
        "the type and the size under the name"
    );
    let rects = harness.state().preview_rects();
    let card = rects
        .popover
        .unwrap_or_else(|| panic!("the popover: {rects:?}"));
    let content = rects.content.unwrap_or_else(|| panic!("content"));
    assert!(card.width() <= 360.5, "{card:?}");
    assert!(
        card.top() >= content.top() && card.right() <= content.right(),
        "{card:?} in {content:?}"
    );
    harness.get_by_label(format!("Show all {all} fields").as_str());
    assert!(
        harness.query_by_label("Model").is_none(),
        "the sixth row waits behind the line"
    );

    // The pin in the card's head pins it: the card sits above the
    // content, which keeps its place in the pane and gives up the room.
    harness.get_by_label("Pin file info").click();
    settle(&mut harness);
    let rects = harness.state().preview_rects();
    let panel = rects.panel.unwrap_or_else(|| panic!("pinned: {rects:?}"));
    assert!(rects.popover.is_none(), "{rects:?}");
    assert!(panel.height() > 150.0, "{panel:?}");
    assert!(
        (panel.width() - (content.width() - 24.0)).abs() < 1.0,
        "the pane's width inside the content's margin: {panel:?}"
    );
    assert_eq!(harness.state().preview_info(), Info::Pinned);
    wait_settings(&mut harness, "preview-image = true");
    let frame = harness
        .state()
        .previews()
        .get(
            harness
                .state()
                .app()
                .preview_pane()
                .unwrap_or_else(|| panic!("pane")),
        )
        .and_then(ui_egui::preview::Slot::frame_rect)
        .unwrap_or_else(|| panic!("a frame"));
    assert!(frame.top() >= panel.bottom(), "{frame:?} under {panel:?}");

    // Another photo keeps the pin: it is the previewer's.
    select(&mut harness, "b.jpg");
    assert_eq!(harness.state().preview_info(), Info::Pinned);
    assert_eq!(field(&harness, "Dimensions"), "60 × 80");

    // And a restart.
    drop(harness);
    let mut harness = window(
        &fake,
        dir.path(),
        egui::vec2(1200.0, 700.0),
        440.0,
        previewers(),
    );
    select(&mut harness, "a.jpg");
    assert_eq!(
        harness.state().preview_info(),
        Info::Pinned,
        "the pin survives a restart"
    );
    assert!(harness.state().preview_rects().panel.is_some());

    // Show all n fields unfolds the rest in place, each further section
    // under its title; the line folds them again.
    assert!(harness.query_by_label("EXIF").is_none());
    click_in_pane(&mut harness, &format!("Show all {all} fields"));
    settle(&mut harness);
    harness.get_by_label("EXIF");
    harness.get_by_label("Make");

    // A click on the info button unpins.
    click_in_pane(&mut harness, "File info");
    settle(&mut harness);
    assert_eq!(harness.state().preview_info(), Info::Unpinned);
    assert!(harness.state().preview_rects().panel.is_none());
    let started = Instant::now();
    while settings_text(&harness).contains("preview-image = true") {
        settle(&mut harness);
        assert!(started.elapsed() < Duration::from_secs(10), "still pinned");
    }
}

/// A landscape A3 page and a 6000-pixel-wide image in a 300-point pane: the
/// pane stays 300 points wide and the frame is drawn no wider.
#[test]
fn wide_frames_fit_a_narrow_pane_instead_of_widening_it() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    fs::write(dir.path().join("a3.pdf"), media::pdf(1, 1190, 842))
        .unwrap_or_else(|e| panic!("{e}"));
    let wide = image::RgbaImage::from_fn(6000, 400, |x, y| {
        image::Rgba([
            u8::try_from(x / 24).unwrap_or(255),
            u8::try_from(y / 2).unwrap_or(255),
            90,
            255,
        ])
    });
    let mut bytes = std::io::Cursor::new(Vec::new());
    wide.write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap_or_else(|e| panic!("{e}"));
    fs::write(dir.path().join("wide.png"), bytes.into_inner()).unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = window(
        &fake,
        dir.path(),
        egui::vec2(1100.0, 700.0),
        300.0,
        previewers(),
    );
    let pane = harness.state().app().model().focused;
    let pane_width = harness.state().inspector_rect().map_or(0.0, |r| r.width());
    // The dock's divider and its rounding take a few points.
    assert!((pane_width - 300.0).abs() < 4.0, "{pane_width}");

    let check = |harness: &mut Harness<'_, RickUi>, name: &str| {
        select(harness, name);
        for _ in 0..3 {
            harness.step();
        }
        let width = harness.state().inspector_rect().map_or(0.0, |r| r.width());
        assert!(
            (width - pane_width).abs() < 0.5,
            "{name}: the pane is {width} wide, it opened {pane_width} wide"
        );
        let slot = harness
            .state()
            .previews()
            .get(pane)
            .unwrap_or_else(|| panic!("slot"));
        assert!(slot.has_frame(), "{name}: {slot:?}");
        let frame = slot
            .frame_rect()
            .unwrap_or_else(|| panic!("{name}: no frame rect"));
        assert!(frame.width() <= width + 0.5, "{name}: frame {frame:?}");
        let content = harness
            .state()
            .preview_rects()
            .content
            .unwrap_or_else(|| panic!("content"));
        assert!(
            frame.width() > content.width() * 0.8,
            "{name}: the frame uses the width: {frame:?} in {content:?}"
        );
    };
    check(&mut harness, "wide.png");
    // A raster has Fit and 1:1, with Fit on.
    assert_eq!(toolbar_item(&harness, "Fit"), Some(true));
    assert_eq!(toolbar_item(&harness, "1:1"), Some(false));
    assert!(harness.state().preview_status().starts_with("6000 × 400"));
    if ext_preview_pdf::available() {
        check(&mut harness, "a3.pdf");
        // A paged document has the pager instead of Fit and 1:1.
        assert_eq!(toolbar_item(&harness, "Previous page"), None);
        assert_eq!(toolbar_item(&harness, "Next page"), None);
        assert!(
            !harness
                .state()
                .preview_toolbar()
                .iter()
                .any(|item| item.label == "Fit"),
            "{:?}",
            harness.state().preview_toolbar()
        );
        assert!(harness.state().preview_status().starts_with("1 page"));
    } else {
        assert!(
            std::env::var_os("RICK_REQUIRE_PDFIUM").is_none(),
            "pdfium required but not found"
        );
    }
}

/// A fitted picture sits in the middle of the content; at 1:1 it pans by
/// dragging; the status bar is as high as the file list's status line.
#[test]
fn fitted_frames_are_centred_and_actual_size_pans_by_dragging() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let wide = image::RgbaImage::from_fn(1600, 300, |x, y| {
        image::Rgba([
            u8::try_from(x / 7).unwrap_or(255),
            u8::try_from(y).unwrap_or(255),
            120,
            255,
        ])
    });
    let mut bytes = std::io::Cursor::new(Vec::new());
    wide.write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap_or_else(|e| panic!("{e}"));
    fs::write(dir.path().join("wide.png"), bytes.into_inner()).unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = window(
        &fake,
        dir.path(),
        egui::vec2(1100.0, 700.0),
        400.0,
        previewers(),
    );
    let pane = harness.state().app().model().focused;
    select(&mut harness, "wide.png");

    // Fitted: centred both ways in the content.
    let rects = harness.state().preview_rects();
    let content = rects.content.unwrap_or_else(|| panic!("content"));
    let frame = harness
        .state()
        .previews()
        .get(pane)
        .and_then(ui_egui::preview::Slot::frame_rect)
        .unwrap_or_else(|| panic!("frame"));
    assert!(
        (frame.center() - content.center()).length() < 1.5,
        "frame {frame:?} centred in {content:?}"
    );
    assert!(
        frame.width() <= content.width() + 0.5 && frame.width() < 1600.0,
        "fitted into the pane: {frame:?} in {content:?}"
    );

    // The status bar is the explorer footer's height (issue 79 item 4).
    let status = rects.status.unwrap_or_else(|| panic!("status"));
    let footer = ui_egui::footer_height(model::Density::Comfortable);
    assert!(
        (status.height() - footer).abs() < 0.5,
        "status {status:?} against {footer}"
    );

    // 1:1: the picture is wider than the pane and dragging it pans.
    click_in_pane(&mut harness, icons::ACTUAL_SIZE);
    let started = Instant::now();
    loop {
        harness.step();
        let slot = harness.state().previews().get(pane);
        if slot.is_some_and(|s| s.actual_size && s.has_frame() && !s.rendering()) {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "no 1:1 frame: {slot:?}"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    harness.step();
    assert_eq!(toolbar_item(&harness, "1:1"), Some(true));
    let before = harness
        .state()
        .previews()
        .get(pane)
        .map_or(egui::Vec2::ZERO, ui_egui::preview::Slot::pan_offset);
    assert_eq!(before, egui::Vec2::ZERO);
    let from = content.center();
    drag(&mut harness, from, from - egui::vec2(120.0, 0.0));
    let after = harness
        .state()
        .previews()
        .get(pane)
        .map_or(egui::Vec2::ZERO, ui_egui::preview::Slot::pan_offset);
    assert!(
        after.x > 60.0 && after.y.abs() < 1.0,
        "dragging left pans right: {before:?} -> {after:?}"
    );
}

/// Issue 220 (SPEC.md *Audio and video*): a video filmed upright is shown
/// upright inside the pane as it is. Its frame is taller than wide, fitted
/// and centred with the pane's background at its sides, and the pane, its
/// toolbar with the transport and its status bar are exactly where a clip
/// that lies has them.
#[cfg(feature = "gstreamer")]
#[test]
fn an_upright_video_is_letterboxed_and_the_pane_and_its_transport_stay() {
    use ext_preview_media::fixtures::encode;
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    // Both are stored 640 × 480; the second says it is turned by a quarter.
    let encoded = encode::mp4(&dir.path().join("lying.mp4"), 30, 640, 480)
        .and_then(|()| encode::mp4_turned(&dir.path().join("upright.mp4"), 30, 640, 480, 90));
    if let Err(error) = encoded {
        eprintln!("mp4 fixtures: {error}; not shown here");
        assert!(
            std::env::var_os("RICK_REQUIRE_GSTREAMER").is_none(),
            "GStreamer required but {error}"
        );
        return;
    }
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = window(
        &fake,
        dir.path(),
        egui::vec2(1100.0, 700.0),
        500.0,
        vec![Arc::new(ext_preview_media::MediaPreview::new())],
    );
    let pane = harness.state().app().model().focused;

    // The pane, its parts, its toolbar, and the frame with its pixel size.
    let shown = |harness: &mut Harness<'_, RickUi>, name: &str| {
        select(harness, name);
        for _ in 0..3 {
            harness.step();
        }
        let slot = harness
            .state()
            .previews()
            .get(pane)
            .unwrap_or_else(|| panic!("slot"));
        assert!(slot.has_frame(), "{name}: {slot:?}");
        (
            harness.state().inspector_rect(),
            harness.state().preview_rects(),
            harness.state().preview_toolbar().to_vec(),
            slot.frame_size(0),
            slot.frame_rect()
                .unwrap_or_else(|| panic!("{name}: no frame rect")),
        )
    };
    let (lying_pane, lying_rects, lying_toolbar, lying_size, lying) =
        shown(&mut harness, "lying.mp4");
    let (pane_rect, rects, toolbar, size, upright) = shown(&mut harness, "upright.mp4");

    // The frames: as stored, and turned.
    assert_eq!(lying_size, Some((640, 480)));
    assert_eq!(
        size,
        Some((480, 640)),
        "the upright clip's frame is upright"
    );

    // Nothing of the pane moved for it: not the pane, not the toolbar and
    // the transport in it, not the content area, not the status bar.
    assert!(pane_rect.is_some());
    assert_eq!(pane_rect, lying_pane, "the pane");
    assert_eq!(rects, lying_rects, "the pane's parts");
    assert_eq!(toolbar, lying_toolbar, "the toolbar and its transport");
    assert!(
        toolbar.iter().any(|item| item.label.starts_with("Play")),
        "the transport is in the toolbar: {toolbar:?}"
    );

    // Fitted into the content and centred, the pane's background at its
    // sides; the lying clip takes the width instead.
    let content = rects.content.unwrap_or_else(|| panic!("content"));
    let scale = (content.width() / 480.0)
        .min(content.height() / 640.0)
        .min(1.0);
    assert!(
        (upright.width() - 480.0 * scale).abs() < 1.0
            && (upright.height() - 640.0 * scale).abs() < 1.0,
        "three to four, fitted: {upright:?} in {content:?}"
    );
    assert!(
        (upright.center() - content.center()).length() < 1.5,
        "{upright:?} centred in {content:?}"
    );
    assert!(
        content.contains_rect(upright.shrink(0.5)),
        "inside the content: {upright:?} in {content:?}"
    );
    assert!(
        upright.left() - content.left() > 8.0 && content.right() - upright.right() > 8.0,
        "bands at its sides: {upright:?} in {content:?}"
    );
    assert!(
        lying.width() > lying.height() && lying.width() > upright.width(),
        "the lying clip is wider: {lying:?}"
    );
}

/// A film whose frames are drawn only while the test lets them.
#[derive(Default)]
struct Reel {
    /// Frames asked for, and whether they have to wait.
    drawn: Mutex<(usize, bool)>,
    go: Condvar,
    playing: AtomicBool,
    torn: AtomicBool,
}

impl Reel {
    fn hold(&self, on: bool) {
        self.drawn.lock().unwrap_or_else(PoisonError::into_inner).1 = on;
        self.go.notify_all();
    }

    fn asked_for(&self) -> usize {
        self.drawn.lock().unwrap_or_else(PoisonError::into_inner).0
    }
}

impl Transport for Reel {
    fn play(&self) {
        self.playing.store(true, Ordering::SeqCst);
    }
    fn pause(&self) {
        self.playing.store(false, Ordering::SeqCst);
    }
    fn seek(&self, _to: Duration) {}
    fn position(&self) -> Duration {
        Duration::ZERO
    }
    fn duration(&self) -> Option<Duration> {
        Some(Duration::from_mins(1))
    }
    fn playing(&self) -> bool {
        self.playing.load(Ordering::SeqCst)
    }
}

/// Shows it for every file.
struct Reels {
    manifest: Manifest,
    reel: Arc<Reel>,
}

impl Extension for Reels {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }
    fn register(&self, reg: &mut Registry) -> Result<(), Error> {
        reg.previewer(Arc::new(Projector(Arc::clone(&self.reel))));
        Ok(())
    }
}

struct Projector(Arc<Reel>);

#[async_trait]
impl Previewer for Projector {
    fn id(&self) -> ExtId {
        ExtId("reels")
    }
    fn score(&self, _entry: &Entry, _sniff: &[u8]) -> u8 {
        250
    }
    async fn open(
        &self,
        _loc: &Location,
        _provider: Arc<dyn Provider>,
        _cancel: CancelToken,
    ) -> Result<Box<dyn PreviewDoc>, Error> {
        Ok(Box::new(Shown(Arc::clone(&self.0))))
    }
}

struct Shown(Arc<Reel>);

impl PreviewDoc for Shown {
    fn pages(&self) -> Option<usize> {
        None
    }
    fn render(&mut self, _page: usize, _req: RenderRequest) -> Result<Frame, Error> {
        let mut drawn = self.0.drawn.lock().unwrap_or_else(PoisonError::into_inner);
        drawn.0 += 1;
        let wait = Duration::from_secs(20);
        let held = self.0.go.wait_timeout_while(drawn, wait, |drawn| drawn.1);
        drop(held);
        assert!(!self.0.torn.load(Ordering::SeqCst), "the reel is torn");
        Ok(Frame::Rgba {
            width: 4,
            height: 4,
            data: vec![255; 64].into(),
        })
    }
    fn text_layer(&self) -> Option<&TextLayer> {
        None
    }
    fn sections(&self) -> Vec<InfoSection> {
        Vec::new()
    }
    fn status(&self) -> Vec<String> {
        Vec::new()
    }
    fn controls(&self) -> Vec<PreviewControl> {
        Vec::new()
    }
    fn set_control(&mut self, _id: ControlId, _value: ControlValue) -> Result<(), Error> {
        Err(Error::Unsupported("no controls"))
    }
    fn transport(&self) -> Option<Arc<dyn Transport>> {
        let reel = Arc::clone(&self.0);
        Some(reel)
    }
}

/// While a frame is drawn on another thread the pane has no document, but
/// the transport stays in the toolbar and takes a click. It goes with a
/// document that does not come back.
#[test]
fn a_click_on_pause_while_a_frame_is_drawn_is_not_lost() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    fs::write(dir.path().join("film.reel"), b"reel").unwrap_or_else(|e| panic!("{e}"));
    let reel = Arc::new(Reel::default());
    let reels = Reels {
        manifest: Manifest {
            id: ExtId("reels"),
            name: "Reels",
            description: "",
            icon: "",
            version: ext::Version::new(0, 1, 0),
            api_version: ext::API_VERSION,
            requires: Capabilities::empty(),
            points: Points::PREVIEWER,
            platforms: Platforms::ALL,
            previews: &[],
            markers: &[],
            permissions: &[],
            connections: &[],
            commands: &[],
        },
        reel: Arc::clone(&reel),
    };
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let size = egui::vec2(1100.0, 700.0);
    let mut harness = window(&fake, dir.path(), size, 500.0, vec![Arc::new(reels)]);
    select(&mut harness, "film.reel");
    let click = |harness: &mut Harness<'_, RickUi>, glyph: &str| {
        harness.get_by_label(glyph).click();
        harness.step();
        harness.step();
    };

    // The next frame does not end.
    reel.hold(true);
    let before = reel.asked_for();
    click(&mut harness, icons::PLAY);
    assert!(reel.playing());
    let until = |harness: &mut Harness<'_, RickUi>, what: &str, done: &dyn Fn(&RickUi) -> bool| {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !done(harness.state()) {
            assert!(Instant::now() < deadline, "{what}");
            harness.step();
            std::thread::sleep(Duration::from_millis(2));
        }
    };
    until(&mut harness, "no frame is asked for", &|_| {
        reel.asked_for() > before
    });
    harness.step();
    let pane = harness.state().app().model().focused;
    let slot = harness.state().previews().get(pane);
    assert!(slot.is_some_and(ui_egui::preview::Slot::rendering));
    let before = reel.asked_for();
    click(&mut harness, icons::PAUSE);
    assert!(!reel.playing(), "the click was lost");
    // The frame under way is from before the pause, so there is another.
    reel.hold(false);
    until(
        &mut harness,
        "the picture of the pause is not drawn",
        &|_| reel.asked_for() > before,
    );

    reel.torn.store(true, Ordering::SeqCst);
    click(&mut harness, icons::PLAY);
    until(&mut harness, "the document came back", &|ui| {
        let slot = ui.previews().get(pane);
        slot.is_some_and(|slot| slot.error().is_some())
    });
    harness.step();
    assert!(harness.query_by_label(icons::PLAY).is_none());
    assert!(harness.query_by_label(icons::PAUSE).is_none());
}

/// Presses the primary button at `from`, moves to `to` in small steps and
/// releases.
fn drag(harness: &mut Harness<'_, RickUi>, from: egui::Pos2, to: egui::Pos2) {
    harness.event(egui::Event::PointerMoved(from));
    harness.step();
    harness.event(egui::Event::PointerButton {
        pos: from,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::default(),
    });
    harness.step();
    for i in 1..=8u8 {
        let pos = from + (to - from) * (f32::from(i) / 8.0);
        harness.event(egui::Event::PointerMoved(pos));
        harness.step();
    }
    harness.event(egui::Event::PointerButton {
        pos: to,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::default(),
    });
    harness.step();
    harness.step();
}

/// Runs `git` in `dir`.
fn git(dir: &Path, args: &[&str]) {
    let output = std::process::Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .unwrap_or_else(|e| panic!("git: {e}"));
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// The Git badge appears for a file inside a work tree and not outside.
#[test]
fn the_git_section_appears_only_inside_a_work_tree() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let repo = dir.path().join("repo");
    let plain = dir.path().join("plain");
    fs::create_dir_all(&repo).unwrap_or_else(|e| panic!("{e}"));
    fs::create_dir_all(&plain).unwrap_or_else(|e| panic!("{e}"));
    fs::write(repo.join("tracked.txt"), "one\n").unwrap_or_else(|e| panic!("{e}"));
    fs::write(plain.join("loose.txt"), "two\n").unwrap_or_else(|e| panic!("{e}"));
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["config", "user.name", "Rick Test"]);
    git(&repo, &["config", "user.email", "rick@example.com"]);
    git(&repo, &["config", "commit.gpgsign", "false"]);
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "first"]);

    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut extensions = previewers();
    extensions.push(Arc::new(ext_git::GitExtension::new()));
    let mut harness = window(&fake, &repo, egui::vec2(1200.0, 700.0), 320.0, extensions);
    select(&mut harness, "tracked.txt");
    // The Git section arrives with the decoration job, which may land after
    // the preview's first frame.
    let started = Instant::now();
    while !field_labels(&harness).iter().any(|l| l == "Branch")
        && started.elapsed() < Duration::from_secs(10)
    {
        harness.step();
    }
    assert_eq!(field(&harness, "Branch"), "main");
    // It is a section of the one card, after the previewer's: unfolded,
    // it stands under its title.
    let all = field_labels(&harness).len();
    let unfold = format!("Show all {all} fields");
    hover_until(&mut harness, "File info", &unfold);
    harness.get_by_label(unfold.as_str()).click();
    settle(&mut harness);
    harness.get_by_label("GIT");
    harness.get_by_label("main");

    let pane = harness.state().app().model().focused;
    harness.state_mut().app_mut().handle(
        app::Command::Navigate {
            pane,
            to: local(&plain),
        },
        &mut Vec::new(),
    );
    settle(&mut harness);
    select(&mut harness, "loose.txt");
    assert!(
        !field_labels(&harness).iter().any(|l| l == "Branch"),
        "{:?}",
        harness.state().preview_fields()
    );
}

/// The table of the pane's content as last drawn.
fn table_of(harness: &Harness<'_, RickUi>) -> ui_egui::table::Drawn {
    let pane = harness.state().app().model().focused;
    harness
        .state()
        .previews()
        .get(pane)
        .and_then(|slot| slot.content_state().table.clone())
        .unwrap_or_else(|| panic!("the content is no table"))
}

/// Issue 139, item 6 (SPEC.md *Tables in previews*): the archive tree and
/// the CSV grid are one table — a 30 px header band with a divider
/// between every pair of header cells, the rows starting right under it;
/// a divider dragged resizes the column before it, never under 48 px, and
/// the last column takes the rest; a double-click fits the column; the
/// widths are remembered per previewer, by position, across files and
/// restarts.
#[test]
#[allow(clippy::too_many_lines)]
fn preview_tables_share_a_header_whose_dividers_resize_and_are_remembered() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    fs::write(
        dir.path().join("data.csv"),
        "id,title,description,price\n1,Rick,Fast listing,0.00\n2,Multi-line field,First line,12.50\n",
    )
    .unwrap_or_else(|e| panic!("{e}"));
    for name in ["bundle.zip", "other.zip"] {
        fs::write(
            dir.path().join(name),
            ext_preview_archive::fixtures::sample_zip(),
        )
        .unwrap_or_else(|e| panic!("{e}"));
    }
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let size = egui::vec2(1400.0, 700.0);
    let mut harness = window(&fake, dir.path(), size, 600.0, content_previewers());

    // The archive tree: Name, Type, Modified, Size and Packed.
    select(&mut harness, "bundle.zip");
    let table = table_of(&harness);
    let content = harness
        .state()
        .preview_rects()
        .content
        .unwrap_or_else(|| panic!("content"));
    assert!((table.header.height() - 30.0).abs() < 0.1, "{table:?}");
    assert!((table.header.top() - content.top()).abs() < 0.1);
    assert_eq!(table.widths.len(), 5, "{table:?}");
    assert_eq!(
        table.dividers.len(),
        4,
        "one between every pair of header cells"
    );
    for title in ["Name", "Type", "Modified", "Size", "Packed"] {
        assert!(in_pane(&harness, title) >= 1, "the {title} title");
    }
    let first = table.first_row.unwrap_or_else(|| panic!("rows"));
    assert!(
        (first.top() - table.header.bottom()).abs() < 0.1,
        "the first row sits right under the header: {table:?}"
    );
    assert!(table.widths.iter().all(|w| *w >= 48.0), "{table:?}");
    let total: f32 = table.widths.iter().sum();
    assert!(
        (total - content.width()).abs() < 1.0,
        "the last column takes the rest: {table:?} in {content:?}"
    );

    // Dragging the second divider widens Type by the drag, and the last
    // column gives the room.
    let y = table.header.center().y;
    let divider = egui::pos2(table.dividers[1], y);
    drag(&mut harness, divider, divider + egui::vec2(40.0, 0.0));
    settle(&mut harness);
    let wider = table_of(&harness);
    // The first few points of a drag are egui's threshold.
    let grown = wider.widths[1] - table.widths[1];
    assert!(
        (33.0..=40.5).contains(&grown),
        "{:?} -> {:?}",
        table.widths,
        wider.widths
    );
    assert!((wider.widths[0] - table.widths[0]).abs() < 0.1);
    assert!((wider.widths[4] - (table.widths[4] - grown)).abs() < 0.1);
    let text = wait_settings(&mut harness, "preview-archive = [");
    assert!(text.contains("[preview.columns]"), "{text}");

    // No column gets narrower than 48 px.
    let divider = egui::pos2(wider.dividers[1], y);
    drag(&mut harness, divider, divider - egui::vec2(400.0, 0.0));
    settle(&mut harness);
    let narrow = table_of(&harness);
    assert!((narrow.widths[1] - 48.0).abs() < 0.1, "{narrow:?}");

    // A double-click fits the column to the cells in view: Type holds
    // "Folder" and extensions, which need more than 48 px with the padding.
    // Both clicks go into one frame's input: the harness's clock moves a
    // quarter second per frame, more than the double-click window.
    let divider = egui::pos2(narrow.dividers[1], y);
    harness.event(egui::Event::PointerMoved(divider));
    harness.step();
    for _ in 0..2 {
        for pressed in [true, false] {
            harness.input_mut().events.push(egui::Event::PointerButton {
                pos: divider,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::default(),
            });
        }
    }
    harness.step();
    settle(&mut harness);
    let fitted = table_of(&harness);
    assert!(
        fitted.widths[1] > 48.5 && fitted.widths[1] < table.widths[1] + 40.0,
        "{fitted:?}"
    );

    // Another archive opens with the widths the first was left with, and
    // so does a new window.
    select(&mut harness, "other.zip");
    let other = table_of(&harness);
    assert!(
        (other.widths[1] - fitted.widths[1]).abs() < 1.0,
        "{other:?} after {fitted:?}"
    );
    let remembered = fitted.widths[1];
    settle(&mut harness);
    let fitted_text = format!("{}", remembered.round());
    wait_settings(&mut harness, &fitted_text);
    drop(harness);
    let mut harness = window(&fake, dir.path(), size, 600.0, content_previewers());
    select(&mut harness, "bundle.zip");
    assert!(
        (table_of(&harness).widths[1] - remembered).abs() < 1.0,
        "the widths survive a restart"
    );

    // The CSV grid is the same table, its widths kept by position under
    // its own previewer.
    select(&mut harness, "data.csv");
    let grid = table_of(&harness);
    assert!((grid.header.height() - 30.0).abs() < 0.1);
    assert_eq!(grid.widths.len(), 4);
    assert_eq!(grid.dividers.len(), 3);
    let y = grid.header.center().y;
    let divider = egui::pos2(grid.dividers[0], y);
    drag(&mut harness, divider, divider + egui::vec2(30.0, 0.0));
    settle(&mut harness);
    let grown = table_of(&harness).widths[0] - grid.widths[0];
    assert!((23.0..=30.5).contains(&grown), "{grown}");
    wait_settings(&mut harness, "preview-markup = [");
}

/// Selects `name` and steps until the pane shows its placeholder for it.
fn select_unclaimed(harness: &mut Harness<'_, RickUi>, name: &str) {
    let pane = harness.state().app().model().focused;
    let id = harness
        .state()
        .app()
        .model()
        .active_tab(pane)
        .and_then(|(_, t)| t.listing.rows().find(|e| e.name == name).map(|e| e.id))
        .unwrap_or_else(|| panic!("no entry {name}"));
    harness.state_mut().app_mut().handle(
        app::Command::Select {
            pane,
            change: SelectionChange::Set(vec![id]),
        },
        &mut Vec::new(),
    );
    let started = Instant::now();
    loop {
        harness.step();
        let slot = harness.state().previews().get(pane);
        if slot.is_some_and(|s| s.placeholder().is_some() || s.error().is_some()) {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "{name}: no placeholder: {slot:?}, shown by {:?}",
            slot.and_then(ui_egui::preview::Slot::previewer)
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    harness.step();
    harness.step();
}

/// Issue 139, item 5, *No previewer*, as issue 149 changed it: without
/// the hex view loaded, a file nobody claims shows the File info card,
/// centred — not a bare line: its head says *no previewer for .bin*, or
/// *plugin available* when a disabled plugin's manifest claims the type;
/// its rows are where the file is, when it was modified and its
/// permissions; and its one button is *Open with…*. *Open as hex* is gone:
/// with the hex view loaded it takes such a file by itself (the test
/// below).
/// The names the focused pane lists.
fn listed(harness: &Harness<'_, RickUi>) -> Vec<String> {
    let model = harness.state().app().model();
    model
        .active_tab(model.focused)
        .map(|(_, t)| t.listing.rows().map(|e| e.name.clone()).collect())
        .unwrap_or_default()
}

/// Acceptance (issue 219, item 5; SPEC.md *An empty file*): a file of 0
/// bytes is given to no previewer, the hex view included. The pane shows
/// the File info card, centred: the type, the size and *This file is
/// empty* under the name, the rows of *No previewer*, and one button,
/// **Move to trash**, a secondary one. The button is the action: the file
/// goes to the trash, and Undo brings it back.
#[test]
// One file from its card to the trash and back.
#[allow(clippy::too_many_lines)]
fn an_empty_file_shows_the_card_with_move_to_trash_and_goes_to_no_previewer() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    fs::write(dir.path().join("empty.txt"), b"").unwrap_or_else(|e| panic!("{e}"));
    fs::write(dir.path().join("empty.bin"), b"").unwrap_or_else(|e| panic!("{e}"));
    fs::write(dir.path().join("notes.txt"), b"some text\n").unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    // With the hex view loaded every other file has a previewer.
    let mut extensions = previewers();
    extensions.push(Arc::new(ext_preview_hex::HexPreview::new()));
    let mut harness = window(
        &fake,
        dir.path(),
        egui::vec2(1300.0, 700.0),
        520.0,
        extensions,
    );
    let pane = harness.state().app().model().focused;

    for name in ["empty.txt", "empty.bin"] {
        select_unclaimed(&mut harness, name);
        let slot = harness
            .state()
            .previews()
            .get(pane)
            .unwrap_or_else(|| panic!("slot"));
        assert_eq!(
            slot.placeholder().map(|p| p.empty),
            Some(true),
            "{name} is empty"
        );
        assert!(!slot.has_frame(), "{name}: no hex dump, no frame");
        assert!(slot.text_view().is_none(), "{name}: no text view");
        assert!(slot.error().is_none(), "{name}: not an error");
        for _ in 0..3 {
            harness.step();
        }
        // The head: the type, the size and why there is nothing to show.
        assert!(in_pane(&harness, name) >= 1, "the name of {name}");
        assert_eq!(
            harness
                .query_all_by_label_contains("  ·  0 B  ·  This file is empty")
                .count(),
            1,
            "the head of {name}"
        );
        assert!(
            harness
                .query_all_by_label_contains("Binary file")
                .next()
                .is_none(),
            "{name} is not called binary for being empty"
        );
        assert!(
            harness
                .query_all_by_label_contains("(empty file)")
                .next()
                .is_none(),
            "{name}: the hex view's line is not reached"
        );
        // The rows of *No previewer*, and the one button.
        for label in ["Location", "Modified"] {
            assert_eq!(in_pane(&harness, label), 1, "the {label} row of {name}");
        }
        assert_eq!(in_pane(&harness, "Move to trash"), 1, "{name}");
        assert!(harness.query_by_label("Open with…").is_none(), "{name}");
    }

    // The button is a secondary one: on `bg/control`, not `accent/button`.
    let scheme = ui_egui::theme::scheme_of(&harness.ctx);
    let pane_rect = harness
        .state()
        .inspector_rect()
        .unwrap_or_else(|| panic!("pane"));
    let button = harness
        .query_all_by_label("Move to trash")
        .map(|n| n.rect())
        .find(|r| pane_rect.contains(r.center()))
        .unwrap_or_else(|| panic!("no button"));
    let fills: Vec<egui::Color32> = harness
        .output()
        .shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            egui::Shape::Rect(r) if (r.rect.center() - button.center()).length() < 1.0 => {
                Some(r.fill)
            }
            _ => None,
        })
        .collect();
    assert_eq!(fills, [scheme.bg_control], "a secondary button");

    // A file with something in it has its previewer as before.
    select(&mut harness, "notes.txt");
    settle(&mut harness);
    assert!(
        harness
            .state()
            .previews()
            .get(pane)
            .is_some_and(|slot| slot.placeholder().is_none() && slot.text_view().is_some()),
        "notes.txt is shown as text"
    );

    // Move to trash removes the file; Undo brings it back.
    select_unclaimed(&mut harness, "empty.bin");
    for _ in 0..3 {
        harness.step();
    }
    click_in_pane(&mut harness, "Move to trash");
    let started = Instant::now();
    while listed(&harness).iter().any(|n| n == "empty.bin") {
        settle(&mut harness);
        assert!(started.elapsed() < Duration::from_secs(10), "not trashed");
    }
    assert!(
        !dir.path().join("empty.bin").exists(),
        "gone from the folder"
    );
    harness
        .state_mut()
        .app_mut()
        .handle(app::Command::Undo, &mut Vec::new());
    let started = Instant::now();
    while !listed(&harness).iter().any(|n| n == "empty.bin") {
        settle(&mut harness);
        assert!(started.elapsed() < Duration::from_secs(10), "not restored");
    }
    assert!(
        dir.path().join("empty.bin").exists(),
        "Undo brought it back"
    );
}

#[test]
#[allow(clippy::too_many_lines)]
fn a_file_no_previewer_claims_shows_the_centred_card_with_open_with_alone() {
    use ui_egui::inspector::Info;
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    fs::write(dir.path().join("random.bin"), [0u8, 1, 2, 3, 255, 254])
        .unwrap_or_else(|e| panic!("{e}"));
    fs::write(dir.path().join("notes.abc"), b"abc\0").unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = window(
        &fake,
        dir.path(),
        egui::vec2(1300.0, 700.0),
        520.0,
        previewers(),
    );
    // A disabled plugin in the plugins directory whose manifest claims
    // `.abc`, as the binary would have reported it: `[plugins] disabled`
    // names it.
    harness.state_mut().app_mut().handle(
        app::Command::Settings(model::SettingsChange::Plugin {
            id: "preview-abc".to_owned(),
            enabled: false,
        }),
        &mut Vec::new(),
    );
    harness.state_mut().app_mut().set_plugins(vec![app::Plugin {
        id: "preview-abc".to_owned(),
        name: "ABC preview".to_owned(),
        icon: String::new(),
        version: "0.2.0".to_owned(),
        points: ext::Points::PREVIEWER,
        previews: vec!["abc".to_owned()],
        markers: Vec::new(),
        connections: Vec::new(),
        unknown_kinds: Vec::new(),
        permissions: Vec::new(),
        status: app::PluginStatus::Disabled,
        path: dir.path().join("plugins").join("preview-abc"),
        description: String::new(),
        built_in: false,
        removed: false,
    }]);
    let pane = harness.state().app().model().focused;

    select_unclaimed(&mut harness, "random.bin");
    let slot = harness
        .state()
        .previews()
        .get(pane)
        .unwrap_or_else(|| panic!("slot"));
    assert!(slot.placeholder().is_some(), "the centred card");
    assert_eq!(
        harness.state().app().preview_suggestion(pane),
        None,
        "no plugin claims .bin"
    );
    assert!(!slot.has_frame(), "no hex dump, no frame at all");
    assert!(slot.text_view().is_none());
    assert!(slot.error().is_none(), "not an error either");
    for _ in 0..3 {
        harness.step();
    }
    // The head, the rows and the buttons, all inside the pane.
    assert!(in_pane(&harness, "random.bin") >= 1, "the name");
    harness.get_by_label("Binary file  ·  6 B  ·  no previewer for .bin");
    assert!(harness.query_by_label("No plugin available").is_none());
    for label in ["Location", "Modified"] {
        assert_eq!(in_pane(&harness, label), 1, "the {label} row");
    }
    #[cfg(unix)]
    {
        assert_eq!(in_pane(&harness, "Permissions"), 1);
        assert!(
            harness.query_all_by_label_contains("-rw-").next().is_some(),
            "the mode string and owner:group"
        );
    }
    // The card stands in the middle of the content, 400 px wide.
    let content = harness
        .state()
        .preview_rects()
        .content
        .unwrap_or_else(|| panic!("content"));
    assert!(
        harness.query_by_label("Open as hex").is_none(),
        "the card has one button"
    );
    let with = harness.get_by_label("Open with…").rect();
    assert!(
        (with.left() - (content.center().x - 200.0 + 15.0)).abs() < 2.0,
        "left-aligned in a 400 px card centred in {content:?}: {with:?}"
    );
    assert!(
        (with.center().y - content.center().y).abs() < content.height() / 3.0,
        "{with:?} in {content:?}"
    );
    // Nothing for the info button to open: the card is on show already.
    assert_eq!(harness.state().preview_info(), Info::Inert);
    assert_eq!(harness.state().preview_fields(), [], "no rows to list");

    // The other file: a disabled plugin claims its type.
    select_unclaimed(&mut harness, "notes.abc");
    let slot = harness
        .state()
        .previews()
        .get(pane)
        .unwrap_or_else(|| panic!("slot"));
    assert!(slot.placeholder().is_some(), "the centred card");
    assert_eq!(
        harness
            .state()
            .app()
            .preview_suggestion(pane)
            .map(|s| (s.id, s.remedy)),
        Some(("preview-abc".to_owned(), app::Remedy::Enable)),
        "the disabled plugin claims .abc"
    );
    for _ in 0..3 {
        harness.step();
    }
    assert!(
        harness
            .query_all_by_label_contains("plugin available")
            .next()
            .is_some()
    );
    // The action row gains the plugin's button after *Open with…*
    // (specs/plugin-distribution.md §8), and no bar stands over a card.
    let with = harness.get_by_label("Open with…").rect();
    let enable = harness.get_by_label("Enable ABC preview").rect();
    assert!(
        enable.left() > with.right() && (enable.center().y - with.center().y).abs() < 1.0,
        "{enable:?} after {with:?}"
    );
    assert_eq!(harness.state().preview_rects().suggestion, None);

    // **Enable** takes the plugin off `[plugins] disabled`; it waits for
    // the next start, and the card no longer offers it.
    harness.get_by_label("Enable ABC preview").click();
    for _ in 0..3 {
        harness.step();
    }
    assert_eq!(
        harness.state().app().model().settings.plugins.disabled,
        [] as [&str; 0]
    );
    assert!(harness.query_by_label("Enable ABC preview").is_none());
    // The card says that the plugin waits for the next start, and has
    // **Restart now** where **Enable** stood.
    assert!(
        harness
            .query_all_by_label_contains("plugin enabled, restart Rick to use it")
            .next()
            .is_some()
    );
    harness.get_by_label("Restart now");
}

/// Issue 149, item 7: with the hex view loaded, a file nothing else
/// recognises opens in it by itself — `random-4k.bin` of the test files —
/// while a file with a recognised type still goes to its own previewer.
#[test]
fn the_hex_view_takes_a_file_nothing_else_recognises() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let noise: Vec<u8> = (0..4096u32).map(|i| (i * 31 % 251) as u8).collect();
    fs::write(dir.path().join("random-4k.bin"), noise).unwrap_or_else(|e| panic!("{e}"));
    fs::write(dir.path().join("notes.txt"), "hello\n").unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut extensions = previewers();
    extensions.push(Arc::new(ext_preview_hex::HexPreview::new()));
    let mut harness = window(
        &fake,
        dir.path(),
        egui::vec2(1300.0, 700.0),
        520.0,
        extensions,
    );
    let pane = harness.state().app().model().focused;
    let shown_by = |harness: &mut Harness<'_, RickUi>, name: &str| {
        let id = harness
            .state()
            .app()
            .model()
            .active_tab(pane)
            .and_then(|(_, t)| t.listing.rows().find(|e| e.name == name).map(|e| e.id))
            .unwrap_or_else(|| panic!("no entry {name}"));
        harness.state_mut().app_mut().handle(
            app::Command::Select {
                pane,
                change: SelectionChange::Set(vec![id]),
            },
            &mut Vec::new(),
        );
        let started = Instant::now();
        loop {
            harness.step();
            let slot = harness.state().previews().get(pane);
            if let Some(previewer) = slot
                .filter(|s| s.has_doc())
                .and_then(ui_egui::preview::Slot::previewer)
            {
                return previewer;
            }
            assert!(
                started.elapsed() < Duration::from_secs(20),
                "{name}: no preview: {slot:?}"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
    };
    assert_eq!(
        shown_by(&mut harness, "random-4k.bin"),
        ext_preview_hex::ID,
        "the hex view, and no card"
    );
    settle(&mut harness);
    assert!(harness.query_by_label("Open with…").is_none(), "no card");
    assert!(
        harness
            .query_all_by_label_contains("no previewer for")
            .next()
            .is_none()
    );
    // A recognised type still goes to its own previewer.
    assert_ne!(shown_by(&mut harness, "notes.txt"), ext_preview_hex::ID);
}

/// Nothing selected (SPEC.md *Nothing selected*): the glyph with *No file
/// selected* and the hint under it, a toolbar of the info button — inert —
/// close and the handle, and an empty footer.
#[test]
fn with_nothing_selected_the_pane_shows_the_empty_state() {
    use ui_egui::inspector::Info;
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    fs::write(dir.path().join("notes.txt"), "hello\n").unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = window(
        &fake,
        dir.path(),
        egui::vec2(1200.0, 700.0),
        400.0,
        previewers(),
    );
    settle(&mut harness);
    let content = harness
        .state()
        .preview_rects()
        .content
        .unwrap_or_else(|| panic!("content"));
    let title = harness.get_by_label("No file selected").rect();
    let hint = harness
        .get_by_label("Select a file to preview it here")
        .rect();
    assert!((title.center().x - content.center().x).abs() < 1.0);
    assert!((hint.center().x - content.center().x).abs() < 1.0);
    assert!(title.bottom() <= hint.top(), "{title:?} over {hint:?}");
    assert!(content.contains(title.center()) && content.contains(hint.center()));
    assert_eq!(harness.state().preview_info(), Info::Inert);
    assert!(
        harness.state().preview_toolbar().is_empty(),
        "no file icon, no controls: {:?}",
        harness.state().preview_toolbar()
    );
    assert_eq!(harness.state().preview_status(), "", "an empty footer");

    // A file selected: its preview, and the empty state is gone.
    select(&mut harness, "notes.txt");
    assert!(harness.query_by_label("No file selected").is_none());
    assert_eq!(harness.state().preview_info(), Info::Unpinned);
}

/// The four built-in previewers plus the markup (Markdown, HTML, CSV) and
/// archive previewer plugins, linked in for the content layout tests.
fn content_previewers() -> Vec<Arc<dyn Extension>> {
    let mut all = previewers();
    all.push(Arc::new(ext_preview_markup::MarkupPreview::new()));
    all.push(Arc::new(ext_preview_archive::ArchivePreview::new()));
    all
}

/// The labels inside the pane with this exact text.
fn in_pane(harness: &Harness<'_, RickUi>, label: &str) -> usize {
    let pane_rect = harness
        .state()
        .inspector_rect()
        .unwrap_or_else(|| panic!("pane"));
    harness
        .query_all_by_label(label)
        .filter(|node| pane_rect.contains(node.rect().center()))
        .count()
}

const README: &str = "# Title\n\nA paragraph with *emphasis*, **strong** and a [link](https://example.org/).\n\n- one\n- two\n\n```rust\nfn main() {}\n```\n\n| A | B |\n|---|---|\n| 1 | 2 |\n\n---\n\n## The end\n";

/// Issue 50: `README.md` reaches the pane as a document laid out by the
/// pane, with the *Rendered* toggle on, and the toggle shows the
/// highlighted source; a `.csv` is a grid with a header row; a zip is its
/// file list in the explorer's columns with the stats line, folding in
/// place.
#[test]
// One scenario over the three content kinds; splitting it would repeat the
// window.
#[allow(clippy::too_many_lines)]
fn markdown_csv_and_a_zip_are_laid_out_by_the_pane_itself() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    fs::write(dir.path().join("README.md"), README).unwrap_or_else(|e| panic!("{e}"));
    fs::write(dir.path().join("data.csv"), "name,age\nAda,36\nAlan,41\n")
        .unwrap_or_else(|e| panic!("{e}"));
    fs::write(
        dir.path().join("bundle.zip"),
        ext_preview_archive::fixtures::sample_zip(),
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = window(
        &fake,
        dir.path(),
        egui::vec2(1200.0, 760.0),
        420.0,
        content_previewers(),
    );
    let pane = harness.state().app().model().focused;

    // The document: laid out by the pane, not the textual fallback.
    select(&mut harness, "README.md");
    let slot = harness
        .state()
        .previews()
        .get(pane)
        .unwrap_or_else(|| panic!("slot"));
    assert!(
        matches!(slot.content(), Some(ext::Content::Document(_))),
        "a document: {slot:?}"
    );
    assert!(slot.text_view().is_none(), "not the source");
    assert!(
        matches!(slot.content_drawn(), ui_egui::content::Drawn::Document { blocks } if *blocks == 7),
        "{:?}",
        slot.content_drawn()
    );
    assert_eq!(
        toolbar_item(&harness, "Rendered"),
        Some(true),
        "on for a new file"
    );
    assert!(in_pane(&harness, "Title") >= 1, "the heading is laid out");
    assert!(in_pane(&harness, "link") >= 1, "the link is laid out");
    assert_eq!(in_pane(&harness, "# Title"), 0, "no raw source");

    // The toggle: the highlighted source instead.
    click_in_pane(&mut harness, icons::RENDERED);
    settle(&mut harness);
    let started = Instant::now();
    loop {
        harness.step();
        if harness
            .state()
            .previews()
            .get(pane)
            .is_some_and(|s| s.text_view().is_some())
        {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "no source view"
        );
    }
    assert_eq!(toolbar_item(&harness, "Rendered"), Some(false));
    let slot = harness
        .state()
        .previews()
        .get(pane)
        .unwrap_or_else(|| panic!("slot"));
    assert!(slot.content().is_none());
    assert!(
        slot.text_view()
            .is_some_and(|v| v.text().starts_with("# Title")),
        "the raw source"
    );
    // And back.
    click_in_pane(&mut harness, icons::RENDERED);
    settle(&mut harness);
    assert_eq!(toolbar_item(&harness, "Rendered"), Some(true));
    assert!(matches!(
        harness
            .state()
            .previews()
            .get(pane)
            .and_then(|s| s.content()),
        Some(ext::Content::Document(_))
    ));

    // The grid: a header row and the rows.
    select(&mut harness, "data.csv");
    let slot = harness
        .state()
        .previews()
        .get(pane)
        .unwrap_or_else(|| panic!("slot"));
    assert!(matches!(slot.content(), Some(ext::Content::Grid(_))));
    assert_eq!(
        *slot.content_drawn(),
        ui_egui::content::Drawn::Grid {
            header: vec!["name".to_owned(), "age".to_owned()],
            rows: 2,
        }
    );
    assert!(in_pane(&harness, "name") >= 1);
    assert!(in_pane(&harness, "Ada") >= 1);
    assert!(in_pane(&harness, "41") >= 1);

    // The listing: the explorer's columns, the stats line, folding.
    select(&mut harness, "bundle.zip");
    let slot = harness
        .state()
        .previews()
        .get(pane)
        .unwrap_or_else(|| panic!("slot"));
    assert!(matches!(slot.content(), Some(ext::Content::Listing(_))));
    let ui_egui::content::Drawn::Listing { rows, stats } = slot.content_drawn().clone() else {
        panic!("{:?}", slot.content_drawn());
    };
    assert_eq!(rows, 4, "docs, docs/readme.txt, a.txt, secret.bin");
    assert_ne!(stats, "");
    assert!(in_pane(&harness, "readme.txt") >= 1);
    // The archive tree's columns; in a pane this narrow the last ones are
    // reached by scrolling sideways.
    assert!(in_pane(&harness, "Type") >= 1, "the Type title");
    assert!(
        harness.query_all_by_label("Packed").next().is_some(),
        "the Packed title"
    );
    assert!(in_pane(&harness, &stats) >= 1, "the stats line");
    // Folding docs hides its contents.
    click_in_pane(&mut harness, icons::TREE_OPEN);
    settle(&mut harness);
    assert!(matches!(
        harness
            .state()
            .previews()
            .get(pane)
            .map(|s| s.content_drawn().clone()),
        Some(ui_egui::content::Drawn::Listing { rows: 3, .. })
    ));
    assert_eq!(in_pane(&harness, "readme.txt"), 0);
}

/// Issue 50, *Copy*: the button puts the whole file's text on the
/// clipboard, beyond the window the pane loaded; for Markdown the raw
/// source; a file list has no Copy.
#[test]
fn copy_puts_the_whole_text_on_the_clipboard_and_the_raw_source_for_markdown() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let code = "fn main() {\n    println!(\"hi\");\n}\n";
    fs::write(dir.path().join("main.rs"), code).unwrap_or_else(|e| panic!("{e}"));
    // Past the 1 MiB window the text previewer loads.
    let line = "the quick brown fox jumps over the lazy dog, again and again\n";
    let mut big = String::new();
    while big.len() < 1_200_000 {
        big.push_str(line);
    }
    fs::write(dir.path().join("big.log"), &big).unwrap_or_else(|e| panic!("{e}"));
    fs::write(dir.path().join("README.md"), README).unwrap_or_else(|e| panic!("{e}"));
    fs::write(
        dir.path().join("bundle.zip"),
        ext_preview_archive::fixtures::sample_zip(),
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = window(
        &fake,
        dir.path(),
        egui::vec2(1200.0, 760.0),
        420.0,
        content_previewers(),
    );
    let wait_clipboard = |harness: &mut Harness<'_, RickUi>, fake: &Fake| -> String {
        let started = Instant::now();
        loop {
            settle(harness);
            if let Some(text) = fake.clipboard_text() {
                return text;
            }
            assert!(
                started.elapsed() < Duration::from_secs(10),
                "nothing copied"
            );
        }
    };

    // A code file: its full text.
    select(&mut harness, "main.rs");
    let pane = harness.state().app().model().focused;
    click_copy(&mut harness);
    assert_eq!(wait_clipboard(&mut harness, &fake), code);

    // Past the loaded window: the whole file all the same.
    fake.set_text("").unwrap_or_else(|e| panic!("{e}"));
    select(&mut harness, "big.log");
    assert!(
        harness
            .state()
            .previews()
            .get(pane)
            .and_then(|s| s.text_layer())
            .is_some_and(|l| l.pages[0].len() < big.len()),
        "the pane loaded a window, not the file"
    );
    click_copy(&mut harness);
    let started = Instant::now();
    loop {
        settle(&mut harness);
        if fake.clipboard_text().is_some_and(|t| t.len() == big.len()) {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "the whole file: {:?}",
            fake.clipboard_text().map(|t| t.len())
        );
    }
    assert_eq!(fake.clipboard_text().as_deref(), Some(big.as_str()));

    // Markdown: the raw source, not the rendered document.
    fake.set_text("").unwrap_or_else(|e| panic!("{e}"));
    select(&mut harness, "README.md");
    click_copy(&mut harness);
    let started = Instant::now();
    loop {
        settle(&mut harness);
        if fake.clipboard_text().as_deref() == Some(README) {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "the raw source: {:?}",
            fake.clipboard_text()
        );
    }

    select(&mut harness, "bundle.zip");
    assert!(
        !harness
            .state()
            .preview_toolbar()
            .iter()
            .any(|item| item.label == "Copy"),
        "a file list has no Copy: {:?}",
        harness.state().preview_toolbar()
    );
}

/// Issue 50, *Third-party libraries*: with pdfium out of reach a PDF shows
/// the in-pane message with *Browse…* and *Retry*; browsing to the library
/// stores its path in `preview-pdf.toml` and the PDF renders; setting the
/// path by hand and pressing *Retry* does the same; and a previewer that
/// finds the library by itself writes the hit back into the setting.
#[test]
// One scenario start to finish; splitting it would repeat the windows.
#[allow(clippy::too_many_lines)]
fn a_missing_pdfium_shows_the_message_and_browsing_to_it_stores_the_setting() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    fs::write(dir.path().join("paper.pdf"), media::pdf(2, 300, 400))
        .unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    // The previewer looks in its setting alone: a machine without pdfium.
    let mut harness = window(
        &fake,
        dir.path(),
        egui::vec2(1100.0, 700.0),
        360.0,
        vec![Arc::new(ext_preview_pdf::PdfPreview::with_search(
            ext_preview_pdf::Search::SettingOnly,
        ))],
    );
    let pane = harness.state().app().model().focused;
    select(&mut harness, "paper.pdf");
    let slot = harness
        .state()
        .previews()
        .get(pane)
        .unwrap_or_else(|| panic!("slot"));
    let Some(ext::Content::MissingLibrary(missing)) = slot.content() else {
        panic!("the message, not a preview: {slot:?}");
    };
    assert_eq!(missing.name, "pdfium");
    assert_eq!(
        missing.setting,
        (ext_preview_pdf::ID, ext_preview_pdf::LIBRARY_SETTING)
    );
    assert!(slot.pages().is_none(), "nothing rendered");
    // The File info card, centred: what is missing, where a download
    // goes, and the three buttons.
    assert_eq!(in_pane(&harness, "Download pdfium"), 1);
    assert!(in_pane(&harness, "Browse…") >= 1, "the Browse… button");
    assert!(in_pane(&harness, "Retry") >= 1, "the Retry button");
    assert!(
        in_pane(&harness, "paper.pdf") >= 1,
        "the file's name in the card's head"
    );
    assert_eq!(in_pane(&harness, "Needs pdfium, which was not found"), 1);
    assert_eq!(in_pane(&harness, "Destination"), 1);
    assert_eq!(in_pane(&harness, "Open folder"), 1);
    // No path is on show until *Where Rick looked* is opened.
    assert!(
        harness
            .query_all_by_label_contains("Looked in")
            .next()
            .is_none(),
        "the search places stay folded"
    );
    click_in_pane(&mut harness, "Where Rick looked");
    for _ in 0..4 {
        harness.step();
    }
    assert!(
        harness
            .query_all_by_label_contains("Looked in")
            .next()
            .is_some(),
        "unfolded: the places and the loader's error"
    );
    assert!(
        harness
            .state()
            .preview_status()
            .contains("pdfium not found"),
        "{}",
        harness.state().preview_status()
    );
    let settings_file = fake.config_dir().join("preview-pdf.toml");
    assert!(!settings_file.exists(), "nothing written for a miss");

    // The library, where this machine has one.
    let Some(library) = ext_preview_pdf::Library::default()
        .candidates()
        .into_iter()
        .find(|path| path.is_file())
    else {
        eprintln!("no pdfium library on this machine; Browse… and the write-back are not checked");
        assert!(
            std::env::var_os("RICK_REQUIRE_PDFIUM").is_none(),
            "pdfium required but not found"
        );
        return;
    };

    // Browse… to it: the choice goes into the setting and the PDF renders.
    fake.answer_files(vec![library.clone()]);
    click_in_pane(&mut harness, "Browse…");
    let rendered = |harness: &Harness<'_, RickUi>, pane| {
        harness
            .state()
            .previews()
            .get(pane)
            .is_some_and(|s| s.pages() == Some(2) && s.frame_size(0).is_some())
    };
    let started = Instant::now();
    while !rendered(&harness, pane) {
        settle(&mut harness);
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "the PDF did not render after Browse…: {:?}",
            harness.state().previews().get(pane)
        );
    }
    let text = fs::read_to_string(&settings_file).unwrap_or_else(|e| panic!("{e}"));
    // TOML quotes a Windows path as a literal string, so the file is read
    // as TOML rather than matched as text.
    let table: toml::Table = toml::from_str(&text).unwrap_or_else(|e| panic!("{e}: {text}"));
    assert_eq!(
        table.get("library").and_then(toml::Value::as_str),
        Some(library.to_string_lossy().as_ref()),
        "{text}"
    );
    assert_eq!(
        toolbar_item(&harness, "Next page"),
        None,
        "the pager is there"
    );

    // Retry after the setting was put right by hand: a second window
    // without the library, the setting set as the Settings screen would,
    // then Retry.
    drop(harness);
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = window(
        &fake,
        dir.path(),
        egui::vec2(1100.0, 700.0),
        360.0,
        vec![Arc::new(ext_preview_pdf::PdfPreview::with_search(
            ext_preview_pdf::Search::SettingOnly,
        ))],
    );
    let pane = harness.state().app().model().focused;
    select(&mut harness, "paper.pdf");
    assert!(matches!(
        harness
            .state()
            .previews()
            .get(pane)
            .and_then(|s| s.content()),
        Some(ext::Content::MissingLibrary(_))
    ));
    harness.state_mut().app_mut().handle(
        app::Command::ExtSetting {
            ext: ext_preview_pdf::ID.0.to_owned(),
            key: ext_preview_pdf::LIBRARY_SETTING.to_owned(),
            value: ext::Value::Text(library.display().to_string()),
        },
        &mut Vec::new(),
    );
    click_in_pane(&mut harness, "Retry");
    let started = Instant::now();
    while !rendered(&harness, pane) {
        settle(&mut harness);
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "the PDF did not render after Retry"
        );
    }

    // A previewer that looks everywhere finds the library by itself and
    // writes where into the setting.
    drop(harness);
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = window(
        &fake,
        dir.path(),
        egui::vec2(1100.0, 700.0),
        360.0,
        vec![Arc::new(ext_preview_pdf::PdfPreview::new())],
    );
    let pane = harness.state().app().model().focused;
    select(&mut harness, "paper.pdf");
    let started = Instant::now();
    while !rendered(&harness, pane) {
        settle(&mut harness);
        assert!(started.elapsed() < Duration::from_secs(20), "no render");
    }
    let text = fs::read_to_string(fake.config_dir().join("preview-pdf.toml"))
        .unwrap_or_else(|e| panic!("the setting was not written back: {e}"));
    // Read as TOML: a Windows path is written as a literal string.
    let table: toml::Table = toml::from_str(&text).unwrap_or_else(|e| panic!("{e}: {text}"));
    let written = table
        .get("library")
        .and_then(toml::Value::as_str)
        .map_or_else(|| panic!("{text}"), Path::new);
    assert!(written.is_file(), "{}", written.display());
}

/// The checkerboard: behind a picture that is transparent somewhere, fitted
/// and at actual pixels, and behind no other.
#[test]
fn a_transparent_picture_shows_over_the_checkerboard() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let fixtures =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../ext-preview-image/tests/fixtures");
    for (from, to) in [("alpha.avif", "clear.avif"), ("plain.avif", "solid.avif")] {
        fs::copy(fixtures.join(from), dir.path().join(to)).unwrap_or_else(|e| panic!("{e}"));
    }
    for (name, alpha) in [("clear.png", 0), ("solid.png", 255)] {
        let picture = image::RgbaImage::from_pixel(48, 32, image::Rgba([200, 30, 30, alpha]));
        picture
            .save(dir.path().join(name))
            .unwrap_or_else(|e| panic!("{e}"));
    }
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = window(
        &fake,
        dir.path(),
        egui::vec2(1100.0, 700.0),
        340.0,
        previewers(),
    );
    // The squares of the darker colour: every second one of 6×4.
    let squares = |harness: &Harness<'_, RickUi>| -> usize {
        let dark = ui_egui::theme::scheme_of(&harness.ctx).bg_track;
        let shapes = &harness.output().shapes;
        let meshes = shapes.iter().filter_map(|s| match &s.shape {
            egui::Shape::Mesh(mesh) => Some(mesh),
            _ => None,
        });
        meshes
            .filter(|m| m.vertices.iter().all(|v| v.color == dark))
            .map(|m| m.vertices.len() / 4)
            .sum()
    };
    for (name, expected) in [
        ("clear.avif", 12),
        ("solid.avif", 0),
        ("clear.png", 12),
        ("solid.png", 0),
    ] {
        select(&mut harness, name);
        assert_eq!(squares(&harness), expected, "{name}");
    }
    select(&mut harness, "clear.avif");
    click_in_pane(&mut harness, icons::for_icon(ext::Icon::ActualSize));
    settle(&mut harness);
    assert_eq!(squares(&harness), 12, "at actual pixels");
}

/// Issue 83, *Vector images*: an SVG fills the pane in Fit, rasterised at
/// the pane's size rather than its own 64 px, is rasterised again when the
/// pane gets wider, carries the *Rendered* toggle to its highlighted
/// source, and *Copy* puts the raw SVG on the clipboard; an SVGZ copies
/// the decompressed XML.
#[test]
// One scenario start to finish; splitting it would repeat the window.
#[allow(clippy::too_many_lines)]
fn an_svg_is_rasterised_at_the_pane_size_and_again_after_a_resize_and_copy_gives_the_source() {
    use std::io::Write as _;

    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"64\" height=\"64\">\n  <circle cx=\"32\" cy=\"32\" r=\"24\" fill=\"#ff0000\"/>\n</svg>\n";
    fs::write(dir.path().join("disc.svg"), svg).unwrap_or_else(|e| panic!("{e}"));
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    gz.write_all(svg.as_bytes())
        .unwrap_or_else(|e| panic!("{e}"));
    fs::write(
        dir.path().join("disc.svgz"),
        gz.finish().unwrap_or_else(|e| panic!("{e}")),
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = window(
        &fake,
        dir.path(),
        egui::vec2(1100.0, 700.0),
        340.0,
        previewers(),
    );
    let pane = harness.state().app().model().focused;
    let frame = |harness: &Harness<'_, RickUi>| {
        harness
            .state()
            .previews()
            .get(pane)
            .and_then(|s| s.frame_size(0))
    };

    select(&mut harness, "disc.svg");
    let first = frame(&harness).unwrap_or_else(|| panic!("no frame"));
    assert_eq!(first.0, first.1, "the picture's own aspect: {first:?}");
    assert!(
        first.0 > 64 && first.0 <= 384,
        "rasterised at the pane's quantised size, not its 64 px: {first:?}"
    );
    assert!(
        harness
            .state()
            .preview_status()
            .starts_with("SVG · 64 × 64 px · "),
        "{}",
        harness.state().preview_status()
    );
    assert_eq!(toolbar_item(&harness, "Rendered"), Some(true));
    assert_eq!(toolbar_item(&harness, "Copy"), None, "Copy is there");

    // A bigger window, and so a bigger pane: a new rasterisation at the
    // new size.
    harness.set_size(egui::vec2(1600.0, 1000.0));
    let started = Instant::now();
    loop {
        settle(&mut harness);
        if frame(&harness).is_some_and(|size| size != first) {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "not rendered again after the resize: {:?}",
            frame(&harness)
        );
    }
    let second = frame(&harness).unwrap_or_else(|| panic!("no frame"));
    assert!(
        second.0 > first.0 && second.0 == second.1,
        "{first:?} then {second:?}"
    );

    // Copy: the raw source.
    click_copy(&mut harness);
    let started = Instant::now();
    loop {
        settle(&mut harness);
        if fake.clipboard_text().as_deref() == Some(svg) {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "the raw SVG: {:?}",
            fake.clipboard_text()
        );
    }

    // Rendered off: the highlighted source laid out as text.
    click_in_pane(&mut harness, icons::for_icon(ext::Icon::Rendered));
    let started = Instant::now();
    loop {
        settle(&mut harness);
        if harness
            .state()
            .previews()
            .get(pane)
            .is_some_and(|s| s.text_view().is_some())
        {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "no source view: {:?}",
            harness.state().previews().get(pane)
        );
    }
    assert_eq!(toolbar_item(&harness, "Rendered"), Some(false));

    // An SVGZ: Copy gives the decompressed XML.
    fake.set_text("").unwrap_or_else(|e| panic!("{e}"));
    select(&mut harness, "disc.svgz");
    assert!(
        harness
            .state()
            .preview_status()
            .starts_with("SVGZ · 64 × 64 px · "),
        "{}",
        harness.state().preview_status()
    );
    click_copy(&mut harness);
    let started = Instant::now();
    loop {
        settle(&mut harness);
        if fake.clipboard_text().as_deref() == Some(svg) {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "the decompressed XML: {:?}",
            fake.clipboard_text()
        );
    }
}

/// Issue 338: the File info card's copy buttons put their text on the
/// system clipboard through the platform, the one way every text copy of
/// Rick takes, and not on egui's own clipboard, which the platform never
/// sees.
#[test]
fn a_copy_button_of_the_file_info_card_goes_through_the_platform() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    fs::write(dir.path().join("empty.bin"), b"").unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = window(
        &fake,
        dir.path(),
        egui::vec2(1300.0, 700.0),
        520.0,
        previewers(),
    );
    select_unclaimed(&mut harness, "empty.bin");
    for _ in 0..3 {
        harness.step();
    }
    let name = harness
        .query_all_by_label_contains("Copy ")
        .map(|node| node.accesskit_node().label().unwrap_or_default())
        .find(|label| label != "Copy path")
        .unwrap_or_else(|| panic!("no copy button on the card"));
    harness.get_by_label(&name).click();
    for _ in 0..3 {
        harness.step();
    }
    let copied = fake
        .clipboard_text()
        .unwrap_or_else(|| panic!("{name} put nothing on the platform's clipboard"));
    assert!(!copied.is_empty(), "{name}");
}

/// Acceptance (issue 380, as decided on pull request 384; SPEC.md *A
/// symbolic link*): a link that leads to a folder is previewed exactly as
/// a folder is, which has no preview. Coming from a file's preview, the
/// folder shows *No file selected* with the inert info button and an
/// empty toolbar, and a link to it and a link to that link show the very
/// same, footer included, and no card. Nothing is read, with the hex view
/// loaded, which takes every file.
#[cfg(unix)]
#[test]
fn a_link_to_a_folder_previews_as_a_folder() {
    use ui_egui::inspector::Info;
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let documents = dir.path().join("Documents");
    fs::create_dir(&documents).unwrap_or_else(|e| panic!("{e}"));
    fs::write(documents.join("inside.txt"), b"some text\n").unwrap_or_else(|e| panic!("{e}"));
    fs::write(dir.path().join("notes.txt"), b"hello\n").unwrap_or_else(|e| panic!("{e}"));
    for (held, link) in [("Documents", "docs-link"), ("docs-link", "twice")] {
        std::os::unix::fs::symlink(held, dir.path().join(link)).unwrap_or_else(|e| panic!("{e}"));
    }
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut extensions = previewers();
    extensions.push(Arc::new(ext_preview_hex::HexPreview::new()));
    let mut harness = window(
        &fake,
        dir.path(),
        egui::vec2(1300.0, 700.0),
        520.0,
        extensions,
    );
    let pane = harness.state().app().model().focused;

    // What the pane shows for the folder itself, for the links to match.
    let mut folder = None;
    for name in ["Documents", "docs-link", "twice"] {
        select(&mut harness, "notes.txt");
        assert_eq!(in_pane(&harness, "No file selected"), 0, "{name}: a file");

        let id = harness
            .state()
            .app()
            .model()
            .active_tab(pane)
            .and_then(|(_, t)| t.listing.rows().find(|e| e.name == name).map(|e| e.id))
            .unwrap_or_else(|| panic!("no entry {name}"));
        harness.state_mut().app_mut().handle(
            app::Command::Select {
                pane,
                change: SelectionChange::Set(vec![id]),
            },
            &mut Vec::new(),
        );
        let started = Instant::now();
        loop {
            harness.step();
            if harness.state().app().preview_entry(pane).is_none() {
                break;
            }
            assert!(
                started.elapsed() < Duration::from_secs(20),
                "{name} is still previewed"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        for _ in 0..3 {
            harness.step();
        }

        assert_eq!(in_pane(&harness, "No file selected"), 1, "{name}");
        assert_eq!(
            in_pane(&harness, "Select a file to preview it here"),
            1,
            "{name}"
        );
        assert_eq!(harness.state().preview_info(), Info::Inert, "{name}");
        assert!(
            harness.state().preview_toolbar().is_empty(),
            "{name}: {:?}",
            harness.state().preview_toolbar()
        );
        let footer = harness.state().preview_status().to_owned();
        assert_eq!(
            &footer,
            folder.get_or_insert_with(|| footer.clone()),
            "{name}: the footer of the folder"
        );
        let slot = harness
            .state()
            .previews()
            .get(pane)
            .unwrap_or_else(|| panic!("slot"));
        assert!(slot.placeholder().is_none(), "{name}: no card");
        assert!(slot.error().is_none(), "{name}: {:?}", slot.error());
        assert!(!slot.has_frame(), "{name}: no hex dump, no frame");
        assert!(slot.text_view().is_none(), "{name}: no text view");
        assert_eq!(in_pane(&harness, "Folder"), 0, "{name}: no card's head");
        assert_eq!(in_pane(&harness, name), 0, "{name}: no card's name");
    }
}

/// Acceptance (issue 371; SPEC.md *A socket, a pipe or a device*): a
/// socket, a pipe and a link to one are never read for a preview. Nobody
/// writes to the pipe here, so one read of it would wait for ever — with
/// the hex view loaded, which takes every file. The pane shows the File
/// info card at once: the name, what the entry is and its permissions,
/// and no button.
#[cfg(unix)]
#[test]
// Three entries through the same card, and a file after them.
#[allow(clippy::too_many_lines)]
fn a_socket_and_a_pipe_show_the_card_and_are_never_read() {
    use platform::fs::SpecialKind;

    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let made = std::process::Command::new("mkfifo")
        .arg(dir.path().join("pipe"))
        .status()
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(made.success(), "mkfifo");
    let _listener = std::os::unix::net::UnixListener::bind(dir.path().join("docker.sock"))
        .unwrap_or_else(|e| panic!("{e}"));
    std::os::unix::fs::symlink("pipe", dir.path().join("to-pipe.txt"))
        .unwrap_or_else(|e| panic!("{e}"));
    fs::write(dir.path().join("notes.txt"), b"some text\n").unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut extensions = previewers();
    extensions.push(Arc::new(ext_preview_hex::HexPreview::new()));
    let mut harness = window(
        &fake,
        dir.path(),
        egui::vec2(1300.0, 700.0),
        520.0,
        extensions,
    );
    let pane = harness.state().app().model().focused;

    for (name, kind, head, mode) in [
        ("pipe", SpecialKind::Pipe, "Pipe", Some("prw-")),
        ("docker.sock", SpecialKind::Socket, "Socket", Some("srw")),
        // A link to a pipe is not read either. Its rows stay the link's
        // own, and a link has no mode of its own on every system.
        ("to-pipe.txt", SpecialKind::Pipe, "Pipe", None),
    ] {
        let started = Instant::now();
        select_unclaimed(&mut harness, name);
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "{name}: the card is there at once"
        );
        let slot = harness
            .state()
            .previews()
            .get(pane)
            .unwrap_or_else(|| panic!("slot"));
        assert_eq!(
            slot.placeholder().map(|p| p.special),
            Some(Some(Some(kind))),
            "{name}: {:?}",
            slot.error()
        );
        assert!(!slot.has_frame(), "{name}: no hex dump, no frame");
        assert!(slot.text_view().is_none(), "{name}: no text view");
        for _ in 0..3 {
            harness.step();
        }
        assert!(in_pane(&harness, name) >= 1, "the name of {name}");
        assert_eq!(
            harness
                .query_all_by_label_contains(&format!("{head}  ·  not read for a preview"))
                .count(),
            1,
            "the head of {name}"
        );
        if let Some(mode) = mode {
            assert_eq!(in_pane(&harness, "Permissions"), 1, "{name}");
            assert!(
                harness.query_all_by_label_contains(mode).next().is_some(),
                "the mode of {name} begins with {mode}"
            );
        }
        for button in ["Open with…", "Move to trash"] {
            assert!(
                harness.query_all_by_label(button).next().is_none(),
                "{name}: the card has no {button}"
            );
        }
    }

    // A file beside them is previewed as ever.
    let id = harness
        .state()
        .app()
        .model()
        .active_tab(pane)
        .and_then(|(_, t)| {
            t.listing
                .rows()
                .find(|e| e.name == "notes.txt")
                .map(|e| e.id)
        })
        .unwrap_or_else(|| panic!("no entry notes.txt"));
    harness.state_mut().app_mut().handle(
        app::Command::Select {
            pane,
            change: SelectionChange::Set(vec![id]),
        },
        &mut Vec::new(),
    );
    let started = Instant::now();
    while harness
        .state()
        .previews()
        .get(pane)
        .is_none_or(|slot| slot.placeholder().is_some() || slot.text_view().is_none())
    {
        assert!(started.elapsed() < Duration::from_secs(20), "notes.txt");
        harness.step();
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// A window `width` wide on `start` with nothing set about its preview,
/// sharing `fake` with earlier windows.
fn plain_window(fake: &Arc<Fake>, start: &Path, width: f32) -> Harness<'static, RickUi> {
    let host = Arc::new(EguiHost::new());
    let app = app::App::new(app::Config {
        platform: fake.clone(),
        ui: host.clone(),
        extensions: Vec::new(),
        config_dir: Some(fake.config_dir()),
        start: Some(local(start)),
    });
    let mut harness = Harness::builder()
        .with_size(egui::vec2(width, 700.0))
        .with_pixels_per_point(1.0)
        .build_eframe(move |cc| RickUi::new(app, host, &cc.egui_ctx));
    settle(&mut harness);
    harness
}

/// Opens the preview, or closes it.
fn toggle_preview(harness: &mut Harness<'_, RickUi>) {
    let pane = harness.state().app().model().focused;
    harness.state_mut().queue(Intent::ToggleInspector, pane);
    settle(harness);
}

/// The preview pane's rectangle and its share of the main area.
fn preview_share(harness: &Harness<'_, RickUi>) -> (egui::Rect, f32) {
    assert!(harness.state().inspector_open());
    let list = harness.state().app().model().focused;
    let rects = harness.state().pane_rects();
    assert_eq!(rects.len(), 2, "{rects:?}");
    let preview = rects
        .iter()
        .find(|(pane, _)| *pane != list)
        .map_or_else(|| panic!("{rects:?}"), |(_, rect)| *rect);
    let all: f32 = rects.iter().map(|(_, rect)| rect.width()).sum();
    (preview, preview.width() / all)
}

/// The preview opens at a third of the main area in a window of any size,
/// the file list keeping the other two.
#[test]
fn the_preview_opens_at_a_third_of_the_main_area() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    for width in [1200.0, 1900.0] {
        let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
        let mut harness = plain_window(&fake, dir.path(), width);
        toggle_preview(&mut harness);
        let (_, share) = preview_share(&harness);
        assert!((share - 1.0 / 3.0).abs() < 0.005, "{share} of {width}");
        let given = harness.state().app().model().settings.preview.share;
        assert_eq!(given, None, "nobody dragged it");
    }
}

/// Once its divider was dragged the preview opens at that share: again in
/// the same tab, in another tab and after a restart. A window too narrow
/// for it changes what is shown and not what is remembered.
#[test]
fn the_preview_opens_where_its_divider_was_left() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let remembered =
        |harness: &Harness<'_, RickUi>| harness.state().app().model().settings.preview.share;
    let mut harness = plain_window(&fake, dir.path(), 1600.0);
    toggle_preview(&mut harness);
    let (before, _) = preview_share(&harness);

    let from = egui::pos2(before.left(), before.center().y);
    harness.hover_at(from);
    harness.step();
    harness.drag_at(from);
    harness.step();
    for part in [0.5, 1.0] {
        harness.hover_at(from - egui::vec2(200.0 * part, 0.0));
        harness.step();
    }
    assert_eq!(remembered(&harness), None, "not while it is dragged");
    harness.drop_at(from - egui::vec2(200.0, 0.0));
    settle(&mut harness);
    let (after, share) = preview_share(&harness);
    assert!(
        (after.width() - before.width() - 200.0).abs() < 12.0,
        "{before:?} {after:?}"
    );
    let kept = remembered(&harness);
    assert!(kept.is_some());

    let same = |harness: &Harness<'_, RickUi>, what: &str| {
        let (_, now) = preview_share(harness);
        assert!((now - share).abs() < 0.005, "{what}: {now} for {share}");
    };
    toggle_preview(&mut harness);
    toggle_preview(&mut harness);
    same(&harness, "opened again");

    // Another tab: the preview moves there.
    let pane = harness.state().app().model().focused;
    harness.state_mut().queue(Intent::NewTab, pane);
    settle(&mut harness);
    assert!(!harness.state().inspector_open(), "a tab without a preview");
    toggle_preview(&mut harness);
    same(&harness, "in another tab");

    // A window that leaves the preview no room of that share.
    harness.set_size(egui::vec2(560.0, 700.0));
    settle(&mut harness);
    assert_eq!(remembered(&harness), kept, "the window did that");
    drop(harness);
    let text = tests::read_until(&fake.config_dir().join(app::SETTINGS_FILE), |t| {
        t.contains("share = ")
    });
    assert!(text.contains("[preview]\nshare = "), "{text}");

    let mut harness = plain_window(&fake, dir.path(), 1600.0);
    assert_eq!(remembered(&harness), kept, "after a restart");
    if harness.state().inspector_open() {
        toggle_preview(&mut harness);
    }
    toggle_preview(&mut harness);
    same(&harness, "after a restart");
}
