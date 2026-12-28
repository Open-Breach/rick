//! Temporary (issue 390): the start of the benchmark `startup`, many times
//! in one process, for a profiler, and its parts on their own.
#![allow(
    clippy::too_many_lines,
    clippy::manual_flatten,
    clippy::unwrap_used,
    unsafe_code,
    clippy::unchecked_time_subtraction
)]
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

/// The processor time of this thread.
fn cpu() -> Duration {
    #[allow(clashing_extern_declarations)]
    unsafe extern "C" {
        fn clock_gettime(clock: i32, time: *mut [i64; 2]) -> i32;
    }
    let mut time = [0; 2];
    let clock = if cfg!(target_os = "macos") { 16 } else { 3 };
    // SAFETY: a timespec is two 64-bit numbers on the systems this runs on.
    unsafe { clock_gettime(clock, &raw mut time) };
    Duration::new(time[0].unsigned_abs(), u32::try_from(time[1]).unwrap())
}

/// Wall and processor time of `f` in milliseconds.
fn both<T>(f: impl FnOnce() -> T) -> (T, String) {
    let (wall, used) = (Instant::now(), cpu());
    let out = f();
    let (wall, used) = (wall.elapsed(), cpu().saturating_sub(used));
    let ms = |d: Duration| d.as_secs_f64() * 1000.0;
    (out, format!("{:.1}/{:.1}", ms(wall), ms(used)))
}

struct Timed(RickUi, Arc<std::sync::Mutex<Vec<String>>>);

impl eframe::App for Timed {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ((), took) = both(|| self.0.ui(ui, frame));
        self.1.lock().unwrap().push(took);
    }
}

/// A few starts as the benchmark `startup` makes them, each told apart.
fn each(folder: &str) {
    for i in 0..5 {
        let platform = Arc::new(Fake::new().unwrap());
        let config_dir = platform.config_dir();
        let start = types::Location::new(
            vfs_local::PROVIDER_ID,
            platform::paths::from_path(Path::new(folder)),
        );
        let begun = Instant::now();
        let (extensions, made) = both(|| -> Vec<Arc<dyn ext::Extension>> {
            vec![
                Arc::new(ext_preview_text::TextPreview::new()),
                Arc::new(ext_preview_code::CodePreview::new()),
                Arc::new(ext_preview_image::ImagePreview::new()),
                Arc::new(ext_preview_pdf::PdfPreview::new()),
                Arc::new(ext_git::GitExtension::new()),
            ]
        });
        let host = Arc::new(EguiHost::new());
        let ui = host.clone();
        let (app, application) = both(|| {
            app::App::new(app::Config {
                platform,
                ui,
                extensions,
                config_dir: Some(config_dir),
                start: Some(start),
            })
        });
        let frames = Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut new = String::new();
        let (harness, harnessed) = both(|| {
            Harness::builder()
                .with_size(egui::vec2(1100.0, 720.0))
                .build_eframe(|cc| {
                    let (ui, took) = both(|| RickUi::new(app, host, &cc.egui_ctx));
                    new = took;
                    Timed(ui, frames.clone())
                })
        });
        println!(
            "start {i}: {:.1} ms; wall/cpu: extensions {made}, application {application}, harness {harnessed}, of it new {new}, ui {}",
            begun.elapsed().as_secs_f64() * 1000.0,
            frames.lock().unwrap().join(" ")
        );
        drop(harness);
    }
}

fn main() {
    let folder = std::env::args_os().nth(1).unwrap();
    if std::env::args().nth(2).as_deref() == Some("each") {
        return each(&folder.to_string_lossy());
    }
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
    let hinted = |hinted: bool| {
        let mut fonts = system.clone();
        for font in [&mut fonts.ui, &mut fonts.medium, &mut fonts.mono] {
            if let Some(font) = font {
                font.hinted = hinted;
            }
        }
        fonts
    };
    for (name, fonts, leak) in [
        ("bundled", platform::Fonts::default(), false),
        ("system hinted", hinted(true), false),
        ("system not hinted", hinted(false), false),
        ("system hinted, not copied", hinted(true), true),
        ("system not hinted, not copied", hinted(false), true),
    ] {
        // The sizes and weights of Rick's own window.
        for _ in 0..3 {
            let mut fonts = ui_egui::fonts::definitions(&fonts);
            if leak {
                for data in fonts.font_data.values_mut() {
                    let data = Arc::make_mut(data);
                    let bytes: &'static [u8] = data.font.to_vec().leak();
                    data.font = bytes.into();
                }
            }
            let ctx = egui::Context::default();
            let started = Instant::now();
            ctx.set_fonts(fonts);
            let mut passes = Vec::new();
            for _ in 0..2 {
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
                passes.push(started.elapsed());
            }
            println!("nine fonts, {name}: one and two frames {passes:?}");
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
