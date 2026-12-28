//! Why a photo could not be shown.

use ext::t;
use sys::heif::HeifError;
use types::Error;

/// Why a HEIC photo could not be shown, in the words the pane shows.
#[derive(Debug, thiserror::Error)]
pub enum PhotoError {
    /// Decoding the photo would take too much memory.
    #[error("{}", t!("preview-heic-too-large", size = crate::sides(*.0)))]
    TooLarge((u32, u32)),
    /// The file has more bytes than are read.
    #[error("{}", t!("preview-heic-file-too-large", size = crate::format_size(crate::MAX_BYTES as u64)))]
    FileTooLarge,
    /// The file is cut short, or its picture is damaged.
    #[error("{}", t!("preview-heic-damaged"))]
    Damaged,
    /// This libheif cannot read the photo, which another version may.
    #[error("{}", t!("preview-heic-unread", version = version.as_str(), reason = reason.as_str()))]
    Unread {
        /// The version of libheif.
        version: String,
        /// What it said.
        reason: String,
    },
    /// The photo is coded in a way this libheif cannot decode.
    #[error("{}", t!("preview-heic-no-decoder", reason = .0.as_str()))]
    NoDecoder(String),
}

impl From<HeifError> for PhotoError {
    fn from(error: HeifError) -> Self {
        match error {
            HeifError::NoDecoder(reason) => Self::NoDecoder(reason),
            HeifError::TooLarge(size) => Self::TooLarge(size),
            HeifError::Unread { version, reason } => Self::Unread { version, reason },
            // The others are of the library, not of a photo.
            HeifError::Damaged(_)
            | HeifError::Load { .. }
            | HeifError::NotHeif { .. }
            | HeifError::Second { .. } => Self::Damaged,
        }
    }
}

impl From<PhotoError> for Error {
    fn from(error: PhotoError) -> Self {
        Self::Extension {
            ext: crate::ID,
            source: error.into(),
        }
    }
}
