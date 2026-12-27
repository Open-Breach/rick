//! Acceptance (issue 409): the notebook previewer. As a plugin it loads
//! through the host with the extension its manifest claims and takes a
//! notebook ahead of the text previewer, which has it as before when the
//! plugin is not there. In the window the cells show in order with their
//! results, the source is one toggle away and is what *Copy* gives, a result
//! of 20 MiB opens and is cut with a line that says so, and a notebook that
//! is cut off shows its source and says why.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use app::{App, Command, Config};
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use ext::{Content, Extension, Previewer, Provider, Registry};
use model::SelectionChange;
use platform::{ConfigDir, Fake};
use plugins_native::{Host, Library, MANIFEST_FILE, Options, PluginStatus, PluginToml, Source};
use serde_json::{Value, json};
use tests::local;
use types::{CancelToken, Entry, EntryId};
use ui_egui::content::Drawn;
use ui_egui::preview::Slot;
use ui_egui::{EguiHost, Intent, RickUi, icons};

/// The plugin's library stem and extension id.
const STEM: &str = "ext_preview_notebook";
const ID: &str = "preview-notebook";

/// A PNG of one pixel.
const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

/// A cell of code with these results.
fn code(number: u64, source: &str, outputs: &Value) -> Value {
    json!({"cell_type": "code", "execution_count": number, "metadata": {}, "source": source, "outputs": outputs})
}

/// A notebook of version 4 with these cells.
fn notebook(cells: &[Value]) -> String {
    let notebook = json!({
        "cells": cells,
        "metadata": {
            "kernelspec": {"display_name": "Python 3", "language": "python", "name": "python3"},
            "language_info": {"name": "python"}
        },
        "nbformat": 4,
        "nbformat_minor": 5
    });
    serde_json::to_string_pretty(&notebook).unwrap_or_else(|e| panic!("{e}"))
}

/// A notebook with Markdown, code, printed text, a plot, a data table and an
/// error.
fn analysis() -> String {
    notebook(&[
        json!({"cell_type": "markdown", "metadata": {}, "source": ["# The tide\n", "\n", "Where $a_1 b_1$ holds."]}),
        code(
            3,
            "print(1)",
            &json!([
                {"output_type": "stream", "name": "stdout", "text": ["printed\n"]},
                {"output_type": "display_data", "metadata": {}, "data": {"image/png": PNG, "text/plain": "<Figure size 1x1>"}},
                {"output_type": "execute_result", "execution_count": 3, "metadata": {}, "data": {
                    "text/html": "<table><thead><tr><th>port</th></tr></thead><tbody><tr><td>Oban</td></tr></tbody></table>",
                    "text/plain": "port"}}
            ]),
        ),
        code(
            4,
            "1/0",
            &json!([{"output_type": "error", "ename": "ZeroDivisionError", "evalue": "division by zero",
                "traceback": ["\u{1b}[0;31mZeroDivisionError\u{1b}[0m: division by zero"]}]),
        ),
    ])
}

/// The text of [`analysis`] as it is shown.
const SHOWN: &str = "The tide\n\nWhere $a_1 b_1$ holds.\n\nIn [3]\n\nprint(1)\n\nprinted\n\n<Figure size 1x1>\n\nport\nOban\n\nIn [4]\n\n1/0\n\nZeroDivisionError: division by zero";

fn write(path: &Path, text: &str) {
    fs::write(path, text).unwrap_or_else(|e| panic!("{e}"));
}

/// The directory the test binary runs from, where cargo puts every
/// dependency's `cdylib` under its plain name.
fn deps_dir() -> PathBuf {
    let exe = std::env::current_exe().unwrap_or_else(|e| panic!("{e}"));
    exe.parent()
        .unwrap_or_else(|| panic!("no parent of {}", exe.display()))
        .to_owned()
}

