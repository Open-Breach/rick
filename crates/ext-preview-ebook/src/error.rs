//! Why a book could not be read.

/// Why a book or a part of it could not be read, in the words the pane
/// shows.
#[derive(Debug, thiserror::Error)]
pub enum BookError {
    /// The part is encrypted.
    #[error("this part of the book is protected (DRM), so it cannot be shown")]
    Protected,
    /// The file is no whole book.
    #[error("the book is damaged or incomplete ({0})")]
    Damaged(String),
    /// Reading it would take more memory than a preview may.
    #[error("the book is too large to preview ({0})")]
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
