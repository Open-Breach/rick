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
    window_of(start, egui::vec2(1200.0, 700.0))
}

/// [`window`] of another size.
fn window_of(start: &Path, size: egui::Vec2) -> Harness<'static, RickUi> {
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
        .with_size(size)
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
        .find(|r| r.left() > 229.0)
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

/// Presses the primary button at `from`, moves to `to` in small steps and
/// stays there, the button down.
fn pull(harness: &mut Harness<'_, RickUi>, from: Pos2, to: Pos2, modifiers: Modifiers) {
    harness.event(egui::Event::PointerMoved(from));
    harness.step();
    button(harness, from, PointerButton::Primary, true, modifiers);
    for i in 1..=10u8 {
        let at = from + (to - from) * (f32::from(i) / 10.0);
        harness.event_modifiers(egui::Event::PointerMoved(at), modifiers);
        harness.step();
    }
}

/// Lets go of the primary button at `at`.
fn release(harness: &mut Harness<'_, RickUi>, at: Pos2, modifiers: Modifiers) {
    button(harness, at, PointerButton::Primary, false, modifiers);
    for _ in 0..10 {
        harness.step();
    }
}

fn sweep(harness: &mut Harness<'_, RickUi>, from: Pos2, to: Pos2, modifiers: Modifiers) {
    pull(harness, from, to, modifiers);
    release(harness, to, modifiers);
}

/// A drag that begins on empty space selects what its rectangle touches,
/// in every view of the list; with Ctrl/Cmd or Shift held what was
/// selected stays selected.
#[test]
fn a_drag_from_empty_space_selects_what_its_rectangle_touches() {
    let dir = folder(&["a.txt", "b.txt", "c.txt", "d.txt"]);
    let mut harness = window(dir.path());
    let empty = egui::pos2(900.0, 500.0);
    for mode in [ViewMode::Details, ViewMode::Tree] {
        view(&mut harness, mode);
        let c = row(&harness, "c.txt").center();
        sweep(&mut harness, empty, c, Modifiers::NONE);
        assert_eq!(selected(&harness), ["c.txt", "d.txt"], "{mode:?}");
        // Another without a modifier begins anew, and takes back what it
        // no longer touches.
        let b = row(&harness, "b.txt").center();
        let d = row(&harness, "d.txt").center();
        pull(&mut harness, empty, b, Modifiers::NONE);
        assert_eq!(selected(&harness), ["b.txt", "c.txt", "d.txt"], "{mode:?}");
        for at in [c, d] {
            harness.event(egui::Event::PointerMoved(at));
            harness.step();
            harness.step();
        }
        release(&mut harness, d, Modifiers::NONE);
        assert_eq!(selected(&harness), ["d.txt"], "{mode:?}");
        // Held keys keep what was there.
        for held in [Modifiers::COMMAND, Modifiers::SHIFT] {
            let a = row(&harness, "a.txt").center();
            click(&mut harness, a, PointerButton::Primary, Modifiers::NONE);
            sweep(&mut harness, empty, d, held);
            assert_eq!(selected(&harness), ["a.txt", "d.txt"], "{mode:?}");
        }
    }
    // Two columns of the icon grid's one line.
    view(&mut harness, ViewMode::Icons(model::IconSize::Medium));
    let cells: Vec<Rect> = ["a.txt", "b.txt", "c.txt", "d.txt"]
        .iter()
        .map(|name| row(&harness, name))
        .collect();
    let to = egui::pos2(cells[1].left() + 4.0, cells[1].bottom() - 4.0);
    let from = egui::pos2(cells[2].center().x, cells[2].bottom() + 60.0);
    sweep(&mut harness, from, to, Modifiers::NONE);
    assert_eq!(selected(&harness), ["b.txt", "c.txt"]);
    // The List view's one column.
    view(&mut harness, ViewMode::List);
    let c = row(&harness, "c.txt").center();
    sweep(&mut harness, empty, c, Modifiers::NONE);
    assert_eq!(selected(&harness), ["c.txt", "d.txt"]);
    // The keyboard goes on from it.
    press(&mut harness, Key::ArrowUp);
    assert_eq!(selected(&harness), ["c.txt"]);
}

