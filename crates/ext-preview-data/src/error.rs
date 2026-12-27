//! Why a file or a table of it could not be read.

use ext::t;
use parquet::errors::ParquetError;

/// Why a file or a table of it could not be read, in the words the pane
/// shows.
#[derive(Debug, thiserror::Error)]
pub enum DataError {
    /// The file is encrypted.
    #[error("{}", t!("preview-data-encrypted"))]
    Encrypted,
    /// The file is called a database and does not read as one: an encrypted
    /// `SQLite` database is nothing but random bytes.
    #[error("{}", t!("preview-data-no-database"))]
    NoDatabase,
    /// The file is no whole database.
    #[error("{}", t!("preview-data-damaged", reason = .0.clone()))]
    Damaged(String),
    /// The database does not read as a whole one, and beside it lie changes of
    /// another program.
    #[error("{}", t!("preview-data-changing"))]
    Changing,
    /// Reading it would take more memory than a preview may; the key of the
    /// message that says what is too large.
    #[error("{}", t!("preview-data-too-large", reason = t!(.0)))]
    TooLarge(&'static str),
    /// The table needs something this SQLite does not have, or may not do
    /// for a file from anywhere, or a codec that is not read here.
    #[error("{}", t!("preview-data-not-shown", reason = .0.clone()))]
    NotShown(String),
    /// The file could not be opened or read.
    #[error(transparent)]
    Io(#[from] std::io::Error),
    /// Not wanted any more.
    #[error("cancelled")]
    Cancelled,
}

impl DataError {
    /// Damage of which a reader said something in words of its own.
    pub(crate) fn damaged(reason: impl std::fmt::Display) -> Self {
        tracing::debug!(%reason, "data: damaged");
        Self::Damaged(t!("preview-data-reason-structure"))
    }

    /// Only what is wrong, for a line that says of what.
    pub(crate) fn reason(&self) -> String {
        match self {
            Self::NotShown(reason) => reason.clone(),
            Self::TooLarge(key) => t!(key),
            other => other.to_string(),
        }
    }
}

/// An error of the page reader comes back out of the crate it was handed to
/// as what it was.
impl From<ParquetError> for DataError {
    fn from(error: ParquetError) -> Self {
        match error {
            ParquetError::External(inner) => match inner.downcast::<Self>() {
                Ok(error) => *error,
                Err(other) => Self::damaged(other),
            },
            ParquetError::NYI(what) => Self::NotShown(what),
            other => Self::damaged(other),
        }
    }
}

impl From<DataError> for ParquetError {
    fn from(error: DataError) -> Self {
        Self::External(Box::new(error))
    }
}
