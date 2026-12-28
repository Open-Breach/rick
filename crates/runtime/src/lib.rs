//! The job system: Rick's single `tokio` runtime, the [`JobRunner`] and the
//! [`compute`] pool. A plugin has a copy of this crate, with a runtime of one
//! thread ([`be_a_guest`]).
//!
//! No other crate spawns threads. Every long operation is a job: a future
//! started through [`JobRunner::spawn`] that receives a [`JobCtx`] with its
//! [`CancelToken`](types::CancelToken) and a [`ProgressSink`], and whose
//! caller holds a [`JobHandle`] with the cancel token, a `watch` receiver for
//! progress and a `oneshot` receiver for the result. CPU-bound work inside a
//! job goes through [`compute::run`] so the runtime's worker threads stay free
//! for I/O.
//!
//! ```
//! use runtime::JobRunner;
//! use types::{Error, Progress};
//!
//! let runner = JobRunner::new();
//! let handle = runner.spawn(|ctx| async move {
//!     for done in 1..=3 {
//!         if ctx.cancel.is_cancelled() {
//!             return Err(Error::Cancelled);
//!         }
//!         let doubled = runtime::compute::run(move || done * 2).await;
//!         ctx.progress.report(Progress::Items { done, total: Some(3) });
//!         let _ = doubled;
//!     }
//!     Ok::<_, Error>("listed")
//! });
//! let result = runtime::block_on(handle.result);
//! assert!(matches!(result, Ok(Ok("listed"))));
//! ```

#![forbid(unsafe_code)]

use std::future::Future;
use std::sync::OnceLock;

pub mod compute;
mod conflict;
mod job;
mod prompt;

pub use conflict::{ConflictWaker, Conflicts, name_of};
pub use job::{
    HostedJob, JobControls, JobCtx, JobEvent, JobHandle, JobRunner, JobTable, JobTitle,
    PROGRESS_EVERY, PauseGate, ProgressSink,
};
pub use prompt::{PromptWaker, Prompts};
/// Re-exported so callers can name the channel types in [`JobHandle`] and
/// [`JobRunner::with_events`] without depending on `tokio` themselves.
pub use tokio::sync::{mpsc, oneshot, watch};
/// Re-exported beside [`JobTitle`], which carries it.
pub use types::JobKind;

static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();

/// Runs a closure on a pool that is not this crate's.
pub type Pool = Box<dyn Fn(Box<dyn FnOnce() + Send>) + Send + Sync>;

/// How a copy of this crate that is a guest in Rick's process runs:
/// a plugin carries its own copy, and its threads should not add up to a
/// second Rick ([`be_a_guest`]).
pub struct Guest {
    /// The name of the runtime's one thread.
    pub thread_name: &'static str,
    /// Where [`blocking`] runs its closures.
    pub blocking: Pool,
    /// Where [`compute::run`] runs its closures.
    pub compute: Pool,
}

impl std::fmt::Debug for Guest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Guest")
            .field("thread_name", &self.thread_name)
            .finish_non_exhaustive()
    }
}

static GUEST: OnceLock<Guest> = OnceLock::new();

/// Makes this copy of the crate a guest: its runtime has one thread, started
/// on first use, and [`blocking`] and [`compute::run`] work on the pools of
/// `guest`. `false`, and nothing changed, when the runtime has started or
/// the copy is a guest already: then this is no copy of its own.
#[must_use]
pub fn be_a_guest(guest: Guest) -> bool {
    RUNTIME.get().is_none() && GUEST.set(guest).is_ok()
}

fn runtime() -> &'static tokio::runtime::Runtime {
    RUNTIME.get_or_init(|| {
        let mut builder = tokio::runtime::Builder::new_multi_thread();
        match GUEST.get() {
            Some(guest) => builder.worker_threads(1).thread_name(guest.thread_name),
            None => builder.thread_name("rick-rt"),
        };
        // Time for the jobs' timeouts and polls; I/O for the sockets of what
        // runs here, in a plugin those of its network provider.
        let built = builder.enable_time().enable_io().build();
        // A process whose only runtime cannot start has nothing to run; this
        // is a startup failure of the host, not user data or filesystem
        // state, so it is the one place the kernel may stop.
        #[allow(clippy::expect_used)]
        built.expect("the tokio runtime could not be started")
    })
}

/// A handle to the process-wide `tokio` runtime, created on first use.
///
/// # Panics
///
/// Panics if the host refuses to start the runtime's threads on first use;
/// Rick cannot run without them.
#[must_use]
pub fn handle() -> tokio::runtime::Handle {
    runtime().handle().clone()
}

/// Runs `work` on the runtime's pool for blocking calls, a guest's on the
/// host's, and resolves with its result.
///
/// # Errors
///
/// [`Lost`] when `work` panicked.
pub async fn blocking<T, F>(work: F) -> Result<T, Lost>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    let Some(guest) = GUEST.get() else {
        return handle().spawn_blocking(work).await.map_err(|_| Lost);
    };
    let (tx, rx) = oneshot::channel();
    (guest.blocking)(Box::new(move || {
        // The receiver may be gone; the work is done either way.
        let _ = tx.send(work());
    }));
    rx.await.map_err(|_| Lost)
}

/// The closure given to [`blocking`] panicked, so there is no result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lost;

impl std::fmt::Display for Lost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a blocking task panicked")
    }
}

impl std::error::Error for Lost {}

/// Runs a future to completion on the process-wide runtime, blocking the
/// calling thread.
///
/// # Panics
///
/// Panics when called from inside the runtime, that is from within a job or
/// another `block_on`; a job awaits instead.
pub fn block_on<F: Future>(future: F) -> F::Output {
    runtime().block_on(future)
}
