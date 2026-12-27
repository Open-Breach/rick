//! Issue 362, experimental: on Omarchy the whole window takes its colours
//! from the current theme. The layers, lowest first: Rick's own scheme,
//! the followed theme, the band the user chose. The theme is followed
//! live and brings its own light or dark; the switch *Follow system
//! colours* off is Rick's own scheme exactly, with no accent either; a
//! picked band changes the band alone; following never writes the user's
//! settings; and a file that names a band keeps it.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui_kittest::Harness;
use model::{SettingsChange, Theme, TitlebarColour};
use platform::{ColorScheme, ConfigDir, Fake, ThemeColours};
use tests::local;
use ui_egui::theme::{Scheme, band_of, scheme_of};
use ui_egui::{EguiHost, RickUi};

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

/// Flexoki Light as Omarchy ships it, the keys Rick reads: a light theme.
const FLEXOKI_LIGHT: &str = r##"mode = "light"
accent = "#205EA6"
selection = "#CECDC3"
background = "#FFFCF0"
foreground = "#100F0F"
red = "#D14D41"
yellow = "#D0A215"
green = "#879A39"
"##;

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
        .with_size(egui::vec2(1000.0, 700.0))
        .build_eframe(move |cc| RickUi::new(app, host, &cc.egui_ctx));
    frames(&mut harness);
    harness
}

fn frames(harness: &mut Harness<'_, RickUi>) {
    for _ in 0..6 {
        harness.step();
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn change(harness: &mut Harness<'_, RickUi>, change: SettingsChange) {
    harness
        .state_mut()
        .app_mut()
        .handle(app::Command::Settings(change), &mut Vec::new());
    frames(harness);
}

/// The fake desktop on the theme of a `colors.toml`, as Omarchy's reader
/// reports it: the theme, and its accent as the accent.
fn follow(fake: &Fake, text: &str) -> ThemeColours {
    let theme = platform::appearance::theme_of_omarchy(text, false)
        .unwrap_or_else(|| panic!("the fixture reads"));
    fake.set_theme(Some(theme));
    fake.set_accent(theme.accent);
    theme
}

/// The scheme [`Scheme::from_omarchy`] gives a theme with its own accent.
fn scheme_for(theme: &ThemeColours) -> Scheme {
    let accent = theme
        .accent
        .map(|[r, g, b]| egui::Color32::from_rgb(r, g, b));
    Scheme::from_omarchy(theme, accent)
}

fn colour(hex: &str) -> egui::Color32 {
    egui::Color32::from_hex(hex).unwrap_or_else(|e| panic!("{hex}: {e:?}"))
}

/// Waits until the settings file holds `needle`, and returns the file.
fn saved(harness: &mut Harness<'_, RickUi>, needle: &str) -> String {
    let path = harness.state().app().settings_path().to_path_buf();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        frames(harness);
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        if text.contains(needle) {
            return text;
        }
        assert!(Instant::now() < deadline, "not saved: {text}");
    }
}

#[test]
fn the_whole_theme_is_followed_live_and_brings_its_own_light_or_dark() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    // The desktop says light, and so does the `theme` setting: the theme
    // is dark, and the theme decides.
    fake.set_color_scheme(Some(ColorScheme::Light));
    let matte = follow(&fake, MATTE_BLACK);
    let mut harness = window(&fake, dir.path());
    change(&mut harness, SettingsChange::Theme(Theme::Light));
    assert_eq!(*scheme_of(&harness.ctx), scheme_for(&matte));
    assert_eq!(scheme_of(&harness.ctx).name, "Omarchy");
    assert_eq!(scheme_of(&harness.ctx).bg_pane, colour("#121212"));
    assert_eq!(harness.ctx.theme(), egui::Theme::Dark);
    assert_eq!(
        harness.state().app().model().resolved_scheme(),
        Some(ColorScheme::Dark)
    );
    assert!(harness.state().app().model().dark());
    // *Follow system*, the default: the band is the theme's.
    assert_eq!(
        harness.state().app().model().settings.titlebar_colour,
        TitlebarColour::FollowSystem
    );
    assert_eq!(band_of(&harness.ctx).fill, scheme_for(&matte).bg_titlebar);

    // A theme switch while Rick runs, to a light theme under a `theme`
    // setting that says dark.
    change(&mut harness, SettingsChange::Theme(Theme::Dark));
    let flexoki = follow(&fake, FLEXOKI_LIGHT);
    frames(&mut harness);
    assert_eq!(*scheme_of(&harness.ctx), scheme_for(&flexoki));
    assert_eq!(scheme_of(&harness.ctx).bg_pane, colour("#fffcf0"));
    assert_eq!(harness.ctx.theme(), egui::Theme::Light);
    assert_eq!(band_of(&harness.ctx).fill, scheme_for(&flexoki).bg_titlebar);

    // The theme gone: Rick's own scheme, by the setting again.
    fake.set_theme(None);
    fake.set_accent(None);
    frames(&mut harness);
    assert_eq!(*scheme_of(&harness.ctx), Scheme::DARK);
    assert_eq!(band_of(&harness.ctx).fill, Scheme::DARK.bg_titlebar);
}

