//! What Rick lends the plugin while it registers: its folder and the
//! user's, the settings, the volumes, starting a program, also as the
//! administrator, the user's terminal, clipboard, keychain and trash, and
//! the questions to the user.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ext::host::Volume;
use ext::{ElevatedOutput, Host, Prompts, Registry, SettingsStore, TrashedItem, Value};
use plugin_abi::args::{Args, Fault, Pack, missing};
use plugin_abi::connection::Asked;
use plugin_abi::contract::{
    Call, DESKTOP_CLIPBOARD_TEXT, DESKTOP_DELETE_TRASHED, DESKTOP_EMPTY_TRASH, DESKTOP_GET_SECRET,
    DESKTOP_LIST_TRASH, DESKTOP_OPEN_TERMINAL, DESKTOP_RESTORE_TRASHED, DESKTOP_RUN_DETACHED,
    DESKTOP_RUN_ELEVATED, DESKTOP_STORE_SECRET, DESKTOP_TRASH, DESKTOP_VOLUMES, PROMPTS_ASK,
    SETTINGS_GET, SETTINGS_SET,
};
use plugin_abi::link::Remote;
use types::{Answer, Error, ExtId, Question, VPath};

/// An empty registry with what came with the call to register.
pub(crate) fn registry(args: &mut Args<'_>) -> Registry {
    let rick = Rick {
        config_dir: args.system_path("config_dir"),
        home_dir: args.system_path("home_dir"),
        desktop: args.object("desktop").ok(),
    };
    let folders = rick.config_dir.is_some() || rick.home_dir.is_some();
    let registry = if folders || rick.desktop.is_some() {
        Registry::with_host(Arc::new(rick))
    } else {
        Registry::new()
    };
    let registry = match args.object("settings") {
        Ok(settings) => registry.with_settings_store(Arc::new(Settings(settings))),
        Err(_) => registry,
    };
    match args.object("prompts") {
        Ok(rick) => registry.with_prompts(prompts(rick)),
        // The plugin then refuses what it would have to ask about.
        Err(_) => registry,
    }
}

/// A queue whose questions Rick shows.
fn prompts(rick: Remote) -> Arc<Prompts> {
    let prompts = Prompts::new();
    // The plugin's code holds the queue, and the queue this.
    let queue = Arc::downgrade(&prompts);
    prompts.set_waker(Arc::new(move || {
        let Some(prompts) = queue.upgrade() else {
            return;
        };
        for question in prompts.take_new() {
            let (prompts, rick) = (Arc::clone(&prompts), rick.clone());
            ext::runtime::handle().spawn(async move {
                let id = question.id;
                prompts.answer(id, ask(&rick, question).await);
            });
        }
    }));
    prompts
}

/// Has Rick ask the user. Whatever goes wrong counts as dismissed, so that
/// nothing is trusted that nobody has seen.
async fn ask(rick: &Remote, question: Question) -> Answer {
    let asked = Asked {
        title: question.title,
        text: question.text,
        kind: question.kind,
        warning: question.warning,
    };
    let answer = rick.ask(
        &PROMPTS_ASK,
        |args| args.question(asked),
        |answer| Ok(answer.answer()),
    );
    answer.await.unwrap_or_else(|fault| {
        tracing::warn!(%fault, "a question was not asked");
        Answer::Cancelled
    })
}

/// The services that are carried so far.
struct Rick {
    config_dir: Option<PathBuf>,
    home_dir: Option<PathBuf>,
    desktop: Option<Remote>,
}

impl Rick {
    fn keychain(&self) -> Result<&Remote, Error> {
        let desktop = self.desktop.as_ref();
        desktop.ok_or(Error::Unsupported("no keychain here"))
    }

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

    fn home_dir(&self) -> Result<PathBuf, Error> {
        let dir = self.home_dir.clone();
        dir.ok_or(Error::Unsupported("no home folder here"))
    }

    fn volumes(&self) -> Result<Vec<Volume>, Error> {
        let desktop = self.desktop.as_ref();
        let desktop = desktop.ok_or(Error::Unsupported("no list of volumes here"))?;
        let volumes = desktop.call(
            &DESKTOP_VOLUMES,
            |_| {},
            |mut answer| {
                let volumes = answer.records("volumes");
                let read = |volume: &Args<'_>| {
                    let mount_point = volume.system_path("mount_point");
                    Ok(Volume {
                        mount_point: mount_point.ok_or_else(|| missing("mount_point"))?,
                        free: volume.uint("free"),
                        app_image: volume.bool("app_image"),
                    })
                };
                volumes.iter().map(read).collect()
            },
        )?;
        Ok(volumes)
    }

    fn run_detached(&self, program: &Path, args: &[OsString], dir: &Path) -> Result<(), Error> {
        let desktop = self.desktop.as_ref();
        let desktop = desktop.ok_or(Error::Unsupported("no programs are started here"))?;
        desktop.call(
            &DESKTOP_RUN_DETACHED,
            |call| {
                call.path("program", program.into());
                call.paths("args", args.iter().map(|arg| VPath::from_os_str(arg)));
                call.path("dir", dir.into());
            },
            |_| Ok(()),
        )?;
        Ok(())
    }

    fn run_elevated(&self, program: &Path, args: &[OsString]) -> Result<ElevatedOutput, Error> {
        let desktop = self.desktop.as_ref();
        let desktop = desktop.ok_or(Error::Unsupported("no administrator prompt here"))?;
        let output = desktop.call(
            &DESKTOP_RUN_ELEVATED,
            |call| {
                call.path("program", program.into());
                call.paths("args", args.iter().map(|arg| VPath::from_os_str(arg)));
            },
            |answer| {
                Ok(ElevatedOutput {
                    // One that is none is no success either.
                    code: answer.int("code").and_then(|code| code.try_into().ok()),
                    stdout: answer.bytes("stdout").to_vec(),
                    stderr: answer.bytes("stderr").to_vec(),
                })
            },
        );
        Ok(output?)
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

    fn get_secret(&self, key: &str) -> Result<Option<String>, Error> {
        let secret = self.keychain()?.call(
            &DESKTOP_GET_SECRET,
            |args| args.text("key", key),
            |answer| Ok(answer.text("secret").map(str::to_owned)),
        );
        Ok(secret?)
    }

    fn store_secret(&self, key: &str, secret: &str) -> Result<(), Error> {
        let stored = self.keychain()?.call(
            &DESKTOP_STORE_SECRET,
            |args| {
                args.text("key", key);
                args.text("secret", secret);
            },
            |_| Ok(()),
        );
        Ok(stored?)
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
