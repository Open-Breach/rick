//! Acceptance (release): startup to the first frame.
//!
//! The binary's start-up, headlessly: the app built with every built-in
//! extension on a small folder, then the shell's first frames in the
//! `egui_kittest` harness, which runs until the window is stable. Creating
//! the window and the GPU surface is not part of it; the platform is the
//! fake. There is no spec target; the targets in `tests::bench` were set
//! from measurements (BENCHMARKS.md).
//!
//! And the start a user has (issue 391, item 2): with the default set
//! loaded from `plugins/`, each start in a process of its own.

use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui_kittest::Harness;
use ext::{Extension, Platforms};
use platform::{ConfigDir, Fake};
use tests::local;
use ui_egui::{EguiHost, RickUi};

/// The extensions the binary compiles in.
fn built_ins() -> Vec<Arc<dyn Extension>> {
    vec![
        Arc::new(ext_preview_text::TextPreview::new()),
        Arc::new(ext_preview_code::CodePreview::new()),
        Arc::new(ext_preview_image::ImagePreview::new()),
        Arc::new(ext_preview_pdf::PdfPreview::new()),
        Arc::new(ext_git::GitExtension::new()),
    ]
}

#[test]
#[ignore = "timing; run with --ignored in release"]
fn startup_to_the_first_frame() {
    let fixture = tests::fixture::generate(100, 3).unwrap_or_else(|e| panic!("{e}"));
    let mut samples = Vec::new();
    for _ in 0..tests::bench::runs() {
        let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
        let config_dir = fake.config_dir();

        let started = Instant::now();
        let host = Arc::new(EguiHost::new());
        let app = app::App::new(app::Config {
            platform: fake,
            ui: host.clone(),
            extensions: built_ins(),
            config_dir: Some(config_dir),
            start: Some(local(fixture.root())),
        });
        let harness = Harness::builder()
            .with_size(egui::vec2(1100.0, 720.0))
            .build_eframe(move |cc| RickUi::new(app, host, &cc.egui_ctx));
        samples.push(started.elapsed());

        assert!(harness.state().app().model().panes().next().is_some());
        drop(harness);
    }
    tests::bench::record("startup", &samples);
}

/// Whether the plugin crate `stem` is one of the default set on this
/// platform (specs/plugin-distribution.md §4): its `Cargo.toml` does not
/// mark it separate here.
fn in_the_default_set(stem: &str) -> bool {
    let file = format!(
        "{}/../{}/Cargo.toml",
        env!("CARGO_MANIFEST_DIR"),
        stem.replace('_', "-")
    );
    let text = std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("{file}: {e}"));
    let table: toml::Table = text.parse().unwrap_or_else(|e| panic!("{file}: {e}"));
    let mark = ["metadata", "rick", "separate"]
        .iter()
        .try_fold(&table["package"], |table, key| table.get(key));
    let mark = serde_json::to_value(mark).unwrap_or_else(|e| panic!("{file}: {e}"));
    !xtask::package::is_separate(&mark, std::env::consts::OS)
        .unwrap_or_else(|e| panic!("{file}: {e}"))
}

/// Lays `plugins` out as an install has it: the plugins of the default set
/// that are for this platform. Returns their ids, sorted.
pub(crate) fn install_the_default_set(plugins: &Path) -> Vec<String> {
    let mut ids = Vec::new();
    for stem in crate::plugins::plugin_stems() {
        if !in_the_default_set(&stem) {
            continue;
        }
        let mut id = None;
        let dir = crate::plugins::install(plugins, &stem, |manifest| {
            let here = manifest
                .platforms()
                .unwrap_or_else(|e| panic!("{stem}: {e}"))
                .intersects(Platforms::current());
            id = here.then(|| manifest.id.clone());
        });
        match id {
            Some(id) => ids.push(id),
            // The bundler leaves out what is for another platform.
            None => std::fs::remove_dir_all(dir).unwrap_or_else(|e| panic!("{e}")),
        }
    }
    ids.sort();
    ids
}

/// What one start took: loading the plugins, building the application, and
/// the shell's frames until it is stable.
struct Start {
    load: Duration,
    app: Duration,
    frames: Duration,
}

impl Start {
    fn total(&self) -> Duration {
        self.load + self.app + self.frames
    }
}

