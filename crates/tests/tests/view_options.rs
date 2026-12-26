//! Acceptance (specs/gui-main-area.md *View options menu*, *File types*):
//! the menu has the same nine entries in every folder; the filter by type
//! sorts the types of the folder into kinds, which unfold one at a time;
//! the columns are chosen there too; and a menu is as wide as its longest
//! entry needs (specs/gui-look.md *Controls*).

use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::accesskit::{Role, Toggled};
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use model::{Column, ViewMode};
use platform::{ConfigDir, Fake};
use tests::local;
use ui_egui::{EguiHost, RickUi};

fn harness(start: &Path, size: egui::Vec2) -> Harness<'static, RickUi> {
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
        .with_step_dt(0.05)
        .build_eframe(move |cc| RickUi::new(app, host, &cc.egui_ctx));
    settle(&mut harness);
    harness
}

fn settle(harness: &mut Harness<'_, RickUi>) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        harness.run_steps(3);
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

fn click_at(harness: &mut Harness<'_, RickUi>, at: egui::Pos2) {
    harness.event(egui::Event::PointerMoved(at));
    harness.step();
    for pressed in [true, false] {
        harness.event(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        });
        harness.step();
    }
    settle(harness);
}

fn press(harness: &mut Harness<'_, RickUi>, key: Key) {
    harness.key_press(key);
    harness.run_steps(3);
}

/// The checkbox whose name starts with `label`: a row of a submenu, or a
/// switch.
fn tick<'h>(harness: &'h Harness<'_, RickUi>, label: &str) -> egui_kittest::Node<'h> {
    harness
        .get_all_by_role(Role::CheckBox)
        .find(|node| {
            let name = node.accesskit_node().label().unwrap_or_default();
            name == label || name.starts_with(&format!("{label}, "))
        })
        .unwrap_or_else(|| panic!("no checkbox {label}"))
}

fn state(harness: &Harness<'_, RickUi>, label: &str) -> Option<Toggled> {
    tick(harness, label).accesskit_node().toggled()
}

fn click_tick(harness: &mut Harness<'_, RickUi>, label: &str) {
    let at = tick(harness, label).rect().center();
    click_at(harness, at);
}

/// Opens the menu, or its entry `submenu` with a click.
fn open(harness: &mut Harness<'_, RickUi>, submenu: Option<&str>) {
    let button = harness.get_by_label("View options").rect().center();
    click_at(harness, button);
    if let Some(submenu) = submenu {
        let row = entry(harness, submenu).rect().center();
        click_at(harness, row);
    }
}

/// The entry of the submenu `label`.
fn entry<'h>(harness: &'h Harness<'_, RickUi>, label: &str) -> egui_kittest::Node<'h> {
    let name = format!("{label} ⏵");
    harness
        .get_all_by_role(Role::Button)
        .find(|node| node.accesskit_node().label().as_ref() == Some(&name))
        .unwrap_or_else(|| panic!("no entry {name}"))
}

/// What the entry of a submenu says before its caret.
fn says(harness: &Harness<'_, RickUi>, label: &str) -> Option<String> {
    entry(harness, label).accesskit_node().value()
}

fn names(harness: &Harness<'_, RickUi>) -> Vec<String> {
    tab(harness).rows().map(|e| e.name.clone()).collect()
}

fn tab(harness: &Harness<'_, RickUi>) -> model::Tab {
    let model = harness.state().app().model();
    model
        .active_tab(model.focused)
        .map_or_else(|| panic!("no tab"), |(_, t)| t.clone())
}

/// The names of the checkboxes between the entry of the submenu and the
/// window's right end, top to bottom.
fn rows(harness: &Harness<'_, RickUi>) -> Vec<String> {
    let right = harness.get_by_label("Refresh now").rect().left();
    let mut rows: Vec<(f32, String)> = harness
        .get_all_by_role(Role::CheckBox)
        .filter(|node| node.rect().right() < right || node.rect().left() > right + 100.0)
        .filter(|node| (node.rect().height() - 32.0).abs() < 1.0)
        .map(|node| {
            let name = node.accesskit_node().label().unwrap_or_default();
            (node.rect().top(), name)
        })
        .collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    rows.into_iter().map(|(_, name)| name).collect()
}

fn folder(files: &[&str]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    for name in files {
        fs::write(dir.path().join(name), name).unwrap_or_else(|e| panic!("{e}"));
    }
    fs::create_dir(dir.path().join("sub")).unwrap_or_else(|e| panic!("{e}"));
    dir
}

