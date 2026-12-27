//! What Rick lends the plugin while it registers: its folder, the settings
//! and the user's terminal and clipboard.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use ext::{Host, Registry, SettingsStore, Value};
use plugin_abi::args::Args;
use plugin_abi::contract::{
    DESKTOP_CLIPBOARD_TEXT, DESKTOP_OPEN_TERMINAL, SETTINGS_GET, SETTINGS_SET,
};
use plugin_abi::link::Remote;
use types::{Error, ExtId, VPath};

/// An empty registry with what came with the call to register.
pub(crate) fn registry(args: &mut Args<'_>) -> Registry {
    let rick = Rick {
        config_dir: args.system_path("config_dir"),
        desktop: args.object("desktop").ok(),
    };
    let registry = if rick.config_dir.is_some() || rick.desktop.is_some() {
        Registry::with_host(Arc::new(rick))
    } else {
        Registry::new()
    };
    match args.object("settings") {
        Ok(settings) => registry.with_settings_store(Arc::new(Settings(settings))),
        Err(_) => registry,
    }
}

/// The services that are carried so far.
struct Rick {
    config_dir: Option<PathBuf>,
    desktop: Option<Remote>,
}

impl Host for Rick {
    fn config_dir(&self) -> Result<PathBuf, Error> {
        let dir = self.config_dir.clone();
        dir.ok_or(Error::Unsupported("no configuration folder here"))
    }

    fn open_terminal(&self, dir: &Path, command: Option<&[String]>) -> Result<(), Error> {
        let desktop = self.desktop.as_ref();
        let desktop = desktop.ok_or(Error::Unsupported("no terminal here"))?;
        desktop.call(
            &DESKTOP_OPEN_TERMINAL,
            |args| {
                args.path("dir", VPath::from_os_str(dir.as_os_str()));
                if let Some(command) = command {
                    args.texts("command", command.iter().cloned());
                }
            },
            |_| Ok(()),
        )?;
        Ok(())
    }

    fn clipboard_text(&self) -> Result<Option<String>, Error> {
        let desktop = self.desktop.as_ref();
        let desktop = desktop.ok_or(Error::Unsupported("no clipboard here"))?;
        let text = desktop.call(
            &DESKTOP_CLIPBOARD_TEXT,
            |_| {},
            |answer| Ok(answer.text("text").map(str::to_owned)),
        );
        Ok(text?)
    }
}

/// Rick's settings.
struct Settings(Remote);

impl SettingsStore for Settings {
    fn get(&self, ext: ExtId, key: &str) -> Option<Value> {
        let value = self.0.call(
            &SETTINGS_GET,
            |args| {
                args.text("extension", ext.0);
                args.text("key", key);
            },
            |answer| Ok(answer.value()),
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
        let stored = self.0.call(
            &SETTINGS_SET,
            |args| {
                args.text("extension", ext.0);
                args.text("key", key);
                args.value(&value);
            },
            |_| Ok(()),
        );
        Ok(stored?)
    }
}
