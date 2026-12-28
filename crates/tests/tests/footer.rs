//! Acceptance (issue 60, footer): the footer row is the toolbar's height
//! under the list; the hidden-files toggle, the folder and file counts in
//! words, the selection pill in the colours of the rows it counts, the
//! counts while a filter narrows the list, the filter that is an icon
//! until it is used, and Escape clearing it.

use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use model::{Density, SelectionChange};
use platform::{ConfigDir, Fake};
use tests::local;
use ui_egui::{EguiHost, RickUi};

fn harness(start: &Path, fake: &Arc<Fake>) -> Harness<'static, RickUi> {
    let host = Arc::new(EguiHost::new());
    let app = app::App::new(app::Config {
        platform: fake.clone(),
        ui: host.clone(),
        extensions: vec![Arc::new(ext_search_walk::WalkExtension::new())],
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

fn command(harness: &mut Harness<'_, RickUi>, command: app::Command) {
    harness
        .state_mut()
        .app_mut()
        .handle(command, &mut Vec::new());
    settle(harness);
}

/// Two folders, three files of 5, 6 and 7 bytes, and a hidden file.
fn tree() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    for name in ["alpha", "beta"] {
        fs::create_dir(dir.path().join(name)).unwrap_or_else(|e| panic!("{e}"));
    }
    for (name, bytes) in [("apple.txt", 5), ("banana.md", 6), ("cherry.rs", 7)] {
        fs::write(dir.path().join(name), vec![b'x'; bytes]).unwrap_or_else(|e| panic!("{e}"));
    }
    fs::write(dir.path().join(".hidden"), "x").unwrap_or_else(|e| panic!("{e}"));
    dir
}

fn entry_id(harness: &Harness<'_, RickUi>, name: &str) -> types::EntryId {
    let pane = harness.state().app().model().focused;
    harness
        .state()
        .app()
        .model()
        .active_tab(pane)
        .and_then(|(_, t)| t.rows().find(|e| e.name == name).map(|e| e.id))
        .unwrap_or_else(|| panic!("no entry {name}"))
}

/// The horizontal hairlines painted in the last frame within `band`, a
/// strip of the window: egui draws them as line segments.
pub(crate) fn hairlines_in(harness: &Harness<'_, RickUi>, band: egui::Rect) -> usize {
    fn walk(shape: &egui::Shape, band: egui::Rect, count: &mut usize) {
        match shape {
            egui::Shape::LineSegment { points, .. }
                if (points[0].y - points[1].y).abs() < 0.5
                    && band.y_range().contains(points[0].y)
                    && points[0].x.min(points[1].x) <= band.center().x
                    && points[0].x.max(points[1].x) >= band.center().x =>
            {
                *count += 1;
            }
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    walk(shape, band, count);
                }
            }
            _ => {}
        }
    }
    let mut count = 0;
    for clipped in &harness.output().shapes {
        walk(&clipped.shape, band, &mut count);
    }
    count
}

