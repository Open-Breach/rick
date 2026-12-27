//! Why a notebook is shown as its source.

use ext::t;

/// Why a notebook is not shown as a document, in the words the pane shows.
#[derive(Debug, thiserror::Error)]
pub enum NotebookError {
    /// It has an older format than 4.
    #[error("{}", t!("preview-notebook-old", version = .0))]
    Old(u64),
    /// The file is no whole notebook.
    #[error("{}", t!("preview-notebook-damaged", reason = .0.clone()))]
    Damaged(String),
    /// Reading it would take more memory than a preview may.
    #[error("{}", t!("preview-notebook-too-large", size = "128 MiB"))]
    TooLarge,
    /// Not wanted any more.
    #[error("cancelled")]
    Cancelled,
}

impl From<serde_json::Error> for NotebookError {
    fn from(error: serde_json::Error) -> Self {
        let line = error.line();
        Self::Damaged(if error.is_eof() {
            t!("preview-notebook-reason-ends", line = line)
        } else {
            t!(
                "preview-notebook-reason-syntax",
                line = line,
                column = error.column()
            )
        })
    }
}
