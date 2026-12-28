//! Acceptance (issue 139, item 10, SPEC.md *Title bar colour*): each of
//! the six presets shows its band in Light and in Dark, the choice
//! survives a restart, and the tab titles and icons on the band meet
//! 4.5:1 and 3:1 in every preset.
//!
//! With it: the setting's card on the Appearance page — *Follow system*,
//! a tile per preset named after it, then *Custom…* with its two colour fields,
//! where a value that is not a colour is not taken — and what the title
//! row draws on a band that does not agree with the scheme.
//!
//! Issue 386: *Follow system* is a tile only while *Follow system
//! colours* is on. Turning the switch off takes the tile away and makes a
//! *Follow system* choice *Dusty rose*; turning it on sets the choice to
//! *Follow system*; and a file with the switch off that names no band, or
//! *Follow system*, reads as *Dusty rose*.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use model::{Rgb, SettingsChange, Theme, TitlebarColour};
use platform::{ConfigDir, Fake};
use tests::local;
use ui_egui::theme::{self, Band, Scheme};
use ui_egui::{EguiHost, RickUi};

/// A window on `start`, sharing `fake` — and so `rick.toml` — with the
/// windows before it.
fn window(fake: &Arc<Fake>, start: &Path) -> Harness<'static, RickUi> {
    let host = Arc::new(EguiHost::new());
    let app = app::App::new(app::Config {
        platform: fake.clone(),
        ui: host.clone(),
        extensions: Vec::new(),
        config_dir: Some(fake.config_dir()),
        start: Some(local(start)),
    });
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1400.0, 900.0))
        .with_pixels_per_point(1.0)
        .build_eframe(move |cc| RickUi::new(app, host, &cc.egui_ctx));
    settle(&mut harness);
    harness
}

fn settle(harness: &mut Harness<'_, RickUi>) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        for _ in 0..3 {
            harness.step();
        }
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

fn steps(harness: &mut Harness<'_, RickUi>) {
    for _ in 0..4 {
        harness.step();
    }
}

fn change(harness: &mut Harness<'_, RickUi>, change: SettingsChange) {
    harness
        .state_mut()
        .app_mut()
        .handle(app::Command::Settings(change), &mut Vec::new());
    steps(harness);
}

/// The band the window draws its title row on, with what sits on it.
fn band(harness: &Harness<'_, RickUi>) -> Band {
    theme::band_of(&harness.ctx)
}

fn click(harness: &mut Harness<'_, RickUi>, role: Role, label: &str) {
    harness.get_by_role_and_label(role, label).click();
    steps(harness);
}

/// The presets with their names and their light and dark value.
const PRESETS: [(TitlebarColour, &str, &str, &str); 6] = [
    (
        TitlebarColour::DustyRose,
        "Dusty rose",
        "#ece0db",
        "#332c2c",
    ),
    (TitlebarColour::WarmGrey, "Warm grey", "#e6e2dc", "#2c2a28"),
    (
        TitlebarColour::SlateTeal,
        "Slate teal",
        "#d9e4e4",
        "#263233",
    ),
    (TitlebarColour::Sage, "Sage", "#dfe6d8", "#283027"),
    (TitlebarColour::Plum, "Plum", "#e4dcea", "#3a2e4a"),
    (TitlebarColour::DarkBand, "Dark band", "#2f3237", "#2f3237"),
];

fn colour(hex: &str) -> egui::Color32 {
    theme::rgb(Rgb::parse(hex).unwrap_or_else(|| panic!("{hex}")))
}