/// Issue 79 item 4: the footer is the Figma status bar's height (the
/// hairline, the 26 px field and the toolbar padding; QUESTIONS.md 254),
/// not the toolbar's, and one hairline, its own, separates it from the
/// list — egui's panel separator had drawn a second one.
#[test]
fn the_footer_is_the_status_bars_height_under_one_hairline_and_counts_the_folder() {
    let dir = tree();
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = harness(dir.path(), &fake);
    let pane = harness.state().app().model().focused;
    let tab = harness
        .state()
        .app()
        .model()
        .active_tab(pane)
        .map_or_else(|| panic!("no tab"), |(id, _)| id);
    // The row: as tall as the toolbar, below the last row of the list.
    let row = harness
        .state()
        .footer_row(tab)
        .unwrap_or_else(|| panic!("no footer"));
    let footer = ui_egui::footer_height(Density::Comfortable);
    assert!(
        (row.height() - footer).abs() < 0.5,
        "{} against {footer}",
        row.height()
    );
    let last = harness.get_by_label("cherry.rs").rect();
    assert!(row.top() >= last.bottom(), "under the list");
    // One hairline at the footer's top edge, and no other line near it.
    let edge = egui::Rect::from_x_y_ranges(row.x_range(), row.top() - 4.0..=row.top() + 4.0);
    assert_eq!(hairlines_in(&harness, edge), 1, "hairlines at {edge:?}");
    // The toggle is the field's height, not a tool button's.
    let toggle = harness.get_by_label("Show hidden files").rect();
    assert!(
        (toggle.height() - 26.0).abs() < 0.5,
        "toggle {toggle:?} is 26 px tall"
    );
    // The counts in words; no pill without a selection.
    harness.get_by_label("2 folders, 3 files \u{b7} 18 B");
    assert!(harness.query_by_label_contains("selected").is_none());
    // A selection brings the pill.
    let apple = entry_id(&harness, "apple.txt");
    command(
        &mut harness,
        app::Command::Select {
            pane,
            change: SelectionChange::Set(vec![apple]),
        },
    );
    harness.get_by_label("1 selected · 5 B");
    // The hidden-files toggle shows the dot-file and names its new state.
    harness.get_by_label("Show hidden files").click();
    harness.step();
    settle(&mut harness);
    assert!(
        harness
            .state()
            .app()
            .model()
            .active_tab(pane)
            .is_some_and(|(_, t)| t.show_hidden)
    );
    harness.get_by_label("Hide hidden files");
    harness.get_by_label("2 folders, 4 files \u{b7} 19 B");
    harness.get_by_label(".hidden");
}

#[test]
fn a_filter_narrows_the_counts_and_escape_clears_it() {
    let dir = tree();
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = harness(dir.path(), &fake);
    let pane = harness.state().app().model().focused;
    command(
        &mut harness,
        app::Command::Filter {
            pane,
            text: "an".to_owned(),
        },
    );
    harness.get_by_label("banana.md");
    assert!(harness.query_by_label("apple.txt").is_none());
    // Of the folders nothing is left, so nothing is said of them.
    harness.get_by_label("1 of 3 files \u{b7} 6 B");
    // With nothing left at all, of how many.
    command(
        &mut harness,
        app::Command::Filter {
            pane,
            text: "nothing like it".to_owned(),
        },
    );
    harness.get_by_label("0 of 2 folders, 0 of 3 files");
    // Escape clears the filter; the counts are whole again.
    harness.key_press(egui::Key::Escape);
    harness.step();
    settle(&mut harness);
    assert!(
        harness
            .state()
            .app()
            .model()
            .active_tab(pane)
            .is_some_and(|(_, t)| t.filter.is_empty())
    );
    harness.get_by_label("2 folders, 3 files \u{b7} 18 B");
    harness.get_by_label("apple.txt");
    // Ticking a type narrows the list as well.
    let markdown = harness
        .state()
        .app()
        .model()
        .active_tab(pane)
        .and_then(|(_, t)| t.rows().find(|e| e.name == "banana.md"))
        .map_or_default(ui_egui::format::type_text);
    let types = Some(std::collections::BTreeSet::from([markdown]));
    command(&mut harness, app::Command::TypeFilter { pane, types });
    harness.get_by_label("1 of 3 files \u{b7} 6 B");
}

/// A count of none is left out, and an empty folder says so.
#[test]
fn a_count_of_none_is_left_out_and_an_empty_folder_reads_empty() {
    let dir = tree();
    fs::create_dir(dir.path().join("alpha/inner")).unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = harness(&dir.path().join("alpha"), &fake);
    let pane = harness.state().app().model().focused;
    harness.get_by_label("1 folder");
    command(
        &mut harness,
        app::Command::Navigate {
            pane,
            to: local(&dir.path().join("alpha/inner")),
        },
    );
    harness.get_by_label("Empty");
}

