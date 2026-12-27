//! Plugins behind the C interface (specs/plugin-boundary.md, issue 392).
//!
//! The hex preview and the probe are built apart, each with its own copy of
//! the kernel crates, and loaded by the host like any plugin. What crosses
//! is compared with what the same code answers when it is asked directly.
//! A plugin that fails is an error where it was asked and no more, and one
//! that speaks no protocol of this Rick is refused before its library is
//! opened. Both kinds load side by side.

use std::collections::{BTreeMap, BTreeSet};
use std::env::consts::{DLL_PREFIX, DLL_SUFFIX};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use app::{App, Command, Config};
use ext::{
    Action, ActionCtx, ActionId, ActionOutcome, Availability, Capabilities, CheckOutcome,
    Connection, ConnectionCheck, ConnectionForm, ConnectionTestForm, Connector, Console, Content,
    DecorateCtx, Decorator, Extension, Filter, Form, Frame, Invocation, JobRunner, Level,
    ListOptions, PaneId, PreviewDoc, Previewer, Prompts, Provider, Query, QueryKind, RenderRequest,
    SearchHit, SearchIndex, UiHost, Values, View, secret_key,
};
use futures::StreamExt as _;
use model::JobState;
use platform::{ConfigDir as _, Fake, Secrets as _};
use plugin_probe::stand_in::{self, Badges, COLUMN, Folders, Many, entry};
use plugin_probe::{connects, leads_to};
use plugins_native::{Host, MANIFEST_FILE, Options, PluginStatus, Source};
use tests::local;
use types::{
    Answer, CancelToken, ConflictAnswer, Entry, Error, Location, Progress, Question, QuestionKind,
    Resolution,
};
use ui_egui::EguiHost;
use xtask::boundary::{self, MOVED, PROBE};

use crate::plugins::{install_shared, settle, wait_for};

/// The crate of the probe, as its library is named.
const PROBE_STEM: &str = "plugin_probe";

/// The libraries behind the C interface, those that have moved and the
/// probe, built once in a process, in the profile of this one.
fn libraries() -> &'static [PathBuf] {
    static LIBRARIES: OnceLock<Vec<PathBuf>> = OnceLock::new();
    LIBRARIES.get_or_init(|| {
        let release = !cfg!(debug_assertions);
        let crates: Vec<&str> = MOVED.into_iter().chain([PROBE]).collect();
        // The media preview plays where this process can, too.
        let playback = cfg!(feature = "gstreamer").then_some("ext-preview-media/gstreamer");
        boundary::build(&workspace(), &crates, playback, release).unwrap_or_else(|e| panic!("{e}"))
    })
}

/// The one of the crate `stem` (`ext_preview_hex`, `plugin_probe`).
pub(crate) fn library(stem: &str) -> &'static Path {
    let file = format!("{DLL_PREFIX}{stem}{DLL_SUFFIX}");
    let library = libraries().iter().find(|path| path.ends_with(&file));
    library.unwrap_or_else(|| panic!("{stem} has not moved"))
}

fn workspace() -> PathBuf {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent();
    let root = crates.and_then(Path::parent);
    root.unwrap_or_else(|| panic!("no workspace")).to_owned()
}

/// Installs `library`, one of those behind the interface, into `plugins_dir`.
pub(crate) fn install_library(plugins_dir: &Path, library: &Path) -> PathBuf {
    let toml = plugins_native::describe(library).unwrap_or_else(|e| panic!("{e}"));
    let dir = plugins_dir.join(&toml.id);
    toml.write(&dir.join(MANIFEST_FILE))
        .unwrap_or_else(|e| panic!("{e}"));
    let file = library.file_name().unwrap_or_default();
    std::fs::copy(library, dir.join(file)).unwrap_or_else(|e| panic!("{e}"));
    dir
}

/// Whether the plugin `library` is for this platform. The bundler leaves
/// out one that is not.
fn for_here(library: &Path) -> bool {
    let toml = plugins_native::describe(library).unwrap_or_else(|e| panic!("{e}"));
    toml.platforms.iter().any(|p| p == std::env::consts::OS)
}

/// Installs the plugins that have moved and are for this platform into
/// `plugins_dir`, and says how many they are.
pub(crate) fn install_moved(plugins_dir: &Path) -> usize {
    let moved = MOVED.map(|name| library(&name.replace('-', "_")));
    let mut here = 0;
    for library in moved.into_iter().filter(|library| for_here(library)) {
        install_library(plugins_dir, library);
        here += 1;
    }
    here
}

/// The plugin of the crate `stem` as it ships; `None` when it is for other
/// platforms. It stays loaded.
pub(crate) fn shipped(stem: &str) -> Option<Arc<dyn Extension>> {
    shipped_on(stem, None)
}

/// The same, on the desktop `platform`.
pub(crate) fn shipped_on(stem: &str, platform: Option<Arc<Fake>>) -> Option<Arc<dyn Extension>> {
    let library = library(stem);
    if !for_here(library) {
        return None;
    }
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    install_library(dir.path(), library);
    let host: &'static Host = Box::leak(Box::new(Host::load(&Options {
        dirs: vec![(Source::BesideBinary, dir.path().to_owned())],
        platform: platform.map(|fake| fake as Arc<dyn platform::Platform>),
        ..Options::default()
    })));
    let status = &host.plugins()[0].status;
    assert_eq!(*status, PluginStatus::Loaded, "{stem}");
    let _ = dir.keep();
    host.extensions().pop()
}

/// A host with the probe, from a folder of its own.
pub(crate) fn host() -> (tempfile::TempDir, Host) {
    host_of(PROBE_STEM)
}

/// A host with the plugin of the crate `stem` alone. A library stays loaded,
/// and macOS ends a process that loads some five hundred, so a test does not
/// load all of them for the one it is about.
fn host_of(stem: &str) -> (tempfile::TempDir, Host) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    install_library(dir.path(), library(stem));
    let host = load(dir.path());
    let status = &host.plugins()[0].status;
    assert_eq!(*status, PluginStatus::Loaded, "{stem}");
    (dir, host)
}

pub(crate) fn load(plugins_dir: &Path) -> Host {
    Host::load(&Options {
        dirs: vec![(Source::BesideBinary, plugins_dir.to_owned())],
        ..Options::default()
    })
}

pub(crate) fn registry(host: &Host, id: &str) -> ext::Registry {
    let mut registry = ext::Registry::new();
    for plugin in host.loaded() {
        if plugin.manifest().id.0 == id {
            registry.load(&**plugin).unwrap_or_else(|e| panic!("{e}"));
        }
    }
    assert_eq!(registry.extensions().len(), 1, "{id}");
    registry
}

pub(crate) fn action(registry: &ext::Registry, id: &str) -> Arc<dyn Action> {
    let found = registry.actions().iter().find(|a| a.id().0 == id);
    Arc::clone(found.unwrap_or_else(|| panic!("no action {id}")))
}

pub(crate) fn at(path: &str) -> Location {
    Location::new(stand_in::PROVIDER, path)
}

pub(crate) fn ctx(selected: u64) -> ActionCtx {
    ActionCtx {
        pane: PaneId(1),
        location: at("/n/100"),
        selection: (0..selected).map(entry).collect(),
        invoked_from: Invocation::ContextMenu,
        other: None,
    }
}

pub(crate) const REQUEST: RenderRequest = RenderRequest {
    width: 64,
    height: 32,
    scale: 1.0,
    dark: true,
};

/// What a previewer makes of the local file `path`.
pub(crate) async fn preview(
    previewer: &dyn Previewer,
    path: &Path,
) -> Result<Box<dyn PreviewDoc>, Error> {
    let fake = Fake::new().unwrap_or_else(|e| panic!("{e}"));
    let provider = Arc::new(vfs_local::LocalProvider::new(Arc::new(fake)));
    previewer
        .open(&local(path), provider, CancelToken::new())
        .await
}

