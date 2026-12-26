//! Why a font could not be shown.

use ext::t;

/// Why a font could not be shown, in the words the pane shows.
#[derive(Debug, thiserror::Error)]
pub enum FontError {
    /// The bytes are no font of a kind this crate reads.
    #[error("{}", t!("preview-font-not-a-font"))]
    NotAFont,
    /// The file is no whole font; the key of the message that says why.
    #[error("{}", t!("preview-font-damaged", reason = t!(.0)))]
    Damaged(&'static str),
    /// Reading it would take more memory than a preview may; the key of the
    /// message that says what is too large.
    #[error("{}", t!("preview-font-too-large", reason = t!(.0)))]
    TooLarge(&'static str),
    /// The font maps its characters to its glyphs in a way that is not read:
    /// those of old Macintosh fonts and of some East Asian encodings.
    #[error("{}", t!("preview-font-no-characters"))]
    NoCharacters,
    /// Nothing in the font has an outline.
    #[error("{}", t!("preview-font-no-outlines"))]
    NoOutlines,
}