/// With Ctrl/Cmd or Shift held the rectangle keeps what a filter hides, as
/// a click with Ctrl/Cmd does.
#[test]
fn the_rectangle_keeps_what_was_selected_out_of_sight() {
    let dir = folder(&["a.txt", "b.md", "c.md"]);
    let mut harness = window(dir.path());
    for held in [Modifiers::COMMAND, Modifiers::SHIFT] {
        let a = row(&harness, "a.txt").center();
        click(&mut harness, a, PointerButton::Primary, Modifiers::NONE);
        typed(&mut harness, "md");
        assert_eq!(selected(&harness), Vec::<String>::new());
        let c = row(&harness, "c.md").center();
        sweep(&mut harness, egui::pos2(900.0, 500.0), c, held);
        assert_eq!(selected(&harness), ["c.md"]);
        press(&mut harness, Key::Escape);
        settle(&mut harness);
        assert_eq!(tab(&harness).filter, "");
        assert_eq!(selected(&harness), ["a.txt", "c.md"], "{held:?}");
    }
}

/// A rectangle pulled past the list's edge scrolls the list, and what has
/// scrolled out of view stays selected.
#[test]
fn the_rectangle_scrolls_the_list_at_its_edges() {
    let names: Vec<String> = (0..120).map(|i| format!("file {i:03}.txt")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let dir = folder(&names);
    let mut harness = window(dir.path());
    let id = harness
        .state()
        .app()
        .model()
        .active_tab(pane(&harness))
        .unwrap_or_else(|| panic!("tab"))
        .0;
    // The margin beside the rows is empty space, also where they fill the
    // list.
    let band = harness
        .state()
        .header_band(id)
        .unwrap_or_else(|| panic!("no header band"));
    let from = egui::pos2(band.left() + 3.0, row(&harness, "file 002.txt").center().y);
    let to = egui::pos2(band.left() + 200.0, 695.0);
    pull(&mut harness, from, to, Modifiers::NONE);
    let deadline = Instant::now() + Duration::from_secs(20);
    while selected(&harness).len() < 118 {
        harness.step();
        assert!(
            Instant::now() < deadline,
            "{} selected",
            selected(&harness).len()
        );
    }
    assert_eq!(
        selected(&harness).first().map(String::as_str),
        Some("file 002.txt")
    );
    assert!(harness.state().scroll_offset(id) > 1000.0);
    // Back up again: the list scrolls the other way.
    let to = egui::pos2(band.left() + 200.0, band.top());
    harness.event(egui::Event::PointerMoved(to));
    while harness.state().scroll_offset(id) > 0.0 {
        harness.step();
        assert!(Instant::now() < deadline, "scrolling back");
    }
    harness.step();
    harness.step();
    assert_eq!(
        selected(&harness),
        ["file 000.txt", "file 001.txt", "file 002.txt"]
    );
    release(&mut harness, to, Modifiers::NONE);
}

/// A drag that begins on a row drags its file and draws no rectangle.
#[test]
fn a_drag_from_a_row_still_drags_the_file() {
    let dir = folder(&["a.txt", "b.txt", "c.txt"]);
    let mut harness = window(dir.path());
    let from = row(&harness, "a.txt").center();
    let to = row(&harness, "c.txt").center();
    pull(&mut harness, from, to, Modifiers::NONE);
    assert!(harness.state().drag().is_some(), "a drag of the file");
    assert_eq!(selected(&harness), ["a.txt"]);
    harness.key_press(Key::Escape);
    harness.step();
    release(&mut harness, to, Modifiers::NONE);
    assert_eq!(selected(&harness), ["a.txt"]);
}

/// The widget that has the keyboard focus, and where it is.
fn focus(harness: &Harness<'_, RickUi>) -> Option<(egui::Id, Rect)> {
    let id = harness.ctx.memory(egui::Memory::focused)?;
    Some((id, harness.ctx.read_response(id)?.rect))
}

/// Whether the frame shows the focus ring, 2 px of `accent/focus`, on
/// `rect`: on its edge, or a few pixels beside it.
fn ringed(harness: &Harness<'_, RickUi>, rect: Rect) -> bool {
    fn on(shape: &egui::Shape, clip: Rect, rect: Rect, colour: egui::Color32) -> bool {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().any(|s| on(s, clip, rect, colour)),
            egui::Shape::Rect(shape) => {
                shape.stroke.color == colour
                    && (shape.stroke.width - 2.0).abs() < 0.01
                    && rect.expand(6.0).contains_rect(shape.rect)
                    && shape.rect.expand(7.0).contains_rect(rect)
                    && clip.contains(shape.rect.center())
            }
            _ => false,
        }
    }
    let colour = ui_egui::theme::scheme_of(&harness.ctx).accent_focus;
    harness
        .output()
        .shapes
        .iter()
        .any(|s| on(&s.shape, s.clip_rect, rect, colour))
}

