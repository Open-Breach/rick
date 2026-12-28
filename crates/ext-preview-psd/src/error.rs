//! Why a file could not be shown.

use ext::t;

/// Why a Photoshop file, or its picture, could not be shown, in the words
/// the pane shows.
#[derive(Debug, thiserror::Error)]
pub enum PsdError {
    /// The header is not one of a file this plugin knows.
    #[error("{}", t!("preview-psd-unknown"))]
    Unknown,
    /// The file ends too early or contradicts itself.
    #[error("{}", t!("preview-psd-damaged"))]
    Damaged,
    /// The file was saved without *Maximize Compatibility*.
    #[error("{}", t!("preview-psd-no-picture"))]
    NoPicture,
    /// A colour mode that is not turned into a picture; the key of its name.
    #[error("{}", t!("preview-psd-unsupported", mode = t!(.mode), bits = .bits))]
    Unsupported {
        /// The key of the colour mode's name.
        mode: &'static str,
        /// The bits of a channel.
        bits: u16,
    },
    /// The merged picture is packed in a way Photoshop does not pack it.
    #[error("{}", t!("preview-psd-packed"))]
    Packed,
    /// More pixels than a preview reads.
    #[error("{}", t!("preview-psd-too-large", width = .0, height = .1))]
    TooLarge(u32, u32),
    /// A file that has to be held in memory and is too large for that.
    #[error("{}", t!("preview-psd-too-large-to-hold", size = "512 MiB"))]
    TooLargeToHold,
    /// The file is not the one that was opened any more.
    #[error("{}", t!("preview-psd-changed"))]
    Changed,
    /// Not wanted any more.
    #[error("cancelled")]
    Cancelled,
    /// The disk did not give what was asked of it.
    #[error(transparent)]
    Io(std::io::Error),
}

impl From<std::io::Error> for PsdError {
    fn from(error: std::io::Error) -> Self {
        if error.kind() == std::io::ErrorKind::UnexpectedEof {
            Self::Damaged
        } else {
            Self::Io(error)
        }
    }
}
