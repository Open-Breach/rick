//! Why a workbook could not be read.

use types::CancelToken;

/// Why a workbook could not be read, in the words the pane shows.
#[derive(Debug, thiserror::Error)]
pub enum SheetError {
    /// The workbook has a password, or one that every Excel tries by itself.
    #[error("the workbook is encrypted, so it cannot be previewed")]
    Encrypted,
    /// The file is no whole workbook.
    #[error("the workbook is damaged or incomplete ({0})")]
    Damaged(String),
    /// Reading it would take more memory than a preview may.
    #[error("the workbook is too large to preview ({0})")]
    TooLarge(&'static str),
    /// The workbook has no sheet with cells.
    #[error("the workbook has no sheet with cells")]
    NoSheets,
    /// Not wanted any more.
    #[error("cancelled")]
    Cancelled,
}

impl SheetError {
    pub(crate) fn damaged(reason: impl std::fmt::Display) -> Self {
        Self::Damaged(reason.to_string())
    }
}

/// How many steps go by between two looks at a cancel token.
const STEPS: u32 = 1024;

/// Looks at a cancel token every so often.
#[derive(Debug)]
pub(crate) struct Watch<'a> {
    cancel: &'a CancelToken,
    step: u32,
}

impl<'a> Watch<'a> {
    pub fn new(cancel: &'a CancelToken) -> Self {
        Self { cancel, step: 0 }
    }

    /// One more step.
    pub fn step(&mut self) -> Result<(), SheetError> {
        self.step = (self.step + 1) % STEPS;
        if self.step == 1 && self.cancel.is_cancelled() {
            return Err(SheetError::Cancelled);
        }
        Ok(())
    }
}
