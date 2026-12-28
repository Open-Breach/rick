//! The plugin itself, its object 0: it registers, and answers for its
//! actions.

use std::sync::{Arc, OnceLock};

use ext::{
    Action, ActionGroup, CliCommand, Connector, Decorator, Extension, Field, Manifest, Previewer,
    Provider, Registry, SearchIndex, SearchScope,
};
use plugin_abi::args::{Args, Fault, Pack, bad};
use plugin_abi::contract::{ACTIONS_AVAILABILITY, ACTIONS_RUN, Call, PLUGIN_REGISTER};
use plugin_abi::link::{Link, Object};
use plugin_abi::provider::Served;
use types::Error;

use crate::command::Command;
use crate::connector::Connects;
use crate::decorator::Decorates;
use crate::preview::Preview;
use crate::search::Searches;
use crate::{action, hooks, services};

pub(crate) struct Plugin {
    ctor: fn() -> Arc<dyn Extension>,
    actions: OnceLock<Vec<Arc<dyn Action>>>,
}

impl Plugin {
    pub(crate) fn new(ctor: fn() -> Arc<dyn Extension>) -> Self {
        Self {
            ctor,
            actions: OnceLock::new(),
        }
    }

    fn actions(&self) -> &[Arc<dyn Action>] {
        self.actions.get().map_or(&[], Vec::as_slice)
    }

    fn register(&self, mut args: Args<'_>, answer: &mut Pack<'_>) -> Result<(), Fault> {
        let link = Arc::clone(args.link());
        hooks::install(&link, args.named("log")?);
        let extension = (self.ctor)();
        let mut registry = services::registry(&mut args);
        registry.load(&*extension)?;
        let manifest = extension.manifest();
        carried(manifest, &registry)?;
        if self.actions.set(registry.actions().to_vec()).is_err() {
            return Err(bad("the plugin has registered"));
        }
        answer.record("manifest", |record| describe(record, manifest));
        answer.records("contributions", all(&registry), |r, c| {
            contribute(&link, r, &c);
        });
        let files = registry.translation_files();
        answer.records("translations", files, |file, (language, source)| {
            file.text("language", *language);
            file.text("source", *source);
        });
        Ok(())
    }
}

impl Object for Plugin {
    fn call(
        &self,
        call: &'static Call,
        args: Args<'_>,
        answer: &mut Pack<'_>,
    ) -> Result<(), Fault> {
        if call.name == PLUGIN_REGISTER.name {
            self.register(args, answer)
        } else if call.name == ACTIONS_AVAILABILITY.name {
            action::availability(self.actions(), args, answer)
        } else if call.name == ACTIONS_RUN.name {
            action::run(self.actions(), args, answer)
        } else {
            Err(Fault::UnknownCall)
        }
    }
}

/// Refuses what the protocol has no call for, rather than leave it out.
fn carried(manifest: &Manifest, registry: &Registry) -> Result<(), Fault> {
    let schemas = registry.settings_schemas();
    let foreign = schemas.iter().any(|schema| schema.ext != manifest.id);
    let mut fields = schemas.iter().flat_map(|schema| &schema.fields);
    let other = fields.any(|field| !field.kind.is_setting());
    let missing = [
        (foreign, "a setting of another plugin"),
        (other, "a setting of a kind that is for forms"),
    ];
    match missing.iter().find(|(there, _)| *there) {
        None => Ok(()),
        Some((_, what)) => Err(Fault::Failed(Error::Extension {
            ext: manifest.id,
            source: format!("{what} cannot be registered by a plugin of this kind yet").into(),
        })),
    }
}

fn describe(record: &mut Pack<'_>, manifest: &Manifest) {
    record.text("id", manifest.id.0);
    record.text("name", manifest.name);
    record.text("description", manifest.description);
    record.text("icon", manifest.icon);
    record.text("version", manifest.version.to_string());
    record.uint("requires", manifest.requires.bits().into());
    record.names("points", manifest.points.names());
    record.names("platforms", manifest.platforms.names());
    record.texts("previews", manifest.previews.iter().copied());
    record.texts("markers", manifest.markers.iter().copied());
    record.records("commands", manifest.commands, |record, command| {
        record.text("name", command.name);
        record.text("help", command.help);
    });
    record.connection_kinds("connections", manifest.connections);
    record.texts("permissions", manifest.permissions.iter().copied());
}

