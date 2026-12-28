//! Camera RAW photos: CR2, CR3, NEF, ARW and DNG, through the JPEG picture
//! the camera put in the file (SPEC.md, *Preview support*).
//!
//! Nothing is developed. The headers of the file say where its embedded
//! JPEGs lie, how the photo is turned, how large it is, and what the camera
//! was set to: `tiff` reads them for the formats built on TIFF, `cr3`
//! for the one built like an MP4. The pane shows the largest JPEG, a
//! thumbnail the smallest that is large enough, turned as the RAW file
//! says; what the JPEG says of itself is left aside, so a photo is not
//! turned twice. The footer names both sizes. Where a file has no JPEG but a
//! small picture without compression, that one shows.
//!
//! A RAW file has 25 to 100 MB and may lie on another machine, so only the
//! headers are read when it is opened, and then the one JPEG that is shown.
//! Files from anywhere are looked at by selecting them: how much is read,
//! how many directories are followed and how large a picture may be is
//! bounded, and nothing outside the file is touched.
//!
//! This crate is a plugin: it builds as a `cdylib` the host loads from
//! `plugins/preview-raw/` through the entry point [`ext::plugin!`] declares,
//! and as an `rlib` for the binary's opt-in `preview-raw` feature and the
//! tests.

// `deny`, not `forbid`: the entry point's export carries its own
// allowance (QUESTIONS.md 82).
#![deny(unsafe_code)]

mod cr3;
mod error;
#[path = "../../ext-preview-image/src/exif_words.rs"]
mod exif_words;
pub mod fixtures;
mod found;
mod jpeg;
mod photo;
mod source;
mod tiff;

use std::panic::AssertUnwindSafe;
use std::sync::Arc;

use ext::i18n::number;
use ext::{
    API_VERSION, Capabilities, ControlId, ControlValue, Extension, Frame, Icon, InfoSection,
    Manifest, Platforms, Points, PreviewControl, PreviewDoc, Previewer, Provider, Registry,
    RenderRequest, Text, TextLayer, Version, async_trait, t,
};
use image::RgbaImage;
use types::{CancelToken, Entry, EntryKind, Error, ExtId, Location};

pub use error::RawError;
use found::Found;
use photo::Rows;
use source::Source;

/// The extension id.
pub const ID: ExtId = ExtId("preview-raw");

/// The file name extensions the previewer claims.
const PREVIEWS: &[&str] = &["cr2", "cr3", "nef", "arw", "dng"];

/// Their names for the pane, in the same order.
const FORMATS: [&str; 5] = ["CR2", "CR3", "NEF", "ARW", "DNG"];

/// The score for a RAW file: above the 200 the image previewer gives a file
/// with the header of a TIFF.
const SCORE: u8 = 220;

/// The extension: registers [`RawPreviewer`].
#[derive(Debug)]
pub struct RawPreview {
    manifest: Manifest,
}

impl Default for RawPreview {
    fn default() -> Self {
        Self::new()
    }
}

