//! Acceptance (issue 60, install dialogue): the dialogue's header, the
//! *Install for* control, the *WHAT RICK WILL DO* card, the *Advanced
//! options* disclosure, the footer's note and buttons, and the warning of
//! a missing version.
//!
//! Acceptance (issue 377): a summary row that is cut shows its whole text,
//! the problem included, under the pointer and copies it from its
//! right-click menu; a primary button that is held back says why; and a
//! program built for another machine offers *Install anyway*, which
//! installs it on a click, while a hard problem never offers it.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use ext::ActionId;
use ext_installer::fixtures::{AppImageFixture, Fixture};
use ext_installer::record::Layout;
use model::SelectionChange;
use platform::{Clipboard as _, ConfigDir, Fake};
use tests::local;
use ui_egui::{EguiHost, Intent, RickUi};

fn harness(start: &Path) -> Harness<'static, RickUi> {
    harness_on(start).0
}

/// The harness and the platform under it: its home, where an install
/// lands, and its clipboard.
fn harness_on(start: &Path) -> (Harness<'static, RickUi>, Arc<Fake>) {
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let host = Arc::new(EguiHost::new());
    let app = app::App::new(app::Config {
        platform: fake.clone(),
        ui: host.clone(),
        extensions: vec![Arc::new(ext_installer::InstallerExtension::new())],
        config_dir: Some(fake.config_dir()),
        start: Some(local(start)),
    });
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1200.0, 800.0))
        .build_eframe(move |cc| RickUi::new(app, host, &cc.egui_ctx));
    settle(&mut harness);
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

/// Steps frames until `done` holds, within `limit`.
fn step_until(
    harness: &mut Harness<'_, RickUi>,
    limit: Duration,
    mut done: impl FnMut(&Harness<'_, RickUi>) -> bool,
) -> bool {
    let deadline = Instant::now() + limit;
    while !done(harness) {
        if Instant::now() > deadline {
            return false;
        }
        harness.step();
        std::thread::sleep(Duration::from_millis(5));
    }
    true
}

/// Selects the archive and runs *Install as application…*; the dialogue
/// opens once the archive is read, its header titled `name`.
fn open_dialog(harness: &mut Harness<'_, RickUi>, archive: &str, name: &str) {
    let pane = harness.state().app().model().focused;
    let id = harness
        .state()
        .app()
        .model()
        .active_tab(pane)
        .and_then(|(_, t)| t.rows().find(|e| e.name == archive).map(|e| e.id))
        .unwrap_or_else(|| panic!("no row {archive}"));
    harness.state_mut().app_mut().handle(
        app::Command::Select {
            pane,
            change: SelectionChange::Set(vec![id]),
        },
        &mut Vec::new(),
    );
    settle(harness);
    harness
        .state_mut()
        .queue(Intent::Action(ActionId("installer.install")), pane);
    assert!(
        step_until(harness, Duration::from_secs(15), |h| {
            h.query_by_label("Install for").is_some()
        }),
        "the dialogue opens"
    );
    // A modal takes a few frames to find its size and then its place.
    for _ in 0..8 {
        harness.step();
    }
    harness.get_by_label(name);
}

/// Scrolls the hovered area to its end: a touch-phased wheel, which egui
/// applies at once instead of smoothing it over frames.
fn scroll_to_end(harness: &mut Harness<'_, RickUi>) {
    for (phase, delta) in [
        (egui::TouchPhase::Start, 0.0),
        (egui::TouchPhase::Move, -4000.0),
        (egui::TouchPhase::End, 0.0),
    ] {
        harness.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, delta),
            modifiers: egui::Modifiers::default(),
            phase,
        });
        harness.step();
    }
    harness.step();
}

fn click_at(harness: &mut Harness<'_, RickUi>, at: egui::Pos2) {
    click_with(harness, at, egui::PointerButton::Primary);
}

fn click_with(harness: &mut Harness<'_, RickUi>, at: egui::Pos2, button: egui::PointerButton) {
    harness.event(egui::Event::PointerMoved(at));
    harness.step();
    for pressed in [true, false] {
        harness.event(egui::Event::PointerButton {
            pos: at,
            button,
            pressed,
            modifiers: egui::Modifiers::default(),
        });
        harness.step();
    }
    harness.step();
}

