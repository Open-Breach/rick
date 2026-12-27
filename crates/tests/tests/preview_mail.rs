//! Acceptance (issue 408): the mail previewer. As a plugin it loads through
//! the host with the extension its manifest claims and takes a message ahead
//! of the text previewer, which has it as before when the plugin is not
//! there. In the window the headers, the text with the picture the message
//! holds and the attachments show, a picture of the web does not and nobody
//! asks for it, the source is one toggle away and is what *Copy* gives, and
//! a damaged message says that it is.

use std::fmt::Write as _;
use std::fs;
use std::net::TcpListener;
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
use tests::local;
use types::{CancelToken, Entry, EntryId};
use ui_egui::content::Drawn;
use ui_egui::{EguiHost, Intent, RickUi};

/// The plugin's library stem and extension id.
const STEM: &str = "ext_preview_mail";
const ID: &str = "preview-mail";

/// A picture of one colour, 40 by 20.
fn picture() -> Vec<u8> {
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(40, 20, image::Rgb([200, 60, 20]))
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap_or_else(|e| panic!("{e}"));
    bytes.into_inner()
}

/// Bytes as quoted-printable, all of them escaped.
fn quoted(bytes: &[u8]) -> String {
    let mut out = String::new();
    for line in bytes.chunks(24) {
        for byte in line {
            let _ = write!(out, "={byte:02X}");
        }
        out.push_str("=\r\n");
    }
    out
}

/// Writes a message with a text, the same in HTML with a picture inside and
/// one at `web`, and two attachments. The sender is in UTF-8, the subject in
/// ISO-8859-1.
fn write_mail(path: &Path, web: &str) {
    let mail = format!(
        "From: =?utf-8?Q?J=C3=BCrgen_M=C3=BCller?= <juergen@example.org>\r\n\
To: Ann Lee <ann@example.org>\r\n\
Date: Sat, 20 Nov 2021 14:22:01 -0800\r\n\
Subject: =?ISO-8859-1?Q?Gr=FC=DFe?=\r\n\
MIME-Version: 1.0\r\n\
Content-Type: multipart/mixed; boundary=m\r\n\r\n\
--m\r\nContent-Type: multipart/alternative; boundary=a\r\n\r\n\
--a\r\nContent-Type: text/plain\r\n\r\nThe plain version.\r\n\
--a\r\nContent-Type: multipart/related; boundary=r\r\n\r\n\
--r\r\nContent-Type: text/html; charset=utf-8\r\n\r\n\
<p>The rich version.</p><p><img src=\"cid:map@x\" alt=\"the map\"></p>\
<p><img src=\"{web}\" alt=\"from the web\"></p>\r\n\
--r\r\nContent-Type: image/png\r\nContent-ID: <map@x>\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\n\
{}\r\n--r--\r\n--a--\r\n\
--m\r\nContent-Type: application/pdf\r\nContent-Disposition: attachment; filename=report.pdf\r\n\r\n%PDF\r\n\
--m\r\nContent-Type: text/csv\r\nContent-Disposition: attachment; filename=rates.csv\r\n\r\na,b\r\n--m--\r\n",
        quoted(&picture())
    );
    fs::write(path, mail).unwrap_or_else(|e| panic!("{e}"));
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

/// The plugin loads through the host, its manifest claims EML, and it opens
/// a message ahead of the text previewer, which has it without the plugin.
#[test]
fn the_mail_plugin_loads_through_the_host_and_opens_a_message() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let plugins = dir.path().join("plugins");
    let toml = install(&plugins);
    assert_eq!(toml.id, ID);
    assert_eq!(toml.previews, ["eml"]);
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
    let path = dir.path().join("greetings.eml");
    write_mail(&path, "http://web.example/spy.png");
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
    let shown = document.text();
    assert!(shown.starts_with("Grüße\n"), "{shown}");
    assert!(
        shown.contains("Jürgen Müller <juergen@example.org>"),
        "{shown}"
    );
    // A file with the name that is no message stays with the text previewer.
    let notes = dir.path().join("notes.eml");
    fs::write(&notes, "Dear Ann,\n").unwrap_or_else(|e| panic!("{e}"));
    let (entry, bytes) = sniff(&provider, &notes);
    let other = picked(&with, &entry, &bytes).map(|p| p.id().0);
    assert_eq!(other, Some("preview-text"));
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

fn mails() -> Vec<Arc<dyn Extension>> {
    vec![
        Arc::new(ext_preview_text::TextPreview::new()),
        Arc::new(ext_preview_mail::MailPreview::new()),
    ]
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

#[test]
fn a_message_shows_in_the_pane_and_the_web_is_not_asked() {
    // The web, as far as this message knows it.
    let web = TcpListener::bind("127.0.0.1:0").unwrap_or_else(|e| panic!("{e}"));
    web.set_nonblocking(true).unwrap_or_else(|e| panic!("{e}"));
    let address = web.local_addr().unwrap_or_else(|e| panic!("{e}"));
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    write_mail(
        &dir.path().join("greetings.eml"),
        &format!("http://{address}/spy.png"),
    );
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = window(&fake, dir.path(), mails());
    select(&mut harness, "greetings.eml", |slot| {
        slot.content_drawn() != &Drawn::None
    });
    assert_eq!(slot(&harness).previewer().map(|id| id.0), Some(ID));
    for text in [
        "Grüße",
        "Jürgen Müller <juergen@example.org>",
        "Ann Lee <ann@example.org>",
        "2021-11-20 14:22:01 -08:00",
        "The rich version.",
        "report.pdf",
        "application/pdf",
        "rates.csv",
        "2 attachments",
        "1 picture from the web not loaded",
    ] {
        assert!(
            harness.query_all_by_label_contains(text).next().is_some(),
            "{text}"
        );
    }
    assert!(
        harness
            .query_all_by_label_contains("The plain version.")
            .next()
            .is_none()
    );
    // The picture inside shows at its size; the one of the web is its alt
    // text, and no request for it was made.
    let map = harness.get_by_role_and_label(Role::Image, "the map").rect();
    assert_eq!(map.size(), egui::vec2(40.0, 20.0));
    assert!(
        harness
            .query_by_role_and_label(Role::Image, "from the web")
            .is_none()
    );
    for _ in 0..30 {
        harness.step();
    }
    let request = web.accept().map(|_| ()).map_err(|e| e.kind());
    assert_eq!(request, Err(std::io::ErrorKind::WouldBlock));
    // The source: what *Copy* gives, whatever shows.
    let source = copied(&mut harness, &fake);
    assert!(
        source.starts_with("From: =?utf-8?Q?J=C3=BCrgen"),
        "{source}"
    );
}

/// A message cut off in the middle says so above what can be read of it.
#[test]
fn a_damaged_message_says_so() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let path = dir.path().join("half.eml");
    write_mail(&path, "http://web.example/spy.png");
    let whole = fs::read_to_string(&path).unwrap_or_else(|e| panic!("{e}"));
    let (start, _) = whole
        .split_once("--r--")
        .unwrap_or_else(|| panic!("no end of a part"));
    fs::write(&path, start).unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut harness = window(&fake, dir.path(), mails());
    select(&mut harness, "half.eml", |slot| {
        slot.content_drawn() != &Drawn::None
    });
    for text in ["This message is damaged or incomplete", "The rich version."] {
        assert!(
            harness.query_all_by_label_contains(text).next().is_some(),
            "{text}"
        );
    }
}
