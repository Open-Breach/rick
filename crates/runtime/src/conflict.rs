//! Name conflicts: a job that would land on an existing name asks once —
//! Skip, Overwrite, Rename, Cancel, apply to all remaining — and pauses
//! until the answer comes.
//!
//! Jobs ask through the [`Conflicts`] queue their [`JobCtx`] carries, which
//! the application owns through its [`JobRunner`](crate::JobRunner): it
//! drains the new questions into the model, the UI shows the dialogue for
//! the first, and the answer comes back through [`Conflicts::answer`]. A job
//! whose question is never answered ends when its token is cancelled, as
//! any job. A plugin's job (an extraction, say) asks the same way as the
//! kernel's copies, so one dialogue serves every operation. What is to
//! become of an item that failed is asked in the same queue, through
//! [`Conflicts::ask_failed`].

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tokio::sync::oneshot;
use tracing::{debug, warn};
use types::{
    Conflict, ConflictAnswer, ConflictDetails, ConflictId, ConflictSide, FailedAnswer, Failure,
    Location, Progress, Resolution,
};

use crate::JobCtx;

/// Called whenever a job asks, so the application can wake its loop.
pub type ConflictWaker = Arc<dyn Fn() + Send + Sync>;

#[derive(Default)]
struct Inner {
    next: u64,
    /// Asked and not yet taken by the application.
    fresh: Vec<Conflict>,
    /// Asked and not yet answered, by id.
    waiting: HashMap<ConflictId, oneshot::Sender<ConflictAnswer>>,
}

/// Where jobs ask about name conflicts and the application answers.
#[derive(Default)]
pub struct Conflicts {
    inner: Mutex<Inner>,
    waker: Mutex<Option<ConflictWaker>>,
    /// Nobody will ever answer.
    closed: bool,
}

impl std::fmt::Debug for Conflicts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let inner = self.lock();
        f.debug_struct("Conflicts")
            .field("fresh", &inner.fresh.len())
            .field("waiting", &inner.waiting.len())
            .finish()
    }
}

impl Conflicts {
    /// No questions yet.
    #[must_use]
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// One where nobody answers: whoever asks is told at once that the job
    /// is to be cancelled, as when the application goes away.
    #[must_use]
    pub fn closed() -> Arc<Self> {
        Arc::new(Self {
            closed: true,
            ..Self::default()
        })
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        // Plain data; a panic elsewhere leaves it usable.
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Sets the function called after every new question.
    pub fn set_waker(&self, waker: ConflictWaker) {
        *self.waker.lock().unwrap_or_else(PoisonError::into_inner) = Some(waker);
    }

    /// The questions asked since the last call.
    pub fn take_new(&self) -> Vec<Conflict> {
        std::mem::take(&mut self.lock().fresh)
    }

    /// Answers a question. Returns `false` when no job waits on that id.
    pub fn answer(&self, id: ConflictId, answer: ConflictAnswer) -> bool {
        let sender = self.lock().waiting.remove(&id);
        match sender {
            Some(sender) => sender.send(answer).is_ok(),
            None => false,
        }
    }

    /// Whether a job waits on an answer right now.
    #[must_use]
    pub fn is_waiting(&self, id: ConflictId) -> bool {
        self.lock().waiting.contains_key(&id)
    }

    /// Asks about `target` on behalf of `job` and waits for the answer:
    /// `source` is what would land there, and `details` what the dialogue
    /// shows — the two sides, the name *Keep both* would give, the
    /// conflict's place among the job's and how many follow it (for "do
    /// the same for the remaining"). The job's progress says it is waiting
    /// meanwhile. A question dropped unanswered (the application went
    /// away) is a `Cancel`.
    pub async fn ask(
        &self,
        job: &JobCtx,
        source: &Location,
        target: &Location,
        details: ConflictDetails,
    ) -> ConflictAnswer {
        let name = name_of(target);
        let message = format!("{name} exists; waiting");
        self.wait(job, message, |id| Conflict {
            id,
            job: job.id,
            source: source.clone(),
            target: target.clone(),
            existing: details.existing,
            incoming: details.incoming,
            proposed: details
                .proposed
                .unwrap_or_else(|| types::numbered_name(&name, 2)),
            position: details.position,
            remaining: details.remaining,
            failure: None,
        })
        .await
        .unwrap_or(ConflictAnswer::once(Resolution::Cancel))
    }

    /// Asks what is to become of `item`, which failed, and waits for the
    /// answer or for the job to be cancelled, which is a `Cancel` as well.
    pub async fn ask_failed(
        &self,
        job: &JobCtx,
        item: &Location,
        failure: Failure,
    ) -> FailedAnswer {
        let message = format!("{}: {}; waiting", name_of(item), failure.reason);
        let answer = self.wait(job, message, |id| Conflict {
            id,
            job: job.id,
            source: item.clone(),
            target: item.clone(),
            existing: ConflictSide::default(),
            incoming: ConflictSide::default(),
            proposed: String::new(),
            position: None,
            remaining: 0,
            failure: Some(failure),
        });
        tokio::select! {
            answer = answer => answer.map_or(FailedAnswer::Cancel, FailedAnswer::from),
            () = job.cancel.cancelled() => FailedAnswer::Cancel,
        }
    }

    /// Puts a question to the application and waits for its answer; `None`
    /// when it was dropped unanswered.
    async fn wait(
        &self,
        job: &JobCtx,
        message: String,
        question: impl FnOnce(ConflictId) -> Conflict,
    ) -> Option<ConflictAnswer> {
        if self.closed {
            warn!(job = %job.id, message, "a job asks, and nobody here can answer; it ends");
            return None;
        }
        let (tx, rx) = oneshot::channel();
        let asked = {
            let mut inner = self.lock();
            inner.next += 1;
            let id = ConflictId(inner.next);
            inner.waiting.insert(id, tx);
            inner.fresh.push(question(id));
            Asked {
                conflicts: self,
                id,
            }
        };
        job.progress.report(Progress::Message(message));
        let waker = self
            .waker
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some(wake) = waker {
            wake();
        }
        debug!(%asked.id, "a job asks and waits");
        rx.await.ok()
    }
}

/// A question whose job waits. Once the job does not, because it was
/// cancelled, the application has nothing to ask any more.
struct Asked<'a> {
    conflicts: &'a Conflicts,
    id: ConflictId,
}

