//! The plugin's decorators.

use std::sync::{Arc, Mutex, PoisonError};

use ext::{DecorateCtx, Decorator};
use plugin_abi::args::{Args, Fault, Pack};
use plugin_abi::contract::{
    Call, DECORATOR_APPLIES_TO, DECORATOR_DECORATE, DECORATOR_INVALIDATE, DECORATOR_INVALIDATED_BY,
    DECORATOR_PANEL, DECORATOR_TIMELINE,
};
use plugin_abi::convert::Decorations;
use plugin_abi::link::{Link, Object, Started};

use crate::jobs;

pub(crate) struct Decorates(Arc<dyn Decorator>);

impl Decorates {
    /// `decorator` behind the handle `number`, which Rick hears of when the
    /// decorator changes.
    pub(crate) fn behind(
        link: &Arc<Link>,
        number: u64,
        decorator: Arc<dyn Decorator>,
    ) -> Arc<dyn Object> {
        let link = Arc::clone(link);
        decorator.on_change(Arc::new(move || link.changed(number)));
        Arc::new(Self(decorator))
    }
}

impl Object for Decorates {
    fn call(
        &self,
        call: &'static Call,
        args: Args<'_>,
        answer: &mut Pack<'_>,
    ) -> Result<(), Fault> {
        if call.name == DECORATOR_PANEL.name {
            if let Some(panel) = self.0.panel(&args.entry("entry")?) {
                answer.panel("panel", panel);
            }
            return Ok(());
        }
        let at = args.location("at")?;
        if call.name == DECORATOR_APPLIES_TO.name {
            answer.bool("yes", self.0.applies_to(at));
        } else if call.name == DECORATOR_INVALIDATE.name {
            self.0.invalidate(at);
        } else if call.name == DECORATOR_INVALIDATED_BY.name {
            answer.locations("locations", self.0.invalidates_on(at));
        } else if call.name == DECORATOR_TIMELINE.name {
            if let Some(timeline) = self.0.timeline(at) {
                answer.timeline(timeline);
            }
        } else {
            return Err(Fault::UnknownCall);
        }
        Ok(())
    }

    fn start(
        &self,
        call: &'static Call,
        mut args: Args<'_>,
        answer: &mut Pack<'_>,
        started: Started,
    ) -> Result<(), Fault> {
        if call.name != DECORATOR_DECORATE.name {
            return Err(Fault::UnknownCall);
        }
        let entries = args.entries("entries")?;
        let jobs = jobs::runner(args.object("jobs")?);
        let cancel = started.cancel().clone();
        let later = Later(Mutex::new(Some(started)));
        let publish = move |decorations| later.publish(decorations);
        let ctx = DecorateCtx::new(args.location("at")?.clone(), cancel, jobs, publish);
        answer.decorations("decorations", self.0.decorate(&entries, &ctx));
        Ok(())
    }
}

/// What is known later. The call ends when nobody can say anything more:
/// when the decorator has dropped the last copy of the context.
struct Later(Mutex<Option<Started>>);

impl Later {
    fn publish(&self, decorations: Decorations) {
        let started = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(started) = &*started {
            let sent = started.item(|item| item.decorations("decorations", decorations));
            if let Err(fault) = sent {
                tracing::warn!(%fault, "decorations were not sent");
            }
        }
    }
}

impl Drop for Later {
    fn drop(&mut self) {
        let started = self.0.get_mut().unwrap_or_else(PoisonError::into_inner);
        match started.take() {
            // The context goes with a panic: dropped unanswered, the call
            // ends as that.
            Some(started) if std::thread::panicking() => drop(started),
            Some(started) => started.done(|_| {}),
            None => {}
        }
    }
}