const MIXED: [&str; 11] = [
    "a.png", "b.png", "c.png", "d.jpg", "e.cr2", "f.xlsx", "g.pdf", "h.pdf", "i.rs", "j.blend",
    "Makefile",
];

const WINDOW: egui::Vec2 = egui::vec2(1200.0, 700.0);

/// The nine entries, one under the other and all in one column, in a card
/// that is 260 px wide and as tall in a folder with many types as in an
/// empty one.
#[test]
fn the_menu_has_nine_entries_in_every_folder() {
    let heights = [folder(&[]), folder(&MIXED)].map(|dir| {
        let mut harness = harness(dir.path(), WINDOW);
        open(&mut harness, None);
        let entries = [
            harness.get_by_label("Details").rect(),
            harness.get_by_label("List").rect(),
            harness.get_by_label("Icons").rect(),
            tick(&harness, "Folders first").rect(),
            entry(&harness, "Group by").rect(),
            entry(&harness, "Columns").rect(),
            entry(&harness, "File types").rect(),
            harness.get_by_label("Refresh now").rect(),
        ];
        for rect in entries {
            assert!((rect.height() - 32.0).abs() < 0.5, "{rect:?}");
            assert!((rect.width() - entries[0].width()).abs() < 0.5, "{rect:?}");
            assert!((rect.left() - entries[0].left()).abs() < 0.5, "{rect:?}");
        }
        assert!(
            entries
                .windows(2)
                .all(|w| w[0].bottom() <= w[1].top() + 0.5)
        );
        assert!(entries[0].width() > 245.0, "{:?}", entries[0]);
        // No titles: the first entry is at the top of the card.
        for title in ["VIEW", "REFRESH", "FILTER"] {
            assert!(harness.query_by_label(title).is_none());
        }
        assert_eq!(says(&harness, "Group by").as_deref(), Some("None"));
        assert_eq!(says(&harness, "Columns"), None);
        assert_eq!(says(&harness, "File types").as_deref(), Some("All"));
        entries[7].bottom() - entries[0].top()
    });
    assert!((heights[0] - heights[1]).abs() < 0.5, "{heights:?}");
}

/// The kinds in their order with their types, the most frequent first, and
/// their numbers; a kind ticks all of its types, shows a dash when only
/// some are and ticks the rest with a click. The menus stay open.
#[test]
fn the_filter_by_type_sorts_the_types_into_kinds() {
    let dir = folder(&MIXED);
    let mut harness = harness(dir.path(), WINDOW);
    open(&mut harness, Some("File types"));
    let kinds = [
        "Show all",
        "Folders, 1",
        "Images, PNG, CR2, JPG, 5",
        "Documents, PDF, XLSX, 3",
        "Code, RS, 1",
        "Other, BLEND, File, 2",
    ];
    assert_eq!(rows(&harness), kinds);
    assert_eq!(state(&harness, "Show all"), Some(Toggled::True));

    click_tick(&mut harness, "Images");
    let images = ["a.png", "b.png", "c.png", "d.jpg", "e.cr2"];
    assert_eq!(names(&harness), images);
    assert_eq!(state(&harness, "Images"), Some(Toggled::True));
    assert_eq!(state(&harness, "Show all"), Some(Toggled::False));
    assert_eq!(says(&harness, "File types").as_deref(), Some("Images"));

    // The types under the kind, one kind at a time.
    let caret = harness.get_by_label("Show the types of Documents").rect();
    click_at(&mut harness, caret.center());
    assert_eq!(names(&harness), images, "the caret ticks nothing");
    let open_documents: Vec<String> = rows(&harness)[4..6].to_vec();
    assert_eq!(open_documents, ["PDF", "XLSX"]);
    click_tick(&mut harness, "XLSX");
    assert_eq!(names(&harness).len(), 6);
    assert_eq!(state(&harness, "Documents"), Some(Toggled::Mixed));
    assert_eq!(
        says(&harness, "File types").as_deref(),
        Some("Images, XLSX")
    );
    let caret = harness.get_by_label("Show the types of Images").rect();
    click_at(&mut harness, caret.center());
    assert_eq!(rows(&harness)[3..6], ["PNG", "CR2", "JPG"]);
    assert_eq!(rows(&harness).len(), kinds.len() + 3, "Documents is folded");

    // The dash ticks the rest, the next click takes them all out.
    click_tick(&mut harness, "Documents");
    assert_eq!(state(&harness, "Documents"), Some(Toggled::True));
    assert_eq!(names(&harness).len(), 8);
    click_tick(&mut harness, "Documents");
    click_tick(&mut harness, "Images");
    assert_eq!(tab(&harness).types, None, "the last tick gone");
    assert_eq!(names(&harness).len(), MIXED.len() + 1);
    assert_eq!(says(&harness, "File types").as_deref(), Some("All"));

    // The next time the menu opens every kind is folded.
    press(&mut harness, Key::Escape);
    press(&mut harness, Key::Escape);
    assert!(harness.query_by_label("Refresh now").is_none());
    open(&mut harness, Some("File types"));
    assert_eq!(rows(&harness), kinds);
}

