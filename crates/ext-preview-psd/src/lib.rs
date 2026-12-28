//! Photoshop files, PSD and PSB, as the merged picture that Photoshop keeps
//! in them (SPEC.md, *Preview support*).
//!
//! The layers are not put together: Photoshop stores the finished picture
//! beside them, and that is what shows, shrunk to the pane or at its own
//! size. A file that was saved without it (without *Maximize Compatibility*)
//! says so, and so does one whose picture cannot be read; both show the
//! small thumbnail of the file where there is one. *File info* has what the
//! file says about itself, and the names of the layers a section of their
//! own.
//!
//! The picture is read by a reader of this crate, row by row and shrunk on
//! the way; the pixels of the layers, most of a large file, are passed over.
//! A file on this machine is read where it lies, any other has to fit into
//! memory ([`MAX_BYTES`]).
//!
//! What is not as in Photoshop is said in the footer: CMYK is converted
//! simply, a duotone is shown in greys, and spot colours are left out. The
//! colour profile of a file is not applied, as in the image previewer; where
//! the colours would look different with it, the footer says that too.
//!
//! This crate is a plugin: it builds as a `cdylib` the host loads from
//! `plugins/preview-psd/` through the entry point [`ext::plugin!`] declares,
//! and as an `rlib` for the binary's opt-in `preview-psd` feature and the
//! tests.

// `deny`, not `forbid`: the entry point's export carries its own
// allowance (QUESTIONS.md 82).
#![deny(unsafe_code)]

mod error;
mod file;
pub mod fixtures;
mod layers;
mod picture;
mod profile;
mod source;

use std::panic::AssertUnwindSafe;
use std::path::PathBuf;
use std::sync::Arc;

use ext::i18n::{number, number_at_most};
use ext::{
    API_VERSION, Block, Capabilities, Content, ControlId, ControlValue, Document, Extension, Frame,
    Icon, Image, InfoSection, Inline, Manifest, Platforms, Points, PreviewControl, PreviewDoc,
    Previewer, Provider, Registry, RenderRequest, Style, Text, TextBlock, TextLayer, Version,
    async_trait, t,
};
use types::{CancelToken, Entry, EntryKind, Error, ExtId, Location};

pub use error::PsdError;
use file::Psd;
pub use file::{Header, Mode};
pub use layers::Layer;
use source::Source;

/// The extension id.
pub const ID: ExtId = ExtId("preview-psd");

/// A file that is not on this machine's disk is held in memory, up to this
/// size.
pub const MAX_BYTES: usize = 512 * 1024 * 1024;

/// The layers and groups *File info* lists.
const MAX_LISTED: usize = 500;

/// The file name extensions the previewer claims.
const PREVIEWS: &[&str] = &["psd", "psb"];

/// The extension: registers [`PsdPreviewer`].
#[derive(Debug)]
pub struct PsdPreview {
    manifest: Manifest,
}

impl Default for PsdPreview {
    fn default() -> Self {
        Self::new()
    }
}

