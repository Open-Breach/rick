//! Acceptance (0.2 milestone 2, the side panel rework): Places first, then
//! This Machine, Network and, with a cloud provider, Cloud; the drop rule;
//! places that persist their order, titles and icons; Favorites, Recent and
//! Trash as views in the active tab; utilisation, the overview and Eject;
//! live mount and unmount; open in new tab by middle click, Mod+click and
//! the context menu; the Tree section gone; the keyboard; the Trash view's
//! restore and empty; per-volume scheduling with the *Waiting* state; the
//! operations area under many jobs; and progress throttling over the 200k
//! fixture.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use egui_kittest::Harness;
use egui_kittest::kittest::{By, NodeT as _, Queryable as _};
use ext::{ActionId, Extension};
use model::{JobState, Section, SelectionChange};
use platform::{ConfigDir, Fake, Trash as _};
use tests::local;
use tests::mem::{MemExtension, MemProvider};
use types::{Location, ProviderId};
use ui_egui::{EguiHost, RickUi, icons};
use vfs_rick::Virtual;

/// A harness over `fake` whose settings live in `config`, with
/// `extensions` loaded besides the core.
fn harness_with(
    start: &Path,
    config: &Path,
    fake: Arc<Fake>,
    extensions: Vec<Arc<dyn Extension>>,
) -> Harness<'static, RickUi> {
    let host = Arc::new(EguiHost::new());
    // The Trash view is the trash plugin's (issue 20).
    let mut extensions = extensions;
    extensions.push(Arc::new(ext_vfs_trash::TrashExtension::new()));
    let app = app::App::new(app::Config {
        platform: fake,
        ui: host.clone(),
        extensions,
        config_dir: Some(config.to_path_buf()),
        start: Some(local(start)),
    });
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1400.0, 800.0))
        .with_step_dt(0.05)
        .build_eframe(move |cc| RickUi::new(app, host, &cc.egui_ctx));
    settle(&mut harness);
    harness
}

fn harness(start: &Path) -> (Harness<'static, RickUi>, Arc<Fake>) {
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let config = fake.config_dir();
    let harness = harness_with(start, &config, fake.clone(), Vec::new());
    (harness, fake)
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

/// Steps until `done`, within `limit`.
fn step_until(
    harness: &mut Harness<'_, RickUi>,
    limit: Duration,
    mut done: impl FnMut(&Harness<'_, RickUi>) -> bool,
) -> bool {
    let deadline = Instant::now() + limit;
    while Instant::now() < deadline {
        harness.step();
        if done(harness) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    done(harness)
}

fn command(harness: &mut Harness<'_, RickUi>, command: app::Command) {
    harness
        .state_mut()
        .app_mut()
        .handle(command, &mut Vec::new());
    harness.step();
}

fn pane(harness: &Harness<'_, RickUi>) -> model::PaneId {
    harness.state().app().model().focused
}

/// The focused pane's active tab.
fn tab(harness: &Harness<'_, RickUi>) -> model::Tab {
    let app = harness.state().app();
    app.model()
        .active_tab(app.model().focused)
        .map_or_else(|| panic!("no tab"), |(_, t)| t.clone())
}

/// The focused pane's location.
fn location(harness: &Harness<'_, RickUi>) -> Location {
    tab(harness).location
}

/// The focused pane's location as an OS path.
fn local_location(harness: &Harness<'_, RickUi>) -> PathBuf {
    platform::paths::to_path(&location(harness).path).unwrap_or_else(|e| panic!("{e}"))
}

/// The workspace tabs of the focused window: *Open in new tab* opens a
/// workspace (SPEC.md *Workspace tabs*).
fn tab_count(harness: &Harness<'_, RickUi>) -> usize {
    let model = harness.state().app().model();
    model.workspaces(model.focused_window).len()
}

fn row_names(harness: &Harness<'_, RickUi>) -> Vec<String> {
    tab(harness).rows().map(|e| e.name.clone()).collect()
}

fn pane_rect(harness: &Harness<'_, RickUi>) -> egui::Rect {
    let pane = pane(harness);
    harness
        .state()
        .pane_rects()
        .into_iter()
        .find(|(p, _)| *p == pane)
        .map_or_else(|| panic!("no pane rect"), |(_, r)| r)
}

/// The side panel rows whose label contains `text`, top to bottom: the
/// panel sits left of the focused pane.
/// The side panel widgets named `text`: those with exactly that name, or,
/// when there are none, those whose name starts with it (a drive card's
/// name carries its percentage, its eject button the drive's name after
/// *Eject*), or, failing that, those whose name contains it (a section's
/// title is also part of its caret's name).
fn panel_rects(harness: &Harness<'_, RickUi>, text: &str) -> Vec<egui::Rect> {
    let rect = pane_rect(harness);
    let in_panel = |r: &egui::Rect| r.center().x < rect.left();
    let mut rects: Vec<egui::Rect> = harness
        .query_all_by_label(text)
        .map(|n| n.rect())
        .filter(in_panel)
        .collect();
    if rects.is_empty() {
        rects = harness
            .query_all(
                By::new()
                    .label_contains(text)
                    .predicate(|n| n.label().is_some_and(|l| l.starts_with(text))),
            )
            .map(|n| n.rect())
            .filter(in_panel)
            .collect();
    }
    if rects.is_empty() {
        rects = harness
            .query_all_by_label_contains(text)
            .map(|n| n.rect())
            .filter(in_panel)
            .collect();
    }
    rects.sort_by(|a, b| a.top().total_cmp(&b.top()));
    rects
}

/// The centre of the one side panel row whose label contains `text`.
fn panel_row(harness: &Harness<'_, RickUi>, text: &str) -> egui::Pos2 {
    let rects = panel_rects(harness, text);
    assert_eq!(rects.len(), 1, "{text}: {rects:?}");
    rects[0].center()
}

fn click_at(harness: &mut Harness<'_, RickUi>, at: egui::Pos2, button: egui::PointerButton) {
    click_with(harness, at, button, egui::Modifiers::NONE);
}

/// Clicks the side panel row whose label contains `text`.
fn click_row(harness: &mut Harness<'_, RickUi>, text: &str, button: egui::PointerButton) {
    let at = panel_row(harness, text);
    click_at(harness, at, button);
}

/// Clicks the side panel row whose label contains `text` with `modifiers`.
fn click_row_with(
    harness: &mut Harness<'_, RickUi>,
    text: &str,
    button: egui::PointerButton,
    modifiers: egui::Modifiers,
) {
    let at = panel_row(harness, text);
    click_with(harness, at, button, modifiers);
}

fn click_with(
    harness: &mut Harness<'_, RickUi>,
    at: egui::Pos2,
    button: egui::PointerButton,
    modifiers: egui::Modifiers,
) {
    harness.event(egui::Event::PointerMoved(at));
    harness.event(egui::Event::ModifiersChanged(modifiers));
    harness.step();
    harness.event(egui::Event::PointerButton {
        pos: at,
        button,
        pressed: true,
        modifiers,
    });
    harness.step();
    harness.event(egui::Event::PointerButton {
        pos: at,
        button,
        pressed: false,
        modifiers,
    });
    harness.step();
    harness.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
    harness.step();
}

fn select(harness: &mut Harness<'_, RickUi>, name: &str) {
    let pane = pane(harness);
    let id = tab(harness).rows().find(|e| e.name == name).map_or_else(
        || panic!("no row {name} in {:?}", row_names(harness)),
        |e| e.id,
    );
    command(
        harness,
        app::Command::Select {
            pane,
            change: SelectionChange::Set(vec![id]),
        },
    );
}

fn run(harness: &mut Harness<'_, RickUi>, action: &'static str) {
    let pane = pane(harness);
    harness
        .state_mut()
        .queue(ui_egui::Intent::Action(ActionId(action)), pane);
    harness.step();
    harness.step();
}

/// Waits until the session file contains `needle`.
fn session_contains(harness: &mut Harness<'_, RickUi>, needle: &str) -> String {
    let path = harness.state().app().session_path().to_path_buf();
    wait_for(harness, &path, needle)
}

fn wait_for(harness: &mut Harness<'_, RickUi>, path: &Path, needle: &str) -> String {
    wait_until(harness, path, &format!("contain {needle:?}"), |text| {
        text.contains(needle)
    })
}

/// Steps until the file at `path` satisfies `done`, within ten seconds,
/// and returns its text. The application writes its files from a
/// background task that keeps only the latest value, so a test that made
/// several changes waits for the last one's mark, not the first's.
fn wait_until(
    harness: &mut Harness<'_, RickUi>,
    path: &Path,
    what: &str,
    done: impl Fn(&str) -> bool,
) -> String {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let text = fs::read_to_string(path).unwrap_or_default();
        if done(&text) {
            return text;
        }
        assert!(
            Instant::now() < deadline,
            "{} never came to {what}:\n{text}",
            path.display()
        );
        harness.step();
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A folder with three files and a `sub` folder.
fn tree() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    for name in ["a.txt", "b.txt", "c.txt"] {
        fs::write(dir.path().join(name), name).unwrap_or_else(|e| panic!("{e}"));
    }
    fs::create_dir_all(dir.path().join("sub/deeper")).unwrap_or_else(|e| panic!("{e}"));
    fs::write(dir.path().join("sub/inner.txt"), "inner").unwrap_or_else(|e| panic!("{e}"));
    dir
}

fn volume(name: &str, mount: &Path, kind: platform::VolumeKind) -> platform::Volume {
    platform::Volume {
        name: name.into(),
        mount_point: mount.to_path_buf(),
        kind,
        fs_type: "ext4".into(),
        device: None,
        total: Some(100 << 20),
        free: Some(40 << 20),
        read_only: false,
        system: false,
    }
}

/// A stand-in cloud provider: `s3` with two buckets.
fn cloud() -> (Arc<MemProvider>, Arc<dyn Extension>) {
    let s3 = Arc::new(MemProvider::new(
        ProviderId("s3"),
        Duration::from_millis(400),
    ));
    s3.dir("/bucket-a");
    s3.dir("/bucket-b");
    s3.file("/bucket-a/report.pdf", b"pdf");
    let ext: Arc<dyn Extension> =
        Arc::new(MemExtension::new(Arc::clone(&s3)).in_section(ext::ConnectionSection::Cloud));
    (s3, ext)
}

#[test]
fn the_panel_shows_places_then_the_sections_and_cloud_only_with_a_cloud_provider() {
    let dir = tree();
    let (harness, _fake) = harness(dir.path());
    // Places, in the spec's order as far as the fake has the folders.
    let places: Vec<String> = harness
        .state()
        .app()
        .model()
        .places
        .rows()
        .iter()
        .map(|p| p.title.clone())
        .collect();
    assert_eq!(
        places,
        [
            "Home",
            "Documents",
            "Pictures",
            "Downloads",
            "Favorites",
            "Recent",
            "Trash"
        ]
    );
    for title in &places {
        assert_eq!(panel_rects(&harness, title).len(), 1, "{title}");
    }
    // Then This Machine and *Connect…*; Network and Cloud are absent with
    // nothing in them, and so are 0.1's Pinned and Tree.
    assert_eq!(
        ui_egui::side_panel::sections_shown(harness.state().app()),
        [Section::Machine]
    );
    let machine = panel_row(&harness, "This machine");
    let connect = panel_row(&harness, "Connect…");
    for gone in ["Network", "Cloud", "Pinned", "Tree"] {
        assert!(panel_rects(&harness, gone).is_empty(), "{gone} is gone");
    }
    let last_place = panel_row(&harness, "Trash");
    assert!(
        last_place.y < machine.y && machine.y < connect.y,
        "top to bottom"
    );
    assert!(
        harness
            .query_by_label_contains("Coming in a later")
            .is_none(),
        "nothing is announced"
    );

    // With a cloud provider mounted the Cloud section shows its rows, over
    // *Connect…*.
    let (_s3, ext) = cloud();
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = harness_with(dir.path(), &fake.config_dir(), fake, vec![ext]);
    assert!(step_until(&mut harness, Duration::from_secs(5), |h| {
        h.state().app().model().cloud.len() == 2
    }));
    assert_eq!(
        ui_egui::side_panel::sections_shown(harness.state().app()),
        [Section::Machine, Section::Cloud]
    );
    let cloud_header = panel_row(&harness, "Cloud");
    assert!(cloud_header.y < panel_row(&harness, "Connect…").y);
    let bucket = panel_row(&harness, "bucket-a");
    click_at(&mut harness, bucket, egui::PointerButton::Primary);
    settle(&mut harness);
    assert_eq!(
        location(&harness),
        Location::new(ProviderId("s3"), "/bucket-a")
    );
    assert_eq!(row_names(&harness), ["report.pdf"]);
    // The header opens the Cloud overview, which lists the same rows.
    click_at(&mut harness, cloud_header, egui::PointerButton::Primary);
    settle(&mut harness);
    assert_eq!(location(&harness), Virtual::Cloud.location());
    assert_eq!(row_names(&harness), ["bucket-a", "bucket-b"]);
}

#[test]
fn mod_b_hides_and_shows_the_panel() {
    let dir = tree();
    let (mut harness, _fake) = harness(dir.path());
    panel_row(&harness, "This machine");
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::B);
    harness.step();
    harness.step();
    assert!(harness.query_by_label("This machine").is_none(), "hidden");
    session_contains(&mut harness, "visible = false");
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::B);
    harness.step();
    harness.step();
    panel_row(&harness, "This machine");
    session_contains(&mut harness, "visible = true");
}

#[test]
fn places_open_in_the_pane_and_the_views_are_never_listed_inline() {
    let dir = tree();
    let (mut harness, fake) = harness(dir.path());
    // A folder place.
    click_row(&mut harness, "Documents", egui::PointerButton::Primary);
    settle(&mut harness);
    assert_eq!(local_location(&harness), fake.home_dir().join("Documents"));
    assert_eq!(tab_count(&harness), 1, "the active tab moved");

    // Favorites: a view in the tab; the panel lists none of the pins.
    command(
        &mut harness,
        app::Command::Pin {
            items: vec![local(&dir.path().join("sub"))],
            at: None,
        },
    );
    click_row(&mut harness, "Favorites", egui::PointerButton::Primary);
    settle(&mut harness);
    assert_eq!(location(&harness), Virtual::Favorites.location());
    assert_eq!(row_names(&harness), ["sub"]);
    assert!(
        panel_rects(&harness, "sub").is_empty(),
        "the panel never lists the pins"
    );
    assert!(
        harness.query_all_by_label_contains("Favorites").count() >= 2,
        "the row and the tab's title"
    );

    // Recent: the system's list, newest first.
    fake.set_recent(vec![
        platform::RecentItem {
            path: dir.path().join("a.txt"),
            used_at: std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(10),
        },
        platform::RecentItem {
            path: dir.path().join("c.txt"),
            used_at: std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(20),
        },
    ]);
    click_row(&mut harness, "Recent", egui::PointerButton::Primary);
    settle(&mut harness);
    assert_eq!(location(&harness), Virtual::Recent.location());
    assert_eq!(row_names(&harness), ["c.txt", "a.txt"]);
    assert_eq!(panel_rects(&harness, "c.txt"), Vec::<egui::Rect>::new());

    // Trash: the view, empty.
    click_row(&mut harness, "Trash", egui::PointerButton::Primary);
    settle(&mut harness);
    assert_eq!(location(&harness), Virtual::Trash.location());
    assert_eq!(row_names(&harness), Vec::<String>::new());
    // Back and forward work across views like folders.
    let focused = pane(&harness);
    command(&mut harness, app::Command::Back(focused));
    settle(&mut harness);
    assert_eq!(location(&harness), Virtual::Recent.location());
}

#[test]
fn middle_click_mod_click_and_the_context_menu_open_a_row_in_a_new_tab() {
    let dir = tree();
    let (mut harness, fake) = harness(dir.path());
    assert_eq!(tab_count(&harness), 1);
    click_row(&mut harness, "Documents", egui::PointerButton::Middle);
    settle(&mut harness);
    assert_eq!(tab_count(&harness), 2, "a middle click opened a tab");
    assert_eq!(local_location(&harness), fake.home_dir().join("Documents"));

    click_row_with(
        &mut harness,
        "Downloads",
        egui::PointerButton::Primary,
        egui::Modifiers::COMMAND,
    );
    settle(&mut harness);
    assert_eq!(tab_count(&harness), 3, "Mod+click opened a tab");
    assert_eq!(local_location(&harness), fake.home_dir().join("Downloads"));

    click_row(&mut harness, "This machine", egui::PointerButton::Secondary);
    harness.get_by_label("Open in new tab").click();
    harness.step();
    settle(&mut harness);
    assert_eq!(tab_count(&harness), 4, "the context menu opened a tab");
    assert_eq!(location(&harness), Virtual::Machine.location());
}

#[test]
fn places_can_be_reordered_removed_and_edited_and_survive_a_restart() {
    let dir = tree();
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let config = fake.config_dir();
    let titles = |harness: &Harness<'_, RickUi>| -> Vec<String> {
        harness
            .state()
            .app()
            .model()
            .places
            .rows()
            .iter()
            .map(|p| p.title.clone())
            .collect()
    };
    {
        let mut harness = harness_with(dir.path(), &config, fake.clone(), Vec::new());
        // Remove Pictures from its context menu.
        click_row(&mut harness, "Pictures", egui::PointerButton::Secondary);
        harness.get_by_label("Remove").click();
        harness.step();
        harness.step();
        // The rows below it slide up.
        slid(&mut harness);
        assert!(!titles(&harness).iter().any(|t| t == "Pictures"));
        assert_eq!(panel_rects(&harness, "Pictures"), Vec::<egui::Rect>::new());

        // Edit Downloads: a new title and the star icon.
        click_row(&mut harness, "Downloads", egui::PointerButton::Secondary);
        harness.get_by_label_contains("Edit…").click();
        harness.step();
        harness.step();
        harness.get_by_label("Title");
        // The dialogue's text field has the focus; replace the text.
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        harness.event(egui::Event::Text("Inbox".to_owned()));
        harness.step();
        harness.get_by_label(icons::STAR).click();
        harness.step();
        harness.get_by_label("OK").click();
        harness.step();
        harness.step();
        let rows = harness.state().app().model().places.rows().to_vec();
        let inbox = rows
            .iter()
            .find(|p| p.title == "Inbox")
            .unwrap_or_else(|| panic!("edited: {rows:?}"));
        assert_eq!(inbox.icon, "STAR");
        assert_eq!(inbox.location, local(&fake.home_dir().join("Downloads")));
        panel_row(&harness, "Inbox");

        // Reorder by dragging Trash above Home.
        let from = panel_row(&harness, "Trash");
        let home = panel_row(&harness, "Home");
        let to = egui::pos2(home.x, home.y - 6.0);
        harness.event(egui::Event::PointerMoved(from));
        harness.step();
        harness.event(egui::Event::PointerButton {
            pos: from,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        });
        harness.step();
        for i in 1..=6u8 {
            let t = f32::from(i) / 6.0;
            harness.event(egui::Event::PointerMoved(from + (to - from) * t));
            harness.step();
        }
        harness.event(egui::Event::PointerButton {
            pos: to,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        });
        harness.step();
        harness.step();
        assert_eq!(
            titles(&harness),
            ["Trash", "Home", "Documents", "Inbox", "Favorites", "Recent"]
        );
        let file = config.join(app::PLACES_FILE);
        // The reorder was the last change, so its order marks the final file.
        let text = wait_until(&mut harness, &file, "Trash before Home", |text| {
            text.contains("Inbox") && text.find("Trash") < text.find("Home")
        });
        assert!(text.contains("icon = \"STAR\""), "{text}");
        assert!(!text.contains("Pictures"), "{text}");
    }
    // A fresh start from the same config has the edited list.
    let harness = harness_with(dir.path(), &config, fake, Vec::new());
    assert_eq!(
        titles(&harness),
        ["Trash", "Home", "Documents", "Inbox", "Favorites", "Recent"]
    );
    panel_row(&harness, "Inbox");
    assert_eq!(panel_rects(&harness, "Pictures"), Vec::<egui::Rect>::new());
}

