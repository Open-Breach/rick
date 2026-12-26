//! The plugin's actions, and Rick's user interface for them.

use std::sync::{Arc, Mutex, PoisonError};

use ext::{Action, Availability, Form, Level, UiHost, Values};
use plugin_abi::args::{Args, Fault, Pack};
use plugin_abi::contract::{UI_CONFIRM, UI_FORM, UI_NOTIFY, UI_PROMPT, UI_SHOW};
use plugin_abi::link::Remote;
use types::Error;

use crate::jobs;
use crate::outcome::outcome;

/// Whether each of the actions Rick names applies.
pub(crate) fn availability(
    actions: &[Arc<dyn Action>],
    mut args: Args<'_>,
    answer: &mut Pack<'_>,
) -> Result<(), Fault> {
    let ctx = args.action_ctx("context")?;
    let asked = args.texts("actions");
    let known: Vec<Arc<dyn Action>> = asked
        .iter()
        .filter_map(|id| find(actions, id))
        .map(Arc::clone)
        .collect();
    let mut answers = ext::availabilities(&known, &ctx).into_iter();
    let answers = asked.iter().map(|id| match find(actions, id) {
        Some(_) => answers.next().unwrap_or(Availability::Hidden),
        None => Availability::Hidden,
    });
    answer.availabilities("answers", answers.collect());
    Ok(())
}

fn find<'a>(actions: &'a [Arc<dyn Action>], id: &str) -> Option<&'a Arc<dyn Action>> {
    actions.iter().find(|action| action.id().0 == id)
}

/// Runs one.
pub(crate) fn run(
    actions: &[Arc<dyn Action>],
    mut args: Args<'_>,
    answer: &mut Pack<'_>,
) -> Result<(), Fault> {
    let link = Arc::clone(args.link());
    let ctx = args.action_ctx("context")?;
    let jobs = jobs::runner(args.object("jobs")?);
    let ui = Ui {
        rick: args.object("ui")?,
        failed: Mutex::default(),
    };
    let action = find(actions, args.some_text("action")?)
        .ok_or(Error::Unsupported("the plugin has no such action"))?;
    let led_to = action.run(ctx, &jobs, &ui)?;
    let failed = ui.failed.into_inner();
    if let Some(fault) = failed.unwrap_or_else(PoisonError::into_inner) {
        // The action took it for a dialogue the user closed, and the user
        // saw none.
        return Err(match fault {
            Fault::UnknownCall => Fault::Failed(Error::Unsupported(
                "this Rick is too old for the forms of its plugin",
            )),
            fault => fault,
        });
    }
    outcome(&link, led_to, answer)
}
/// Rick's user interface, while an action runs. Rick answers nothing after
/// that, and says so in its own log.
struct Ui {
    rick: Remote,
    /// Why a form was not shown.
    failed: Mutex<Option<Fault>>,
}

impl UiHost for Ui {
    fn notify(&self, level: Level, text: &str) {
        let _ = self.rick.call(
            &UI_NOTIFY,
            |args| {
                args.named("level", level);
                args.text("text", text.to_owned());
            },
            |_| Ok(()),
        );
    }

    fn confirm(&self, title: &str, text: &str) -> bool {
        let yes = self.rick.call(
            &UI_CONFIRM,
            |args| {
                args.text("title", title.to_owned());
                args.text("text", text.to_owned());
            },
            |answer| Ok(answer.bool("yes")),
        );
        yes.unwrap_or(false)
    }

    fn prompt(&self, title: &str, default: &str) -> Option<String> {
        let text = self.rick.call(
            &UI_PROMPT,
            |args| {
                args.text("title", title.to_owned());
                args.text("text", default.to_owned());
            },
            |answer| Ok(answer.text("text").map(str::to_owned)),
        );
        text.unwrap_or(None)
    }

    fn show(&self, title: &str, text: &str) {
        let _ = self.rick.call(
            &UI_SHOW,
            |args| {
                args.text("title", title.to_owned());
                args.text("text", text.to_owned());
            },
            |_| Ok(()),
        );
    }

    fn form(&self, form: Form) -> Option<Values> {
        let values = self.rick.call(
            &UI_FORM,
            |args| args.form("form", form),
            |mut answer| answer.values("values"),
        );
        values.unwrap_or_else(|fault| {
            tracing::warn!(%fault, "a form was not shown");
            *self.failed.lock().unwrap_or_else(PoisonError::into_inner) = Some(fault);
            None
        })
    }
}