/// Tab moves the focus and leaves the list its keys: only a text field, or
/// a control for the keys it uses itself, keeps one from it. Enter and
/// Space are the focused control's.
#[test]
fn the_list_keeps_its_keys_when_tab_moves_the_focus() {
    let dir = folder(&["a.txt", "b.txt", "c.txt"]);
    let mut harness = window(dir.path());
    press(&mut harness, Key::ArrowDown);
    assert_eq!(selected(&harness), ["a.txt"]);
    let ring = row(&harness, "a.txt");
    press(&mut harness, Key::Tab);
    let (first, _) = focus(&harness).unwrap_or_else(|| panic!("Tab moved the focus nowhere"));
    // The next key of the list is the list's, and brings the keyboard back
    // to it; the arrow does not move the focus between the controls too.
    press(&mut harness, Key::ArrowDown);
    settle(&mut harness);
    assert_eq!(selected(&harness), ["b.txt"]);
    assert_ne!(focus(&harness).map(|(id, _)| id), Some(first));
    assert_eq!(focus(&harness).map(|(id, _)| id), None);
    assert!(!ringed(&harness, ring));
    // Escape brings it back as well, and takes nothing else with it.
    press(&mut harness, Key::Tab);
    press(&mut harness, Key::Escape);
    settle(&mut harness);
    assert_eq!(focus(&harness).map(|(id, _)| id), None);
    assert_eq!(selected(&harness), ["b.txt"]);
    // Typing goes to the filter.
    press(&mut harness, Key::Tab);
    typed(&mut harness, "c");
    assert_eq!(tab(&harness).filter, "c");
    press(&mut harness, Key::Escape);
    settle(&mut harness);
    // Space is the focused button's.
    let up = harness.get_by_label("Parent directory");
    up.focus();
    harness.step();
    harness.step();
    let before = selected(&harness);
    typed(&mut harness, " ");
    assert_ne!(
        tab(&harness).location,
        local(dir.path()),
        "Space did not press the focused Up button; selected {before:?}"
    );
    assert_eq!(tab(&harness).filter, "");
}

