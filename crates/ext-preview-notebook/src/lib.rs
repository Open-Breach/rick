//! Jupyter notebooks as documents instead of as the JSON they are (SPEC.md,
//! *Preview support*).
//!
//! The cells come in order: text through the Markdown reader of
//! `ext-preview-markup`, code with the language of the notebook and its
//! number, and under it what it gave: printed text without colour codes,
//! PNG and JPEG pictures, tables, errors. What only a script or another
//! program can show is named. Formulas stay as they are written.
//!
//! The source is one *Rendered* toggle away ([`RENDERED`]), as for a
//! Markdown file, and the pane's *Copy* puts it on the clipboard. A notebook
//! that cannot be shown, one of an older format than 4 or a damaged one,
//! shows its source and says why.
//!
//! Files from anywhere are looked at by selecting them. No code and no
//! script runs, nothing is loaded from the network, and what is read and
//! shown is bounded.
//!
//! This crate is a plugin: it builds as a `cdylib` the host loads from
//! `plugins/preview-notebook/` through the entry point [`ext::plugin!`]
//! declares, and as an `rlib` for the binary's opt-in `preview-notebook`
//! feature and the tests.

// `deny`, not `forbid`: the entry point's export carries its own
// allowance (QUESTIONS.md 82).
#![deny(unsafe_code)]

mod error;
mod math;
mod page;
mod read;
mod terminal;

use std::panic::AssertUnwindSafe;
use std::sync::Arc;

use ext::i18n::number;
use ext::{
    API_VERSION, Block, Capabilities, Content, ControlId, ControlValue, Document, Extension, Frame,
    Icon, InfoSection, Manifest, Platforms, Points, PreviewControl, PreviewDoc, Previewer,
    Provider, Registry, RenderRequest, Text, TextLayer, Version, async_trait, t,
};
use ext_preview_code::{CodeDoc, WINDOW};
use types::{CancelToken, Entry, EntryKind, Error, ExtId, Location};

pub use error::NotebookError;

/// The extension id.
pub const ID: ExtId = ExtId("preview-notebook");

/// The Rendered toggle's id: the document rather than the source.
pub const RENDERED: ControlId = ControlId("notebook.rendered");

/// Files above this show the start of their source: a notebook is read as a
/// whole.
pub const MAX_BYTES: usize = 128 * 1024 * 1024;

/// The file name extensions the previewer claims.
const PREVIEWS: &[&str] = &["ipynb"];

/// The score for a notebook: above the text previewer's 40.
const SCORE: u8 = 200;

/// The extension: registers [`NotebookPreviewer`].
#[derive(Debug)]
pub struct NotebookPreview {
    manifest: Manifest,
}

impl Default for NotebookPreview {
    fn default() -> Self {
        Self::new()
    }
}

impl NotebookPreview {
    /// The extension with its manifest.
    #[must_use]
    pub fn new() -> Self {
        Self {
            manifest: Manifest {
                id: ID,
                name: "Notebook preview",
                description: "Previews Jupyter notebooks: the text, the code and its results, with a switch to the source.",
                icon: "FILE_TEXT",
                version: Version::parse(env!("CARGO_PKG_VERSION"))
                    .unwrap_or_else(|_| Version::new(0, 0, 0)),
                api_version: API_VERSION,
                requires: Capabilities::empty(),
                points: Points::PREVIEWER,
                platforms: Platforms::ALL,
                previews: PREVIEWS,
                markers: &[],
                permissions: &[],
                connections: &[],
                commands: &[],
            },
        }
    }
}

impl Extension for NotebookPreview {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn register(&self, reg: &mut Registry) -> Result<(), Error> {
        reg.translations(&[
            ("en", include_str!("../locales/en.ftl")),
            ("de", include_str!("../locales/de.ftl")),
        ]);
        // The source view is the code previewer's document.
        for (language, source) in ext_preview_code::TRANSLATIONS {
            ext::i18n::add_bundled(language, source);
        }
        reg.previewer(Arc::new(NotebookPreviewer));
        Ok(())
    }
}

