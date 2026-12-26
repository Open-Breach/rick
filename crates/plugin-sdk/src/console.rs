//! The plugin's terminals.

use std::sync::Arc;

use ext::Console;
use plugin_abi::args::{Args, Fault, Pack, bad};
use plugin_abi::contract::{
    CONSOLE_FOREGROUND, CONSOLE_RESIZE, CONSOLE_SCREEN, CONSOLE_WRITE, Call,
};
use plugin_abi::convert::ConsoleState;
use plugin_abi::link::{Link, Object};
use types::VPath;

pub(crate) struct Terminal(Arc<dyn Console>);

impl Terminal {
    /// `console` behind the handle `number`, which Rick hears of when the
    /// console changes.
    pub(crate) fn behind(
        link: &Arc<Link>,
        number: u64,
        console: Arc<dyn Console>,
    ) -> Arc<dyn Object> {
        let link = Arc::clone(link);
        console.set_waker(Arc::new(move || link.changed(number)));
        Arc::new(Self(console))
    }

    fn state(&self, back: usize) -> ConsoleState {
        ConsoleState {
            // Read first: a change in between is then seen again rather
            // than missed.
            number: self.0.generation(),
            screen: self.0.screen(back),
            title: self.0.title(),
            cwd: self.0.cwd().map(|p| VPath::from_os_str(p.as_os_str())),
            exit_status: self.0.exit_status(),
        }
    }
}

impl Object for Terminal {
    fn call(
        &self,
        call: &'static Call,
        args: Args<'_>,
        answer: &mut Pack<'_>,
    ) -> Result<(), Fault> {
        if call.name == CONSOLE_SCREEN.name {
            if args.uint("last") == Some(self.0.generation()) {
                answer.nothing("screen");
            } else {
                let back = usize::try_from(args.uint("back").unwrap_or(0));
                answer.console("screen", self.state(back.unwrap_or(usize::MAX)));
            }
        } else if call.name == CONSOLE_WRITE.name {
            self.0.write(args.bytes("bytes"));
        } else if call.name == CONSOLE_RESIZE.name {
            let cells = |name| {
                let cells = u16::try_from(args.uint(name).unwrap_or(0));
                cells.map_err(|_| bad("too many cells"))
            };
            self.0.resize(cells("cols")?, cells("rows")?);
        } else if call.name == CONSOLE_FOREGROUND.name {
            match self.0.foreground_job() {
                Some(busy) => answer.bool("busy", busy),
                None => answer.nothing("busy"),
            }
        } else {
            return Err(Fault::UnknownCall);
        }
        Ok(())
    }
}