/// Tab goes through the window in reading order — the side panel, the
/// toolbar, the list, the footer, the preview — with the list as one stop,
/// Shift+Tab goes back, and every stop shows the focus ring.
#[test]
fn tab_goes_through_the_window_in_order_and_shows_where_it_is() {
    let dir = folder(&["a.txt", "b.txt", "c.txt"]);
    let mut harness = window(dir.path());
    let explorer = pane(&harness);
    let tab_id = harness
        .state()
        .app()
        .model()
        .active_tab(explorer)
        .map_or_else(|| panic!("no tab"), |(id, _)| id);
    if harness.state().inspector_rect().is_none() {
        harness
            .state_mut()
            .queue(ui_egui::keys::Intent::ToggleInspector, explorer);
        settle(&mut harness);
    }
    let preview = harness
        .state()
        .inspector_rect()
        .unwrap_or_else(|| panic!("no preview"));
    let toolbar = harness
        .state()
        .toolbar_row(tab_id)
        .unwrap_or_else(|| panic!("no toolbar"));
    let filter = harness
        .state()
        .filter_rect(tab_id)
        .unwrap_or_else(|| panic!("no filter"));
    let place = |rect: Rect| {
        let at = rect.center();
        if rect.width() < 6.0 {
            "divider"
        } else if preview.contains(at) {
            "preview"
        } else if at.y < toolbar.top() {
            "title"
        } else if at.x < toolbar.left() {
            "side panel"
        } else if toolbar.contains(at) {
            "toolbar"
        } else if at.y >= filter.top() - 6.0 {
            "footer"
        } else {
            "list"
        }
    };
    // Once around, from the list, which has the keyboard to begin with.
    let mut stops: Vec<(egui::Id, Rect)> = Vec::new();
    loop {
        press(&mut harness, Key::Tab);
        settle(&mut harness);
        let (id, rect) = focus(&harness).unwrap_or_else(|| panic!("no focus after {stops:?}"));
        if stops.first().is_some_and(|(first, _)| *first == id) {
            break;
        }
        assert!(
            ringed(&harness, rect) || filter.contains_rect(rect) && ringed(&harness, filter),
            "no ring on {rect:?}, {}",
            place(rect)
        );
        stops.push((id, rect));
        assert!(stops.len() < 100, "Tab does not come around: {stops:?}");
    }
    let mut places: Vec<&str> = stops.iter().map(|(_, rect)| place(*rect)).collect();
    assert_eq!(places.iter().filter(|p| **p == "list").count(), 1);
    // The toolbar from left to right.
    let lefts: Vec<f32> = stops
        .iter()
        .filter(|(_, rect)| place(*rect) == "toolbar")
        .map(|(_, rect)| rect.left())
        .collect();
    assert!(lefts.is_sorted(), "{lefts:?}");
    places.dedup();
    assert_eq!(
        places,
        [
            "footer",
            "preview",
            "divider",
            "title",
            "side panel",
            "toolbar",
            "list"
        ]
    );
    // And back: the first stop has the focus, the list is before it.
    chord(&mut harness, Modifiers::SHIFT, Key::Tab);
    harness.step();
    assert_eq!(
        focus(&harness).map(|(id, _)| id),
        stops.last().map(|(id, _)| *id)
    );
    // The list, come to with Tab, has the arrows.
    press(&mut harness, Key::ArrowDown);
    settle(&mut harness);
    assert_eq!(selected(&harness), ["a.txt"]);
}

/// Two panes on two folders: the list's keys act in the pane that shows the
/// focus, whether Tab went there or *Focus pane to the left* and its
/// siblings did, and the focus never stays behind in the other one.
#[test]
fn the_keys_act_in_the_pane_that_shows_the_focus() {
    let (left_dir, right_dir) = (folder(&["a.txt", "b.txt"]), folder(&["y.txt", "z.txt"]));
    let mut harness = window(left_dir.path());
    let left = pane(&harness);
    command(
        &mut harness,
        app::Command::Split {
            pane: left,
            dir: model::SplitDir::Right,
        },
    );
    let right = pane(&harness);
    assert_ne!(left, right);
    command(
        &mut harness,
        app::Command::Navigate {
            pane: right,
            to: local(right_dir.path()),
        },
    );
    let list = |harness: &Harness<'_, RickUi>, pane| {
        let shown = harness.state().app().model().focused_window;
        let panes = harness.state().pane_rects_of(shown);
        let (_, rect) = panes
            .into_iter()
            .find(|(p, _)| *p == pane)
            .unwrap_or_else(|| panic!("no pane"));
        harness
            .query_all_by_label("File list")
            .map(|n| n.rect())
            .find(|list| rect.contains_rect(*list))
            .unwrap_or_else(|| panic!("no list"))
    };
    // Whatever stop of a pane the focus is on, that pane has the keys; the
    // preview's stops leave them where they are.
    for modifiers in [Modifiers::NONE, Modifiers::SHIFT] {
        let mut into = std::collections::BTreeSet::new();
        for _ in 0..80 {
            chord(&mut harness, modifiers, Key::Tab);
            harness.step();
            let Some((_, rect)) = focus(&harness) else {
                continue;
            };
            let model = harness.state().app().model();
            let on = harness
                .state()
                .pane_rects_of(model.focused_window)
                .into_iter()
                .find(|(_, pane)| pane.contains_rect(rect))
                .map(|(pane, _)| pane)
                .filter(|pane| [left, right].contains(pane));
            if let Some(on) = on {
                assert_eq!(model.focused, on, "{modifiers:?} {rect:?}");
                into.insert(on);
            }
        }
        assert_eq!(into.len(), 2, "{modifiers:?}: not in both panes");
    }
    let to_left = list(&harness, left);
    let mut tabs = 0;
    while focus(&harness).is_none_or(|(_, rect)| rect != to_left) {
        press(&mut harness, Key::Tab);
        settle(&mut harness);
        tabs += 1;
        assert!(tabs < 100, "Tab never comes to the other list");
    }
    assert_eq!(pane(&harness), left);
    chord(&mut harness, Modifiers::COMMAND, Key::A);
    settle(&mut harness);
    assert_eq!(selected(&harness), ["a.txt", "b.txt"]);
    press(&mut harness, Key::Delete);
    settle(&mut harness);
    let left_in = |dir: &tempfile::TempDir| fs::read_dir(dir.path()).map_or(0, Iterator::count);
    assert_eq!((left_in(&left_dir), left_in(&right_dir)), (0, 2));

    // From pane to pane: the list that had the focus gives it up.
    for (key, to, first) in [
        (Key::ArrowRight, right, "y.txt"),
        (Key::ArrowLeft, left, ""),
    ] {
        chord(&mut harness, Modifiers::COMMAND | Modifiers::ALT, key);
        settle(&mut harness);
        assert_eq!(pane(&harness), to);
        assert_eq!(focus(&harness).map(|(_, rect)| rect), None, "{key:?}");
        press(&mut harness, Key::Home);
        settle(&mut harness);
        assert_eq!(selected(&harness).first().map_or("", String::as_str), first);
    }
    // A click takes the keys along as before.
    let y = row(&harness, "y.txt").center();
    click(&mut harness, y, PointerButton::Primary, Modifiers::NONE);
    assert_eq!(pane(&harness), right);
}

