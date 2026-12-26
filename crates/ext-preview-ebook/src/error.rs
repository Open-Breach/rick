//! Why a book could not be read.

use ext::t;

/// Why a book or a part of it could not be read, in the words the pane
/// shows.
#[derive(Debug, thiserror::Error)]
pub enum BookError {
    /// The part is encrypted.
    #[error("{}", t!("preview-ebook-part-protected"))]
    Protected,
    /// The file is no whole book.
    #[error("{}", t!("preview-ebook-damaged", reason = .0.clone()))]
    Damaged(String),
    /// Reading it would take more memory than a preview may; the key of the
    /// message that says what is too large.
    #[error("{}", t!("preview-ebook-too-large", reason = t!(.0)))]
    TooLarge(&'static str),
    /// Not wanted any more.
    #[error("cancelled")]
    Cancelled,
}

impl BookError {
    pub(crate) fn damaged(reason: impl std::fmt::Display) -> Self {
        Self::Damaged(reason.to_string())
    }
}