/// Compares everything two documents of one file say, before a frame and
/// after it, also after the one of a page that cannot be drawn.
pub(crate) fn says_the_same(there: &mut dyn PreviewDoc, here: &mut dyn PreviewDoc, name: &str) {
    for page in [0, here.pages().map_or(0, |n| n.saturating_sub(1)), 0] {
        assert_eq!(there.pages(), here.pages(), "{name}");
        assert_eq!(there.sections(), here.sections(), "{name}");
        assert_eq!(there.status(), here.status(), "{name}");
        assert_eq!(there.controls(), here.controls(), "{name}");
        let text = |doc: &dyn PreviewDoc| doc.text_layer().map(|l| l.pages.clone());
        assert!(text(there) == text(here), "{name}");
        lays_out_the_same(there.content(), here.content(), name);
        let stands = |doc: &dyn PreviewDoc| {
            let playback = doc.transport()?;
            let times = (playback.position(), playback.duration());
            let factors = (playback.volume(), playback.speed());
            Some((playback.playing(), playback.looping(), times, factors))
        };
        assert_eq!(stands(there), stands(here), "{name}");
        match (there.render(page, REQUEST), here.render(page, REQUEST)) {
            (Ok(there), Ok(here)) => assert!(there == here, "{name}"),
            (Err(there), Err(here)) => assert_eq!(there.to_string(), here.to_string(), "{name}"),
            _ => panic!("{name}: only one of them has a frame"),
        }
    }
}

fn lays_out_the_same(there: Option<Content>, here: Option<Content>, name: &str) {
    match (there, here) {
        (None, None) => {}
        (Some(Content::Listing(there)), Some(Content::Listing(here))) => {
            assert_eq!(there, here, "{name}");
        }
        (Some(Content::Document(there)), Some(Content::Document(here))) => {
            assert_eq!(there, here, "{name}");
        }
        (Some(Content::MissingLibrary(there)), Some(Content::MissingLibrary(here))) => {
            assert_eq!(there, here, "{name}");
        }
        (Some(Content::Grid(there)), Some(Content::Grid(here))) => {
            assert_eq!(there.header(), here.header(), "{name}");
            let rows = here.rows();
            assert_eq!(there.rows(), rows, "{name}");
            // All, a window, and what is not there.
            for range in [0..rows, rows / 2..rows / 2 + 1, rows..rows, rows..rows + 5] {
                assert_eq!(there.cells(range.clone()), here.cells(range), "{name}");
            }
        }
        _ => panic!("{name}: another kind of content"),
    }
}

/// Shows files with the hex view of `host` and with the one of this process,
/// and compares everything they say.
fn shows_what_it_shows_without(host: &Host) {
    let registry = registry(host, "preview-hex");
    let there = &registry.previewers()[0];
    let here = ext_preview_hex::HexPreviewer;
    // No extension registers the texts of the one of this process, and a
    // plugin of before they were translated brings none.
    ext::i18n::add_bundled("en", include_str!("../../ext-preview-hex/locales/en.ftl"));
    assert_eq!(there.id(), here.id());
    assert_eq!(there.reads(), here.reads());
    assert_eq!(there.score(&entry(1), b"\0"), here.score(&entry(1), b"\0"));

    let files = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    // More than the view shows, so that it is cut, and none at all: a file
    // whose size is 0 and not unknown.
    let large: Vec<u8> = (0..1_500_000_u32).map(|n| (n % 253) as u8).collect();
    for (name, bytes) in [("large", large.as_slice()), ("empty", b"")] {
        let path = files.path().join(name);
        std::fs::write(&path, bytes).unwrap_or_else(|e| panic!("{e}"));
        runtime::block_on(async {
            let mut there = preview(&**there, &path)
                .await
                .unwrap_or_else(|e| panic!("{e}"));
            let mut here = preview(&here, &path)
                .await
                .unwrap_or_else(|e| panic!("{e}"));
            says_the_same(&mut *there, &mut *here, name);
        });
    }
    // And one that is not there.
    let missing = runtime::block_on(preview(&**there, &files.path().join("missing")));
    assert!(matches!(missing, Err(Error::NotFound)));
}

#[test]
fn the_hex_view_behind_the_interface_shows_what_it_shows_without() {
    let (_dir, host) = host_of("ext_preview_hex");
    shows_what_it_shows_without(&host);
}

/// The commit of the compiler `library` was built with: the standard library
/// it carries names its own source files by it, `/rustc/<commit>/library/…`.
fn compiler(library: &Path) -> String {
    let bytes = std::fs::read(library).unwrap_or_else(|e| panic!("{e}"));
    let found = bytes.windows(47).find_map(|w| {
        let commit = w.strip_prefix(b"/rustc/")?;
        let hex = commit.iter().all(u8::is_ascii_hexdigit);
        hex.then(|| String::from_utf8_lossy(commit).into_owned())
    });
    found.unwrap_or_else(|| panic!("no compiler in {}", library.display()))
}

/// The proof of issue 392. `.github/scripts/old-plugin.sh` builds the
/// library from an older commit with an older compiler; nothing here
/// touches it. CI runs this in tier 2.
#[test]
fn a_plugin_of_an_older_commit_and_another_compiler_shows_a_file() {
    let Some(library) = std::env::var_os("RICK_OLD_PLUGIN").map(PathBuf::from) else {
        eprintln!("RICK_OLD_PLUGIN is not set; the check is not run here");
        return;
    };
    assert_ne!(
        compiler(&library),
        compiler(crate::boundary::library("ext_preview_hex"))
    );
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    install_library(dir.path(), &library);
    let host = load(dir.path());
    assert_eq!(host.plugins()[0].status, PluginStatus::Loaded);
    println!("{} loaded", library.display());
    shows_what_it_shows_without(&host);
}

#[test]
fn a_folder_of_a_plugin_lists_and_reads_as_it_does_without_the_interface() {
    let (_dir, host) = host();
    let registry = registry(&host, "probe");
    let there = &registry.providers()[0];
    assert_eq!(there.id(), Folders.id());
    assert_eq!(there.capabilities(&at("/")), Capabilities::SEEK);

    let list = |provider: &dyn Provider, path: &str| {
        let batches = provider.list(&at(path), ListOptions::default(), CancelToken::new());
        runtime::block_on(batches.collect::<Vec<_>>())
    };
    let entries = |batches: Vec<Result<Vec<Entry>, Error>>| -> Vec<Entry> {
        let batches = batches.into_iter();
        batches
            .flat_map(|batch| batch.unwrap_or_else(|e| panic!("{e}")))
            .collect()
    };
    for path in ["/n/0", "/n/2500", "/sizes"] {
        let listed = entries(list(&**there, path));
        assert!(listed == entries(list(&Folders, path)), "{path}");
    }
    let sizes: Vec<_> = entries(list(&**there, "/sizes"))
        .iter()
        .map(|e| e.size)
        .collect();
    assert_eq!(sizes, [Some(0), None], "empty is not unknown");

    let half = list(&**there, "/half");
    assert_eq!(half.len(), 2);
    assert!(half[0].is_ok() && matches!(half[1], Err(Error::NotFound)));

    let text = runtime::block_on(ext::read_bytes(
        &**there,
        &at("/x"),
        None,
        &CancelToken::new(),
    ));
    assert_eq!(text.ok().as_deref(), Some(b"this is /x".as_slice()));
    assert!(matches!(
        runtime::block_on(there.stat(&at("/missing"))),
        Err(Error::NotFound)
    ));
}

/// A user who answers every question, and what they were shown.
#[derive(Default)]
pub(crate) struct User {
    answers: Option<String>,
    shown: Mutex<Vec<String>>,
}

impl UiHost for User {
    fn notify(&self, level: Level, text: &str) {
        let mut shown = self.shown.lock().unwrap_or_else(PoisonError::into_inner);
        shown.push(format!("{level:?} {text}"));
    }

    fn confirm(&self, title: &str, text: &str) -> bool {
        (title, Some(text)) == ("Greet?", self.answers.as_deref())
    }

    fn prompt(&self, _: &str, default: &str) -> Option<String> {
        assert_eq!(default, "nobody");
        self.answers.clone()
    }

    fn show(&self, _: &str, _: &str) {}

    fn form(&self, _: Form) -> Option<Values> {
        None
    }
}