/// A pane too narrow for its toolbar draws buttons past its edge: they are
/// its own all the same, and the keys go where the focus is.
#[test]
fn a_button_past_the_edge_of_a_narrow_pane_gives_that_pane_the_keys() {
    let dir = folder(&["a.txt"]);
    let mut harness = window_of(dir.path(), egui::vec2(480.0, 700.0));
    let left = pane(&harness);
    command(
        &mut harness,
        app::Command::Split {
            pane: left,
            dir: model::SplitDir::Right,
        },
    );
    let right = pane(&harness);
    let ups = |harness: &Harness<'_, RickUi>| {
        let mut ups: Vec<Rect> = harness
            .query_all_by_label("Parent directory")
            .map(|n| n.rect())
            .collect();
        ups.sort_by(|a, b| a.left().total_cmp(&b.left()));
        ups
    };
    let shown = ups(&harness);
    assert_eq!(shown.len(), 2);
    for (up, wanted) in [(shown[0], left), (shown[1], right)] {
        let mut tabs = 0;
        while focus(&harness).is_none_or(|(_, rect)| rect != up) {
            press(&mut harness, Key::Tab);
            harness.step();
            tabs += 1;
            assert!(tabs < 100, "Tab never comes to {up:?}");
        }
        assert_eq!(pane(&harness), wanted, "{up:?}");
    }
}

/// The preview left alone in a tab, or in a window, follows a list that is
/// drawn elsewhere: Tab goes to the controls there are, not to that list.
#[test]
fn tab_reaches_the_controls_beside_a_preview_whose_list_is_elsewhere() {
    for to in [
        model::DockTarget::NewWorkspace,
        model::DockTarget::NewWindow,
    ] {
        let dir = folder(&["a.txt", "b.txt"]);
        let mut harness = window(dir.path());
        let explorer = pane(&harness);
        harness
            .state_mut()
            .queue(ui_egui::keys::Intent::ToggleInspector, explorer);
        settle(&mut harness);
        let model = harness.state().app().model();
        let first = model.focused_window;
        let shown = model
            .window(first)
            .map_or_else(|| panic!("no window"), |w| w.active);
        let (tab, _) = model
            .active_tab(explorer)
            .unwrap_or_else(|| panic!("no tab"));
        let preview = model
            .preview_tab(first)
            .and_then(|tab| model.pane_of(tab))
            .unwrap_or_else(|| panic!("no preview"));
        command(&mut harness, app::Command::MoveTab { tab, to });
        command(&mut harness, app::Command::ActivateWorkspace(shown));
        let model = harness.state().app().model();
        let left = model.window(first).map(|w| w.dock().panes());
        assert_eq!(left, Some(vec![preview]), "{to:?}");
        let mut stops = std::collections::HashSet::new();
        for _ in 0..4 {
            press(&mut harness, Key::Tab);
            settle(&mut harness);
            let (id, _) = focus(&harness).unwrap_or_else(|| panic!("{to:?}: no focus"));
            stops.insert(id);
        }
        assert_eq!(stops.len(), 4, "{to:?}: Tab does not go on");
    }
}

