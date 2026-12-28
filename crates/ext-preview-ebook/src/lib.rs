//! E-books: EPUB, version 2 and 3, as a book instead of as the zip file it
//! is (SPEC.md, *Preview support*).
//!
//! A book opens on its title, author and cover. The pane's switcher, a
//! [`PreviewControl::Choice`], has that first and then the chapters in
//! reading order, by the names of the table of contents, or by those of
//! their files where that has none. A chapter is the [`Document`] an HTML
//! file is ([`ext_preview_markup::html`]), with the pictures the book holds;
//! the book's fonts and styles are left out.
//!
//! Files from anywhere are looked at by selecting them. Nothing outside the
//! book is read, on the disk or on the web, no script runs, and what each
//! part may unpack to is bounded. A chapter shows its first
//! [`ext_preview_markup::WINDOW`] bytes, as an HTML file does.
//!
//! A book with copy protection has its text encrypted: it shows its cover
//! and facts where they are not, and says so.
//!
//! The document has no text layer, since the file has no text of its own to
//! show; the pane's *Copy* puts the text of the shown chapter on the
//! clipboard.
//!
//! This crate is a plugin: it builds as a `cdylib` the host loads from
//! `plugins/preview-ebook/` through the entry point [`ext::plugin!`]
//! declares, and as an `rlib` for the binary's opt-in `preview-ebook`
//! feature and the tests.

// `deny`, not `forbid`: the entry point's export carries its own
// allowance (QUESTIONS.md 82).
#![deny(unsafe_code)]

mod book;
mod chapters;
mod error;
mod package;
mod xml;

use std::panic::AssertUnwindSafe;
use std::sync::Arc;

use ext::i18n::number;
use ext::{
    API_VERSION, Capabilities, Content, ControlId, ControlValue, Document, Extension, Frame, Icon,
    InfoSection, Manifest, Platforms, Points, PreviewControl, PreviewDoc, Previewer, Provider,
    Registry, RenderRequest, Text, TextBlock, TextLayer, Version, async_trait, t,
};
use types::{CancelToken, Entry, EntryKind, Error, ExtId, Location};

use book::{Book, Page};
pub use error::BookError;
pub use package::Facts;

/// The extension id.
pub const ID: ExtId = ExtId("preview-ebook");

/// The control that picks the chapter.
pub const CHAPTER: ControlId = ControlId("ebook.chapter");

/// Files above this are not opened: a book is held in memory as it is.
pub const MAX_BYTES: usize = 256 * 1024 * 1024;

/// What the `mimetype` entry of an EPUB holds.
const MIME: &[u8] = b"application/epub+zip";

/// The file name extensions the previewer claims.
const PREVIEWS: &[&str] = &["epub"];

/// The score for a book: above the archive previewer's 150 for a zip.
const SCORE: u8 = 200;

/// The extension: registers [`EbookPreviewer`].
#[derive(Debug)]
pub struct EbookPreview {
    manifest: Manifest,
}

impl Default for EbookPreview {
    fn default() -> Self {
        Self::new()
    }
}

