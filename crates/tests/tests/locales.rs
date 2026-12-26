//! Acceptance (issue 24, localisation): every key of every German file
//! exists in the English one beside it, for the kernel's `locales/` and
//! every plugin's; the string-literal check passes over the egui UI; and
//! switching the language setting re-labels the Settings screen and the
//! context menu's actions without a restart, English coming back the same
//! way.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use app::{App, Config};
use ext::platform::{ConfigDir as _, Fake};
use model::SettingsChange;
use tests::local;

/// The repository root: two directories above this crate.
fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap_or_else(|e| panic!("{e}"))
}

/// The message keys of a Fluent file: the identifiers before `=` at the
/// start of a line, comments and blank lines skipped.
fn keys(path: &Path) -> BTreeSet<String> {
    fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
        .lines()
        .filter(|line| !line.starts_with('#') && !line.starts_with(' '))
        .filter_map(|line| {
            let (key, _) = line.split_once('=')?;
            let key = key.trim();
            (!key.is_empty()).then(|| key.to_owned())
        })
        .collect()
}

/// Every `locales/` directory of the repository: the kernel's and the
/// plugins'.
fn locale_dirs() -> Vec<PathBuf> {
    let root = repo();
    let mut dirs = vec![root.join("locales")];
    for entry in fs::read_dir(root.join("crates")).unwrap_or_else(|e| panic!("{e}")) {
        let dir = entry
            .unwrap_or_else(|e| panic!("{e}"))
            .path()
            .join("locales");
        if dir.is_dir() {
            dirs.push(dir);
        }
    }
    dirs
}

#[test]
fn every_key_of_every_german_file_exists_in_its_english_one() {
    let mut checked = 0;
    for dir in locale_dirs() {
        let en = dir.join("en.ftl");
        assert!(en.is_file(), "{} has no en.ftl", dir.display());
        let english = keys(&en);
        assert!(!english.is_empty(), "{} is empty", en.display());
        for entry in fs::read_dir(&dir).unwrap_or_else(|e| panic!("{e}")) {
            let path = entry.unwrap_or_else(|e| panic!("{e}")).path();
            if path.extension().is_none_or(|e| e != "ftl") || path == en {
                continue;
            }
            let other = keys(&path);
            let missing: Vec<&String> = other.difference(&english).collect();
            assert!(
                missing.is_empty(),
                "{} has keys {missing:?} that {} lacks",
                path.display(),
                en.display()
            );
            checked += 1;
        }
    }
    assert!(
        checked >= 2,
        "the kernel and at least one plugin have a German file"
    );
}

