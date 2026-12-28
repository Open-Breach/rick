//! Acceptance (specs/gui-look.md *Typography* and *Controls*): the titles
//! of dialogues, tabs, tables and cards, the headings and the pills are in
//! medium weight, and what stands beside them is not; and every entry of a
//! tab's menu and of *Layouts* has its icon.

use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use model::SelectionChange;
use platform::{ConfigDir, Fake};
use tests::local;
use ui_egui::keys::Intent;
use ui_egui::{EguiHost, RickUi};

fn window(start: &Path) -> Harness<'static, RickUi> {
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let host = Arc::new(EguiHost::new());
    let app = app::App::new(app::Config {
        platform: fake.clone(),
        ui: host.clone(),
        extensions: vec![
            Arc::new(ext_preview_text::TextPreview::new()),
            Arc::new(ext_preview_markup::MarkupPreview::new()),
        ],
        config_dir: Some(fake.config_dir()),
        start: Some(local(start)),
    });
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1400.0, 900.0))
        .build_eframe(move |cc| RickUi::new(app, host, &cc.egui_ctx));
    settle(&mut harness);
    harness
}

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

fn command(harness: &mut Harness<'_, RickUi>, command: app::Command) {
    harness
        .state_mut()
        .app_mut()
        .handle(command, &mut Vec::new());
    settle(harness);
}

fn queue(harness: &mut Harness<'_, RickUi>, intent: Intent) {
    let pane = harness.state().app().model().focused;
    harness.state_mut().queue(intent, pane);
    settle(harness);
}

fn select(harness: &mut Harness<'_, RickUi>, name: &str) {
    let pane = harness.state().app().model().focused;
    let id = harness
        .state()
        .app()
        .model()
        .active_tab(pane)
        .and_then(|(_, t)| t.listing.rows().find(|e| e.name == name).map(|e| e.id))
        .unwrap_or_else(|| panic!("no entry {name}"));
    let change = SelectionChange::Set(vec![id]);
    command(harness, app::Command::Select { pane, change });
}

/// Every text painted in the last frame.
fn painted(harness: &Harness<'_, RickUi>) -> Vec<egui::epaint::TextShape> {
    fn walk(shape: &egui::Shape, found: &mut Vec<egui::epaint::TextShape>) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, found)),
            egui::Shape::Text(text) => found.push(text.clone()),
            _ => {}
        }
    }
    let mut found = Vec::new();
    for clipped in &harness.output().shapes {
        walk(&clipped.shape, &mut found);
    }
    found
}

/// Whether each painting of `text` in `size` is in medium weight.
fn mediums(harness: &Harness<'_, RickUi>, text: &str, size: f32) -> Vec<bool> {
    let medium = ui_egui::fonts::medium(size);
    painted(harness)
        .iter()
        .filter(|t| t.galley.job.text == text)
        .map(|t| t.galley.job.sections[0].format.font_id.clone())
        .filter(|font| (font.size - size).abs() < 0.01)
        .map(|font| font.family == medium.family)
        .collect()
}

#[track_caller]
fn is_medium(harness: &Harness<'_, RickUi>, text: &str, size: f32) {
    assert_eq!(mediums(harness, text, size), [true], "{text} at {size} px");
}