#[cfg(not(feature = "boundary"))]
ext::plugin!(|| Arc::new(NotebookPreview::new()) as Arc<dyn Extension>);
#[cfg(feature = "boundary")]
plugin_sdk::plugin!(
    || Arc::new(NotebookPreview::new()) as Arc<dyn Extension>,
    protocol_min = 2
);

/// Whether a file that starts with `bytes` is an object with a key of a
/// notebook.
fn is_notebook(bytes: &[u8]) -> bool {
    let text = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let keys: [&[u8]; 4] = [
        b"\"cells\"",
        b"\"metadata\"",
        b"\"nbformat\"",
        b"\"worksheets\"",
    ];
    text.trim_ascii_start().starts_with(b"{")
        && keys
            .iter()
            .any(|key| text.windows(key.len()).any(|part| part == *key))
}

/// Previews notebooks.
#[derive(Debug, Default)]
pub struct NotebookPreviewer;

#[async_trait]
impl Previewer for NotebookPreviewer {
    fn id(&self) -> ExtId {
        ID
    }

    /// By name and content: a file of that name which is none stays with the
    /// text previewer.
    fn score(&self, entry: &Entry, sniff: &[u8]) -> u8 {
        let named = entry
            .name
            .rsplit_once('.')
            .is_some_and(|(_, ext)| PREVIEWS.iter().any(|known| ext.eq_ignore_ascii_case(known)));
        // Asked by the name alone, there is no content.
        if entry.kind == EntryKind::File && named && (sniff.is_empty() || is_notebook(sniff)) {
            SCORE
        } else {
            0
        }
    }

    async fn open(
        &self,
        loc: &Location,
        provider: Arc<dyn Provider>,
        cancel: CancelToken,
    ) -> Result<Box<dyn PreviewDoc>, Error> {
        let size = provider.stat(loc).await.ok().and_then(|e| e.size);
        // One that is too large is read no further than it is shown.
        let limit = if size.is_some_and(|size| size > MAX_BYTES as u64) {
            WINDOW
        } else {
            MAX_BYTES
        };
        let bytes = ext::read_bytes(&*provider, loc, Some(limit + 1), &cancel).await?;
        let token = cancel.clone();
        let mut doc = ext::blocking(move || NotebookDoc::open(bytes, size, &token)).await?;
        if let Ok(shown) = &mut doc.shown {
            // The pictures beside the notebook, as for a Markdown file.
            let document = Arc::make_mut(&mut shown.document);
            ext_preview_markup::load_images(document, loc, &*provider, &cancel).await?;
        }
        tracing::debug!(path = %loc.path.to_string_lossy(), ?doc, "notebook: opened");
        Ok(Box::new(doc))
    }
}

/// A notebook that is shown as a document.
#[derive(Debug)]
struct Shown {
    document: Arc<Document>,
    /// How many cells there are, and how many are shown.
    count: usize,
    cells: usize,
    /// How many pictures are not shown.
    left_out: usize,
    format: String,
    title: Option<String>,
    kernel: Option<String>,
    language: Option<String>,
}

/// An opened notebook: the document and, behind the Rendered toggle, the
/// source.
pub struct NotebookDoc {
    source: CodeDoc,
    /// The document, or why there is none.
    shown: Result<Shown, NotebookError>,
    rendered: bool,
    size: u64,
    /// Whether the source goes on after what is shown of it.
    cut: bool,
}

impl std::fmt::Debug for NotebookDoc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NotebookDoc")
            .field("cells", &self.shown.as_ref().map(|shown| shown.count))
            .field("rendered", &self.rendered)
            .field("size", &self.size)
            .finish_non_exhaustive()
    }
}