#[test]
fn this_machine_shows_utilisation_the_header_opens_the_overview_and_eject_works() {
    let dir = tree();
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let stick = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    fs::write(stick.path().join("on-the-stick.txt"), "x").unwrap_or_else(|e| panic!("{e}"));
    fake.add_volume(volume("data", dir.path(), platform::VolumeKind::Fixed));
    let mut removable = volume("STICK", stick.path(), platform::VolumeKind::Removable);
    removable.fs_type = "vfat".into();
    removable.total = Some(16 << 30);
    removable.free = Some(4 << 30);
    fake.add_volume(removable);
    let mut harness = harness_with(dir.path(), &fake.config_dir(), fake.clone(), Vec::new());
    assert!(step_until(&mut harness, Duration::from_secs(5), |h| {
        h.state().app().model().volumes.len() == 2
    }));
    // Each row: the name and the utilisation (60 of 100 MiB used, 12 of 16
    // GiB).
    panel_row(&harness, "data");
    harness.get_by_label_contains("60%");
    harness.get_by_label_contains("75%");
    // A row opens the drive's root.
    click_row(&mut harness, "STICK", egui::PointerButton::Primary);
    settle(&mut harness);
    assert_eq!(local_location(&harness), stick.path());
    harness.get_by_label("on-the-stick.txt");

    // The header opens the overview with the full table.
    click_row(&mut harness, "This machine", egui::PointerButton::Primary);
    settle(&mut harness);
    assert_eq!(location(&harness), Virtual::Machine.location());
    for head in [
        "Mount point",
        "File system",
        "Total",
        "Used",
        "Free",
        "Utilisation",
        "Removable",
    ] {
        harness.get_by_label(head);
    }
    harness.get_by_label("vfat");
    harness.get_by_label("16.0 GiB");
    harness.get_by_label("12.0 GiB");
    harness.get_by_label("4.0 GiB");
    assert_eq!(row_names(&harness), ["data", "STICK"]);

    // Eject from the overview: the platform ejects and the list follows.
    // (The card's own eject button is item 7's; this is the table's.)
    let table = pane_rect(&harness);
    let eject = harness
        .query_all_by_label_contains("Eject")
        .map(|n| n.rect())
        .find(|r| table.contains(r.center()))
        .map_or_else(|| panic!("no Eject in the table"), |r| r.center());
    click_at(&mut harness, eject, egui::PointerButton::Primary);
    assert!(step_until(&mut harness, Duration::from_secs(5), |h| {
        h.state().app().model().volumes.len() == 1
    }));
    assert_eq!(fake.ejected(), [stick.path().to_path_buf()]);
    // The overview lists again without the stick.
    assert!(step_until(&mut harness, Duration::from_secs(5), |h| {
        row_names(h) == ["data"]
    }));
    // No Eject button in the table (the job's row in the operations area
    // still says Eject STICK for a few seconds).
    let table = pane_rect(&harness);
    assert!(
        harness
            .query_all_by_label_contains("Eject")
            .all(|n| !table.contains(n.rect().center())),
        "the fixed disk has none"
    );
    // The row is gone from the panel (once the job's row, which names the
    // stick too, is dismissed).
    let ejects: Vec<types::JobId> = harness.state().app().model().jobs.keys().copied().collect();
    for id in ejects {
        command(&mut harness, app::Command::DismissJob(id));
    }
    assert_eq!(panel_rects(&harness, "STICK"), Vec::<egui::Rect>::new());

    // Eject from the row's context menu too.
    fake.add_volume(volume(
        "STICK",
        stick.path(),
        platform::VolumeKind::Removable,
    ));
    command(&mut harness, app::Command::RefreshVolumes);
    assert!(step_until(&mut harness, Duration::from_secs(5), |h| {
        h.state().app().model().volumes.len() == 2
    }));
    click_row(&mut harness, "STICK", egui::PointerButton::Secondary);
    // The menu's Eject, by its name: the card's button is *Eject STICK*
    // and the table's has its glyph. The menu is a card 260 px wide, which
    // reaches over the table, so its place does not tell it apart.
    let item = harness.get_by_label("Eject").rect().center();
    click_at(&mut harness, item, egui::PointerButton::Primary);
    assert!(step_until(&mut harness, Duration::from_secs(5), |_| {
        fake.ejected().len() == 2
    }));
}

/// Issue 367, the redesign of issue 359: the side panel lists drives and
/// nothing else, always. The system volumes — the subvolumes of the
/// system disk, the mount of a running `AppImage` — are rows of the This
/// Machine overview only while its tab shows hidden files, the toggle of
/// the footer. No setting brings them back: *Show system volumes* is gone
/// from the menus, and the key of a `rick.toml` that still has it is read
/// and ignored.
#[test]
fn system_volumes_follow_hidden_files_in_the_overview_and_are_never_in_the_panel() {
    let dir = tree();
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let stick = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let mounts = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    fake.add_volume(volume("System", dir.path(), platform::VolumeKind::Fixed));
    fake.add_volume(volume(
        "STICK",
        stick.path(),
        platform::VolumeKind::Removable,
    ));
    // As the platform lists them: the system volumes after the drives.
    for name in ["home", "pkg", ".mount_t3-codgOBDJn"] {
        let mount = mounts.path().join(name);
        fs::create_dir(&mount).unwrap_or_else(|e| panic!("{e}"));
        let mut system = volume(name, &mount, platform::VolumeKind::Fixed);
        system.system = true;
        fake.add_volume(system);
    }
    // A configuration of 0.6.2's first round, with the setting on.
    let config = fake.config_dir();
    fs::create_dir_all(&config).unwrap_or_else(|e| panic!("{e}"));
    fs::write(
        config.join("rick.toml"),
        "show_system_volumes = true\nfolders_first = false\n",
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let mut harness = harness_with(dir.path(), &config, fake.clone(), Vec::new());
    assert!(step_until(&mut harness, Duration::from_secs(5), |h| {
        h.state().app().model().volumes.len() == 5
    }));
    assert!(
        !harness.state().app().model().settings.folders_first,
        "the file is read, the old key ignored"
    );
    let hidden = ["home", "pkg", ".mount_t3-codgOBDJn"];
    let in_panel = |harness: &Harness<'_, RickUi>| -> Vec<&str> {
        hidden
            .into_iter()
            .filter(|name| !panel_rects(harness, name).is_empty())
            .collect()
    };

    // Hidden files off: one card per drive, and the overview shows the
    // same as the panel.
    panel_row(&harness, "System");
    panel_row(&harness, "STICK");
    assert_eq!(in_panel(&harness), Vec::<&str>::new());
    click_row(&mut harness, "This machine", egui::PointerButton::Primary);
    settle(&mut harness);
    assert_eq!(row_names(&harness), ["STICK", "System"]);

    // The footer's toggle shows the system volumes in the overview, at
    // once; the panel keeps to the drives.
    harness.get_by_label("Show hidden files").click();
    harness.step();
    assert!(step_until(&mut harness, Duration::from_secs(5), |h| {
        row_names(h).len() == 5
    }));
    assert_eq!(
        row_names(&harness),
        [".mount_t3-codgOBDJn", "home", "pkg", "STICK", "System"]
    );
    assert_eq!(in_panel(&harness), Vec::<&str>::new());
    panel_row(&harness, "System");
    panel_row(&harness, "STICK");

    // No menu of the panel has the switch any more.
    click_row(&mut harness, "This machine", egui::PointerButton::Secondary);
    card_entries(&harness, &["Open in new tab"]);
    assert!(harness.query_by_label("Show system volumes").is_none());
    close_menu(&mut harness);
    click_row(&mut harness, "STICK", egui::PointerButton::Secondary);
    card_entries(&harness, &["Open in new tab", "Properties"]);
    assert!(harness.query_by_label("Show system volumes").is_none());
    close_menu(&mut harness);

    // Hidden files off again: the overview is back to the drives.
    harness.get_by_label("Hide hidden files").click();
    harness.step();
    assert!(step_until(&mut harness, Duration::from_secs(5), |h| {
        row_names(h) == ["STICK", "System"]
    }));
    assert_eq!(in_panel(&harness), Vec::<&str>::new());
}

