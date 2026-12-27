//! The icon view's thumbnails: a fixed number of renders at a time, what
//! scrolled away or belongs to a folder the pane left is dropped, and a
//! file that changes, is renamed or is refreshed is drawn again.

use std::collections::HashSet;
use std::fs;
use std::io::Write as _;
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use egui_kittest::Harness;
use ext::{
    API_VERSION, Capabilities, ControlId, ControlValue, Extension, Frame, InfoSection, Manifest,
    Platforms, Points, PreviewControl, PreviewDoc, Previewer, Provider, Registry, RenderRequest,
    TextLayer, Transport, Version, async_trait,
};
use platform::{ConfigDir, Fake};
use tests::local;
use types::{CancelToken, Entry, EntryKind, Error, ExtId, Location};
use ui_egui::{EguiHost, RickUi};

/// What the previewer saw, and the gate its renders wait at.
#[derive(Default)]
struct Seen {
    /// The names opened, in order, each with the token it was given.
    opened: Vec<(String, CancelToken)>,
    /// Renders running now, and the most there ever were.
    running: usize,
    most: usize,
    /// While set, a render waits.
    shut: bool,
}

/// The shared record of a [`Probe`].
#[derive(Default)]
struct Log {
    seen: Mutex<Seen>,
    open: Condvar,
}

impl Log {
    fn with<T>(&self, f: impl FnOnce(&mut Seen) -> T) -> T {
        f(&mut self.seen.lock().unwrap_or_else(PoisonError::into_inner))
    }

    fn shut(&self, shut: bool) {
        self.with(|s| s.shut = shut);
        self.open.notify_all();
    }

    fn opened(&self) -> usize {
        self.with(|s| s.opened.len())
    }
}

/// A previewer of `.probe` files; an empty one fails, as a picture that is
/// still being written does.
struct Probe {
    manifest: Manifest,
    log: Arc<Log>,
}

impl Probe {
    fn new(log: &Arc<Log>) -> Self {
        Self {
            manifest: Manifest {
                id: ExtId("thumbnail-probe"),
                name: "Thumbnail probe",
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
            log: Arc::clone(log),
        }
    }
}

impl Extension for Probe {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }
    fn register(&self, reg: &mut Registry) -> Result<(), Error> {
        reg.previewer(Arc::new(ProbePreviewer(Arc::clone(&self.log))));
        Ok(())
    }
}

struct ProbePreviewer(Arc<Log>);

#[async_trait]
impl Previewer for ProbePreviewer {
    fn id(&self) -> ExtId {
        ExtId("thumbnail-probe")
    }
    fn score(&self, entry: &Entry, _sniff: &[u8]) -> u8 {
        u8::from(
            entry.kind == EntryKind::File
                && entry
                    .name
                    .rsplit_once('.')
                    .is_some_and(|(_, e)| e == "probe"),
        ) * 250
    }
    async fn open(
        &self,
        loc: &Location,
        provider: Arc<dyn Provider>,
        cancel: CancelToken,
    ) -> Result<Box<dyn PreviewDoc>, Error> {
        let entry = provider.stat(loc).await?;
        self.0
            .with(|s| s.opened.push((entry.name.clone(), cancel.clone())));
        if entry.size == Some(0) {
            return Err(Error::Unsupported("half written"));
        }
        Ok(Box::new(ProbeDoc(Arc::clone(&self.0))))
    }
}

struct ProbeDoc(Arc<Log>);

impl PreviewDoc for ProbeDoc {
    fn pages(&self) -> Option<usize> {
        None
    }
    fn render(&mut self, _page: usize, req: RenderRequest) -> Result<Frame, Error> {
        let mut seen = self.0.seen.lock().unwrap_or_else(PoisonError::into_inner);
        seen.running += 1;
        seen.most = seen.most.max(seen.running);
        while seen.shut {
            seen = self
                .0
                .open
                .wait(seen)
                .unwrap_or_else(PoisonError::into_inner);
        }
        seen.running -= 1;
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

/// A window in Icons view on `start`, once its cells are listed.
fn icons(start: &Path, log: &Arc<Log>) -> Harness<'static, RickUi> {
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let host = Arc::new(EguiHost::new());
    let app = app::App::new(app::Config {
        platform: fake.clone(),
        ui: host.clone(),
        extensions: vec![Arc::new(Probe::new(log))],
        config_dir: Some(fake.config_dir()),
        start: Some(local(start)),
    });
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1100.0, 760.0))
        .build_eframe(move |cc| RickUi::new(app, host, &cc.egui_ctx));
    let pane = harness.state().app().model().focused;
    command(
        &mut harness,
        app::Command::SetView {
            pane,
            mode: model::ViewMode::Icons(model::IconSize::Medium),
        },
    );
    harness
}

fn command(harness: &mut Harness<'_, RickUi>, command: app::Command) {
    harness
        .state_mut()
        .app_mut()
        .handle(command, &mut Vec::new());
}