impl PsdPreview {
    /// The extension with its manifest.
    #[must_use]
    pub fn new() -> Self {
        Self {
            manifest: Manifest {
                id: ID,
                name: "Photoshop preview",
                description: "Previews Photoshop files, PSD and PSB: the merged picture and the names of the layers.",
                icon: "IMAGE",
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

impl Extension for PsdPreview {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn register(&self, reg: &mut Registry) -> Result<(), Error> {
        reg.translations(&[
            ("en", include_str!("../locales/en.ftl")),
            ("de", include_str!("../locales/de.ftl")),
        ]);
        reg.previewer(Arc::new(PsdPreviewer));
        Ok(())
    }
}

#[cfg(not(feature = "boundary"))]
ext::plugin!(|| Arc::new(PsdPreview::new()) as Arc<dyn Extension>);
#[cfg(feature = "boundary")]
plugin_sdk::plugin!(
    || Arc::new(PsdPreview::new()) as Arc<dyn Extension>,
    protocol_min = 2
);

/// Previews Photoshop files.
#[derive(Debug, Default)]
pub struct PsdPreviewer;

#[async_trait]
impl Previewer for PsdPreviewer {
    fn id(&self) -> ExtId {
        ID
    }

    /// By content; asked by the name alone, there is none.
    fn score(&self, entry: &Entry, sniff: &[u8]) -> u8 {
        let named = || {
            entry.name.rsplit_once('.').is_some_and(|(_, ext)| {
                PREVIEWS.iter().any(|known| ext.eq_ignore_ascii_case(known))
            })
        };
        if entry.kind == EntryKind::File
            && (file::is_photoshop(sniff) || sniff.is_empty() && named())
        {
            200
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
        let doc = if let Some(path) = provider.local_path(loc) {
            ext::blocking(move || PsdDoc::open(path, cancel)).await?
        } else {
            // One that is known to be too large is not even read.
            let size = provider.stat(loc).await?.size;
            if size.is_some_and(|size| size > MAX_BYTES as u64) {
                return guarded(|| Err(PsdError::TooLargeToHold));
            }
            let bytes = ext::read_bytes(&*provider, loc, Some(MAX_BYTES + 1), &cancel).await?;
            if bytes.len() > MAX_BYTES {
                return guarded(|| Err(PsdError::TooLargeToHold));
            }
            ext::blocking(move || PsdDoc::from_bytes(bytes, cancel)).await?
        };
        tracing::debug!(
            path = %loc.path.to_string_lossy(),
            header = ?doc.psd.header,
            layers = doc.psd.layers.list.len(),
            problem = doc.psd.picture.as_ref().err().map(tracing::field::display),
            "psd: opened"
        );
        Ok(Box::new(doc))
    }
}

/// An opened Photoshop file.
pub struct PsdDoc {
    source: Source,
    psd: Psd,
    /// Shown where there is no picture: why, and the thumbnail.
    instead: Option<Arc<Document>>,
    cancel: CancelToken,
}

impl std::fmt::Debug for PsdDoc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PsdDoc")
            .field("header", &self.psd.header)
            .field("layers", &self.psd.layers.list.len())
            .field("picture", &self.psd.picture.is_ok())
            .finish_non_exhaustive()
    }
}

impl PsdDoc {
    /// Opens the file at `path`. Reads, so it belongs on a worker thread;
    /// the pixels wait for the first `render`. `cancel` stops that too.
    ///
    /// # Errors
    ///
    /// `Error::Cancelled` once `cancel` fires, and otherwise a [`PsdError`]
    /// in an `Error::Extension` for a file that is none of Photoshop's. One
    /// that has no picture to show opens and says why.
    pub fn open(path: PathBuf, cancel: CancelToken) -> Result<Self, Error> {
        guarded(|| Self::read(Source::disk(path)?, cancel))
    }

    /// Opens the file with these bytes.
    ///
    /// # Errors
    ///
    /// Fails like [`open`](Self::open).
    pub fn from_bytes(bytes: Vec<u8>, cancel: CancelToken) -> Result<Self, Error> {
        guarded(|| Self::read(Source::Memory(bytes.into()), cancel))
    }

    fn read(source: Source, cancel: CancelToken) -> Result<Self, PsdError> {
        let psd = Psd::read(&mut source.open(&cancel)?)?;
        let instead = psd.picture.as_ref().err().map(|why| {
            let line = |text| {
                Block::Paragraph(vec![Inline::Text {
                    text,
                    style: Style::empty(),
                }])
            };
            let mut blocks = vec![line(why.to_string())];
            if let Some(small) = &psd.resources.thumbnail
                && small.decode().is_some()
            {
                blocks.push(line(t!("preview-psd-thumbnail-instead")));
                blocks.push(Block::Image(Image {
                    alt: t!("preview-psd-thumbnail"),
                    source: String::new(),
                    data: Some(Arc::clone(&small.jpeg).into()),
                }));
            }
            Arc::new(Document { blocks })
        });
        Ok(Self {
            source,
            psd,
            instead,
            cancel,
        })
    }

    /// What the file says of its picture.
    #[must_use]
    pub fn header(&self) -> &Header {
        &self.psd.header
    }

    /// The layers and groups, the topmost first.
    #[must_use]
    pub fn layers(&self) -> &[Layer] {
        &self.psd.layers.list
    }

    fn format(&self) -> &'static str {
        if self.psd.header.large { "PSB" } else { "PSD" }
    }

    fn dimensions(&self) -> String {
        format!("{} × {}", self.psd.header.width, self.psd.header.height)
    }

    /// The picture shrunk to fit the request.
    fn picture(&self, req: RenderRequest) -> Result<Frame, Error> {
        guarded(|| {
            let Ok(picture) = &self.psd.picture else {
                return Err(PsdError::NoPicture);
            };
            let mut input = self.source.open(&self.cancel)?;
            let picture = picture.render(&mut input, req.width, req.height)?;
            Ok(Frame::Rgba {
                width: picture.width,
                height: picture.height,
                data: picture.rgba.into(),
            })
        })
    }

    /// What of the picture is not as in Photoshop.
    fn notes(&self) -> Vec<String> {
        if self.psd.picture.is_err() {
            return Vec::new();
        }
        let mut notes = Vec::new();
        match self.psd.header.mode {
            Mode::Cmyk => notes.push(t!("preview-psd-simple-colours")),
            Mode::Duotone => notes.push(t!("preview-psd-in-greys")),
            _ => {}
        }
        if self.psd.resources.spots {
            notes.push(t!("preview-psd-no-spots"));
        }
        if self.psd.resources.profile {
            notes.push(t!("preview-psd-no-profile"));
        }
        if self.psd.resources.unmerged.is_some() {
            notes.push(t!("preview-psd-maybe-blank"));
        }
        if self.psd.resources.damaged {
            notes.push(t!("preview-psd-partly-damaged"));
        }
        notes
    }
}

/// Runs a reader over a file from anywhere: should it panic on one, the file
/// is as unreadable as a damaged one, and the plugin stays.
fn guarded<T>(work: impl FnOnce() -> Result<T, PsdError>) -> Result<T, Error> {
    std::panic::catch_unwind(AssertUnwindSafe(work))
        .unwrap_or(Err(PsdError::Damaged))
        .map_err(|error| match error {
            PsdError::Cancelled => Error::Cancelled,
            PsdError::Io(error) => Error::from_io(error),
            other => Error::Extension {
                ext: ID,
                source: other.into(),
            },
        })
}

/// A byte count as `n B`, `n.n KiB`, `n.n MiB` or `n.nn GiB`.
fn format_size(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    // Sizes shown to one decimal; the precision loss is immaterial.
    #[allow(clippy::cast_precision_loss)]
    let value = bytes as f64;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if value < KIB * KIB {
        format!("{} KiB", number(value / KIB, 1))
    } else if value < KIB * KIB * KIB {
        format!("{} MiB", number(value / (KIB * KIB), 1))
    } else {
        format!("{} GiB", number(value / (KIB * KIB * KIB), 2))
    }
}

/// `300 ppi`, `118.11 ppi`, and `300 × 72 ppi` where the two differ.
fn format_resolution((across, down): (f64, f64)) -> String {
    let (across, down) = (number_at_most(across, 2), number_at_most(down, 2));
    if across == down {
        format!("{across} ppi")
    } else {
        format!("{across} × {down} ppi")
    }
}

impl PreviewDoc for PsdDoc {
    fn pages(&self) -> Option<usize> {
        None
    }

    fn render(&mut self, page: usize, req: RenderRequest) -> Result<Frame, Error> {
        if page != 0 {
            return Err(Error::NotFound);
        }
        match &self.instead {
            Some(document) => Ok(Frame::Text(TextBlock {
                text: document.text(),
                language: None,
                spans: Vec::new(),
            })),
            None => self.picture(req),
        }
    }

    /// The thumbnail in the file where it is large enough or the only
    /// picture there is, so a folder of large files is not read whole. It
    /// has no transparency.
    fn thumbnail(&mut self, req: RenderRequest) -> Result<Frame, Error> {
        let transparent = matches!(&self.psd.picture, Ok(picture) if picture.transparent());
        let small = self.psd.resources.thumbnail.as_ref();
        if let Some(small) = small
            .filter(|_| !transparent)
            .and_then(file::Thumbnail::decode)
        {
            let (width, height) = (req.width.max(1), req.height.max(1));
            if small.width() > width || small.height() > height {
                let small = image::DynamicImage::from(small).thumbnail(width, height);
                return Ok(frame(small.into_rgba8()));
            }
            let covers = small.width() == width
                || small.height() == height
                || small.width() >= self.psd.header.width;
            if covers || self.instead.is_some() {
                return Ok(frame(small));
            }
        }
        self.picture(req)
    }

    fn text_layer(&self) -> Option<&TextLayer> {
        None
    }

    fn content(&self) -> Option<Content> {
        self.instead.clone().map(Content::Document)
    }

    /// *File info*, and the layers where there are any.
    fn sections(&self) -> Vec<InfoSection> {
        let header = &self.psd.header;
        let mut rows = vec![
            (t!("preview-psd-format"), self.format().to_owned()),
            (t!("preview-psd-dimensions"), self.dimensions()),
            (t!("preview-psd-colour-mode"), t!(header.mode.key())),
            (
                t!("preview-psd-depth"),
                t!("preview-psd-bits", bits = header.bits),
            ),
        ];
        if let Some(resolution) = self.psd.resources.resolution {
            rows.push((t!("preview-psd-resolution"), format_resolution(resolution)));
        }
        rows.push((t!("preview-psd-size"), format_size(self.source.len())));
        let mut sections = vec![InfoSection {
            id: "file",
            title: Text("preview-psd-file-info"),
            icon: Icon::Info,
            rows,
        }];

        let layers = &self.psd.layers;
        let mut rows: Vec<_> = layers
            .list
            .iter()
            .take(MAX_LISTED)
            .map(|layer| {
                let kind = if layer.group {
                    t!("preview-psd-group")
                } else {
                    t!("preview-psd-layer")
                };
                (kind, layer.name.clone())
            })
            .collect();
        let more = layers.list.len() - rows.len();
        if more > 0 {
            rows.push((
                t!("preview-psd-more"),
                t!("preview-psd-more-count", count = more),
            ));
        }
        if layers.damaged {
            rows.push((t!("preview-psd-more"), t!("preview-psd-unread")));
        }
        if !rows.is_empty() {
            sections.push(InfoSection {
                id: "layers",
                title: Text("preview-psd-layers"),
                icon: Icon::Tag,
                rows,
            });
        }
        sections
    }

    /// `PSD · 4000 × 3000 · RGB 8-bit · 14 layers · 96.0 MiB`.
    fn status(&self) -> Vec<String> {
        let header = &self.psd.header;
        let mut status = vec![
            self.format().to_owned(),
            self.dimensions(),
            t!(
                "preview-psd-mode",
                mode = t!(header.mode.key()),
                bits = header.bits
            ),
        ];
        let layers = self.psd.layers.count();
        if layers > 0 && !self.psd.layers.damaged {
            status.push(t!("preview-psd-layer-count", count = layers));
        }
        status.push(format_size(self.source.len()));
        status.extend(self.notes());
        status
    }

    fn controls(&self) -> Vec<PreviewControl> {
        Vec::new()
    }

    fn set_control(&mut self, _id: ControlId, _value: ControlValue) -> Result<(), Error> {
        Err(Error::Unsupported("no such control"))
    }
}

fn frame(picture: image::RgbaImage) -> Frame {
    Frame::Rgba {
        width: picture.width(),
        height: picture.height(),
        data: picture.into_raw().into(),
    }
}

#[cfg(test)]
mod tests;