/// Installs the plugin into `plugins_dir` with the manifest the bundler
/// would write.
fn install(plugins_dir: &Path) -> PluginToml {
    let library = deps_dir().join(format!(
        "{}{STEM}{}",
        std::env::consts::DLL_PREFIX,
        std::env::consts::DLL_SUFFIX
    ));
    assert!(library.is_file(), "not built: {}", library.display());
    let mut toml = plugins_native::describe(&library).unwrap_or_else(|e| panic!("{e}"));
    toml.library = Library::for_crate(STEM);
    let dir = plugins_dir.join(&toml.id);
    toml.write(&dir.join(MANIFEST_FILE))
        .unwrap_or_else(|e| panic!("{e}"));
    let file = toml
        .library
        .for_os(std::env::consts::OS)
        .unwrap_or_else(|| panic!("no library name for this OS"));
    fs::copy(library, dir.join(file)).unwrap_or_else(|e| panic!("{e}"));
    toml
}

/// The entry and the first 4 KiB of a file, as the kernel sees them.
fn sniff(provider: &Arc<dyn Provider>, path: &Path) -> (Entry, Vec<u8>) {
    let loc = local(path);
    runtime::block_on(async {
        let entry = provider.stat(&loc).await.unwrap_or_else(|e| panic!("{e}"));
        let bytes = ext::read_bytes(&**provider, &loc, Some(4096), &CancelToken::new())
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        (entry, bytes)
    })
}

/// The previewer a registry of these extensions picks for a file, by the
/// highest score.
fn picked(registry: &Registry, entry: &Entry, sniff: &[u8]) -> Option<Arc<dyn Previewer>> {
    registry
        .previewers()
        .iter()
        .map(|previewer| (previewer.score(entry, sniff), previewer))
        .filter(|(score, _)| *score > 0)
        .max_by_key(|(score, _)| *score)
        .map(|(_, previewer)| Arc::clone(previewer))
}

/// The plugin loads through the host, its manifest claims notebooks, and it
/// opens one ahead of the text previewer, which has it without the plugin.
#[test]
fn the_notebook_plugin_loads_through_the_host_and_opens_a_notebook() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let plugins = dir.path().join("plugins");
    let toml = install(&plugins);
    assert_eq!(toml.id, ID);
    assert_eq!(toml.previews, ["ipynb"]);
    let host = Host::load(&Options {
        dirs: vec![(Source::BesideBinary, plugins)],
        disabled: Vec::new(),
        compiled_in: Vec::new(),
        platform: None,
        prompts: None,
        settings: None,
    });
    let row = host
        .plugins()
        .iter()
        .find(|p| p.id == ID)
        .unwrap_or_else(|| panic!("no plugin {ID}: {:?}", host.plugins()));
    assert_eq!(row.status, PluginStatus::Loaded, "{:?}", row.status);

    let text = ext_preview_text::TextPreview::new();
    let mut without = Registry::new();
    let mut with = Registry::new();
    for registry in [&mut without, &mut with] {
        registry.load(&text).unwrap_or_else(|e| panic!("{e}"));
    }
    for extension in host.extensions() {
        with.load(&*extension).unwrap_or_else(|e| panic!("{e}"));
    }
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let provider: Arc<dyn Provider> = Arc::new(vfs_local::LocalProvider::new(fake));
    let path = dir.path().join("tide.ipynb");
    write(&path, &analysis());
    let (entry, bytes) = sniff(&provider, &path);
    let before = picked(&without, &entry, &bytes).map(|p| p.id().0);
    assert_eq!(before, Some("preview-text"));
    let previewer = picked(&with, &entry, &bytes).unwrap_or_else(|| panic!("none"));
    assert_eq!(previewer.id().0, ID);
    let doc =
        runtime::block_on(previewer.open(&local(&path), Arc::clone(&provider), CancelToken::new()))
            .unwrap_or_else(|e| panic!("{e}"));
    let Some(Content::Document(document)) = doc.content() else {
        panic!("no document");
    };
    assert_eq!(document.text(), SHOWN);
    // The libraries stay mapped (QUESTIONS.md 85).
    let _ = dir.keep();
    Box::leak(Box::new(host));
}

