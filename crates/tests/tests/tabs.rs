//! Acceptance of the commands on workspace tabs (specs/functions.md):
//! *Reopen closed tab* brings a tab back with its panes, their folders,
//! histories and views, where it was; *Duplicate tab* copies a tab beside
//! it or into a new window; *Close tabs to the left*, *to the right* and
//! *Close all tabs*; and the menu on a right-click of a tab, whose
//! commands are about that tab and not about the one that is shown.

use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use app::Command;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use model::{Column, SelectionChange, SortDir, SplitDir, ViewMode};
use platform::{ConfigDir, Fake};
use tests::local;
use ui_egui::{EguiHost, RickUi};

fn window(start: &Path) -> (Harness<'static, RickUi>, Arc<Fake>) {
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
        .with_size(egui::vec2(1400.0, 800.0))
        .build_eframe(move |cc| RickUi::new(app, host, &cc.egui_ctx));
    settle(&mut harness);
    (harness, fake)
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

fn model<'a>(harness: &'a Harness<'_, RickUi>) -> &'a model::Model {
    harness.state().app().model()
}

fn command(harness: &mut Harness<'_, RickUi>, command: Command) {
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

const MOD_SHIFT: Modifiers = Modifiers {
    shift: true,
    ..Modifiers::COMMAND
};

/// Folders `a` to `e`, two files in each.
fn folders() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    for name in ["a", "b", "c", "d", "e"] {
        let folder = dir.path().join(name);
        fs::create_dir(&folder).unwrap_or_else(|e| panic!("{e}"));
        for file in ["note.txt", "plan.txt", "table.csv"] {
            fs::write(folder.join(file), name).unwrap_or_else(|e| panic!("{e}"));
        }
    }
    dir
}

/// The folder names of the panes of a workspace, and which has the focus.
fn panes(harness: &Harness<'_, RickUi>, ws: &model::Workspace) -> String {
    let model = model(harness);
    let name = |pane: &model::PaneId| {
        let (_, tab) = model.active_tab(*pane).unwrap_or_else(|| panic!("no tab"));
        let name = tab.location.path.file_name().unwrap_or_default();
        let name = String::from_utf8_lossy(name).into_owned();
        if *pane == ws.focused {
            format!("[{name}]")
        } else {
            name
        }
    };
    let names: Vec<String> = ws.dock.panes().iter().map(name).collect();
    names.join(" ")
}

/// The tabs of the focused window: the panes of each, `*` before the shown
/// one.
fn tabs(harness: &Harness<'_, RickUi>) -> Vec<String> {
    let model = model(harness);
    let window = model
        .window(model.focused_window)
        .unwrap_or_else(|| panic!("no window"));
    let label = |ws: &model::Workspace| {
        let shown = if ws.id == window.active { "*" } else { "" };
        format!("{shown}{}", panes(harness, ws))
    };
    window.workspaces.iter().map(label).collect()
}

/// Opens one tab a name after the first, each in its folder.
fn open_tabs(harness: &mut Harness<'_, RickUi>, dir: &Path, names: &[&str]) {
    for name in names {
        command(harness, Command::NewTab(local(&dir.join(name))));
    }
}

/// Makes the shown tab one of two panes: `a`, and right of it `c`, come to
/// from `b`, by date, filtered, with one file selected, in the List view.
fn arrange(harness: &mut Harness<'_, RickUi>, dir: &Path) {
    let left = model(harness).focused;
    command(
        harness,
        Command::Split {
            pane: left,
            dir: SplitDir::Right,
        },
    );
    let pane = model(harness).focused;
    for name in ["b", "c"] {
        let to = local(&dir.join(name));
        command(harness, Command::Navigate { pane, to });
    }
    let mode = ViewMode::List;
    command(harness, Command::SetView { pane, mode });
    let (by, dir) = (Column::Modified, SortDir::Descending);
    command(harness, Command::Sort { pane, by, dir });
    let text = "txt".to_owned();
    command(harness, Command::Filter { pane, text });
    let id = model(harness)
        .active_tab(pane)
        .and_then(|(_, tab)| tab.rows().find(|e| e.name == "plan.txt").map(|e| e.id))
        .unwrap_or_else(|| panic!("no plan.txt"));
    let change = SelectionChange::Set(vec![id]);
    command(harness, Command::Select { pane, change });
}

/// Everything of [`arrange`] about the focused pane, and its shape.
fn arranged(harness: &Harness<'_, RickUi>) -> String {
    let model = model(harness);
    let (_, tab) = model
        .active_tab(model.focused)
        .unwrap_or_else(|| panic!("no tab"));
    let rows: Vec<&str> = tab.rows().map(|e| e.name.as_str()).collect();
    let selected: Vec<&str> = tab.selected().map(|e| e.name.as_str()).collect();
    format!(
        "{:?} {:?} {:?} {:?} {rows:?} {selected:?}",
        tab.view, tab.sort.by, tab.sort.dir, tab.filter
    )
}

const ARRANGED: &str = r#"List Modified Descending "txt" ["note.txt", "plan.txt"] ["plan.txt"]"#;

fn sorted(text: &str) -> String {
    // The two files are as old as each other; their order says nothing.
    text.replace(r#"["plan.txt", "note.txt"]"#, r#"["note.txt", "plan.txt"]"#)
}

#[test]
fn a_closed_tab_comes_back_with_its_layout_its_views_and_its_history() {
    let dir = folders();
    let (mut harness, _fake) = window(&dir.path().join("a"));
    open_tabs(&mut harness, dir.path(), &["d", "e"]);
    let first = model(&harness).workspaces(model(&harness).focused_window)[0].id;
    command(&mut harness, Command::ActivateWorkspace(first));
    arrange(&mut harness, dir.path());
    assert_eq!(sorted(&arranged(&harness)), ARRANGED);
    assert_eq!(tabs(&harness), ["*a [c]", "[d]", "[e]"]);

    press(&mut harness, Modifiers::COMMAND, Key::W);
    assert_eq!(tabs(&harness), ["*[d]", "[e]"]);
    press(&mut harness, MOD_SHIFT, Key::T);
    assert_eq!(tabs(&harness), ["*a [c]", "[d]", "[e]"], "where it was");
    assert_eq!(sorted(&arranged(&harness)), ARRANGED);

    // Back goes where it went before the tab was closed, and Forward.
    let pane = model(&harness).focused;
    command(&mut harness, Command::Back(pane));
    assert_eq!(tabs(&harness)[0], "*a [b]");
    command(&mut harness, Command::Forward(pane));
    assert_eq!(tabs(&harness)[0], "*a [c]");

    // One after the other, the last closed first; and then nothing is left.
    press(&mut harness, Modifiers::COMMAND, Key::W);
    press(&mut harness, Modifiers::COMMAND, Key::W);
    assert_eq!(tabs(&harness), ["*[e]"]);
    press(&mut harness, MOD_SHIFT, Key::T);
    assert_eq!(tabs(&harness), ["*[d]", "[e]"]);
    press(&mut harness, MOD_SHIFT, Key::T);
    press(&mut harness, MOD_SHIFT, Key::T);
    assert_eq!(tabs(&harness), ["*a [c]", "[d]", "[e]"]);
}

#[test]
fn a_tab_whose_folder_is_gone_comes_back_in_the_nearest_one() {
    let dir = folders();
    let (mut harness, _fake) = window(&dir.path().join("a"));
    open_tabs(&mut harness, dir.path(), &["b"]);
    press(&mut harness, Modifiers::COMMAND, Key::W);
    fs::remove_dir_all(dir.path().join("b")).unwrap_or_else(|e| panic!("{e}"));
    press(&mut harness, MOD_SHIFT, Key::T);
    let model = model(&harness);
    let (_, tab) = model
        .active_tab(model.focused)
        .unwrap_or_else(|| panic!("no tab"));
    assert_eq!(tab.location, local(dir.path()));
    assert!(tab.note.is_some(), "and says so");
}

#[test]
fn a_duplicate_is_the_whole_tab_beside_it() {
    let dir = folders();
    let (mut harness, _fake) = window(&dir.path().join("a"));
    open_tabs(&mut harness, dir.path(), &["d"]);
    let first = model(&harness).workspaces(model(&harness).focused_window)[0].id;
    command(&mut harness, Command::ActivateWorkspace(first));
    arrange(&mut harness, dir.path());

    press(&mut harness, MOD_SHIFT, Key::D);
    assert_eq!(tabs(&harness), ["a [c]", "*a [c]", "[d]"]);
    assert_eq!(sorted(&arranged(&harness)), ARRANGED);
    // The two are apart from here on.
    let pane = model(&harness).focused;
    let to = local(&dir.path().join("e"));
    command(&mut harness, Command::Navigate { pane, to });
    assert_eq!(tabs(&harness), ["a [c]", "*a [e]", "[d]"]);
}

#[test]
fn a_duplicate_can_go_to_a_new_window() {
    let dir = folders();
    let (mut harness, _fake) = window(&dir.path().join("a"));
    arrange(&mut harness, dir.path());
    let first = model(&harness).focused_window;
    let id = model(&harness).workspaces(first)[0].id;
    let new_window = true;
    command(&mut harness, Command::DuplicateWorkspace { id, new_window });
    assert_ne!(model(&harness).focused_window, first, "a window of its own");
    assert_eq!(tabs(&harness), ["*a [c]"]);
    assert_eq!(sorted(&arranged(&harness)), ARRANGED);
    assert_eq!(model(&harness).workspaces(first).len(), 1, "a copy");
}

/// Each window took the focus from the other in every frame, and the
/// preview of the selected file began again each time.
#[test]
fn two_windows_leave_each_other_the_focus() {
    let dir = folders();
    let (mut harness, _fake) = window(&dir.path().join("a"));
    arrange(&mut harness, dir.path());
    let first = model(&harness).focused_window;
    let id = model(&harness).workspaces(first)[0].id;
    let new_window = true;
    command(&mut harness, Command::DuplicateWorkspace { id, new_window });
    for frame in 0..20 {
        harness.step();
        assert!(!harness.state().app().is_busy(), "work in frame {frame}");
    }
}

/// The centre of the tab titled `title`.
fn tab_centre(harness: &Harness<'_, RickUi>, title: &str) -> egui::Pos2 {
    let row = harness
        .state()
        .tab_row()
        .unwrap_or_else(|| panic!("no tab row"));
    harness
        .query_all_by_label(title)
        .map(|n| n.rect())
        .find(|r| row.contains(r.center()))
        .unwrap_or_else(|| panic!("no tab {title}"))
        .center()
}

fn right_click(harness: &mut Harness<'_, RickUi>, at: egui::Pos2) {
    harness.hover_at(at);
    harness.step();
    for pressed in [true, false] {
        harness.event(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: Modifiers::NONE,
        });
        harness.step();
    }
    settle(harness);
}

/// Picks an entry of the menu of the tab titled `title`.
fn pick(harness: &mut Harness<'_, RickUi>, title: &str, entry: &str) {
    let at = tab_centre(harness, title);
    right_click(harness, at);
    harness.get_by_label(entry).click();
    settle(harness);
    assert!(harness.query_by_label(entry).is_none(), "the menu is gone");
}

#[test]
fn the_menu_of_a_tab_is_about_that_tab() {
    let dir = folders();
    let (mut harness, _fake) = window(&dir.path().join("a"));
    open_tabs(&mut harness, dir.path(), &["b", "c", "d", "e"]);
    assert_eq!(tabs(&harness), ["[a]", "[b]", "[c]", "[d]", "*[e]"]);

    // Only what has something to do; and opening it shows no other tab.
    let at = tab_centre(&harness, "a");
    right_click(&mut harness, at);
    assert_eq!(tabs(&harness), ["[a]", "[b]", "[c]", "[d]", "*[e]"]);
    for there in ["Duplicate tab", "Close tabs to the right", "Close all tabs"] {
        assert!(harness.query_by_label(there).is_some(), "{there}");
    }
    for absent in ["Close tabs to the left", "Reopen closed tab"] {
        assert!(harness.query_by_label(absent).is_none(), "{absent}");
    }
    press(&mut harness, Modifiers::NONE, Key::Escape);

    pick(&mut harness, "b", "Duplicate tab");
    assert_eq!(tabs(&harness), ["[a]", "[b]", "*[b]", "[c]", "[d]", "[e]"]);
    press(&mut harness, Modifiers::COMMAND, Key::W);
    pick(&mut harness, "b", "Close tabs to the left");
    assert_eq!(tabs(&harness).len(), 4);
    assert!(tabs(&harness)[0].ends_with("[b]"));
    pick(&mut harness, "d", "Close tabs to the right");
    assert_eq!(tabs(&harness).join(" ").replace('*', ""), "[b] [c] [d]");
    pick(&mut harness, "c", "Reopen closed tab");
    assert_eq!(tabs(&harness), ["[b]", "[c]", "[d]", "*[e]"]);
    pick(&mut harness, "c", "Close other tabs");
    assert_eq!(tabs(&harness), ["*[c]"]);
}

#[test]
fn the_keyboard_opens_the_menu_of_the_tab_it_is_on() {
    let dir = folders();
    let (mut harness, _fake) = window(&dir.path().join("a"));
    open_tabs(&mut harness, dir.path(), &["b"]);
    let row = harness
        .state()
        .tab_row()
        .unwrap_or_else(|| panic!("no tab row"));
    harness
        .query_all_by_label("a")
        .find(|n| row.contains(n.rect().center()))
        .unwrap_or_else(|| panic!("no tab a"))
        .focus();
    harness.step();
    press(&mut harness, Modifiers::SHIFT, Key::F10);
    assert!(harness.query_by_label("Close tabs to the right").is_some());
    press(&mut harness, Modifiers::NONE, Key::Enter);
    assert_eq!(tabs(&harness), ["[a]", "*[a]", "[b]"], "its first entry");
}

#[test]
fn closing_all_tabs_leaves_one_at_home() {
    let dir = folders();
    let (mut harness, _fake) = window(&dir.path().join("a"));
    open_tabs(&mut harness, dir.path(), &["b", "c"]);
    let window = model(&harness).focused_window;
    pick(&mut harness, "b", "Close all tabs");
    let home = harness.state().app().home().clone();
    let model = model(&harness);
    assert_eq!(model.focused_window, window);
    assert_eq!(model.workspaces(window).len(), 1);
    let location = model.active_tab(model.focused).map(|(_, t)| &t.location);
    assert_eq!(location, Some(&home));
    assert_eq!(model.closed.len(), 3, "each can be opened again");
}

#[test]
fn a_reopened_tab_leaves_the_preview_of_the_window_where_it_is() {
    let dir = folders();
    let (mut harness, _fake) = window(&dir.path().join("a"));
    open_tabs(&mut harness, dir.path(), &["b"]);
    let previews = |harness: &Harness<'_, RickUi>| {
        let model = model(harness);
        let row = model.workspaces(model.focused_window);
        let panes = row.iter().flat_map(|ws| ws.dock.panes());
        panes
            .filter_map(|pane| model.active_tab(pane))
            .filter(|(_, tab)| tab.kind == model::TabKind::Preview)
            .count()
    };
    let window = model(&harness).focused_window;
    let fraction = 0.7;
    let toggle = Command::TogglePreview { window, fraction };
    command(&mut harness, toggle.clone());
    assert_eq!(previews(&harness), 1, "the preview is open");
    let first = model(&harness).workspaces(window)[1].id;
    press(&mut harness, MOD_SHIFT, Key::D);
    assert_eq!(previews(&harness), 1, "a copy has none of its own");
    assert_eq!(tabs(&harness).len(), 3);

    // The tab with the preview is closed, and another gets one meanwhile.
    command(&mut harness, Command::CloseWorkspace(first));
    assert_eq!(previews(&harness), 0);
    command(&mut harness, toggle);
    press(&mut harness, MOD_SHIFT, Key::T);
    assert_eq!(tabs(&harness).len(), 3);
    assert_eq!(previews(&harness), 1);
}
