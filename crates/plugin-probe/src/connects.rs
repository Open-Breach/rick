//! What stands in for the plugins with connections: a connector whose
//! dialogue reacts and tests, which asks the user about a house it does not
//! know and for a token, keeps the token where Rick keeps secrets, and says
//! when a connection was opened or closed.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use ext::{
    CheckOutcome, Connection, ConnectionCheck, ConnectionForm, ConnectionReaction,
    ConnectionSchema, ConnectionSection, ConnectionSpec, ConnectionTest, ConnectionTestForm,
    Connector, Field, Host, Prompts, Text, async_trait, secret_key, t,
};
use types::{CancelToken, Error, ProviderId};

use crate::ID;
use crate::stand_in::PROVIDER;

/// The kind of connection the manifest declares.
pub const KINDS: &[ConnectionSpec] = &[ConnectionSpec {
    provider: PROVIDER,
    section: ConnectionSection::Cloud,
    title: "Probe door",
}];

/// The one token that opens anything.
pub const TOKEN: &str = "sesame-4711";

/// A house whose door falls shut again by itself.
pub const DRAUGHTY: &str = "draughty";

/// A house whose test goes on until it is cancelled.
pub const SLOW: &str = "slow";

/// A house whose test panics.
pub const HAUNTED: &str = "haunted";

/// Whoever follows the connections.
type Tell = Arc<dyn Fn() + Send + Sync>;

/// Connections to doors of houses.
pub struct Doors {
    host: Arc<dyn Host>,
    prompts: Option<Arc<Prompts>>,
    /// Each with whether it is open.
    all: Mutex<BTreeMap<String, (Connection, bool)>>,
    tell: Mutex<Option<Tell>>,
    this: Weak<Self>,
}

fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(PoisonError::into_inner)
}

fn refused(why: &str) -> Error {
    Error::Extension {
        ext: ID,
        source: why.into(),
    }
}

impl Doors {
    /// No connections yet.
    #[must_use]
    pub fn new(host: Arc<dyn Host>, prompts: Option<Arc<Prompts>>) -> Arc<Self> {
        Arc::new_cyclic(|this| Self {
            host,
            prompts,
            all: Mutex::default(),
            tell: Mutex::default(),
            this: Weak::clone(this),
        })
    }

    fn changed(&self) {
        let tell = lock(&self.tell).clone();
        if let Some(tell) = tell {
            tell();
        }
    }

    fn open(&self, name: &str, open: bool) {
        if let Some(door) = lock(&self.all).get_mut(name) {
            door.1 = open;
        }
        self.changed();
    }

    /// The token of the connection `name`, as Rick keeps it.
    async fn kept(&self, name: &str) -> Result<Option<String>, Error> {
        let (host, key) = (Arc::clone(&self.host), secret_key(PROVIDER, name, "token"));
        ext::blocking(move || host.get_secret(&key)).await
    }

    async fn keep(&self, name: &str, token: String) -> Result<(), Error> {
        let (host, key) = (Arc::clone(&self.host), secret_key(PROVIDER, name, "token"));
        ext::blocking(move || host.store_secret(&key, &token)).await
    }

    /// The token, asked for when Rick has none.
    async fn token(&self, name: &str) -> Result<String, Error> {
        if let Some(token) = self.kept(name).await? {
            return Ok(token);
        }
        let prompts = self.prompts.as_ref();
        let prompts = prompts.ok_or_else(|| refused("nobody to ask for the token"))?;
        let title = t!("probe-door-token", name = name);
        let typed = prompts.secret(title, "", Some(true)).await;
        let (token, remember) = typed.ok_or(Error::Cancelled)?;
        if remember {
            self.keep(name, token.clone()).await?;
        }
        Ok(token)
    }
}

#[async_trait]
impl Connector for Doors {
    fn provider(&self) -> ProviderId {
        PROVIDER
    }

    fn schema(&self) -> ConnectionSchema {
        let names = lock(&self.all).keys().cloned().collect::<Vec<_>>();
        let others = std::iter::once(String::new()).chain(names).collect();
        ConnectionSchema {
            title: Text("probe-connection"),
            fields: vec![
                Field::text("house", Text("probe-connection-house"), "", "there").required(),
                Field::integer("door", Text("probe-connection-door"), 1, 1, 99),
                Field::section(Some(t!("probe-connection")), true),
                Field::choice("behind", Text("probe-connection-behind"), others, 0),
                Field::secret("token", Text("probe-connection-token")),
            ],
        }
    }

