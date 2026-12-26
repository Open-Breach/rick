//! A plugin's actions.

use std::sync::Arc;

use ext::{
    Action, ActionCtx, ActionGroup, ActionId, ActionOutcome, ActionRole, Availability, JobRunner,
    MenuPlace, Shortcut, Text, Together, UiHost, View,
};
use plugin_abi::args::{Args, Fault, Pack};
use plugin_abi::contract::{
    ACTIONS_AVAILABILITY, ACTIONS_RUN, Call, OUTCOME, UI_CONFIRM, UI_NOTIFY, UI_PROMPT, UI_SHOW,
};
use plugin_abi::convert::Named;
use plugin_abi::link::{self, Object};
use types::{Error, JobId};

use super::console::Terminal;
use super::jobs::Jobs;
use super::name;

/// All actions of a plugin: the plugin itself answers for them.
pub(super) struct Actions(link::Remote);

impl Actions {
    pub(super) fn new(plugin: link::Remote) -> Self {
        Self(plugin)
    }
}

impl Together for Actions {
    fn availabilities(&self, actions: &[ActionId], ctx: &ActionCtx) -> Vec<Availability> {
        let answers = self.0.call(
            &ACTIONS_AVAILABILITY,
            |args| {
                args.action_ctx("context", ctx);
                args.texts("actions", actions.iter().map(|id| id.0));
            },
            |answer| answer.availabilities("answers"),
        );
        let mut answers = answers.unwrap_or_else(|fault| {
            tracing::warn!(%fault, "a plugin does not say whether its actions apply");
            Vec::new()
        });
        answers.resize(actions.len(), Availability::Hidden);
        answers
    }
}

/// One of them.
pub(super) struct Remote {
    all: Arc<Actions>,
    id: ActionId,
    label: Text,
    group: ActionGroup,
    icon: &'static str,
    menu_place: Option<MenuPlace>,
    app_menu: bool,
    role: Option<ActionRole>,
    shortcut: Option<Shortcut>,
}

impl Remote {
    /// The action `record` describes, of the plugin called `plugin`.
    pub(super) fn read(
        all: &Arc<Actions>,
        plugin: &'static str,
        record: &Args<'_>,
    ) -> Result<Self, Fault> {
        let link = record.link();
        let named = |key| name(link, record.some_text(key)?);
        let group = match record.name("group", &plugin_abi::contract::GROUP)? {
            "core" => ActionGroup::Core,
            // A group of a newer plugin is read as this one, and may come
            // without a label.
            _ => ActionGroup::Extension {
                label: Text(match record.text("group_label") {
                    Some(label) => name(link, label)?,
                    None => plugin,
                }),
                icon: name(link, record.text("group_icon").unwrap_or_default())?,
            },
        };
        Ok(Self {
            all: Arc::clone(all),
            id: ActionId(named("id")?),
            label: Text(named("label")?),
            group,
            icon: named("icon")?,
            menu_place: record
                .text("menu_place")
                .and_then(<MenuPlace as Named>::named),
            app_menu: record.bool("app_menu"),
            role: record.text("role").and_then(<ActionRole as Named>::named),
            shortcut: record.text("shortcut").and_then(|text| text.parse().ok()),
        })
    }
}

impl Action for Remote {
    fn id(&self) -> ActionId {
        self.id
    }

    fn label(&self) -> Text {
        self.label
    }

    fn group(&self) -> ActionGroup {
        self.group
    }

    fn icon(&self) -> &'static str {
        self.icon
    }

    fn menu_place(&self) -> Option<MenuPlace> {
        self.menu_place
    }

    fn app_menu(&self) -> bool {
        self.app_menu
    }

    fn role(&self) -> Option<ActionRole> {
        self.role
    }

    fn default_shortcut(&self) -> Option<Shortcut> {
        self.shortcut
    }

    fn availability(&self, ctx: &ActionCtx) -> Availability {
        self.all
            .availabilities(&[self.id], ctx)
            .pop()
            .unwrap_or(Availability::Hidden)
    }

    fn together(&self) -> Option<Arc<dyn Together>> {
        Some(Arc::clone(&self.all) as Arc<dyn Together>)
    }

    fn run(
        &self,
        ctx: ActionCtx,
        jobs: &JobRunner,
        ui: &dyn UiHost,
    ) -> Result<ActionOutcome, Error> {
        let plugin = &self.all.0;
        let outcome = plugin.link().lend(&Ui(ui), |ui| {
            plugin.call(
                &ACTIONS_RUN,
                |args| {
                    args.action_ctx("context", &ctx);
                    args.text("action", self.id.0);
                    args.object("jobs", Arc::new(Jobs(jobs.clone())));
                    args.lent("ui", ui);
                },
                outcome,
            )
        });
        Ok(outcome?)
    }
}

fn outcome(mut answer: Args<'_>) -> Result<ActionOutcome, Fault> {
    let missing = || Fault::Failed(Error::Unsupported("the plugin did not say what it started"));
    match answer.name("outcome", &OUTCOME)? {
        "started" => {
            let id = answer.uint("job").ok_or_else(missing)?;
            Ok(ActionOutcome::Started(JobId(id)))
        }
        "console" => {
            let console = Terminal::new(answer.object("console")?);
            Ok(ActionOutcome::View(View::Console(Arc::new(console))))
        }
        _ => Ok(ActionOutcome::Done),
    }
}

/// Rick's user interface, lent to a plugin while its action runs.
struct Ui<'a>(&'a dyn UiHost);

impl Object for Ui<'_> {
    fn call(
        &self,
        call: &'static Call,
        args: Args<'_>,
        answer: &mut Pack<'_>,
    ) -> Result<(), Fault> {
        let text = args.some_text("text")?;
        if call.name == UI_NOTIFY.name {
            self.0.notify(args.named("level")?, text);
        } else if call.name == UI_SHOW.name {
            self.0.show(args.some_text("title")?, text);
        } else if call.name == UI_CONFIRM.name {
            answer.bool("yes", self.0.confirm(args.some_text("title")?, text));
        } else if call.name == UI_PROMPT.name {
            match self.0.prompt(args.some_text("title")?, text) {
                Some(typed) => answer.text("text", typed),
                None => answer.nothing("text"),
            }
        } else {
            return Err(Fault::UnknownCall);
        }
        Ok(())
    }
}
