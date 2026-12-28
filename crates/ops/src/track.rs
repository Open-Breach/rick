//! What an undoable step really did, shared between the jobs that do it,
//! undo it and do it again.
//!
//! A step is put on the undo log when its job starts, so the log knows the
//! label and not the outcome: the job may be refused, cancelled half way or
//! told to skip. Every job writes what it did into the step's [`Track`], an
//! undo reads it there, and a step that did nothing answers [`nothing`], on
//! which the application passes on to the step before it.

use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tokio::sync::OwnedMutexGuard;
use types::Error;

const NOTHING: &str = "nothing was done";

/// The error of an undo or redo that has nothing to do.
pub(crate) fn nothing() -> Error {
    Error::Unsupported(NOTHING)
}

/// Whether `error`, from [`UndoCommand::undo`](ext::UndoCommand::undo) or
/// `redo`, says that the step has nothing to undo or to do again: its job
/// was refused, skipped everything or was cancelled before the first item.
#[must_use]
pub fn did_nothing(error: &Error) -> bool {
    matches!(error, Error::Unsupported(why) if std::ptr::eq(*why, NOTHING) || *why == NOTHING)
}

/// The record `T` of one undoable step and the order of the jobs that
/// write it.
#[derive(Debug, Default)]
pub(crate) struct Track<T> {
    state: Arc<Mutex<T>>,
    /// Held by the job that is at it.
    turn: Arc<tokio::sync::Mutex<()>>,
    /// One more count for every job that has not ended.
    jobs: Arc<()>,
}

impl<T> Clone for Track<T> {
    /// Another handle to the same record, for a job: while it lives the
    /// step is not [`idle`](Track::idle).
    fn clone(&self) -> Self {
        Self {
            state: Arc::clone(&self.state),
            turn: Arc::clone(&self.turn),
            jobs: Arc::clone(&self.jobs),
        }
    }
}

impl<T> Track<T> {
    pub(crate) fn new(state: T) -> Self {
        Self {
            state: Arc::new(Mutex::new(state)),
            turn: Arc::default(),
            jobs: Arc::default(),
        }
    }

    /// The record; held for a moment, never across an await.
    pub(crate) fn state(&self) -> MutexGuard<'_, T> {
        // Plain data; a panic elsewhere leaves it usable.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether no job is at the step, so the record is final.
    pub(crate) fn idle(&self) -> bool {
        Arc::strong_count(&self.jobs) == 1
    }

    /// Waits for the job before this one, and keeps the next one waiting
    /// until the guard is dropped.
    pub(crate) async fn turn(&self) -> OwnedMutexGuard<()> {
        Arc::clone(&self.turn).lock_owned().await
    }
}

/// Runs `work` to its end even when the job that waits for it is cancelled,
/// which drops the job's future where it stands: what changes the disk and
/// the note of it are not to be torn apart. Long work looks at the job's
/// cancel token itself.
pub(crate) async fn whole<T, F>(work: F) -> Result<T, Error>
where
    T: Send + 'static,
    F: Future<Output = Result<T, Error>> + Send + 'static,
{
    runtime::handle()
        .spawn(work)
        .await
        .map_err(|join| Error::Io(std::io::Error::other(join)))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_track_is_idle_when_no_job_holds_it_and_the_error_is_told() {
        let track = Track::new(0);
        assert!(track.idle());
        let job = track.clone();
        assert!(!track.idle());
        *job.state() += 1;
        drop(job);
        assert!(track.idle());
        assert_eq!(*track.state(), 1);
        assert!(did_nothing(&nothing()));
        assert!(!did_nothing(&Error::Unsupported("something else")));
        assert!(!did_nothing(&Error::NotFound));
    }
}
