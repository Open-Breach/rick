//! Issue 336: with *Theme* on *System*, Rick follows the desktop's light
//! or dark where the window system does not carry it (Linux, Wayland and
//! X11 alike): the platform's answer decides at start, a change while
//! Rick runs switches it, no answer leaves the window system to decide as
//! before, a theme chosen by hand is left alone, and everything that asks
//! "dark or light" — here the thumbnail job — gets the scheme the window
//! shows, never the setting.

use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use egui_kittest::Harness;
use ext::{
    API_VERSION, Capabilities, ControlId, ControlValue, Extension, Frame, InfoSection, Manifest,
    Platforms, Points, PreviewControl, PreviewDoc, Previewer, Provider, Registry, RenderRequest,
    TextLayer, Transport, Version, async_trait,
};
use model::{SettingsChange, Theme};
use platform::{ColorScheme, ConfigDir, Fake};
use tests::local;
use types::{CancelToken, Entry, EntryKind, Error, ExtId, Location};
use ui_egui::{EguiHost, RickUi};

/// What the probe's documents were asked: `dark` of every render.
type Asked = Arc<Mutex<Vec<bool>>>;

/// A previewer of `.probe` files that records whether each render was
/// asked for the dark scheme.
struct Probe {
    manifest: Manifest,
    asked: Asked,
}

impl Probe {
    fn new(asked: Asked) -> Self {
        Self {
            manifest: Manifest {
                id: ExtId("scheme-probe"),
                name: "Scheme probe",
                description: "",
                icon: "",
                version: Version::new(0, 1, 0),
                api_version: API_VERSION,
                requires: Capabilities::empty(),
                points: Points::PREVIEWER,
                platforms: Platforms::ALL,
                previews: &[],
                markers: &[],
                connections: &[],
                commands: &[],
            },
            asked,
        }
    }
}

impl Extension for Probe {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }
    fn register(&self, reg: &mut Registry) -> Result<(), Error> {
        reg.previewer(Arc::new(ProbePreviewer {
            asked: Arc::clone(&self.asked),
        }));
        Ok(())
    }
}

struct ProbePreviewer {
    asked: Asked,
}

#[async_trait]
impl Previewer for ProbePreviewer {
    fn id(&self) -> ExtId {
        ExtId("scheme-probe")
    }
    fn score(&self, entry: &Entry, _sniff: &[u8]) -> u8 {
        u8::from(entry.kind == EntryKind::File && entry.name == "picture.probe") * 250
    }
    async fn open(
        &self,
        _loc: &Location,
        _provider: Arc<dyn Provider>,
        _cancel: CancelToken,
    ) -> Result<Box<dyn PreviewDoc>, Error> {
        Ok(Box::new(ProbeDoc {
            asked: Arc::clone(&self.asked),
        }))
    }
}

struct ProbeDoc {
    asked: Asked,
}

impl PreviewDoc for ProbeDoc {
    fn pages(&self) -> Option<usize> {
        None
    }
    fn render(&mut self, _page: usize, req: RenderRequest) -> Result<Frame, Error> {
        self.asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(req.dark);
        Ok(Frame::Rgba {
            width: req.width,
            height: req.height,
            data: vec![128; (req.width * req.height * 4) as usize].into(),
        })
    }
    fn text_layer(&self) -> Option<&TextLayer> {
        None
    }
    fn sections(&self) -> Vec<InfoSection> {
        Vec::new()
    }
    fn status(&self) -> Vec<String> {
        Vec::new()
    }
    fn controls(&self) -> Vec<PreviewControl> {
        Vec::new()
    }
    fn set_control(&mut self, _id: ControlId, _value: ControlValue) -> Result<(), Error> {
        Ok(())
    }
    fn transport(&mut self) -> Option<&mut dyn Transport> {
        None
    }
}

fn window(fake: &Arc<Fake>, start: &Path, asked: &Asked) -> Harness<'static, RickUi> {
    let host = Arc::new(EguiHost::new());
    let app = app::App::new(app::Config {
        platform: fake.clone(),
        ui: host.clone(),
        extensions: vec![Arc::new(Probe::new(Arc::clone(asked)))],
        config_dir: Some(fake.config_dir()),
        start: Some(local(start)),
    });
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1000.0, 700.0))
        .build_eframe(move |cc| RickUi::new(app, host, &cc.egui_ctx));
    frames(&mut harness);
    harness
}

