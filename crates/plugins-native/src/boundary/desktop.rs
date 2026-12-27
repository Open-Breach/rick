//! The user's desktop, as far as a plugin may use it.

use std::path::PathBuf;
use std::sync::Arc;

use ext::Host;
use platform::paths::to_path;
use plugin_abi::args::{Args, Fault, Pack, bad, missing};
use plugin_abi::contract::{
    Call, DESKTOP_CLIPBOARD_TEXT, DESKTOP_DELETE_TRASHED, DESKTOP_EMPTY_TRASH, DESKTOP_GET_SECRET,
    DESKTOP_LIST_TRASH, DESKTOP_OPEN_TERMINAL, DESKTOP_RESTORE_TRASHED, DESKTOP_RUN_DETACHED,
    DESKTOP_STORE_SECRET, DESKTOP_TRASH, DESKTOP_VOLUMES,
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
        if call.name == DESKTOP_CLIPBOARD_TEXT.name {
            if let Some(text) = self.0.clipboard_text()? {
                answer.text("text", text);
            }
            return Ok(());
        }
        if call.name == DESKTOP_VOLUMES.name {
            let volumes = self.0.volumes()?;
            answer.records("volumes", volumes, |record, volume| {
                record.path("mount_point", volume.mount_point.as_path().into());
                if let Some(free) = volume.free {
                    record.uint("free", free);
                }
                record.bool("app_image", volume.app_image);
            });
            return Ok(());
        }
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
        let dir = args.path("dir").ok_or_else(|| bad("no folder"))?;
        if call.name == DESKTOP_RUN_DETACHED.name {
            let program = args.system_path("program");
            let program = program.ok_or_else(|| missing("program"))?;
            let given = args.system_paths("args")?;
            let given: Vec<_> = given.into_iter().map(PathBuf::into_os_string).collect();
            return Ok(self.0.run_detached(&program, &given, &to_path(&dir)?)?);
        }
        if call.name != DESKTOP_OPEN_TERMINAL.name {
            return Err(Fault::UnknownCall);
        }
        let command: Vec<String> = args
            .texts("command")
            .into_iter()
            .map(str::to_owned)
            .collect();
        let command = args.given("command").then_some(&*command);
        Ok(self.0.open_terminal(&to_path(&dir)?, command)?)
    }
}
