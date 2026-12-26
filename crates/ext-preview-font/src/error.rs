//! Why a font could not be shown.

/// Why a font could not be shown, in the words the pane shows.
#[derive(Debug, thiserror::Error)]
pub enum FontError {
    /// The bytes are no font of a kind this crate reads.
    #[error("the file is no TrueType, OpenType, WOFF or WOFF2 font")]
    NotAFont,
    /// The file is no whole font.
    #[error("the font is damaged or incomplete ({0})")]
    Damaged(&'static str),
    /// Reading it would take more memory than a preview may.
    #[error("the font is too large to preview ({0})")]
    TooLarge(&'static str),
    /// The font maps its characters to its glyphs in a way that is not read:
    /// those of old Macintosh fonts and of some East Asian encodings.
    #[error("the font lists its characters in a way that cannot be read here")]
    NoCharacters,
    /// Nothing in the font has an outline.
    #[error("the font has no outlines to draw; pictures and coloured glyphs are not shown")]
    NoOutlines,
}
