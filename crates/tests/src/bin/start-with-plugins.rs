//! One start of Rick with the plugins of a plugins directory, timed: what
//! the benchmark `startup-plugins` runs once per sample (BENCHMARKS.md).
//!
//! A program of its own, because a process loads a library once, and because
//! the test binary already holds every plugin and the libraries of the
//! system they link. This one holds what the binary `rick` compiles in and
//! no other `ext-*` crate, so it must not use the crate `tests`, which has
//! them all.
//!
//! ```text
//! start-with-plugins <plugins directory> <folder to show> [late|idle]
//! ```
//!
//! The start is the binary's, headlessly: the plugins found, checked and
//! loaded, the application built with them and the extensions compiled in,
//! and the shell's frames until it is stable. As in `startup`, the platform
//! is the fake, and creating the window and the GPU surface is no part of
//! it. The binary does the first two on a thread of their own beside that
//! (specs/plugin-boundary.md §9), so there they cost only what they take
//! longer than the window. Nor is reading `third-party.json`, the About
//! dialogue's list, part of it, which a release has beside the binary and
//! reads at every start. It prints the three times in microseconds, then
//! one line per plugin, its id and `loaded` or the reason it is not.
//!
//! With `late` the plugins are loaded on another thread while the window
//! comes up, and handed to the application as they are there, which the
//! binary does not do. The three times are then those until the first
//! stable frame, from the start until every plugin is there and the window
//! is stable again, and of the longest frame in between.
//!
//! With `idle` the process then does nothing for a while, and the second
//! line is `idle`, its memory in bytes and the processor time it took in
//! microseconds.

use std::path::Path;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use egui_kittest::Harness;
use ext::Extension;
use platform::{ConfigDir as _, Fake};
use plugins_native::{Host, Options, PluginStatus, Source};
use ui_egui::{EguiHost, RickUi};

/// The extensions the binary compiles in: `rick`'s default features.
fn built_ins() -> Vec<Arc<dyn Extension>> {
    vec![
        Arc::new(ext_preview_text::TextPreview::new()),
        Arc::new(ext_preview_code::CodePreview::new()),
        Arc::new(ext_preview_image::ImagePreview::new()),
        Arc::new(ext_preview_pdf::PdfPreview::new()),
    ]
}

/// How long an idle process is watched.
const IDLE: Duration = Duration::from_secs(5);

fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let mode = args.get(2).map(|mode| mode.to_string_lossy());
    let (late, idle) = match (args.len(), mode.as_deref()) {
        (2, None) => (false, false),
        (3, Some("late")) => (true, false),
        (3, Some("idle")) => (false, true),
        _ => panic!("usage: start-with-plugins <plugins directory> <folder to show> [late|idle]"),
    };
    let (plugins, folder) = (&args[0], &args[1]);
    let platform = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let config_dir = platform.config_dir();
    let start = types::Location::new(
        vfs_local::PROVIDER_ID,
        platform::paths::from_path(Path::new(folder)),
    );

    let started = Instant::now();
    let mut extensions = built_ins();
    let prompts = ext::Prompts::new();
    let settings = Arc::new(app::ExtSettings::new(&config_dir));
    let options = Options {
        dirs: vec![(Source::BesideBinary, plugins.into())],
        disabled: Vec::new(),
        compiled_in: extensions
            .iter()
            .map(|e| e.manifest().id.0.to_owned())
            .collect(),
        platform: Some(platform.clone()),
        prompts: Some(Arc::clone(&prompts)),
        settings: Some(Arc::clone(&settings) as Arc<dyn ext::SettingsStore>),
        trusted: None,
    };
    let (sender, externals) = app::external_channel();
    let mut host = None;
    let mut loading = None;
    if late {
        loading = Some(std::thread::spawn(move || {
            let host = Host::load(&options);
            for plugin in host.extensions() {
                sender.send(Box::new(move |app, events| {
                    app.extension_arrived(&*plugin, events);
                }));
            }
            host
        }));
    } else {
        extensions.extend(host.insert(Host::load(&options)).extensions());
    }
    let loaded = Instant::now();

    let ui = Arc::new(EguiHost::new());
    let app = app::App::with_services(
        app::Config {
            platform,
            ui: ui.clone(),
            extensions,
            config_dir: Some(config_dir),
            start: Some(start),
        },
        prompts,
        settings,
        Vec::new(),
    );
    let built = Instant::now();
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1100.0, 720.0))
        .build_eframe(move |cc| RickUi::new(app, ui, &cc.egui_ctx).with_externals(externals));
    let shown = Instant::now();
    assert!(harness.state().app().model().panes().next().is_some());

    let times = if let Some(loading) = loading {
        let (all, longest) = arrive(&mut harness, &loading);
        host = loading.join().ok();
        [shown - started, all - started, longest]
    } else {
        [loaded - started, built - loaded, shown - built]
    };
    println!("{}", times.map(|t| t.as_micros().to_string()).join(" "));
    if idle {
        let (_, before) = usage();
        std::thread::sleep(IDLE);
        let (memory, after) = usage();
        println!("idle {memory} {}", after.saturating_sub(before).as_micros());
    }
    for plugin in host.iter().flat_map(Host::plugins) {
        match &plugin.status {
            PluginStatus::Loaded => println!("{} loaded", plugin.id),
            PluginStatus::Disabled => println!("{} disabled", plugin.id),
            PluginStatus::Refused(reason) => println!("{} refused: {reason}", plugin.id),
            PluginStatus::Untrusted => println!("{} not allowed", plugin.id),
        }
    }
}

