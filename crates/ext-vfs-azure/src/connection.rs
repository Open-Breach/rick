//! The connections: what the application hands the connector, and one
//! client per storage account, built on first use.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ext::Host;
use ext::Text;
use ext::{
    Connection, ConnectionForm, ConnectionReaction, ConnectionSchema, ConnectionTest,
    ConnectionTestForm, Connector, Field, async_trait, secret_key,
};
use types::{CancelToken, Error, ProviderId};

use crate::PROVIDER_ID;
use crate::client::{AzureClient, message};

/// The field keys of the *Add connection…* dialogue and `rick.toml`.
pub mod field {
    /// The storage account name.
    pub const ACCOUNT: &str = "account";
    /// The account key, base64, in the keychain.
    pub const KEY: &str = "key";
    /// The account's own address, as Azure shows it, or an emulator's
    /// endpoint (scheme, host and port); the public service when empty.
    pub const ENDPOINT: &str = "endpoint";
}

/// The fields of the dialogue, in display order.
#[must_use]
pub fn schema() -> ConnectionSchema {
    ConnectionSchema {
        title: Text("azure-azure-blob"),
        fields: vec![
            Field::text(field::ACCOUNT, Text("azure-storage-account"), "", "").required(),
            Field::secret(field::KEY, Text("azure-account-key")).required(),
            Field::text(
                field::ENDPOINT,
                Text("azure-endpoint-empty-for-azure"),
                "",
                "",
            ),
        ],
    }
}

/// One connection as the user made it, and its client once built.
struct Conn {
    settings: Connection,
    client: tokio::sync::Mutex<Option<Arc<AzureClient>>>,
    /// Whether there is a client, for those who cannot wait for the lock.
    /// It changes with that held.
    open: AtomicBool,
}

/// Whoever follows the connections.
type Tell = Arc<dyn Fn() + Send + Sync>;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Runs `work` where it may wait: the plugin has one thread for everything
/// else, and to read a secret, a file or the system's certificates takes as
/// long as it takes.
pub(crate) async fn waiting<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, Error> + Send + 'static,
) -> Result<T, Error> {
    ext::runtime::blocking(work)
        .await
        .unwrap_or_else(|lost| Err(Error::Io(std::io::Error::other(lost))))
}

/// The connector: the connections the application handed over and their
/// clients.
pub struct AzureConnections {
    host: Arc<dyn Host>,
    schema: ConnectionSchema,
    conns: Mutex<BTreeMap<String, Arc<Conn>>>,
    tell: Mutex<Option<Tell>>,
}

impl std::fmt::Debug for AzureConnections {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AzureConnections")
            .field("names", &self.names())
            .finish_non_exhaustive()
    }
}

impl AzureConnections {
    /// No connections yet; the application hands them over through
    /// [`Connector::update`].
    #[must_use]
    pub fn new(host: Arc<dyn Host>) -> Self {
        Self {
            host,
            schema: schema(),
            conns: Mutex::new(BTreeMap::new()),
            tell: Mutex::new(None),
        }
    }

    /// Says that a connection was opened or closed. No lock is held here:
    /// whoever hears of it may ask at once.
    fn changed(&self) {
        let tell = lock(&self.tell).clone();
        if let Some(tell) = tell {
            tell();
        }
    }

    /// The connections' names, sorted.
    #[must_use]
    pub fn names(&self) -> Vec<String> {
        lock(&self.conns).keys().cloned().collect()
    }

    fn conn(&self, name: &str) -> Result<Arc<Conn>, Error> {
        lock(&self.conns).get(name).cloned().ok_or(Error::NotFound)
    }

    /// The account key of the connection `name`, from the keychain.
    async fn key_of(&self, name: &str) -> Result<String, Error> {
        let host = Arc::clone(&self.host);
        let key = secret_key(PROVIDER_ID, name, field::KEY);
        waiting(move || host.get_secret(&key))
            .await?
            .ok_or_else(|| message(ext::t!("azure-no-key-in-keychain", name = name)))
    }