impl RawPreview {
    /// The extension with its manifest.
    #[must_use]
    pub fn new() -> Self {
        Self {
            manifest: Manifest {
                id: ID,
                name: "Camera RAW preview",
                description: "Previews camera RAW photos (CR2, CR3, NEF, ARW, DNG) through the JPEG picture the camera put in them, with their EXIF data.",
                icon: "CAMERA",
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

impl Extension for RawPreview {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn register(&self, reg: &mut Registry) -> Result<(), Error> {
        reg.translations(&[
            ("en", include_str!("../locales/en.ftl")),
            ("de", include_str!("../locales/de.ftl")),
        ]);
        reg.previewer(Arc::new(RawPreviewer));
        Ok(())
    }
}

#[cfg(not(feature = "boundary"))]
ext::plugin!(|| Arc::new(RawPreview::new()) as Arc<dyn Extension>);
#[cfg(feature = "boundary")]
plugin_sdk::plugin!(
    || Arc::new(RawPreview::new()) as Arc<dyn Extension>,
    protocol_min = 2
);

/// The format a file has by its name.
fn format_of(name: &str) -> Option<&'static str> {
    let (_, ext) = name.rsplit_once('.')?;
    let known = FORMATS
        .iter()
        .find(|format| ext.eq_ignore_ascii_case(format));
    known.copied()
}

/// Previews RAW photos.
#[derive(Debug, Default)]
pub struct RawPreviewer;

#[async_trait]
impl Previewer for RawPreviewer {
    fn id(&self) -> ExtId {
        ID
    }

    /// By name and content together: NEF, ARW and DNG start like any TIFF,
    /// and a TIFF is the image previewer's.
    fn score(&self, entry: &Entry, sniff: &[u8]) -> u8 {
        if entry.kind != EntryKind::File {
            return 0;
        }
        let fits = match format_of(&entry.name) {
            None => false,
            // Asked by the name alone, there is no content.
            Some(_) if sniff.is_empty() => true,
            Some("CR3") => cr3::is_cr3(sniff),
            Some("CR2") => tiff::is_tiff(sniff) && sniff.get(8..10) == Some(b"CR"),
            Some(_) => tiff::is_tiff(sniff),
        };
        if fits { SCORE } else { 0 }
    }

    async fn open(
        &self,
        loc: &Location,
        provider: Arc<dyn Provider>,
        cancel: CancelToken,
    ) -> Result<Box<dyn PreviewDoc>, Error> {
        let name = loc.path.file_name().map_or_default(String::from_utf8_lossy);
        let source = Source::new(provider, loc.clone(), cancel).await?;
        let format = format_of(source.name())
            .or_else(|| format_of(&name))
            .unwrap_or("RAW");
        let doc = ext::blocking(move || RawDoc::open(source, format)).await?;
        tracing::debug!(
            path = %loc.path.to_string_lossy(),
            pictures = doc.found.pictures.len(),
            "raw: opened"
        );
        Ok(Box::new(doc))
    }
}

/// An opened RAW photo.
pub struct RawDoc {
    source: Source,
    format: &'static str,
    found: Found,
    rows: Rows,
    /// The stored picture that was read last, by its place among them.
    jpeg: Option<(usize, Arc<[u8]>)>,
    /// What was decoded last, as it is stored.
    decoded: Option<Decoded>,
}

/// A decoded picture, at its own size or a smaller one.
struct Decoded {
    index: usize,
    image: RgbaImage,
    full: bool,
}

impl std::fmt::Debug for RawDoc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RawDoc")
            .field("format", &self.format)
            .field("found", &self.found)
            .finish_non_exhaustive()
    }
}

impl RawDoc {
    /// Reads the headers of the file.
    fn open(mut source: Source, format: &'static str) -> Result<Self, Error> {
        guarded(RawError::Damaged(format), || {
            // The content says how it is built; the name is only shown.
            let found = if source.header(0, 12)?.is_some_and(|head| cr3::is_cr3(&head)) {
                cr3::read(&mut source)?
            } else {
                tiff::read(&mut source)?
            };
            let found = found.ok_or(RawError::Damaged(format))?;
            source.rest();
            if found.get(0).is_none() {
                return Err(match found.too_large {
                    Some(size) => RawError::TooLarge { format, size },
                    None if found.broken => RawError::Damaged(format),
                    None => RawError::NoPicture(format),
                });
            }
            Ok(Self {
                source,
                format,
                rows: found.photo.rows(),
                found,
                jpeg: None,
                decoded: None,
            })
        })
    }

    /// A size as it is shown, after the turn.
    fn turned(&self, (width, height): (u32, u32)) -> (u32, u32) {
        if self.found.photo.orientation() >= 5 {
            (height, width)
        } else {
            (width, height)
        }
    }

    /// The size of the largest embedded picture, the one shown.
    fn shown(&self) -> Option<(u32, u32)> {
        let largest = self.found.get(0)?;
        Some(self.turned(largest.size))
    }