/// The arrows go through the kinds: Right unfolds one and Left folds it
/// again before it leaves the submenu; Enter ticks.
#[test]
fn the_keyboard_unfolds_and_ticks_a_kind() {
    let dir = folder(&MIXED);
    let mut harness = harness(dir.path(), WINDOW);
    open(&mut harness, None);
    let on = |harness: &Harness<'_, RickUi>, rect: egui::Rect| {
        let id = harness.ctx.memory(egui::Memory::focused);
        id.and_then(|id| harness.ctx.read_response(id))
            .is_some_and(|focus| focus.rect.center().distance(rect.center()) < 1.0)
    };
    for _ in 0..12 {
        if on(&harness, entry(&harness, "File types").rect()) {
            break;
        }
        press(&mut harness, Key::ArrowDown);
    }
    press(&mut harness, Key::ArrowRight);
    assert!(on(&harness, tick(&harness, "Show all").rect()));
    press(&mut harness, Key::ArrowDown);
    press(&mut harness, Key::ArrowDown);
    assert!(on(&harness, tick(&harness, "Images").rect()));
    press(&mut harness, Key::ArrowRight);
    assert!(on(&harness, tick(&harness, "Images").rect()));
    press(&mut harness, Key::ArrowDown);
    assert!(on(&harness, tick(&harness, "PNG").rect()));
    press(&mut harness, Key::Enter);
    settle(&mut harness);
    assert_eq!(names(&harness), ["a.png", "b.png", "c.png"]);
    assert!(on(&harness, tick(&harness, "PNG").rect()), "it stays there");
    press(&mut harness, Key::ArrowUp);
    press(&mut harness, Key::ArrowLeft);
    assert!(rows(&harness).iter().all(|row| row != "PNG"), "folded");
    assert!(on(&harness, tick(&harness, "Images").rect()));
    press(&mut harness, Key::ArrowLeft);
    assert!(on(&harness, entry(&harness, "File types").rect()));
}

/// *Columns* ticks what the header's own menu does, without Name; it is
/// greyed in a view without columns, as *Group by* is.
#[test]
fn the_columns_are_chosen_from_the_menu() {
    let dir = folder(&["a.txt"]);
    let mut harness = harness(dir.path(), WINDOW);
    open(&mut harness, Some("Columns"));
    assert_eq!(
        rows(&harness),
        ["Size", "Type", "Modified", "Created", "Accessed"]
    );
    for (column, on) in [
        ("Size", Toggled::True),
        ("Type", Toggled::True),
        ("Modified", Toggled::True),
        ("Created", Toggled::False),
        ("Accessed", Toggled::False),
    ] {
        assert_eq!(state(&harness, column), Some(on), "{column}");
    }
    click_tick(&mut harness, "Type");
    click_tick(&mut harness, "Created");
    assert_eq!(state(&harness, "Type"), Some(Toggled::False));
    let shown = tab(&harness).columns_shown;
    assert_eq!(shown.get("type"), Some(&false));
    assert_eq!(shown.get("created"), Some(&true));
    press(&mut harness, Key::Escape);
    press(&mut harness, Key::Escape);

    let pane = harness.state().app().model().focused;
    harness.state_mut().app_mut().handle(
        app::Command::SetView {
            pane,
            mode: ViewMode::List,
        },
        &mut Vec::new(),
    );
    settle(&mut harness);
    open(&mut harness, None);
    for label in ["Group by", "Columns"] {
        assert!(entry(&harness, label).accesskit_node().is_disabled());
    }
    let at = entry(&harness, "Columns").rect().center();
    harness.event(egui::Event::PointerMoved(at));
    harness.run_steps(20);
    harness.get_by_label("The columns are chosen here in the Details view only");
}

