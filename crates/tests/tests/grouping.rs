//! Acceptance (specs/functions.md *Group by*): the details list under
//! collapsible headers, chosen in the view options and with *Clear
//! grouping*, with the keyboard, Shift and the selection rectangle going
//! from row to row and never to a header.

use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use model::{Column, SortDir, ViewMode};
use platform::{ConfigDir, Fake};
use tests::local;
use ui_egui::{EguiHost, RickUi};

fn harness(start: Option<&Path>, fake: &Arc<Fake>) -> Harness<'static, RickUi> {
    let host = Arc::new(EguiHost::new());
    let app = app::App::new(app::Config {
        platform: fake.clone(),
        ui: host.clone(),
        extensions: Vec::new(),
        config_dir: Some(fake.config_dir()),
        start: start.map(local),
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

fn command(harness: &mut Harness<'_, RickUi>, command: app::Command) {
    harness
        .state_mut()
        .app_mut()
        .handle(command, &mut Vec::new());
    settle(harness);
}

fn press(harness: &mut Harness<'_, RickUi>, modifiers: Modifiers, key: Key) {
    harness.key_press_modifiers(modifiers, key);
    settle(harness);
}

fn click(harness: &mut Harness<'_, RickUi>, label: &str) {
    harness.get_by_label(label).click();
    settle(harness);
}

fn tab<'a>(harness: &'a Harness<'_, RickUi>) -> &'a model::Tab {
    let model = harness.state().app().model();
    model
        .active_tab(model.focused)
        .map_or_else(|| panic!("no tab"), |(_, tab)| tab)
}

/// The selected names, in the order of the list.
fn selected(harness: &Harness<'_, RickUi>) -> Vec<String> {
    tab(harness).selected().map(|e| e.name.clone()).collect()
}

/// The labels among `wanted` that show, from top to bottom.
fn shown(harness: &Harness<'_, RickUi>, wanted: &[&str]) -> Vec<String> {
    let mut found: Vec<(f32, String)> = wanted
        .iter()
        .filter_map(|label| {
            let node = harness.query_by_label(label)?;
            Some((node.rect().top(), (*label).to_owned()))
        })
        .collect();
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    found.into_iter().map(|(_, label)| label).collect()
}

/// A folder and files of three types, one of them of last year.
fn tree() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    fs::create_dir(dir.path().join("attic")).unwrap_or_else(|e| panic!("{e}"));
    for (name, bytes) in [
        ("a.txt", 1),
        ("b.svg", 5),
        ("c.txt", 3),
        ("d.md", 2),
        ("e.txt", 2),
    ] {
        fs::write(dir.path().join(name), vec![b'x'; bytes]).unwrap_or_else(|e| panic!("{e}"));
    }
    let old = fs::File::options()
        .write(true)
        .open(dir.path().join("d.md"))
        .unwrap_or_else(|e| panic!("{e}"));
    old.set_modified(SystemTime::now() - Duration::from_hours(24 * 400))
        .unwrap_or_else(|e| panic!("{e}"));
    dir
}

const ALL: [&str; 10] = [
    "Folders, 1",
    "attic",
    "MD, 1",
    "d.md",
    "SVG, 1",
    "b.svg",
    "TXT, 3",
    "a.txt",
    "c.txt",
    "e.txt",
];

/// The view options group the list by type: a header over each type with
/// the number of its entries, the rows sorted inside. A click on a header
/// hides its rows and the next one brings them back; *Clear grouping*
/// ends it. The grouping comes back with the session.
#[test]
fn the_view_options_group_the_list_under_headers_that_collapse() {
    let dir = tree();
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = harness(Some(dir.path()), &fake);
    click(&mut harness, "View options");
    harness.get_by_label_contains("Group by").click();
    settle(&mut harness);
    harness
        .get_by_role_and_label(egui::accesskit::Role::CheckBox, "Type")
        .click();
    settle(&mut harness);
    assert_eq!(tab(&harness).group, Some(Column::Type));
    if harness.query_by_label("Show all").is_some() {
        press(&mut harness, Modifiers::NONE, Key::Escape);
    }
    assert_eq!(shown(&harness, &ALL), ALL);

    // Sorting goes on inside the groups.
    let pane = harness.state().app().model().focused;
    command(
        &mut harness,
        app::Command::Sort {
            pane,
            by: Column::Size,
            dir: SortDir::Descending,
        },
    );
    let txt = ["TXT, 3", "a.txt", "c.txt", "e.txt"];
    assert_eq!(shown(&harness, &txt), ["TXT, 3", "c.txt", "e.txt", "a.txt"]);

    click(&mut harness, "TXT, 3");
    assert_eq!(shown(&harness, &txt), ["TXT, 3"]);
    assert_eq!(shown(&harness, &ALL)[..7], ALL[..7], "the others stay");
    // All of them collapsed is not an empty folder.
    for header in ["Folders, 1", "MD, 1", "SVG, 1"] {
        click(&mut harness, header);
    }
    assert_eq!(
        shown(&harness, &ALL),
        ["Folders, 1", "MD, 1", "SVG, 1", "TXT, 3"]
    );
    click(&mut harness, "TXT, 3");
    assert_eq!(shown(&harness, &txt).len(), 4);

    harness
        .state_mut()
        .app_mut()
        .save_session()
        .unwrap_or_else(|e| panic!("{e}"));
    drop(harness);
    let mut harness = self::harness(None, &fake);
    assert_eq!(shown(&harness, &ALL).len(), ALL.len(), "after a restart");
    press(&mut harness, Modifiers::COMMAND | Modifiers::ALT, Key::G);
    assert_eq!(tab(&harness).group, None);
    assert!(harness.query_by_label("TXT, 3").is_none());
}

/// The arrows go into the *Group by* submenu and through its entries, and
/// Enter picks the one they are on.
#[test]
fn the_keyboard_picks_an_entry_of_the_group_by_submenu() {
    let dir = tree();
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = harness(Some(dir.path()), &fake);
    let focused = |harness: &Harness<'_, RickUi>, label: &str| {
        let id = harness.ctx.memory(egui::Memory::focused);
        id.and_then(|id| harness.ctx.read_response(id))
            .is_some_and(|focus| {
                harness
                    .query_all_by_label_contains(label)
                    .any(|node| node.rect().center().distance(focus.rect.center()) < 2.0)
            })
    };
    click(&mut harness, "View options");
    for _ in 0..20 {
        if focused(&harness, "Group by") {
            break;
        }
        press(&mut harness, Modifiers::NONE, Key::ArrowDown);
    }
    assert!(focused(&harness, "Group by"));
    press(&mut harness, Modifiers::NONE, Key::ArrowRight);
    assert!(focused(&harness, "None"));
    press(&mut harness, Modifiers::NONE, Key::ArrowDown);
    press(&mut harness, Modifiers::NONE, Key::ArrowDown);
    press(&mut harness, Modifiers::NONE, Key::Enter);
    assert_eq!(tab(&harness).group, Some(Column::Size));
}

