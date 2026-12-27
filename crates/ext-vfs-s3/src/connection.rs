//! The connections: what the application hands the connector, and one
//! client per account, built on first use.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ext::Host;
use ext::Text;
use ext::{
    Connection, ConnectionForm, ConnectionReaction, ConnectionSchema, ConnectionTest,
    ConnectionTestForm, Connector, Field, async_trait, secret_key, t,
};
use types::{CancelToken, Error, ProviderId};

use crate::PROVIDER_ID;
use crate::client::{Bucket, S3Client, message};
use crate::recognition::recognise;

/// The field keys of the *Add connection…* dialogue and `rick.toml`.
pub mod field {
    /// The endpoint: scheme, host and port; AWS's own when empty.
    pub const ENDPOINT: &str = "endpoint";
    /// The region, `us-east-1` by default; `auto` for R2.
    pub const REGION: &str = "region";
    /// The access key id.
    pub const ACCESS_KEY: &str = "access_key";
    /// The secret access key, in the keychain.
    pub const SECRET_KEY: &str = "secret_key";
    /// The buckets the connection shows at its root, as typed: names
    /// separated by commas. Empty, the root lists the account's buckets.
    pub const BUCKETS: &str = "buckets";
    /// Path-style addressing (`endpoint/bucket/key`) rather than the
    /// bucket as a host name; on by default, what `MinIO` and R2 take.
    pub const PATH_STYLE: &str = "path_style";
}

/// The region a connection signs with when nothing says another: what
/// the generic S3-compatible stores take.
const DEFAULT_REGION: &str = "us-east-1";

/// The fields of the dialogue, in display order.
#[must_use]
pub fn schema() -> ConnectionSchema {
    ConnectionSchema {
        title: Text("s3-s3"),
        fields: vec![
            Field::text(field::ENDPOINT, Text("s3-endpoint-empty-for-aws"), "", ""),
            Field::text(field::REGION, Text("s3-region"), DEFAULT_REGION, ""),
            Field::text(field::ACCESS_KEY, Text("s3-access-key"), "", "").required(),
            Field::secret(field::SECRET_KEY, Text("s3-secret-key")).required(),
            Field::text(field::BUCKETS, Text("s3-buckets"), "", ""),
            Field::check(field::PATH_STYLE, Text("s3-path-style-addressing"), true),
        ],
    }
}

/// The names in a *Buckets* field: split on commas, trimmed, without the
/// empty entries and the repeats, in the order typed
/// (specs/s3-connection.md 1.1).
#[must_use]
pub fn bucket_names(text: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for name in text.split(',').map(str::trim) {
        if !name.is_empty() && !names.iter().any(|known| known == name) {
            names.push(name.to_owned());
        }
    }
    names
}

/// An endpoint as typed or pasted, taken apart: the endpoint without a
/// path, and the bucket its path named. The address Cloudflare's dashboard
/// shows for a bucket, `https://<account>.r2.cloudflarestorage.com/<bucket>`,
/// is an endpoint and a bucket; the client would drop the path on every
/// request, so the name goes to *Buckets* instead (specs/s3-connection.md
/// 1.1). The first segment of the path is the bucket; a query is dropped
/// with the path.
#[must_use]
pub fn split_endpoint(text: &str) -> (String, Option<String>) {
    let text = text.trim();
    let host_at = text.find("://").map_or(0, |at| at + 3);
    let Some(slash) = text[host_at..].find(['/', '?', '#']) else {
        return (text.to_owned(), None);
    };
    let (endpoint, path) = text.split_at(host_at + slash);
    let path = path.split(['?', '#']).next().unwrap_or_default();
    let bucket = path
        .split('/')
        .map(str::trim)
        .find(|segment| !segment.is_empty())
        .map(str::to_owned);
    (endpoint.to_owned(), bucket)
}

/// The endpoint and the bucket names of a connection's fields: the
/// endpoint without its path, and the names of *Buckets* with the bucket
/// the path named, when it is not among them already.
pub(crate) fn endpoint_and_buckets(endpoint: &str, buckets: &str) -> (String, Vec<String>) {
    let (endpoint, pasted) = split_endpoint(endpoint);
    let mut names = bucket_names(buckets);
    if let Some(bucket) = pasted
        && !names.contains(&bucket)
    {
        names.push(bucket);
    }
    (endpoint, names)
}

/// What the dialogue does after an edit.
///
/// An endpoint that carries a path, once it is whole, is left clean and
/// the bucket its path named joins *Buckets*; nothing is dropped silently
/// (specs/s3-connection.md 1.1).
///
/// The provider is recognised from the endpoint's host as it is typed:
/// its name shows by the endpoint, and the region and the addressing
/// style it settles fill their fields where the user has not typed. An
/// empty endpoint is AWS, where the user enters the region; a host no row
/// of the table knows gets the generic form, with the schema's defaults
/// (specs/s3-connection.md 1.3).
#[must_use]
pub fn react(form: &ConnectionForm<'_>) -> ConnectionReaction {
    let mut reaction = ConnectionReaction::default();
    let typed = form.get(field::ENDPOINT);
    let mut endpoint = typed.to_owned();
    if form.settled {
        let (clean, buckets) = endpoint_and_buckets(typed, form.get(field::BUCKETS));
        if clean != typed {
            reaction.rewrite.push((field::ENDPOINT, clean.clone()));
            reaction.rewrite.push((field::BUCKETS, buckets.join(", ")));
            endpoint = clean;
        }
    }
    // What the host does not settle starts at the schema's defaults: the
    // region of AWS with an empty endpoint is the user's to enter.
    let (region, path_style) = match recognise(&endpoint) {
        Some(known) => {
            reaction.notes.push((field::ENDPOINT, known.provider.get()));
            (known.region, known.path_style)
        }
        None => (None, true),
    };
    reaction.fill.push((
        field::REGION,
        region.unwrap_or_else(|| DEFAULT_REGION.to_owned()),
    ));
    reaction
        .fill
        .push((field::PATH_STYLE, path_style.to_string()));
    reaction.notes.push((field::BUCKETS, t!("s3-buckets-note")));
    reaction
}

