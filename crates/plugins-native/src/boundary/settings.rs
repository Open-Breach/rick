//! The settings, as a plugin reads and writes them.

use std::sync::Arc;

use ext::{SettingsStore, Value};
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
            match self.0.get(ext, key) {
                Some(Value::Text(text)) => answer.text("text", text),
                Some(Value::Integer(number)) => answer.int("number", number),
                None => {}
                Some(_) => tracing::warn!(extension = ext.0, key, "a setting not carried yet"),
            }
            return Ok(());
        }
        let text = args.text("text").ok_or(Fault::Failed(Error::Unsupported(
            "a setting that is no text",
        )))?;
        Ok(self.0.set(ext, key, Value::Text(text.to_owned()))?)
    }
}
