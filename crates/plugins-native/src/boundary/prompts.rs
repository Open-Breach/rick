//! The questions a plugin asks the user, while a connection of it opens.

use std::sync::Arc;

use ext::Prompts;
use plugin_abi::args::{Args, Fault, Pack};
use plugin_abi::contract::{Call, PROMPTS_ASK};
use plugin_abi::link::{Object, Started};

pub(super) struct Asks(pub(super) Arc<Prompts>);

impl Object for Asks {
    fn call(&self, _: &'static Call, _: Args<'_>, _: &mut Pack<'_>) -> Result<(), Fault> {
        Err(Fault::UnknownCall)
    }

    fn start(
        &self,
        call: &'static Call,
        args: Args<'_>,
        _: &mut Pack<'_>,
        started: Started,
    ) -> Result<(), Fault> {
        if call.name != PROMPTS_ASK.name {
            return Err(Fault::UnknownCall);
        }
        let asked = args.question()?;
        let prompts = Arc::clone(&self.0);
        let answered = async move {
            let answer = prompts.ask(asked.title, asked.text, asked.kind, asked.warning);
            Ok(answer.await)
        };
        started.answer_with(answered, |end, answer| {
            end.answer(answer);
        });
        Ok(())
    }
}