    /// One of the embedded pictures, fitted and turned.
    fn frame(&mut self, index: usize, req: RenderRequest) -> Result<Frame, Error> {
        let format = self.format;
        guarded(RawError::DamagedPicture(format), || {
            let picture = self.found.get(index).ok_or(RawError::NoPicture(format))?;
            let want = self.turned((req.width.max(1), req.height.max(1)));
            let enough = |decoded: &Decoded| {
                let (width, height) = decoded.image.dimensions();
                decoded.index == index && (decoded.full || width >= want.0 && height >= want.1)
            };
            if !self.decoded.as_ref().is_some_and(enough) {
                let bytes = match &self.jpeg {
                    Some((known, bytes)) if *known == index => Arc::clone(bytes),
                    _ => {
                        let len = usize::try_from(picture.len).unwrap_or(usize::MAX);
                        let bytes: Arc<[u8]> = self.source.read(picture.at, len)?.into();
                        self.source.rest();
                        if bytes.len() < len {
                            return Err(RawError::Damaged(format));
                        }
                        self.jpeg = Some((index, Arc::clone(&bytes)));
                        bytes
                    }
                };
                self.decoded = None;
                let decoded = if self.found.pictures.is_empty() {
                    jpeg::plain(&bytes, picture.size).map(|image| (image, true))
                } else {
                    jpeg::decode(&bytes, want, self.source.cancel())
                };
                if self.source.cancel().is_cancelled() {
                    return Err(Error::Cancelled.into());
                }
                let (image, full) = decoded.ok_or(RawError::DamagedPicture(format))?;
                self.decoded = Some(Decoded { index, image, full });
            }
            let decoded = self
                .decoded
                .as_ref()
                .ok_or(RawError::DamagedPicture(format))?;
            let image = jpeg::fit(&decoded.image, want);
            let image = jpeg::turn(image, self.found.photo.orientation());
            Ok(Frame::Rgba {
                width: image.width(),
                height: image.height(),
                data: image.into_raw().into(),
            })
        })
    }
}

/// Runs a reader over a file from anywhere: should it panic on one, the file
/// is as unreadable as a damaged one, which `error` says, and the plugin
/// stays.
fn guarded<T>(error: RawError, work: impl FnOnce() -> Result<T, RawError>) -> Result<T, Error> {
    std::panic::catch_unwind(AssertUnwindSafe(work))
        .unwrap_or(Err(error))
        .map_err(|error| match error {
            RawError::Read(error) => error,
            other => Error::Extension {
                ext: ID,
                source: other.into(),
            },
        })
}

/// A size in pixels: `6048 × 4024`.
fn sides((width, height): (u32, u32)) -> String {
    format!("{width} × {height}")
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

impl PreviewDoc for RawDoc {
    fn pages(&self) -> Option<usize> {
        None
    }

    fn render(&mut self, page: usize, req: RenderRequest) -> Result<Frame, Error> {
        if page != 0 {
            return Err(Error::NotFound);
        }
        self.frame(0, req)
    }

    fn thumbnail(&mut self, req: RenderRequest) -> Result<Frame, Error> {
        let index = self.found.thumbnail(req.width.min(req.height));
        self.frame(index, req)
    }

    fn text_layer(&self) -> Option<&TextLayer> {
        None
    }

    fn sections(&self) -> Vec<InfoSection> {
        let size = Some(self.source.size()).filter(|size| *size != u64::MAX);
        let rows = [
            ("preview-raw-format", Some(self.format.to_owned())),
            (
                "preview-raw-dimensions",
                self.found.size().map(|size| sides(self.turned(size))),
            ),
            ("preview-raw-picture", self.shown().map(sides)),
            ("preview-raw-size", size.map(format_size)),
        ];
        let rows = rows
            .into_iter()
            .filter_map(|(label, value)| Some((label, value?)))
            .chain(self.rows.info.iter().cloned())
            .map(|(label, value)| (t!(label), value))
            .collect();
        let mut sections = vec![InfoSection {
            id: "file",
            title: Text("preview-raw-file-info"),
            icon: Icon::Info,
            rows,
        }];
        if !self.rows.exif.is_empty() {
            sections.push(InfoSection {
                id: "exif",
                title: Text("preview-raw-exif"),
                icon: Icon::Camera,
                rows: self.rows.exif.clone(),
            });
        }
        sections
    }

    /// `NEF · 6048 × 4024 · preview 1620 × 1080`.
    fn status(&self) -> Vec<String> {
        let mut status = vec![self.format.to_owned()];
        status.extend(self.found.size().map(|size| sides(self.turned(size))));
        let shown = self.shown().map(sides);
        status.extend(shown.map(|size| t!("preview-raw-embedded", size = size)));
        status
    }

    fn controls(&self) -> Vec<PreviewControl> {
        Vec::new()
    }

    fn set_control(&mut self, _id: ControlId, _value: ControlValue) -> Result<(), Error> {
        Err(Error::Unsupported("no such control"))
    }
}

#[cfg(test)]
mod tests;