#[test]
fn a_mounted_volume_appears_and_an_unmounted_one_goes_without_a_refresh() {
    let dir = tree();
    let (mut harness, fake) = harness(dir.path());
    assert_eq!(panel_rects(&harness, "USB"), Vec::<egui::Rect>::new());
    assert_eq!(
        panel_rects(&harness, "Network"),
        Vec::<egui::Rect>::new(),
        "no share, no section"
    );
    let mount = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    fake.add_volume(volume("USB", mount.path(), platform::VolumeKind::Removable));
    let share = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    fake.add_volume(volume("nas", share.path(), platform::VolumeKind::Network));
    // No command, no refresh: the poll picks both up.
    assert!(
        step_until(&mut harness, Duration::from_secs(6), |h| {
            !panel_rects(h, "USB").is_empty() && !panel_rects(h, "nas").is_empty()
        }),
        "the mount shows up by itself"
    );
    let usb = panel_row(&harness, "USB");
    let nas = panel_row(&harness, "nas");
    assert!(
        usb.y < panel_row(&harness, "Network").y,
        "USB under This Machine"
    );
    assert!(
        nas.y > panel_row(&harness, "Network").y,
        "nas under Network"
    );
    fake.remove_volume(mount.path());
    assert!(
        step_until(&mut harness, Duration::from_secs(6), |h| {
            panel_rects(h, "USB").is_empty()
        }),
        "the unmount shows up by itself"
    );
    panel_row(&harness, "nas");
}

#[test]
fn sections_fold_with_the_chevron_and_the_fold_survives_a_restart() {
    let dir = tree();
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let config = fake.config_dir();
    let share = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let nas = || volume("nas", share.path(), platform::VolumeKind::Network);
    fake.add_volume(nas());
    {
        let mut harness = harness_with(dir.path(), &config, fake.clone(), Vec::new());
        assert!(step_until(&mut harness, Duration::from_secs(5), |h| {
            !panel_rects(h, "nas").is_empty()
        }));
        // The caret stands at the right end of the header.
        let header = panel_rects(&harness, "Network")[0];
        let caret = panel_rects(&harness, "Fold Network")[0];
        assert!(caret.left() >= header.right() - 1.0, "{caret:?} {header:?}");
        assert!((caret.center().y - header.center().y).abs() < 1.0);
        click_at(&mut harness, caret.center(), egui::PointerButton::Primary);
        harness.step();
        assert!(panel_rects(&harness, "nas").is_empty(), "Network folded");
        assert_eq!(
            location(&harness),
            local(dir.path()),
            "the chevron did not navigate"
        );
        let window = harness.state().app().model().focused_window;
        assert!(
            ui_egui::side_panel::folded(harness.state().app(), window).contains(&Section::Network)
        );
        session_contains(&mut harness, "folded = [\"network\"]");
    }
    let mut harness = harness_with(dir.path(), &config, fake.clone(), Vec::new());
    let folded = |h: &Harness<'_, RickUi>| {
        panel_rects(h, "nas").is_empty() && !panel_rects(h, "Unfold Network").is_empty()
    };
    assert!(
        step_until(&mut harness, Duration::from_secs(5), folded),
        "still folded"
    );
    // It goes with its last row, header and all, and comes back folded.
    fake.remove_volume(share.path());
    assert!(step_until(&mut harness, Duration::from_secs(6), |h| {
        panel_rects(h, "Network").is_empty()
    }));
    fake.add_volume(nas());
    assert!(step_until(&mut harness, Duration::from_secs(6), folded));
}

#[test]
fn with_the_panel_focused_up_down_enter_and_mod_enter_navigate() {
    let dir = tree();
    let (mut harness, fake) = harness(dir.path());
    click_row(&mut harness, "Home", egui::PointerButton::Primary);
    settle(&mut harness);
    assert_eq!(local_location(&harness), fake.home_dir());
    assert!(harness.state().side_panel_focused());
    harness.key_press(egui::Key::ArrowDown);
    harness.step();
    assert_eq!(
        harness.state().side_panel_location(),
        Some(local(&fake.home_dir().join("Documents")))
    );
    harness.key_press(egui::Key::Enter);
    harness.step();
    settle(&mut harness);
    assert_eq!(local_location(&harness), fake.home_dir().join("Documents"));
    assert_eq!(tab_count(&harness), 1);
    harness.key_press(egui::Key::ArrowDown);
    harness.step();
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Enter);
    harness.step();
    settle(&mut harness);
    assert_eq!(tab_count(&harness), 2, "Mod+Enter opened a tab");
    assert_eq!(local_location(&harness), fake.home_dir().join("Pictures"));
    harness.key_press(egui::Key::ArrowUp);
    harness.key_press(egui::Key::ArrowUp);
    harness.step();
    assert_eq!(
        harness.state().side_panel_location(),
        Some(local(&fake.home_dir()))
    );
    harness.key_press(egui::Key::Escape);
    harness.step();
    assert!(!harness.state().side_panel_focused());
}

/// Every window has rows of its own: the keyboard on a row of one is not
/// lost to the other, whose panel is drawn after it, and does not come up
/// in that other's panel.
#[test]
fn the_panels_of_two_windows_have_the_keyboard_each_for_itself() {
    let dir = tree();
    let (mut harness, fake) = harness(dir.path());
    let first = harness.state().app().model().focused_window;
    command(&mut harness, app::Command::NewWindow);
    settle(&mut harness);
    command(&mut harness, app::Command::FocusWindow(first));
    // The second window is drawn inside the first, away from its edge.
    harness
        .query_all_by_label("Home")
        .min_by(|a, b| a.rect().left().total_cmp(&b.rect().left()))
        .unwrap_or_else(|| panic!("no Home row"))
        .focus();
    for _ in 0..3 {
        harness.step();
        assert!(harness.state().side_panel_focused());
    }
    harness.key_press(egui::Key::ArrowDown);
    harness.step();
    harness.step();
    assert_eq!(
        harness.state().side_panel_location(),
        Some(local(&fake.home_dir().join("Documents")))
    );
    assert!(harness.state().side_panel_focused());
    assert_eq!(tab(&harness).selected().count(), 0, "not the list's key");
}

/// The panel hidden while the keyboard is in it leaves the list its keys.
#[test]
fn a_hidden_panel_has_no_keyboard() {
    let dir = tree();
    let (mut harness, _fake) = harness(dir.path());
    click_row(&mut harness, "Home", egui::PointerButton::Primary);
    settle(&mut harness);
    assert!(harness.state().side_panel_focused());
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::B);
    harness.step();
    harness.step();
    assert!(!harness.state().side_panel_focused());
    harness.key_press(egui::Key::ArrowDown);
    harness.step();
    harness.step();
    assert_eq!(tab(&harness).selected().count(), 1);
}

/// What a [`Restorer`] was asked to restore, a run each.
type Asked = Arc<Mutex<Vec<Vec<String>>>>;

/// A plugin with an action for the role *restore*, under an id Rick does
/// not know, that only notes what it was run on.
struct Restorer(ext::Manifest, Asked);

impl Restorer {
    fn new(asked: &Asked) -> Self {
        let manifest = ext::Manifest {
            id: types::ExtId("restorer"),
            name: "Restorer",
            description: "",
            icon: "",
            version: ext::Version::new(0, 1, 0),
            api_version: ext::API_VERSION,
            requires: ext::Capabilities::empty(),
            points: ext::Points::ACTION,
            platforms: ext::Platforms::ALL,
            previews: &[],
            markers: &[],
            permissions: &[],
            connections: &[],
            commands: &[],
        };
        Self(manifest, Arc::clone(asked))
    }
}

impl Extension for Restorer {
    fn manifest(&self) -> &ext::Manifest {
        &self.0
    }
    fn register(&self, reg: &mut ext::Registry) -> Result<(), types::Error> {
        reg.action(Arc::new(PutBack(Arc::clone(&self.1))));
        Ok(())
    }
}

struct PutBack(Asked);

impl ext::Action for PutBack {
    fn id(&self) -> ActionId {
        ActionId("restorer.back")
    }
    fn label(&self) -> ext::Text {
        ext::Text("Put back")
    }
    fn group(&self) -> ext::ActionGroup {
        ext::ActionGroup::Core
    }
    fn role(&self) -> Option<ext::ActionRole> {
        Some(ext::ActionRole::Restore)
    }
    fn default_shortcut(&self) -> Option<ext::Shortcut> {
        None
    }
    fn availability(&self, _: &ext::ActionCtx) -> ext::Availability {
        ext::Availability::Enabled
    }
    fn run(
        &self,
        ctx: ext::ActionCtx,
        _: &ext::JobRunner,
        _: &dyn ext::UiHost,
    ) -> Result<ext::ActionOutcome, types::Error> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(ctx.selection.iter().map(|e| e.name.clone()).collect());
        Ok(ext::ActionOutcome::Done)
    }
}

/// Issue 391: Enter in the Trash is the action whose role that is, by
/// whatever id; the first registered where there are two.
#[test]
fn enter_in_the_trash_is_the_action_that_says_it_restores() {
    let dir = tree();
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let asked = Asked::default();
    let config = fake.config_dir();
    let restorer: Arc<dyn Extension> = Arc::new(Restorer::new(&asked));
    let mut harness = harness_with(dir.path(), &config, fake, vec![restorer]);
    select(&mut harness, "b.txt");
    run(&mut harness, "core.trash");
    settle(&mut harness);
    click_row(&mut harness, "Trash", egui::PointerButton::Primary);
    settle(&mut harness);
    assert_eq!(location(&harness), Virtual::Trash.location());
    assert_eq!(row_names(&harness), ["b.txt"]);
    harness.get_by_label("b.txt").click();
    harness.step();
    harness.step();
    harness.key_press(egui::Key::Enter);
    harness.step();
    settle(&mut harness);
    let seen = asked.lock().unwrap_or_else(PoisonError::into_inner).clone();
    assert_eq!(seen, [["b.txt"]]);
    assert!(!dir.path().join("b.txt").exists(), "it only took note");
}

#[test]
fn the_trash_view_lists_restores_undoes_and_empties() {
    let dir = tree();
    let (mut harness, fake) = harness(dir.path());
    select(&mut harness, "b.txt");
    run(&mut harness, "core.trash");
    settle(&mut harness);
    assert!(!dir.path().join("b.txt").exists());
    assert!(step_until(&mut harness, Duration::from_secs(5), |h| {
        h.state().app().model().trash.items.len() == 1
    }));
    harness.step();
    // The Trash row carries the count as a quiet hint.
    harness.get_by_label_contains("Trash");
    click_row(&mut harness, "Trash", egui::PointerButton::Primary);
    settle(&mut harness);
    assert_eq!(location(&harness), Virtual::Trash.location());
    assert_eq!(row_names(&harness), ["b.txt"]);

    // A click on the row takes the keyboard from the panel to the list;
    // Enter restores (Restore trash items on the keyboard).
    harness.get_by_label("b.txt").click();
    harness.step();
    harness.step();
    assert!(!harness.state().side_panel_focused());
    harness.key_press(egui::Key::Enter);
    harness.step();
    settle(&mut harness);
    assert!(dir.path().join("b.txt").exists(), "restored");
    assert!(step_until(&mut harness, Duration::from_secs(5), |h| {
        h.state().app().model().trash.items.is_empty() && row_names(h).is_empty()
    }));
    assert_eq!(
        harness.state().app().undo_label().as_deref(),
        Some("Restore b.txt")
    );

    // Undo trashes it again; the view follows.
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    harness.step();
    settle(&mut harness);
    assert!(!dir.path().join("b.txt").exists());
    assert!(step_until(&mut harness, Duration::from_secs(5), |h| {
        row_names(h) == ["b.txt"]
    }));

    // Empty trash lives in the view's menu, in the trash plugin's own
    // group, asks first, then empties.
    let rect = pane_rect(&harness);
    let empty_space = egui::pos2(rect.center().x, rect.bottom() - 80.0);
    click_at(&mut harness, empty_space, egui::PointerButton::Secondary);
    // The Trash group has one entry in the view, so it is that entry.
    harness.get_by_label("Empty trash").click();
    harness.step();
    harness.step();
    assert!(
        matches!(harness.state().asking(), Some(ui_egui::Ask::Confirm { title, .. }) if title == "Empty trash"),
        "{:?}",
        harness.state().asking()
    );
    harness.key_press(egui::Key::Enter);
    harness.step();
    settle(&mut harness);
    assert!(step_until(&mut harness, Duration::from_secs(5), |h| {
        h.state().app().model().trash.items.is_empty() && row_names(h).is_empty()
    }));
    assert_eq!(fake.list().map(|l| l.len()).ok(), Some(0));
    // Away from the view the group is hidden: the folder's menu has New
    // folder and no Trash group.
    let focused = pane(&harness);
    command(&mut harness, app::Command::Back(focused));
    settle(&mut harness);
    click_at(&mut harness, empty_space, egui::PointerButton::Secondary);
    harness.step();
    harness.get_by_label_contains("New folder");
    assert!(harness.query_by_label("Empty trash").is_none());
    harness.key_press(egui::Key::Escape);
    harness.step();
}