#[test]
fn the_actions_of_a_plugin_answer_together_and_ask_the_user() {
    let (_dir, host) = host();
    let registry = registry(&host, "probe");
    let there: Vec<_> = registry
        .actions()
        .iter()
        .filter(|a| a.id().0.starts_with("probe.many."))
        .cloned()
        .collect();
    let here: Vec<Arc<dyn Action>> = Many::all().map(|a| Arc::new(a) as _).collect();
    assert_eq!(there.len(), stand_in::ACTIONS);
    for (there, here) in there.iter().zip(&here) {
        assert_eq!(there.id(), here.id());
        assert_eq!(there.label(), here.label());
        assert_eq!(there.group(), here.group());
    }
    for selected in [0, 30, 3000] {
        assert_eq!(
            ext::availabilities(&there, &ctx(selected)),
            ext::availabilities(&here, &ctx(selected)),
        );
    }

    let ask = action(&registry, "probe.ask");
    let jobs = JobRunner::new();
    assert!(ask.default_shortcut().is_some());
    let user = User {
        answers: Some("Ada".to_owned()),
        ..User::default()
    };
    let done = ask.run(ctx(1), &jobs, &user);
    assert!(matches!(done, Ok(ActionOutcome::Done)), "{done:?}");
    let shown = user.shown.lock().unwrap_or_else(PoisonError::into_inner);
    // Rick looked the text up, in its own language and with its plurals.
    assert_eq!(shown.len(), 1);
    assert!(shown[0].starts_with("Warning ") && shown[0].contains("hellos"));
    assert!(shown[0].contains("Ada"), "{shown:?}");
    // A question that will be answered later comes back as one that was not.
    let later = ask.run(ctx(1), &jobs, &User::default());
    assert!(matches!(later, Err(Error::Cancelled)), "{later:?}");
}

/// A user who fills forms with `values`, or closes them.
pub(crate) struct Fills(Option<fn(&mut Values)>, Mutex<Vec<String>>);

impl Fills {
    pub(crate) fn new(values: Option<fn(&mut Values)>) -> Self {
        Self(values, Mutex::default())
    }

    pub(crate) fn fill(&self, form: &Form) -> Option<Values> {
        // As it was asked with, and its preview is the plugin's.
        assert_eq!(format!("{form:?}"), format!("{:?}", leads_to::form()));
        let mut values = form.defaults();
        self.0?(&mut values);
        assert_eq!(form.preview_rows(&values), leads_to::rows(&values));
        Some(values)
    }
}

impl UiHost for Fills {
    fn notify(&self, _: Level, text: &str) {
        let mut shown = self.1.lock().unwrap_or_else(PoisonError::into_inner);
        shown.push(text.to_owned());
    }
    fn confirm(&self, _: &str, _: &str) -> bool {
        false
    }
    fn prompt(&self, _: &str, _: &str) -> Option<String> {
        None
    }
    fn show(&self, _: &str, _: &str) {}
    fn form(&self, form: Form) -> Option<Values> {
        self.fill(&form)
    }
}

#[test]
fn a_plugin_asks_with_a_form() {
    let (_dir, host) = host();
    let ask = action(&registry(&host, "probe"), "probe.form");
    let jobs = JobRunner::new();
    let typed = |values: &mut Values| {
        values.set("name", ext::Value::Text("a/b".into()));
        values.set("number", ext::Value::Integer(-9));
        values.set("check", ext::Value::Check(false));
        values.set("choice", ext::Value::Choice(0));
        values.set("secret", ext::Value::Text("not told".into()));
    };
    let user = Fills::new(Some(typed));
    let done = ask.run(ctx(1), &jobs, &user);
    assert!(matches!(done, Ok(ActionOutcome::Done)), "{done:?}");
    let mut values = leads_to::form().defaults();
    typed(&mut values);
    let shown = user.1.into_inner().unwrap_or_else(PoisonError::into_inner);
    assert_eq!(shown, [format!("{values:?}")]);

    let closed = Fills::new(None);
    assert!(matches!(
        ask.run(ctx(1), &jobs, &closed),
        Ok(ActionOutcome::Done)
    ));
    let shown = closed
        .1
        .into_inner()
        .unwrap_or_else(PoisonError::into_inner);
    assert_eq!(shown, [""; 0], "nothing was confirmed");
}

/// The names of the jobs that ended, as they do.
async fn ended(events: &mut tokio::sync::mpsc::UnboundedReceiver<runtime::JobEvent>) -> String {
    let wait = async {
        let mut started = String::new();
        loop {
            match events.recv().await {
                Some(runtime::JobEvent::Started { name, .. }) => started = name,
                Some(runtime::JobEvent::Finished { result, .. }) => {
                    assert!(result.is_ok(), "{started}: {result:?}");
                    return started;
                }
                Some(runtime::JobEvent::Progress { .. }) => {}
                None => panic!("no more"),
            }
        }
    };
    let ended = tokio::time::timeout(Duration::from_secs(10), wait).await;
    ended.unwrap_or_else(|_| panic!("no job ended"))
}

#[test]
fn a_step_of_a_plugin_is_undone_and_done_again() {
    let (_dir, host) = host();
    let registry = registry(&host, "probe");
    let (jobs, mut events) = JobRunner::with_events();
    let run = |id| action(&registry, id).run(ctx(1), &jobs, &Fills::new(None));
    let Ok(ActionOutcome::Undoable(step)) = run("probe.undo") else {
        panic!("nothing to undo");
    };
    assert_eq!(step.label(), "Probe a step");
    runtime::block_on(async {
        for _ in 0..2 {
            assert!(step.undo(&jobs).is_ok());
            assert_eq!(ended(&mut events).await, "Probe: undo");
            // It fails, and says so, after it has started a job.
            let again = step.redo(&jobs);
            assert!(matches!(again, Err(Error::PermissionDenied)), "{again:?}");
            assert_eq!(ended(&mut events).await, "Probe: redo");
        }
    });
}

#[test]
fn a_comparison_of_a_plugin_is_there_when_its_job_has_ended() {
    let (_dir, host) = host();
    let registry = registry(&host, "probe");
    let (jobs, mut events) = JobRunner::with_events();
    let compare = action(&registry, "probe.compare");
    let compare = match compare.run(ctx(2), &jobs, &Fills::new(None)) {
        Ok(ActionOutcome::View(View::Compare(compare))) => compare,
        other => panic!("{other:?}"),
    };
    let names = (&*compare.title, &*compare.left, &*compare.right);
    assert_eq!(names, ("Probe", "a", "b"));
    assert!(compare.result().is_none(), "it takes its time");
    let name = runtime::block_on(ended(&mut events));
    assert_eq!(name, "Probe: compare");
    // Rick draws it once more when the job ends, and not later.
    let result = compare.result().unwrap_or_else(|| panic!("no result"));
    assert_eq!(result.as_deref(), Ok(&leads_to::found()));
}

