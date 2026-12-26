//! The plugin's jobs in Rick's list.
//!
//! The plugin runs a job itself. Rick gives it its id and shows it, so it
//! gets an object that stands for the job: following it is one started call,
//! `job.run`, whose events are the job's progress and its end.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ext::runtime::{HostedJob, JobControls, JobTable};
use ext::{JobRunner, JobTitle};
use plugin_abi::args::{Args, Fault, Pack};
use plugin_abi::contract::{Call, JOB_PAUSE, JOB_RUN, JOBS_START};
use plugin_abi::link::{Object, Remote, Started, noting};
use types::{Error, JobId, Progress};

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
}

#[derive(Default)]
struct Now {
    /// Said before anyone listened.
    progress: Option<Progress>,
    end: Option<Result<(), Fault>>,
    ended: bool,
    followed: bool,
    follower: Option<Started>,
}

impl Shared {
    fn now(&self) -> MutexGuard<'_, Now> {
        self.now.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn end(&self, end: Result<(), Fault>) {
        let mut now = self.now();
        now.ended = true;
        match now.follower.take() {
            Some(follower) => tell_end(follower, end),
            None => now.end = Some(end),
        }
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
        // The job's own flag is set where Rick cancels: a task that did it
        // might have to wait for the job itself.
        let controls = self.controls.clone();
        follower.on_cancel(move || controls.cancel());
        now.follower = Some(follower);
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
        let ended = self.0.now().ended;
        if !ended {
            self.0
                .end(Err(Fault::Panicked("the job panicked".to_owned())));
        }
    }
}