#[test]
fn every_preset_shows_its_band_in_both_schemes_and_survives_a_restart() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = window(&fake, dir.path());

    // Out of the box: Dusty rose, the token's own pair.
    change(&mut harness, SettingsChange::Theme(Theme::Light));
    assert_eq!(band(&harness).fill, Scheme::LIGHT.bg_titlebar);

    for (preset, name, light, dark) in PRESETS {
        change(&mut harness, SettingsChange::TitlebarColour(preset));
        for (scheme, hex) in [(Theme::Light, light), (Theme::Dark, dark)] {
            change(&mut harness, SettingsChange::Theme(scheme));
            let band = band(&harness);
            let at = format!("{name} in {scheme:?}");
            assert_eq!(band.fill, colour(hex), "{at}");
            // The titles of the inactive tabs at 4.5:1 and the icons at
            // 3:1, at rest and under the pointer.
            for (what, fg, bg, floor) in [
                ("title", band.title, band.fill, 4.5),
                ("title on a hovered tab", band.title, band.tab_hover, 4.5),
                ("icon", band.icon, band.fill, 3.0),
                ("icon on a hovered tab", band.icon, band.tab_hover, 3.0),
                ("icon on a hovered button", band.icon, band.hover, 3.0),
                ("search text", band.search_text, band.search_fill, 4.5),
            ] {
                let ratio = theme::contrast(fg, bg);
                assert!(ratio >= floor, "{at}: {what} {ratio:.2}");
            }
            // Only the Dark band disagrees with a scheme: with Light.
            let contrary = preset == TitlebarColour::DarkBand && scheme == Theme::Light;
            assert_eq!(band.contrary, contrary, "{at}");
        }
    }

    // The choice is in rick.toml, and the next start shows it.
    change(
        &mut harness,
        SettingsChange::TitlebarColour(TitlebarColour::Sage),
    );
    change(&mut harness, SettingsChange::Theme(Theme::Light));
    let settings = harness.state().app().settings_path().to_path_buf();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        settle(&mut harness);
        let text = std::fs::read_to_string(&settings).unwrap_or_default();
        // Both, as the last two changes left them: the file is written
        // behind the commands, and with the colour alone it can still
        // hold the scheme of the change before.
        if text.contains("titlebar_colour = \"sage\"") && text.contains("theme = \"light\"") {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the choice was not saved: {text}"
        );
    }
    tests::quit(harness);
    let harness = window(&fake, dir.path());
    assert_eq!(
        harness.state().app().model().settings.titlebar_colour,
        TitlebarColour::Sage
    );
    assert_eq!(band(&harness).fill, colour("#dfe6d8"));
}