impl NotebookDoc {
    /// Opens the notebook in `bytes`, the start of a file of `size` bytes
    /// where those are more than [`MAX_BYTES`]. Parses and decodes, so it
    /// belongs on a worker thread. A file that is no notebook Rick can show
    /// is no error: it shows its source.
    ///
    /// # Errors
    ///
    /// `Error::Cancelled` once `cancel` fires.
    pub fn open(
        mut bytes: Vec<u8>,
        size: Option<u64>,
        cancel: &CancelToken,
    ) -> Result<Self, Error> {
        let size = size.unwrap_or(0).max(bytes.len() as u64);
        let cut = bytes.len() > WINDOW;
        // The name says that it is JSON: colours and *Pretty print*.
        let start = &bytes[..bytes.len().min(WINDOW)];
        let source = CodeDoc::new("notebook.json", start, cut, Some(size));
        let shown = if size > MAX_BYTES as u64 {
            Err(NotebookError::TooLarge)
        } else {
            guarded(|| Shown::read(&mut bytes, cancel))
        };
        if matches!(shown, Err(NotebookError::Cancelled)) {
            return Err(Error::Cancelled);
        }
        Ok(Self {
            source,
            shown,
            rendered: true,
            size,
            cut,
        })
    }

    /// The document; `None` where only the source can be shown.
    #[must_use]
    pub fn document(&self) -> Option<&Arc<Document>> {
        self.shown.as_ref().ok().map(|shown| &shown.document)
    }

    /// Why only the source can be shown.
    #[must_use]
    pub fn failure(&self) -> Option<&NotebookError> {
        self.shown.as_ref().err()
    }
}

impl Shown {
    fn read(bytes: &mut [u8], cancel: &CancelToken) -> Result<Self, NotebookError> {
        let notebook = read::notebook(bytes, cancel)?;
        let about = &notebook.about;
        let language = [&about.language.name, &about.kernel.language]
            .into_iter()
            .find_map(line);
        let page = page::page(&notebook, language.as_deref(), cancel)?;
        let version = line(&about.language.version);
        let format = match (notebook.format, notebook.minor) {
            (Some(major), Some(minor)) => format!("Jupyter Notebook {major}.{minor}"),
            _ => "Jupyter Notebook".to_owned(),
        };
        Ok(Self {
            title: line(&about.title).or_else(|| heading(&page.document)),
            document: Arc::new(page.document),
            count: notebook.count,
            cells: page.cells,
            left_out: page.left_out,
            format,
            kernel: line(&about.kernel.display_name).or_else(|| line(&about.kernel.name)),
            language: language.map(|name| match version {
                Some(version) => format!("{name} {version}"),
                None => name,
            }),
        })
    }
}

/// A name the file gives, on one line; `None` for an empty one.
fn line(text: &read::Text) -> Option<String> {
    one_line(&text.text)
}

fn one_line(text: &str) -> Option<String> {
    let words: Vec<&str> = text
        .split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|word| !word.is_empty())
        .collect();
    (!words.is_empty()).then(|| words.join(" ").chars().take(200).collect())
}

/// The first heading of the document.
fn heading(document: &Document) -> Option<String> {
    let found = document
        .blocks
        .iter()
        .find(|block| matches!(block, Block::Heading { .. }))?;
    let heading = Document {
        blocks: vec![found.clone()],
    };
    one_line(&heading.text())
}

/// Runs a reader over a file from anywhere: should it panic on one, the file
/// is as unreadable as a damaged one, and the plugin stays.
fn guarded<T>(work: impl FnOnce() -> Result<T, NotebookError>) -> Result<T, NotebookError> {
    std::panic::catch_unwind(AssertUnwindSafe(work))
        .unwrap_or_else(|_| Err(NotebookError::Damaged(t!("preview-notebook-reason-unread"))))
}

/// A byte count as `n B`, `n.n KiB` or `n.n MiB`.
fn format_size(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    // Sizes shown to one decimal; the precision loss is immaterial.
    #[allow(clippy::cast_precision_loss)]
    let value = bytes as f64;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if value < KIB * KIB {
        format!("{} KiB", number(value / KIB, 1))
    } else {
        format!("{} MiB", number(value / (KIB * KIB), 1))
    }
}