fn tab_of(harness: &Harness<'_, RickUi>, pane: model::PaneId) -> model::TabId {
    harness
        .state()
        .app()
        .model()
        .active_tab(pane)
        .map_or_else(|| panic!("no tab"), |(id, _)| id)
}

/// The filter of the focused pane as it was last drawn.
fn filter(harness: &Harness<'_, RickUi>) -> egui::Rect {
    let tab = tab_of(harness, harness.state().app().model().focused);
    harness
        .state()
        .filter_rect(tab)
        .unwrap_or_else(|| panic!("no filter"))
}

fn click(harness: &mut Harness<'_, RickUi>, at: egui::Pos2) {
    harness.event(egui::Event::PointerMoved(at));
    harness.step();
    for pressed in [true, false] {
        harness.event(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::default(),
        });
        // Each in frames of its own, as a hand's click is.
        harness.step();
        harness.step();
    }
    settle(harness);
}

/// At rest the filter is an icon, in a wide pane too. A click or Ctrl+F
/// opens the field, a toggle inside it is used without folding it, and
/// empty and without the focus it is the icon again; with a filter in it
/// the field stays.
#[test]
fn the_filter_is_an_icon_until_it_is_used_and_folds_only_when_empty() {
    let dir = tree();
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = harness(dir.path(), &fake);
    let icon = filter(&harness);
    assert!((icon.width() - 26.0).abs() < 0.5, "an icon: {icon:?}");
    let is_field = |harness: &Harness<'_, RickUi>| (filter(harness).width() - 200.0).abs() < 0.5;
    // The tooltip has the shortcut.
    harness.event(egui::Event::PointerMoved(icon.center()));
    for _ in 0..20 {
        harness.step();
        std::thread::sleep(Duration::from_millis(50));
    }
    let hint = format!(
        "Filter ({})",
        harness
            .state()
            .keys()
            .text_for(ui_egui::keys::Intent::Filter)
            .unwrap_or_default()
    );
    assert!(harness.query_by_label(&hint).is_some(), "{hint}");

    // A click opens it, a click into the list folds it.
    click(&mut harness, icon.center());
    assert!(is_field(&harness), "{:?}", filter(&harness));
    let row = harness.get_by_label("apple.txt").rect().center();
    click(&mut harness, row);
    assert_eq!(filter(&harness), icon);

    // Ctrl+F opens it. The toggle in it, and the glass, leave it open.
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::F);
    settle(&mut harness);
    assert!(is_field(&harness));
    let field = filter(&harness);
    click(&mut harness, field.left_center() + egui::vec2(12.0, 0.0));
    assert!(is_field(&harness), "the glass");
    for on in [true, false] {
        let toggle = harness.get_by_label("Include subfolders").rect().center();
        click(&mut harness, toggle);
        let model = harness.state().app().model();
        let searched = model
            .active_tab(model.focused)
            .is_some_and(|(_, t)| t.subtree);
        assert_eq!(searched, on);
        assert!(is_field(&harness), "subfolders {on}");
    }
    // Come to with Tab, the toggle keeps the empty field open too.
    harness.key_press(egui::Key::Tab);
    settle(&mut harness);
    assert!(is_field(&harness), "the focus is on the toggle");
    assert!(harness.get_by_label("Include subfolders").is_focused());
    // Escape gives the empty field up.
    harness.key_press(egui::Key::Escape);
    settle(&mut harness);
    assert_eq!(filter(&harness), icon);

    // What is typed in the list opens it, and with a text it stays.
    harness.event(egui::Event::Text("an".to_owned()));
    settle(&mut harness);
    assert!(is_field(&harness));
    let row = harness.get_by_label("banana.md").rect().center();
    click(&mut harness, row);
    assert!(is_field(&harness), "a narrowed list shows why");
}