/// By date: today's entries first, the old ones last, told by the user's
/// own days; in a view without headers the list is not grouped at all.
#[test]
fn grouping_by_date_tells_today_from_earlier_in_the_details_view_only() {
    let dir = tree();
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = harness(Some(dir.path()), &fake);
    let pane = harness.state().app().model().focused;
    command(
        &mut harness,
        app::Command::GroupBy {
            pane,
            by: Some(Column::Modified),
        },
    );
    let labels = ["Today, 5", "a.txt", "Earlier, 1", "d.md"];
    // Written a moment ago; a midnight in between makes it yesterday.
    if harness.query_by_label("Yesterday, 5").is_none() {
        assert_eq!(shown(&harness, &labels), labels);
    }
    for mode in [ViewMode::List, ViewMode::Tree] {
        command(&mut harness, app::Command::SetView { pane, mode });
        assert_eq!(shown(&harness, &labels), ["a.txt", "d.md"], "{mode:?}");
        assert_eq!(tab(&harness).row_count(), 6);
    }
}

/// Up, Down, Shift and Ctrl+A go from row to row: over a header, and over
/// a collapsed group as if it were not there.
#[test]
fn the_keyboard_and_shift_skip_headers_and_collapsed_groups() {
    let dir = tree();
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = harness(Some(dir.path()), &fake);
    let pane = harness.state().app().model().focused;
    command(
        &mut harness,
        app::Command::GroupBy {
            pane,
            by: Some(Column::Type),
        },
    );
    press(&mut harness, Modifiers::NONE, Key::Home);
    assert_eq!(selected(&harness), ["attic"]);
    press(&mut harness, Modifiers::NONE, Key::ArrowDown);
    assert_eq!(selected(&harness), ["d.md"]);
    press(&mut harness, Modifiers::SHIFT, Key::ArrowDown);
    press(&mut harness, Modifiers::SHIFT, Key::ArrowDown);
    assert_eq!(selected(&harness), ["d.md", "b.svg", "a.txt"]);

    click(&mut harness, "SVG, 1");
    assert_eq!(selected(&harness), ["d.md", "a.txt"], "as if filtered out");
    press(&mut harness, Modifiers::NONE, Key::Home);
    press(&mut harness, Modifiers::NONE, Key::ArrowDown);
    press(&mut harness, Modifiers::NONE, Key::ArrowDown);
    assert_eq!(selected(&harness), ["a.txt"]);
    press(&mut harness, Modifiers::COMMAND, Key::A);
    assert_eq!(
        selected(&harness),
        ["attic", "d.md", "a.txt", "c.txt", "e.txt"]
    );

    // A click and a Shift-click, the header between them left alone.
    press(&mut harness, Modifiers::NONE, Key::Escape);
    click(&mut harness, "d.md");
    harness
        .get_by_label("c.txt")
        .click_modifiers(Modifiers::SHIFT);
    settle(&mut harness);
    assert_eq!(selected(&harness), ["d.md", "a.txt", "c.txt"]);

    // The rectangle, from the empty space up over the last group's header.
    press(&mut harness, Modifiers::NONE, Key::Escape);
    let from = harness.get_by_label("e.txt").rect().left_bottom() + egui::vec2(20.0, 60.0);
    let to = harness.get_by_label("MD, 1").rect().center();
    harness.hover_at(from);
    harness.drag_at(from);
    harness.step();
    for part in [0.5, 1.0] {
        harness.hover_at(from + (to - from) * part);
        harness.step();
    }
    harness.drop_at(to);
    settle(&mut harness);
    assert_eq!(selected(&harness), ["d.md", "a.txt", "c.txt", "e.txt"]);
}