#[test]
fn a_virtual_location_survives_the_session() {
    let dir = tree();
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let config = fake.config_dir();
    {
        let mut harness = harness_with(dir.path(), &config, fake.clone(), Vec::new());
        click_row(&mut harness, "Favorites", egui::PointerButton::Primary);
        settle(&mut harness);
        session_contains(&mut harness, "rick:favorites");
        harness
            .state_mut()
            .app_mut()
            .save_session()
            .unwrap_or_else(|e| panic!("{e}"));
    }
    let host = Arc::new(EguiHost::new());
    let app = app::App::new(app::Config {
        platform: fake,
        ui: host.clone(),
        extensions: Vec::new(),
        config_dir: Some(config),
        start: None,
    });
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1400.0, 800.0))
        .build_eframe(move |cc| RickUi::new(app, host, &cc.egui_ctx));
    settle(&mut harness);
    assert_eq!(location(&harness), Virtual::Favorites.location());
    assert!(tab(&harness).note.is_none());
    // The tab shows the view's title and the breadcrumb its one segment.
    assert!(harness.query_all_by_label_contains("Favorites").count() >= 2);
}

/// Two copies that share a volume run one after the other, the second
/// shown as Waiting; copies on disjoint volumes run at the same time.
// One scenario after the other, in one window.
#[allow(clippy::too_many_lines)]
#[test]
fn copies_on_one_volume_run_in_turn_and_on_disjoint_volumes_together() {
    let dir = tree();
    let s3 = Arc::new(MemProvider::new(
        ProviderId("s3"),
        Duration::from_millis(600),
    ));
    let azure = Arc::new(MemProvider::new(
        ProviderId("azure"),
        Duration::from_millis(600),
    ));
    for provider in [&s3, &azure] {
        provider.file("/src/one.bin", b"1111");
        provider.file("/src/two.bin", b"2222");
        provider.dir("/dst");
        provider.dir("/other");
    }
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = harness_with(
        dir.path(),
        &fake.config_dir(),
        fake,
        vec![
            Arc::new(MemExtension::new(Arc::clone(&s3)).in_section(ext::ConnectionSection::Cloud)),
            Arc::new(
                MemExtension::new(Arc::clone(&azure)).in_section(ext::ConnectionSection::Cloud),
            ),
        ],
    );
    let receive = |harness: &mut Harness<'_, RickUi>, provider: &str, name: &str, to: &str| {
        command(
            harness,
            app::Command::Receive {
                items: vec![Location::new(
                    ProviderId::intern(provider),
                    format!("/src/{name}"),
                )],
                to: Location::new(ProviderId::intern(provider), to),
                mode: app::TransferMode::Copy,
            },
        );
    };
    let states = |harness: &Harness<'_, RickUi>| -> Vec<(String, JobState)> {
        harness
            .state()
            .app()
            .model()
            .jobs
            .values()
            .map(|j| (j.name.clone(), j.state.clone()))
            .collect()
    };

    // Disjoint volumes: both run at once and both finish within one delay.
    let started = Instant::now();
    receive(&mut harness, "s3", "one.bin", "/dst");
    receive(&mut harness, "azure", "one.bin", "/dst");
    harness.step();
    assert!(
        states(&harness)
            .iter()
            .all(|(_, s)| matches!(s, JobState::Running(_))),
        "{:?}",
        states(&harness)
    );
    assert!(step_until(&mut harness, Duration::from_secs(5), |h| {
        states(h).iter().all(|(_, s)| *s == JobState::Done) && states(h).len() == 2
    }));
    let together = started.elapsed();
    assert!(
        together < Duration::from_millis(1_100),
        "two 600 ms copies on disjoint volumes took {together:?}"
    );
    assert!(s3.paths().contains(&"/dst/one.bin".to_owned()));
    assert!(azure.paths().contains(&"/dst/one.bin".to_owned()));
    let finished: Vec<types::JobId> = harness.state().app().model().jobs.keys().copied().collect();
    for id in finished {
        command(&mut harness, app::Command::DismissJob(id));
    }

    // One volume: the second waits for the first by name, then runs.
    let started = Instant::now();
    receive(&mut harness, "s3", "two.bin", "/dst");
    receive(&mut harness, "s3", "one.bin", "/other");
    assert!(
        step_until(&mut harness, Duration::from_secs(2), |h| {
            states(h).iter().any(|(name, s)| {
                name == "Copy one.bin to other"
                    && *s == JobState::Waiting("Copy two.bin to dst".into())
            })
        }),
        "{:?}",
        states(&harness)
    );
    harness.get_by_label_contains("Queued behind Copy two.bin to dst");
    assert!(
        !s3.paths().contains(&"/other/one.bin".to_owned()),
        "not yet"
    );
    assert!(step_until(&mut harness, Duration::from_secs(5), |h| {
        states(h).iter().all(|(_, s)| *s == JobState::Done) && states(h).len() == 2
    }));
    let in_turn = started.elapsed();
    assert!(
        in_turn >= Duration::from_millis(1_100),
        "two 600 ms copies on one volume took only {in_turn:?}"
    );
    assert!(s3.paths().contains(&"/other/one.bin".to_owned()));
}

/// Cancelling the running job starts the one queued behind it.
#[test]
fn cancelling_the_running_copy_starts_the_waiting_one() {
    let dir = tree();
    let s3 = Arc::new(MemProvider::new(ProviderId("s3"), Duration::from_secs(30)));
    s3.file("/src/slow.bin", b"slow");
    s3.file("/src/next.bin", b"next");
    s3.dir("/dst");
    s3.dir("/other");
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = harness_with(
        dir.path(),
        &fake.config_dir(),
        fake,
        vec![Arc::new(
            MemExtension::new(Arc::clone(&s3)).in_section(ext::ConnectionSection::Cloud),
        )],
    );
    for (name, to) in [("slow.bin", "/dst"), ("next.bin", "/other")] {
        command(
            &mut harness,
            app::Command::Receive {
                items: vec![Location::new(ProviderId("s3"), format!("/src/{name}"))],
                to: Location::new(ProviderId("s3"), to),
                mode: app::TransferMode::Copy,
            },
        );
    }
    let job_named = |h: &Harness<'_, RickUi>, name: &str| -> Option<(types::JobId, JobState)> {
        h.state()
            .app()
            .model()
            .jobs
            .iter()
            .find(|(_, j)| j.name == name)
            .map(|(id, j)| (*id, j.state.clone()))
    };
    assert!(step_until(&mut harness, Duration::from_secs(2), |h| {
        matches!(
            job_named(h, "Copy next.bin to other"),
            Some((_, JobState::Waiting(_)))
        )
    }));
    let (slow, _) = job_named(&harness, "Copy slow.bin to dst").unwrap_or_else(|| panic!("slow"));
    command(&mut harness, app::Command::CancelJob(slow));
    assert!(step_until(&mut harness, Duration::from_secs(2), |h| {
        matches!(
            job_named(h, "Copy slow.bin to dst"),
            Some((_, JobState::Cancelled))
        )
    }));
    // The waiting job was cancelled too? No: it runs now, waiting on its
    // own 30 s delay.
    assert!(step_until(&mut harness, Duration::from_secs(2), |h| {
        matches!(
            job_named(h, "Copy next.bin to other"),
            Some((_, JobState::Running(_)))
        )
    }));
    let (next, _) = job_named(&harness, "Copy next.bin to other").unwrap_or_else(|| panic!("next"));
    command(&mut harness, app::Command::CancelJob(next));
    settle(&mut harness);
}

/// Many jobs at once: every row has its bar, the area keeps its cap and
/// the frames stay quick.
#[test]
fn the_operations_area_shows_a_bar_per_row_and_stays_responsive_with_many_jobs() {
    let dir = tree();
    let (mut harness, _fake) = harness(dir.path());
    let (go_tx, go_rx) = runtime::watch::channel(false);
    let jobs = harness.state().app().jobs().clone();
    let mut ids = Vec::new();
    for n in 0..8u64 {
        let mut go = go_rx.clone();
        let handle = jobs.spawn_named(format!("job {n}"), move |ctx| async move {
            let total = 2_000u64;
            let report = |done| {
                ctx.progress.report(types::Progress::Items {
                    done,
                    total: Some(total),
                });
            };
            // Paced by iterations, not by the clock: a 1 ms sleep per item
            // took the macOS runner, three cores shared by sixteen test
            // harnesses, past the budget below (CI run 42401751687).
            for done in 0..total / 2 {
                report(done);
                tokio::task::yield_now().await;
            }
            // Held at the midpoint while the frames are measured, reporting
            // the way a running job does.
            while !*go.borrow_and_update() {
                tokio::select! {
                    changed = go.changed() => {
                        if changed.is_err() {
                            break;
                        }
                    }
                    () = tokio::time::sleep(Duration::from_millis(5)) => report(total / 2),
                }
            }
            for done in total / 2..total {
                report(done);
                tokio::task::yield_now().await;
            }
            Ok::<(), types::Error>(())
        });
        ids.push(handle.id);
    }
    assert!(step_until(&mut harness, Duration::from_secs(5), |h| {
        h.state().app().model().jobs.len() == 8
    }));
    // Frames while eight jobs report: each well under a tenth of a second,
    // even in a debug build. The shared macOS and Windows runners swing too
    // much for the worst of twenty (344 ms on macOS in CI run 42698799305,
    // the median far under), so there the median of the twenty is held to
    // the budget, as BENCHMARKS.md does for the timed tests.
    let mut frames: Vec<Duration> = (0..20)
        .map(|_| {
            let started = Instant::now();
            harness.step();
            started.elapsed()
        })
        .collect();
    frames.sort_unstable();
    let (worst, median) = (frames[19], frames[10]);
    let held = if std::env::consts::OS == "linux" {
        worst
    } else {
        median
    };
    assert!(
        held < Duration::from_millis(100),
        "worst frame {worst:?}, median {median:?}"
    );
    // The header counts them and every job has a row with a bar of
    // `done of total`.
    assert!(
        !panel_rects(&harness, "8 running").is_empty(),
        "the drawer's summary"
    );
    let medium = ui_egui::fonts::medium(13.0).family;
    for title in ["8 running", "job 0"] {
        assert!(families_of(&harness, title).contains(&medium), "{title}");
    }
    // Where the panel is too narrow for both, the time left alone.
    let detail_lines = harness
        .query_all_by_label_contains("")
        .filter_map(|node| node.accesskit_node().value())
        .filter(|text| text.contains("of 2000") || text.ends_with(" left"))
        .count();
    assert!(
        detail_lines >= 5,
        "the rows show done of total (at least the capped five are visible)"
    );
    let _ = go_tx.send(true);
    assert!(step_until(&mut harness, Duration::from_secs(20), |h| {
        h.state()
            .app()
            .model()
            .jobs
            .values()
            .all(|j| j.state == JobState::Done)
    }));
}

