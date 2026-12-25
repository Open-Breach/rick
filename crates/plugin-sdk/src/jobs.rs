//! The plugin's jobs in Rick's list.
//!
//! The plugin runs a job itself. Rick gives it its id and shows it, so it
//! gets an object that stands for the job: following it is one started call,
//! `job.run`, whose events are the job's progress and its end.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ext::runtime::{self, HostedJob, JobControls, JobTable};
use ext::{JobRunner, JobTitle};
use plugin_abi::args::{Args, Fault, Pack};
use plugin_abi::contract::{Call, JOB_PAUSE, JOB_RUN, JOBS_START};
use plugin_abi::link::{Object, Remote, Started, noting};
use types::{CancelToken, Error, JobId, Progress};

/// A runner whose jobs stand in `list`, a list of jobs Rick lent.
pub(crate) fn runner(list: Remote) -> JobRunner {
    JobRunner::hosted(Arc::new(List(list)))
}

struct List(Remote);

impl JobTable for List {
    fn start(
        &self,
        title: JobTitle,
        pausable: bool,
        controls: JobControls,
    ) -> Result<(JobId, Box<dyn HostedJob>), Error> {
        if noting() {
            return Err(Error::Unsupported("no job can be started from here"));
        }
        let shared = Arc::new(Shared::default());
        let job = Arc::new(Job {
            shared: Arc::clone(&shared),
            controls,
        });
        let id = self.0.call(
            &JOBS_START,
            |args| {
                args.text("title", title.text);
                args.named("kind", title.kind);
                args.bool("pausable", pausable);
                args.object("job", job);
            },
            |answer| Ok(JobId(answer.uint("id").unwrap_or(0))),
        )?;
        Ok((id, Box::new(Row(shared))))
    }
}

/// What both ends of a job share: the task that runs it, and Rick, which
/// may start to follow it before or after it began, or ended.
#[derive(Default)]
struct Shared {
    now: Mutex<Now>,
    /// Fires at the end.
    over: CancelToken,
}

#[derive(Default)]
struct Now {
    /// Said before anyone listened.
    progress: Option<Progress>,
    end: Option<Result<(), Fault>>,
    followed: bool,
    follower: Option<Started>,
}

impl Shared {
    fn now(&self) -> MutexGuard<'_, Now> {
        self.now.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn end(&self, end: Result<(), Fault>) {
        let mut now = self.now();
        match now.follower.take() {
            Some(follower) => tell_end(follower, end),
            None => now.end = Some(end),
        }
        drop(now);
        self.over.cancel();
    }
}

fn tell_end(follower: Started, end: Result<(), Fault>) {
    match end {
        Ok(()) => follower.done(|_| {}),
        Err(fault) => follower.failed(fault),
    }
}

/// The job as Rick sees it.
struct Job {
    shared: Arc<Shared>,
    controls: JobControls,
}

impl Object for Job {
    fn call(&self, call: &'static Call, args: Args<'_>, _: &mut Pack<'_>) -> Result<(), Fault> {
        if call.name != JOB_PAUSE.name {
            return Err(Fault::UnknownCall);
        }
        self.controls.set_paused(args.bool("paused"));
        Ok(())
    }

    fn start(
        &self,
        call: &'static Call,
        _: Args<'_>,
        _: &mut Pack<'_>,
        follower: Started,
    ) -> Result<(), Fault> {
        if call.name != JOB_RUN.name {
            return Err(Fault::UnknownCall);
        }
        let mut now = self.shared.now();
        now.followed = true;
        if let Some(progress) = now.progress.take() {
            follower.progress(&progress);
        }
        if let Some(end) = now.end.take() {
            tell_end(follower, end);
            return Ok(());
        }
        let cancel = follower.cancel().clone();
        now.follower = Some(follower);
        drop(now);
        let over = self.shared.over.clone();
        let controls = self.controls.clone();
        runtime::handle().spawn(async move {
            tokio::select! {
                () = cancel.cancelled() => controls.cancel(),
                () = over.cancelled() => {}
            }
        });
        Ok(())
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        // Given back without a look at it: nobody could ever stop it.
        if !self.shared.now().followed {
            self.controls.cancel();
        }
    }
}

/// The job as the plugin's runner reports to it.
struct Row(Arc<Shared>);

impl HostedJob for Row {
    fn progress(&mut self, progress: Progress) {
        let mut now = self.0.now();
        match &now.follower {
            Some(follower) => follower.progress(&progress),
            None => now.progress = Some(progress),
        }
    }

    fn finished(self: Box<Self>, result: Result<(), Error>) {
        self.0.end(result.map_err(Fault::Failed));
    }
}

impl Drop for Row {
    fn drop(&mut self) {
        if !self.0.over.is_cancelled() {
            self.0
                .end(Err(Fault::Panicked("the job panicked".to_owned())));
        }
    }
}