/// The pill has the colours of the rows it counts: blue in the focused
/// pane, grey in the other.
#[test]
fn the_selection_pill_is_blue_only_in_the_focused_pane() {
    let dir = tree();
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = harness(dir.path(), &fake);
    let scheme = ui_egui::theme::scheme_of(&harness.ctx);
    let first = harness.state().app().model().focused;
    let apple = entry_id(&harness, "apple.txt");
    command(
        &mut harness,
        app::Command::Select {
            pane: first,
            change: SelectionChange::Set(vec![apple]),
        },
    );
    let pill = |harness: &Harness<'_, RickUi>| {
        let at = harness.get_by_label("1 selected \u{b7} 5 B").rect();
        harness.output().shapes.iter().find_map(|c| match &c.shape {
            egui::Shape::Rect(r) if r.rect == at => Some(r.fill),
            _ => None,
        })
    };
    assert_eq!(pill(&harness), Some(scheme.bg_selected_soft));
    command(
        &mut harness,
        app::Command::Split {
            pane: first,
            dir: model::SplitDir::Right,
        },
    );
    assert_ne!(harness.state().app().model().focused, first);
    assert_eq!(pill(&harness), Some(scheme.bg_selected_inactive));
}

/// A folder's size is not known until it is asked for: the size the file
/// system gives the folder's own entry, 4 KiB on Linux, is no part of the
/// pill's sum, and sorting by size does not order folders by it.
#[test]
fn a_folders_own_entry_is_never_its_size() {
    let dir = tree();
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = harness(dir.path(), &fake);
    let pane = harness.state().app().model().focused;
    let select = |harness: &mut Harness<'_, RickUi>, names: &[&str]| {
        let ids = names.iter().map(|name| entry_id(harness, name)).collect();
        command(
            harness,
            app::Command::Select {
                pane,
                change: SelectionChange::Set(ids),
            },
        );
    };
    select(&mut harness, &["alpha"]);
    harness.get_by_label("1 selected");
    select(&mut harness, &["alpha", "apple.txt"]);
    harness.get_by_label("2 selected · 5 B");
    let model = harness.state().app().model();
    let (_, tab) = model.active_tab(pane).unwrap_or_else(|| panic!("no tab"));
    assert!(
        tab.rows()
            .filter(|e| e.kind == types::EntryKind::Dir)
            .all(|e| e.size.is_none()),
        "no folder has a size to sort by"
    );
}

/// *Calculate size* in a folder's menu: the Size column shows what is in
/// the folder, the pill sums it, and a file's menu does not offer it.
#[test]
fn calculate_size_in_the_menu_fills_the_size_column() {
    let dir = tree();
    fs::write(dir.path().join("alpha/deep.bin"), vec![0u8; 2048]).unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = harness(dir.path(), &fake);
    let pane = harness.state().app().model().focused;
    harness.get_by_label("apple.txt").click_secondary();
    settle(&mut harness);
    assert!(harness.query_by_label("Properties").is_some());
    assert!(harness.query_by_label("Calculate size").is_none());
    harness.key_press(egui::Key::Escape);
    settle(&mut harness);

    assert!(harness.query_by_label("2.0 KiB").is_none());
    harness.get_by_label("alpha").click_secondary();
    settle(&mut harness);
    harness.get_by_label("Calculate size").click();
    settle(&mut harness);
    harness.get_by_label("2.0 KiB");
    harness.get_by_label("1 selected · 2.0 KiB");
    let ids = ["alpha", "beta", "apple.txt"]
        .map(|name| entry_id(&harness, name))
        .to_vec();
    command(
        &mut harness,
        app::Command::Select {
            pane,
            change: SelectionChange::Set(ids),
        },
    );
    harness.get_by_label("3 selected · 2.0 KiB");
    // A refresh takes it away again.
    command(&mut harness, app::Command::Refresh(pane));
    assert!(harness.query_by_label("2.0 KiB").is_none());
}