/// A job over the 200 000-entry fixture reports progress per entry; the
/// application's progress events, and so the repaints, come at most twenty
/// times a second per job, and polling never stalls the loop.
#[test]
#[ignore = "generates the 200k fixture; run with --ignored"]
fn progress_over_the_200k_fixture_is_throttled_to_twenty_events_a_second() {
    use futures::StreamExt as _;

    let fixture = tests::fixture::generate(tests::fixture::DEFAULT_ENTRIES, 7)
        .unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut app = app::App::new(app::Config {
        platform: fake.clone(),
        ui: Arc::new(EguiHost::new()),
        extensions: Vec::new(),
        config_dir: Some(fake.config_dir()),
        start: Some(local(fixture.root())),
    });
    let provider = app
        .mounts()
        .provider(vfs_local::PROVIDER_ID)
        .unwrap_or_else(|| panic!("local"));
    let root = local(fixture.root());
    let handle = app
        .jobs()
        .spawn_named("Count the fixture", move |ctx| async move {
            let opts = ext::ListOptions {
                hidden: true,
                system: true,
                depth: ext::Depth::Unlimited,
            };
            let mut stream = provider.list(&root, opts, ctx.cancel.clone());
            let mut count = 0u64;
            while let Some(batch) = stream.next().await {
                for _ in batch? {
                    count += 1;
                    ctx.progress.report(types::Progress::Items {
                        done: count,
                        total: Some(tests::fixture::DEFAULT_ENTRIES as u64),
                    });
                }
            }
            Ok::<(), types::Error>(())
        });
    let started = Instant::now();
    let mut events = Vec::new();
    let mut progress_events = 0u64;
    let mut polls = 0u64;
    let mut worst_poll = Duration::ZERO;
    let mut done = false;
    let mut last_done = 0u64;
    while !done {
        let before = Instant::now();
        app.poll(&mut events);
        worst_poll = worst_poll.max(before.elapsed());
        polls += 1;
        for event in events.drain(..) {
            match event {
                app::Event::JobProgress { id, progress } if id == handle.id => {
                    progress_events += 1;
                    if let types::Progress::Items { done, .. } = progress {
                        last_done = done;
                    }
                }
                app::Event::JobDone { id, .. } if id == handle.id => done = true,
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_millis(5));
        assert!(
            started.elapsed() < Duration::from_mins(2),
            "the count never ended"
        );
    }
    let elapsed = started.elapsed();
    let allowed = u64::try_from(elapsed.as_millis() / 50).unwrap_or(u64::MAX) + 3;
    eprintln!(
        "{progress_events} progress events over {elapsed:?} ({polls} polls, worst {worst_poll:?}); last {last_done}"
    );
    assert!(
        progress_events <= allowed,
        "{progress_events} progress events in {elapsed:?}; at most {allowed} allowed"
    );
    assert!(progress_events >= 1);
    assert_eq!(
        last_done,
        tests::fixture::DEFAULT_ENTRIES as u64,
        "the last report arrived"
    );
    assert!(
        worst_poll < Duration::from_millis(50),
        "a poll took {worst_poll:?}"
    );
}

/// Opens the context menu on the file row `name` and says whether
/// *Mount* is in it, then closes the menu.
fn mount_offered(harness: &mut Harness<'_, RickUi>, name: &str) -> bool {
    let at = harness.get_by_label(name).rect().center();
    click_at(harness, at, egui::PointerButton::Secondary);
    harness.step();
    let offered = harness.query_by_label("Mount").is_some();
    harness.key_press(egui::Key::Escape);
    harness.step();
    harness.step();
    offered
}

/// The side panel rows whose label starts with `text` but is not the
/// image file's name: the volume's card, not the "Mount disc.iso" job row
/// of the operations area, the file in the list nor the card's own
/// *Eject disc* button.
fn volume_rows(harness: &Harness<'_, RickUi>, text: &str) -> Vec<egui::Rect> {
    let rect = pane_rect(harness);
    let file: Vec<egui::Rect> = harness
        .query_all_by_label_contains(&format!("{text}.iso"))
        .map(|n| n.rect())
        .collect();
    harness
        .query_all(
            By::new()
                .label_contains(text)
                .predicate(|n| n.label().is_some_and(|l| l.starts_with(text))),
        )
        .map(|n| n.rect())
        .filter(|r| r.center().x < rect.left() && !file.contains(r))
        .collect()
}

/// Issue 51: *Mount* in a disk image's context menu, shown on an ISO on
/// every platform, on a VHDX only where Windows would show it, on a DMG
/// only as macOS would, never on a QCOW2, through the fake platform's
/// mountable formats; mounting an ISO adds a volume to This Machine, where
/// that row's Eject takes it away again.
#[test]
fn mount_shows_on_the_images_this_os_mounts_and_a_mounted_iso_is_a_volume_until_eject() {
    use platform::ImageFormat;

    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    for name in ["disc.iso", "disk.vhdx", "disk.dmg", "disk.qcow2"] {
        fs::write(dir.path().join(name), name).unwrap_or_else(|e| panic!("{e}"));
    }
    let (mut harness, fake) = harness(dir.path());

    let as_platform: [(&str, &'static [ImageFormat], [bool; 4]); 3] = [
        (
            "Linux",
            &[ImageFormat::Iso, ImageFormat::Img],
            [true, false, false, false],
        ),
        (
            "Windows",
            &[ImageFormat::Iso, ImageFormat::Vhd, ImageFormat::Vhdx],
            [true, true, false, false],
        ),
        (
            "macOS",
            &[ImageFormat::Dmg, ImageFormat::Iso, ImageFormat::Img],
            [true, false, true, false],
        ),
    ];
    for (platform, mountable, expected) in as_platform {
        fake.set_mountable(mountable);
        let offered: Vec<bool> = ["disc.iso", "disk.vhdx", "disk.dmg", "disk.qcow2"]
            .iter()
            .map(|name| mount_offered(&mut harness, name))
            .collect();
        assert_eq!(offered, expected, "as {platform}: iso, vhdx, dmg, qcow2");
    }

    // Mount the ISO: the fake mounts, the live volume watch shows the
    // volume under This Machine within its poll.
    fake.set_mountable(&[ImageFormat::Iso, ImageFormat::Img]);
    assert_eq!(volume_rows(&harness, "disc"), Vec::<egui::Rect>::new());
    let at = harness.get_by_label("disc.iso").rect().center();
    click_at(&mut harness, at, egui::PointerButton::Secondary);
    harness.step();
    harness.get_by_label("Mount").click();
    harness.step();
    assert!(
        step_until(&mut harness, Duration::from_secs(6), |h| {
            h.state().app().model().volumes.len() == 1 && !volume_rows(h, "disc").is_empty()
        }),
        "the mounted image shows up as a volume"
    );
    assert_eq!(fake.mounted(), [dir.path().join("disc.iso")]);
    let volumes = harness.state().app().model().volumes.clone();
    assert_eq!(volumes.len(), 1);
    assert!(
        volumes[0].is_removable(),
        "a removable volume: Eject applies"
    );

    // Eject from the row's context menu unmounts it; no Unmount action.
    let row = volume_rows(&harness, "disc");
    assert_eq!(row.len(), 1, "{row:?}");
    click_at(
        &mut harness,
        row[0].center(),
        egui::PointerButton::Secondary,
    );
    harness.step();
    assert!(harness.query_by_label_contains("Unmount").is_none());
    // The menu's Eject, not the card's own button (issue 79 item 7).
    harness
        .get(
            By::new()
                .label_contains("Eject")
                .predicate(|n| n.label().is_some_and(|l| !l.contains("disc"))),
        )
        .click();
    harness.step();
    assert!(
        step_until(&mut harness, Duration::from_secs(6), |h| {
            h.state().app().model().volumes.is_empty() && volume_rows(h, "disc").is_empty()
        }),
        "the volume goes with Eject"
    );
    assert_eq!(fake.ejected(), [volumes[0].mount_point.clone()]);
}

/// Issue 79 item 7: a removable drive's card carries an eject button at
/// its right edge, vertically centred and always visible, named after the
/// drive; a fixed drive's card has none; a click ejects the drive.
#[test]
fn a_removable_drives_card_has_an_eject_button_at_its_right_edge() {
    let dir = tree();
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let stick = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    fake.add_volume(volume("data", dir.path(), platform::VolumeKind::Fixed));
    fake.add_volume(volume(
        "STICK",
        stick.path(),
        platform::VolumeKind::Removable,
    ));
    let mut harness = harness_with(dir.path(), &fake.config_dir(), fake.clone(), Vec::new());
    assert!(step_until(&mut harness, Duration::from_secs(5), |h| {
        h.state().app().model().volumes.len() == 2
    }));
    assert!(
        harness.query_by_label("Eject data").is_none(),
        "a fixed drive has no eject button"
    );
    let button = harness.get_by_label("Eject STICK").rect();
    let card = panel_row(&harness, "STICK");
    let card_rect = panel_rects(&harness, "STICK")[0];
    assert!(
        (button.center().y - card.y).abs() < 1.0,
        "vertically centred: {button:?} in {card_rect:?}"
    );
    // At the right edge: inside the card, with only the card's 6 px inset
    // and its 12 px padding after it.
    assert!(
        card_rect.contains_rect(button) && card_rect.right() - button.right() < 20.0,
        "at the right edge: {button:?} in {card_rect:?}"
    );
    harness.get_by_label("Eject STICK").click();
    harness.step();
    assert!(step_until(&mut harness, Duration::from_secs(5), |_| {
        fake.ejected() == [stick.path().to_path_buf()]
    }));
}

/// Issue 79 item 8: a read-only drive's card shows no percentage, its bar
/// is named *Read-only* for the tooltip and the screen reader, and the
/// card itself says so; a writable drive keeps its percentage.
#[test]
fn a_read_only_drives_card_has_no_percentage_and_its_bar_says_read_only() {
    let dir = tree();
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let live = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    fake.add_volume(volume("data", dir.path(), platform::VolumeKind::Fixed));
    let mut iso = volume("LIVE", live.path(), platform::VolumeKind::Removable);
    iso.read_only = true;
    iso.total = Some(4 << 30);
    iso.free = Some(1 << 30);
    fake.add_volume(iso);
    let mut harness = harness_with(dir.path(), &fake.config_dir(), fake.clone(), Vec::new());
    assert!(step_until(&mut harness, Duration::from_secs(5), |h| {
        h.state().app().model().volumes.len() == 2
    }));
    // The writable drive's card carries its percentage, the read-only
    // drive's the word instead, and nothing says 75 %.
    harness.get_by_label("data · 60%");
    harness.get_by_label("LIVE · Read-only");
    assert!(harness.query_by_label_contains("75%").is_none());
    // The bar is a widget named Read-only inside the card, and hovering it
    // shows the tooltip.
    let card = panel_rects(&harness, "LIVE")[0];
    let bar = harness.get_by_label("Read-only").rect();
    assert!(card.contains_rect(bar), "bar {bar:?} in card {card:?}");
    // One move, then the pointer rests: egui shows the tooltip after its
    // delay.
    harness.hover_at(bar.center());
    let started = Instant::now();
    loop {
        harness.step();
        if harness.query_all_by_label("Read-only").count() >= 2 {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "hovering the bar never showed the tooltip"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    // The eject button is there too: the drive is removable.
    harness.get_by_label("Eject LIVE");
}

/// Opens the Properties dialogue of the drive whose card is named `name`,
/// from the card's context menu.
fn drive_properties(harness: &mut Harness<'_, RickUi>, name: &str) {
    click_row(harness, name, egui::PointerButton::Secondary);
    harness.get_by_label("Properties").click();
    // A modal takes a few frames to find its size and then its place.
    for _ in 0..8 {
        harness.step();
    }
}

/// Closes the open dialogue with Escape.
fn close_dialogue(harness: &mut Harness<'_, RickUi>) {
    // A copy button's answer, *Copied*, is a tooltip for a second and a
    // half, and Escape is its to take while it shows.
    let deadline = Instant::now() + Duration::from_secs(10);
    while harness.query_all_by_label("Copied").next().is_some() {
        assert!(Instant::now() < deadline, "the copy button's answer stays");
        harness.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    harness.key_press(egui::Key::Escape);
    harness.step();
    harness.step();
    assert_eq!(harness.state().drive_properties().mount_point(), None);
}

/// Acceptance (issue 221, item 6; SPEC.md *This Machine* and *A drive*
/// under *Properties dialogue*): *Properties* in the context menu of a
/// drive card, with *Eject* and *Format…*, opens the Properties dialogue
/// in its drive variant — the drive's name and *Removable drive · vfat* in
/// the header, one page without tabs, **Volume**, **Capacity** and
/// **Flags**, and the actions there are in the footer. *Properties* on the
/// system drive and on a USB stick shows the groups; *Eject* is there for
/// the stick only.
#[test]
#[allow(clippy::too_many_lines)]
fn properties_of_a_drive_shows_its_volume_its_capacity_and_its_flags() {
    let dir = tree();
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let stick = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let mut system = volume("System", dir.path(), platform::VolumeKind::Fixed);
    system.device = Some("/dev/nvme0n1p2".into());
    fake.add_volume(system);
    let mut removable = volume("STICK", stick.path(), platform::VolumeKind::Removable);
    removable.fs_type = "vfat".into();
    removable.device = Some("/dev/sdb1".into());
    removable.total = Some(16 << 30);
    removable.free = Some(4 << 30);
    fake.add_volume(removable);
    let mut harness = harness_with(dir.path(), &fake.config_dir(), fake.clone(), Vec::new());
    assert!(step_until(&mut harness, Duration::from_secs(5), |h| {
        h.state().app().model().volumes.len() == 2
    }));

    // The card's menu: Eject and Format…, then Properties.
    click_row(&mut harness, "STICK", egui::PointerButton::Secondary);
    let y =
        |harness: &Harness<'_, RickUi>, label: &str| harness.get_by_label(label).rect().center().y;
    let eject = harness
        .query_all_by_label_contains("Eject")
        .map(|n| n.rect().center().y)
        .fold(f32::NEG_INFINITY, f32::max);
    assert!(
        y(&harness, "Open in new tab") < eject
            && eject < y(&harness, "Format…")
            && y(&harness, "Format…") < y(&harness, "Properties"),
        "Open in new tab, Eject, Format…, Properties"
    );
    harness.get_by_label("Properties").click();
    // A modal takes a few frames to find its size and then its place.
    for _ in 0..8 {
        harness.step();
    }
    assert_eq!(
        harness.state().drive_properties().mount_point(),
        Some(stick.path())
    );

    // The header, and one page without the segmented control.
    harness.get_by_label("Removable drive  ·  vfat");
    assert!(harness.query_by_label("General").is_none());
    assert!(harness.query_by_label("Permissions").is_none());
    // Volume, with the paths and their copy buttons.
    for label in [
        "VOLUME",
        "Label",
        "File system",
        "Mount point",
        "Device",
        "/dev/sdb1",
        "Copy mount point",
        "Copy device",
    ] {
        harness.get_by_label(label);
    }
    harness.get_by_label(&stick.path().display().to_string());
    assert!(harness.query_by_label("Drive letter").is_none());
    // Capacity: 16 GiB, 12 of them used, and the bar's percentage.
    for label in [
        "CAPACITY", "Total", "Used", "Free", "16.0 GiB", "12.0 GiB", "4.0 GiB",
    ] {
        harness.get_by_label(label);
    }
    let usage = harness.get_by_label("Usage");
    assert_eq!(usage.accesskit_node().value().as_deref(), Some("75%"));
    // Flags: not read-only, removable.
    harness.get_by_label("FLAGS");
    let flag = |harness: &Harness<'_, RickUi>, label: &str| {
        harness
            .get_by_role_and_label(egui::accesskit::Role::CheckBox, label)
            .accesskit_node()
            .toggled()
    };
    assert_eq!(
        flag(&harness, "Read-only"),
        Some(egui::accesskit::Toggled::False)
    );
    assert_eq!(
        flag(&harness, "Removable"),
        Some(egui::accesskit::Toggled::True)
    );
    // The footer: Eject and Format… at the left, Close.
    // The lowest button of a name: the header has a Close of its own.
    let button = |harness: &Harness<'_, RickUi>, label: &str| {
        harness
            .query_all_by_role_and_label(egui::accesskit::Role::Button, label)
            .map(|n| n.rect())
            .max_by(|a, b| a.top().total_cmp(&b.top()))
            .unwrap_or_else(|| panic!("no button {label}"))
    };
    let (eject, format, close) = (
        button(&harness, "Eject"),
        button(&harness, "Format…"),
        button(&harness, "Close"),
    );
    assert!(
        eject.right() < format.left() && format.right() < close.left(),
        "{eject:?}, {format:?}, {close:?}"
    );

    // A path's copy button puts the path on the clipboard.
    let copy = harness.get_by_label("Copy device").rect().center();
    click_at(&mut harness, copy, egui::PointerButton::Primary);
    for _ in 0..3 {
        harness.step();
    }
    assert_eq!(fake.clipboard_text().as_deref(), Some("/dev/sdb1"));

    // Format… opens the system's tool on the drive; the dialogue stays.
    harness
        .get_by_role_and_label(egui::accesskit::Role::Button, "Format…")
        .click();
    harness.step();
    settle(&mut harness);
    assert_eq!(fake.format_opened(), [stick.path().to_path_buf()]);
    assert!(harness.state().drive_properties().mount_point().is_some());
    close_dialogue(&mut harness);

    // The system drive: the same groups, no Eject, and not removable.
    drive_properties(&mut harness, "System");
    harness.get_by_label("Local drive  ·  ext4");
    for label in ["VOLUME", "CAPACITY", "FLAGS", "/dev/nvme0n1p2", "Format…"] {
        harness.get_by_label(label);
    }
    assert_eq!(
        flag(&harness, "Removable"),
        Some(egui::accesskit::Toggled::False)
    );
    assert!(
        harness
            .query_by_role_and_label(egui::accesskit::Role::Button, "Eject")
            .is_none(),
        "Eject is for a removable drive only"
    );
    close_dialogue(&mut harness);

    // Eject from the stick's dialogue: the platform ejects, and the
    // dialogue closed as it did.
    drive_properties(&mut harness, "STICK");
    harness
        .get_by_role_and_label(egui::accesskit::Role::Button, "Eject")
        .click();
    harness.step();
    assert_eq!(harness.state().drive_properties().mount_point(), None);
    assert!(step_until(&mut harness, Duration::from_secs(5), |h| {
        h.state().app().model().volumes.len() == 1
    }));
    assert_eq!(fake.ejected(), [stick.path().to_path_buf()]);
}

/// A value the platform does not give is left out, not shown empty; a
/// read-only medium has the full muted bar and no percentage, and of the
/// two actions only the one it has; a drive that
/// is unmounted takes its dialogue with it; and a row of the This Machine
/// overview has *Properties* as the card has.
#[test]
#[allow(clippy::too_many_lines)]
fn a_drives_properties_leave_out_what_the_platform_does_not_give() {
    let dir = tree();
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    fake.add_volume(volume("data", dir.path(), platform::VolumeKind::Fixed));
    // A share the system reports no size and no device for.
    let share = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let mut nas = volume("nas", share.path(), platform::VolumeKind::Network);
    nas.fs_type = String::new();
    nas.total = None;
    nas.free = None;
    fake.add_volume(nas);
    // A mounted disc: read-only, full by design.
    let disc = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let mut optical = volume("Install disc", disc.path(), platform::VolumeKind::Optical);
    optical.fs_type = "iso9660".into();
    optical.free = Some(0);
    optical.read_only = true;
    fake.add_volume(optical);
    let mut harness = harness_with(dir.path(), &fake.config_dir(), fake.clone(), Vec::new());
    assert!(step_until(&mut harness, Duration::from_secs(5), |h| {
        h.state().app().model().volumes.len() == 3
    }));

    // The disc, from the overview's row: read-only, the bar without a
    // percentage, nothing to eject or format.
    click_row(&mut harness, "This machine", egui::PointerButton::Primary);
    settle(&mut harness);
    let table = pane_rect(&harness);
    let row = harness
        .query_all_by_label_contains("Install disc")
        .map(|n| n.rect())
        .find(|r| table.contains(r.center()))
        .map_or_else(|| panic!("no row for the disc"), |r| r.center());
    click_at(&mut harness, row, egui::PointerButton::Secondary);
    harness.get_by_label("Properties").click();
    for _ in 0..3 {
        harness.step();
    }
    assert_eq!(
        harness.state().drive_properties().mount_point(),
        Some(disc.path())
    );
    harness.get_by_label("Optical disc  ·  iso9660");
    let usage = harness.get_by_label("Usage");
    assert_eq!(usage.accesskit_node().value().as_deref(), Some("Read-only"));
    assert_eq!(
        harness
            .get_by_role_and_label(egui::accesskit::Role::CheckBox, "Read-only")
            .accesskit_node()
            .toggled(),
        Some(egui::accesskit::Toggled::True)
    );
    assert!(
        harness.query_by_label("Device").is_none(),
        "no device given"
    );
    // A disc is taken out, so it has Eject; there is nothing to format.
    harness.get_by_role_and_label(egui::accesskit::Role::Button, "Eject");
    assert!(
        harness
            .query_by_role_and_label(egui::accesskit::Role::Button, "Format…")
            .is_none(),
        "no Format… for an optical disc"
    );

    // Unmounted while its dialogue shows: the dialogue goes with it.
    fake.remove_volume(disc.path());
    fake.mounts_changed();
    assert!(step_until(&mut harness, Duration::from_secs(5), |h| {
        h.state().drive_properties().mount_point().is_none()
    }));

    // The share, from its row among the drives of the Network overview:
    // the kind alone in the header, no file system row, no device and no
    // Capacity group at all.
    click_row(&mut harness, "Network", egui::PointerButton::Primary);
    settle(&mut harness);
    assert_eq!(location(&harness), Virtual::Network.location());
    let row = harness
        .query_all_by_label_contains("nas")
        .map(|n| n.rect())
        .find(|r| pane_rect(&harness).contains(r.center()))
        .map_or_else(|| panic!("no row for the share"), |r| r.center());
    click_at(&mut harness, row, egui::PointerButton::Secondary);
    harness.get_by_label("Properties").click();
    for _ in 0..3 {
        harness.step();
    }
    // The overview's table behind the dialogue has headings of its own:
    // what counts is what stands in the dialogue, between its header and
    // its footer.
    let top = harness.get_by_label("Network drive").rect().top();
    let bottom = harness
        .query_all_by_role_and_label(egui::accesskit::Role::Button, "Close")
        .map(|n| n.rect().bottom())
        .fold(f32::NEG_INFINITY, f32::max);
    let in_dialogue = |label: &str| {
        harness
            .query_all_by_label(label)
            .any(|n| (top..bottom).contains(&n.rect().center().y))
    };
    for label in [
        "VOLUME",
        "Label",
        "Mount point",
        "Copy mount point",
        "FLAGS",
    ] {
        assert!(in_dialogue(label), "{label}");
    }
    for absent in [
        "File system",
        "Device",
        "CAPACITY",
        "Total",
        "Used",
        "Free",
        "Usage",
    ] {
        assert!(!in_dialogue(absent), "no {absent}");
    }
}

/// The entries of the open menu named `labels`, top to bottom, held to the
/// menu card of the file list (SPEC.md *Context menu*): each 30 px high
/// and as wide as a 260 px card inside its 7 px padding, all at one left
/// edge, in the order given. Returns their rectangles.
fn card_entries(harness: &Harness<'_, RickUi>, labels: &[&str]) -> Vec<egui::Rect> {
    let rects: Vec<egui::Rect> = labels
        .iter()
        .map(|label| {
            harness
                .query_all_by_label(label)
                .map(|n| n.rect())
                .find(|r| (r.height() - 30.0).abs() < 1.0 && (r.width() - 246.0).abs() < 2.0)
                .unwrap_or_else(|| {
                    let found: Vec<egui::Rect> = harness
                        .query_all_by_label(label)
                        .map(|n| n.rect())
                        .collect();
                    panic!("{label} is no entry of a menu card: {found:?}")
                })
        })
        .collect();
    for pair in rects.windows(2) {
        assert!(
            (pair[0].left() - pair[1].left()).abs() < 0.5,
            "one left edge: {rects:?}"
        );
        assert!(
            pair[0].bottom() <= pair[1].top() + 0.5,
            "in order: {rects:?}"
        );
    }
    rects
}

/// The room between the entries of a card, top to bottom: none inside a
/// group, the 9 px of a hairline between two groups.
fn card_gaps(rects: &[egui::Rect]) -> Vec<f32> {
    rects
        .windows(2)
        .map(|pair| (pair[1].top() - pair[0].bottom()).round())
        .collect()
}

/// Closes the open menu with Escape.
fn close_menu(harness: &mut Harness<'_, RickUi>) {
    harness.key_press(egui::Key::Escape);
    harness.step();
    harness.step();
    assert!(harness.query_by_label("Open in new tab").is_none());
}

/// The right-click menus of the side panel, and of a row of an overview,
/// are the menu card every other menu is (SPEC.md *Context menu* and
/// *Sizes*): a card 260 px wide whose entries are 30 px high with the icon
/// in its slot before the label, the groups set apart by hairlines. They
/// were the toolkit's plain menu, as narrow as their longest word, with
/// the glyph written into the label.
#[test]
fn the_side_panels_menus_are_the_menu_card_of_the_file_list() {
    let dir = tree();
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let stick = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    fake.add_volume(volume("data", dir.path(), platform::VolumeKind::Fixed));
    fake.add_volume(volume(
        "STICK",
        stick.path(),
        platform::VolumeKind::Removable,
    ));
    let mut harness = harness_with(dir.path(), &fake.config_dir(), fake.clone(), Vec::new());
    assert!(step_until(&mut harness, Duration::from_secs(5), |h| {
        h.state().app().model().volumes.len() == 2
    }));

    // A place: Open in new tab, then Edit… and Remove under a hairline.
    click_row(&mut harness, "Documents", egui::PointerButton::Secondary);
    harness.step();
    let entries = card_entries(&harness, &["Open in new tab", "Edit…", "Remove"]);
    assert_eq!(card_gaps(&entries), [9.0, 0.0]);
    close_menu(&mut harness);

    // A section's header: Open in new tab alone, on the same card.
    click_row(&mut harness, "This machine", egui::PointerButton::Secondary);
    harness.step();
    card_entries(&harness, &["Open in new tab"]);
    close_menu(&mut harness);

    // A drive card: Open in new tab; Eject and Format…; Properties.
    click_row(&mut harness, "STICK", egui::PointerButton::Secondary);
    harness.step();
    let entries = card_entries(
        &harness,
        &["Open in new tab", "Eject", "Format…", "Properties"],
    );
    assert_eq!(card_gaps(&entries), [9.0, 0.0, 9.0]);
    close_menu(&mut harness);
    // A drive that is not taken out has no Eject, and no gap for it.
    click_row(&mut harness, "data", egui::PointerButton::Secondary);
    harness.step();
    let entries = card_entries(&harness, &["Open in new tab", "Format…", "Properties"]);
    assert_eq!(card_gaps(&entries), [9.0, 9.0]);
    close_menu(&mut harness);

    // Without a disk utility Format… is there, greyed, and does nothing.
    fake.set_format_tool(false);
    click_row(&mut harness, "STICK", egui::PointerButton::Secondary);
    harness.step();
    let entries = card_entries(
        &harness,
        &["Open in new tab", "Eject", "Format…", "Properties"],
    );
    click_at(
        &mut harness,
        entries[2].center(),
        egui::PointerButton::Primary,
    );
    harness.step();
    assert_eq!(fake.format_opened(), Vec::<PathBuf>::new());
    close_menu(&mut harness);
    fake.set_format_tool(true);

    // A row of the This Machine overview: the same card, with Open first.
    click_row(&mut harness, "This machine", egui::PointerButton::Primary);
    settle(&mut harness);
    let table = pane_rect(&harness);
    let row = harness
        .query_all_by_label_contains("STICK")
        .map(|n| n.rect())
        .find(|r| table.contains(r.center()))
        .map_or_else(|| panic!("no row for the stick"), |r| r.center());
    click_at(&mut harness, row, egui::PointerButton::Secondary);
    harness.step();
    let entries = card_entries(
        &harness,
        &["Open", "Open in new tab", "Eject", "Format…", "Properties"],
    );
    assert_eq!(card_gaps(&entries), [0.0, 9.0, 0.0, 9.0]);
    // An entry of the card does what the entry did: Eject ejects.
    click_at(
        &mut harness,
        entries[2].center(),
        egui::PointerButton::Primary,
    );
    assert!(step_until(&mut harness, Duration::from_secs(5), |h| {
        h.state().app().model().volumes.len() == 1
    }));
    assert_eq!(fake.ejected(), [stick.path().to_path_buf()]);
}

/// Whether the focused pane is at a folder whose path ends in `end`.
fn at(harness: &Harness<'_, RickUi>, end: &str) -> bool {
    platform::paths::to_path(&location(harness).path).is_ok_and(|path| path.ends_with(end))
}

fn type_text(harness: &mut Harness<'_, RickUi>, text: &str) {
    harness.event(egui::Event::Text(text.to_owned()));
    harness.step();
    harness.step();
}

/// *Add network share*: *Connect…* opens it, an address
/// that is none stays in the field with the reason, one that is goes to the
/// system, and the share is a row that opens it and disconnects it.
#[test]
fn a_network_share_is_added_by_its_address_opened_and_disconnected() {
    let dir = tree();
    let (mut harness, fake) = harness(dir.path());
    click_row(&mut harness, "Connect…", egui::PointerButton::Primary);
    assert!(harness.query_by_label("Add network share").is_some());
    assert!(harness.query_by_label_contains("Address *").is_some());

    // The address has the keyboard. Nothing wrong reaches the system, and
    // a password is not repeated.
    for (address, reason) in [
        ("ftp://nas/x", "The address starts with smb://"),
        ("smb://nas", "no share on it"),
        ("smb://me:se cret@nas/x", "Leave the password out"),
    ] {
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        harness.step();
        type_text(&mut harness, address);
        harness.key_press(egui::Key::Enter);
        harness.step();
        harness.step();
        assert!(
            harness.query_by_label_contains(reason).is_some(),
            "{address}"
        );
        assert!(harness.query_by_label_contains("se cret").is_none());
        // The field has the address and, with it, the keyboard: what is
        // typed next takes its place.
        assert!(harness.query_all_by_value(address).next().is_some());
    }
    assert_eq!(fake.shares_connected(), Vec::<String>::new());

    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.step();
    type_text(&mut harness, r"\\nas\projects\2026 plans");
    assert!(
        harness
            .query_by_label_contains("Leave the password")
            .is_none(),
        "an edit takes the reason away"
    );
    harness.key_press(egui::Key::Tab);
    harness.step();
    type_text(&mut harness, r"WORK\ann");
    let connect = harness.get_by_label("Connect").rect().center();
    click_at(&mut harness, connect, egui::PointerButton::Primary);
    assert!(
        step_until(&mut harness, Duration::from_secs(10), |h| at(
            h,
            "2026 plans"
        )),
        "{:?}",
        location(&harness)
    );
    assert!(harness.query_by_label("Add network share").is_none());
    assert_eq!(
        fake.shares_connected(),
        ["smb://WORK;ann@nas/projects/2026%20plans"]
    );
    // Nothing is kept: the system has the share, Rick no connection.
    let model = harness.state().app().model();
    assert_eq!(model.settings.connections.len(), 0);

    // The row opens the share itself, and its menu lets go of it.
    let share = "projects on nas";
    click_row(&mut harness, share, egui::PointerButton::Primary);
    settle(&mut harness);
    assert!(at(&harness, "nas-projects"), "{:?}", location(&harness));
    click_row(&mut harness, share, egui::PointerButton::Secondary);
    harness.step();
    let entries = card_entries(&harness, &["Open in new tab", "Disconnect"]);
    click_at(
        &mut harness,
        entries[1].center(),
        egui::PointerButton::Primary,
    );
    assert!(step_until(&mut harness, Duration::from_secs(5), |h| {
        h.state().app().model().volumes.is_empty() && !at(h, "nas-projects")
    }));
    assert_eq!(fake.ejected().len(), 1);
    // The section is gone with it; an overview a saved session opens
    // offers it as well.
    assert_eq!(panel_rects(&harness, "Network"), Vec::<egui::Rect>::new());
    let pane = pane(&harness);
    let to = Virtual::Network.location();
    command(&mut harness, app::Command::Navigate { pane, to });
    settle(&mut harness);
    let table = pane_rect(&harness);
    let add = harness.get_by_label("Add network share…").rect().center();
    assert!(table.contains(add));
    click_at(&mut harness, add, egui::PointerButton::Primary);
    assert!(harness.state().side_panel_state().share.is_some());
    harness.key_press(egui::Key::Escape);
    harness.step();
    assert!(harness.state().side_panel_state().share.is_none());
}

/// The password a share needs is asked for by the question dialogue while
/// the system connects, and an error is shown.
#[test]
fn a_share_that_needs_a_password_asks_for_it_and_an_error_is_shown() {
    let dir = tree();
    let (mut harness, fake) = harness(dir.path());
    fake.set_share_host(platform::FakeShareHost::Password("se cret".into()));
    let address =
        platform::ShareAddress::parse("smb://ann@nas/projects").unwrap_or_else(|e| panic!("{e}"));
    let pane = pane(&harness);
    let connect = app::Command::ConnectShare { pane, address };
    command(&mut harness, connect.clone());
    assert!(step_until(&mut harness, Duration::from_secs(5), |h| {
        h.query_by_label("Password for projects on nas").is_some()
    }));
    assert!(harness.query_by_label_contains("password of ann").is_some());
    harness.step();
    type_text(&mut harness, "se cret");
    harness.key_press(egui::Key::Enter);
    assert!(step_until(&mut harness, Duration::from_secs(5), |h| at(
        h,
        "nas-projects"
    )));
    fake.set_share_host(platform::FakeShareHost::Refuses("No route to host".into()));
    command(&mut harness, connect);
    assert!(step_until(&mut harness, Duration::from_secs(5), |h| {
        h.state()
            .toasts()
            .iter()
            .any(|(_, text)| text.contains("No route to host"))
    }));
}

/// A plugged-in drive that nothing has mounted is a card under This
/// Machine: a click, or Enter, mounts it and opens it. The overview lists
/// it with *Mount*.
#[test]
fn a_drive_that_is_not_mounted_is_a_card_that_mounts_and_opens_it() {
    let dir = tree();
    let (mut harness, fake) = harness(dir.path());
    let stick = |name: &str, device: &str| platform::UnmountedVolume {
        name: name.into(),
        device: device.into(),
        kind: platform::VolumeKind::Removable,
        fs_type: "vfat".into(),
        size: Some(32 << 30),
    };
    fake.set_unmounted(vec![
        stick("STICK", "/dev/sdb1"),
        stick("CARD", "/dev/sdc1"),
        stick("BACKUP", "/dev/sdd1"),
    ]);
    // No command, no refresh: the poll finds them.
    assert!(step_until(&mut harness, Duration::from_secs(6), |h| {
        !panel_rects(h, "STICK").is_empty()
    }));
    assert!(harness.query_by_label("STICK · Not mounted").is_some());
    assert!(panel_row(&harness, "STICK").y < panel_row(&harness, "Connect…").y);

    click_row(&mut harness, "STICK", egui::PointerButton::Primary);
    assert!(step_until(&mut harness, Duration::from_secs(5), |h| at(
        h,
        "mounts/STICK"
    )));
    settle(&mut harness);
    // Now it is a drive like any other.
    assert!(harness.query_by_label("STICK · Not mounted").is_none());
    assert_eq!(panel_rects(&harness, "Eject STICK").len(), 1);

    // By the keyboard: the panel has it since the click.
    let model = harness.state().app().model();
    assert_eq!(model.unmounted.len(), 2);
    click_row(&mut harness, "This machine", egui::PointerButton::Primary);
    settle(&mut harness);
    for _ in 0..2 {
        harness.key_press(egui::Key::ArrowDown);
        harness.step();
    }
    harness.key_press(egui::Key::Enter);
    assert!(
        step_until(&mut harness, Duration::from_secs(5), |h| at(
            h,
            "mounts/CARD"
        )),
        "{:?}",
        location(&harness)
    );

    // The overview's button.
    click_row(&mut harness, "This machine", egui::PointerButton::Primary);
    settle(&mut harness);
    let table = pane_rect(&harness);
    let mount = harness.get_by_label("Mount").rect().center();
    assert!(table.contains(mount));
    click_at(&mut harness, mount, egui::PointerButton::Primary);
    assert!(step_until(&mut harness, Duration::from_secs(5), |h| at(
        h,
        "mounts/BACKUP"
    )));
}

/// The card of a drive goes when the keyboard mounts the drive, and the
/// keyboard goes to the list: Shift+F10 is the folder's menu then, and no
/// menu waits for a later key.
#[test]
fn the_keyboard_goes_to_the_list_when_its_drive_card_goes() {
    let dir = tree();
    let (mut harness, fake) = harness(dir.path());
    fake.set_unmounted(vec![platform::UnmountedVolume {
        name: "STICK".into(),
        device: "/dev/sdb1".into(),
        kind: platform::VolumeKind::Removable,
        fs_type: "vfat".into(),
        size: Some(32 << 30),
    }]);
    let card = "STICK · Not mounted";
    assert!(step_until(&mut harness, Duration::from_secs(6), |h| {
        h.query_by_label(card).is_some()
    }));
    harness.get_by_label(card).focus();
    harness.step();
    harness.step();
    assert!(harness.state().side_panel_focused());
    harness.key_press(egui::Key::Space);
    assert!(step_until(&mut harness, Duration::from_secs(5), |h| {
        at(h, "mounts/STICK") && h.query_by_label(card).is_none()
    }));
    settle(&mut harness);
    let menu_open = |h: &Harness<'_, RickUi>| egui::Popup::is_any_open(&h.ctx);
    harness.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::F10);
    harness.step();
    harness.step();
    assert!(menu_open(&harness));
    assert!(harness.query_by_label("Refresh").is_some(), "the folder's");
    harness.key_press(egui::Key::Escape);
    harness.step();
    harness.key_press(egui::Key::ArrowDown);
    harness.step();
    harness.step();
    assert!(!menu_open(&harness));
    assert!(!harness.state().side_panel_focused());
}

/// Steps past the slide of the rows of the Places list.
fn slid(harness: &mut Harness<'_, RickUi>) {
    for _ in 0..6 {
        harness.step();
    }
}

/// The rows of the panel announced as the current place.
fn current(harness: &Harness<'_, RickUi>) -> Vec<String> {
    harness
        .query_all_by_label_contains("")
        .filter(|node| {
            node.accesskit_node().data().aria_current()
                == Some(egui::accesskit::AriaCurrent::Location)
        })
        .filter_map(|node| node.accesskit_node().label())
        .collect()
}

/// SPEC.md *Current place*: one row at most is marked, the nearest at or
/// above the focused pane's folder over places and drives alike, a virtual
/// location's own, or the header of the section whose overview shows.
#[test]
fn the_row_the_focused_pane_is_in_is_marked() {
    let dir = tree();
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let stick = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    fs::create_dir_all(stick.path().join("a/b")).unwrap_or_else(|e| panic!("{e}"));
    fake.add_volume(volume(
        "STICK",
        stick.path(),
        platform::VolumeKind::Removable,
    ));
    let home = fake.home_dir();
    fs::create_dir_all(home.join("Downloads/deep/er")).unwrap_or_else(|e| panic!("{e}"));
    fs::create_dir_all(home.join("Projects")).unwrap_or_else(|e| panic!("{e}"));
    let mut harness = harness_with(dir.path(), &fake.config_dir(), fake.clone(), Vec::new());
    assert!(step_until(&mut harness, Duration::from_secs(5), |h| {
        !panel_rects(h, "STICK").is_empty()
    }));
    assert_eq!(current(&harness), Vec::<String>::new(), "under no row");
    let first = pane(&harness);
    let go = |harness: &mut Harness<'_, RickUi>, to: Location| {
        let pane = pane(harness);
        command(harness, app::Command::Navigate { pane, to });
        settle(harness);
        current(harness)
    };
    assert_eq!(go(&mut harness, local(&home)), ["Home"]);
    assert_eq!(go(&mut harness, local(&home.join("Projects"))), ["Home"]);
    let downloads = home.join("Downloads");
    assert_eq!(go(&mut harness, local(&downloads)), ["Downloads"]);
    let deep = downloads.join("deep/er");
    assert_eq!(go(&mut harness, local(&deep)), ["Downloads"]);
    let on_stick = go(&mut harness, local(&stick.path().join("a/b")));
    assert_eq!(on_stick, ["STICK · 60%"]);
    assert_eq!(go(&mut harness, Virtual::Trash.location()), ["Trash"]);
    let overview = Virtual::Machine.location();
    assert_eq!(go(&mut harness, overview), ["This machine"]);
    // The overview of a section that is not there marks nothing.
    let none = go(&mut harness, Virtual::Cloud.location());
    assert_eq!(none, Vec::<String>::new(), "no Cloud header to mark");

    // The mark follows the focus from pane to pane.
    go(&mut harness, local(&downloads));
    command(
        &mut harness,
        app::Command::Split {
            pane: first,
            dir: model::SplitDir::Right,
        },
    );
    settle(&mut harness);
    assert_ne!(pane(&harness), first, "the new pane has the focus");
    assert_eq!(go(&mut harness, Virtual::Recent.location()), ["Recent"]);
    command(&mut harness, app::Command::FocusPane(first));
    harness.step();
    assert_eq!(current(&harness), ["Downloads"]);
}

/// The font families the panel draws `text` in.
fn families_of(harness: &Harness<'_, RickUi>, text: &str) -> Vec<egui::FontFamily> {
    let edge = pane_rect(harness).left();
    harness
        .output()
        .shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            egui::Shape::Text(t) if t.galley.text() == text && t.pos.x < edge => {
                Some(t.galley.job.sections[0].format.font_id.family.clone())
            }
            _ => None,
        })
        .collect()
}