#[test]
#[allow(clippy::too_many_lines)]
fn the_setting_is_a_tile_per_preset_and_custom_takes_two_colours() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = window(&fake, dir.path());
    change(&mut harness, SettingsChange::Theme(Theme::Light));
    harness.state_mut().open_settings();
    steps(&mut harness);
    click(&mut harness, Role::RadioButton, "Appearance");
    harness.get_by_label("Title bar colour");
    harness.get_by_label_contains("The band behind the workspace tabs.");

    // *Follow system*, a tile per preset, in the order of the table, then
    // Custom; each is named after its choice, and the default, *Follow
    // system* (issue 362), is the chosen one.
    let mut lefts = Vec::new();
    for name in std::iter::once("Follow system").chain(PRESETS.map(|preset| preset.1)) {
        let tile = harness.get_by_role_and_label(Role::RadioButton, name);
        let chosen = tile.accesskit_node().toggled() == Some(egui::accesskit::Toggled::True);
        assert_eq!(chosen, name == "Follow system", "{name}");
        lefts.push((tile.rect().top(), tile.rect().left()));
    }
    let custom = harness.get_by_role_and_label(Role::RadioButton, "Custom…");
    lefts.push((custom.rect().top(), custom.rect().left()));
    assert!(
        lefts.windows(2).all(|pair| pair[0] < pair[1]),
        "in reading order: {lefts:?}"
    );

    // A click is the choice, and the title row has it at once.
    click(&mut harness, Role::RadioButton, "Plum");
    assert_eq!(
        harness.state().app().model().settings.titlebar_colour,
        TitlebarColour::Plum
    );
    assert_eq!(band(&harness).fill, colour("#e4dcea"));
    let plum = harness.get_by_role_and_label(Role::RadioButton, "Plum");
    assert_eq!(
        plum.accesskit_node().toggled(),
        Some(egui::accesskit::Toggled::True)
    );

    // Custom: two fields appear, one per scheme, starting from the default
    // pair; the band is theirs.
    assert_eq!(
        harness
            .query_all_by_label_contains("Title bar colour, ")
            .count(),
        0
    );
    // With the System accent row (issue 339) the page reaches below the
    // window before Custom is chosen: scroll to the tiles first.
    let over = harness
        .get_by_role_and_label(Role::RadioButton, "Plum")
        .rect()
        .center();
    harness.event(egui::Event::PointerMoved(over));
    harness.step();
    harness.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -400.0),
        phase: egui::TouchPhase::Move,
        modifiers: egui::Modifiers::default(),
    });
    steps(&mut harness);
    steps(&mut harness);
    click(&mut harness, Role::RadioButton, "Custom…");
    assert_eq!(band(&harness).fill, colour("#ece0db"));
    // The two fields are at the foot of the page, which is longer than the
    // window since it has the Date format row: scroll to them.
    let over = harness
        .get_by_role_and_label(Role::RadioButton, "Custom…")
        .rect()
        .center();
    harness.event(egui::Event::PointerMoved(over));
    harness.step();
    harness.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -400.0),
        phase: egui::TouchPhase::Move,
        modifiers: egui::Modifiers::default(),
    });
    steps(&mut harness);
    steps(&mut harness);
    let field = |harness: &Harness<'_, RickUi>, scheme: &str| {
        harness
            .get_by_label(&format!("Title bar colour, {scheme}"))
            .rect()
    };
    let light = field(&harness, "Light");
    let dark = field(&harness, "Dark");
    assert!(light.left() < dark.left() && (light.top() - dark.top()).abs() < 1.0);

    // What is typed is taken once it is a colour, and not before.
    let type_into = |harness: &mut Harness<'_, RickUi>, scheme: &str, text: &str| {
        let label = format!("Title bar colour, {scheme}");
        harness.get_by_label(&label).click();
        steps(harness);
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        harness.step();
        harness.get_by_label(&label).type_text(text);
        steps(harness);
    };
    type_into(&mut harness, "Light", "#12");
    assert_eq!(
        harness.state().app().model().settings.titlebar_custom_light,
        Rgb([0xec, 0xe0, 0xdb]),
        "half a colour is not taken"
    );
    assert_eq!(band(&harness).fill, colour("#ece0db"));
    type_into(&mut harness, "Light", "#1d3a5f");
    assert_eq!(
        harness.state().app().model().settings.titlebar_custom_light,
        Rgb([0x1d, 0x3a, 0x5f])
    );
    // A dark colour of the user's in Light: the row turns to light text.
    let band_now = band(&harness);
    assert_eq!(band_now.fill, colour("#1d3a5f"));
    assert!(band_now.contrary);
    assert_eq!(
        band_now.icon,
        theme::over(egui::Color32::WHITE, 0.90, band_now.fill)
    );
    type_into(&mut harness, "Dark", "#e6e2dc");
    assert_eq!(
        harness.state().app().model().settings.titlebar_custom_dark,
        Rgb([0xe6, 0xe2, 0xdc])
    );
    // And a light one in Dark is the mirror image.
    change(&mut harness, SettingsChange::Theme(Theme::Dark));
    let band_now = band(&harness);
    assert_eq!(band_now.fill, colour("#e6e2dc"));
    assert!(band_now.contrary);
    assert_eq!(band_now.title, theme::over(Band::INK, 0.78, band_now.fill));

    // A preset again: the fields go, the custom pair is kept for later.
    click(&mut harness, Role::RadioButton, "Warm grey");
    assert_eq!(
        harness
            .query_all_by_label_contains("Title bar colour, ")
            .count(),
        0
    );
    assert_eq!(band(&harness).fill, colour("#2c2a28"));
    assert_eq!(
        harness.state().app().model().settings.titlebar_custom_light,
        Rgb([0x1d, 0x3a, 0x5f])
    );
}

