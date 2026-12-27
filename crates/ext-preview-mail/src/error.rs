//! Why a message could not be shown.

use ext::t;

/// Why a file could not be read as a message, in the words the pane shows.
#[derive(Debug, thiserror::Error)]
pub enum MailError {
    /// The file does not start with the headers of a message.
    #[error("{}", t!("preview-mail-no-mail"))]
    NoMail,
    /// The file is above [`MAX_BYTES`](crate::MAX_BYTES).
    #[error("{}", t!("preview-mail-too-large", size = "128 MiB"))]
    TooLarge,
    /// The reader gave up on it.
    #[error("{}", t!("preview-mail-unread"))]
    Unread,
    /// Not wanted any more.
    #[error("cancelled")]
    Cancelled,
}