/// The fills of the shapes of `height` in the panel's row `at`.
fn fills_of(harness: &Harness<'_, RickUi>, at: egui::Rect, height: f32) -> Vec<egui::Color32> {
    harness
        .output()
        .shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            egui::Shape::Rect(r)
                if at.contains(r.rect.center()) && (r.rect.height() - height).abs() < 0.1 =>
            {
                Some(r.fill)
            }
            _ => None,
        })
        .collect()
}

/// The marked row's label is in medium weight, as the section headers and
/// the last part of the path are, and what is grey on the other rows is
/// `bg/pane` on it, where the greys would not show (specs/gui-side-panel.md
/// *Current place*).
#[test]
fn the_marked_row_is_in_medium_weight_and_its_greys_show() {
    let dir = tree();
    fs::write(dir.path().join("gone.txt"), "gone").unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let stick = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    fake.add_volume(volume(
        "STICK",
        stick.path(),
        platform::VolumeKind::Removable,
    ));
    fake.trash(&dir.path().join("gone.txt"))
        .unwrap_or_else(|e| panic!("{e}"));
    let mut harness = harness_with(dir.path(), &fake.config_dir(), fake.clone(), Vec::new());
    assert!(step_until(&mut harness, Duration::from_secs(5), |h| {
        !panel_rects(h, "STICK").is_empty() && !h.state().app().model().trash.items.is_empty()
    }));
    let scheme = ui_egui::theme::scheme_of(&harness.ctx);
    let medium = ui_egui::fonts::medium(13.0).family;
    let regular = egui::FontFamily::Proportional;
    // The whole row, as the panel announces it.
    let row = |harness: &Harness<'_, RickUi>, name: &str| panel_rects(harness, name)[0];
    assert_eq!(
        families_of(&harness, "This machine"),
        std::slice::from_ref(&medium)
    );

    let stick = local(stick.path());
    // The place the pane is in, and the grey of the drive's track and of
    // the Trash pill.
    for (to, stick_font, track, trash_font, pill) in [
        (
            local(dir.path()),
            &regular,
            scheme.bg_track,
            &regular,
            scheme.trash_low_bg,
        ),
        (
            stick,
            &medium,
            scheme.bg_pane,
            &regular,
            scheme.trash_low_bg,
        ),
        (
            Virtual::Trash.location(),
            &regular,
            scheme.bg_track,
            &medium,
            scheme.bg_pane,
        ),
    ] {
        let at = pane(&harness);
        let place = to.path.clone();
        command(&mut harness, app::Command::Navigate { pane: at, to });
        settle(&mut harness);
        assert_eq!(
            families_of(&harness, "STICK"),
            std::slice::from_ref(stick_font),
            "{place:?}"
        );
        assert_eq!(
            families_of(&harness, "Trash"),
            std::slice::from_ref(trash_font),
            "{place:?}"
        );
        // The whole track lies under the part that is filled.
        let bar = fills_of(&harness, row(&harness, "STICK"), 4.0);
        assert_eq!(bar.first(), Some(&track), "{place:?}");
        let trash = fills_of(&harness, row(&harness, "Trash"), 20.0);
        assert_eq!(trash, [pill], "{place:?}");
    }
}