/// Matte Black as Omarchy ships it, the keys Rick reads: a dark theme.
const MATTE_BLACK: &str = r##"mode = "dark"
accent = "#e68e0d"
selection = "#2a2a2a"
background = "#121212"
foreground = "#bebebe"
red = "#D35F5F"
yellow = "#b91c1c"
green = "#FFC107"
"##;

/// The switch of the Appearance page.
const SWITCH: &str = "Follow system colours (experimental)";

/// Whether the picker has a tile of this name, and whether it is the
/// chosen one.
fn tile(harness: &Harness<'_, RickUi>, name: &str) -> Option<bool> {
    harness
        .query_by_role_and_label(Role::RadioButton, name)
        .map(|tile| tile.accesskit_node().toggled() == Some(egui::accesskit::Toggled::True))
}

fn choice(harness: &Harness<'_, RickUi>) -> TitlebarColour {
    harness.state().app().model().settings.titlebar_colour
}

fn appearance(harness: &mut Harness<'_, RickUi>) {
    harness.state_mut().open_settings();
    steps(harness);
    click(harness, Role::RadioButton, "Appearance");
}

/// Waits until `rick.toml` holds every one of `needles`.
fn saved(harness: &mut Harness<'_, RickUi>, needles: &[&str]) -> String {
    let path = harness.state().app().settings_path().to_path_buf();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        settle(harness);
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        if needles.iter().all(|needle| text.contains(needle)) {
            return text;
        }
        assert!(Instant::now() < deadline, "not saved: {text}");
    }
}

