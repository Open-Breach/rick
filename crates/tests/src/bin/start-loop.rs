//! Temporary (issue 390): the start of the benchmark `startup`, many times
//! in one process, for a profiler, and its parts on their own.
#![allow(clippy::unwrap_used, clippy::unchecked_time_subtraction)]
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui_kittest::Harness;
use platform::{ConfigDir as _, Fake};
use ui_egui::{EguiHost, RickUi};

fn median(mut all: Vec<Duration>) -> Duration {
    all.sort_unstable();
    all[all.len() / 2]
}

fn time<T>(name: &str, mut f: impl FnMut() -> T) -> T {
    let mut all = Vec::new();
    let mut last = None;
    for _ in 0..15 {
        let started = Instant::now();
        last = Some(f());
        all.push(started.elapsed());
    }
    let first = all[0];
    println!("{name}: first {first:?}, median {:?}", median(all));
    last.unwrap()
}

fn main() {
    let folder = std::env::args_os().nth(1).unwrap();
    let n: usize = std::env::args().nth(2).unwrap().parse().unwrap();
    let system = time("read the system fonts", platform::fonts::system);
    for (name, font) in [("ui", &system.ui), ("mono", &system.mono)] {
        if let Some(font) = font {
            println!("{name}: {} {} bytes", font.family, font.bytes.len());
        }
    }
    time("make the definitions", || {
        ui_egui::fonts::definitions(&system)
    });
    for (name, fonts) in [
        ("bundled", platform::Fonts::default()),
        ("system", system.clone()),
    ] {
        time(&format!("a frame of text, {name} fonts"), || {
            let ctx = egui::Context::default();
            ui_egui::fonts::install(&ctx, &fonts);
            ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.label("The quick brown fox jumps over the lazy dog 0123456789");
            })
        });
        // The sizes and weights of Rick's own window.
        let ctx = egui::Context::default();
        ui_egui::fonts::install(&ctx, &fonts);
        for pass in ["first", "second"] {
            let started = Instant::now();
            let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
                for size in [11.0, 12.0, 13.0] {
                    for font in [
                        egui::FontId::proportional(size),
                        egui::FontId::monospace(size),
                        ui_egui::fonts::medium(size),
                    ] {
                        let text = "The quick brown fox jumps over the lazy dog 0123456789";
                        ui.label(egui::RichText::new(text).font(font));
                    }
                }
            });
            println!("nine fonts, {name}, {pass} frame: {:?}", started.elapsed());
        }
    }
    let (mut apps, mut news, mut rest) = (Vec::new(), Vec::new(), Vec::new());
    for _ in 0..n {
        let platform = Arc::new(Fake::new().unwrap());
        let config_dir = platform.config_dir();
        let start = types::Location::new(
            vfs_local::PROVIDER_ID,
            platform::paths::from_path(Path::new(&folder)),
        );
        let started = Instant::now();
        let ui = Arc::new(EguiHost::new());
        let app = app::App::new(app::Config {
            platform,
            ui: ui.clone(),
            extensions: vec![
                Arc::new(ext_preview_text::TextPreview::new()),
                Arc::new(ext_preview_code::CodePreview::new()),
                Arc::new(ext_preview_image::ImagePreview::new()),
                Arc::new(ext_preview_pdf::PdfPreview::new()),
            ],
            config_dir: Some(config_dir),
            start: Some(start),
        });
        apps.push(started.elapsed());
        let new = std::cell::Cell::new(Duration::ZERO);
        let begun = Instant::now();
        let harness = Harness::builder()
            .with_size(egui::vec2(1100.0, 720.0))
            .build_eframe(|cc| {
                let started = Instant::now();
                let ui = RickUi::new(app, ui, &cc.egui_ctx);
                new.set(started.elapsed());
                ui
            });
        news.push(new.get());
        rest.push(begun.elapsed() - new.get());
        drop(harness);
    }
    println!(
        "{n} starts: application {:?}, RickUi::new {:?}, frames {:?}",
        median(apps),
        median(news),
        median(rest)
    );
}