/// Presses the primary button at `at`, where it stays down.
fn press(harness: &mut Harness<'_, RickUi>, at: egui::Pos2) {
    harness.event(egui::Event::PointerMoved(at));
    harness.step();
    harness.event(egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    });
    harness.step();
}

/// Moves the pointer to `to`, in steps, and holds it there for a slide.
fn hold_at(harness: &mut Harness<'_, RickUi>, from: egui::Pos2, to: egui::Pos2) {
    for i in 1..=4u8 {
        let t = f32::from(i) / 4.0;
        harness.event(egui::Event::PointerMoved(from + (to - from) * t));
        harness.step();
    }
    slid(harness);
}

fn release(harness: &mut Harness<'_, RickUi>, at: egui::Pos2) {
    harness.event(egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    harness.step();
}

/// The titles of the places, in the order of the list.
fn places(harness: &Harness<'_, RickUi>) -> Vec<String> {
    let rows = harness.state().app().model().places.rows();
    rows.iter().map(|p| p.title.clone()).collect()
}

fn top_of(harness: &Harness<'_, RickUi>, row: &str) -> f32 {
    panel_rects(harness, row)[0].top()
}

/// SPEC.md *Moving a place*: the dragged row follows the pointer where it
/// was grabbed, inside the list, and its neighbours slide apart to leave
/// the gap; the list changes on release only, the row settles, and Escape
/// lets it go back.
#[test]
fn a_dragged_place_follows_the_pointer_and_its_neighbours_make_way() {
    let dir = tree();
    let (mut harness, _fake) = harness(dir.path());
    let before = places(&harness);
    let row = panel_rects(&harness, "Home")[0];
    let (top, height) = (row.top(), row.height());
    // Where the rows belong, from the first place to the last.
    let slots: Vec<f32> = std::iter::successors(Some(top), |y| Some(y + height))
        .take(before.len())
        .collect();
    let near = |a: f32, b: f32| (a - b).abs() < 0.6;
    assert_eq!(before[..3], ["Home", "Documents", "Pictures"]);

    // Home grabbed near its top and held a little past the second place.
    let grab = egui::pos2(row.center().x, top + 5.0);
    let held = grab + egui::vec2(12.0, 2.0 * height + 6.0);
    press(&mut harness, grab);
    let first = grab + (held - grab) / 2.0;
    harness.event(egui::Event::PointerMoved(first));
    for _ in 0..3 {
        harness.step();
    }
    // On its way, and not there yet: a slide and no jump.
    let sliding = top_of(&harness, "Documents");
    assert!(sliding < slots[1] && sliding > slots[0], "{sliding}");
    hold_at(&mut harness, first, held);
    assert!(
        near(top_of(&harness, "Home"), slots[2] + 6.0),
        "at its grip"
    );
    assert!(near(top_of(&harness, "Documents"), slots[0]));
    assert!(near(top_of(&harness, "Pictures"), slots[1]));
    assert!(near(top_of(&harness, "Downloads"), slots[3]));
    assert_eq!(places(&harness), before, "nothing moves before the release");

    // Escape: back where it was, and the button that comes up later moves
    // nothing.
    harness.key_press(egui::Key::Escape);
    harness.step();
    slid(&mut harness);
    assert!(near(top_of(&harness, "Home"), slots[0]));
    assert!(near(top_of(&harness, "Documents"), slots[1]));
    release(&mut harness, held);
    settle(&mut harness);
    assert_eq!(places(&harness), before);
    assert_eq!(location(&harness), local(dir.path()), "and opens nothing");

    // The same after a rest, while no frame was drawn: still a slide.
    press(&mut harness, grab);
    hold_at(&mut harness, grab, held);
    let now = harness.ctx.input(|i| i.time);
    harness.input_mut().time = Some(now + 5.0);
    harness.key_press(egui::Key::Escape);
    harness.step();
    harness.input_mut().time = None;
    harness.step();
    let sliding = top_of(&harness, "Home");
    assert!(sliding > slots[0] && sliding < slots[2], "{sliding}");
    slid(&mut harness);
    assert!(near(top_of(&harness, "Home"), slots[0]));
    release(&mut harness, held);

    // Again, far under the list: held inside it, at its end.
    let last = slots[before.len() - 1];
    let below = grab + egui::vec2(0.0, 60.0 * height);
    press(&mut harness, grab);
    hold_at(&mut harness, grab, below);
    assert!(near(top_of(&harness, "Home"), last));
    release(&mut harness, below);
    harness.step();
    assert_eq!(places(&harness).last().map(String::as_str), Some("Home"));
    assert!(near(top_of(&harness, "Home"), last));
    assert!(near(top_of(&harness, "Documents"), slots[0]));
    settle(&mut harness);
    assert_eq!(location(&harness), local(dir.path()), "a drag is no click");
}

/// With reduced motion the rows change places at once; the lifted row
/// still follows the pointer.
#[test]
fn with_reduced_motion_the_places_do_not_slide() {
    let dir = tree();
    let (mut harness, fake) = harness(dir.path());
    fake.set_reduce_motion(true);
    let row = panel_rects(&harness, "Home")[0];
    let grab = row.center();
    press(&mut harness, grab);
    let to = grab + egui::vec2(0.0, 0.7 * row.height());
    harness.event(egui::Event::PointerMoved(to));
    harness.step();
    harness.step();
    let documents = top_of(&harness, "Documents");
    assert!((documents - row.top()).abs() < 0.6, "{documents}");
    let home = top_of(&harness, "Home");
    assert!((home - row.top() - 0.7 * row.height()).abs() < 0.6);
    release(&mut harness, to);
    harness.step();
    assert_eq!(places(&harness)[..2], ["Documents", "Home"]);
}

/// A folder dragged in from a file list opens the gap, which closes when
/// the drag leaves the list; dropped, its row is in it.
#[test]
fn a_folder_dragged_over_the_places_opens_the_gap_it_lands_in() {
    let dir = tree();
    let sub = dir.path().join("incoming");
    fs::create_dir(&sub).unwrap_or_else(|e| panic!("{e}"));
    let (mut harness, _fake) = harness(dir.path());
    let table = pane_rect(&harness);
    let from = harness
        .query_all_by_label("incoming")
        .map(|n| n.rect().center())
        .find(|at| table.contains(*at))
        .unwrap_or_else(|| panic!("no row"));
    let documents = panel_rects(&harness, "Documents")[0];
    let machine = panel_rects(&harness, "This machine")[0];
    let height = documents.height();
    let near = |a: f32, b: f32| (a - b).abs() < 0.6;
    press(&mut harness, from);
    let over = documents.center() - egui::vec2(0.0, 6.0);
    hold_at(&mut harness, from, over);
    assert!(near(
        top_of(&harness, "Documents"),
        documents.top() + height
    ));
    // What is under the list makes way too.
    assert!(near(
        top_of(&harness, "This machine"),
        machine.top() + height
    ));
    // Out of the list: closed again.
    hold_at(&mut harness, over, from);
    assert!(near(top_of(&harness, "Documents"), documents.top()));
    hold_at(&mut harness, from, over);
    release(&mut harness, over);
    harness.step();
    assert_eq!(places(&harness)[1], "incoming");
    let landed = panel_rects(&harness, "incoming");
    assert!(
        near(landed[0].top(), documents.top()),
        "{landed:?} {documents:?}"
    );
    assert!(near(
        top_of(&harness, "Documents"),
        documents.top() + height
    ));
    slid(&mut harness);
    assert!(near(
        top_of(&harness, "This machine"),
        machine.top() + height
    ));
}

/// In a panel too short for the list the panel scrolls while the row is
/// held at its edge.
#[test]
fn a_place_held_at_the_edge_scrolls_a_short_panel() {
    let dir = tree();
    let (mut harness, _fake) = harness(dir.path());
    harness.set_size(egui::vec2(1000.0, 230.0));
    settle(&mut harness);
    let home = panel_rects(&harness, "Home")[0];
    let foot = egui::pos2(home.center().x, 222.0);
    press(&mut harness, home.center());
    hold_at(&mut harness, home.center(), foot);
    for _ in 0..30 {
        harness.step();
    }
    let trash = top_of(&harness, "Trash");
    assert!(trash < 222.0, "the end of the list came into view: {trash}");
    release(&mut harness, foot);
    harness.step();
    assert_eq!(places(&harness).last().map(String::as_str), Some("Home"));
}

/// SPEC.md *Connect…*: the row takes the keyboard like the others and
/// Enter opens its menu with the first entry marked; the kinds stand in
/// their order, each opening its own dialogue.
#[test]
fn connect_offers_every_kind_and_takes_the_keyboard() {
    let dir = tree();
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let extensions: Vec<Arc<dyn Extension>> = vec![
        Arc::new(ext_vfs_s3::S3Extension::new()),
        Arc::new(ext_ssh::SshExtension::new()),
    ];
    let mut harness = harness_with(dir.path(), &fake.config_dir(), fake, extensions);
    // No header offers a kind, and with nothing in them there is none.
    click_row(&mut harness, "This machine", egui::PointerButton::Secondary);
    card_entries(&harness, &["Open in new tab"]);
    assert!(harness.query_by_label("Network share").is_none());
    close_menu(&mut harness);

    click_row(&mut harness, "Connect…", egui::PointerButton::Primary);
    let kinds = ["Network share", "SSH server", "Amazon S3"];
    let rects = card_entries(&harness, &kinds);
    let row = panel_rects(&harness, "Connect…")[0];
    assert!(rects.is_sorted_by(|a, b| a.top() < b.top()), "{rects:?}");
    assert!(rects[2].bottom() <= row.top() + 1.0, "over the row");
    harness.get_by_label("Amazon S3").click();
    harness.step();
    harness.step();
    let title = |h: &Harness<'_, RickUi>| {
        let dialog = h.state().side_panel_state().connection.as_ref();
        dialog.map(|dialog| dialog.title.clone())
    };
    assert_eq!(title(&harness).as_deref(), Some("S3"));
    harness.key_press(egui::Key::Escape);
    harness.step();
    harness.step();

    // By the keyboard, from the row above it.
    click_row(&mut harness, "This machine", egui::PointerButton::Secondary);
    close_menu(&mut harness);
    assert!(harness.state().side_panel_focused());
    harness.key_press(egui::Key::ArrowDown);
    harness.step();
    harness.key_press(egui::Key::Enter);
    for _ in 0..3 {
        harness.step();
    }
    card_entries(&harness, &kinds);
    harness.key_press(egui::Key::ArrowDown);
    harness.step();
    harness.key_press(egui::Key::Enter);
    harness.step();
    harness.step();
    assert_eq!(title(&harness).as_deref(), Some("SSH"));
}

