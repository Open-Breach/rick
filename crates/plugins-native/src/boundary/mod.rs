//! Plugins behind the C interface (specs/plugin-boundary.md): the host's
//! side of it.
//!
//! [`load`] opens a library that exports `rick_plugin_entry_v1`, meets the
//! plugin and has it register. For everything it contributes the registry
//! gets an object of this module that implements the trait of `ext` by
//! calling the plugin, so to the application such a plugin looks like any
//! other extension. What a trait returns as a reference, and what the user
//! interface asks for on every frame, the object keeps.
//!
//! A plugin that panics in a call ends that call with an error. It is
//! logged, the Extensions dialogue shows the plugin with the attention dot,
//! and it stays loaded: the next call may work.

mod action;
mod changes;
mod command;
mod connector;
mod console;
mod decorator;
mod desktop;
mod jobs;
mod outcome;
mod preview;
mod prompts;
mod search;
mod settings;

use std::mem::ManuallyDrop;
use std::path::Path;
use std::sync::{Arc, OnceLock};

use ext::i18n::FluentValue;
use ext::{
    API_VERSION, ColumnDef, ColumnId, CommandSpec, Host, Manifest, Platforms, Points, Prompts,
    Registry, SearchScope, SettingsSchema, SettingsStore, Text, Version,
};
use plugin_abi::args::{Args, Fault, Pack, bad};
use plugin_abi::contract::{
    Call, ENTRY_POINT, HOST_ATTENTION, HOST_LOG, HOST_TEXTS, HOST_TRANSLATE, PLUGIN_REGISTER,
    PROTOCOL, PROTOCOL_MIN,
};
use plugin_abi::link::{Link, Object, Side, Task, run_here};
use plugin_abi::provider::Proxy;
use plugin_abi::raw::EntryFn;
use tracing::level_filters::LevelFilter;
use tracing::{Level, debug, warn};
use types::{ExtId, ProviderId};

use crate::load::{LoadError, Loaded};

/// Why a plugin that speaks from `protocol_min` to `protocol` does not load
/// in this Rick; `None` when it does.
#[must_use]
pub fn misfit(protocol: u32, protocol_min: u32) -> Option<&'static str> {
    if protocol_min > PROTOCOL {
        Some("Needs a newer Rick")
    } else if protocol < PROTOCOL_MIN {
        Some("Built for an older Rick")
    } else {
        None
    }
}

/// The plugin a link leads to, once it has said its name.
type Name = Arc<OnceLock<ExtId>>;

/// The host as a side.
struct Rick(Name);

impl Side for Rick {
    fn panicked(&self, call: &str, message: &str) {
        let Some(id) = self.0.get() else {
            // Still registering: the plugin is refused with the message.
            return;
        };
        tracing::error!(plugin = id.0, call, message, "a plugin panicked");
        ext::attention::report(*id, format!("It failed while Rick used it: {message}"));
    }

    fn run(&self, pool: u32, task: Task) -> Result<(), Task> {
        run_here(pool, task)
    }
}

/// What the host answers about itself: its object 0.
struct Desk(Name);

impl Object for Desk {
    fn call(
        &self,
        call: &'static Call,
        mut args: Args<'_>,
        answer: &mut Pack<'_>,
    ) -> Result<(), Fault> {
        if call.name == HOST_LOG.name {
            let plugin = self.0.get().map_or("", |id| id.0);
            log(
                args.named("level")?,
                plugin,
                args.some_text("target")?,
                args.some_text("message")?,
            );
        } else if call.name == HOST_TRANSLATE.name {
            let given = args.records("args");
            let mut values = Vec::with_capacity(given.len());
            for one in &given {
                let value = match one.float("number") {
                    Some(number) => FluentValue::from(number),
                    None => FluentValue::from(one.text("text").unwrap_or("")),
                };
                values.push((one.some_text("name")?, value));
            }
            let text = ext::i18n::lookup(args.some_text("key")?, &values);
            answer.text("text", text);
        } else if call.name == HOST_TEXTS.name {
            ext::i18n::add_bundled(args.some_text("language")?, args.some_text("source")?);
        } else if call.name == HOST_ATTENTION.name {
            // Whatever it calls itself, once its name is known.
            let id = match self.0.get() {
                Some(id) => *id,
                None => ExtId(name(args.link(), args.some_text("extension")?)?),
            };
            match args.text("reason") {
                Some(reason) => ext::attention::report(id, reason),
                None => ext::attention::clear(id),
            }
        } else {
            return Err(Fault::UnknownCall);
        }
        Ok(())
    }
}

/// Logs a record of a plugin. The level of a record is part of the code, so
/// there is one line for each; the target is the same for all plugins, and
/// a field says where in the plugin it was.
fn log(level: Level, plugin: &str, from: &str, message: &str) {
    macro_rules! each {
        ($($level:ident)*) => {
            match level {
                $(Level::$level => {
                    tracing::event!(target: "plugin", Level::$level, plugin, from, "{message}");
                })*
            }
        };
    }
    each!(ERROR WARN INFO DEBUG TRACE);
}

