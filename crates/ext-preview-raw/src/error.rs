//! Why a photo could not be shown.

use ext::t;
use types::Error;

/// Why a RAW file could not be shown, in the words the pane shows. The
/// format is `CR2`, `NEF` and so on.
#[derive(Debug, thiserror::Error)]
pub enum RawError {
    /// The file is whole, and has no picture that could be shown.
    #[error("{}", t!("preview-raw-no-picture", format = *.0))]
    NoPicture(&'static str),
    /// Decoding the only picture would take too much memory.
    #[error("{}", t!("preview-raw-too-large", format = *.format, size = crate::sides(*.size)))]
    TooLarge {
        /// The file's format.
        format: &'static str,
        /// Width and height of the picture.
        size: (u32, u32),
    },
    /// The file is cut short, or its header leads nowhere.
    #[error("{}", t!("preview-raw-damaged", format = *.0))]
    Damaged(&'static str),
    /// The embedded JPEG could not be decoded.
    #[error("{}", t!("preview-raw-picture-damaged", format = *.0))]
    DamagedPicture(&'static str),
    /// Reading the file failed, or is not wanted any more.
    #[error(transparent)]
    Read(#[from] Error),
}
