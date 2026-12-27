//! Items a job cannot bring: it asks what is to become of each, goes on
//! with the rest, and says at its end what it left out.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ext::{async_trait, t};
use runtime::JobCtx;
use types::{Error, FailedAnswer, FailedStep, Failure, Location};
use vfs::{Failures, LeftOut, Verdict};

use crate::conflict::{Conflicts, name_of};
use ext::said;

use crate::place::{is_refusal, is_taken, refusal};

/// How many of the items that were left out the user is told by name.
const NAMED: usize = 3;

/// What failed in one job, and the answer that holds for the rest of it.
#[derive(Clone)]
pub(crate) struct Failed {
    conflicts: Arc<Conflicts>,
    job: JobCtx,
    step: FailedStep,
    state: Arc<Mutex<State>>,
}

#[derive(Default)]
struct State {
    skip_all: bool,
    /// What the user is told about the first [`NAMED`].
    first: Vec<String>,
    count: u64,
}

impl Failed {
    /// Nothing failed yet; `job` asks through `conflicts`.
    pub(crate) fn new(conflicts: &Arc<Conflicts>, job: &JobCtx, step: FailedStep) -> Self {
        Self {
            conflicts: Arc::clone(conflicts),
            job: job.clone(),
            step,
            state: Arc::default(),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        // Plain data; a panic elsewhere leaves it usable.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn leave(&self, sentence: String) {
        let mut state = self.state();
        state.count += 1;
        if state.first.len() < NAMED {
            state.first.push(sentence);
        }
    }

    /// How the job ends that did everything else: well, or with the
    /// sentence that names what was left out.
    ///
    /// # Errors
    ///
    /// That sentence.
    pub(crate) fn finish(&self) -> Result<(), Error> {
        let state = self.state();
        if state.count == 0 {
            return Ok(());
        }
        let more = state.count - state.first.len() as u64;
        let mut items = state.first.join("; ");
        if more > 0 {
            items = t!("ops-left-out-more", items = items, count = more);
        }
        Err(refusal(t!(
            "ops-left-out",
            items = items,
            count = state.count
        )))
    }
}

#[async_trait]
impl Failures for Failed {
    async fn failed(&self, item: &Location, error: Error) -> Result<Verdict, Error> {
        if matches!(error, Error::Cancelled) {
            return Err(error);
        }
        // What is refused is refused the next time as well.
        if is_refusal(&error) {
            self.leave(said(&error));
            return Ok(Verdict::Skip);
        }
        if is_taken(&error) {
            self.leave(t!("ops-name-taken", name = name_of(item)));
            return Ok(Verdict::Skip);
        }
        tracing::warn!(%error, %item, step = ?self.step, "an item failed");
        let reason = reason(&error);
        // What a provider cannot do it cannot do the next time either.
        let answer = if matches!(error, Error::Unsupported(_)) {
            FailedAnswer::Skip
        } else if self.state().skip_all {
            FailedAnswer::SkipAll
        } else {
            let failure = Failure {
                step: self.step,
                reason: reason.clone(),
            };
            self.conflicts.ask_failed(&self.job, item, failure).await
        };
        match answer {
            FailedAnswer::Retry => return Ok(Verdict::Retry),
            FailedAnswer::Cancel => return Err(Error::Cancelled),
            FailedAnswer::Skip => {}
            FailedAnswer::SkipAll => self.state().skip_all = true,
        }
        self.leave(with_reason(item, reason));
        Ok(Verdict::Skip)
    }

    fn left_out(&self, item: &Location, why: LeftOut) -> Result<(), Error> {
        self.leave(match why {
            LeftOut::Special => with_reason(item, t!("ops-reason-special")),
            LeftOut::Mismatch => t!("ops-merge-mismatch", name = name_of(item)),
            LeftOut::OldKept => with_reason(item, t!("ops-reason-old-kept")),
            LeftOut::Changed => with_reason(item, t!("ops-reason-changed")),
            LeftOut::CopyGone => with_reason(item, t!("ops-reason-copy-gone")),
        });
        Ok(())
    }
}

/// Does `work` on `item` until it succeeds; `None` when it failed and is to
/// be left out.
///
/// # Errors
///
/// What `failures` ends the job with.
pub(crate) async fn attempt<T, Fut>(
    failures: &dyn Failures,
    item: &Location,
    mut work: impl FnMut() -> Fut,
) -> Result<Option<T>, Error>
where
    Fut: Future<Output = Result<T, Error>>,
{
    loop {
        let error = match work().await {
            Ok(done) => return Ok(Some(done)),
            Err(error) => error,
        };
        if failures.failed(item, error).await? == Verdict::Skip {
            return Ok(None);
        }
    }
}

fn with_reason(item: &Location, reason: String) -> String {
    t!(
        "ops-left-out-item",
        path = item.path.to_string(),
        reason = reason
    )
}

/// Why an item failed, in the user's words where there are some.
fn reason(error: &Error) -> String {
    use std::io::ErrorKind;
    match error {
        Error::PermissionDenied => t!("ops-reason-permission"),
        Error::NotFound => t!("ops-reason-not-found"),
        Error::Io(io) => match io.kind() {
            ErrorKind::StorageFull | ErrorKind::QuotaExceeded => t!("ops-reason-no-space"),
            ErrorKind::ReadOnlyFilesystem => t!("ops-reason-read-only"),
            ErrorKind::FileTooLarge => t!("ops-reason-too-large"),
            ErrorKind::InvalidFilename => t!("ops-reason-name"),
            _ => io.to_string(),
        },
        other => said(other),
    }
}
