//! The plugin's jobs in Rick's list.
//!
//! The plugin runs a job itself. Rick gives it its id and shows it, so it
//! gets an object that stands for the job: following it is one started call,
//! `job.run`, whose events are the job's progress, what it asks about names
//! that are taken, and its end.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ext::runtime::{HostedJob, JobControls, JobTable};
use ext::{Conflicts, JobRunner, JobTitle};
use plugin_abi::args::{Args, Fault, Pack};
use plugin_abi::contract::{Call, JOB_ANSWER, JOB_PAUSE, JOB_RUN, JOBS_START, RESOLUTION};
use plugin_abi::link::{Object, Remote, Started, noting};
use types::{
    Conflict, ConflictAnswer, ConflictId, ConflictSide, Error, JobId, Progress, Resolution,
};

/// A runner whose jobs stand in `list`, a list of jobs Rick lent.
pub(crate) fn runner(list: Remote) -> JobRunner {
    JobRunner::hosted(Arc::new(List::new(list)))
}

/// The jobs that run, by their id.
type Rows = Arc<Mutex<HashMap<JobId, Arc<Shared>>>>;

struct List {
    rick: Remote,
    rows: Rows,
    conflicts: Arc<Conflicts>,
}

impl List {
    fn new(rick: Remote) -> Self {
        let rows = Rows::default();
        let conflicts = if rick.link().protocol() < JOB_ANSWER.since {
            Conflicts::closed()
        } else {
            Conflicts::new()
        };
        let (asked, of) = (Arc::downgrade(&conflicts), Arc::clone(&rows));
        conflicts.set_waker(Arc::new(move || {
            let Some(conflicts) = asked.upgrade() else {
                return;
            };
            for question in conflicts.take_new() {
                let row = lock(&of).get(&question.job).cloned();
                match row {
                    // What is to become of an item that failed is asked by
                    // Rick's own operations only.
                    Some(row) if question.failure.is_none() => row.ask(&conflicts, question),
                    _ => give_up(&conflicts, question.id),
                }
            }
        }));
        Self {
            rick,
            rows,
            conflicts,
        }
    }
}

fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Nobody can be asked: the job is to end.
fn give_up(conflicts: &Conflicts, question: ConflictId) {
    conflicts.answer(question, ConflictAnswer::once(Resolution::Cancel));
}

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
            conflicts: Arc::clone(&self.conflicts),
        });
        let id = self.rick.call(
            &JOBS_START,
            |args| {
                args.text("title", title.text);
                args.named("kind", title.kind);
                args.bool("pausable", pausable);
                args.object("job", job);
            },
            |answer| Ok(JobId(answer.uint("id").unwrap_or(0))),
        )?;
        lock(&self.rows).insert(id, Arc::clone(&shared));
        let rows = Arc::clone(&self.rows);
        Ok((id, Box::new(Row { id, shared, rows })))
    }

    fn conflicts(&self) -> Arc<Conflicts> {
        Arc::clone(&self.conflicts)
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
    questions: Vec<Conflict>,
    end: Option<Result<(), Fault>>,
    ended: bool,
    followed: bool,
    follower: Option<Started>,
}

impl Shared {
    fn now(&self) -> MutexGuard<'_, Now> {
        lock(&self.now)
    }

    fn ask(&self, conflicts: &Conflicts, question: Conflict) {
        let mut now = self.now();
        let told = match &now.follower {
            Some(follower) => tell_question(follower, &question),
            None => {
                now.questions.push(question);
                return;
            }
        };
        drop(now);
        if let Err(fault) = told {
            tracing::warn!(%fault, "a job cannot ask about a name");
            give_up(conflicts, question.id);
        }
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

fn tell_question(follower: &Started, question: &Conflict) -> Result<(), Fault> {
    let side = |pack: &mut Pack<'_>, side: &ConflictSide| {
        pack.bool("is_dir", side.is_dir);
        if let Some(size) = side.size {
            pack.uint("size", size);
        }
        if let Some(modified) = side.modified {
            pack.time("modified", modified);
        }
    };
    follower.item(|item| {
        item.uint("question", question.id.0);
        item.own_location("source", question.source.clone());
        item.own_location("target", question.target.clone());
        item.record("existing", |pack| side(pack, &question.existing));
        item.record("incoming", |pack| side(pack, &question.incoming));
        item.text("proposed", question.proposed.clone());
        if let Some((position, of)) = question.position {
            item.uint("position", position);
            item.uint("of", of);
        }
        item.uint("remaining", question.remaining);
    })
}

/// The job as Rick sees it.
struct Job {
    shared: Arc<Shared>,
    controls: JobControls,
    conflicts: Arc<Conflicts>,
}

impl Job {
    fn answer(&self, args: &Args<'_>) -> Result<(), Fault> {
        let question = args.uint("question").unwrap_or(0);
        let resolution = match args.name("resolution", &RESOLUTION)? {
            "skip" => Resolution::Skip,
            "overwrite" => Resolution::Overwrite,
            "rename" => Resolution::Rename(args.some_text("name")?.to_owned()),
            _ => Resolution::Cancel,
        };
        let answer = ConflictAnswer {
            resolution,
            apply_to_all: args.bool("all"),
        };
        // A job that was cancelled meanwhile waits for none.
        self.conflicts.answer(ConflictId(question), answer);
        Ok(())
    }
}

impl Object for Job {
    fn call(&self, call: &'static Call, args: Args<'_>, _: &mut Pack<'_>) -> Result<(), Fault> {
        if call.name == JOB_ANSWER.name {
            return self.answer(&args);
        }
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
        let questions = std::mem::take(&mut now.questions);
        drop(now);
        for question in questions {
            self.shared.ask(&self.conflicts, question);
        }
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
struct Row {
    id: JobId,
    shared: Arc<Shared>,
    rows: Rows,
}

impl HostedJob for Row {
    fn progress(&mut self, progress: Progress) {
        let mut now = self.shared.now();
        match &now.follower {
            Some(follower) => follower.progress(&progress),
            None => now.progress = Some(progress),
        }
    }

    fn finished(self: Box<Self>, result: Result<(), Error>) {
        self.shared.end(result.map_err(Fault::Failed));
    }
}

impl Drop for Row {
    fn drop(&mut self) {
        lock(&self.rows).remove(&self.id);
        let ended = self.shared.now().ended;
        if !ended {
            self.shared
                .end(Err(Fault::Panicked("the job panicked".to_owned())));
        }
    }
}
