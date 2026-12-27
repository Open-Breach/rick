//! What Rick lends the plugin while it registers: its folder, the settings,
//! the user's terminal and keychain, and the questions to the user.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use ext::{Host, Prompts, Registry, SettingsStore, Value};
use plugin_abi::args::Args;
use plugin_abi::connection::Asked;
use plugin_abi::contract::{
    DESKTOP_GET_SECRET, DESKTOP_OPEN_TERMINAL, DESKTOP_STORE_SECRET, PROMPTS_ASK, SETTINGS_GET,
    SETTINGS_SET,
};
use plugin_abi::link::Remote;
use types::{Answer, Error, ExtId, Question, VPath};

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
    desktop: Option<Remote>,
}

impl Rick {
    fn keychain(&self) -> Result<&Remote, Error> {
        let desktop = self.desktop.as_ref();
        desktop.ok_or(Error::Unsupported("no keychain here"))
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
