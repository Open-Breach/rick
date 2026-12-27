//! What Rick lends the plugin while it registers: its folder, the settings
//! and the user's terminal and trash.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use ext::{Host, Registry, SettingsStore, TrashedItem, Value};
use plugin_abi::args::{Args, Fault, Pack};
use plugin_abi::contract::{
    Call, DESKTOP_DELETE_TRASHED, DESKTOP_EMPTY_TRASH, DESKTOP_LIST_TRASH, DESKTOP_OPEN_TERMINAL,
    DESKTOP_RESTORE_TRASHED, DESKTOP_TRASH, SETTINGS_GET, SETTINGS_SET,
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

impl Rick {
    /// Asks for something of the trash.
    fn trash_call<'a, T>(
        &self,
        call: &'static Call,
        fill: impl FnOnce(&mut Pack<'a>),
        read: impl FnOnce(Args<'_>) -> Result<T, Fault>,
    ) -> Result<T, Error> {
        let desktop = self.desktop.as_ref();
        let desktop = desktop.ok_or(Error::Unsupported("no trash here"))?;
        Ok(desktop.call(call, fill, read)?)
    }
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

    fn trash(&self, path: &Path) -> Result<TrashedItem, Error> {
        self.trash_call(
            &DESKTOP_TRASH,
            |args| args.path("path", VPath::from_os_str(path.as_os_str())),
            |mut answer| answer.record("item")?.trashed(),
        )
    }

    fn list_trash(&self) -> Result<Vec<TrashedItem>, Error> {
        self.trash_call(
            &DESKTOP_LIST_TRASH,
            |_| {},
            |mut answer| {
                let items = answer.records("items").into_iter();
                items.map(|item| item.trashed()).collect()
            },
        )
    }

    fn restore_trashed(&self, item: &TrashedItem) -> Result<(), Error> {
        self.trash_call(
            &DESKTOP_RESTORE_TRASHED,
            |args| args.record("item", |pack| pack.trashed(item)),
            |_| Ok(()),
        )
    }

    fn delete_trashed(&self, item: &TrashedItem) -> Result<(), Error> {
        self.trash_call(
            &DESKTOP_DELETE_TRASHED,
            |args| args.record("item", |pack| pack.trashed(item)),
            |_| Ok(()),
        )
    }

    fn empty_trash(&self) -> Result<(), Error> {
        self.trash_call(&DESKTOP_EMPTY_TRASH, |_| {}, |_| Ok(()))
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
