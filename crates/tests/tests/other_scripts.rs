//! Acceptance of the names in other scripts than the interface's fonts
//! have (specs/gui-look.md *Typography*): the system is asked for a font
//! once such a name is drawn, not before and not again. Which fonts a
//! machine has is not known here; that a font it has is used is tested
//! beside the code, `ui_egui::fallback`.

use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use app::{App, Command};
use egui_kittest::Harness;
use platform::{ConfigDir, Fake};
use tests::local;
use ui_egui::{EguiHost, RickUi};

fn window(fake: &Arc<Fake>, start: &Path) -> Harness<'static, RickUi> {
    let host = Arc::new(EguiHost::new());
    let app = App::new(app::Config {
        platform: fake.clone(),
        ui: host.clone(),
        extensions: Vec::new(),
        config_dir: Some(fake.config_dir()),
        start: Some(local(start)),
    });
    Harness::builder()
        .with_size(egui::vec2(900.0, 600.0))
        .with_step_dt(0.05)
        .build_eframe(move |cc| RickUi::new(app, host, &cc.egui_ctx))
}

/// Draws until `done`, for 20 seconds at most.
fn draw_until(harness: &mut Harness<'_, RickUi>, done: impl Fn(&App) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !done(harness.state().app()) {
        assert!(Instant::now() < deadline, "it never came to that");
        harness.step();
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_font_is_looked_for_once_a_name_needs_it_and_once_only() {
    // An Anatolian hieroglyph: hardly a machine has a font for it. Not an
    // unassigned character, which APFS takes in no name.
    const NOBODYS: char = '\u{14400}';
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let inner = dir.path().join("inner");
    fs::create_dir(&inner).unwrap_or_else(|e| panic!("{e}"));
    fs::write(inner.join(format!("a{NOBODYS}.txt")), "x").unwrap_or_else(|e| panic!("{e}"));

    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let asked = || {
        let texts = fake.fallbacks_asked();
        texts.iter().filter(|t| t.contains(NOBODYS)).count()
    };
    let rows = |app: &App| {
        let model = app.model();
        model
            .active_tab(model.focused)
            .map_or(0, |(_, t)| t.row_count())
    };
    let mut harness = window(&fake, dir.path());
    draw_until(&mut harness, |app| !app.is_busy() && rows(app) == 1);
    assert_eq!(asked(), 0, "nothing has it yet");

    let pane = harness.state().app().model().focused;
    let to = local(&inner);
    let navigate = Command::Navigate { pane, to };
    harness
        .state_mut()
        .app_mut()
        .handle(navigate, &mut Vec::new());
    draw_until(&mut harness, |_| asked() > 0);
    // The search has ended by now, and the name is still on the screen.
    for _ in 0..50 {
        harness.step();
        std::thread::sleep(Duration::from_millis(10));
    }
    let once = asked();
    for _ in 0..50 {
        harness.step();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(asked(), once, "and is not looked for again");
}