impl Drop for Asked<'_> {
    fn drop(&mut self) {
        let mut inner = self.conflicts.lock();
        inner.waiting.remove(&self.id);
        inner.fresh.retain(|conflict| conflict.id != self.id);
    }
}

/// The last component of a location, lossy.
#[must_use]
pub fn name_of(loc: &Location) -> String {
    loc.path.file_name().map_or_else(
        || loc.path.to_string(),
        |n| String::from_utf8_lossy(n).into_owned(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::JobRunner;

    /// A question about a failed item is answered like every other, and
    /// goes with the job when that is cancelled.
    #[test]
    fn a_failed_item_is_asked_about_until_the_job_is_cancelled() {
        let runner = JobRunner::new();
        let conflicts = Arc::clone(runner.conflicts());
        let (tx, rx) = std::sync::mpsc::channel();
        let job = runner.spawn_named("copy", {
            let conflicts = Arc::clone(&conflicts);
            move |job| async move {
                let item = Location::new(types::ProviderId("local"), "/a/b.txt");
                for _ in 0..2 {
                    let failure = Failure {
                        step: types::FailedStep::Copy,
                        reason: "no".into(),
                    };
                    let answer = conflicts.ask_failed(&job, &item, failure).await;
                    let _ = tx.send(answer);
                }
                Ok(())
            }
        });
        let next = || {
            for _ in 0..1000 {
                if let Some(conflict) = conflicts.take_new().pop() {
                    return conflict;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            panic!("no question");
        };
        let first = next();
        assert_eq!(first.source.path.to_string(), "/a/b.txt");
        assert_eq!(first.failure.map(|f| f.reason).as_deref(), Some("no"));
        assert!(conflicts.answer(first.id, FailedAnswer::SkipAll.into()));
        assert_eq!(rx.recv().ok(), Some(FailedAnswer::SkipAll));

        let second = next();
        assert!(conflicts.is_waiting(second.id));
        job.cancel.cancel();
        for _ in 0..1000 {
            if !conflicts.is_waiting(second.id) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("the question outlived its job");
    }
}