impl std::fmt::Display for Start {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{:.1?} (plugins {:.1?}, application {:.1?}, frames {:.1?})",
            self.total(),
            self.load,
            self.app,
            self.frames
        )
    }
}

/// One start with the plugins in `plugins`, showing `folder`, in a process
/// of its own (`src/bin/start-with-plugins.rs`).
fn start(plugins: &Path, folder: &Path, temp: &Path, ids: &[String]) -> Start {
    let ([load, app, frames], _) = run(plugins, folder, temp, ids, None);
    Start { load, app, frames }
}

/// Runs `start-with-plugins` in `mode`, and gives its three times and what
/// it printed about being idle. What it leaves behind goes into `temp`.
/// Every plugin of `ids` must be loaded in it, and no other be there.
pub(crate) fn run(
    plugins: &Path,
    folder: &Path,
    temp: &Path,
    ids: &[String],
    mode: Option<&str>,
) -> ([Duration; 3], Option<(u64, Duration)>) {
    let output = Command::new(env!("CARGO_BIN_EXE_start-with-plugins"))
        .args([plugins, folder])
        .args(mode)
        .envs(["TMPDIR", "TMP", "TEMP"].map(|name| (name, temp)))
        .output()
        .unwrap_or_else(|e| panic!("start-with-plugins: {e}"));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{}:\n{stdout}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    let mut lines = stdout.lines().peekable();
    let numbers = |line: &str| -> Vec<u64> {
        let numbers = line.split(' ').map(str::parse);
        numbers.collect::<Result<_, _>>().unwrap_or_default()
    };
    let times = numbers(lines.next().unwrap_or_default());
    let [a, b, c] = times[..] else {
        panic!("no three times in:\n{stdout}");
    };
    let idle = lines.next_if(|line| line.starts_with("idle ")).map(|line| {
        match numbers(&line["idle ".len()..])[..] {
            [memory, cpu] => (memory, Duration::from_micros(cpu)),
            _ => panic!("{line}"),
        }
    });
    let mut plugins: Vec<&str> = lines.collect();
    plugins.sort_unstable();
    let expected: Vec<String> = ids.iter().map(|id| format!("{id} loaded")).collect();
    assert_eq!(plugins, expected);
    ([a, b, c].map(Duration::from_micros), idle)
}

/// What `startup-plugins` measures is a start with the whole default set:
/// every plugin of it that is for this platform, loaded, and no separate
/// one.
#[test]
fn the_measured_start_loads_the_default_set_and_nothing_else() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let plugins = dir.path().join("plugins");
    let ids = install_the_default_set(&plugins);
    for id in ["vfs-trash", "vfs-archive", "search-walk", "installer"] {
        assert!(ids.iter().any(|i| i == id), "{id} is not in {ids:?}");
    }
    for id in ["git", "ssh", "vfs-s3", "preview-office"] {
        assert!(!ids.iter().any(|i| i == id), "{id} is in {ids:?}");
    }
    let media = ids.iter().any(|id| id == "preview-media");
    assert_eq!(media, std::env::consts::OS == "linux", "{ids:?}");
    let start = start(&plugins, dir.path(), dir.path(), &ids);
    assert!(start.load > Duration::ZERO, "{start}");
}

/// A start as a user has it: the default set loaded from `plugins/`. The
/// first start after the files were written is not counted: the system
/// looks at a new library once, on macOS at its signature and on Windows
/// for viruses. It is printed, and so is a start without plugins, for what
/// the plugins add.
#[test]
#[ignore = "timing; run with --ignored in release"]
fn startup_with_the_default_set_to_the_first_frame() {
    let fixture = tests::fixture::generate(100, 3).unwrap_or_else(|e| panic!("{e}"));
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let plugins = dir.path().join("plugins");
    let ids = install_the_default_set(&plugins);
    let none = dir.path().join("none");
    let start = |plugins: &Path, ids: &[String]| start(plugins, fixture.root(), dir.path(), ids);
    println!("the first start: {}", start(&plugins, &ids));
    let mut samples = Vec::new();
    for _ in 0..tests::bench::runs() {
        let with = start(&plugins, &ids);
        println!("with {} plugins: {with}", ids.len());
        println!("without: {}", start(&none, &[]));
        samples.push(with.total());
    }
    tests::bench::record("startup-plugins", &samples);
}