/// Draws frames until every plugin is there and nothing is in flight. Gives
/// when that was, and the longest frame.
fn arrive(harness: &mut Harness<'_, RickUi>, loading: &JoinHandle<Host>) -> (Instant, Duration) {
    let mut longest = Duration::ZERO;
    loop {
        // What was sent before the thread ended is there for this frame.
        let sent = loading.is_finished();
        let started = Instant::now();
        harness.step();
        longest = longest.max(started.elapsed());
        if sent && !harness.state().app().is_busy() {
            return (Instant::now(), longest);
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// The memory of this process that is in use, in bytes, and the processor
/// time it has taken, as the system's own tools tell them.
fn usage() -> (u64, Duration) {
    let id = std::process::id().to_string();
    let run = |program: &str, args: &[&str]| {
        let output = std::process::Command::new(program).args(args).output();
        let output = output.unwrap_or_else(|e| panic!("{program}: {e}"));
        String::from_utf8_lossy(&output.stdout).into_owned()
    };
    let read = |path: &str| std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{path}: {e}"));
    let number = |text: &str| -> f64 {
        text.trim()
            .parse()
            .unwrap_or_else(|e| panic!("{text}: {e}"))
    };
    let (memory, seconds) = match std::env::consts::OS {
        "linux" => {
            let status = read("/proc/self/status");
            let line = status.lines().find_map(|l| l.strip_prefix("VmRSS:"));
            let memory = number(line.unwrap_or_default().trim_end_matches("kB")) * 1024.0;
            // Of every thread, in nanoseconds; `stat` counts in hundredths
            // of a second.
            let threads = std::fs::read_dir("/proc/self/task").unwrap_or_else(|e| panic!("{e}"));
            let nanos: f64 = threads
                .filter_map(|thread| {
                    let file = thread.ok()?.path().join("schedstat");
                    let text = std::fs::read_to_string(file).ok()?;
                    text.split(' ').next()?.parse::<f64>().ok()
                })
                .sum();
            (memory, nanos / 1e9)
        }
        "macos" => {
            // `  12345   0:01.23`
            let line = run("ps", &["-o", "rss=,time=", "-p", &id]);
            let mut fields = line.split_whitespace();
            let memory = number(fields.next().unwrap_or_default()) * 1024.0;
            let time = fields.next().unwrap_or_default().split(':');
            (
                memory,
                time.fold(0.0, |sum, part| sum * 60.0 + number(part)),
            )
        }
        _ => {
            let script = format!(
                "$p = Get-Process -Id {id}; \
                 $c = [Globalization.CultureInfo]::InvariantCulture; \
                 $p.WorkingSet64.ToString($c); $p.TotalProcessorTime.TotalSeconds.ToString($c)"
            );
            let lines = run("powershell", &["-NoProfile", "-Command", &script]);
            let mut lines = lines.lines();
            let mut next = || number(lines.next().unwrap_or_default());
            (next(), next())
        }
    };
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let memory = memory as u64;
    (memory, Duration::from_secs_f64(seconds))
}
