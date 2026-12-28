//! Fonts: TrueType and OpenType, collections of them, WOFF and WOFF2,
//! previewed as a sample of their characters (specs/scope.md, *Preview
//! support*).
//!
//! The previewer takes a font by its content. The sample has the font's
//! name, the alphabet, the digits, the punctuation and one sentence at
//! several sizes, all in the font itself; a font without Latin letters, or
//! one of symbols, shows the characters it has instead, and never an empty
//! box. The fonts of a collection are the document's pages. *File info*
//! says what the font says about itself. The Icons view shows *Aa*.
//!
//! The font is read and drawn here, with `skrifa` and `tiny-skia`; it is
//! never installed and the system never hears of it. WOFF and WOFF2 are
//! unpacked by `wuff`. A font comes from anywhere, so what it unpacks to
//! and the steps a glyph takes are counted ([`FontFile`]).
//!
//! This crate is a plugin: it builds as a `cdylib` the host loads from
//! `plugins/preview-font/` through the entry point [`ext::plugin!`]
//! declares, and as an `rlib` for the binary's opt-in `preview-font`
//! feature and the tests.

// `deny`, not `forbid`: the entry point's export carries its own allowance.
#![deny(unsafe_code)]

mod error;
mod facts;
mod file;
mod glyphs;
mod outlines;
mod sample;

use std::sync::Arc;

use ext::i18n::number;
use ext::{
    API_VERSION, Capabilities, ControlId, ControlValue, Extension, Frame, Icon, InfoSection,
    Manifest, Platforms, Points, PreviewControl, PreviewDoc, Previewer, Provider, Registry,
    RenderRequest, Text, TextLayer, Version, async_trait, t,
};
use types::{CancelToken, Entry, EntryKind, Error, ExtId, Location};

pub use error::FontError;
pub use facts::{Curves, Facts};
pub use file::{FontFile, Kind};
pub use sample::{Coverage, Space};

/// The extension id.
pub const ID: ExtId = ExtId("preview-font");

/// Files above this are not opened.
pub const MAX_BYTES: usize = 128 * 1024 * 1024;

/// A request at least this wide and this high asks for actual pixels: the
/// preview pane's `MAX_ACTUAL`, what it sends for 1:1.
pub const ACTUAL_SIZE: u32 = 8192;

/// The width of the sample at actual size, in points.
const ACTUAL_WIDTH: f32 = 960.0;

/// The preview pane rounds what it asks for up to a multiple of this, its
/// `QUANTUM`, and scales a larger frame down, which blurs small letters.
/// A frame smaller by the rounding is shown pixel for pixel.
const ROUNDING: u32 = 64;

/// `text/primary` of the light and the dark scheme (specs/gui-look.md).
const LIGHT: [u8; 3] = [0x2b, 0x2b, 0x2b];
const DARK: [u8; 3] = [0xed, 0xed, 0xed];

/// The sheet behind the letters of a thumbnail, which stays as it is when
/// the scheme changes.
const SHEET: [u8; 3] = [0xfa, 0xfa, 0xfa];

/// The file name extensions the previewer claims, for the manifest.
const PREVIEWS: &[&str] = &["otc", "otf", "ttc", "ttf", "woff", "woff2"];

/// The extension: registers [`FontPreviewer`].
#[derive(Debug)]
pub struct FontPreview {
    manifest: Manifest,
}

impl Default for FontPreview {
    fn default() -> Self {
        Self::new()
    }
}

