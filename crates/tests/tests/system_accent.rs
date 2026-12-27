//! Issue 339, experimental: Rick follows the system's accent colour where
//! the desktop reports one. On by default; with the switch off, or with no
//! accent reported, Rick's own blues exactly as before; a change while
//! Rick runs is followed.

use std::sync::Arc;
use std::time::Duration;

use egui_kittest::Harness;
use model::SettingsChange;
use platform::{ConfigDir, Fake};
use tests::local;
use ui_egui::theme::{Scheme, scheme_of};
use ui_egui::{EguiHost, RickUi};

fn window(fake: &Arc<Fake>, start: &std::path::Path) -> Harness<'static, RickUi> {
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

/// The scheme the window draws with now, and Rick's own of that theme.
fn drawn(harness: &Harness<'_, RickUi>) -> (Scheme, Scheme) {
    let scheme = *scheme_of(&harness.ctx);
    let own = if scheme.dark {
        Scheme::DARK
    } else {
        Scheme::LIGHT
    };
    (scheme, own)
}

#[test]
fn the_system_accent_is_followed_and_the_switch_turns_it_off() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let orange = [0xed, 0x5b, 0x00];
    fake.set_accent(Some(orange));
    let mut harness = window(&fake, dir.path());
    assert!(
        harness.state().app().model().settings.system_accent,
        "on by default"
    );
    let (scheme, own) = drawn(&harness);
    assert_eq!(
        scheme.accent_button,
        egui::Color32::from_rgb(0xed, 0x5b, 0x00)
    );
    assert_eq!(scheme, own.with_accent(scheme.accent_button));

    // A change while Rick runs.
    let teal = [0x21, 0x90, 0xa4];
    fake.set_accent(Some(teal));
    frames(&mut harness);
    assert_eq!(
        drawn(&harness).0.accent_button,
        egui::Color32::from_rgb(0x21, 0x90, 0xa4)
    );

    // The switch off: Rick's own blues exactly.
    harness.state_mut().app_mut().handle(
        app::Command::Settings(SettingsChange::SystemAccent(false)),
        &mut Vec::new(),
    );
    frames(&mut harness);
    let (scheme, own) = drawn(&harness);
    assert_eq!(scheme, own, "off: today's values");

    // On again; then the desktop reports none.
    harness.state_mut().app_mut().handle(
        app::Command::Settings(SettingsChange::SystemAccent(true)),
        &mut Vec::new(),
    );
    frames(&mut harness);
    assert_ne!(drawn(&harness).0, drawn(&harness).1);
    fake.set_accent(None);
    frames(&mut harness);
    let (scheme, own) = drawn(&harness);
    assert_eq!(scheme, own, "no accent: today's values");
}

#[test]
fn without_an_accent_rick_is_blue_as_before() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let harness = window(&fake, dir.path());
    let (scheme, own) = drawn(&harness);
    assert_eq!(scheme, own);
}
