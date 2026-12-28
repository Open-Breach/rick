//! `ext-preview-heic`: HEIC photos, as iPhones take them, through `libheif`
//! on the user's machine (SPEC.md milestone 6, *Preview support*; issue
//! 399).
//!
//! [`HeicPreviewer`] knows a photo by its container's brand and opens it
//! with the library [`Library`] finds, whose binding is [`sys::heif`]. Rick
//! ships neither the library nor its HEVC decoder; without one of them the
//! document is a [`MissingDoc`], which says which one is missing and how to
//! install it. The library turns and mirrors a photo as the container says,
//! so its EXIF orientation, which says the same once more, is left aside.
//!
//! ```
//! use ext::{Extension, Registry};
//! let mut reg = Registry::new();
//! ext_preview_heic::HeicPreview::new().register(&mut reg).unwrap();
//! assert_eq!(reg.previewers()[0].id(), ext_preview_heic::ID);
//! ```

// `deny`, not `forbid`: the plugin entry's `#[no_mangle]` carries its own
// allowance (QUESTIONS.md 82).
#![deny(unsafe_code)]

mod error;
#[path = "../../ext-preview-image/src/exif_words.rs"]
mod exif_words;
mod library;
mod photo;

use std::sync::{Arc, Mutex, PoisonError};

use ext::i18n::number;
use ext::{
    API_VERSION, Capabilities, Content, ControlId, ControlValue, Extension, Frame, Icon,
    InfoSection, Manifest, MissingLibrary, Platforms, Points, PreviewControl, PreviewDoc,
    Previewer, Provider, Registry, RenderRequest, Text, TextBlock, TextLayer, Version, async_trait,
    t,
};
use image::RgbaImage;
use sys::heif::{Heif, Photo, Pixels, Small};
use types::{CancelToken, Entry, EntryKind, Error, ExtId, Location};

pub use error::PhotoError;
pub use library::{LIBRARY_SETTING, Library, Search, settings_schema};
use photo::Rows;

/// The extension id.
pub const ID: ExtId = ExtId("preview-heic");

/// The file name extensions the previewer claims.
const PREVIEWS: &[&str] = &["heic"];

/// The format as the pane shows it.
const FORMAT: &str = "HEIC";

/// The score for a photo: no other previewer takes one.
const SCORE: u8 = 200;

/// The largest file that is read.
pub const MAX_BYTES: usize = 512 * 1024 * 1024;

/// The extension: registers [`HeicPreviewer`].
#[derive(Debug)]
pub struct HeicPreview {
    manifest: Manifest,
    search: Search,
}

impl Default for HeicPreview {
    fn default() -> Self {
        Self::new()
    }
}

impl HeicPreview {
    /// The extension with its manifest.
    #[must_use]
    pub fn new() -> Self {
        Self::with_search(Search::Everywhere)
    }