impl PreviewDoc for NotebookDoc {
    fn pages(&self) -> Option<usize> {
        None
    }

    /// The source, whatever the toggle: the view when it is off, and the
    /// fallback for a pane that lays out no documents.
    fn render(&mut self, page: usize, req: RenderRequest) -> Result<Frame, Error> {
        self.source.render(page, req)
    }

    fn text_layer(&self) -> Option<&TextLayer> {
        self.source.text_layer()
    }

    fn content(&self) -> Option<Content> {
        self.document()
            .filter(|_| self.rendered)
            .map(|document| Content::Document(Arc::clone(document)))
    }

    /// *File info*: what the notebook says about itself, as far as it does.
    fn sections(&self) -> Vec<InfoSection> {
        let mut rows = match &self.shown {
            Ok(shown) => vec![
                (t!("preview-notebook-format"), Some(shown.format.clone())),
                (t!("preview-notebook-title"), shown.title.clone()),
                (t!("preview-notebook-kernel"), shown.kernel.clone()),
                (t!("preview-notebook-language"), shown.language.clone()),
                (t!("preview-notebook-cells"), Some(shown.count.to_string())),
            ],
            Err(error) => vec![
                (
                    t!("preview-notebook-format"),
                    Some("Jupyter Notebook".to_owned()),
                ),
                (t!("preview-notebook-preview"), Some(error.to_string())),
            ],
        };
        rows.push((t!("preview-notebook-size"), Some(format_size(self.size))));
        let start = self
            .cut
            .then(|| t!("preview-notebook-first", size = "1 MiB"));
        rows.push((t!("preview-notebook-source"), start));
        vec![InfoSection {
            id: "file",
            title: Text("preview-notebook-file-info"),
            icon: Icon::Info,
            rows: rows
                .into_iter()
                .filter_map(|(key, value)| Some((key, value?)))
                .collect(),
        }]
    }

    /// `Notebook · Python 3 · 42 cells · 1.8 MiB`.
    fn status(&self) -> Vec<String> {
        let mut status = vec!["Notebook".to_owned()];
        match &self.shown {
            Ok(shown) => {
                let kernel = shown.kernel.as_ref().or(shown.language.as_ref());
                // Python's says which program runs it: `Python 3 (ipykernel)`.
                status.extend(kernel.map(|name| name.trim_end_matches(" (ipykernel)").to_owned()));
                status.push(t!("preview-notebook-cell-count", count = shown.count));
            }
            Err(error) => status.push(error.to_string()),
        }
        status.push(format_size(self.size));
        if let Ok(shown) = &self.shown {
            if shown.cells < shown.count {
                status.push(t!("preview-notebook-cells-shown", count = shown.cells));
            }
            if shown.left_out > 0 {
                status.push(t!("preview-notebook-left-out", count = shown.left_out));
            }
        }
        status
    }

    /// The Rendered toggle where there is a document, and while the source
    /// is shown its own controls.
    fn controls(&self) -> Vec<PreviewControl> {
        let mut controls = Vec::new();
        if self.shown.is_ok() {
            controls.push(PreviewControl::Toggle {
                id: RENDERED,
                icon: Icon::Rendered,
                label: ext::i18n::label(t!("preview-notebook-rendered")),
                on: self.rendered,
            });
        }
        if self.shown.is_err() || !self.rendered {
            controls.extend(self.source.controls());
        }
        controls
    }

    fn set_control(&mut self, id: ControlId, value: ControlValue) -> Result<(), Error> {
        match (id, value) {
            (RENDERED, ControlValue::Bool(on)) if self.shown.is_ok() => {
                self.rendered = on;
                Ok(())
            }
            (RENDERED, _) => Err(Error::Unsupported("the Rendered toggle takes on or off")),
            (id, value) => self.source.set_control(id, value),
        }
    }
}

#[cfg(test)]
mod tests;
