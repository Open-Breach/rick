//! Acceptance of the file list's keyboard and mouse, in the running window
//! (specs/keyboard-shortcuts.md, specs/gui-main-area.md, specs/gui-look.md
//! *Accessibility*): what the list does with typed text, with Tab, with the
//! context menu's keys, and with clicks and drags on rows and on the empty
//! space beside them.

use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::{Key, Modifiers, PointerButton, Pos2, Rect};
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

/// Presses and releases `key` with `modifiers` held, one frame for each.
fn chord(harness: &mut Harness<'_, RickUi>, modifiers: Modifiers, key: Key) {
    harness.key_press_modifiers(modifiers, key);
    harness.step();
    harness.step();
}

fn press(harness: &mut Harness<'_, RickUi>, key: Key) {
    chord(harness, Modifiers::NONE, key);
}

/// Types `text` as a keyboard does: the key with its text for a space, the
/// text for the rest.
fn typed(harness: &mut Harness<'_, RickUi>, text: &str) {
    for c in text.chars() {
        if c == ' ' {
            harness.key_down(Key::Space);
        }
        harness.event(egui::Event::Text(c.to_string()));
        harness.step();
        if c == ' ' {
            harness.key_up(Key::Space);
            harness.step();
        }
    }
    settle(harness);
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

/// Typed text filters the list, and once it has begun a space belongs to
/// it like any other character; with no filter Space is the selection's.
#[test]
fn a_space_belongs_to_the_filter_once_it_has_begun() {
    let dir = folder(&["my report.txt", "myriad.txt", "other.txt"]);
    let mut harness = window(dir.path());
    typed(&mut harness, "my r");
    assert_eq!(tab(&harness).filter, "my r");
    let rows: Vec<_> = tab(&harness).rows().map(|e| e.name.clone()).collect();
    assert_eq!(rows, ["my report.txt"]);
    // Without a filter, Space toggles the focused entry's selection and
    // begins no filter.
    let pane = pane(&harness);
    command(
        &mut harness,
        app::Command::Filter {
            pane,
            text: String::new(),
        },
    );
    press(&mut harness, Key::ArrowDown);
    assert_eq!(selected(&harness).len(), 1);
    typed(&mut harness, " ");
    assert!(selected(&harness).is_empty(), "{:?}", selected(&harness));
    assert_eq!(tab(&harness).filter, "");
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

/// Every point between two rows is one of the two: no strip below, above
/// or beside a row's cells takes a click for the empty space.
#[test]
fn rows_leave_no_dead_strip_between_them() {
    let dir = folder(&["a.txt", "b.txt", "c.txt"]);
    let mut harness = window(dir.path());
    let (a, b) = (row(&harness, "a.txt"), row(&harness, "b.txt"));
    assert!(
        (b.center().y - a.center().y - 32.0).abs() < 0.5,
        "the rows are 32 px apart: {a:?} {b:?}"
    );
    let x = a.center().x;
    let mut y = a.center().y;
    while y <= b.center().y {
        click(
            &mut harness,
            egui::pos2(x, y),
            PointerButton::Primary,
            Modifiers::NONE,
        );
        let name = selected(&harness);
        // The border lies half way, within a pixel.
        let half = f32::midpoint(a.center().y, b.center().y);
        if y < half - 1.0 {
            assert_eq!(name, ["a.txt"], "at {y}");
        } else if y > half + 1.0 {
            assert_eq!(name, ["b.txt"], "at {y}");
        } else {
            assert_eq!(name.len(), 1, "at {y}");
        }
        y += 2.0;
    }
    // Beside the cells as well: across the row, column gaps included.
    let id = harness
        .state()
        .app()
        .model()
        .active_tab(pane(&harness))
        .unwrap_or_else(|| panic!("tab"))
        .0;
    for boundary in harness.state().column_boundaries(id) {
        for (name, other) in [("a.txt", "c.txt"), ("c.txt", "a.txt")] {
            let y = row(&harness, name).center().y;
            click(
                &mut harness,
                egui::pos2(boundary, y),
                PointerButton::Primary,
                Modifiers::NONE,
            );
            assert_eq!(selected(&harness), [name], "at {boundary}, not {other}");
        }
    }
    // A right click there opens the file's menu, its selection kept.
    let edge = f32::midpoint(a.center().y, b.center().y) + 2.0;
    click(
        &mut harness,
        egui::pos2(x, edge),
        PointerButton::Secondary,
        Modifiers::NONE,
    );
    assert_eq!(selected(&harness), ["b.txt"]);
}

/// A left click on the empty space below the rows leaves nothing selected,
/// in every view.
#[test]
fn a_click_on_empty_space_clears_the_selection() {
    let dir = folder(&["a.txt", "b.txt", "c.txt"]);
    let mut harness = window(dir.path());
    for mode in [
        ViewMode::Details,
        ViewMode::Tree,
        ViewMode::List,
        ViewMode::Icons(model::IconSize::Medium),
    ] {
        view(&mut harness, mode);
        let pane = pane(&harness);
        command(
            &mut harness,
            app::Command::Select {
                pane,
                change: model::SelectionChange::All,
            },
        );
        assert_eq!(selected(&harness).len(), 3);
        click(
            &mut harness,
            egui::pos2(900.0, 500.0),
            PointerButton::Primary,
            Modifiers::NONE,
        );
        assert!(
            selected(&harness).is_empty(),
            "{mode:?}: {:?}",
            selected(&harness)
        );
    }
}