/// Steps frames until `done`, or fails naming `what`.
fn until(
    harness: &mut Harness<'_, RickUi>,
    what: &str,
    done: impl Fn(&Harness<'_, RickUi>) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !done(harness) {
        assert!(Instant::now() < deadline, "{what}");
        harness.step();
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Frames for `long`, whatever happens in them.
fn pass(harness: &mut Harness<'_, RickUi>, long: Duration) {
    let until = Instant::now() + long;
    while Instant::now() < until {
        harness.step();
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn probes(dir: &Path, count: usize) {
    for i in 0..count {
        fs::write(dir.join(format!("p{i:03}.probe")), b"x").unwrap_or_else(|e| panic!("{e}"));
    }
}

/// Every cell in view used to start a render of its own, and a folder left
/// behind was decoded to its last picture.
#[test]
fn renders_are_few_at_a_time_and_a_folder_left_is_dropped() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let away = dir.path().join("away");
    fs::create_dir(&away).unwrap_or_else(|e| panic!("{e}"));
    probes(dir.path(), 200);
    let log = Arc::new(Log::default());
    log.shut(true);
    let mut harness = icons(dir.path(), &log);
    until(&mut harness, "nothing rendered", |_| log.opened() > 0);
    pass(&mut harness, Duration::from_millis(500));
    let started = log.opened();
    assert!(
        started <= app::thumbnails::workers(),
        "{started} renders at once"
    );

    let pane = harness.state().app().model().focused;
    command(
        &mut harness,
        app::Command::Navigate {
            pane,
            to: local(&away),
        },
    );
    pass(&mut harness, Duration::from_millis(200));
    log.with(|s| {
        assert!(
            s.opened.iter().all(|(_, token)| token.is_cancelled()),
            "the renders of the folder left are told to stop"
        );
    });
    log.shut(false);
    pass(&mut harness, Duration::from_millis(500));
    assert_eq!(
        log.opened(),
        started,
        "nothing of the folder left is started any more"
    );
    assert_eq!(log.with(|s| s.running), 0);
}

/// Scrolled to the end, the cells there come before what was scrolled past
/// and never drawn.
#[test]
fn what_scrolled_out_of_view_is_dropped_and_the_cells_in_view_are_drawn() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    probes(dir.path(), 400);
    let log = Arc::new(Log::default());
    log.shut(true);
    let mut harness = icons(dir.path(), &log);
    until(&mut harness, "nothing rendered", |_| log.opened() > 0);
    pass(&mut harness, Duration::from_millis(100));
    harness.key_press(egui::Key::End);
    pass(&mut harness, Duration::from_millis(200));
    log.shut(false);
    until(&mut harness, "the last cell has its picture", |_| {
        log.with(|s| s.opened.iter().any(|(name, _)| name == "p399.probe"))
    });
    pass(&mut harness, Duration::from_millis(500));
    log.with(|s| {
        let drawn: HashSet<&str> = s.opened.iter().map(|(name, _)| name.as_str()).collect();
        assert!(drawn.len() < 100, "{} cells drawn", drawn.len());
        assert!(s.most <= app::thumbnails::workers(), "{} at once", s.most);
    });
}

/// The picture follows the file: saved over in place, finished under
/// another name with the same id, and tried again on a refresh.
#[test]
fn a_changed_a_renamed_and_a_refreshed_file_are_drawn_again() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let edited = dir.path().join("edited.probe");
    let part = dir.path().join("photo.probe.part");
    fs::write(&edited, b"x").unwrap_or_else(|e| panic!("{e}"));
    fs::write(&part, b"x").unwrap_or_else(|e| panic!("{e}"));
    let log = Arc::new(Log::default());
    let mut harness = icons(dir.path(), &log);
    let opened = |name: &str| log.with(|s| s.opened.iter().filter(|(n, _)| n == name).count());
    until(&mut harness, "the picture is drawn", |h| {
        h.state().thumbnails().ready() == 1
    });
    // Let the `.part` be answered: nothing draws it.
    pass(&mut harness, Duration::from_millis(300));

    // Saved over in place: the id stays, size and time change. In one step,
    // for `fs::write` empties the file first, and a listing in between draws
    // it once more.
    fs::File::options()
        .append(true)
        .open(&edited)
        .and_then(|mut file| file.write_all(b"x"))
        .unwrap_or_else(|e| panic!("{e}"));
    until(&mut harness, "the edited picture is drawn again", |_| {
        opened("edited.probe") == 2
    });

    // The download finished: the same file under its real name.
    fs::rename(&part, dir.path().join("photo.probe")).unwrap_or_else(|e| panic!("{e}"));
    until(&mut harness, "the finished download is drawn", |_| {
        opened("photo.probe") == 1
    });

    // A failure is remembered until the user refreshes.
    fs::write(dir.path().join("empty.probe"), b"").unwrap_or_else(|e| panic!("{e}"));
    until(&mut harness, "the empty file is tried", |_| {
        opened("empty.probe") >= 1
    });
    pass(&mut harness, Duration::from_millis(300));
    let tried = opened("empty.probe");
    pass(&mut harness, Duration::from_millis(200));
    assert_eq!(opened("empty.probe"), tried, "not tried on every frame");
    harness.key_press(egui::Key::F5);
    until(&mut harness, "a refresh tries again", |_| {
        opened("empty.probe") == tried + 1
    });
    assert_eq!(opened("edited.probe"), 2, "a good picture is kept");
}
