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
//! start-with-plugins <plugins directory> <folder to show>
//! ```
//!
//! The start is the binary's, headlessly: the plugins found, checked and
//! loaded, the application built with them and the extensions compiled in,
//! and the shell's frames until it is stable. As in `startup`, the platform
//! is the fake, and creating the window and the GPU surface is no part of
//! it. Nor is reading `third-party.json`, the About dialogue's list, which a
//! release has beside the binary and reads at every start. It prints the three times in microseconds, then one line per plugin,
//! its id and `loaded` or the reason it is not.

use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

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

fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let [plugins, folder] = args.as_slice() else {
        panic!("usage: start-with-plugins <plugins directory> <folder to show>");
    };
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
    let host = Host::load(&Options {
        dirs: vec![(Source::BesideBinary, plugins.into())],
        disabled: Vec::new(),
        compiled_in: extensions
            .iter()
            .map(|e| e.manifest().id.0.to_owned())
            .collect(),
        platform: Some(platform.clone()),
        prompts: Some(Arc::clone(&prompts)),
        settings: Some(Arc::clone(&settings) as Arc<dyn ext::SettingsStore>),
    });
    let loaded = Instant::now();
    extensions.extend(host.extensions());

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
    let harness = Harness::builder()
        .with_size(egui::vec2(1100.0, 720.0))
        .build_eframe(move |cc| RickUi::new(app, ui, &cc.egui_ctx));
    let shown = Instant::now();
    assert!(harness.state().app().model().panes().next().is_some());

    println!(
        "{} {} {}",
        loaded.duration_since(started).as_micros(),
        built.duration_since(loaded).as_micros(),
        shown.duration_since(built).as_micros()
    );
    for plugin in host.plugins() {
        match &plugin.status {
            PluginStatus::Loaded => println!("{} loaded", plugin.id),
            PluginStatus::Disabled => println!("{} disabled", plugin.id),
            PluginStatus::Refused(reason) => println!("{} refused: {reason}", plugin.id),
        }
    }
}