enum Contribution<'a> {
    Previewer(&'a Arc<dyn Previewer>),
    Action(&'a Arc<dyn Action>),
    Provider(&'a Arc<dyn Provider>),
    View(&'a (String, Arc<dyn Provider>)),
    Decorator(&'a Arc<dyn Decorator>),
    Setting(&'a Field),
    SearchIndex(&'a Arc<dyn SearchIndex>),
    Command(&'a Arc<dyn CliCommand>),
    Connector(&'a Arc<dyn Connector>),
}

fn all(registry: &Registry) -> impl Iterator<Item = Contribution<'_>> {
    let previewers = registry.previewers().iter().map(Contribution::Previewer);
    let actions = registry.actions().iter().map(Contribution::Action);
    let providers = registry.providers().iter().map(Contribution::Provider);
    let views = registry.views().iter().map(Contribution::View);
    let decorators = registry.decorators().iter().map(Contribution::Decorator);
    let schemas = registry.settings_schemas().iter();
    let settings = schemas.flat_map(|schema| schema.fields.iter().map(Contribution::Setting));
    let indexes = registry.search_indexes().iter();
    let indexes = indexes.map(Contribution::SearchIndex);
    let commands = registry.commands().iter().map(Contribution::Command);
    let connectors = registry.connectors().iter().map(Contribution::Connector);
    previewers
        .chain(actions)
        .chain(providers)
        .chain(views)
        .chain(decorators)
        .chain(settings)
        .chain(indexes)
        .chain(commands)
        .chain(connectors)
}

fn contribute(link: &Arc<Link>, record: &mut Pack<'_>, contribution: &Contribution<'_>) {
    match contribution {
        Contribution::Previewer(previewer) => record.record("previewer", |r| {
            r.object("object", Arc::new(Preview(Arc::clone(previewer))));
            r.named("reads", previewer.reads());
        }),
        Contribution::Action(action) => record.record("action", |r| describe_action(r, &***action)),
        Contribution::Provider(provider) => record.record("provider", |r| {
            r.object("object", Arc::new(Served(Arc::clone(provider))));
            r.text("id", provider.id().0);
        }),
        Contribution::View((name, provider)) => record.record("view", |r| {
            r.object("object", Arc::new(Served(Arc::clone(provider))));
            r.text("id", provider.id().0);
            r.text("name", name.clone());
        }),
        Contribution::Decorator(decorator) => record.record("decorator", |r| {
            r.object_with("object", |number| {
                Decorates::behind(link, number, Arc::clone(decorator))
            });
            r.text("id", decorator.id().0);
            r.records("columns", decorator.columns(), |column, from| {
                column.text("id", from.id.0);
                column.text("label", from.label.0);
            });
            // Said where it holds: a Rick of protocol 1 knows neither.
            if decorator.offers_timelines() {
                r.bool("timelines", true);
            }
            if !decorator.reads_entries() {
                r.bool("without_entries", true);
            }
        }),
        Contribution::Command(command) => record.record("command", |r| {
            r.object("object", Arc::new(Command(Arc::clone(command))));
            r.text("name", command.name());
        }),
        Contribution::Setting(field) => record.record("setting", |r| r.field(field)),
        Contribution::SearchIndex(index) => record.record("search_index", |r| {
            r.object_with("object", |number| {
                Searches::behind(link, number, Arc::clone(index))
            });
            r.text("id", index.id().0);
            if let SearchScope::Under(at) = index.scope() {
                r.own_location("under", at);
            }
        }),
        Contribution::Connector(connector) => record.record("connector", |r| {
            r.object_with("object", |number| {
                Connects::behind(link, number, Arc::clone(connector))
            });
            r.text("provider", connector.provider().0);
        }),
    }
}

fn describe_action(record: &mut Pack<'_>, action: &dyn Action) {
    record.text("id", action.id().0);
    record.text("label", action.label().0);
    match action.group() {
        ActionGroup::Core => record.name("group", "core"),
        ActionGroup::Extension { label, icon } => {
            record.name("group", "extension");
            record.text("group_label", label.0);
            record.text("group_icon", icon);
        }
    }
    record.text("icon", action.icon());
    if let Some(place) = action.menu_place() {
        record.named("menu_place", place);
    }
    record.bool("app_menu", action.app_menu());
    if let Some(role) = action.role() {
        record.named("role", role);
    }
    if let Some(shortcut) = action.default_shortcut() {
        record.text("shortcut", shortcut.to_string());
    }
}