/// The buttons of a dialogue show which one Enter will press.
#[test]
fn a_dialogues_buttons_show_the_focus_ring() {
    let dir = folder(&["a.txt", "b.txt"]);
    let mut harness = window(dir.path());
    press(&mut harness, Key::ArrowDown);
    chord(&mut harness, Modifiers::SHIFT, Key::Delete);
    settle(&mut harness);
    let mut on = Vec::new();
    for _ in 0..2 {
        press(&mut harness, Key::Tab);
        harness.step();
        let (_, rect) = focus(&harness).unwrap_or_else(|| panic!("no focus"));
        assert!(ringed(&harness, rect), "no ring on {rect:?}");
        on.push(rect);
    }
    for name in ["OK", "Cancel"] {
        let button = harness.get_by_label(name).rect();
        assert!(on.contains(&button), "{name} {button:?} not in {on:?}");
    }
}

/// Back and Forward are icons alone: their accessible names are their
/// tooltips.
#[test]
fn back_and_forward_have_accessible_names() {
    let dir = folder(&["a.txt"]);
    let harness = window(dir.path());
    let back = harness.get_by_label("Back").rect();
    let forward = harness.get_by_label("Forward").rect();
    assert!(back.right() <= forward.left(), "{back:?} {forward:?}");
}

/// Whether the focus is on the menu entry `entry`.
fn on(harness: &Harness<'_, RickUi>, entry: &str) -> bool {
    let Some((_, focus)) = focus(harness) else {
        return false;
    };
    harness
        .query_all_by_label(entry)
        .any(|node| node.rect().center().distance(focus.center()) < 2.0)
}

fn menu_open(harness: &Harness<'_, RickUi>) -> bool {
    egui::Popup::is_any_open(&harness.ctx)
}

/// Shift+F10 opens the context menu of the selection under its row, the
/// folder's where nothing is selected, and that of the side panel's row
/// while the panel has the keyboard.
#[test]
fn shift_f10_opens_the_context_menu_of_the_selection() {
    let names: Vec<String> = (0..60).map(|n| format!("f{n:02}.txt")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let dir = folder(&names);
    let mut harness = window(dir.path());

    // Nothing selected: the folder's menu.
    chord(&mut harness, Modifiers::SHIFT, Key::F10);
    assert!(menu_open(&harness));
    assert!(harness.query_by_label("Refresh").is_some());
    press(&mut harness, Key::Escape);
    assert!(!menu_open(&harness));

    for mode in [
        ViewMode::Details,
        ViewMode::Tree,
        ViewMode::List,
        ViewMode::Icons(model::IconSize::Medium),
    ] {
        view(&mut harness, mode);
        press(&mut harness, Key::Escape);
        press(&mut harness, Key::Home);
        chord(&mut harness, Modifiers::SHIFT, Key::ArrowDown);
        let chosen = selected(&harness);
        assert!(chosen.len() > 1, "{mode:?}: {chosen:?}");
        chord(&mut harness, Modifiers::SHIFT, Key::F10);
        assert!(menu_open(&harness), "{mode:?}");
        assert_eq!(selected(&harness), chosen, "{mode:?}");
        // The entries are a file's, the first has the focus and shows it,
        // and the card is near the row.
        assert!(harness.query_by_label("Refresh").is_none(), "{mode:?}");
        let (_, first) = focus(&harness).unwrap_or_else(|| panic!("{mode:?}: no focus"));
        assert!(ringed(&harness, first), "{mode:?}");
        let last = chosen.last().map_or("", String::as_str);
        let at = row(&harness, last);
        assert!(
            (at.left() - 40.0..at.left() + 60.0).contains(&first.left()),
            "{mode:?}: {first:?} {at:?}"
        );
        press(&mut harness, Key::Escape);
        assert!(!menu_open(&harness), "{mode:?}");
        assert_eq!(selected(&harness), chosen, "{mode:?}");
    }

    // The selection scrolled out of view: its row comes back for the menu.
    view(&mut harness, ViewMode::Details);
    press(&mut harness, Key::Home);
    assert_eq!(selected(&harness), ["f00.txt"]);
    harness.hover_at(Pos2::new(700.0, 300.0));
    harness.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -2000.0),
        phase: egui::TouchPhase::Move,
        modifiers: Modifiers::NONE,
    });
    settle(&mut harness);
    assert!(harness.query_by_label("f00.txt").is_none());
    chord(&mut harness, Modifiers::SHIFT, Key::F10);
    settle(&mut harness);
    assert!(menu_open(&harness));
    assert!(harness.query_by_label("f00.txt").is_some());
    press(&mut harness, Key::Escape);

    // The side panel's row, reached with Tab.
    harness.get_by_label("Home").focus();
    settle(&mut harness);
    chord(&mut harness, Modifiers::SHIFT, Key::F10);
    assert!(menu_open(&harness));
    assert!(on(&harness, "Open in new tab"));
}