impl FontPreview {
    /// The extension with its manifest.
    #[must_use]
    pub fn new() -> Self {
        Self {
            manifest: Manifest {
                id: ID,
                name: "Font preview",
                description: "Previews fonts, TTF, OTF, TTC, WOFF and WOFF2, as a sample of their characters, without installing them.",
                icon: "TEXT_AA",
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

impl Extension for FontPreview {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn register(&self, reg: &mut Registry) -> Result<(), Error> {
        reg.translations(&[
            ("en", include_str!("../locales/en.ftl")),
            ("de", include_str!("../locales/de.ftl")),
        ]);
        reg.previewer(Arc::new(FontPreviewer));
        Ok(())
    }
}

#[cfg(not(feature = "boundary"))]
ext::plugin!(|| Arc::new(FontPreview::new()) as Arc<dyn Extension>);
#[cfg(feature = "boundary")]
plugin_sdk::plugin!(
    || Arc::new(FontPreview::new()) as Arc<dyn Extension>,
    protocol_min = 2
);

/// Previews fonts.
#[derive(Debug, Default)]
pub struct FontPreviewer;

#[async_trait]
impl Previewer for FontPreviewer {
    fn id(&self) -> ExtId {
        ID
    }

    fn score(&self, entry: &Entry, sniff: &[u8]) -> u8 {
        if entry.kind == EntryKind::File && Kind::of(sniff).is_some() {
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
        let bytes = ext::read_bytes(&*provider, loc, Some(MAX_BYTES + 1), &cancel).await?;
        if bytes.len() > MAX_BYTES {
            return guarded(|| Err(FontError::TooLarge("preview-font-reason-file-too-large")));
        }
        let doc = ext::blocking(move || guarded(|| FontDoc::new(bytes))).await?;
        tracing::debug!(
            path = %loc.path.to_string_lossy(),
            kind = ?doc.file.kind(),
            fonts = doc.file.fonts(),
            "font: opened"
        );
        Ok(Box::new(doc))
    }
}

/// An opened font file.
#[derive(Debug)]
pub struct FontDoc {
    file: FontFile,
    file_size: usize,
    /// The font that is shown.
    shown: u32,
    /// `None` when it cannot be read.
    facts: Option<Facts>,
}

impl FontDoc {
    /// The document for the bytes of a file.
    ///
    /// # Errors
    ///
    /// Fails for bytes that are no font, and for a font that is damaged or
    /// too large.
    pub fn new(bytes: Vec<u8>) -> Result<Self, FontError> {
        let file_size = bytes.len();
        let file = FontFile::new(bytes)?;
        let facts = Facts::of(&file.font(0)?);
        Ok(Self {
            file,
            file_size,
            shown: 0,
            facts: Some(facts),
        })
    }

    /// What the shown font says about itself; `None` when it cannot be read.
    #[must_use]
    pub fn facts(&self) -> Option<&Facts> {
        self.facts.as_ref()
    }

    /// The short name of the format: `OTF`, `TTC`, `WOFF2`.
    #[must_use]
    pub fn format(&self) -> &'static str {
        let postscript =
            self.facts.as_ref().and_then(|facts| facts.outlines) == Some(Curves::PostScript);
        match (self.file.kind(), postscript) {
            (Kind::Single, false) => "TTF",
            (Kind::Single, true) => "OTF",
            (Kind::Collection, false) => "TTC",
            (Kind::Collection, true) => "OTC",
            (Kind::Woff, _) => "WOFF",
            (Kind::Woff2, _) => "WOFF2",
        }
    }
}

/// Runs `work`, whose readers are other people's: one that panics on a
/// damaged font fails the preview, not Rick.
fn guarded<T>(work: impl FnOnce() -> Result<T, FontError>) -> Result<T, Error> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(work))
        .unwrap_or(Err(FontError::Damaged("preview-font-reason-unread")))
        .map_err(|error| Error::Extension {
            ext: ID,
            source: Box::new(error),
        })
}

/// The space the pane asks a sample for.
fn space(req: RenderRequest) -> Space {
    let scale = if req.scale.is_finite() {
        req.scale.clamp(0.5, 8.0)
    } else {
        1.0
    };
    if req.width >= ACTUAL_SIZE && req.height >= ACTUAL_SIZE {
        // At most 7680 pixels.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let width = (ACTUAL_WIDTH * scale) as u32;
        return Space {
            width,
            height: None,
            scale,
        };
    }
    let side = |asked: u32| {
        if asked > 2 * ROUNDING {
            (asked - (ROUNDING - 1)).min(ACTUAL_SIZE)
        } else {
            asked.max(1)
        }
    };
    Space {
        width: side(req.width),
        height: Some(side(req.height)),
        scale,
    }
}

impl PreviewDoc for FontDoc {
    /// The fonts of a collection; a single font has no pager.
    fn pages(&self) -> Option<usize> {
        (self.file.fonts() > 1).then_some(self.file.fonts() as usize)
    }

    fn render(&mut self, page: usize, req: RenderRequest) -> Result<Frame, Error> {
        let index = u32::try_from(page)
            .ok()
            .filter(|index| *index < self.file.fonts())
            .ok_or(Error::NotFound)?;
        // First, or a font that cannot be read would go by the name of the
        // one before.
        (self.shown, self.facts) = (index, None);
        self.facts = Some(guarded(|| Ok(Facts::of(&self.file.font(index)?)))?);
        let drawn = guarded(|| {
            let font = self.file.font(index)?;
            sample::sample(&font, &t!("preview-font-sentence"), space(req))
        })?;
        let [red, green, blue] = if req.dark { DARK } else { LIGHT };
        Ok(Frame::Rgba {
            width: drawn.width,
            height: drawn.height,
            data: drawn
                .data
                .iter()
                .flat_map(|alpha| [red, green, blue, *alpha])
                .collect::<Vec<_>>()
                .into(),
        })
    }

    /// *Aa* on a sheet of paper.
    fn thumbnail(&mut self, req: RenderRequest) -> Result<Frame, Error> {
        let drawn = guarded(|| sample::thumbnail(&self.file.font(0)?, req.width.min(req.height)))?;
        let mix = |sheet: u8, ink: u8, alpha: u8| {
            let (sheet, ink, alpha) = (u16::from(sheet), u16::from(ink), u16::from(alpha));
            // A mean of two bytes is a byte.
            u8::try_from((sheet * (255 - alpha) + ink * alpha) / 255).unwrap_or(u8::MAX)
        };
        Ok(Frame::Rgba {
            width: drawn.width,
            height: drawn.height,
            data: drawn
                .data
                .iter()
                .flat_map(|alpha| {
                    [
                        mix(SHEET[0], LIGHT[0], *alpha),
                        mix(SHEET[1], LIGHT[1], *alpha),
                        mix(SHEET[2], LIGHT[2], *alpha),
                        u8::MAX,
                    ]
                })
                .collect::<Vec<_>>()
                .into(),
        })
    }

    fn text_layer(&self) -> Option<&TextLayer> {
        None
    }

    /// *File info*: what the shown font says about itself, as far as it
    /// does.
    fn sections(&self) -> Vec<InfoSection> {
        let outlines = self.facts.as_ref().and_then(|facts| facts.outlines);
        let format = match outlines {
            Some(Curves::TrueType) => t!("preview-font-truetype", format = self.format()),
            Some(Curves::PostScript) => t!("preview-font-postscript", format = self.format()),
            None => self.format().to_owned(),
        };
        let mut rows = vec![(t!("preview-font-format"), format)];
        if self.file.fonts() > 1 {
            rows.push((
                t!("preview-font-font"),
                t!(
                    "preview-font-one-of",
                    number = self.shown + 1,
                    count = self.file.fonts()
                ),
            ));
        }
        let facts = self.facts.clone().unwrap_or_default();
        let axes = (!facts.axes.is_empty()).then(|| facts.axes.join(", "));
        let glyphs = self.facts.as_ref().map(|facts| facts.glyphs);
        let said = [
            (t!("preview-font-family"), facts.family),
            (t!("preview-font-style"), facts.style),
            (t!("preview-font-version"), facts.version),
            (
                t!("preview-font-glyphs"),
                glyphs.map(|glyphs| grouped(usize::from(glyphs))),
            ),
            (t!("preview-font-variable-axes"), axes),
            (t!("preview-font-designer"), facts.designer),
            (t!("preview-font-licence"), facts.licence),
            (t!("preview-font-embedding"), facts.embedding),
            (t!("preview-font-size"), Some(format_size(self.file_size))),
        ];
        rows.extend(
            said.into_iter()
                .filter_map(|(key, value)| Some((key, value?))),
        );
        vec![InfoSection {
            id: "file",
            title: Text("preview-font-file-info"),
            icon: Icon::Info,
            rows,
        }]
    }

    /// `OTF · Inter Medium · 2,548 glyphs · 610 KiB`.
    fn status(&self) -> Vec<String> {
        let mut said = vec![self.format().to_owned()];
        if let Some(facts) = &self.facts {
            let glyphs = usize::from(facts.glyphs);
            said.push(facts.name());
            said.push(t!(
                "preview-font-count",
                count = glyphs,
                shown = grouped(glyphs)
            ));
        }
        said.push(format_size(self.file_size));
        said
    }

    fn controls(&self) -> Vec<PreviewControl> {
        Vec::new()
    }

    fn set_control(&mut self, _: ControlId, _: ControlValue) -> Result<(), Error> {
        Err(Error::Unsupported("no such control"))
    }
}

/// A count in groups of three digits: `2,548`.
fn grouped(count: usize) -> String {
    let digits = count.to_string();
    let mut text = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

/// A byte count as `n B`, `n KiB` or `n MiB`, with one decimal below ten.
fn format_size(bytes: usize) -> String {
    const KIB: f64 = 1024.0;
    // Sizes shown to one decimal; the precision loss is immaterial.
    #[allow(clippy::cast_precision_loss)]
    let value = bytes as f64;
    let (value, unit) = if value < KIB {
        return format!("{bytes} B");
    } else if value < KIB * KIB {
        (value / KIB, "KiB")
    } else {
        (value / (KIB * KIB), "MiB")
    };
    if value < 10.0 {
        format!("{} {unit}", number(value, 1))
    } else {
        format!("{value:.0} {unit}")
    }
}

#[cfg(test)]
mod tests;