#[test]
fn titles_headings_and_pills_are_in_medium_weight() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let full = dir.path().join("first");
    let empty = dir.path().join("second");
    for folder in [&full, &empty] {
        fs::create_dir(folder).unwrap_or_else(|e| panic!("{e}"));
    }
    fs::write(full.join("list.csv"), "ident,price\n1,2.5\n2,7.5\n")
        .unwrap_or_else(|e| panic!("{e}"));
    let mut harness = window(&full);

    // The preview pane, empty and with a table; the selection's pill.
    queue(&mut harness, Intent::ToggleInspector);
    is_medium(&harness, "No file selected", 14.0);
    assert_eq!(
        mediums(&harness, "Select a file to preview it here", 12.0),
        [false]
    );
    select(&mut harness, "list.csv");
    let deadline = Instant::now() + Duration::from_secs(20);
    while mediums(&harness, "ident", 12.0).is_empty() {
        assert!(Instant::now() < deadline, "no table");
        std::thread::sleep(Duration::from_millis(10));
        harness.step();
    }
    is_medium(&harness, "ident", 12.0);
    is_medium(&harness, "price", 12.0);
    is_medium(&harness, "1 selected · 24 B", 12.0);

    // The tab shown and the one beside it, and an empty folder's title.
    command(&mut harness, app::Command::NewTab(local(&empty)));
    let shown = mediums(&harness, "second", 13.0);
    assert_eq!(shown, [true, true], "the tab and the end of the path");
    assert_eq!(mediums(&harness, "first", 13.0), [false], "the other tab");
    is_medium(&harness, "This folder is empty", 13.0);

    // A dialogue's title, its headings, a table's header and the key caps.
    queue(&mut harness, Intent::Shortcuts);
    is_medium(&harness, "Keyboard shortcuts", 15.0);
    is_medium(&harness, "Action", 12.0);
    is_medium(&harness, "Shortcut", 12.0);
    is_medium(&harness, "NAVIGATION", 11.0);
    let caps = mediums(&harness, "Alt", 11.0);
    assert!(!caps.is_empty() && caps.iter().all(|medium| *medium));
    harness.key_press(egui::Key::Escape);
    settle(&mut harness);

    // The question for a layout's name, which has no header band.
    queue(&mut harness, Intent::SaveLayout);
    is_medium(&harness, "Save layout as", 18.0);
}

/// Whether the entry `label` of the open menu has an icon: an entry
/// without one keeps the slot, with a glyph nobody sees in it.
fn has_icon(harness: &Harness<'_, RickUi>, label: &str) -> bool {
    let shown: Vec<bool> = painted(harness)
        .iter()
        .map(|t| &t.galley.job)
        .filter(|job| job.sections.len() == 2 && job.text.chars().skip(1).eq(label.chars()))
        .map(|job| job.sections[0].format.color != egui::Color32::TRANSPARENT)
        .collect();
    assert_eq!(shown.len(), 1, "one entry {label}");
    shown[0]
}

#[test]
fn every_entry_of_a_tabs_menu_and_of_layouts_has_an_icon() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let folders = ["one", "two", "three", "four"].map(|name| dir.path().join(name));
    for folder in &folders {
        fs::create_dir(folder).unwrap_or_else(|e| panic!("{e}"));
    }
    let mut harness = window(&folders[0]);
    for folder in &folders[1..] {
        command(&mut harness, app::Command::NewTab(local(folder)));
    }
    // One closed, for *Reopen closed tab*.
    queue(&mut harness, Intent::CloseTab);

    let tab = painted(&harness)
        .iter()
        .filter(|t| t.galley.job.text == "two")
        .map(|t| t.visual_bounding_rect().center())
        .min_by(|a, b| a.y.total_cmp(&b.y))
        .unwrap_or_else(|| panic!("no tab two"));
    harness.event(egui::Event::PointerMoved(tab));
    harness.step();
    for pressed in [true, false] {
        harness.event(egui::Event::PointerButton {
            pos: tab,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        harness.step();
    }
    settle(&mut harness);
    for entry in [
        "Duplicate tab",
        "Duplicate tab to new window",
        "Close tab",
        "Close other tabs",
        "Close tabs to the left",
        "Close tabs to the right",
        "Close all tabs",
        "Reopen closed tab",
    ] {
        assert!(has_icon(&harness, entry), "{entry}");
    }
    harness.key_press(egui::Key::Escape);
    settle(&mut harness);

    command(&mut harness, app::Command::SaveLayout("Review".into()));
    harness.get_by_label("Menu").click();
    settle(&mut harness);
    harness.get_by_label_contains("Layouts").click();
    settle(&mut harness);
    for entry in ["Continue where I left off", "Review", "Save layout as…"] {
        assert!(has_icon(&harness, entry), "{entry}");
    }
    harness.get_by_label_contains("Review").click();
    settle(&mut harness);
    for entry in ["Switch", "Set as start layout", "Rename…", "Delete"] {
        assert!(has_icon(&harness, entry), "{entry}");
    }
}