/// A window on `start` with the preview pane open and these extensions.
fn window(
    fake: &Arc<Fake>,
    start: &Path,
    extensions: Vec<Arc<dyn Extension>>,
) -> Harness<'static, RickUi> {
    let host = Arc::new(EguiHost::new());
    let app = App::new(Config {
        platform: fake.clone(),
        ui: host.clone(),
        extensions,
        config_dir: Some(fake.config_dir()),
        start: Some(local(start)),
    });
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1200.0, 700.0))
        .with_pixels_per_point(1.0)
        .with_step_dt(1.0 / 60.0)
        .build_eframe(move |cc| {
            let mut ui = RickUi::new(app, host, &cc.egui_ctx);
            ui.set_inspector_width(560.0);
            ui
        });
    until(&mut harness, "the folder is listed", |h| {
        let model = h.state().app().model();
        let tab = model.active_tab(model.focused);
        !h.state().app().is_busy() && tab.is_some_and(|(_, t)| t.listing.rows().next().is_some())
    });
    if !harness.state().inspector_open() {
        let pane = harness.state().app().model().focused;
        harness.state_mut().queue(Intent::ToggleInspector, pane);
        harness.step();
    }
    harness
}

/// Steps until `done`, at most a minute.
fn until(
    harness: &mut Harness<'_, RickUi>,
    what: &str,
    done: impl Fn(&Harness<'_, RickUi>) -> bool,
) {
    let started = Instant::now();
    loop {
        harness.step();
        if done(harness) {
            return;
        }
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "not so: {what}"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn slot<'a>(harness: &'a Harness<'_, RickUi>) -> &'a ui_egui::preview::Slot {
    let pane = harness.state().app().model().focused;
    harness
        .state()
        .previews()
        .get(pane)
        .unwrap_or_else(|| panic!("no slot"))
}

fn id_of(harness: &Harness<'_, RickUi>, name: &str) -> EntryId {
    let model = harness.state().app().model();
    model
        .active_tab(model.focused)
        .and_then(|(_, t)| t.listing.rows().find(|e| e.name == name).map(|e| e.id))
        .unwrap_or_else(|| panic!("no entry {name}"))
}

/// Selects `name` and steps until `done`.
fn select(
    harness: &mut Harness<'_, RickUi>,
    name: &str,
    done: impl Fn(&ui_egui::preview::Slot) -> bool,
) {
    let id = id_of(harness, name);
    let pane = harness.state().app().model().focused;
    harness.state_mut().app_mut().handle(
        Command::Select {
            pane,
            change: SelectionChange::Set(vec![id]),
        },
        &mut Vec::new(),
    );
    until(harness, name, |h| {
        slot(h).entry() == Some(id) && done(slot(h))
    });
    harness.step();
    harness.step();
}

fn previewers() -> Vec<Arc<dyn Extension>> {
    vec![
        Arc::new(ext_preview_text::TextPreview::new()),
        Arc::new(ext_preview_notebook::NotebookPreview::new()),
    ]
}

fn is_document(slot: &Slot) -> bool {
    matches!(slot.content_drawn(), Drawn::Document { .. })
}

fn is_source(slot: &Slot) -> bool {
    slot.content().is_none() && slot.text_view().is_some()
}

/// The pane's *Copy*, and what it put on the clipboard.
fn copied(harness: &mut Harness<'_, RickUi>, fake: &Fake) -> String {
    let before = fake.clipboard_text();
    let content = harness
        .state()
        .inspector_rect()
        .unwrap_or_else(|| panic!("pane"));
    harness
        .query_all_by_label("Copy")
        .chain(harness.query_all_by_label("Copied"))
        .find(|node| content.contains(node.rect().center()))
        .unwrap_or_else(|| panic!("no Copy in the pane"))
        .click();
    until(harness, "something is copied", |_| {
        fake.clipboard_text() != before
    });
    fake.clipboard_text().unwrap_or_default()
}

/// Clicks the *Rendered* toggle of the pane's toolbar.
fn toggle_rendered(harness: &mut Harness<'_, RickUi>) {
    let content = harness
        .state()
        .inspector_rect()
        .unwrap_or_else(|| panic!("pane"));
    harness
        .get_all_by_label(icons::RENDERED)
        .find(|node| content.contains(node.rect().center()))
        .unwrap_or_else(|| panic!("no Rendered toggle in the pane"))
        .click();
    harness.step();
}

#[test]
fn a_notebook_shows_its_cells_and_its_source() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let text = analysis();
    write(&dir.path().join("tide.ipynb"), &text);
    write(
        &dir.path().join("bare.ipynb"),
        &notebook(&[code(1, "a = 1", &json!([]))]),
    );
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = window(&fake, dir.path(), previewers());
    select(&mut harness, "tide.ipynb", is_document);
    assert_eq!(slot(&harness).previewer().map(|id| id.0), Some(ID));
    let status = slot(&harness).status().to_vec();
    assert_eq!(status[..3], ["Notebook", "Python 3", "3 cells"]);
    // One under the other: the text, the number, the code, its results, and
    // the next cell with its error.
    let mut above = f32::MIN;
    for label in [
        "The tide",
        "In [3]",
        "print(1)",
        "printed",
        "Oban",
        "In [4]",
        "1/0",
        "ZeroDivisionError: division by zero",
    ] {
        let top = harness
            .query_all_by_label_contains(label)
            .map(|node| node.rect().top())
            .find(|top| *top > above);
        above = top.unwrap_or_else(|| panic!("{label} is not below what comes before it"));
    }
    until(&mut harness, "the plot", |h| {
        h.query_by_role_and_label(Role::Image, "<Figure size 1x1>")
            .is_some()
    });

    // *Copy* gives the source, whichever of the two is shown.
    assert_eq!(copied(&mut harness, &fake), text);
    toggle_rendered(&mut harness);
    until(&mut harness, "the source", |h| is_source(slot(h)));
    toggle_rendered(&mut harness);
    until(&mut harness, "the document again", |h| is_document(slot(h)));

    select(&mut harness, "bare.ipynb", |slot| {
        slot.content_drawn() == &Drawn::Document { blocks: 2 }
    });
}

/// The window goes on while a long result is read, and shows its start.
#[test]
fn a_result_of_20_mib_opens_and_is_cut() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let long = "a line of it\n".repeat(20 * 1024 * 1024 / 13);
    let outputs = json!([{"output_type": "stream", "name": "stdout", "text": long}]);
    write(
        &dir.path().join("long.ipynb"),
        &notebook(&[code(1, "talk()", &outputs)]),
    );
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = window(&fake, dir.path(), previewers());
    select(&mut harness, "long.ipynb", is_document);
    let Some(Content::Document(document)) = slot(&harness).content() else {
        panic!("no document");
    };
    let text = document.text();
    assert!(text.len() < 100 * 1024, "{}", text.len());
    assert!(text.ends_with("Cut off here, it goes on in the file."));
}

/// A notebook that is cut off shows its source and says why; without the
/// plugin every notebook is text, as before.
#[test]
fn a_damaged_notebook_and_one_without_the_plugin_show_their_source() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let whole = analysis();
    write(&dir.path().join("half.ipynb"), &whole[..whole.len() / 2]);
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = window(&fake, dir.path(), previewers());
    select(&mut harness, "half.ipynb", is_source);
    assert_eq!(slot(&harness).previewer().map(|id| id.0), Some(ID));
    let status = slot(&harness).status().join(" · ");
    assert!(status.contains("damaged or incomplete"), "{status}");

    let mut extensions = previewers();
    extensions.remove(1);
    let mut harness = window(&fake, dir.path(), extensions);
    select(&mut harness, "half.ipynb", is_source);
    assert_eq!(
        slot(&harness).previewer().map(|id| id.0),
        Some("preview-text")
    );
}