/// Holding a folder at the edge goes on to the places out of view, as far
/// as the list goes, and what is out of view opens no gap.
#[test]
fn a_folder_held_at_the_edge_scrolls_a_short_panel_to_its_ends() {
    let dir = tree();
    fs::create_dir(dir.path().join("incoming")).unwrap_or_else(|e| panic!("{e}"));
    let (mut harness, _fake) = harness(dir.path());
    harness.set_size(egui::vec2(1000.0, 230.0));
    settle(&mut harness);
    let table = pane_rect(&harness);
    let from = harness
        .query_all_by_label("incoming")
        .map(|n| n.rect().center())
        .find(|at| table.contains(*at))
        .unwrap_or_else(|| panic!("no row"));
    let home = panel_rects(&harness, "Home")[0];
    let foot = egui::pos2(home.center().x, 222.0);
    press(&mut harness, from);
    hold_at(&mut harness, from, foot);
    for _ in 0..40 {
        harness.step();
    }
    let trash = top_of(&harness, "Trash");
    assert!(trash < 222.0, "down to the last place: {trash}");
    let head = egui::pos2(home.center().x, home.top() + 4.0);
    hold_at(&mut harness, foot, head);
    for _ in 0..40 {
        harness.step();
    }
    let top = top_of(&harness, "Home");
    assert!(
        (top - home.top()).abs() < home.height() + 0.6,
        "back: {top}"
    );
    let before = places(&harness);
    // Over the title row: not the list any more.
    let above = egui::pos2(home.center().x, 6.0);
    hold_at(&mut harness, head, above);
    release(&mut harness, above);
    settle(&mut harness);
    assert_eq!(places(&harness), before);
}

/// The menu of *Connect…* stays with its row when a drive appears above it
/// meanwhile, and the keyboard is not lost to a menu nobody sees.
#[test]
fn the_menu_of_connect_stays_open_when_a_drive_appears() {
    let dir = tree();
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let stick = |name: &str| platform::UnmountedVolume {
        name: name.into(),
        device: format!("/dev/{name}"),
        kind: platform::VolumeKind::Removable,
        fs_type: "vfat".into(),
        size: Some(32 << 30),
    };
    fake.set_unmounted(vec![stick("ONE")]);
    let extensions: Vec<Arc<dyn Extension>> = vec![Arc::new(ext_vfs_s3::S3Extension::new())];
    let mut harness = harness_with(dir.path(), &fake.config_dir(), fake.clone(), extensions);
    assert!(step_until(&mut harness, Duration::from_secs(6), |h| {
        !panel_rects(h, "ONE").is_empty()
    }));
    click_row(&mut harness, "Connect…", egui::PointerButton::Primary);
    harness.step();
    harness.get_by_label("Amazon S3");
    fake.set_unmounted(vec![stick("ONE"), stick("TWO")]);
    assert!(step_until(&mut harness, Duration::from_secs(6), |h| {
        !panel_rects(h, "TWO").is_empty()
    }));
    harness.step();
    harness.get_by_label("Amazon S3");
    harness.key_press(egui::Key::Escape);
    harness.step();
    harness.step();
    assert!(harness.query_by_label("Amazon S3").is_none());
    assert!(!egui::Popup::is_any_open(&harness.ctx), "nothing is open");
}
