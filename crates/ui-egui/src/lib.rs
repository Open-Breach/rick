//! The egui user interface: the eframe shell around [`app::App`].
//!
//! [`RickUi`] implements [`eframe::App`]. Each frame it polls the app for
//! what listings, watches and jobs delivered, turns key presses into
//! [`Intent`]s through the [`KeyMap`], draws every window from the model,
//! and hands the user's requests back to the app as `Command`s. Nothing here
//! mutates the model. [`dnd`] carries a drag of entries across the frame:
//! the rows are drag sources, the folders, panes, breadcrumbs, tab headers
//! and side-panel entries register as drop zones, and the end of the frame
//! turns a release into a `Command`. The first window is eframe's root
//! viewport; every further window of the model is a viewport of its own
//! drawn from the same state in the same frame, so all of them share one
//! app, one job table and one undo log.
//!
//! [`run`] opens the first window and takes the app once the window is
//! there. The app is made with an [`EguiHost`], which is how actions ask
//! the user questions without blocking a frame.

#![forbid(unsafe_code)]
// egui speaks f32 and rows are counted in usize; the conversions between
// counts, offsets and sizes are intended.
#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap
)]

pub mod about;
mod chords;
pub mod columns;
pub mod compare;
pub mod conflict;
pub mod console;
pub mod content;
pub mod copy_button;
pub mod dialog;
pub mod dnd;
pub mod dock;
pub mod drag;
pub mod extensions;
mod fallback;
mod focus;
pub mod fonts;
pub mod format;
pub mod frame;
mod groups;
pub mod hash;
pub mod host;
pub mod icons;
pub mod info_card;
pub mod inline;
pub mod inspector;
pub mod integration;
pub mod keys;
mod kinds;
pub mod licences;
pub mod marquee;
mod menu_key;
pub mod menus;
pub mod operations;
pub mod overview;
pub mod palette;
pub mod pane;
pub mod paths;
pub mod plugin_text;
pub mod portal;
pub mod preview;
pub mod properties;
pub mod question;
pub mod row;
pub mod search;
pub mod settings_ui;
pub mod share_dialog;
pub mod shell;
pub mod shortcuts;
pub mod side_panel;
pub mod suggestion;
pub mod surface;
pub mod tab_row;
pub mod table;
pub mod theme;
pub mod thumbs;
pub mod timeline_bar;
mod view_options;
pub mod views;
pub mod widgets;

use std::sync::Arc;

use app::App;

pub use host::{Ask, EguiHost};
pub use inline::{EditKind, RowEdit};
pub use keys::{Intent, KeyMap};
pub use pane::{HANDLE_WIDTH, footer_height, toolbar_height};
pub use shell::{
    APP_ID, DOCK_TILE, DOCK_TILE_PITCH, Dispatched, Relaunch, Request, RickUi, TabUi, WindowUi,
    viewport_builder,
};

