//! What an action led to, and what Rick then asks of it: to undo it, for
//! the result of a comparison, for a form that comes later.

use std::sync::{Arc, Mutex, PoisonError};

use ext::{
    ActionOutcome, Compare, Continuation, FormLater, Selector, TextLater, UndoCommand, View,
};
use plugin_abi::args::{Args, Fault, Pack};
use plugin_abi::contract::{
    COMPARE_RESULT, Call, LATER_FORM, LATER_TEXT, REST_RUN, SELECT_MATCHES, UNDO_REDO, UNDO_UNDO,
};
use plugin_abi::link::{Link, Object, Started};
use types::Error;

use crate::console::Terminal;
use crate::jobs;

/// Says what an action, or the rest of one, led to.
pub(crate) fn outcome(
    link: &Arc<Link>,
    outcome: ActionOutcome,
    answer: &mut Pack<'_>,
) -> Result<(), Fault> {
    match outcome {
        ActionOutcome::Done => answer.name("outcome", "done"),
        ActionOutcome::Started(id) => {
            answer.name("outcome", "started");
            answer.uint("job", id.0);
        }
        ActionOutcome::View(View::Console(console)) => {
            answer.name("outcome", "console");
            answer.object_with("console", |number| Terminal::behind(link, number, console));
        }
        ActionOutcome::View(View::Compare(compare)) => {
            answer.name("outcome", "compare");
            answer.record("compare", |record| {
                record.text("title", compare.title.clone());
                record.text("left", compare.left.clone());
                record.text("right", compare.right.clone());
                record.object("object", Arc::new(Comparison(compare)));
            });
        }
        ActionOutcome::Undoable(command) => {
            answer.name("outcome", "undoable");
            answer.record("undo", |record| {
                record.text("label", command.label());
                record.object("object", Arc::new(Step(Mutex::new(Some(command)))));
            });
        }
        ActionOutcome::Later(later) => {
            answer.name("outcome", "later");
            answer.object("later", Arc::new(Later(Mutex::new(Some(later)))));
        }
        ActionOutcome::Navigate(to) => {
            answer.name("outcome", "navigate");
            answer.own_location("navigate", to);
        }
        ActionOutcome::Select(selector) => {
            answer.name("outcome", "select");
            answer.record("select", |record| {
                record.bool("replace", selector.replace);
                record.object("object", Arc::new(Selects(selector)));
            });
        }
        ActionOutcome::Text(later) => {
            answer.name("outcome", "text");
            answer.object("text", Arc::new(TextComes(Mutex::new(Some(later)))));
        }
        _ => {
            return Err(Fault::Failed(Error::Unsupported(
                "what the action led to cannot be shown yet",
            )));
        }
    }
    Ok(())
}

/// Takes what is in `of`, and lets go of it.
fn take<T>(of: &Mutex<Option<T>>) -> Option<T> {
    of.lock().unwrap_or_else(PoisonError::into_inner).take()
}

/// A step on Rick's undo stack.
struct Step(Mutex<Option<Box<dyn UndoCommand>>>);

impl Object for Step {
    fn call(&self, call: &'static Call, mut args: Args<'_>, _: &mut Pack<'_>) -> Result<(), Fault> {
        let run = if call.name == UNDO_UNDO.name {
            <dyn UndoCommand>::undo
        } else if call.name == UNDO_REDO.name {
            <dyn UndoCommand>::redo
        } else {
            return Err(Fault::UnknownCall);
        };
        let jobs = jobs::runner(args.object("jobs")?);
        // Out of the lock while it runs: it starts a job, and that asks Rick.
        let command = take(&self.0).ok_or(Error::Unsupported("the step is being undone"))?;
        let command = Back(&self.0, Some(command));
        match &command.1 {
            Some(command) => Ok(run(&**command, &jobs)?),
            None => Ok(()),
        }
    }
}

/// Puts a step back once it ran, however that ended.
struct Back<'a>(
    &'a Mutex<Option<Box<dyn UndoCommand>>>,
    Option<Box<dyn UndoCommand>>,
);

impl Drop for Back<'_> {
    fn drop(&mut self) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = self.1.take();
    }
}

/// What tells the rows an action wants selected.
struct Selects(Selector);

impl Object for Selects {
    fn call(
        &self,
        call: &'static Call,
        args: Args<'_>,
        answer: &mut Pack<'_>,
    ) -> Result<(), Fault> {
        if call.name != SELECT_MATCHES.name {
            return Err(Fault::UnknownCall);
        }
        answer.bool("yes", (self.0.matches)(&args.entry("entry")?));
        Ok(())
    }
}

struct Comparison(Arc<Compare>);

impl Object for Comparison {
    fn call(&self, _: &'static Call, _: Args<'_>, _: &mut Pack<'_>) -> Result<(), Fault> {
        Err(Fault::UnknownCall)
    }

    fn start(
        &self,
        call: &'static Call,
        _: Args<'_>,
        _: &mut Pack<'_>,
        asked: Started,
    ) -> Result<(), Fault> {
        if call.name != COMPARE_RESULT.name {
            return Err(Fault::UnknownCall);
        }
        self.0
            .on_finish(move |result| asked.done(|pack| pack.compared(result)));
        Ok(())
    }
}

struct Later(Mutex<Option<FormLater>>);

impl Object for Later {
    fn call(&self, _: &'static Call, _: Args<'_>, _: &mut Pack<'_>) -> Result<(), Fault> {
        Err(Fault::UnknownCall)
    }

    fn start(
        &self,
        call: &'static Call,
        _: Args<'_>,
        _: &mut Pack<'_>,
        asked: Started,
    ) -> Result<(), Fault> {
        if call.name != LATER_FORM.name {
            return Err(Fault::UnknownCall);
        }
        let later = take(&self.0).ok_or(Error::Unsupported("the form was asked for before"))?;
        asked.answer_with(async { Ok(later.wait().await) }, |pack, arrived| {
            if let Some((form, then)) = arrived {
                pack.form("form", form);
                pack.text("label", then.label().to_owned());
                pack.object("rest", Arc::new(Rest(then)));
            }
        });
        Ok(())
    }
}

struct TextComes(Mutex<Option<TextLater>>);

impl Object for TextComes {
    fn call(&self, _: &'static Call, _: Args<'_>, _: &mut Pack<'_>) -> Result<(), Fault> {
        Err(Fault::UnknownCall)
    }

    fn start(
        &self,
        call: &'static Call,
        _: Args<'_>,
        _: &mut Pack<'_>,
        asked: Started,
    ) -> Result<(), Fault> {
        if call.name != LATER_TEXT.name {
            return Err(Fault::UnknownCall);
        }
        let later = take(&self.0).ok_or(Error::Unsupported("the text was asked for before"))?;
        asked.answer_with(later.wait(), |pack, arrived| {
            if let Some((title, text)) = arrived {
                pack.text("title", title);
                pack.text("text", text);
            }
        });
        Ok(())
    }
}

/// The rest of an action.
struct Rest(Continuation);

impl Object for Rest {
    fn call(
        &self,
        call: &'static Call,
        mut args: Args<'_>,
        answer: &mut Pack<'_>,
    ) -> Result<(), Fault> {
        if call.name != REST_RUN.name {
            return Err(Fault::UnknownCall);
        }
        let values = args.values("values")?;
        outcome(args.link(), self.0.run(values)?, answer)
    }
}
