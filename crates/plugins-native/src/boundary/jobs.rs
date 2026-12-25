//! The jobs of a plugin in Rick's list.

use std::time::Duration;

use ext::runtime::oneshot;
use ext::{JobCtx, JobRunner, JobTitle};
use plugin_abi::args::{Args, Fault, Pack};
use plugin_abi::contract::{Call, JOB_PAUSE, JOB_RUN, JOBS_START};
use plugin_abi::link::{Object, Remote, Said};
use types::Error;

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

/// Follows a job of the plugin to its end.
async fn follow(job: Remote, mut ctx: JobCtx) -> Result<(), Error> {
    let (over, mut end) = oneshot::channel();
    let mut over = Some(over);
    let progress = ctx.progress.clone();
    let hear = move |said: Said<'_>| {
        let result = match said {
            Said::Progress(now) => return progress.report(now),
            Said::Item(_) => return,
            Said::Done(_) => Ok(()),
            Said::Failed(fault) => Err(fault),
        };
        if let Some(over) = over.take() {
            let _ = over.send(result);
        }
    };
    let ((), asking) = job.start(&JOB_RUN, |_| {}, |_| Ok(()), hear)?;
    let mut cancelled = false;
    loop {
        tokio::select! {
            biased;
            end = &mut end => {
                return end.unwrap_or(Err(Fault::Failed(Error::Cancelled))).map_err(Error::from);
            }
            () = ctx.cancel.cancelled(), if !cancelled => {
                cancelled = true;
                asking.cancel();
            }
            paused = ctx.pause.changed() => {
                let told = job.call(&JOB_PAUSE, |args| args.bool("paused", paused), |_| Ok(()));
                if let Err(fault) = told {
                    tracing::warn!(%fault, "a job of a plugin was not paused");
                }
            }
        }
    }
}