    /// The extension, looking for the library by `search` only.
    #[must_use]
    pub fn with_search(search: Search) -> Self {
        Self {
            manifest: Manifest {
                id: ID,
                name: "HEIC preview",
                description: "Previews HEIC photos, as iPhones take them, with their EXIF data. Needs libheif with an HEVC decoder on your machine.",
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
            search,
        }
    }
}

impl Extension for HeicPreview {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn register(&self, reg: &mut Registry) -> Result<(), Error> {
        let settings = reg.settings_store().cloned();
        let config_dir = reg.host().and_then(|host| host.config_dir().ok());
        reg.settings(settings_schema());
        reg.translations(&[
            ("en", include_str!("../locales/en.ftl")),
            ("de", include_str!("../locales/de.ftl")),
        ]);
        let library = Library::new(settings, config_dir).with_search(self.search);
        reg.previewer(Arc::new(HeicPreviewer::new(Arc::new(library))));
        Ok(())
    }
}

#[cfg(not(feature = "boundary"))]
ext::plugin!(|| Arc::new(HeicPreview::new()) as Arc<dyn Extension>);
#[cfg(feature = "boundary")]
plugin_sdk::plugin!(
    || Arc::new(HeicPreview::new()) as Arc<dyn Extension>,
    protocol_min = 2
);

/// Whether the first bytes are those of a photo coded in HEVC, one or
/// several: the brand of its container, or the general one with it among the
/// compatible. An AVIF has the same container, and is not.
#[must_use]
pub fn is_heic(sniff: &[u8]) -> bool {
    let is_brand = |brand: &[u8; 4]| {
        matches!(
            brand,
            b"heic" | b"heix" | b"heim" | b"heis" | b"hevc" | b"hevx"
        )
    };
    let is_general = |brand: &[u8; 4]| brand == b"mif1" || brand == b"msf1";
    let Some(([a, b, c, d, b'f', b't', b'y', b'p'], body)) = sniff.split_first_chunk() else {
        return false;
    };
    let len = usize::try_from(u32::from_be_bytes([*a, *b, *c, *d])).unwrap_or(usize::MAX);
    let body = &body[..body.len().min(len.saturating_sub(8))];
    // The major brand, its version, then the compatible ones.
    let (brands, _) = body.as_chunks::<4>();
    match brands {
        [major, ..] if is_brand(major) => true,
        [major, _, compatible @ ..] if is_general(major) => compatible.iter().any(is_brand),
        _ => false,
    }
}

/// Previews HEIC photos.
#[derive(Debug, Default)]
pub struct HeicPreviewer {
    library: Arc<Library>,
}

impl HeicPreviewer {
    /// A previewer that decodes with `library`.
    #[must_use]
    pub fn new(library: Arc<Library>) -> Self {
        Self { library }
    }
}

#[async_trait]
impl Previewer for HeicPreviewer {
    fn id(&self) -> ExtId {
        ID
    }

    /// By content: a JPEG under the name of a HEIC is the image previewer's.
    fn score(&self, entry: &Entry, sniff: &[u8]) -> u8 {
        let named = || {
            entry
                .name
                .rsplit_once('.')
                .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case(FORMAT))
        };
        // Asked by the name alone, there is no content.
        let fits = is_heic(sniff) || sniff.is_empty() && named();
        if entry.kind == EntryKind::File && fits {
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
        let library = Arc::clone(&self.library);
        let bound = ext::blocking(move || Ok(library.bind())).await?;
        let heif = match bound {
            Ok(heif) => heif,
            Err(missing) => {
                let entry = provider.stat(loc).await?;
                return Ok(Box::new(MissingDoc::new(*missing, entry.name, entry.size)));
            }
        };
        let bytes = ext::read_bytes(&*provider, loc, Some(MAX_BYTES + 1), &cancel).await?;
        if bytes.len() > MAX_BYTES {
            return Err(PhotoError::FileTooLarge.into());
        }
        let doc = ext::blocking(move || HeicDoc::open(&heif, bytes.into(), cancel)).await?;
        tracing::debug!(
            path = %loc.path.to_string_lossy(),
            size = ?doc.size,
            small = doc.small.len(),
            "heic: opened"
        );
        Ok(Box::new(doc))
    }
}

/// An opened photo.
#[derive(Debug)]
pub struct HeicDoc {
    photo: Photo,
    /// The size of the file.
    bytes: usize,
    size: (u32, u32),
    /// The small pictures in the file that show the photo as it is shown.
    small: Vec<Small>,
    rows: Rows,
    cancel: CancelToken,
    /// The photo once it is decoded, at its own size.
    decoded: Option<RgbaImage>,
}

/// Whether a small picture has the shape of the photo. The file turns each of
/// its pictures by itself, and one that was forgotten lies on its side. Two
/// pixels do not count, as the sides are often rounded to even ones.
fn same_shape(photo: (u32, u32), small: (u32, u32)) -> bool {
    let (width, height) = (u64::from(photo.0), u64::from(photo.1));
    let (across, down) = (u64::from(small.0), u64::from(small.1));
    across > 0 && down > 0 && (width * down).abs_diff(height * across) <= 2 * width.max(height)
}

/// The decoded pixels as a picture.
fn picture(pixels: Pixels) -> Result<RgbaImage, PhotoError> {
    let (width, height) = pixels.size;
    RgbaImage::from_raw(width, height, pixels.rgba).ok_or(PhotoError::Damaged)
}

impl HeicDoc {
    /// Reads the headers of a photo.
    fn open(heif: &Arc<Heif>, bytes: Arc<[u8]>, cancel: CancelToken) -> Result<Self, Error> {
        let len = bytes.len();
        let photo = heif.open(bytes).map_err(PhotoError::from)?;
        let size = photo.size();
        if size.0 == 0 || size.1 == 0 {
            return Err(PhotoError::Damaged.into());
        }
        let mut small = photo.small();
        small.retain(|small| same_shape(size, small.size) && small.size.0 < size.0);
        small.sort_by_key(|small| small.size);
        Ok(Self {
            rows: photo.exif().map(photo::rows).unwrap_or_default(),
            photo,
            bytes: len,
            size,
            small,
            cancel,
            decoded: None,
        })
    }

