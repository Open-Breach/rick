//! Acceptance (issue 24, localisation): the German file beside every
//! English one, the kernel's `locales/` and every plugin's, has the same
//! keys; the string-literal check passes over the egui UI; and
//! switching the language setting re-labels the Settings screen and the
//! context menu's actions without a restart, English coming back the same
//! way.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use app::{App, Config};
use model::SettingsChange;
use platform::{ConfigDir as _, Fake};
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

/// The arguments a Fluent file's messages take, by the message's key.
fn arguments(path: &Path) -> BTreeMap<String, BTreeSet<String>> {
    let mut found: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut key = String::new();
    let text = fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let lines = text.lines().filter(|line| !line.is_empty());
    for line in lines.filter(|line| !line.starts_with('#')) {
        if let Some((name, _)) = line.split_once(" =")
            && !line.starts_with([' ', '}'])
        {
            name.clone_into(&mut key);
        }
        let names = line.split('$').skip(1).map(|rest| {
            let name = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
            rest.split(|c| !name(c)).next().unwrap_or("").to_owned()
        });
        found.entry(key.clone()).or_default().extend(names);
    }
    found
}

/// The kernel and every plugin have a German file, with a message for each
/// English one and no other, taking the same arguments.
#[test]
fn every_text_has_german() {
    for dir in locale_dirs() {
        let (en, de) = (dir.join("en.ftl"), dir.join("de.ftl"));
        assert!(en.is_file(), "{} has no en.ftl", dir.display());
        assert!(de.is_file(), "{} has no de.ftl", dir.display());
        let (english, german) = (keys(&en), keys(&de));
        assert!(!english.is_empty(), "{} is empty", en.display());
        let missing: Vec<&String> = english.difference(&german).collect();
        assert!(missing.is_empty(), "{} lacks {missing:?}", de.display());
        let more: Vec<&String> = german.difference(&english).collect();
        assert!(more.is_empty(), "{} lacks {more:?}", en.display());
        assert_eq!(arguments(&en), arguments(&de), "{}", dir.display());
    }
}

/// All files of a language end up in one lookup, where a key given twice
/// takes the later message: no two files share a key.
#[test]
fn no_two_files_share_a_key() {
    let mut owners: BTreeMap<String, PathBuf> = BTreeMap::new();
    for dir in locale_dirs() {
        for key in keys(&dir.join("en.ftl")) {
            if let Some(other) = owners.insert(key.clone(), dir.clone()) {
                panic!("{key} is in {} and {}", other.display(), dir.display());
            }
        }
    }
}

/// Every plugin registers both languages, and names and describes itself
/// in them; the English is what its manifest says.
#[test]
fn every_plugin_names_itself_in_german() {
    let host = platform::lend(Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}"))));
    for (krate, extension) in tests::readme::extensions() {
        let mut registry = ext::Registry::with_host(Arc::clone(&host));
        extension
            .register(&mut registry)
            .unwrap_or_else(|e| panic!("{krate}: {e}"));
        let files = registry.translation_files();
        let languages: BTreeSet<&str> = files.iter().map(|(language, _)| *language).collect();
        assert_eq!(languages, BTreeSet::from(["de", "en"]), "{krate}");
        let manifest = extension.manifest();
        for (what, said) in [
            ("name", manifest.name),
            ("description", manifest.description),
        ] {
            if said.is_empty() {
                continue;
            }
            let key = format!("plugin-{}-{what} = ", manifest.id.0);
            for (language, source) in files {
                let text = source.lines().find_map(|line| line.strip_prefix(&key));
                match *language {
                    "en" => assert_eq!(text, Some(said), "{krate}"),
                    _ => assert!(text.is_some(), "{krate}: no {key}in {language}"),
                }
            }
        }
    }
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
            .filter(|text| text.ends_with(" läuft") || text.ends_with(" running"))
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
        ["1 läuft", "1 läuft"]
    );
}

/// In German a size has a decimal comma, in the file list and in what a
/// plugin writes, and the names Rick proposes for a new folder, a new file
/// and a duplicate are German ones.
#[test]
fn sizes_and_proposed_names_are_in_german() {
    use ui_egui::Intent;

    if !tests::alone("locales::sizes_and_proposed_names_are_in_german") {
        return;
    }

    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    fs::write(dir.path().join("big.bin"), vec![7; 1_300_000]).unwrap_or_else(|e| panic!("{e}"));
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
    harness.state_mut().app_mut().handle(
        app::Command::Settings(SettingsChange::Language(Some("de".to_owned()))),
        &mut Vec::new(),
    );
    let pane = harness.state().app().model().focused;
    let lists = |harness: &mut egui_kittest::Harness<'_, ui_egui::RickUi>, text: &str| {
        let deadline = Instant::now() + Duration::from_secs(30);
        while !texts(harness).iter().any(|(painted, _)| painted == text) {
            harness.step();
            assert!(Instant::now() < deadline, "{text}: {:?}", texts(harness));
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    lists(&mut harness, "big.bin");
    lists(&mut harness, "1,2 MiB");
    assert_eq!(ext_preview_text::format_size(1_300_000), "1,2 MiB");
    assert_eq!(ext_preview_3d::millimetres(12.5), "12,5");
    assert_eq!(ext_preview_3d::millimetres(10.0), "10");

    // A folder and a file under the names proposed for them.
    for (action, name) in [
        ("core.new_folder", "Neuer Ordner"),
        ("core.new_file", "Neue Datei.txt"),
    ] {
        let action = Intent::Action(ext::ActionId(action));
        harness.state_mut().queue(action, pane);
        harness.run_steps(2);
        harness.key_press(egui::Key::Enter);
        harness.step();
        lists(&mut harness, name);
        assert!(dir.path().join(name).exists(), "{name}");
    }

    // The same file twice over.
    let big = harness
        .state()
        .app()
        .model()
        .active_tab(pane)
        .and_then(|(_, tab)| tab.listing.rows().find(|e| e.name == "big.bin"))
        .map_or_else(|| panic!("no big.bin"), |entry| entry.id);
    for name in ["big (Kopie).bin", "big (Kopie 2).bin"] {
        let change = model::SelectionChange::Set(vec![big]);
        harness
            .state_mut()
            .app_mut()
            .handle(app::Command::Select { pane, change }, &mut Vec::new());
        let duplicate = Intent::Action(ext::ActionId("core.duplicate"));
        harness.state_mut().queue(duplicate, pane);
        lists(&mut harness, name);
    }
}