/// One move to `at`, then the pointer rests: egui shows a tooltip after
/// its delay. Steps until the exact label `text` stands `times` in the
/// window; `false` when it never did.
fn rest_until(harness: &mut Harness<'_, RickUi>, at: egui::Pos2, text: &str, times: usize) -> bool {
    harness.hover_at(at);
    let started = Instant::now();
    loop {
        harness.step();
        if count(harness, text) >= times {
            return true;
        }
        if started.elapsed() > Duration::from_secs(5) {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// What a screen reader says of `node`: a label's text is its value.
fn spoken(node: &egui_kittest::Node<'_>) -> String {
    let node = node.accesskit_node();
    node.label().or_else(|| node.value()).unwrap_or_default()
}

/// How often the exact label `text` stands in the window.
fn count(harness: &Harness<'_, RickUi>, text: &str) -> usize {
    harness.query_all_by_label(text).count()
}

/// Replaces the text of the dialogue's field `label` by `text`.
fn fill_field(harness: &mut Harness<'_, RickUi>, label: &str, text: &str) {
    // The dialogue moves when a row comes or goes: let it rest.
    for _ in 0..4 {
        harness.step();
    }
    let row = harness.get_by_label(label).rect();
    click_at(
        harness,
        egui::pos2(row.left() + 128.0 + 80.0, row.center().y),
    );
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.step();
    if text.is_empty() {
        harness.key_press(egui::Key::Backspace);
    } else {
        harness.event(egui::Event::Paste(text.to_owned()));
    }
    harness.step();
    harness.step();
}

/// The AppImage built for another machine, in `dir`: its file name, the
/// name its dialogue is titled with and its app id.
fn other_machines_appimage(dir: &Path) -> (&'static str, String, String) {
    let path = AppImageFixture::WrongArch
        .write(dir)
        .unwrap_or_else(|e| panic!("{e}"));
    let detected = ext_installer::detect::detect(&path).unwrap_or_else(|e| panic!("{e}"));
    (
        AppImageFixture::WrongArch.file_name(),
        detected.name.clone(),
        detected.app_id(),
    )
}

#[test]
fn the_dialogue_has_the_header_the_cards_the_disclosure_and_the_footer() {
    // Install as application is Linux only (specs/ext-installer.md): the
    // action is hidden elsewhere and the dialogue cannot open.
    if !ext_installer::supported() {
        return;
    }
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    Fixture::GuiWithDesktop
        .write(dir.path())
        .unwrap_or_else(|e| panic!("{e}"));
    let archive = Fixture::GuiWithDesktop.file_name();
    let mut harness = harness(dir.path());
    open_dialog(&mut harness, archive, "Fixture GUI");
    // The header's secondary line is the version; the fields, the
    // segmented control with *Just me* chosen, the caps heading over the
    // effects and the first effect.
    harness.get_by_label("1.5.0");
    for label in ["Name", "App id", "Version", "Install for", "Kind", "Icon"] {
        harness.get_by_label(label);
    }
    harness.get_by_role_and_label(egui::accesskit::Role::RadioButton, "Just me");
    harness.get_by_role_and_label(egui::accesskit::Role::RadioButton, "All users");
    harness.get_by_label("WHAT RICK WILL DO");
    harness.get_by_label_contains("App files ·");
    // The footer: the archive's name, Cancel and the primary.
    harness.get_by_label(&format!("Archive: {archive}"));
    harness.get_by_label("Cancel");
    harness.get_by_role_and_label(egui::accesskit::Role::Button, "Install");
    // Advanced options is collapsed: its rows appear on a click. The body
    // scrolls, so the card is brought into view first.
    assert!(harness.query_by_label("Category (GUI)").is_none());
    let body = harness.get_by_label("Install for").rect().center();
    harness.event(egui::Event::PointerMoved(body));
    harness.step();
    scroll_to_end(&mut harness);
    let advanced = harness
        .get_by_role_and_label(egui::accesskit::Role::CheckBox, "Advanced options")
        .rect()
        .center();
    click_at(&mut harness, advanced);
    harness.get_by_label("Category (GUI)");
    harness.get_by_label("Expected SHA-256");
    // Escape cancels: the dialogue goes and nothing was installed.
    harness.key_press(egui::Key::Escape);
    harness.step();
    harness.step();
    assert!(harness.query_by_label("Install for").is_none());
}

#[test]
fn a_missing_version_warns_under_the_field() {
    // Install as application is Linux only (specs/ext-installer.md): the
    // action is hidden elsewhere and the dialogue cannot open.
    if !ext_installer::supported() {
        return;
    }
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    Fixture::Tarbomb
        .write(dir.path())
        .unwrap_or_else(|e| panic!("{e}"));
    let archive = Fixture::Tarbomb.file_name();
    let mut harness = harness(dir.path());
    open_dialog(&mut harness, archive, "tarbomb");
    harness.get_by_label("Couldn't read the version from the archive — please enter it.");
    harness.get_by_label("?");
    harness.key_press(egui::Key::Escape);
    harness.step();
}

/// Issue 377, the case that raised it: the install dialogue on an AppImage
/// built for another machine. The *AppImage* row is cut and stays one
/// line; its whole text, the reason included, is its accessible name, its
/// tooltip and what the copy button at its end and *Copy* in its
/// right-click menu put on the clipboard. The dropdowns keep the width of
/// their fields. The footer keeps its note and offers the caution button
/// *Install anyway* in the primary's place, with the reason on a line of
/// its own above the buttons. Enter does not choose it; a click does, and
/// the app is installed.
// One dialogue, opened once and followed to the install.
#[allow(clippy::too_many_lines)]
#[test]
fn an_appimage_of_another_machine_shows_why_and_installs_anyway_on_a_click() {
    if !ext_installer::supported() {
        return;
    }
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let (file, name, id) = other_machines_appimage(dir.path());
    let (mut harness, fake) = harness_on(dir.path());
    let layout = Layout::user(&*platform::lend(fake.clone())).unwrap_or_else(|e| panic!("{e}"));
    open_dialog(&mut harness, file, &name);

    // The row: one line of the card, its name the whole text.
    let row = harness.get_by_label_contains("AppImage ·");
    let said = spoken(&row);
    let row = row.rect();
    let whole = said
        .strip_prefix("AppImage · ")
        .unwrap_or_else(|| panic!("{said}"))
        .to_owned();
    assert!(
        whole.contains("copied as it is; nothing in it is run — this AppImage is built for"),
        "{whole}"
    );
    assert!(whole.contains("; this machine is "), "{whole}");
    assert!((row.height() - 30.0).abs() < 0.5, "one line: {row:?}");
    assert!(row.width() < ui_egui::dialog::FORM_WIDTH, "{row:?}");
    // Under the pointer: the whole of it.
    assert_eq!(count(&harness, &whole), 0);
    assert!(
        rest_until(&mut harness, row.center(), &whole, 1),
        "the tooltip is the whole text"
    );
    // The copy button at the row's end, as every row has one.
    let button = harness
        .get_by_role_and_label(egui::accesskit::Role::Button, "Copy AppImage")
        .rect();
    assert!(row.right() <= button.left(), "{row:?} {button:?}");
    harness.get_by_role_and_label(egui::accesskit::Role::Button, "Copy Mode");
    click_at(&mut harness, button.center());
    assert_eq!(fake.text().ok().flatten().as_deref(), Some(whole.as_str()));
    // Copy, from the right-click menu.
    fake.set_text("something else")
        .unwrap_or_else(|e| panic!("{e}"));
    click_with(&mut harness, row.center(), egui::PointerButton::Secondary);
    let copy = harness.get_by_label("Copy").rect().center();
    click_at(&mut harness, copy);
    assert_eq!(fake.text().ok().flatten().as_deref(), Some(whole.as_str()));
    harness.get_by_label("Install for");

    // The dropdowns are as wide as their fields, each of them.
    let combos: Vec<egui::Rect> = harness
        .get_all_by_role(egui::accesskit::Role::ComboBox)
        .map(|combo| combo.rect())
        .collect();
    assert!(combos.len() >= 2, "Kind and Icon: {combos:?}");
    for combo in &combos {
        assert!((combo.left() - combos[0].left()).abs() < 0.5, "{combos:?}");
        assert!(
            (combo.right() - combos[0].right()).abs() < 0.5,
            "{combos:?}"
        );
        assert!(combo.right() <= button.right() + 24.0, "{combos:?}");
    }

    // The footer: the note, Cancel and Install anyway; no Install. Above
    // the buttons, on its own line, what Install anyway overrides.
    let note = harness.get_by_label(&format!("AppImage: {file}")).rect();
    harness.get_by_label("Cancel");
    let anyway = harness
        .get_by_role_and_label(egui::accesskit::Role::Button, "Install anyway")
        .rect();
    let reason = harness.get_by_label_contains("This AppImage is built for");
    assert!(
        spoken(&reason).contains("; this machine is "),
        "{}",
        spoken(&reason)
    );
    let reason = reason.rect();
    assert!(reason.bottom() <= anyway.top(), "{reason:?} {anyway:?}");
    assert!(reason.bottom() <= note.top(), "{reason:?} {note:?}");
    assert!(reason.top() >= row.bottom(), "under the body");
    assert!(
        harness
            .query_by_role_and_label(egui::accesskit::Role::Button, "Install")
            .is_none()
    );
    // Enter in a field is the primary button, which this is not.
    fill_field(&mut harness, "Name", &name);
    harness.key_press(egui::Key::Enter);
    for _ in 0..4 {
        harness.step();
    }
    settle(&mut harness);
    harness.get_by_label("Install for");
    assert!(!layout.app_dir(&id).exists(), "Enter installed it");

    // An empty name beside it is a hard problem: the reason, and no way
    // round it.
    fill_field(&mut harness, "Name", "");
    assert!(harness.query_by_label("Install anyway").is_none());
    assert!(
        harness
            .get_by_role_and_label(egui::accesskit::Role::Button, "Install")
            .accesskit_node()
            .is_disabled()
    );
    harness.get_by_label_contains("and 1 more");
    assert!(
        harness
            .query_by_label_contains("This AppImage is built for")
            .is_none(),
        "the line belongs to Install anyway"
    );
    fill_field(&mut harness, "Name", &name);

    // The click installs: the dialogue closes and the job runs.
    let anyway = harness
        .get_by_role_and_label(egui::accesskit::Role::Button, "Install anyway")
        .rect()
        .center();
    click_at(&mut harness, anyway);
    assert!(harness.query_by_label("Install for").is_none());
    settle(&mut harness);
    let installed = layout.current(&id).join(format!("{id}.AppImage"));
    assert!(
        step_until(&mut harness, Duration::from_secs(15), |_| installed
            .is_file()),
        "{} is installed",
        installed.display()
    );
}

/// Issue 377, settled 3 and 4: a source archive is a hard problem. The
/// footer says why *Install* is held back, in the note's place, and so
/// does the disabled button under the pointer; *Install anyway* is not
/// offered, and neither Enter nor a click installs. An empty name on a
/// good archive is the same.
#[test]
fn a_hard_problem_says_why_install_is_disabled_and_offers_no_way_round() {
    if !ext_installer::supported() {
        return;
    }
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    for fixture in [Fixture::Source, Fixture::GuiWithDesktop] {
        fixture.write(dir.path()).unwrap_or_else(|e| panic!("{e}"));
    }
    let name_of = |fixture: Fixture| {
        ext_installer::detect::detect(&dir.path().join(fixture.file_name()))
            .unwrap_or_else(|e| panic!("{e}"))
            .name
            .clone()
    };
    let (mut harness, fake) = harness_on(dir.path());
    let layout = Layout::user(&*platform::lend(fake.clone())).unwrap_or_else(|e| panic!("{e}"));

    let archive = Fixture::Source.file_name();
    open_dialog(&mut harness, archive, &name_of(Fixture::Source));
    let reason =
        spoken(&harness.get_by_label_contains("Can't install: This archive contains source code"));
    assert!(
        harness
            .query_by_label(&format!("Archive: {archive}"))
            .is_none(),
        "the reason stands in the note's place"
    );
    assert!(harness.query_by_label("Install anyway").is_none());
    let install = harness.get_by_role_and_label(egui::accesskit::Role::Button, "Install");
    assert!(install.accesskit_node().is_disabled());
    let install = install.rect().center();
    assert_eq!(count(&harness, &reason), 1);
    assert!(
        rest_until(&mut harness, install, &reason, 2),
        "the disabled button says the same under the pointer"
    );
    click_at(&mut harness, install);
    harness.key_press(egui::Key::Enter);
    harness.step();
    harness.step();
    harness.get_by_label("Install for");
    harness.key_press(egui::Key::Escape);
    harness.step();
    harness.step();
    settle(&mut harness);
    assert!(
        fs_names(&layout.apps_root()).is_empty(),
        "nothing was installed"
    );

    // A good archive with its name taken out.
    let archive = Fixture::GuiWithDesktop.file_name();
    open_dialog(&mut harness, archive, &name_of(Fixture::GuiWithDesktop));
    harness.get_by_label(&format!("Archive: {archive}"));
    assert!(
        !harness
            .get_by_role_and_label(egui::accesskit::Role::Button, "Install")
            .accesskit_node()
            .is_disabled()
    );
    fill_field(&mut harness, "Name", "");
    harness.get_by_label("Can't install: the name is empty");
    assert!(harness.query_by_label("Install anyway").is_none());
    assert!(
        harness
            .get_by_role_and_label(egui::accesskit::Role::Button, "Install")
            .accesskit_node()
            .is_disabled()
    );
    harness.key_press(egui::Key::Escape);
    harness.step();
}

/// The names in `dir`; none when it is not there.
fn fs_names(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect()
}