    /// The photo, decoding it on the first call.
    fn full(&mut self) -> Result<&RgbaImage, Error> {
        if self.decoded.is_none() {
            self.wanted()?;
            let pixels = self.photo.decode(None).map_err(PhotoError::from)?;
            self.wanted()?;
            self.decoded = Some(picture(pixels)?);
        }
        self.decoded
            .as_ref()
            .ok_or_else(|| PhotoError::Damaged.into())
    }

    /// That the preview is not cancelled: a decoder that runs cannot be
    /// stopped, one that has not begun need not.
    fn wanted(&self) -> Result<(), Error> {
        if self.cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        Ok(())
    }
}

/// Fits a picture inside what is asked for, never larger than it is.
fn fit(image: &RgbaImage, req: RenderRequest) -> Frame {
    let (width, height) = image.dimensions();
    let scale = (f64::from(req.width.max(1)) / f64::from(width))
        .min(f64::from(req.height.max(1)) / f64::from(height));
    // Between 1 and the side, so the cast is exact.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let side = |side: u32| (f64::from(side) * scale).round().max(1.0) as u32;
    let fitted = if scale < 1.0 {
        image::imageops::thumbnail(image, side(width), side(height))
    } else {
        image.clone()
    };
    Frame::Rgba {
        width: fitted.width(),
        height: fitted.height(),
        data: fitted.into_raw().into(),
    }
}

/// A size in pixels: `4032 × 3024`.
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

/// Held while a whole photo is decoded for a thumbnail: a folder asks for
/// many at once, and each takes hundreds of megabytes.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

impl PreviewDoc for HeicDoc {
    fn pages(&self) -> Option<usize> {
        None
    }

    fn render(&mut self, page: usize, req: RenderRequest) -> Result<Frame, Error> {
        if page != 0 {
            return Err(Error::NotFound);
        }
        Ok(fit(self.full()?, req))
    }

    /// From the smallest picture in the file that is large enough, else
    /// from the photo.
    fn thumbnail(&mut self, req: RenderRequest) -> Result<Frame, Error> {
        let side = req.width.min(req.height);
        let enough = self
            .small
            .iter()
            .find(|small| small.size.0.max(small.size.1) >= side);
        if let Some(small) = enough.copied() {
            self.wanted()?;
            // A damaged one leaves the photo itself.
            if let Ok(pixels) = self.photo.decode(Some(small)) {
                return Ok(fit(&picture(pixels)?, req));
            }
        }
        // It guards no data a panic could have left half done.
        let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
        self.render(0, req)
    }

