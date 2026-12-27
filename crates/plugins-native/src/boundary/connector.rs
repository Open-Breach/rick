//! A plugin's connectors.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ext::{
    CheckOutcome, Connection, ConnectionCheck, ConnectionForm, ConnectionReaction,
    ConnectionSchema, ConnectionTest, ConnectionTestForm, Connector, Text, async_trait,
};
use plugin_abi::args::{Args, Fault};
use plugin_abi::contract::{
    CONNECTOR_CHECKS, CONNECTOR_CONNECT, CONNECTOR_DISCONNECT, CONNECTOR_IS_CONNECTED,
    CONNECTOR_REACT, CONNECTOR_SCHEMA, CONNECTOR_TEST, CONNECTOR_UPDATE,
};
use plugin_abi::link;
use types::{CancelToken, Error, ProviderId};

/// Whoever follows the connections.
type Tell = Arc<dyn Fn() + Send + Sync>;

/// Counts the changes the plugin tells of.
#[derive(Default)]
struct Changes {
    count: AtomicU64,
    tell: Mutex<Option<Tell>>,
}

/// Which connections are open, and the count of changes before the first of
/// them was asked about.
#[derive(Default)]
struct Kept {
    at: u64,
    open: HashMap<String, bool>,
}

/// A connector of a plugin.
pub(super) struct Remote {
    provider: ProviderId,
    /// What the kind of connection is called in the manifest.
    title: &'static str,
    object: link::Remote,
    changes: Arc<Changes>,
    kept: Mutex<Kept>,
}

fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Remote {
    pub(super) fn new(provider: ProviderId, title: &'static str, object: link::Remote) -> Self {
        let changes = Arc::new(Changes::default());
        let told = Arc::clone(&changes);
        object.on_change(Arc::new(move || {
            told.count.fetch_add(1, Ordering::AcqRel);
            let tell = lock(&told.tell).clone();
            if let Some(tell) = tell {
                tell();
            }
        }));
        Self {
            provider,
            title,
            object,
            changes,
            kept: Mutex::default(),
        }
    }

    /// The answer to `call`, or `otherwise` when the plugin gives none.
    fn answered<T>(&self, call: &str, answer: Result<T, Fault>, otherwise: T) -> T {
        answer.unwrap_or_else(|fault| {
            let provider = self.provider.0;
            tracing::warn!(provider, call, %fault, "a connector does not answer");
            otherwise
        })
    }
}

#[async_trait]
impl Connector for Remote {
    fn provider(&self) -> ProviderId {
        self.provider
    }

    fn schema(&self) -> ConnectionSchema {
        let schema = self.object.call(
            &CONNECTOR_SCHEMA,
            |_| {},
            |mut answer| answer.connection_schema(),
        );
        let bare = ConnectionSchema {
            title: Text(self.title),
            fields: Vec::new(),
        };
        self.answered("schema", schema, bare)
    }

    fn update(&self, connections: Vec<Connection>) {
        let updated = self.object.call(
            &CONNECTOR_UPDATE,
            |args| args.connections("connections", &connections),
            |_| Ok(()),
        );
        self.answered("update", updated, ());
    }

    async fn connect(&self, name: &str) -> Result<(), Error> {
        let connected = self.object.ask(
            &CONNECTOR_CONNECT,
            |args| args.text("name", name),
            |_: Args<'_>| Ok(()),
        );
        Ok(connected.await?)
    }

    fn disconnect(&self, name: &str) {
        let closed = self.object.call(
            &CONNECTOR_DISCONNECT,
            |args| args.text("name", name),
            |_| Ok(()),
        );
        self.answered("disconnect", closed, ());
    }

    fn is_connected(&self, name: &str) -> bool {
        // Read first: a change while the plugin answers makes it ask again.
        let at = self.changes.count.load(Ordering::Acquire);
        {
            let mut kept = lock(&self.kept);
            if kept.at != at {
                *kept = Kept {
                    at,
                    open: HashMap::new(),
                };
            }
            if let Some(open) = kept.open.get(name) {
                return *open;
            }
        }
        let answer = self.object.call(
            &CONNECTOR_IS_CONNECTED,
            |args| args.text("name", name),
            |answer| Ok(answer.bool("yes")),
        );
        let open = self.answered("is_connected", answer, false);
        let mut kept = lock(&self.kept);
        if kept.at == at {
            kept.open.insert(name.to_owned(), open);
        }
        open
    }