/// A few frames and their messages: enough for an answer of the desktop
/// to reach the model and the window.
fn frames(harness: &mut Harness<'_, RickUi>) {
    for _ in 0..6 {
        harness.step();
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn preference(harness: &Harness<'_, RickUi>) -> egui::ThemePreference {
    harness.ctx.options(|o| o.theme_preference)
}

#[test]
fn with_system_rick_follows_the_desktop_at_start_and_while_it_runs() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    // The desktop says light before Rick starts.
    fake.set_color_scheme(Some(ColorScheme::Light));
    let asked = Asked::default();
    let mut harness = window(&fake, dir.path(), &asked);
    assert_eq!(harness.state().app().model().settings.theme, Theme::System);
    assert_eq!(harness.ctx.theme(), egui::Theme::Light, "light at start");
    assert!(!harness.state().app().model().dark());

    // The desktop switches while Rick runs.
    fake.set_color_scheme(Some(ColorScheme::Dark));
    frames(&mut harness);
    assert_eq!(
        harness.ctx.theme(),
        egui::Theme::Dark,
        "dark after the switch"
    );
    assert!(harness.state().app().model().dark());
    fake.set_color_scheme(Some(ColorScheme::Light));
    frames(&mut harness);
    assert_eq!(harness.ctx.theme(), egui::Theme::Light, "and back");

    // A theme chosen by hand is left alone.
    harness.state_mut().app_mut().handle(
        app::Command::Settings(SettingsChange::Theme(Theme::Dark)),
        &mut Vec::new(),
    );
    frames(&mut harness);
    fake.set_color_scheme(Some(ColorScheme::Light));
    frames(&mut harness);
    assert_eq!(harness.ctx.theme(), egui::Theme::Dark, "Dark stays dark");
}

#[test]
fn with_no_answer_the_window_system_decides_as_before() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let asked = Asked::default();
    let mut harness = window(&fake, dir.path(), &asked);
    assert_eq!(preference(&harness), egui::ThemePreference::System);
    // An answer, then none again: back to the window system's.
    fake.set_color_scheme(Some(ColorScheme::Light));
    frames(&mut harness);
    assert_eq!(preference(&harness), egui::ThemePreference::Light);
    fake.set_color_scheme(None);
    frames(&mut harness);
    assert_eq!(preference(&harness), egui::ThemePreference::System);
}

#[test]
fn the_thumbnail_job_gets_the_scheme_the_window_shows() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    fs::write(dir.path().join("picture.probe"), b"probe").unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    fake.set_color_scheme(Some(ColorScheme::Light));
    let asked = Asked::default();
    let mut harness = window(&fake, dir.path(), &asked);
    let thumbnail = |harness: &mut Harness<'_, RickUi>| {
        let model = harness.state().app().model();
        let pane = model.focused;
        let id = model
            .active_tab(pane)
            .and_then(|(_, tab)| tab.rows().find(|e| e.name == "picture.probe").map(|e| e.id))
            .unwrap_or_else(|| panic!("picture.probe is listed"));
        let before = asked.lock().unwrap_or_else(PoisonError::into_inner).len();
        harness.state_mut().app_mut().handle(
            app::Command::Thumbnail { pane, id, size: 64 },
            &mut Vec::new(),
        );
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            harness.step();
            let asked = asked.lock().unwrap_or_else(PoisonError::into_inner);
            if asked.len() > before {
                return asked[before];
            }
            drop(asked);
            assert!(Instant::now() < deadline, "no render was asked");
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    while harness
        .state()
        .app()
        .model()
        .active_tab(harness.state().app().model().focused)
        .is_none_or(|(_, tab)| tab.rows().next().is_none())
    {
        harness.step();
        assert!(Instant::now() < deadline, "the folder was not listed");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        !thumbnail(&mut harness),
        "light: not dark, with Theme on System"
    );
    fake.set_color_scheme(Some(ColorScheme::Dark));
    frames(&mut harness);
    assert!(thumbnail(&mut harness), "dark after the desktop switched");
}