/// Opens the first window and runs until the last one closes. `prepare`
/// gives the application once the window and its renderer are there and
/// before the first frame, up to which the window is hidden: the binary
/// makes it on another thread in the meantime. With it comes what the About dialog shows
/// and `rick --version` prints: the binary's version, commit, target, build
/// date, toolchain, contributors and the generated component list
/// ([`about::Build`]). `platform` is the application's, and `setting` the
/// frame its settings ask for. `externals` is where the single-instance
/// endpoint delivers a second launch's command line, drained before every
/// frame of the first window; `relaunch` continues Rick from the copy the
/// integration dialog installed it to ([`Relaunch`]).
///
/// # Errors
///
/// The error eframe reports when the window or its renderer cannot be set
/// up. It is the same error when `prepare` gives no application, and no
/// window is shown then; the reason is the caller's.
pub fn run(
    title: &str,
    platform: Arc<dyn platform::Platform>,
    setting: model::WindowFrame,
    prepare: impl FnOnce() -> Option<(about::Build, App)>,
    host: Arc<EguiHost>,
    externals: Option<app::ExternalReceiver>,
    relaunch: Option<Relaunch>,
) -> eframe::Result {
    // Rick draws its own title row. Where the system keeps its controls
    // (macOS), the title bar goes but the window keeps its buttons; elsewhere
    // the decorations go altogether. The restored session's focused window
    // is the first one; its geometry is applied by the first frame.
    let chrome = platform.window_chrome();
    // Where Rick draws the frame the first window asks for transparency,
    // unless `rick.toml` says not to, and the probe finds out, before the
    // first frame, whether the window got it (`surface`). Not on X11,
    // where the answer says nothing: there the frame is the plain one
    // unless `rick.toml` asks for the shadow.
    let x11 = platform.on_x11();
    let asks = !chrome.native_controls && frame::asks_transparency(setting, x11);
    let probe = asks.then(surface::Probe::default);
    let mut options = eframe::NativeOptions {
        viewport: viewport_builder(title, chrome, None, asks),
        ..Default::default()
    };
    if let Some(probe) = &probe {
        options.wgpu_options = probe.wgpu_options();
    }
    // Finding the system's fonts can start programs and wait for them: it
    // goes on beside the window's own start.
    let fonts = runtime::handle().spawn_blocking(move || platform.system_fonts());
    menu_key::run(
        title,
        options,
        Box::new(move |cc| {
            let (build, app) = prepare().ok_or("there is no application for the window")?;
            // A panic was reported where it happened; the bundled fonts do.
            let fonts = runtime::block_on(fonts).unwrap_or_default();
            // The frame of every window, chosen once: a window not known
            // to be transparent gets the plain one.
            let blends = probe.as_ref().and_then(surface::Probe::blends);
            let mode = frame::Mode::of(setting, x11, blends);
            // One line for whoever reads the log: what draws, and which
            // frame came of it. The fallback is silent for the user.
            let adapter = cc
                .wgpu_render_state
                .as_ref()
                .map(|state| state.adapter.get_info());
            tracing::info!(
                backend = adapter.as_ref().map_or("none", |a| a.backend.to_str()),
                adapter = adapter.as_ref().map_or("none", |a| a.name.as_str()),
                frame = if chrome.native_controls {
                    "system"
                } else {
                    mode.name()
                },
                surface = match blends {
                    Some(true) => "transparent",
                    Some(false) => "opaque",
                    None => "not checked",
                },
                "graphics and window frame"
            );
            let mut ui = RickUi::with_fonts(app, host, &cc.egui_ctx, &fonts)
                .with_build(build)
                .with_frame(mode);
            if let Some(externals) = externals {
                ui = ui.with_externals(externals);
            }
            if let Some(relaunch) = relaunch {
                ui = ui.with_relaunch(relaunch);
            }
            Ok(Box::new(ui))
        }),
    )
}

/// Loads the English strings, once: for a unit test that reads a text the
/// UI shows. The application does this at its start.
#[cfg(test)]
pub(crate) fn english() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| ext::i18n::add_bundled("en", app::LOCALE_EN));
}

/// Chooses German, with the strings the application bundles, for the unit
/// test `test` (`plugin_text::tests::a_name`), and says whether the test
/// goes on. The language is the process's, which the other tests read
/// English in: the first call runs the test again in a process of its own,
/// passes its failure on and says `false`; there the call says `true`.
#[cfg(test)]
pub(crate) fn german(test: &str) -> bool {
    /// Names the test of the second process, in its environment.
    const MARK: &str = "RICK_TEST_GERMAN";
    if std::env::var(MARK).is_ok_and(|name| name == test) {
        english();
        for plugin in app::PLUGIN_LOCALES_DE {
            ext::i18n::add_bundled("de", plugin);
        }
        ext::i18n::add_bundled("de", app::LOCALE_DE);
        ext::i18n::set_language(Some("de"));
        return true;
    }
    let exe = std::env::current_exe().unwrap_or_else(|e| panic!("{e}"));
    let output = std::process::Command::new(&exe)
        .args([test, "--exact", "--nocapture"])
        .env(MARK, test)
        .output()
        .unwrap_or_else(|e| panic!("{}: {e}", exe.display()));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.contains("test result: ok. 1 passed;"),
        "{test} in German:\n{stdout}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    false
}