    /// The client of `name`, built on first use with the key from the
    /// keychain.
    pub(crate) async fn client(&self, name: &str) -> Result<Arc<AzureClient>, Error> {
        let conn = self.conn(name)?;
        let mut slot = conn.client.lock().await;
        if let Some(client) = slot.as_ref() {
            return Ok(Arc::clone(client));
        }
        let settings = &conn.settings;
        let account = settings
            .get(field::ACCOUNT)
            .ok_or_else(|| message(ext::t!("azure-no-account", name = name)))?;
        let secret = self.key_of(name).await?;
        let account = account.to_owned();
        let endpoint = settings.get(field::ENDPOINT).unwrap_or_default().to_owned();
        let client = waiting(move || AzureClient::new(&account, &secret, &endpoint));
        let client = Arc::new(client.await?);
        *slot = Some(Arc::clone(&client));
        conn.open.store(true, Ordering::Release);
        drop(slot);
        self.changed();
        Ok(client)
    }
}

#[async_trait]
impl Connector for AzureConnections {
    fn provider(&self) -> ProviderId {
        PROVIDER_ID
    }

    fn schema(&self) -> ConnectionSchema {
        self.schema.clone()
    }

    /// Keeps the client of a connection whose settings did not change,
    /// drops the rest.
    fn update(&self, connections: Vec<Connection>) {
        let mut conns = lock(&self.conns);
        let old = std::mem::take(&mut *conns);
        for connection in connections {
            let kept = old
                .get(&connection.name)
                .filter(|c| c.settings == connection)
                .cloned();
            let conn = kept.unwrap_or_else(|| {
                Arc::new(Conn {
                    settings: connection.clone(),
                    client: tokio::sync::Mutex::new(None),
                    open: AtomicBool::new(false),
                })
            });
            conns.insert(connection.name, conn);
        }
        let closed = old.iter().any(|(name, conn)| {
            let kept = conns.get(name).is_some_and(|now| Arc::ptr_eq(now, conn));
            !kept && conn.open.load(Ordering::Acquire)
        });
        drop(conns);
        if closed {
            self.changed();
        }
    }

    /// Builds the client and lists the containers, so a wrong key is
    /// reported now.
    async fn connect(&self, name: &str) -> Result<(), Error> {
        let client = self.client(name).await?;
        client.list_containers().await.map(|_| ())
    }

    fn disconnect(&self, name: &str) {
        let closed = self.conn(name).is_ok_and(|conn| {
            let slot = conn.client.try_lock();
            slot.is_ok_and(|mut slot| {
                conn.open.store(false, Ordering::Release);
                slot.take().is_some()
            })
        });
        if closed {
            self.changed();
        }
    }

    fn is_connected(&self, name: &str) -> bool {
        self.conn(name)
            .is_ok_and(|conn| conn.open.load(Ordering::Acquire))
    }

    fn on_change(&self, tell: Tell) {
        *lock(&self.tell) = Some(tell);
    }

    /// The one thing to say about the form: an empty endpoint is Azure's
    /// own.
    fn react(&self, form: &ConnectionForm<'_>) -> ConnectionReaction {
        let mut reaction = ConnectionReaction::default();
        if form.get(field::ENDPOINT).is_empty() {
            reaction
                .notes
                .push((field::ENDPOINT, ext::t!("azure-endpoint-note")));
        }
        reaction
    }

    fn checks(&self) -> Vec<String> {
        crate::check::labels().into()
    }

    /// The three checks of specs/s3-connection.md 3.2 on the form's
    /// values. The account key is the one typed; in *Edit…*, left empty,
    /// it is the keychain's, read and never written.
    async fn test(&self, form: &ConnectionTestForm<'_>, cancel: &CancelToken) -> ConnectionTest {
        let typed = form.get(field::KEY);
        let key = match (typed.is_empty(), form.name) {
            (false, _) => Ok(typed.to_owned()),
            (true, Some(name)) => self.key_of(name).await,
            (true, None) => Err(message(ext::t!("azure-test-no-key"))),
        };
        crate::check::run(form, key, ext::CHECK_TIMEOUT, cancel).await
    }
}