#[test]
fn a_job_of_a_plugin_asks_about_names_that_are_taken() {
    let (_dir, host) = host();
    let registry = registry(&host, "probe");
    let (jobs, mut events) = JobRunner::with_events();
    let clash = action(&registry, "probe.clash");
    let start = || match clash.run(ctx(1), &jobs, &Fills::new(None)) {
        Ok(ActionOutcome::Started(id)) => id,
        other => panic!("{other:?}"),
    };
    let asked = || {
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut asked = Vec::new();
        while asked.len() < 2 {
            assert!(Instant::now() < deadline, "asked {asked:?}");
            asked.extend(jobs.conflicts().take_new());
            std::thread::sleep(Duration::from_millis(1));
        }
        asked.sort_by_key(|conflict| conflict.position);
        asked
    };
    let id = start();
    let questions = asked();
    for (n, question) in (1..).zip(&questions) {
        let (source, target, details) = leads_to::conflict(n);
        assert_eq!(question.job, id);
        assert_eq!((&question.source, &question.target), (&source, &target));
        assert_eq!(question.existing, details.existing);
        assert_eq!(question.incoming, details.incoming);
        assert_eq!(Some(&question.proposed), details.proposed.as_ref());
        assert_eq!(question.position, details.position);
        assert_eq!(question.remaining, details.remaining);
        assert_eq!(question.failure, None);
    }
    // The other way round: each answer finds its question.
    let second = ConflictAnswer {
        resolution: Resolution::Skip,
        apply_to_all: true,
    };
    let first = ConflictAnswer::once(Resolution::Rename("anders".into()));
    assert!(jobs.conflicts().answer(questions[1].id, second.clone()));
    assert!(jobs.conflicts().answer(questions[0].id, first.clone()));
    let said = runtime::block_on(async {
        let mut said = String::new();
        loop {
            match events.recv().await {
                Some(runtime::JobEvent::Progress {
                    progress: Progress::Message(text),
                    ..
                }) => said = text,
                Some(runtime::JobEvent::Finished { result, .. }) => {
                    assert!(result.is_ok(), "{result:?}");
                    return said;
                }
                Some(_) => {}
                None => panic!("no more"),
            }
        }
    });
    assert_eq!(said, format!("{:?}", (first, second)));

    // A job that is cancelled takes its questions with it.
    let id = start();
    let questions = asked();
    assert!(jobs.cancel(id));
    let deadline = Instant::now() + Duration::from_secs(10);
    while questions
        .iter()
        .any(|question| jobs.conflicts().is_waiting(question.id))
        || !jobs.running().is_empty()
    {
        assert!(Instant::now() < deadline, "still asked");
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn a_form_of_a_plugin_comes_once_its_job_has_looked() {
    let (_dir, host) = host();
    let later = action(&registry(&host, "probe"), "probe.later");
    let jobs = JobRunner::new();
    let user = Fills::new(Some(|_| {}));
    let arrives = || {
        let later = match later.run(ctx(1), &jobs, &user) {
            Ok(ActionOutcome::Later(later)) => later,
            other => panic!("{other:?}"),
        };
        runtime::block_on(async {
            let arrived = tokio::time::timeout(Duration::from_secs(10), later.wait()).await;
            arrived
                .ok()
                .flatten()
                .unwrap_or_else(|| panic!("no form came"))
        })
    };
    let (form, then) = arrives();
    assert_eq!(then.label(), "Probe later");
    let outcome = then.run(user.fill(&form));
    assert!(
        matches!(outcome, Ok(ActionOutcome::Undoable(_))),
        "{outcome:?}"
    );
    // It runs once.
    assert!(matches!(then.run(None), Err(Error::Unsupported(_))));
    let (form, then) = arrives();
    let mut values = form.defaults();
    values.set("check", ext::Value::Check(false));
    let refused = then.run(Some(values));
    assert!(
        matches!(refused, Err(Error::PermissionDenied)),
        "{refused:?}"
    );
    let (_, then) = arrives();
    assert!(matches!(then.run(None), Ok(ActionOutcome::Done)));
}

#[test]
fn a_plugin_opens_the_terminal_of_the_user() {
    let (dir, _) = host();
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let host = Host::load(&Options {
        dirs: vec![(Source::BesideBinary, dir.path().to_owned())],
        platform: Some(fake.clone()),
        ..Options::default()
    });
    let open = action(&registry(&host, "probe"), "probe.terminal");
    let done = open.run(ctx(1), &JobRunner::new(), &Fills::new(None));
    assert!(matches!(done, Ok(ActionOutcome::Done)), "{done:?}");
    let ran = vec!["echo".to_owned(), "it's me".to_owned()];
    let at = std::env::temp_dir();
    assert_eq!(fake.terminals(), [(at.clone(), Some(ran)), (at, None)]);
}

/// The text comes once it was read, and what the plugin reads here is the
/// user's clipboard.
#[test]
fn a_plugin_shows_a_text_it_reads_from_the_clipboard() {
    let (dir, _) = host();
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let host = Host::load(&Options {
        dirs: vec![(Source::BesideBinary, dir.path().to_owned())],
        platform: Some(fake.clone()),
        ..Options::default()
    });
    let show = action(&registry(&host, "probe"), "probe.clipboard");
    let shown = || {
        let later = match show.run(ctx(1), &JobRunner::new(), &Fills::new(None)) {
            Ok(ActionOutcome::Text(later)) => later,
            other => panic!("{other:?}"),
        };
        runtime::block_on(async {
            let arrived = tokio::time::timeout(Duration::from_secs(10), later.wait()).await;
            arrived.unwrap_or_else(|_| panic!("nothing came"))
        })
    };
    assert!(matches!(shown(), Ok(None)));
    platform::Clipboard::set_text(&*fake, "a text").unwrap_or_else(|e| panic!("{e}"));
    let there = shown().unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(there, Some(("Clipboard".to_owned(), "a text".to_owned())));
}

/// One of its jobs panics, and the process keeps that the plugin failed.
#[test]
fn a_job_of_a_plugin_is_a_job_of_rick() {
    if !tests::alone("boundary::a_job_of_a_plugin_is_a_job_of_rick") {
        return;
    }
    let (_dir, host) = host();
    let registry = registry(&host, "probe");
    let (jobs, mut events) = JobRunner::with_events();
    let start = |id: &str| {
        let outcome = action(&registry, id).run(ctx(0), &jobs, &User::default());
        match outcome {
            Ok(ActionOutcome::Started(id)) => id,
            other => panic!("{other:?}"),
        }
    };
    let id = start("probe.count");
    assert_eq!(jobs.running(), [id]);
    assert!(jobs.pause(id));
    runtime::block_on(async {
        let mut said = Vec::new();
        // The probe takes 50 ms for each step, so it has stopped by now.
        tokio::time::sleep(Duration::from_millis(400)).await;
        while let Ok(event) = events.try_recv() {
            said.push(event);
        }
        assert!(
            matches!(&said[0], runtime::JobEvent::Started { name, pausable: true, .. } if name == "Probe: count"),
            "{said:?}"
        );
        assert_eq!(jobs.running(), [id], "paused, not ended: {said:?}");
        assert!(jobs.resume(id));
        loop {
            let event = events.recv().await.unwrap_or_else(|| panic!("no more"));
            let ended = matches!(&event, runtime::JobEvent::Finished { result: Ok(()), .. });
            said.push(event);
            if ended {
                break;
            }
        }
        let last = said.iter().rev().find_map(|event| match event {
            runtime::JobEvent::Progress { progress, .. } => Some(progress.clone()),
            _ => None,
        });
        let all = Progress::Items {
            done: 3,
            total: Some(3),
        };
        assert_eq!(last, Some(all));

        let id = start("probe.lose");
        let ended = loop {
            match events.recv().await {
                Some(runtime::JobEvent::Finished { id: ended, result }) => break (ended, result),
                Some(_) => {}
                None => panic!("no more"),
            }
        };
        assert!(ended.0 == id && ended.1.is_err(), "{ended:?}");

        // One that keeps the plugin's only thread busy still sees that it
        // is cancelled.
        let id = start("probe.spin");
        tokio::time::sleep(Duration::from_millis(100)).await;
        let asked = Instant::now();
        assert!(jobs.cancel(id));
        loop {
            match events.recv().await {
                Some(runtime::JobEvent::Finished { id: ended, .. }) if ended == id => break,
                Some(_) => {}
                None => panic!("no more"),
            }
        }
        let took = asked.elapsed();
        assert!(took < Duration::from_secs(5), "given up on: {took:?}");
    });
}

#[test]
fn a_job_of_a_plugin_shows_in_the_job_table_and_cancels_from_it() {
    let (dir, host) = host();
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut events = Vec::new();
    let mut app = App::new(Config {
        platform: fake.clone(),
        ui: Arc::new(EguiHost::new()),
        extensions: host.extensions(),
        config_dir: Some(fake.config_dir()),
        start: Some(local(dir.path())),
    });
    settle(&mut app, &mut events);
    let pane = app.model().focused;
    let ctx = app
        .action_ctx(pane, Invocation::Palette)
        .unwrap_or_else(|| panic!("no context"));
    let action = ActionId("probe.wait");
    app.handle(Command::Run { action, ctx }, &mut events);
    let job = |app: &App| {
        let mut jobs = app.model().jobs.iter();
        let found = jobs.find(|(_, j)| j.name == "Probe: wait until cancelled");
        found.map(|(id, j)| (*id, j.state.clone()))
    };
    wait_for(&mut app, &mut events, "the job in the table", |app| {
        matches!(job(app), Some((_, JobState::Running(_))))
    });
    let (id, _) = job(&app).unwrap_or_else(|| panic!("job gone"));
    app.handle(Command::CancelJob(id), &mut events);
    wait_for(&mut app, &mut events, "the job cancelled", |app| {
        matches!(job(app), Some((_, JobState::Cancelled)))
    });
    drop(app);
    drop(host);
}

#[test]
fn a_plugin_decorates_at_once_and_later() {
    let (_dir, host) = host();
    let registry = registry(&host, "probe");
    let decorate = |decorator: &dyn Decorator| {
        let entries: Vec<Entry> = (0..2500).map(entry).collect();
        let later = Arc::new(Mutex::new(Vec::new()));
        let published = Arc::clone(&later);
        let ctx = DecorateCtx::new(
            at("/n/2500"),
            CancelToken::new(),
            JobRunner::new(),
            move |some| {
                let mut later = later.lock().unwrap_or_else(PoisonError::into_inner);
                later.extend(some);
            },
        );
        let now = decorator.decorate(&entries, &ctx);
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let mut later = published
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone();
            if later.len() == 1250 {
                later.sort_by_key(|(id, _)| id.key);
                return (now, later);
            }
            assert!(Instant::now() < deadline, "{}", later.len());
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    let there = &registry.decorators()[0];
    assert!(there.applies_to(&at("/")) && !there.applies_to(&local(Path::new("/"))));
    assert_eq!(there.columns(), Badges.columns());
    assert_eq!(there.columns()[0].id, COLUMN);
    assert_eq!(
        there.invalidates_on(&at("/a")),
        Badges.invalidates_on(&at("/a"))
    );
    there.invalidate(&at("/"));
    assert_eq!(decorate(&**there), decorate(&Badges));
}

/// Its panel is asked for when it is drawn, so an answer is kept until the
/// plugin says that it is an old one.
#[test]
fn a_decorator_of_a_plugin_has_a_panel_and_earlier_states_of_a_folder() {
    let (_dir, host) = host();
    let registry = registry(&host, "probe");
    let there = &registry.decorators()[1];
    assert!(!there.reads_entries() && there.offers_timelines());
    let badges = &registry.decorators()[0];
    assert!(badges.reads_entries() && !badges.offers_timelines());
    assert_eq!(badges.panel(&entry(1)), None);
    assert_eq!(badges.timeline(&at("/n/3")), None);

    let (tell, told) = std::sync::mpsc::channel();
    there.on_change(Arc::new(move || {
        let _ = tell.send(());
    }));
    // How often the plugin was asked for one, and how often it changed.
    let panel = |entry: &Entry| {
        let panel = there.panel(entry).unwrap_or_else(|| panic!("no panel"));
        assert_eq!(panel.title, format!("Past of {}", entry.name));
        let rows = panel.rows.into_iter();
        rows.map(|(_, value)| value).collect::<Vec<_>>()
    };
    let folder = Entry {
        kind: types::EntryKind::Dir,
        ..entry(9)
    };
    assert_eq!(panel(&entry(1)), ["1", "0"]);
    assert_eq!(panel(&entry(1)), ["1", "0"]);
    // That it has none is kept as well.
    assert_eq!(there.panel(&folder), None);
    assert_eq!(there.panel(&folder), None);
    assert_eq!(panel(&entry(2)), ["3", "0"]);
    assert_eq!(panel(&entry(1)), ["1", "0"]);
    // The same entry with something else in it is another question.
    let grown = Entry {
        size: Some(77),
        ..entry(1)
    };
    assert_eq!(panel(&grown), ["4", "0"]);

    let states = plugin_probe::past::states;
    let changes = at("/changes");
    assert_eq!(there.timeline(&changes), Some(states(&changes)));
    assert_eq!(told.recv_timeout(Duration::from_secs(30)), Ok(()));
    assert_eq!(panel(&entry(1)), ["5", "1"]);
    assert_eq!(panel(&entry(1)), ["5", "1"]);
    // Told to forget something, it may have another one too.
    there.invalidate(&at("/n/3"));
    assert_eq!(panel(&entry(1)), ["6", "1"]);

    assert_eq!(there.timeline(&at("/none")), None);
}

/// What it finds, what it says of itself, and what becomes of a search
/// nobody wants any more.
#[test]
fn a_search_index_of_a_plugin_finds_and_says_when_it_changed() {
    let (_dir, host) = host();
    let registry = registry(&host, "probe");
    let there = &registry.search_indexes()[0];
    let here = stand_in::Numbers::new();
    assert_eq!((there.id(), there.scope()), (here.id(), here.scope()));

    let query = |text: &str, kind, filters| Query {
        text: text.to_owned(),
        root: Some(at("/n/2500")),
        kind,
        filters,
    };
    let find = |index: &dyn SearchIndex, query: &Query| {
        let batches = index.query(query, CancelToken::new());
        runtime::block_on(batches.collect::<Vec<_>>())
    };
    let hits = |batches: Vec<Result<Vec<SearchHit>, Error>>| -> Vec<SearchHit> {
        let batches = batches.into_iter();
        batches
            .flat_map(|batch| batch.unwrap_or_else(|e| panic!("{e}")))
            .collect()
    };
    for query in [
        query("file", QueryKind::Name, Vec::new()),
        query("file", QueryKind::Content, vec![Filter::MinSize(2000)]),
        query("no such", QueryKind::Both, Vec::new()),
    ] {
        let found = find(&**there, &query);
        assert!(found.iter().flatten().all(|batch| batch.len() <= 1024));
        assert_eq!(hits(found), hits(find(&here, &query)), "{query:?}");
    }
    let elsewhere = Query {
        root: None,
        ..query("file", QueryKind::Name, Vec::new())
    };
    let refused = find(&**there, &elsewhere);
    assert!(matches!(&refused[..], [Err(Error::NotFound)]));

    // Its availability is asked for again when it says so, and the reason is
    // a text of its own that was there from the start.
    let (tell, told) = std::sync::mpsc::channel();
    there.on_change(Arc::new(move || {
        let _ = tell.send(());
    }));
    let off = Availability::Disabled("The index is off".to_owned());
    let next = || told.recv_timeout(Duration::from_secs(30));
    assert_eq!(there.availability(), Availability::Enabled);
    assert!(find(&**there, &query("off", QueryKind::Name, Vec::new())).is_empty());
    assert_eq!(next(), Ok(()));
    assert_eq!(there.availability(), off);
    assert!(find(&**there, &query("on", QueryKind::Name, Vec::new())).is_empty());
    assert_eq!(next(), Ok(()));
    assert_eq!(there.availability(), Availability::Enabled);

    // Cancelled, a search ends here at once and is dropped over there.
    let cancel = CancelToken::new();
    let mut waits = there.query(&query("waits", QueryKind::Name, Vec::new()), cancel.clone());
    let ended = runtime::block_on(async {
        let first = tokio::time::timeout(Duration::from_millis(50), waits.next()).await;
        assert!(first.is_err(), "{first:?}");
        cancel.cancel();
        waits.next().await
    });
    assert!(ended.is_none());
    drop(waits);
    assert_eq!(next(), Ok(()));
    assert_eq!(there.availability(), off);
}

#[test]
fn a_terminal_of_a_plugin_shows_types_and_says_when_it_changed() {
    let (_dir, host) = host();
    let registry = registry(&host, "probe");
    let open = action(&registry, "probe.console");
    let outcome = open.run(ctx(0), &JobRunner::new(), &User::default());
    let Ok(ActionOutcome::View(View::Console(console))) = outcome else {
        panic!("{outcome:?}");
    };
    let woken = Arc::new(Mutex::new(0));
    let waker = Arc::clone(&woken);
    console.set_waker(Arc::new(move || {
        *waker.lock().unwrap_or_else(PoisonError::into_inner) += 1;
    }));
    assert_eq!(console.title(), "Probe");
    assert_eq!(console.screen(0), stand_in::Grid::default().screen(0));
    assert_eq!(console.screen(7).scrollback, 7);
    assert_eq!(console.exit_status(), None);
    assert_eq!(console.foreground_job(), Some(false));
    let before = console.generation();
    console.write("héllo, exit".as_bytes());
    assert!(console.generation() > before);
    assert_eq!(*woken.lock().unwrap_or_else(PoisonError::into_inner), 1);
    assert_eq!(console.exit_status(), Some(0));
    let screen = console.screen(0);
    let typed: String = screen.cells[..11].iter().map(|cell| cell.ch).collect();
    assert_eq!(typed, "héllo, exit");
    console.write(b"; sleep 1");
    assert_eq!(console.foreground_job(), Some(true));
    console.resize(20, 3);
    assert_eq!((console.screen(0).cols, console.screen(0).rows), (20, 3));
}

#[test]
fn a_picture_of_a_plugin_arrives_whole() {
    let (_dir, host) = host();
    let registry = registry(&host, "probe");
    let previewer = &registry.previewers()[1];
    let mut doc = runtime::block_on(preview(&**previewer, Path::new("/x.film")))
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(doc.pages(), Some(1));
    let frame = doc.render(0, REQUEST).unwrap_or_else(|e| panic!("{e}"));
    let Frame::Rgba {
        width,
        height,
        data,
    } = frame
    else {
        panic!("{frame:?}");
    };
    assert_eq!((width, height), (64, 32));
    assert_eq!(&*data, vec![127_u8; 64 * 32 * 4]);
    // The pixels outlive the document they came from.
    drop(doc);
    assert_eq!(data[64 * 32 * 4 - 1], 127);
}

/// The playback of a plugin's document says and does what it is told, also
/// while a frame is drawn, and is gone once the document has none.
#[test]
fn a_film_of_a_plugin_plays_while_a_frame_is_drawn() {
    let (_dir, host) = host();
    let registry = registry(&host, "probe");
    let previewer = &registry.previewers()[1];
    let mut doc = runtime::block_on(preview(&**previewer, Path::new("/x.film")))
        .unwrap_or_else(|e| panic!("{e}"));
    let film = doc.transport().unwrap_or_else(|| panic!("no playback"));
    let factor = |at: f32, wanted: f32| (at - wanted).abs() < f32::EPSILON;
    assert!(!film.playing() && !film.looping());
    assert_eq!(film.position(), Duration::ZERO);
    assert_eq!(film.duration(), Some(Duration::from_mins(1)));
    assert!(factor(film.volume(), 1.0) && factor(film.speed(), 1.0));

    let there = Duration::new(12, 345_678_901);
    film.seek(there);
    film.play();
    film.set_volume(0.25);
    film.set_looping(true);
    assert!(film.playing() && film.looping());
    assert_eq!(film.position(), there);
    assert!(factor(film.volume(), 0.25) && factor(film.speed(), 1.0));
    film.step();
    assert!(!film.playing());
    assert_eq!(film.position(), there + Duration::from_secs(1));

    // The frame is drawn once the film plays, which it is told meanwhile.
    film.set_speed(0.0);
    let began = Instant::now();
    std::thread::scope(|scope| {
        let frame = scope.spawn(|| doc.render(0, REQUEST));
        std::thread::sleep(Duration::from_millis(50));
        assert!(!frame.is_finished());
        film.play();
        let frame = frame.join().unwrap_or_else(|_| panic!("no frame"));
        assert!(matches!(frame, Ok(Frame::Rgba { .. })));
    });
    assert!(began.elapsed() < Duration::from_secs(5));

    // The same one after a frame, and none after it broke.
    let after = doc.transport().unwrap_or_else(|| panic!("no playback"));
    assert!(Arc::ptr_eq(&film, &after));
    film.seek(Duration::from_mins(2));
    doc.render(0, REQUEST).unwrap_or_else(|e| panic!("{e}"));
    assert!(doc.transport().is_none());
}

#[test]
fn a_cancelled_preview_has_ended_when_it_says_so() {
    let (_dir, host) = host();
    let registry = registry(&host, "probe");
    let previewer = Arc::clone(&registry.previewers()[3]);
    let fake = Fake::new().unwrap_or_else(|e| panic!("{e}"));
    let provider = Arc::new(vfs_local::LocalProvider::new(Arc::new(fake)));
    let cancel = CancelToken::new();
    let began = Instant::now();
    let opened = runtime::block_on(async {
        let file = local(Path::new("/x.slow"));
        let open = previewer.open(&file, provider, cancel.clone());
        let stop = async {
            tokio::time::sleep(Duration::from_millis(50)).await;
            cancel.cancel();
        };
        futures::join!(open, stop).0
    });
    assert!(matches!(opened.err(), Some(Error::Cancelled)));
    let took = began.elapsed();
    assert!(took >= stand_in::SLOW, "still at work: {took:?}");
}

/// The probe in a Rick whose keychain is `fake` and whose questions go to
/// `prompts`.
fn with_doors(fake: &Arc<Fake>, prompts: Option<&Arc<Prompts>>) -> (Host, Arc<dyn Connector>) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    install_library(dir.path(), library(PROBE_STEM));
    let host = Host::load(&Options {
        dirs: vec![(Source::BesideBinary, dir.path().to_owned())],
        platform: Some(fake.clone()),
        prompts: prompts.cloned(),
        ..Options::default()
    });
    // The library stays open for as long as the process.
    let _ = dir.keep();
    let connector = Arc::clone(&registry(&host, "probe").connectors()[0]);
    (host, connector)
}

fn texts(of: &[(&str, &str)]) -> BTreeMap<String, String> {
    let owned = |(key, text): &(&str, &str)| ((*key).to_owned(), (*text).to_owned());
    of.iter().map(owned).collect()
}

fn door(name: &str, house: &str) -> Connection {
    Connection {
        name: name.to_owned(),
        settings: texts(&[("house", house), ("door", "7")]),
    }
}

/// Connects, with the user giving `answers` to the questions one after the
/// other. What was asked comes back too.
fn connect(
    connector: &Arc<dyn Connector>,
    name: &str,
    prompts: &Arc<Prompts>,
    answers: Vec<Answer>,
) -> (Result<(), Error>, Vec<Question>) {
    runtime::block_on(async {
        let (there, name) = (Arc::clone(connector), name.to_owned());
        let mut opens = runtime::handle().spawn(async move { there.connect(&name).await });
        let (mut answers, mut asked) = (answers.into_iter(), Vec::new());
        loop {
            let tick = tokio::time::sleep(Duration::from_millis(2));
            tokio::select! {
                opened = &mut opens => {
                    return (opened.unwrap_or_else(|e| panic!("{e}")), asked);
                }
                () = tick => for question in prompts.take_new() {
                    let answer = answers.next();
                    prompts.answer(question.id, answer.unwrap_or_else(|| panic!("{question:?}")));
                    asked.push(question);
                },
            }
        }
    })
}

/// Its dialogue does and its test finds what the same code does and finds
/// when it is asked directly.
#[test]
fn a_connector_of_a_plugin_has_its_dialogue_and_its_test() {
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let (host, there) = with_doors(&fake, None);
    let here = connects::Doors::new(platform::lend(fake.clone()), None);
    let manifest = host.loaded()[0].manifest();
    assert_eq!(manifest.connections, connects::KINDS);
    assert_eq!(there.provider(), here.provider());

    // The names of the others are in a choice, so it is another schema now.
    let schema = |of: &dyn Connector| format!("{:?}", of.schema());
    let before = schema(&*there);
    assert_eq!(before, schema(&*here));
    for connector in [&*there, &*here] {
        connector.update(vec![door("home", "there"), door("work", "nowhere")]);
    }
    assert_eq!(schema(&*there), schema(&*here));
    assert_ne!(schema(&*there), before);

    let edited: BTreeSet<_> = ["door".to_owned()].into();
    for (house, changed, edited, settled) in [
        ("there", Some("house"), &BTreeSet::new(), false),
        ("there", Some("house"), &edited, false),
        ("there#9", Some("house"), &edited, false),
        ("there#9", None, &edited, true),
        ("", None, &edited, true),
    ] {
        let form = ConnectionForm {
            values: &texts(&[("house", house), ("door", "1")]),
            edited,
            changed,
            settled,
        };
        assert_eq!(there.react(&form), here.react(&form), "{form:?}");
    }

    assert_eq!(there.checks(), here.checks());
    let key = secret_key(there.provider(), "home", "token");
    let stored = fake.store_secret(&key, connects::TOKEN);
    stored.unwrap_or_else(|e| panic!("{e}"));
    let test = |of: &dyn Connector, form: &ConnectionTestForm<'_>| {
        runtime::block_on(of.test(form, &CancelToken::new()))
    };
    let mut good = 0;
    for (name, house, behind, token) in [
        (None, "there", "home", connects::TOKEN),
        (None, "there", "", connects::TOKEN),
        (None, "there", "home", "wrong"),
        (None, "nowhere", "home", connects::TOKEN),
        // The one in the keychain, and one that is not there.
        (Some("home"), "there", "work", ""),
        (Some("work"), "there", "home", ""),
    ] {
        let values = texts(&[("house", house), ("behind", behind), ("token", token)]);
        let form = ConnectionTestForm {
            name,
            values: &values,
        };
        let found = test(&*there, &form);
        assert_eq!(found, test(&*here, &form), "{form:?}");
        assert_eq!(found.checks.len(), 3);
        good += usize::from(found.good);
    }
    assert_eq!(good, 3);

    // Cancelled, it ends with what it had found.
    let values = texts(&[("house", connects::SLOW)]);
    let form = ConnectionTestForm {
        name: None,
        values: &values,
    };
    let cancel = CancelToken::new();
    let found = runtime::block_on(async {
        let mut test = there.test(&form, &cancel);
        let first = tokio::time::timeout(Duration::from_millis(50), &mut test).await;
        assert!(first.is_err(), "{first:?}");
        cancel.cancel();
        test.await
    });
    let not_run = |check: &ConnectionCheck| check.outcome == CheckOutcome::NotRun;
    assert!(!found.good && found.checks.iter().all(not_run), "{found:?}");
    assert_eq!(found.checks.len(), 3);
}

/// The questions on the way are Rick's to ask, and whether the connection
/// is open is known here without asking again.
#[test]
fn a_connection_of_a_plugin_opens_asks_the_user_and_says_when_it_changed() {
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let prompts = Prompts::new();
    let (_host, there) = with_doors(&fake, Some(&prompts));
    let (tell, told) = std::sync::mpsc::channel();
    there.on_change(Arc::new(move || {
        let _ = tell.send(());
    }));
    let next = || told.recv_timeout(Duration::from_secs(30));
    there.update(vec![
        door("home", "there"),
        door("work", "there"),
        door("shed", connects::DRAUGHTY),
    ]);
    assert_eq!(next(), Ok(()));
    assert!(!there.is_connected("home"));

    // Not trusted, in both ways to say so, and no more is asked.
    for answer in [Answer::Choice(1), Answer::Cancelled] {
        let (opened, asked) = connect(&there, "home", &prompts, vec![answer]);
        let refused = opened.err().map(|e| e.to_string()).unwrap_or_default();
        assert!(refused.contains("the house is not trusted"), "{refused}");
        assert_eq!(asked.len(), 1);
        let QuestionKind::Choice { options, default } = &asked[0].kind else {
            panic!("{asked:?}");
        };
        assert_eq!((&*options[0], &*options[1]), ("Trust it", "Go away"));
        assert_eq!((*default, asked[0].warning), (1, true));
        let shown = (&*asked[0].title, &*asked[0].text);
        assert_eq!(shown, ("Unknown house", "there"));
    }
    // A token that is wrong, and one nobody types.
    let typed = |secret: &str, remember| Answer::Secret {
        secret: secret.to_owned(),
        remember,
    };
    let answers = vec![Answer::Choice(0), typed("wrong", false)];
    let (opened, asked) = connect(&there, "home", &prompts, answers);
    assert!(matches!(opened, Err(Error::PermissionDenied)), "{opened:?}");
    let remember = Some(true);
    assert_eq!(asked[1].kind, QuestionKind::Secret { remember });
    let answers = vec![Answer::Choice(0), Answer::Cancelled];
    let (opened, _) = connect(&there, "home", &prompts, answers);
    assert!(matches!(opened, Err(Error::Cancelled)), "{opened:?}");
    assert!(!there.is_connected("home"));
    assert!(fake.secrets().is_empty());

    // The right one, which is kept, so that it is asked for once.
    let answers = vec![Answer::Choice(0), typed(connects::TOKEN, true)];
    let (opened, _) = connect(&there, "home", &prompts, answers);
    assert!(opened.is_ok(), "{opened:?}");
    assert_eq!(next(), Ok(()));
    assert!(there.is_connected("home") && !there.is_connected("work"));
    let kept = texts(&[("probe/home/token", connects::TOKEN)]);
    assert_eq!(fake.secrets(), kept);
    there.disconnect("home");
    assert_eq!(next(), Ok(()));
    assert!(!there.is_connected("home"));
    let (opened, asked) = connect(&there, "home", &prompts, vec![Answer::Choice(0)]);
    assert!(opened.is_ok(), "{opened:?}");
    assert_eq!((next(), asked.len()), (Ok(()), 1));
    assert!(there.is_connected("home"));

    // One that is no longer there, and one that closes by itself.
    there.update(vec![door("shed", connects::DRAUGHTY)]);
    assert_eq!(next(), Ok(()));
    assert!(!there.is_connected("home"));
    let answers = vec![Answer::Choice(0), typed(connects::TOKEN, false)];
    let (opened, _) = connect(&there, "shed", &prompts, answers);
    assert!(opened.is_ok(), "{opened:?}");
    assert_eq!((next(), next()), (Ok(()), Ok(())));
    assert!(!there.is_connected("shed"));
    let (opened, _) = connect(&there, "nobody", &prompts, Vec::new());
    assert!(matches!(opened, Err(Error::NotFound)), "{opened:?}");
}

/// In a Rick that asks nobody, a plugin refuses what it had to ask about.
#[test]
fn a_connection_of_a_plugin_is_refused_when_nobody_can_be_asked() {
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let (_host, there) = with_doors(&fake, None);
    there.update(vec![door("home", "there")]);
    let refused = runtime::block_on(there.connect("home"));
    let refused = refused.err().map(|e| e.to_string()).unwrap_or_default();
    assert!(
        refused.contains("nobody to ask about the house"),
        "{refused}"
    );
    assert!(!there.is_connected("home"));
}

/// Neither side says one in its log, a Debug output or an error, whatever
/// becomes of what it was sent with.
#[test]
fn a_secret_that_crosses_is_shown_nowhere() {
    if !tests::alone("boundary::a_secret_that_crosses_is_shown_nowhere") {
        return;
    }
    let wrong = "hunter2-e1f0";
    let log = Log::default();
    let writer = log.clone();
    tracing_subscriber::fmt()
        .with_ansi(false)
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .init();
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let prompts = Prompts::new();
    let (_host, there) = with_doors(&fake, Some(&prompts));
    there.update(vec![door("home", "there")]);

    let mut shown = Vec::new();
    for secret in [connects::TOKEN, wrong] {
        // Tests that pass, fail and panic.
        for house in ["there", "nowhere", connects::HAUNTED] {
            let values = texts(&[("house", house), ("token", secret)]);
            let form = ConnectionTestForm {
                name: None,
                values: &values,
            };
            let found = runtime::block_on(there.test(&form, &CancelToken::new()));
            assert_eq!(found.good, house == "there" && secret == connects::TOKEN);
            shown.push(format!("{form:?} {found:?}"));
        }
        // Typed when asked, and kept.
        let typed = Answer::Secret {
            secret: secret.to_owned(),
            remember: true,
        };
        shown.push(format!("{typed:?}"));
        let (opened, asked) = connect(&there, "home", &prompts, vec![Answer::Choice(0), typed]);
        assert_eq!(opened.is_ok(), secret == connects::TOKEN);
        shown.push(format!("{opened:?} {asked:?}"));
        // Read again.
        let (opened, _) = connect(&there, "home", &prompts, vec![Answer::Choice(0)]);
        assert_eq!(opened.is_ok(), secret == connects::TOKEN);
        shown.push(format!("{opened:?}"));
        let key = secret_key(there.provider(), "home", "token");
        assert_eq!(fake.secrets().get(&key).map(String::as_str), Some(secret));
        fake.remove_secret(&key).unwrap_or_else(|e| panic!("{e}"));
    }
    shown.push(ext::attention::of("probe").unwrap_or_default());
    assert!(shown.last().is_some_and(|said| said.contains("panics")));
    let lines = log.0.lock().unwrap_or_else(PoisonError::into_inner);
    shown.push(String::from_utf8_lossy(&lines).into_owned());
    // The plugin logs what it is handed.
    for wanted in ["probe: testing a connection", "probe: connections"] {
        assert!(
            shown.last().is_some_and(|log| log.contains(wanted)),
            "{wanted}"
        );
    }
    for text in shown {
        for secret in [connects::TOKEN, wrong] {
            assert!(!text.contains(secret), "{text}");
        }
    }
}

/// Everything the process logs.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);
impl std::io::Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let mut log = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        log.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// What the process has once: its log and its attention reports.
#[test]
fn a_plugin_logs_to_rick_and_a_panic_in_it_is_reported_and_no_more() {
    if !tests::alone("boundary::a_plugin_logs_to_rick_and_a_panic_in_it_is_reported_and_no_more") {
        return;
    }
    let log = Log::default();
    let writer = log.clone();
    tracing_subscriber::fmt()
        .with_ansi(false)
        .with_max_level(tracing::Level::INFO)
        .with_writer(move || writer.clone())
        .init();
    let logged = || {
        let log = log.0.lock().unwrap_or_else(PoisonError::into_inner);
        String::from_utf8_lossy(&log).into_owned()
    };

    let (dir, host) = host();
    let registry = registry(&host, "probe");
    let probe = &registry.previewers()[0];
    let path = dir.path().join("a.probe");
    std::fs::write(&path, "text").unwrap_or_else(|e| panic!("{e}"));
    let doc = runtime::block_on(preview(&**probe, &path)).unwrap_or_else(|e| panic!("{e}"));
    // The plugin's job ran on the one thread of its own.
    assert_eq!(doc.status(), ["job ran on rick-plugin"]);
    let lines = logged();
    for wanted in [
        "INFO plugin: probe: registering",
        "INFO plugin: probe: opening path=",
        "INFO plugin: probe: read in a job thread=rick-plugin",
        "plugin=\"probe\"",
        "from=\"plugin_probe\"",
    ] {
        assert!(lines.contains(wanted), "{wanted}: {lines}");
    }

    assert_eq!(ext::attention::of("probe"), None);
    let run = |id: &str| action(&registry, id).run(ctx(0), &JobRunner::new(), &User::default());
    assert!(run("probe.report").is_ok());
    let said = ext::attention::of("probe");
    assert_eq!(said.as_deref(), Some("the probe misses its helper"));
    assert!(run("probe.recover").is_ok());
    assert_eq!(ext::attention::of("probe"), None);

    // A decorator that panics leaves a folder as it is.
    let bare = DecorateCtx::new(at("/panics"), CancelToken::new(), JobRunner::new(), |_| {});
    assert_eq!(registry.decorators()[0].decorate(&[entry(1)], &bare), []);
    let said = ext::attention::of("probe").unwrap_or_default();
    assert!(said.contains("the probe panics in a decorator"), "{said}");
    // Of one whose panel or timeline does there is none, and it goes on.
    let past = &registry.decorators()[1];
    let panics = Entry {
        name: "panics".to_owned(),
        ..entry(1)
    };
    assert_eq!(past.panel(&panics), None);
    let said = ext::attention::of("probe").unwrap_or_default();
    assert!(said.contains("the probe panics in a panel"), "{said}");
    assert_eq!(past.timeline(&at("/panics")), None);
    let said = ext::attention::of("probe").unwrap_or_default();
    assert!(said.contains("the probe panics in a timeline"), "{said}");
    assert!(past.panel(&entry(1)).is_some() && past.timeline(&at("/a")).is_some());

    let mut failures = vec![
        runtime::block_on(preview(&*registry.previewers()[2], &path)).err(),
        action(&registry, "probe.panic")
            .run(ctx(0), &JobRunner::new(), &User::default())
            .err(),
    ];
    let listing =
        registry.providers()[0].list(&at("/panics"), ListOptions::default(), CancelToken::new());
    let batches = runtime::block_on(listing.collect::<Vec<_>>());
    failures.extend(batches.into_iter().map(Result::err));
    assert_eq!(failures.len(), 3);
    for (failure, from) in failures.iter().zip(["a preview", "an action", "a listing"]) {
        let failure = failure.as_ref().unwrap_or_else(|| panic!("{from}"));
        let text = format!("{failure} {failure:?}");
        assert!(
            text.contains(&format!("the probe panics in {from}")),
            "{text}"
        );
    }
    let reported = ext::attention::of("probe").unwrap_or_default();
    assert!(reported.contains("the probe panics in"), "{reported}");
    assert!(logged().contains("a plugin panicked"));
    // And Rick, and the plugin, go on.
    assert_eq!(probe.score(&entry(1), b""), 0);
    assert!(runtime::block_on(preview(&**probe, &path)).is_ok());
}

#[test]
fn both_kinds_load_side_by_side() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    // The hex view behind the interface and the probe not, and then the
    // other way round.
    for (behind, not) in [
        ("ext_preview_hex", PROBE_STEM),
        (PROBE_STEM, "ext_preview_hex"),
    ] {
        let plugins = dir.path().join(not);
        install_library(&plugins, library(behind));
        install_shared(&plugins, not);
        let host = load(&plugins);
        let speaks: Vec<_> = host
            .loaded()
            .iter()
            .map(|p| (p.manifest().id.0, p.protocols().is_some()))
            .collect();
        assert_eq!(
            speaks,
            [
                ("preview-hex", not == PROBE_STEM),
                ("probe", not != PROBE_STEM)
            ]
        );
        let files = dir.path().join("a.probe");
        std::fs::write(&files, "text").unwrap_or_else(|e| panic!("{e}"));
        for id in ["preview-hex", "probe"] {
            let registry = registry(&host, id);
            let doc = runtime::block_on(preview(&*registry.previewers()[0], &files));
            let mut doc = doc.unwrap_or_else(|e| panic!("{e}"));
            let frame = doc.render(0, REQUEST).unwrap_or_else(|e| panic!("{e}"));
            assert!(matches!(frame, Frame::Text(text) if text.text.contains("text")));
        }
    }
}

