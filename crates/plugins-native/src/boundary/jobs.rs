//! The jobs of a plugin in Rick's list.

use std::time::Duration;

use ext::runtime::oneshot;
use ext::{JobCtx, JobRunner, JobTitle};
use futures::StreamExt as _;
use futures::stream::FuturesUnordered;
use plugin_abi::args::{Args, Fault, Pack, missing};
use plugin_abi::contract::{Call, JOB_ANSWER, JOB_PAUSE, JOB_RUN, JOBS_START};
use plugin_abi::link::{Object, Remote, Said};
use tokio::sync::mpsc;
use types::{ConflictAnswer, ConflictDetails, ConflictSide, Error, Location, Resolution};

/// How long a cancelled job may take to say its last word.
const LAST_WORD: Duration = Duration::from_secs(10);

/// Rick's list of jobs, lent to a plugin.
pub(super) struct Jobs(pub(super) JobRunner);

impl Object for Jobs {
    fn call(
        &self,
        call: &'static Call,
        mut args: Args<'_>,
        answer: &mut Pack<'_>,
    ) -> Result<(), Fault> {
        if call.name != JOBS_START.name {
            return Err(Fault::UnknownCall);
        }
        let title = JobTitle::new(args.some_text("title")?, args.named("kind")?);
        let job = args.object("job")?;
        let pausable = args.bool("pausable");
        let row = self
            .0
            .spawn_remote(title, pausable, LAST_WORD, |ctx| follow(job, ctx));
        answer.uint("id", row.id.0);
        Ok(())
    }
}

/// What a job of a plugin asks about a name that is taken.
struct Question {
    number: u64,
    source: Location,
    target: Location,
    details: ConflictDetails,
}

impl Question {
    fn read(mut item: Args<'_>) -> Result<Self, Fault> {
        let side = |of: Args<'_>| ConflictSide {
            is_dir: of.bool("is_dir"),
            size: of.uint("size"),
            modified: of.time("modified"),
        };
        Ok(Self {
            number: item.uint("question").ok_or_else(|| missing("question"))?,
            source: item.location("source")?.clone(),
            target: item.location("target")?.clone(),
            details: ConflictDetails {
                existing: side(item.record("existing")?),
                incoming: side(item.record("incoming")?),
                proposed: Some(item.some_text("proposed")?.to_owned()),
                position: item.uint("position").zip(item.uint("of")),
                remaining: item.uint("remaining").unwrap_or(0),
            },
        })
    }

    /// Asks the user, as a job of Rick does.
    async fn ask(self, ctx: &JobCtx) -> (u64, ConflictAnswer) {
        let (source, target) = (&self.source, &self.target);
        let answer = ctx.conflicts.ask(ctx, source, target, self.details).await;
        (self.number, answer)
    }
}

fn answer(job: &Remote, question: u64, answer: &ConflictAnswer) {
    let told = job.call(
        &JOB_ANSWER,
        |args| {
            args.uint("question", question);
            let resolution = match &answer.resolution {
                Resolution::Skip => "skip",
                Resolution::Overwrite => "overwrite",
                Resolution::Rename(name) => {
                    args.text("name", name.clone());
                    "rename"
                }
                Resolution::Cancel => "cancel",
            };
            args.name("resolution", resolution);
            args.bool("all", answer.apply_to_all);
        },
        |_| Ok(()),
    );
    if let Err(fault) = told {
        tracing::warn!(%fault, "a job of a plugin did not take an answer");
    }
}

/// Follows a job of the plugin to its end.
async fn follow(job: Remote, mut ctx: JobCtx) -> Result<(), Error> {
    let (over, mut end) = oneshot::channel();
    let mut over = Some(over);
    let progress = ctx.progress.clone();
    let (ask, mut asked) = mpsc::unbounded_channel();
    let hear = move |said: Said<'_>| {
        let result = match said {
            Said::Progress(now) => return progress.report(now),
            Said::Item(item) => match Question::read(item) {
                Ok(question) => return drop(ask.send(question)),
                // The job would wait for an answer to what nobody read.
                Err(fault) => Err(fault),
            },
            Said::Done(_) => Ok(()),
            Said::Failed(fault) => Err(fault),
        };
        if let Some(over) = over.take() {
            let _ = over.send(result);
        }
    };
    let ((), asking) = job.start(&JOB_RUN, |_| {}, |_| Ok(()), hear)?;
    let mut cancelled = false;
    let asker = ctx.clone();
    let mut questions = FuturesUnordered::new();
    loop {
        tokio::select! {
            biased;
            end = &mut end => {
                return end.unwrap_or(Err(Fault::Failed(Error::Cancelled))).map_err(Error::from);
            }
            () = ctx.cancel.cancelled(), if !cancelled => {
                cancelled = true;
                // Nobody waits for the answers any more.
                questions.clear();
                asking.cancel();
            }
            Some(question) = asked.recv(), if !cancelled => questions.push(question.ask(&asker)),
            Some((question, said)) = questions.next() => answer(&job, question, &said),
            paused = ctx.pause.changed() => {
                let told = job.call(&JOB_PAUSE, |args| args.bool("paused", paused), |_| Ok(()));
                if let Err(fault) = told {
                    tracing::warn!(%fault, "a job of a plugin was not paused");
                }
            }
        }
    }
}
