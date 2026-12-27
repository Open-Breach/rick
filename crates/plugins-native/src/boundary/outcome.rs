//! What an action of a plugin led to: a job, something to undo or to show,
//! or a form or a text that comes later.

use std::sync::Arc;

use ext::{
    ActionOutcome, Compare, Continuation, FormLater, JobRunner, Selector, TextLater, UndoCommand,
    View,
};
use plugin_abi::args::{Args, Fault};
use plugin_abi::contract::{
    COMPARE_RESULT, Call, LATER_FORM, LATER_TEXT, OUTCOME, REST_RUN, SELECT_MATCHES, UNDO_REDO,
    UNDO_UNDO,
};
use plugin_abi::link::{Remote, Said};
use types::{Error, JobId};

use super::console::Terminal;
use super::jobs::Jobs;

/// Reads what an action, or the rest of one, led to.
pub(super) fn outcome(mut answer: Args<'_>) -> Result<ActionOutcome, Fault> {
    let missing = || Fault::Failed(Error::Unsupported("the plugin did not say what it started"));
    Ok(match answer.name("outcome", &OUTCOME)? {
        "started" => {
            let id = answer.uint("job").ok_or_else(missing)?;
            ActionOutcome::Started(JobId(id))
        }
        "console" => {
            let console = Terminal::new(answer.object("console")?);
            ActionOutcome::View(View::Console(Arc::new(console)))
        }
        "undoable" => {
            let mut undo = answer.record("undo")?;
            ActionOutcome::Undoable(Box::new(Step {
                label: undo.some_text("label")?.to_owned(),
                step: undo.object("object")?,
            }))
        }
        "compare" => ActionOutcome::View(View::Compare(compare(answer.record("compare")?)?)),
        "navigate" => ActionOutcome::Navigate(answer.location("navigate")?.clone()),
        "select" => ActionOutcome::Select(selector(answer.record("select")?)?),
        "later" => ActionOutcome::Later(later(&answer.object("later")?)?),
        "text" => ActionOutcome::Text(text(&answer.object("text")?)?),
        _ => ActionOutcome::Done,
    })
}

/// A step of a plugin on the undo stack.
struct Step {
    label: String,
    step: Remote,
}

impl Step {
    fn run(&self, call: &'static Call, jobs: &JobRunner) -> Result<(), Error> {
        let jobs = Arc::new(Jobs(jobs.clone()));
        Ok(self
            .step
            .call(call, |args| args.object("jobs", jobs), |_| Ok(()))?)
    }
}

impl UndoCommand for Step {
    fn undo(&self, jobs: &JobRunner) -> Result<(), Error> {
        self.run(&UNDO_UNDO, jobs)
    }

    fn redo(&self, jobs: &JobRunner) -> Result<(), Error> {
        self.run(&UNDO_REDO, jobs)
    }

    fn label(&self) -> String {
        self.label.clone()
    }
}

/// The rows `record` stands for. One the plugin does not answer for is not
/// selected.
fn selector(mut record: Args<'_>) -> Result<Selector, Fault> {
    let rows = record.object("object")?;
    Ok(Selector {
        replace: record.bool("replace"),
        matches: Arc::new(move |entry| {
            let yes = rows.call(
                &SELECT_MATCHES,
                |args| args.entries("entry", std::slice::from_ref(entry)),
                |answer| Ok(answer.bool("yes")),
            );
            yes.unwrap_or(false)
        }),
    })
}

/// The comparison `record` describes, which is there once the plugin has
/// computed it. Like at home it stays empty when the job that computes it
/// is cancelled.
fn compare(mut record: Args<'_>) -> Result<Arc<Compare>, Fault> {
    let compare = Compare::pending(
        record.some_text("title")?,
        record.some_text("left")?,
        record.some_text("right")?,
    );
    let shown = Arc::clone(&compare);
    let hear = move |said: Said<'_>| match said {
        Said::Done(mut args) => shown.finish_as(match args.compared() {
            Ok(result) => result,
            Err(fault) => Err(fault.to_string()),
        }),
        Said::Failed(fault) => tracing::debug!(%fault, "a comparison without a result"),
        Said::Item(_) | Said::Progress(_) => {}
    };
    let ((), asking) = record
        .object("object")?
        .start(&COMPARE_RESULT, |_| {}, |_| Ok(()), hear)?;
    // It ends with the plugin's job, or once the plugin forgets it.
    asking.detach();
    Ok(compare)
}

/// The form a job of the plugin brings.
fn later(form: &Remote) -> Result<FormLater, Fault> {
    let (arrived, later) = FormLater::channel();
    let mut arrived = Some(arrived);
    let hear = move |said: Said<'_>| {
        let read = |mut args: Args<'_>| {
            if !args.given("form") {
                return Ok(None);
            }
            let label = args.some_text("label")?.to_owned();
            let rest = args.object("rest")?;
            let then = Continuation::new(label, move |values| {
                Ok(rest.call(
                    &REST_RUN,
                    |args| match &values {
                        Some(values) => args.values("values", values),
                        None => args.nothing("values"),
                    },
                    outcome,
                )?)
            });
            Ok::<_, Fault>(Some((args.form("form")?, then)))
        };
        let said = match said {
            Said::Done(args) => read(args),
            Said::Failed(fault) => Err(fault),
            Said::Item(_) | Said::Progress(_) => return,
        };
        // Dropped without a form, it tells that none comes.
        let arrived = arrived.take();
        match said {
            Ok(Some(form)) => {
                if let Some(arrived) = arrived {
                    let _ = arrived.send(form);
                }
            }
            Ok(None) => {}
            Err(fault) => tracing::warn!(%fault, "a form of a plugin did not arrive"),
        }
    };
    let ((), asking) = form.start(&LATER_FORM, |_| {}, |_| Ok(()), hear)?;
    asking.detach();
    Ok(later)
}

/// The text the plugin reads.
fn text(text: &Remote) -> Result<TextLater, Fault> {
    let (arrived, later) = TextLater::channel();
    let mut arrived = Some(arrived);
    let hear = move |said: Said<'_>| {
        let said = match said {
            Said::Done(args) if args.given("text") => args.some_text("title").and_then(|title| {
                let text = args.some_text("text")?;
                Ok(Some((title.to_owned(), text.to_owned())))
            }),
            Said::Done(_) => Ok(None),
            Said::Failed(fault) => Err(fault),
            Said::Item(_) | Said::Progress(_) => return,
        };
        // Dropped without a text, it tells that none comes.
        if let Some(arrived) = arrived.take()
            && let Some(said) = said.map_err(Error::from).transpose()
        {
            let _ = arrived.send(said);
        }
    };
    let ((), asking) = text.start(&LATER_TEXT, |_| {}, |_| Ok(()), hear)?;
    asking.detach();
    Ok(later)
}