    fn on_change(&self, tell: Tell) {
        *lock(&self.changes.tell) = Some(tell);
    }

    fn react(&self, form: &ConnectionForm<'_>) -> ConnectionReaction {
        let reaction = self.object.call(
            &CONNECTOR_REACT,
            |args| args.connection_form(form),
            |mut answer| answer.connection_reaction(),
        );
        self.answered("react", reaction, ConnectionReaction::default())
    }

    fn checks(&self) -> Vec<String> {
        let labels = self.object.call(
            &CONNECTOR_CHECKS,
            |_| {},
            |answer| {
                let labels = answer.texts("labels").into_iter();
                Ok(labels.map(str::to_owned).collect())
            },
        );
        self.answered("checks", labels, Vec::new())
    }

    async fn test(&self, form: &ConnectionTestForm<'_>, cancel: &CancelToken) -> ConnectionTest {
        let test = self.object.ask_to_the_end(
            &CONNECTOR_TEST,
            cancel,
            |args| {
                if let Some(name) = form.name {
                    args.text("name", name);
                }
                args.field_texts("values", form.values);
            },
            |mut end| end.connection_test(),
        );
        match test.await {
            Ok(test) => test,
            Err(fault) => {
                // Nothing was found out, and the dialogue says why, unless
                // the user wants to know no more.
                let mut why = if cancel.is_cancelled() {
                    (CheckOutcome::NotRun, String::new())
                } else {
                    (CheckOutcome::Failed, fault.to_string())
                };
                let checks = self.checks().into_iter().map(|label| {
                    let (outcome, detail) =
                        std::mem::replace(&mut why, (CheckOutcome::NotRun, String::new()));
                    ConnectionCheck {
                        label,
                        outcome,
                        detail,
                    }
                });
                ConnectionTest {
                    checks: checks.collect(),
                    good: false,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::sync::atomic::{AtomicBool, AtomicUsize};

    use plugin_abi::args::Pack;
    use plugin_abi::contract::Call;
    use plugin_abi::link::{Link, Object, Side, Started};

    use super::*;

    /// A plugin of one connector, which is its object 0.
    #[derive(Default)]
    struct Odd {
        /// How often it was asked whether a connection is open.
        asked: AtomicUsize,
        open: AtomicBool,
        /// Whether it says *changed* while it answers.
        restless: AtomicBool,
        link: Mutex<Option<Arc<Link>>>,
    }

    impl Odd {
        fn changed(&self) {
            let link = lock(&self.link).clone();
            link.unwrap_or_else(|| panic!("no link")).changed(0);
        }
    }

    /// Every call but one gets an answer that keeps to no contract.
    impl Object for Odd {
        fn call(
            &self,
            call: &'static Call,
            args: Args<'_>,
            answer: &mut Pack<'_>,
        ) -> Result<(), Fault> {
            match call.name {
                "connector.is_connected" => {
                    self.asked.fetch_add(1, Ordering::SeqCst);
                    let open = self.open.load(Ordering::SeqCst);
                    if self.restless.swap(false, Ordering::SeqCst) {
                        self.open.store(!open, Ordering::SeqCst);
                        self.changed();
                    }
                    match args.some_text("name")? {
                        "panics" => panic!("no such door"),
                        "silent" => {}
                        _ => answer.bool("yes", open),
                    }
                }
                // A field without a key, and a key that is no name.
                "connector.schema" => {
                    answer.text("title", "odd");
                    answer.records("fields", [()], |field, ()| field.name("kind", "check"));
                }
                "connector.react" => answer.records("fill", [()], |one, ()| {
                    one.text("key", "k".repeat(10_000));
                    one.text("text", "x");
                }),
                "connector.checks" => answer.texts("labels", ["first", "second"]),
                _ => return Err(Fault::UnknownCall),
            }
            Ok(())
        }

        fn start(
            &self,
            _: &'static Call,
            args: Args<'_>,
            _: &mut Pack<'_>,
            started: Started,
        ) -> Result<(), Fault> {
            match args.text("name") {
                // Dropped unanswered.
                Some("silent") => drop(started),
                Some("panics") => panic!("no such door"),
                // An end without what it needs.
                _ => started.done(|end| end.bool("good", true)),
            }
            Ok(())
        }
    }

    struct Bare;
    impl Side for Bare {}
    impl Object for Bare {
        fn call(&self, _: &'static Call, _: Args<'_>, _: &mut Pack<'_>) -> Result<(), Fault> {
            Err(Fault::UnknownCall)
        }
    }

    fn odd() -> (Arc<Odd>, Remote) {
        let odd = Arc::new(Odd::default());
        let host = Link::new(Box::new(Bare), |_| Arc::new(Bare));
        let plugin = Link::new(Box::new(Bare), |_| Arc::clone(&odd) as Arc<dyn Object>);
        // SAFETY: the tables of two links, which are never freed.
        unsafe {
            plugin.meet(host.table()).unwrap_or_else(|e| panic!("{e}"));
            host.meet(plugin.table()).unwrap_or_else(|e| panic!("{e}"));
        }
        *lock(&odd.link) = Some(plugin);
        (
            odd,
            Remote::new(ProviderId("odd"), "Odd", host.other_side()),
        )
    }

    #[test]
    fn whether_a_connection_is_open_is_asked_once_until_it_changed() {
        let (odd, there) = odd();
        let asked = || odd.asked.load(Ordering::SeqCst);
        for _ in 0..100 {
            assert!(!there.is_connected("a"));
            assert!(!there.is_connected("b"));
        }
        assert_eq!(asked(), 2);

        let told = Arc::new(AtomicUsize::new(0));
        let tell = Arc::clone(&told);
        there.on_change(Arc::new(move || {
            tell.fetch_add(1, Ordering::SeqCst);
        }));
        odd.open.store(true, Ordering::SeqCst);
        assert!(!there.is_connected("a"), "nobody said so");
        odd.changed();
        assert_eq!(told.load(Ordering::SeqCst), 1);
        for _ in 0..100 {
            assert!(there.is_connected("a"));
        }
        assert_eq!(asked(), 3);

        // An answer that was old when it came is not kept.
        odd.restless.store(true, Ordering::SeqCst);
        odd.changed();
        assert!(there.is_connected("a"));
        assert!(!there.is_connected("a"));
        assert!(!there.is_connected("a"));
        assert_eq!(asked(), 5);
    }

    #[test]
    fn a_connector_that_answers_wrongly_does_no_harm() {
        let (odd, there) = odd();
        assert!(!there.is_connected("panics"));
        assert!(!there.is_connected("silent"));
        // Not asked for in every frame either.
        assert!(!there.is_connected("panics"));
        assert_eq!(odd.asked.load(Ordering::SeqCst), 2);

        let schema = there.schema();
        assert_eq!((schema.title, schema.fields.len()), (Text("Odd"), 0));
        there.update(vec![Connection::default()]);
        there.disconnect("a");
        let form = ConnectionForm {
            values: &BTreeMap::new(),
            edited: &BTreeSet::new(),
            changed: None,
            settled: true,
        };
        assert_eq!(there.react(&form), ConnectionReaction::default());

        for name in ["silent", "panics", "any"] {
            let form = ConnectionTestForm {
                name: Some(name),
                values: &BTreeMap::new(),
            };
            let cancel = CancelToken::new();
            let test = ext::runtime::block_on(there.test(&form, &cancel));
            assert!(!test.good, "{name}");
            let found: Vec<_> = test.checks.iter().map(|c| (&*c.label, c.outcome)).collect();
            let wanted = [
                ("first", CheckOutcome::Failed),
                ("second", CheckOutcome::NotRun),
            ];
            assert_eq!(found, wanted, "{name}");
            assert_ne!(test.checks[0].detail, "", "{name}");
            // Whom it was cancelled for does not read of a failure.
            cancel.cancel();
            let test = ext::runtime::block_on(there.test(&form, &cancel));
            let not_run = |check: &ConnectionCheck| check.outcome == CheckOutcome::NotRun;
            assert!(test.checks.iter().all(not_run), "{name}");
        }
        let failed = ext::runtime::block_on(there.connect("silent"));
        assert!(failed.is_err());
        assert!(ext::runtime::block_on(there.connect("panics")).is_err());
    }
}
