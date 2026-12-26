//! What Rick lends the plugin while it registers: its folder and the
//! settings.

use std::path::PathBuf;
use std::sync::Arc;

use ext::{Host, Registry, SettingsStore, Value};
use plugin_abi::args::Args;
use plugin_abi::contract::{SETTINGS_GET, SETTINGS_SET};
use plugin_abi::link::Remote;
use types::{Error, ExtId};

/// An empty registry with what came with the call to register.
pub(crate) fn registry(args: &mut Args<'_>) -> Registry {
    let registry = match args.system_path("config_dir") {
        Some(dir) => Registry::with_host(Arc::new(Folders(dir))),
        None => Registry::new(),
    };
    match args.object("settings") {
        Ok(settings) => registry.with_settings_store(Arc::new(Settings(settings))),
        Err(_) => registry,
    }
}

/// The services that are carried so far.
struct Folders(PathBuf);

impl Host for Folders {
    fn config_dir(&self) -> Result<PathBuf, Error> {
        Ok(self.0.clone())
    }
}

/// Rick's settings: reads texts and numbers, stores texts.
struct Settings(Remote);

impl SettingsStore for Settings {
    fn get(&self, ext: ExtId, key: &str) -> Option<Value> {
        let value = self.0.call(
            &SETTINGS_GET,
            |args| {
                args.text("extension", ext.0);
                args.text("key", key);
            },
            |answer| {
                let text = answer.text("text").map(|text| Value::Text(text.to_owned()));
                Ok(text.or_else(|| answer.int("number").map(Value::Integer)))
            },
        );
        match value {
            Ok(value) => value,
            Err(fault) => {
                tracing::warn!(extension = ext.0, key, %fault, "a setting was not read");
                None
            }
        }
    }

    fn set(&self, ext: ExtId, key: &str, value: Value) -> Result<(), Error> {
        let Value::Text(text) = value else {
            return Err(Error::Unsupported(
                "a plugin of this kind stores settings of text only",
            ));
        };
        let stored = self.0.call(
            &SETTINGS_SET,
            |args| {
                args.text("extension", ext.0);
                args.text("key", key);
                args.text("text", text);
            },
            |_| Ok(()),
        );
        Ok(stored?)
    }
}