/// Arrows go through the context menu, Right and Left into a submenu and
/// back, Enter runs the entry and Escape closes the menu; none of them
/// reaches the list.
#[test]
fn arrows_enter_and_escape_work_in_the_context_menu() {
    let dir = folder(&["b.txt", "c.txt"]);
    fs::create_dir(dir.path().join("a")).unwrap_or_else(|e| panic!("{e}"));
    let mut harness = window(dir.path());

    // Opened with the mouse, whose pointer stays in the menu.
    let at = row(&harness, "a").center();
    click(&mut harness, at, PointerButton::Secondary, Modifiers::NONE);
    assert!(menu_open(&harness));
    press(&mut harness, Key::Home);
    assert!(on(&harness, "Open"));
    press(&mut harness, Key::ArrowDown);
    assert!(on(&harness, "Open in new tab"));
    press(&mut harness, Key::ArrowUp);
    press(&mut harness, Key::ArrowUp);
    assert!(on(&harness, "Properties"), "around the end");
    press(&mut harness, Key::ArrowDown);
    assert!(on(&harness, "Open"));
    assert_eq!(selected(&harness), ["a"], "the list got no key");

    // Into a submenu and back.
    for _ in 0..20 {
        if on(&harness, "Copy as ⏵") {
            break;
        }
        press(&mut harness, Key::ArrowDown);
    }
    let (row_of, _) = focus(&harness).unwrap_or_else(|| panic!("no focus"));
    for key in [Key::ArrowRight, Key::Enter] {
        press(&mut harness, key);
        settle(&mut harness);
        assert!(on(&harness, "Name"), "{key:?}");
        press(&mut harness, Key::ArrowDown);
        assert!(!on(&harness, "Name"), "{key:?}");
        assert!(harness.query_by_label("Path and name").is_some());
        press(&mut harness, Key::ArrowLeft);
        settle(&mut harness);
        assert_eq!(focus(&harness).map(|(id, _)| id), Some(row_of), "{key:?}");
        assert!(harness.query_by_label("Path and name").is_none());
    }

    press(&mut harness, Key::Escape);
    assert!(!menu_open(&harness));
    assert_eq!(selected(&harness), ["a"], "Escape closed the menu alone");

    // Enter runs the entry.
    let tabs = |h: &Harness<'_, RickUi>| {
        let model = h.state().app().model();
        model
            .panes()
            .map(|(_, pane)| pane.tabs().len())
            .sum::<usize>()
    };
    let before = tabs(&harness);
    chord(&mut harness, Modifiers::SHIFT, Key::F10);
    press(&mut harness, Key::ArrowDown);
    press(&mut harness, Key::Enter);
    settle(&mut harness);
    assert!(!menu_open(&harness));
    assert_eq!(tabs(&harness), before + 1);
}