#[test]
fn the_string_literal_check_passes_over_the_egui_ui() {
    let root = repo();
    let output = Command::new("python3")
        .arg(root.join(".github/scripts/check-strings.py"))
        .arg("--root")
        .arg(&root)
        .output();
    let output = match output {
        Ok(output) => output,
        Err(error) => {
            eprintln!("python3 is not available ({error}); the check is not run here");
            return;
        }
    };
    assert!(
        output.status.success(),
        "check-strings failed:\n{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

/// A text put together in code is found too, and what only developers read
/// is not.
#[test]
fn the_string_literal_check_finds_a_text_put_together_in_code() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let source = r#"
fn found(n: usize) -> String { format!("{n} items selected") }
fn also() -> Option<String> { Some("not on this machine".to_owned()) }
// "a comment with words"
fn quiet(n: usize) { tracing::warn!(n, "a line of the log"); }
fn id(n: usize) -> String { format!("preview-page-{n}") }
fn looked_up() -> String { t!("items-selected") }
"#;
    fs::write(dir.path().join("sample.rs"), source).unwrap_or_else(|e| panic!("{e}"));
    let output = Command::new("python3")
        .arg(repo().join(".github/scripts/check-strings.py"))
        .arg("--root")
        .arg(dir.path())
        .arg("sample.rs")
        .output();
    let Ok(output) = output else {
        eprintln!("python3 is not available; the check is not run here");
        return;
    };
    let found = String::from_utf8_lossy(&output.stdout);
    let lines: Vec<&str> = found
        .lines()
        .filter_map(|line| line.split(':').nth(1))
        .collect();
    assert_eq!(lines, ["2", "3"], "{found}");
    assert!(!output.status.success());
}

/// The places Rick starts with, its own locations and the names of the
/// commands follow the language, back and forth.
#[test]
fn places_locations_and_commands_follow_the_language() {
    use egui_kittest::kittest::Queryable as _;

    if !tests::alone("locales::places_locations_and_commands_follow_the_language") {
        return;
    }

    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let host = Arc::new(ui_egui::EguiHost::new());
    let app = App::new(Config {
        platform: fake.clone(),
        ui: host.clone(),
        extensions: Vec::new(),
        config_dir: Some(fake.config_dir()),
        start: Some(vfs_rick::Virtual::Trash.location()),
    });
    let mut harness = egui_kittest::Harness::builder()
        .with_size(egui::vec2(1400.0, 900.0))
        .with_step_dt(0.05)
        .build_eframe(move |cc| ui_egui::RickUi::new(app, host, &cc.egui_ctx));
    let mut file = None;
    for (language, places, trash, command, edit) in [
        (
            "en",
            ["Documents", "Recent"],
            "Trash",
            "Invert selection",
            "Edit…",
        ),
        (
            "de",
            ["Dokumente", "Zuletzt verwendet"],
            "Papierkorb",
            "Auswahl umkehren",
            "Bearbeiten…",
        ),
        (
            "en",
            ["Documents", "Recent"],
            "Trash",
            "Invert selection",
            "Edit…",
        ),
    ] {
        harness.state_mut().app_mut().handle(
            app::Command::Settings(SettingsChange::Language(Some(language.to_owned()))),
            &mut Vec::new(),
        );
        harness.run_steps(3);
        for place in places {
            assert!(harness.query_by_label(place).is_some(), "{place}");
        }
        // The place, the tab and the path bar, all three.
        let painted = texts(&harness);
        let named = painted.iter().filter(|(text, _)| text == trash).count();
        assert_eq!(named, 3, "{trash}: {painted:?}");
        let rows = ui_egui::keys::rows(harness.state().app().registry(), &|_| None);
        assert!(rows.iter().any(|row| row.label == command), "{command}");
        // The file of the places keeps the names it was written with.
        let titles: Vec<String> = harness
            .state()
            .app()
            .model()
            .places
            .rows()
            .iter()
            .map(|place| place.title.clone())
            .collect();
        assert!(titles.contains(&"Documents".to_owned()), "{titles:?}");
        assert_eq!(*file.get_or_insert_with(|| titles.clone()), titles);
        // Nor does the place's own dialogue write the name it shows.
        let row = harness.get_by_label(places[0]).rect().center();
        for pressed in [true, false] {
            harness.event(egui::Event::PointerMoved(row));
            harness.event(egui::Event::PointerButton {
                pos: row,
                button: egui::PointerButton::Secondary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
            harness.step();
        }
        harness.run_steps(3);
        harness.get_by_label_contains(edit).click();
        harness.run_steps(3);
        harness.get_by_label("OK").click();
        harness.run_steps(3);
        assert!(
            harness.query_by_label("OK").is_none(),
            "the dialogue closed"
        );
    }
}

#[test]
fn switching_the_language_relabels_the_settings_screen_and_the_menus_live() {
    use egui_kittest::kittest::Queryable as _;

    // The language is one for the whole process: German here would be
    // German in every window the other tests draw meanwhile, and their
    // windows opening would set it back under this one.
    if !tests::alone(
        "locales::switching_the_language_relabels_the_settings_screen_and_the_menus_live",
    ) {
        return;
    }

    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let host = Arc::new(ui_egui::EguiHost::new());
    let app = App::new(Config {
        platform: fake.clone(),
        ui: host.clone(),
        extensions: Vec::new(),
        config_dir: Some(fake.config_dir()),
        start: Some(local(dir.path())),
    });
    let mut harness = egui_kittest::Harness::builder()
        .with_size(egui::vec2(1400.0, 900.0))
        .with_step_dt(0.05)
        .build_eframe(move |cc| ui_egui::RickUi::new(app, host, &cc.egui_ctx));
    let deadline = Instant::now() + Duration::from_secs(30);
    while harness.state().app().is_busy() {
        harness.step();
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
    harness.step();
    // English to begin with, whatever the machine speaks: the Settings
    // window and a core action.
    harness.state_mut().app_mut().handle(
        app::Command::Settings(SettingsChange::Language(Some("en".to_owned()))),
        &mut Vec::new(),
    );
    harness.state_mut().open_settings();
    harness.step();
    harness.step();
    assert!(
        harness.query_by_label("Appearance").is_some(),
        "the Settings window in English"
    );
    let copy = harness
        .state()
        .app()
        .registry()
        .actions()
        .iter()
        .find(|a| a.id().0 == "core.copy")
        .map(|a| a.label().get());
    assert_eq!(copy.as_deref(), Some("Copy"));

    // German, through the setting, without a restart.
    harness.state_mut().app_mut().handle(
        app::Command::Settings(SettingsChange::Language(Some("de".to_owned()))),
        &mut Vec::new(),
    );
    harness.step();
    harness.step();
    assert!(
        harness.query_by_label("Erscheinungsbild").is_some(),
        "the Settings window in German"
    );
    assert!(harness.query_by_label("Appearance").is_none());
    assert!(
        harness.query_by_label("Sprache").is_some(),
        "the language row itself"
    );
    let copy = harness
        .state()
        .app()
        .registry()
        .actions()
        .iter()
        .find(|a| a.id().0 == "core.copy")
        .map(|a| a.label().get());
    assert_eq!(
        copy.as_deref(),
        Some("Kopieren"),
        "the context menu's actions follow"
    );
    assert_eq!(
        harness.state().app().model().settings.language.as_deref(),
        Some("de")
    );

    // And back.
    harness.state_mut().app_mut().handle(
        app::Command::Settings(SettingsChange::Language(Some("en".to_owned()))),
        &mut Vec::new(),
    );
    harness.step();
    harness.step();
    assert!(harness.query_by_label("Appearance").is_some());
}

/// Every text the last frame painted, with the rectangle it covers.
fn texts(harness: &egui_kittest::Harness<'_, ui_egui::RickUi>) -> Vec<(String, egui::Rect)> {
    fn walk(shape: &egui::Shape, found: &mut Vec<(String, egui::Rect)>) {
        match shape {
            egui::Shape::Text(text) => {
                let rect = text.galley.rect.translate(text.pos.to_vec2());
                found.push((text.galley.job.text.clone(), rect));
            }
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| walk(shape, found)),
            _ => {}
        }
    }
    let mut found = Vec::new();
    for clipped in &harness.output().shapes {
        walk(&clipped.shape, &mut found);
    }
    found
}

/// Runs a job and returns its count as the title row and the drawer say it.
fn counts_of_a_running_job(
    harness: &mut egui_kittest::Harness<'_, ui_egui::RickUi>,
) -> Vec<String> {
    let (done, wait) = runtime::watch::channel(false);
    harness
        .state()
        .app()
        .jobs()
        .clone()
        .spawn_named("job", move |_| {
            let mut wait = wait;
            async move {
                let _ = wait.changed().await;
                Ok::<(), types::Error>(())
            }
        });
    let deadline = Instant::now() + Duration::from_secs(30);
    let counts = loop {
        harness.step();
        let painted = texts(harness);
        let counts: Vec<String> = painted
            .into_iter()
            .map(|(text, _)| text)
            .filter(|text| text.ends_with(" laufen") || text.ends_with(" running"))
            .collect();
        if counts.len() == 2 {
            break counts;
        }
        assert!(Instant::now() < deadline, "{counts:?}");
        std::thread::sleep(Duration::from_millis(5));
    };
    let _ = done.send(true);
    counts
}

/// The file list and its menus say in German what they have German words
/// for, and a label longer than its menu row ends before the switch.
#[test]
fn the_file_list_and_its_menus_are_in_german() {
    use egui_kittest::kittest::Queryable as _;

    if !tests::alone("locales::the_file_list_and_its_menus_are_in_german") {
        return;
    }

    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    fs::create_dir(dir.path().join("sub")).unwrap_or_else(|e| panic!("{e}"));
    fs::write(dir.path().join("Makefile"), "all:\n").unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let host = Arc::new(ui_egui::EguiHost::new());
    let app = App::new(Config {
        platform: fake.clone(),
        ui: host.clone(),
        extensions: vec![Arc::new(ext_action_compress::CompressExtension::new())],
        config_dir: Some(fake.config_dir()),
        start: Some(local(dir.path())),
    });
    let mut harness = egui_kittest::Harness::builder()
        .with_size(egui::vec2(1400.0, 900.0))
        .with_step_dt(0.05)
        .build_eframe(move |cc| ui_egui::RickUi::new(app, host, &cc.egui_ctx));
    harness.state_mut().app_mut().handle(
        app::Command::Settings(SettingsChange::Language(Some("de".to_owned()))),
        &mut Vec::new(),
    );
    let deadline = Instant::now() + Duration::from_secs(30);
    while harness.state().app().is_busy() || harness.query_by_label("Makefile").is_none() {
        harness.step();
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
    harness.step();
    let painted = texts(&harness);
    let shows = |text: &str| painted.iter().any(|(t, _)| t.starts_with(text));
    for text in ["Ordner", "Datei", "Heute "] {
        assert!(shows(text), "{text}: {painted:?}");
    }
    assert!(!shows("Today") && !shows("Folder"), "{painted:?}");
    // As the paste-conflict dialogue writes a date.
    let now = std::time::SystemTime::now();
    assert!(ui_egui::format::brief(Some(now), now).starts_with("Heute "));

    let row = harness.get_by_label("Makefile").rect().center();
    harness.event(egui::Event::PointerMoved(row));
    harness.step();
    for pressed in [true, false] {
        harness.event(egui::Event::PointerButton {
            pos: row,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: egui::Modifiers::default(),
        });
        harness.step();
    }
    harness.run_steps(3);
    for entry in ["Im Editor öffnen", "Komprimieren"] {
        assert!(
            harness.query_by_label_contains(entry).is_some(),
            "{entry} in the menu"
        );
    }
    harness.key_press(egui::Key::Escape);
    harness.run_steps(3);

    harness.get_by_label("Ansichtsoptionen").click();
    harness.run_steps(3);
    let label = "Versteckte Dateien anzeigen";
    let row = harness
        .get_by_role_and_label(egui::accesskit::Role::CheckBox, label)
        .rect();
    let painted = texts(&harness);
    let (_, text) = painted
        .iter()
        .find(|(text, rect)| text == label && row.contains(rect.center()))
        .unwrap_or_else(|| panic!("{painted:?}"));
    // The switch is 32 px wide and 10 px from the row's end.
    assert!(
        text.right() < row.right() - 10.0 - 32.0,
        "{text:?} in {row:?}"
    );

    assert_eq!(
        counts_of_a_running_job(&mut harness),
        ["1 laufen", "1 laufen"]
    );
}