/// `text` for as long as the process lives, one copy for all plugins.
fn name(link: &Link, text: &str) -> Result<&'static str, Fault> {
    link.name(text)
        .ok_or_else(|| bad("a name that is too long, or one too many"))
}

/// A text of the manifest, kept for good: each plugin is loaded once.
fn kept(text: &str) -> &'static str {
    Box::leak(text.to_owned().into_boxed_str())
}

fn all_kept(texts: &[&str]) -> &'static [&'static str] {
    Box::leak(texts.iter().map(|text| kept(text)).collect())
}

/// What Rick lends a plugin while it registers.
#[derive(Default)]
pub struct Services {
    /// Knows the folder of `rick.toml` and of the plugins' own files, and
    /// the user's, lists the volumes, starts a program, also as the
    /// administrator, opens the user's terminal and holds the secrets.
    pub host: Option<Arc<dyn Host>>,
    /// The values of the settings.
    pub settings: Option<Arc<dyn SettingsStore>>,
    /// Asks the user what a connection has to know. Without it a plugin
    /// refuses what it would have to ask about.
    pub prompts: Option<Arc<Prompts>>,
}

/// Opens the library at `path`, calls its entry point and returns the
/// plugin with its contributions, lending it `services`. The caller has looked at the protocols in
/// the plugin's manifest file; they are looked at again here.
///
/// A library whose entry point ran stays mapped even when it is refused,
/// because its code may have registered itself with the process.
///
/// # Errors
///
/// [`LoadError::NoEntryPoint`] for a library that is no plugin, which is
/// unmapped again; for the others see [`LoadError`].
pub fn load(path: &Path, services: Services) -> Result<Loaded, LoadError> {
    debug!(path = %path.display(), "loading");
    // SAFETY: loading runs the library's initialisers. A Rust cdylib has
    // none beyond the runtime's own, and the plugin's manifest file says
    // that it is one.
    let library = unsafe { libloading::Library::new(path) }.map_err(LoadError::Open)?;
    // SAFETY: the name stands for this signature, whatever built it.
    let entry = unsafe { library.get::<EntryFn>(ENTRY_POINT.as_bytes()) }
        .map(|symbol| *symbol)
        .map_err(|error| LoadError::NoEntryPoint(ENTRY_POINT.to_owned(), error))?;
    // From here on the plugin's code has run, and it stays mapped.
    let library = ManuallyDrop::new(library);
    let id = Name::default();
    let desk = Arc::new(Desk(Arc::clone(&id)));
    let link = Link::new(Box::new(Rick(Arc::clone(&id))), |_| desk);
    // SAFETY: the table of a link lives as long as the process, and so does
    // what the entry point gives back: the library is never unmapped.
    let met = unsafe { link.meet(entry(link.table())) };
    let registered = met
        .map_err(|fault| LoadError::Failed(fault.to_string()))
        .and_then(|()| {
            let protocols = link.their_protocol().unwrap_or((0, 0));
            register(&link, &id, protocols, services).map(|made| (protocols, made))
        });
    match registered {
        Ok((protocols, (manifest, contributions))) => Ok(Loaded::new(
            manifest,
            contributions,
            path,
            protocols,
            library,
        )),
        Err(error) => {
            warn!(path = %path.display(), %error, "plugin not loaded; its library stays mapped");
            Err(error)
        }
    }
}

/// Has the plugin behind `link` register.
fn register(
    link: &Arc<Link>,
    id: &Name,
    (protocol, protocol_min): (u32, u32),
    services: Services,
) -> Result<(Manifest, Registry), LoadError> {
    if let Some(reason) = misfit(protocol, protocol_min) {
        return Err(LoadError::Failed(reason.to_owned()));
    }
    let level = LevelFilter::current().into_level().unwrap_or(Level::ERROR);
    link.other_side()
        .call(
            &PLUGIN_REGISTER,
            |args| {
                args.named("log", level);
                if let Some(host) = services.host {
                    if let Ok(dir) = host.config_dir() {
                        args.path("config_dir", dir.as_path().into());
                    }
                    if let Ok(dir) = host.home_dir() {
                        args.path("home_dir", dir.as_path().into());
                    }
                    args.object("desktop", Arc::new(desktop::Desktop(host)));
                }
                if let Some(settings) = services.settings {
                    args.object("settings", Arc::new(settings::Settings(settings)));
                }
                if let Some(prompts) = services.prompts {
                    args.object("prompts", Arc::new(prompts::Asks(prompts)));
                }
            },
            |answer| read(answer, id),
        )
        .map_err(|fault| match fault {
            Fault::Panicked(message) => {
                LoadError::Panicked(format!("panicked during registration: {message}"))
            }
            Fault::Failed(error) => LoadError::Failed(error.to_string()),
            fault => LoadError::Failed(fault.to_string()),
        })
}