impl EbookPreview {
    /// The extension with its manifest.
    #[must_use]
    pub fn new() -> Self {
        Self {
            manifest: Manifest {
                id: ID,
                name: "E-book preview",
                description: "Previews EPUB books: the cover, the facts and the chapters, one at a time.",
                icon: "BOOK",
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

impl Extension for EbookPreview {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn register(&self, reg: &mut Registry) -> Result<(), Error> {
        reg.translations(&[
            ("en", include_str!("../locales/en.ftl")),
            ("de", include_str!("../locales/de.ftl")),
        ]);
        reg.previewer(Arc::new(EbookPreviewer));
        Ok(())
    }
}

#[cfg(not(feature = "boundary"))]
ext::plugin!(|| Arc::new(EbookPreview::new()) as Arc<dyn Extension>);
#[cfg(feature = "boundary")]
plugin_sdk::plugin!(
    || Arc::new(EbookPreview::new()) as Arc<dyn Extension>,
    protocol_min = 2
);

/// Whether a file that starts with `bytes` is a zip, and whether that says
/// it is an EPUB: its first entry is `mimetype`, unpacked.
fn is_zip(bytes: &[u8]) -> (bool, bool) {
    let zip = bytes.starts_with(b"PK\x03\x04");
    let epub = zip
        && bytes.get(30..38) == Some(b"mimetype")
        && bytes[38..bytes.len().min(140)]
            .windows(MIME.len())
            .any(|part| part == MIME);
    (zip, epub)
}

/// Previews books.
#[derive(Debug, Default)]
pub struct EbookPreviewer;

#[async_trait]
impl Previewer for EbookPreviewer {
    fn id(&self) -> ExtId {
        ID
    }

    /// By content: an EPUB says what it is in its first entry. One that was
    /// unpacked and packed again may not, so there the name counts for a
    /// zip.
    fn score(&self, entry: &Entry, sniff: &[u8]) -> u8 {
        if entry.kind != EntryKind::File {
            return 0;
        }
        let named = entry
            .name
            .rsplit_once('.')
            .is_some_and(|(_, ext)| PREVIEWS.iter().any(|known| ext.eq_ignore_ascii_case(known)));
        let (zip, epub) = is_zip(sniff);
        // Asked by the name alone, there is no content.
        if epub || named && (zip || sniff.is_empty()) {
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
        let bytes = ext::read_bytes(&*provider, loc, Some(MAX_BYTES + 1), &cancel).await?;
        if bytes.len() > MAX_BYTES {
            return Err(Error::Unsupported(ext::i18n::label(t!(
                "preview-ebook-file-too-large"
            ))));
        }
        let name = loc.path.file_name().map_or_default(|name| {
            let name = String::from_utf8_lossy(name).into_owned();
            name.rsplit_once('.')
                .map_or(name.clone(), |(stem, _)| stem.to_owned())
        });
        let doc = ext::blocking(move || EbookDoc::open(bytes, &name, &cancel)).await?;
        tracing::debug!(
            path = %loc.path.to_string_lossy(),
            chapters = doc.book.chapters.len(),
            protected = doc.book.protected,
            "ebook: opened"
        );
        Ok(Box::new(doc))
    }
}

/// An opened book and the part of it that is shown.
pub struct EbookDoc {
    book: Book,
    /// The cover and the chapters, as the switcher lists them.
    names: Arc<[String]>,
    current: usize,
    /// What the first view names the book where it does not name itself.
    file_name: String,
    document: Arc<Document>,
    /// Whether the chapter goes on after what is shown.
    cut: bool,
    /// How many of its pictures are more than a preview holds.
    left_out: usize,
    file_size: usize,
}

impl std::fmt::Debug for EbookDoc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EbookDoc")
            .field("facts", &self.book.facts)
            .field("parts", &self.names.len())
            .field("current", &self.current)
            .field("blocks", &self.document.blocks.len())
            .finish_non_exhaustive()
    }
}

impl EbookDoc {
    /// Opens the book in `bytes` on its cover; `name` is what it is called
    /// where it has no title. Unpacks and decodes, so it belongs on a worker
    /// thread.
    ///
    /// # Errors
    ///
    /// `Error::Cancelled` once `cancel` fires, and otherwise a
    /// [`BookError`] in an `Error::Extension`.
    pub fn open(bytes: Vec<u8>, name: &str, cancel: &CancelToken) -> Result<Self, Error> {
        let file_size = bytes.len();
        let book = guarded(|| Book::open(bytes, cancel))?;
        let Page {
            document,
            cut,
            left_out,
        } = book.front(name);
        let names = std::iter::once(t!("preview-ebook-cover"))
            .chain(book.chapters.iter().map(|chapter| chapter.name.clone()))
            .collect();
        Ok(Self {
            book,
            names,
            current: 0,
            file_name: name.to_owned(),
            document: Arc::new(document),
            cut,
            left_out,
            file_size,
        })
    }

    /// What the book says about itself.
    #[must_use]
    pub fn facts(&self) -> &Facts {
        &self.book.facts
    }

    /// The names of the parts: the cover, then the chapters.
    #[must_use]
    pub fn names(&self) -> &[String] {
        &self.names
    }

    /// The part shown.
    #[must_use]
    pub fn document(&self) -> &Arc<Document> {
        &self.document
    }

    /// `1 chapter`, `24 chapters`; `None` where none can be read.
    fn chapters(&self) -> Option<String> {
        let count = self.book.chapters.len();
        (count > 0).then(|| t!("preview-ebook-chapters", count = count))
    }

    fn format(&self) -> String {
        match &self.book.facts.version {
            Some(version) => format!("EPUB {version}"),
            None => "EPUB".to_owned(),
        }
    }
}

/// Runs a reader over a file from anywhere: should it panic on one, the file
/// is as unreadable as a damaged one, and the plugin stays.
fn guarded<T>(work: impl FnOnce() -> Result<T, BookError>) -> Result<T, Error> {
    std::panic::catch_unwind(AssertUnwindSafe(work))
        .unwrap_or_else(|_| Err(BookError::damaged(t!("preview-ebook-reason-unread"))))
        .map_err(|error| match error {
            BookError::Cancelled => Error::Cancelled,
            other => Error::Extension {
                ext: ID,
                source: other.into(),
            },
        })
}

/// A byte count as `n B`, `n.n KiB` or `n.n MiB`.
fn format_size(bytes: usize) -> String {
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

impl PreviewDoc for EbookDoc {
    fn pages(&self) -> Option<usize> {
        None
    }

    fn render(&mut self, page: usize, _req: RenderRequest) -> Result<Frame, Error> {
        if page != 0 {
            return Err(Error::NotFound);
        }
        Ok(Frame::Text(TextBlock {
            text: self.document.text(),
            language: None,
            spans: Vec::new(),
        }))
    }

    /// The cover.
    fn thumbnail(&mut self, req: RenderRequest) -> Result<Frame, Error> {
        let cover = self
            .book
            .cover
            .as_deref()
            .ok_or(Error::Unsupported("the book has no cover"))?;
        guarded(|| {
            let picture = book::picture(cover)
                .ok_or_else(|| BookError::damaged(t!("preview-ebook-reason-no-cover")))?
                .decode()
                .map_err(BookError::damaged)?;
            let (width, height) = (req.width.max(1), req.height.max(1));
            let picture = if picture.width() > width || picture.height() > height {
                picture.thumbnail(width, height)
            } else {
                picture
            };
            Ok(Frame::Rgba {
                width: picture.width(),
                height: picture.height(),
                data: picture.into_rgba8().into_raw().into(),
            })
        })
    }

    fn text_layer(&self) -> Option<&TextLayer> {
        None
    }

    fn content(&self) -> Option<Content> {
        Some(Content::Document(Arc::clone(&self.document)))
    }

    /// *File info*: what the book says about itself, as far as it does.
    fn sections(&self) -> Vec<InfoSection> {
        let facts = &self.book.facts;
        let authors = (!facts.authors.is_empty()).then(|| facts.authors.join(", "));
        let author = if facts.authors.len() > 1 {
            t!("preview-ebook-authors")
        } else {
            t!("preview-ebook-author")
        };
        let protection = self.book.protected.then(|| "DRM".to_owned());
        let rows = [
            (t!("preview-ebook-format"), Some(self.format())),
            (t!("preview-ebook-title"), facts.title.clone()),
            (author, authors),
            (t!("preview-ebook-publisher"), facts.publisher.clone()),
            (t!("preview-ebook-published"), facts.date.clone()),
            (t!("preview-ebook-language"), facts.language.clone()),
            (t!("preview-ebook-isbn"), facts.isbn.clone()),
            (t!("preview-ebook-protection"), protection),
            (t!("preview-ebook-size"), Some(format_size(self.file_size))),
        ];
        vec![InfoSection {
            id: "file",
            title: Text("preview-ebook-file-info"),
            icon: Icon::Info,
            rows: rows
                .into_iter()
                .filter_map(|(key, value)| Some((key, value?)))
                .collect(),
        }]
    }

    /// `EPUB 3 · 24 chapters · 1.2 MiB`.
    fn status(&self) -> Vec<String> {
        let mut status = vec![self.format()];
        status.extend(self.chapters());
        if self.book.protected {
            status.push(t!("preview-ebook-locked"));
        }
        status.push(format_size(self.file_size));
        if self.cut {
            status.push(t!("preview-ebook-first", size = "1 MiB"));
        }
        if self.left_out > 0 {
            status.push(t!("preview-ebook-left-out", count = self.left_out));
        }
        status
    }

    /// The parts, where there is more than the cover.
    fn controls(&self) -> Vec<PreviewControl> {
        if self.names.len() < 2 {
            return Vec::new();
        }
        vec![PreviewControl::Choice {
            id: CHAPTER,
            label: Text("preview-ebook-chapter"),
            names: Arc::clone(&self.names),
            current: self.current,
        }]
    }

    fn set_control(&mut self, id: ControlId, value: ControlValue) -> Result<(), Error> {
        let (CHAPTER, ControlValue::Choice { index, cancel }) = (id, value) else {
            return Err(Error::Unsupported("no such control"));
        };
        if index >= self.names.len() {
            return Err(Error::NotFound);
        }
        let page = match index.checked_sub(1) {
            None => self.book.front(&self.file_name),
            Some(chapter) => guarded(|| self.book.chapter(chapter, &cancel))?,
        };
        self.current = index;
        self.document = Arc::new(page.document);
        self.cut = page.cut;
        self.left_out = page.left_out;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
