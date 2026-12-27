//! A plugin's subcommands of the command line.

use std::sync::Arc;

use ext::{CliCommand, CliCtx, CliOutcome, JobRunner, UiHost};
use plugin_abi::contract::COMMAND_RUN;
use plugin_abi::link;
use types::{Error, VPath};

use super::action::Ui;
use super::jobs::Jobs;
use super::outcome::outcome;

/// One of them.
pub(super) struct Remote {
    name: &'static str,
    object: link::Remote,
}

impl Remote {
    pub(super) fn new(name: &'static str, object: link::Remote) -> Self {
        Self { name, object }
    }
}

impl CliCommand for Remote {
    fn name(&self) -> &'static str {
        self.name
    }

    fn run(&self, ctx: CliCtx, jobs: &JobRunner, ui: &dyn UiHost) -> Result<CliOutcome, Error> {
        let outcome = self.object.link().lend(&Ui(ui), |ui| {
            self.object.call(
                &COMMAND_RUN,
                |args| {
                    args.location("location", &ctx.location);
                    args.texts("args", ctx.args.iter().map(String::as_str));
                    args.path("cwd", VPath::from_os_str(ctx.cwd.as_os_str()));
                    args.uint("pane", ctx.pane.0);
                    args.object("jobs", Arc::new(Jobs(jobs.clone())));
                    args.lent("ui", ui);
                },
                |answer| match answer.text("text") {
                    Some(text) => Ok(CliOutcome::Text(text.to_owned())),
                    None => outcome(answer).map(CliOutcome::Outcome),
                },
            )
        });
        Ok(outcome?)
    }
}