/// Reads what the plugin registered.
fn read(mut answer: Args<'_>, id: &Name) -> Result<(Manifest, Registry), Fault> {
    let link = Arc::clone(answer.link());
    let manifest = manifest(&mut answer.record("manifest")?)?;
    let id = *id.get_or_init(|| manifest.id);
    let mut registry = Registry::new();
    let actions = Arc::new(action::Actions::new(link.other_side()));
    let mut settings = Vec::new();
    for mut contribution in answer.records("contributions") {
        let Some(kind) = contribution.first() else {
            debug!("a kind of contribution this Rick does not know");
            continue;
        };
        let mut one = contribution.record(kind)?;
        match kind {
            "previewer" => {
                registry.previewer(Arc::new(preview::Remote::read(id, &mut one)?));
            }
            "action" => registry.action(Arc::new(action::Remote::read(
                &actions,
                manifest.name,
                &one,
            )?)),
            "provider" => registry.provider(Arc::new(provider(&link, &mut one)?)),
            "view" => {
                let provider = Arc::new(provider(&link, &mut one)?);
                registry.view(one.some_text("name")?, provider);
            }
            "decorator" => {
                let columns = one
                    .records("columns")
                    .iter()
                    .map(|column| {
                        Ok(ColumnDef {
                            id: ColumnId(name(&link, column.some_text("id")?)?),
                            label: Text(name(&link, column.some_text("label")?)?),
                        })
                    })
                    .collect::<Result<_, Fault>>()?;
                let about = decorator::About {
                    id: ExtId(name(&link, one.some_text("id")?)?),
                    columns,
                    timelines: one.bool("timelines"),
                    reads_entries: !one.bool("without_entries"),
                };
                let remote = one.object("object")?;
                registry.decorator(Arc::new(decorator::Remote::new(about, remote)));
            }
            "search_index" => {
                let id = ExtId(name(&link, one.some_text("id")?)?);
                let scope = if one.given("under") {
                    SearchScope::Under(one.location("under")?.clone())
                } else {
                    SearchScope::Everywhere
                };
                let remote = one.object("object")?;
                registry.search_index(Arc::new(search::Remote::new(id, scope, remote)));
            }
            "command" => {
                let name = name(&link, one.some_text("name")?)?;
                let remote = one.object("object")?;
                registry.command(Arc::new(command::Remote::new(name, remote)));
            }
            "connector" => {
                let provider = ProviderId(name(&link, one.some_text("provider")?)?);
                let kinds = manifest.connections.iter();
                let kind = kinds.copied().find(|kind| kind.provider == provider);
                let title = kind.map_or(manifest.name, |kind| kind.title);
                let remote = one.object("object")?;
                registry.connector(Arc::new(connector::Remote::new(provider, title, remote)));
            }
            "setting" => {
                let field = one.field()?;
                if field.kind.is_setting() {
                    settings.push(field);
                }
            }
            _ => {}
        }
    }
    if !settings.is_empty() {
        registry.settings(SettingsSchema {
            ext: id,
            fields: settings,
        });
    }
    let translations = answer
        .records("translations")
        .iter()
        .map(|file| {
            Ok((
                kept(file.some_text("language")?),
                kept(file.some_text("source")?),
            ))
        })
        .collect::<Result<Vec<_>, Fault>>()?;
    registry.translations(&translations);
    Ok((manifest, registry))
}

fn provider(link: &Link, record: &mut Args<'_>) -> Result<Proxy, Fault> {
    let id = ProviderId(name(link, record.some_text("id")?)?);
    Ok(Proxy::new(id, record.object("object")?))
}

/// The subcommands a plugin's manifest declares, kept for good.
fn commands(record: &mut Args<'_>) -> Result<&'static [CommandSpec], Fault> {
    let commands = record
        .records("commands")
        .iter()
        .map(|command| {
            Ok(CommandSpec {
                name: kept(command.some_text("name")?),
                help: kept(command.some_text("help")?),
            })
        })
        .collect::<Result<Vec<_>, Fault>>()?;
    Ok(Box::leak(commands.into_boxed_slice()))
}

fn manifest(record: &mut Args<'_>) -> Result<Manifest, Fault> {
    let connections = record.connection_kinds("connections")?;
    // A point or a platform of a newer Rick is none of this one's.
    let points = record.texts("points");
    let platforms = record.texts("platforms");
    let requires = record.uint("requires");
    let commands = commands(record)?;
    let text = |key| record.some_text(key).map(kept);
    Ok(Manifest {
        id: ExtId(text("id")?),
        name: text("name")?,
        description: text("description")?,
        icon: text("icon")?,
        version: Version::parse(record.some_text("version")?)
            .map_err(|error| bad(format!("the plugin's version: {error}")))?,
        // What it was built with says nothing here; it speaks this one's
        // through the adapters.
        api_version: API_VERSION,
        requires: plugin_abi::provider::capabilities_of(requires),
        points: points.iter().filter_map(|n| Points::named(n)).collect(),
        platforms: platforms
            .iter()
            .filter_map(|n| Platforms::named(n))
            .collect(),
        previews: all_kept(&record.texts("previews")),
        markers: all_kept(&record.texts("markers")),
        connections: Box::leak(connections.into_boxed_slice()),
        commands,
        permissions: all_kept(&record.texts("permissions")),
    })
}
