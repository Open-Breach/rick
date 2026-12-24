//! Acceptance of the file list's keyboard and mouse, in the running window
//! (specs/keyboard-shortcuts.md, specs/gui-main-area.md, specs/gui-look.md
//! *Accessibility*): what the list does with typed text, with Tab, with the
//! context menu's keys, and with clicks and drags on rows and on the empty
//! space beside them.

use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::{Modifiers, PointerButton, Pos2, Rect};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use model::ViewMode;
use platform::{ConfigDir, Fake};
use tests::local;
use ui_egui::{EguiHost, RickUi};

/// A window of 1200 × 700 on `start`, at one pixel per point.
fn window(start: &Path) -> Harness<'static, RickUi> {
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let host = Arc::new(EguiHost::new());
    let app = app::App::new(app::Config {
        platform: fake.clone(),
        ui: host.clone(),
        extensions: Vec::new(),
        config_dir: Some(fake.config_dir()),
        start: Some(local(start)),
    });
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1200.0, 700.0))
        .with_pixels_per_point(1.0)
        .with_step_dt(0.05)
        .build_eframe(move |cc| RickUi::new(app, host, &cc.egui_ctx));
    settle(&mut harness);
    harness
}

/// A folder of the empty files `names`.
fn folder(names: &[&str]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    for name in names {
        fs::write(dir.path().join(name), "x").unwrap_or_else(|e| panic!("{e}"));
    }
    dir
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

fn pane(harness: &Harness<'_, RickUi>) -> model::PaneId {
    harness.state().app().model().focused
}

fn tab<'a>(harness: &'a Harness<'_, RickUi>) -> &'a model::Tab {
    harness
        .state()
        .app()
        .model()
        .active_tab(pane(harness))
        .unwrap_or_else(|| panic!("no tab"))
        .1
}

fn selected(harness: &Harness<'_, RickUi>) -> Vec<String> {
    tab(harness).selected().map(|e| e.name.clone()).collect()
}

fn command(harness: &mut Harness<'_, RickUi>, command: app::Command) {
    harness
        .state_mut()
        .app_mut()
        .handle(command, &mut Vec::new());
    settle(harness);
}

fn view(harness: &mut Harness<'_, RickUi>, view: ViewMode) {
    let pane = pane(harness);
    command(harness, app::Command::SetView { pane, mode: view });
}

fn button(
    harness: &mut Harness<'_, RickUi>,
    pos: Pos2,
    button: PointerButton,
    pressed: bool,
    modifiers: Modifiers,
) {
    harness.event_modifiers(
        egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers,
        },
        modifiers,
    );
    harness.step();
}

/// Clicks `at` with `which` button while `modifiers` are held.
fn click(harness: &mut Harness<'_, RickUi>, at: Pos2, which: PointerButton, modifiers: Modifiers) {
    harness.event(egui::Event::PointerMoved(at));
    harness.step();
    button(harness, at, which, true, modifiers);
    button(harness, at, which, false, modifiers);
    // Past the double-click window, so that no two clicks of a test make
    // one double click.
    for _ in 0..10 {
        harness.step();
    }
}

/// Where the row of `name` is.
fn row(harness: &Harness<'_, RickUi>, name: &str) -> Rect {
    harness
        .query_all_by_label(name)
        .map(|n| n.rect())
        .find(|r| r.left() > 250.0)
        .unwrap_or_else(|| panic!("no row {name}"))
}

/// Shift+click in Tree view selects the rows between the two, as they are
/// seen: an expanded folder's children included.
#[test]
fn shift_click_in_tree_view_selects_the_visible_range() {
    let dir = folder(&["m.txt", "n.txt", "o.txt"]);
    let sub = dir.path().join("a_dir");
    fs::create_dir(&sub).unwrap_or_else(|e| panic!("{e}"));
    for name in ["one.txt", "three.txt", "two.txt"] {
        fs::write(sub.join(name), "x").unwrap_or_else(|e| panic!("{e}"));
    }
    let mut harness = window(dir.path());
    view(&mut harness, ViewMode::Tree);
    let id = tab(&harness).row(0).unwrap_or_else(|| panic!("row")).id;
    let pane = pane(&harness);
    command(&mut harness, app::Command::TreeExpand { pane, id });
    let from = row(&harness, "three.txt").center();
    let to = row(&harness, "m.txt").center();
    click(&mut harness, from, PointerButton::Primary, Modifiers::NONE);
    assert_eq!(selected(&harness), ["three.txt"]);
    click(&mut harness, to, PointerButton::Primary, Modifiers::SHIFT);
    let mut names = selected(&harness);
    names.sort();
    assert_eq!(names, ["m.txt", "three.txt", "two.txt"]);
}