/// *Group by* names the current choice, and a pick closes the menu.
#[test]
fn group_by_names_what_the_list_is_grouped_by() {
    let dir = folder(&["a.txt"]);
    let mut harness = harness(dir.path(), WINDOW);
    open(&mut harness, Some("Group by"));
    click_tick(&mut harness, "Date modified");
    assert_eq!(tab(&harness).group, Some(Column::Modified));
    assert!(harness.query_by_label("Refresh now").is_none(), "closed");
    open(&mut harness, None);
    assert_eq!(says(&harness, "Group by").as_deref(), Some("Date modified"));
}

/// With many types in the folder the submenu is taller than a low window:
/// it stays in it and scrolls.
#[test]
fn the_file_types_scroll_in_a_low_window() {
    let files: Vec<String> = (0..30).map(|i| format!("x.o{i}")).collect();
    let files: Vec<&str> = files.iter().map(String::as_str).collect();
    let dir = folder(&files);
    let mut harness = harness(dir.path(), egui::vec2(900.0, 420.0));
    open(&mut harness, Some("File types"));
    let caret = harness.get_by_label("Show the types of Other").rect();
    click_at(&mut harness, caret.center());
    let row = tick(&harness, "Other").rect();
    assert!(row.top() > 0.0 && row.bottom() < 420.0, "{row:?}");
    let last = tick(&harness, "O9").rect();
    assert!(last.top() > 420.0, "{last:?}");
    harness.event(egui::Event::PointerMoved(row.center()));
    harness.step();
    harness.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -4000.0),
        modifiers: Modifiers::NONE,
        phase: egui::TouchPhase::Move,
    });
    harness.run_steps(20);
    let last = tick(&harness, "O9").rect();
    assert!(last.bottom() < 420.0 - 7.0, "{last:?}");
}

/// After a click on a caret, the pointer still on it, the arrows go on from
/// its kind.
#[test]
fn the_arrows_go_on_from_a_kind_whose_caret_was_clicked() {
    let dir = folder(&MIXED);
    let mut harness = harness(dir.path(), WINDOW);
    open(&mut harness, Some("File types"));
    let caret = harness.get_by_label("Show the types of Images").rect();
    click_at(&mut harness, caret.center());
    press(&mut harness, Key::ArrowDown);
    let png = tick(&harness, "PNG").rect();
    let id = harness.ctx.memory(egui::Memory::focused);
    let focus = id
        .and_then(|id| harness.ctx.read_response(id))
        .unwrap_or_else(|| panic!("nothing has the focus"));
    assert!(focus.rect.center().distance(png.center()) < 1.0);
    press(&mut harness, Key::ArrowUp);
    press(&mut harness, Key::ArrowLeft);
    assert!(rows(&harness).iter().all(|row| row != "PNG"), "folded");
    harness.get_by_label("Show the types of Images");
}

/// A type is whatever stands after the last dot. A long one is cut before
/// the number of its entries, and in a window narrower than the widest menu
/// the card stays inside it.
#[test]
fn a_long_type_is_cut_before_its_number() {
    fn texts(shape: &egui::Shape, found: &mut Vec<(egui::Rect, bool, String)>) {
        match shape {
            egui::Shape::Text(text) => found.push((
                text.galley.rect.translate(text.pos.to_vec2()),
                text.galley.elided,
                text.galley.job.text.clone(),
            )),
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| texts(s, found)),
            _ => {}
        }
    }
    let long = "1. Introduction to the theory of everything and a little more";
    let kind = long[2..].to_uppercase();
    let dir = folder(&[long, "a.blend"]);
    for width in [1200.0, 370.0] {
        let mut harness = harness(dir.path(), egui::vec2(width, 700.0));
        open(&mut harness, Some("File types"));
        let caret = harness.get_by_label("Show the types of Other").rect();
        assert!(caret.left() > 0.0 && caret.right() < width, "{caret:?}");
        click_at(&mut harness, caret.center());
        let row = harness
            .get_all_by_role(Role::CheckBox)
            .find(|node| node.accesskit_node().label().as_ref() == Some(&kind))
            .map_or_else(|| panic!("no row {kind}"), |node| node.rect());
        assert!(row.left() > 0.0 && row.right() < width, "{row:?}");
        let mut found = Vec::new();
        for clipped in &harness.output().shapes {
            texts(&clipped.shape, &mut found);
        }
        found.retain(|(rect, ..)| row.contains(rect.center()));
        let label = found.iter().find(|(_, _, text)| *text == kind);
        let count = found.iter().find(|(_, _, text)| text == "1");
        let (Some((label, cut, _)), Some((count, ..))) = (label, count) else {
            panic!("{found:?}");
        };
        assert!(*cut && label.right() < count.left(), "{found:?}");
    }
}
