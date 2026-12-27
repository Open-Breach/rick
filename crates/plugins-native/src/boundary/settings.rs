//! The settings, as a plugin reads and writes them.

use std::sync::Arc;

use ext::SettingsStore;
use plugin_abi::args::{Args, Fault, Pack};
use plugin_abi::contract::{Call, SETTINGS_GET, SETTINGS_SET};
use plugin_abi::link::Object;
use types::{Error, ExtId};

use super::name;

pub(super) struct Settings(pub(super) Arc<dyn SettingsStore>);

impl Object for Settings {
    fn call(
        &self,
        call: &'static Call,
        args: Args<'_>,
        answer: &mut Pack<'_>,
    ) -> Result<(), Fault> {
        if call.name != SETTINGS_GET.name && call.name != SETTINGS_SET.name {
            return Err(Fault::UnknownCall);
        }
        let ext = ExtId(name(args.link(), args.some_text("extension")?)?);
        let key = args.some_text("key")?;
        if call.name == SETTINGS_GET.name {
            if let Some(value) = self.0.get(ext, key) {
                answer.value(&value);
            }
            return Ok(());
        }
        let value = args.value().ok_or(Fault::Failed(Error::Unsupported(
            "a kind of setting this Rick does not know",
        )))?;
        Ok(self.0.set(ext, key, value)?)
    }
}