    fn update(&self, connections: Vec<Connection>) {
        tracing::debug!(?connections, "probe: connections");
        let mut all = lock(&self.all);
        let old = std::mem::take(&mut *all);
        for connection in connections {
            let same = old.get(&connection.name);
            let open = same.is_some_and(|(before, open)| *open && *before == connection);
            all.insert(connection.name.clone(), (connection, open));
        }
        drop(all);
        self.changed();
    }

    /// A house nobody has seen is asked about first, the token then.
    async fn connect(&self, name: &str) -> Result<(), Error> {
        let door = lock(&self.all).get(name).cloned();
        let (door, _) = door.ok_or(Error::NotFound)?;
        let house = door.get("house").unwrap_or_default().to_owned();
        let prompts = self.prompts.as_ref();
        let prompts = prompts.ok_or_else(|| refused("nobody to ask about the house"))?;
        let ways = vec![t!("probe-door-trust"), t!("probe-door-away")];
        let trusted = prompts.choose(t!("probe-door-unknown"), house.as_str(), ways, 1, true);
        if trusted.await != Some(0) {
            return Err(refused("the house is not trusted"));
        }
        if self.token(name).await? != TOKEN {
            return Err(Error::PermissionDenied);
        }
        self.open(name, true);
        if house == DRAUGHTY
            && let Some(this) = self.this.upgrade()
        {
            let name = name.to_owned();
            ext::runtime::handle().spawn(async move {
                tokio::time::sleep(Duration::from_millis(50)).await;
                this.open(&name, false);
            });
        }
        Ok(())
    }

    fn disconnect(&self, name: &str) {
        self.open(name, false);
    }

    fn is_connected(&self, name: &str) -> bool {
        lock(&self.all).get(name).is_some_and(|(_, open)| *open)
    }

    fn on_change(&self, tell: Tell) {
        *lock(&self.tell) = Some(tell);
    }

    /// Takes the door typed onto the house (`there#7`) apart, and knows the
    /// door of one house.
    fn react(&self, form: &ConnectionForm<'_>) -> ConnectionReaction {
        let mut reaction = ConnectionReaction::default();
        let house = form.get("house");
        if let Some((house, door)) = house.split_once('#').filter(|_| form.settled) {
            reaction.rewrite.push(("house", house.to_owned()));
            reaction.rewrite.push(("door", door.to_owned()));
        } else if house == "there" && form.changed == Some("house") && !form.is_edited("door") {
            reaction.fill.push(("door", "7".to_owned()));
            let note = t!("probe-connection-known");
            reaction.notes.push(("house", note));
        }
        reaction
    }

    fn checks(&self) -> Vec<String> {
        vec![
            t!("probe-check-there"),
            t!("probe-check-token"),
            t!("probe-check-behind"),
        ]
    }

    async fn test(&self, form: &ConnectionTestForm<'_>, cancel: &CancelToken) -> ConnectionTest {
        tracing::debug!(?form, "probe: testing a connection");
        let house = form.get("house");
        assert!(house != HAUNTED, "the probe panics in a connection test");
        if house == SLOW {
            cancel.cancelled().await;
        }
        let there = match house {
            _ if cancel.is_cancelled() => (CheckOutcome::NotRun, String::new()),
            "there" | DRAUGHTY => (CheckOutcome::Passed, String::new()),
            _ => (CheckOutcome::Failed, format!("nobody knows {house}")),
        };
        let token = match (form.get("token"), form.name) {
            ("", Some(name)) => self.kept(name).await.ok().flatten().unwrap_or_default(),
            (typed, _) => typed.to_owned(),
        };
        let good = there.0 == CheckOutcome::Passed && token == TOKEN;
        let opens = match there.0 {
            CheckOutcome::Passed if good => (CheckOutcome::Passed, String::new()),
            CheckOutcome::Passed => (CheckOutcome::Failed, "the token is refused".to_owned()),
            _ => (CheckOutcome::NotRun, String::new()),
        };
        let behind = match form.get("behind") {
            "" if good => (CheckOutcome::Info, "there is nothing behind".to_owned()),
            _ if good => (CheckOutcome::Passed, String::new()),
            _ => (CheckOutcome::NotRun, String::new()),
        };
        let found = self.checks().into_iter().zip([there, opens, behind]);
        let checks = found.map(|(label, (outcome, detail))| ConnectionCheck {
            label,
            outcome,
            detail,
        });
        ConnectionTest {
            checks: checks.collect(),
            good,
        }
    }
}
