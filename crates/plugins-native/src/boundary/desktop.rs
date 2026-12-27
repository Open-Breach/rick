//! The user's desktop, as far as a plugin may use it.

use std::sync::Arc;

use ext::Host;
use platform::paths::to_path;
use plugin_abi::args::{Args, Fault, Pack, bad};
use plugin_abi::contract::{Call, DESKTOP_GET_SECRET, DESKTOP_OPEN_TERMINAL, DESKTOP_STORE_SECRET};
use plugin_abi::link::Object;

pub(super) struct Desktop(pub(super) Arc<dyn Host>);

impl Object for Desktop {
    fn call(
        &self,
        call: &'static Call,
        args: Args<'_>,
        answer: &mut Pack<'_>,
    ) -> Result<(), Fault> {
        if call.name == DESKTOP_GET_SECRET.name {
            if let Some(secret) = self.0.get_secret(args.some_text("key")?)? {
                answer.text("secret", secret);
            }
            return Ok(());
        }
        if call.name == DESKTOP_STORE_SECRET.name {
            let (key, secret) = (args.some_text("key")?, args.some_text("secret")?);
            return Ok(self.0.store_secret(key, secret)?);
        }
        if call.name != DESKTOP_OPEN_TERMINAL.name {
            return Err(Fault::UnknownCall);
        }
        let dir = args.path("dir").ok_or_else(|| bad("no folder"))?;
        let command: Vec<String> = args
            .texts("command")
            .into_iter()
            .map(str::to_owned)
            .collect();
        let command = args.given("command").then_some(&*command);
        Ok(self.0.open_terminal(&to_path(&dir)?, command)?)
    }
}