#[test]
fn a_plugin_that_speaks_no_protocol_of_this_rick_is_refused_unopened() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let library = library(PROBE_STEM);
    let mut toml = plugins_native::describe(library).unwrap_or_else(|e| panic!("{e}"));
    let now = plugin_abi::contract::PROTOCOL;
    assert_eq!(toml.protocols(), Some((now, 1)));
    // Not a library: opening it would be another reason.
    let file = library.file_name().unwrap_or_default();
    let mut write = |id: &str, protocol, oldest, extra: &str| {
        toml.id = id.to_owned();
        (toml.protocol, toml.protocol_min) = (Some(protocol), oldest);
        // Neither of them decides for this kind.
        (toml.rick, toml.toolchain) = ("9.9.9".to_owned(), "rustc 9".to_owned());
        toml.api_version = 1;
        toml.points = vec!["previewer".to_owned(), "hologram".to_owned()];
        let folder = dir.path().join(id);
        let path = folder.join(MANIFEST_FILE);
        toml.write(&path).unwrap_or_else(|e| panic!("{e}"));
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(&path, format!("{extra}{text}")).unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(folder.join(file), "no library").unwrap_or_else(|e| panic!("{e}"));
    };
    write("a-newer", now + 2, Some(now + 1), "");
    write("b-newest", now + 1, None, "");
    write("c-older", 0, Some(0), "");
    write("d-fits", now + 5, Some(now), "later = [1]\n");
    let host = load(dir.path());
    let reasons: Vec<_> = host
        .plugins()
        .iter()
        .map(|p| match &p.status {
            PluginStatus::Refused(reason) => reason.as_str(),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(
        reasons[..3],
        [
            "Needs a newer Rick",
            "Needs a newer Rick",
            "Built for an older Rick"
        ]
    );
    assert!(reasons[3].contains("could not be loaded"), "{reasons:?}");
}