    fn text_layer(&self) -> Option<&TextLayer> {
        None
    }

    fn sections(&self) -> Vec<InfoSection> {
        let mut rows = vec![
            (t!("preview-heic-format"), FORMAT.to_owned()),
            (t!("preview-heic-dimensions"), sides(self.size)),
            (t!("preview-heic-size"), format_size(self.bytes as u64)),
        ];
        rows.extend(
            self.rows
                .info
                .iter()
                .map(|(label, value)| (t!(*label), value.clone())),
        );
        let mut sections = vec![InfoSection {
            id: "file",
            title: Text("preview-heic-file-info"),
            icon: Icon::Info,
            rows,
        }];
        if !self.rows.exif.is_empty() {
            sections.push(InfoSection {
                id: "exif",
                title: Text("preview-heic-exif"),
                icon: Icon::Camera,
                rows: self.rows.exif.clone(),
            });
        }
        sections
    }

    /// `4032 × 3024 · HEIC · 1.8 MiB`.
    fn status(&self) -> Vec<String> {
        vec![
            sides(self.size),
            FORMAT.to_owned(),
            format_size(self.bytes as u64),
        ]
    }

    fn controls(&self) -> Vec<PreviewControl> {
        Vec::new()
    }

    fn set_control(&mut self, _id: ControlId, _value: ControlValue) -> Result<(), Error> {
        Err(Error::Unsupported("no such control"))
    }
}

/// The document shown for a photo while the library or its decoder is
/// missing: the file's facts and the message the pane lays out, with the
/// text as the fallback.
#[derive(Debug)]
pub struct MissingDoc {
    missing: Arc<MissingLibrary>,
    name: String,
    size: Option<u64>,
}

impl MissingDoc {
    /// The document for the file `name` of `size` bytes.
    #[must_use]
    pub fn new(missing: MissingLibrary, name: String, size: Option<u64>) -> Self {
        Self {
            missing: Arc::new(missing),
            name,
            size,
        }
    }

    /// What is missing, in a few words.
    fn not_found(&self) -> String {
        t!("preview-heic-not-found", name = self.missing.name.as_str())
    }
}

impl PreviewDoc for MissingDoc {
    fn pages(&self) -> Option<usize> {
        None
    }

    fn render(&mut self, page: usize, _req: RenderRequest) -> Result<Frame, Error> {
        if page != 0 {
            return Err(Error::NotFound);
        }
        Ok(Frame::Text(TextBlock {
            text: format!(
                "{}\n{}\n\n{}",
                t!("preview-heic-needed", name = self.missing.name.as_str()),
                self.missing.install,
                self.missing.detail
            ),
            language: None,
            spans: Vec::new(),
        }))
    }

    fn text_layer(&self) -> Option<&TextLayer> {
        None
    }

    fn content(&self) -> Option<Content> {
        Some(Content::MissingLibrary(Arc::clone(&self.missing)))
    }

    fn sections(&self) -> Vec<InfoSection> {
        let mut rows = vec![(t!("preview-heic-name"), self.name.clone())];
        if let Some(size) = self.size {
            rows.push((t!("preview-heic-size"), format_size(size)));
        }
        rows.push((t!("preview-heic-preview"), self.not_found()));
        vec![InfoSection {
            id: "file",
            title: Text("preview-heic-file-info"),
            icon: Icon::Info,
            rows,
        }]
    }

    fn status(&self) -> Vec<String> {
        let mut status = vec![FORMAT.to_owned()];
        status.extend(self.size.map(format_size));
        status.push(self.not_found());
        status
    }

    fn controls(&self) -> Vec<PreviewControl> {
        Vec::new()
    }

    fn set_control(&mut self, _id: ControlId, _value: ControlValue) -> Result<(), Error> {
        Err(Error::Unsupported("nothing to control without the library"))
    }
}

#[cfg(test)]
mod tests;