/// Issue 386, the hand check: the switch off, no *Follow system* tile and
/// *Dusty rose* chosen; Plum picked and the switch on, *Follow system*
/// chosen and the title bar on the desktop theme's band; off again,
/// *Dusty rose*.
#[test]
fn the_switch_takes_the_follow_system_tile_and_sets_the_choice() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let matte = platform::appearance::theme_of_omarchy(MATTE_BLACK, false)
        .unwrap_or_else(|| panic!("the fixture reads"));
    fake.set_theme(Some(matte));
    fake.set_accent(matte.accent);
    let mut harness = window(&fake, dir.path());
    change(&mut harness, SettingsChange::Theme(Theme::Light));
    appearance(&mut harness);

    // On, out of the box: the tile is there, first, and chosen, and the
    // band is the theme's.
    assert_eq!(tile(&harness, "Follow system"), Some(true));
    let first = harness.get_by_role_and_label(Role::RadioButton, "Follow system");
    let second = harness.get_by_role_and_label(Role::RadioButton, "Dusty rose");
    assert!(first.rect().left() < second.rect().left());
    assert_eq!(theme::scheme_of(&harness.ctx).name, "Omarchy");
    let themed = theme::scheme_of(&harness.ctx).bg_titlebar;
    assert_eq!(band(&harness).fill, themed);
    assert_ne!(themed, colour("#332c2c"));

    // Off: no tile, and the choice it was is Dusty rose, in the settings
    // and on the band.
    click(&mut harness, Role::CheckBox, SWITCH);
    assert!(!harness.state().app().model().settings.system_accent);
    assert_eq!(tile(&harness, "Follow system"), None);
    assert_eq!(tile(&harness, "Dusty rose"), Some(true));
    assert_eq!(choice(&harness), TitlebarColour::DustyRose);
    assert_eq!(band(&harness).fill, colour("#ece0db"));
    // The six presets and Custom are all there, Dusty rose now first.
    let mut lefts = Vec::new();
    for name in PRESETS
        .map(|preset| preset.1)
        .into_iter()
        .chain(["Custom…"])
    {
        let rect = harness
            .get_by_role_and_label(Role::RadioButton, name)
            .rect();
        lefts.push((rect.top(), rect.left()));
    }
    assert!(
        lefts.windows(2).all(|pair| pair[0] < pair[1]),
        "in reading order: {lefts:?}"
    );
    saved(
        &mut harness,
        &["system_accent = false", "titlebar_colour = \"dusty-rose\""],
    );

    // Plum, then the switch on: Follow system, whatever it was, and the
    // title bar follows the desktop at once.
    click(&mut harness, Role::RadioButton, "Plum");
    assert_eq!(choice(&harness), TitlebarColour::Plum);
    assert_eq!(band(&harness).fill, colour("#e4dcea"));
    click(&mut harness, Role::CheckBox, SWITCH);
    assert!(harness.state().app().model().settings.system_accent);
    assert_eq!(choice(&harness), TitlebarColour::FollowSystem);
    assert_eq!(tile(&harness, "Follow system"), Some(true));
    assert_eq!(tile(&harness, "Plum"), Some(false));
    assert_eq!(band(&harness).fill, themed);
    saved(
        &mut harness,
        &[
            "system_accent = true",
            "titlebar_colour = \"follow-system\"",
        ],
    );

    // Another tile can still be picked while it is on, and stays when the
    // switch goes off; from Follow system, off is Dusty rose again.
    click(&mut harness, Role::RadioButton, "Sage");
    click(&mut harness, Role::CheckBox, SWITCH);
    assert_eq!(choice(&harness), TitlebarColour::Sage);
    assert_eq!(tile(&harness, "Sage"), Some(true));
    click(&mut harness, Role::CheckBox, SWITCH);
    assert_eq!(choice(&harness), TitlebarColour::FollowSystem);
    click(&mut harness, Role::CheckBox, SWITCH);
    assert_eq!(tile(&harness, "Follow system"), None);
    assert_eq!(tile(&harness, "Dusty rose"), Some(true));
    assert_eq!(choice(&harness), TitlebarColour::DustyRose);
    assert_eq!(band(&harness).fill, colour("#ece0db"));
}

/// Issue 386: a file with the switch off that names no band, or names
/// *Follow system*, shows *Dusty rose* chosen and on the band, and is not
/// rewritten until the user changes a setting.
#[test]
fn a_file_with_the_switch_off_shows_dusty_rose_and_is_left_as_it_is() {
    for band_key in ["", "titlebar_colour = \"follow-system\"\n"] {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
        let path = {
            let harness = window(&fake, dir.path());
            harness.state().app().settings_path().to_path_buf()
        };
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder).unwrap_or_else(|e| panic!("{e}"));
        }
        let file = format!("theme = \"light\"\nsystem_accent = false\n{band_key}");
        std::fs::write(&path, &file).unwrap_or_else(|e| panic!("{e}"));

        let mut harness = window(&fake, dir.path());
        assert_eq!(band(&harness).fill, colour("#ece0db"), "{file}");
        appearance(&mut harness);
        assert_eq!(tile(&harness, "Follow system"), None, "{file}");
        assert_eq!(tile(&harness, "Dusty rose"), Some(true), "{file}");
        // Longer than the settings take to reach the disk.
        std::thread::sleep(Duration::from_millis(600));
        settle(&mut harness);
        assert_eq!(std::fs::read_to_string(&path).ok(), Some(file.clone()));

        // A change of any setting writes the whole of them, the band as
        // it is shown.
        change(&mut harness, SettingsChange::ShowHidden(true));
        saved(
            &mut harness,
            &["show_hidden = true", "titlebar_colour = \"dusty-rose\""],
        );
        assert_eq!(tile(&harness, "Dusty rose"), Some(true), "{file}");
    }
}
