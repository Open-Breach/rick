//! The user's desktop, as far as a plugin may use it.

use std::sync::Arc;

use ext::Host;
use platform::paths::to_path;
use plugin_abi::args::{Args, Fault, Pack, bad};
use plugin_abi::contract::{
    Call, DESKTOP_DELETE_TRASHED, DESKTOP_EMPTY_TRASH, DESKTOP_LIST_TRASH, DESKTOP_OPEN_TERMINAL,
    DESKTOP_RESTORE_TRASHED, DESKTOP_TRASH,
};
use plugin_abi::link::Object;

pub(super) struct Desktop(pub(super) Arc<dyn Host>);

impl Object for Desktop {
    fn call(
        &self,
        call: &'static Call,
        mut args: Args<'_>,
        answer: &mut Pack<'_>,
    ) -> Result<(), Fault> {
        if call.name == DESKTOP_TRASH.name {
            let path = args.system_path("path").ok_or_else(|| bad("no path"))?;
            let item = self.0.trash(&path)?;
            answer.record("item", |pack| pack.trashed(&item));
            return Ok(());
        }
        if call.name == DESKTOP_LIST_TRASH.name {
            let items = self.0.list_trash()?;
            answer.records("items", &items, Pack::trashed);
            return Ok(());
        }
        if call.name == DESKTOP_RESTORE_TRASHED.name {
            return Ok(self.0.restore_trashed(&args.record("item")?.trashed()?)?);
        }
        if call.name == DESKTOP_DELETE_TRASHED.name {
            return Ok(self.0.delete_trashed(&args.record("item")?.trashed()?)?);
        }
        if call.name == DESKTOP_EMPTY_TRASH.name {
            return Ok(self.0.empty_trash()?);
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