#[test]
fn the_switch_off_is_ricks_own_scheme_exactly_with_no_accent_either() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let matte = follow(&fake, MATTE_BLACK);
    let mut harness = window(&fake, dir.path());
    assert_eq!(*scheme_of(&harness.ctx), scheme_for(&matte));

    change(&mut harness, SettingsChange::SystemAccent(false));
    for (setting, own) in [(Theme::Light, Scheme::LIGHT), (Theme::Dark, Scheme::DARK)] {
        change(&mut harness, SettingsChange::Theme(setting));
        assert_eq!(*scheme_of(&harness.ctx), own, "{setting:?}");
        // *Follow system* with the switch off: Rick's Dusty rose.
        assert_eq!(band_of(&harness.ctx).fill, own.bg_titlebar, "{setting:?}");
        assert_eq!(harness.state().app().model().accent(), None);
        assert_eq!(harness.state().app().model().followed_theme(), None);
    }
    // A theme switch while it is off changes nothing.
    follow(&fake, FLEXOKI_LIGHT);
    frames(&mut harness);
    assert_eq!(*scheme_of(&harness.ctx), Scheme::DARK);

    // On again: the theme the desktop is on now.
    change(&mut harness, SettingsChange::SystemAccent(true));
    assert_eq!(scheme_of(&harness.ctx).bg_pane, colour("#fffcf0"));
}

#[test]
fn a_picked_band_goes_over_the_theme_and_changes_only_the_band() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let matte = follow(&fake, MATTE_BLACK);
    let mut harness = window(&fake, dir.path());
    let followed = *scheme_of(&harness.ctx);
    assert_eq!(followed, scheme_for(&matte));
    assert_eq!(band_of(&harness.ctx).fill, followed.bg_titlebar);

    // Sage: its dark value under the dark theme, every token as it was.
    change(
        &mut harness,
        SettingsChange::TitlebarColour(TitlebarColour::Sage),
    );
    assert_eq!(band_of(&harness.ctx).fill, colour("#283027"));
    assert_eq!(*scheme_of(&harness.ctx), followed);
    // Its light value under a light theme.
    let flexoki = follow(&fake, FLEXOKI_LIGHT);
    frames(&mut harness);
    assert_eq!(band_of(&harness.ctx).fill, colour("#dfe6d8"));
    assert_eq!(*scheme_of(&harness.ctx), scheme_for(&flexoki));

    // Back on *Follow system*: the theme's band.
    change(
        &mut harness,
        SettingsChange::TitlebarColour(TitlebarColour::FollowSystem),
    );
    assert_eq!(band_of(&harness.ctx).fill, scheme_for(&flexoki).bg_titlebar);
}

#[test]
fn following_a_theme_never_writes_the_settings() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = window(&fake, dir.path());
    // A choice of the user's, so that the file exists and is at rest.
    change(&mut harness, SettingsChange::Theme(Theme::Light));
    let before = saved(&mut harness, "theme = \"light\"");
    let path = harness.state().app().settings_path().to_path_buf();
    let written = std::fs::metadata(&path)
        .and_then(|m| m.modified())
        .unwrap_or_else(|e| panic!("{e}"));
    let settings = harness.state().app().model().settings.clone();

    // A dark theme, a light one, none: followed each time.
    follow(&fake, MATTE_BLACK);
    frames(&mut harness);
    assert_eq!(scheme_of(&harness.ctx).name, "Omarchy");
    assert!(scheme_of(&harness.ctx).dark);
    follow(&fake, FLEXOKI_LIGHT);
    frames(&mut harness);
    assert!(!scheme_of(&harness.ctx).dark);
    fake.set_theme(None);
    fake.set_accent(None);
    frames(&mut harness);
    // Longer than the settings take to reach the disk.
    std::thread::sleep(Duration::from_millis(600));
    frames(&mut harness);

    assert_eq!(harness.state().app().model().settings, settings);
    assert_eq!(std::fs::read_to_string(&path).ok(), Some(before));
    assert_eq!(
        std::fs::metadata(&path).and_then(|m| m.modified()).ok(),
        Some(written),
        "the file was not touched"
    );
}

#[test]
fn a_file_that_names_a_band_keeps_it_and_one_that_names_none_follows_the_system() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let flexoki = follow(&fake, FLEXOKI_LIGHT);

    // A file from before the option: Rick wrote the whole of the settings,
    // the band among them, as the default it then was.
    let path = {
        let harness = window(&fake, dir.path());
        harness.state().app().settings_path().to_path_buf()
    };
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder).unwrap_or_else(|e| panic!("{e}"));
    }
    std::fs::write(&path, "titlebar_colour = \"dusty-rose\"\n").unwrap_or_else(|e| panic!("{e}"));
    let harness = window(&fake, dir.path());
    assert_eq!(
        harness.state().app().model().settings.titlebar_colour,
        TitlebarColour::DustyRose
    );
    // Dusty rose on the band, the theme everywhere else.
    assert_eq!(band_of(&harness.ctx).fill, colour("#ece0db"));
    assert_eq!(*scheme_of(&harness.ctx), scheme_for(&flexoki));
    drop(harness);

    // A file that does not name the band: *Follow system*.
    std::fs::write(&path, "theme = \"system\"\n").unwrap_or_else(|e| panic!("{e}"));
    let harness = window(&fake, dir.path());
    assert_eq!(
        harness.state().app().model().settings.titlebar_colour,
        TitlebarColour::FollowSystem
    );
    assert_eq!(band_of(&harness.ctx).fill, scheme_for(&flexoki).bg_titlebar);
}
