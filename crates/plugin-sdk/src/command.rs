//! The plugin's subcommands of the command line.

use std::sync::Arc;

use ext::{CliCommand, CliCtx, CliOutcome, PaneId};
use plugin_abi::args::{Args, Fault, Pack, missing};
use plugin_abi::contract::{COMMAND_RUN, Call};
use plugin_abi::link::Object;

use crate::action::Ui;
use crate::jobs;
use crate::outcome::outcome;

pub(crate) struct Command(pub(crate) Arc<dyn CliCommand>);

impl Object for Command {
    fn call(
        &self,
        call: &'static Call,
        mut args: Args<'_>,
        answer: &mut Pack<'_>,
    ) -> Result<(), Fault> {
        if call.name != COMMAND_RUN.name {
            return Err(Fault::UnknownCall);
        }
        let link = Arc::clone(args.link());
        let ctx = CliCtx {
            args: args.texts("args").into_iter().map(str::to_owned).collect(),
            cwd: args.system_path("cwd").ok_or_else(|| missing("cwd"))?,
            pane: PaneId(args.uint("pane").ok_or_else(|| missing("pane"))?),
            location: args.location("location")?.clone(),
        };
        let jobs = jobs::runner(args.object("jobs")?);
        let ui = Ui::new(args.object("ui")?);
        let led_to = self.0.run(ctx, &jobs, &ui)?;
        ui.over()?;
        match led_to {
            CliOutcome::Text(text) => answer.text("says", text),
            CliOutcome::Outcome(led_to) => outcome(&link, led_to, answer)?,
        }
        Ok(())
    }
}