/// One connection as the user made it, and its client once built.
struct Conn {
    settings: Connection,
    /// Its endpoint without a path: a connection saved with a bucket's
    /// address as its endpoint is read as the endpoint and that bucket.
    endpoint: String,
    /// The names of its *Buckets* field; empty when the root lists the
    /// account's buckets.
    buckets: Vec<String>,
    client: tokio::sync::Mutex<Option<Arc<S3Client>>>,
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
pub struct S3Connections {
    host: Arc<dyn Host>,
    schema: ConnectionSchema,
    conns: Mutex<BTreeMap<String, Arc<Conn>>>,
    tell: Mutex<Option<Tell>>,
}

impl std::fmt::Debug for S3Connections {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("S3Connections")
            .field("names", &self.names())
            .finish_non_exhaustive()
    }
}

impl S3Connections {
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

    /// The buckets the connection `name` names in its *Buckets* field, in
    /// the order typed; empty when it names none, and the root is then
    /// filled from `ListBuckets`.
    ///
    /// # Errors
    ///
    /// `Error::NotFound` for a name the connector does not know.
    pub fn buckets(&self, name: &str) -> Result<Vec<String>, Error> {
        Ok(self.conn(name)?.buckets.clone())
    }

    /// The buckets at the root of the connection `name`: the names of its
    /// *Buckets* field, as typed and without a request, or, with the
    /// field empty, what `ListBuckets` answers (specs/s3-connection.md
    /// 1.1). A key that may not list buckets gets in through the names.
    pub(crate) async fn account_buckets(&self, name: &str) -> Result<Vec<Bucket>, Error> {
        let named = self.buckets(name)?;
        if named.is_empty() {
            return self.client(name).await?.list_buckets().await;
        }
        Ok(named
            .into_iter()
            .map(|name| Bucket {
                name,
                created: None,
            })
            .collect())
    }

    fn conn(&self, name: &str) -> Result<Arc<Conn>, Error> {
        lock(&self.conns).get(name).cloned().ok_or(Error::NotFound)
    }

    /// The secret key of the connection `name`, from the keychain.
    async fn secret_of(&self, name: &str) -> Result<String, Error> {
        let host = Arc::clone(&self.host);
        let key = secret_key(PROVIDER_ID, name, field::SECRET_KEY);
        waiting(move || host.get_secret(&key))
            .await?
            .ok_or_else(|| message(t!("s3-no-secret-in-keychain", name = name)))
    }

    /// The client of `name`, built on first use with the secret from the
    /// keychain.
    pub(crate) async fn client(&self, name: &str) -> Result<Arc<S3Client>, Error> {
        let conn = self.conn(name)?;
        let mut slot = conn.client.lock().await;
        if let Some(client) = slot.as_ref() {
            return Ok(Arc::clone(client));
        }
        if conn.settings.get(field::ACCESS_KEY).is_none() {
            return Err(message(t!("s3-no-access-key", name = name)));
        }
        let secret = self.secret_of(name).await?;
        let made = Arc::clone(&conn);
        let client = waiting(move || {
            let settings = &made.settings;
            S3Client::new(
                &made.endpoint,
                settings.get(field::REGION).unwrap_or_default(),
                settings.get(field::ACCESS_KEY).unwrap_or_default(),
                &secret,
                settings.get(field::PATH_STYLE) != Some("false"),
            )
        });
        let client = Arc::new(client.await?);
        *slot = Some(Arc::clone(&client));
        conn.open.store(true, Ordering::Release);
        drop(slot);
        self.changed();
        Ok(client)
    }
}

#[async_trait]
impl Connector for S3Connections {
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
                let (endpoint, buckets) = endpoint_and_buckets(
                    connection.get(field::ENDPOINT).unwrap_or_default(),
                    connection.get(field::BUCKETS).unwrap_or_default(),
                );
                Arc::new(Conn {
                    endpoint,
                    buckets,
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

    /// Builds the client and lists the buckets, so wrong credentials are
    /// reported now. A connection that names its buckets sends no request
    /// (specs/s3-connection.md 1.1): its key may not be allowed to list.
    async fn connect(&self, name: &str) -> Result<(), Error> {
        let client = self.client(name).await?;
        if !self.conn(name)?.buckets.is_empty() {
            return Ok(());
        }
        client.list_buckets().await.map(|_| ())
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

    fn react(&self, form: &ConnectionForm<'_>) -> ConnectionReaction {
        react(form)
    }

    fn checks(&self) -> Vec<String> {
        crate::check::labels()
    }

    /// The four checks of specs/s3-connection.md 3.2 on the form's values.
    /// The secret key is the one typed; in *Edit…*, left empty, it is the
    /// keychain's, read and never written.
    async fn test(&self, form: &ConnectionTestForm<'_>, cancel: &CancelToken) -> ConnectionTest {
        let typed = form.get(field::SECRET_KEY);
        let secret = match (typed.is_empty(), form.name) {
            (false, _) => Ok(typed.to_owned()),
            (true, Some(name)) => self.secret_of(name).await,
            (true, None) => Err(message(t!("s3-test-no-secret"))),
        };
        crate::check::run(form, secret, ext::CHECK_TIMEOUT, cancel).await
    }
}
