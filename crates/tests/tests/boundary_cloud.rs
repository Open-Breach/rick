//! The object stores behind the C interface (issue 393): S3, Azure Blob and
//! Google Cloud Storage as they ship, each asked the same as the same code
//! linked into this binary.
//!
//! What needs a real store runs against the containers of CI
//! (`RICK_S3_ENDPOINT` and friends) and skips with a note without them.
//! What such a store does not do on demand, a copy that takes a while or a
//! server that says nothing, comes from a stand-in in this process.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead as _, BufReader, Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::time::{Duration, Instant};

use ext::{
    Capabilities, Connection, ConnectionForm, ConnectionTestForm, Connector, CopyOptions, Depth,
    Extension, LinkKind, ListOptions, ProgressSink, Provider, RemoveMode, TransferMode,
    WriteOptions, secret_key,
};
use futures::StreamExt as _;
use platform::{Fake, Secrets as _};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use types::{CancelToken, Entry, Error, Location, Progress, ProviderId};

use crate::boundary::shipped_on;

/// The name of the connection in every test.
const NAME: &str = "acme";
/// The key of Azure's emulator, which it publishes.
const AZURE_KEY: &str =
    "Eby8vdM02xNOcqFlqUwJPLlmEtlCDXJ1OUzFT50uSRZ6IFsuFq2UVErCz4I6tq/K1SZFPTOtr/KBHBeksoGMGw==";
/// The key of a service account, made for tests; its token comes from
/// wherever the JSON says.
const GCS_KEY: &str = include_str!("../../ext-vfs-gcs/fixtures/test-key.pem");

/// One of the three.
#[derive(Clone, Copy)]
struct Kind {
    stem: &'static str,
    id: ProviderId,
    compiled: fn() -> Arc<dyn Extension>,
    /// The setting that says who the user is, and the secret one.
    who: (&'static str, &'static str),
    secret: (&'static str, &'static str),
    /// The variable that names a real store.
    store: &'static str,
    /// What it says when it is asked to watch.
    watch: &'static str,
}

const S3: Kind = Kind {
    stem: "ext_vfs_s3",
    id: ProviderId("s3"),
    compiled: || Arc::new(ext_vfs_s3::S3Extension::new()),
    who: ("access_key", "minioadmin"),
    secret: ("secret_key", "minioadmin"),
    store: "RICK_S3_ENDPOINT",
    watch: "an object store sends no change notifications; the kernel polls",
};
const AZURE: Kind = Kind {
    stem: "ext_vfs_azure",
    id: ProviderId("azure"),
    compiled: || Arc::new(ext_vfs_azure::AzureExtension::new()),
    who: ("account", "devstoreaccount1"),
    secret: ("key", AZURE_KEY),
    store: "RICK_AZURE_ENDPOINT",
    watch: "blob storage sends no change notifications; the kernel polls",
};
const GCS: Kind = Kind {
    stem: "ext_vfs_gcs",
    id: ProviderId("gcs"),
    compiled: || Arc::new(ext_vfs_gcs::GcsExtension::new()),
    who: ("project", "rick-test"),
    // An emulator takes no key.
    secret: ("key", ""),
    store: "RICK_GCS_ENDPOINT",
    watch: "an object store sends no change notifications; the kernel polls",
};

/// One of the plugins, loaded, with the connection [`NAME`].
struct Store {
    kind: Kind,
    provider: Arc<dyn Provider>,
    connector: Arc<dyn Connector>,
    /// How often it said that a connection was opened or closed.
    told: Arc<AtomicUsize>,
}

impl Kind {
    /// The plugin as it ships, or the same code linked here, with a
    /// connection to `endpoint` whose secret is `secret`.
    fn with(self, ships: bool, endpoint: &str, secret: &str) -> Store {
        let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
        if !secret.is_empty() {
            let key = secret_key(self.id, NAME, self.secret.0);
            ok(fake.store_secret(&key, secret));
        }
        let plugin = if ships {
            let shipped = shipped_on(self.stem, Some(fake.clone()));
            shipped.unwrap_or_else(|| panic!("for every platform"))
        } else {
            (self.compiled)()
        };
        let mut registry = ext::Registry::with_host(platform::lend(fake));
        ok(registry.load(&*plugin));
        let connector = Arc::clone(&registry.connectors()[0]);
        let told = Arc::new(AtomicUsize::new(0));
        let tell = Arc::clone(&told);
        connector.on_change(Arc::new(move || {
            tell.fetch_add(1, Ordering::SeqCst);
        }));
        let settings = [("endpoint", endpoint), self.who];
        connector.update(vec![Connection {
            name: NAME.into(),
            settings: texts(&settings),
        }]);
        Store {
            kind: self,
            provider: Arc::clone(&registry.providers()[0]),
            connector,
            told,
        }
    }

    /// The plugin that ships and the same code linked here, in this order:
    /// the first must not live on what the second leaves behind.
    fn both(self, endpoint: &str) -> [Store; 2] {
        [true, false].map(|ships| self.with(ships, endpoint, self.secret.1))
    }

    fn at(self, path: &str) -> Location {
        Location::new(self.id, format!("/{NAME}{path}"))
    }
}

fn ok<T>(result: Result<T, Error>) -> T {
    result.unwrap_or_else(|e| panic!("{e}"))
}

fn texts(of: &[(&str, &str)]) -> BTreeMap<String, String> {
    let owned = |(key, text): &(&str, &str)| ((*key).to_owned(), (*text).to_owned());
    of.iter().map(owned).collect()
}

/// What was asked and what was said to it, line by line.
#[derive(Default)]
struct Said(Vec<String>);

impl Said {
    fn say(&mut self, what: &str, result: Result<String, Error>) {
        let lost = result.as_ref().is_err_and(Error::is_unreachable);
        let result = match result {
            Err(Error::Io(error)) => format!("{:?}: {error}", error.kind()),
            // What a plugin's error is made of is its own; its text crosses.
            Err(Error::Extension { ext, source }) => format!("{ext:?}: {source}"),
            Err(error) => format!("{error} ({error:?})"),
            Ok(done) => done,
        };
        let lost = if lost { " (unreachable)" } else { "" };
        self.0.push(format!("{what}: {result}{lost}"));
    }

    /// Whether `what` was answered with something that holds `text`.
    #[track_caller]
    fn has(&self, what: &str, text: &str) {
        let what = format!("{what}: ");
        let mut answers = self.0.iter().filter(|said| said.starts_with(&what));
        let there = answers.any(|said| said.contains(text));
        assert!(there, "{what}{text}\n{:#?}", self.0);
    }
}

/// An entry without what the store has made a moment ago.
#[allow(clippy::needless_pass_by_value)] // it stands in a `map`
fn named(entry: Entry) -> String {
    let (dated, attrs) = (entry.modified.is_some(), entry.attrs);
    format!(
        "{:?} {:?} {:?} {dated} {attrs:?}",
        entry.path, entry.kind, entry.size
    )
}

fn done((): ()) -> String {
    "done".to_owned()
}

impl Store {
    async fn list(&self, at: &Location, depth: Depth) -> Result<String, Error> {
        let opts = ListOptions {
            depth,
            ..ListOptions::default()
        };
        let mut batches = self.provider.list(at, opts, CancelToken::new());
        let mut names = Vec::new();
        while let Some(batch) = batches.next().await {
            names.extend(batch?.into_iter().map(named));
        }
        names.sort();
        Ok(names.join("; "))
    }

    /// Writes `bytes`, and finishes or drops the file.
    async fn write(
        &self,
        at: &Location,
        overwrite: bool,
        bytes: &[u8],
        finish: bool,
    ) -> Result<(), Error> {
        let writer = self.provider.open_write(at, WriteOptions { overwrite });
        let mut writer = writer.await?;
        writer.write_all(bytes).await.map_err(Error::from_io)?;
        if finish {
            writer.shutdown().await.map_err(Error::from_io)?;
        }
        Ok(())
    }

    async fn read(&self, at: &Location, from: u64) -> Result<Vec<u8>, Error> {
        let mut bytes = Vec::new();
        let mut reader = self.provider.open_read_at(at, from).await?;
        let read = reader.read_to_end(&mut bytes).await;
        read.map(|_| bytes).map_err(Error::from_io)
    }

    /// Moves or copies on the service, and the last it said of how far it
    /// is.
    async fn send(
        &self,
        items: &[Location],
        to: &Location,
        mode: TransferMode,
    ) -> Result<String, Error> {
        let (sink, told) = ProgressSink::channel();
        let sent = self
            .provider
            .transfer(items, to, mode, sink, CancelToken::new());
        sent.await?;
        let last = format!("{:?}", *told.borrow());
        Ok(last)
    }

    /// The connection test with `values`, of the connection itself when
    /// they hold no secret.
    async fn test(&self, values: &[(&str, &str)], cancel: &CancelToken) -> String {
        let form = ConnectionTestForm {
            name: Some(NAME),
            values: &texts(values),
        };
        format!("{:?}", self.connector.test(&form, cancel).await)
    }

    /// What it says of itself without a request to anybody.
    fn about(&self, said: &mut Said) {
        let kind = self.kind;
        let folder = Capabilities::CREATE_DIR;
        let file = Capabilities::CREATE_FILE;
        for path in ["", "/box", "/box/a", "/box/a/b c"] {
            let at = kind.at(path);
            said.say(
                "offers",
                Ok(format!("{:?}", self.provider.capabilities(&at))),
            );
            let why = [folder, file].map(|what| self.provider.unavailable_reason(&at, what));
            said.say("why not", Ok(format!("{why:?}")));
            let source = self.provider.source_properties(&at);
            let path = self.provider.local_path(&at);
            said.say("source", Ok(format!("{source:?} {path:?}")));
            let watched = self.provider.watch(&at).map(|_| "watched".to_owned());
            said.say("watch", watched);
        }
        let root = Location::new(kind.id, "/");
        let why = self.provider.unavailable_reason(&root, folder | file);
        said.say(
            "root",
            Ok(format!("{:?} {why:?}", self.provider.capabilities(&root))),
        );
        for name in [
            "box",
            "Box",
            "a",
            "a--b",
            "-ab",
            "ab_c",
            "0123456789012345678901234567890123456789012345678901234567890123",
        ] {
            let problem = self.provider.name_problem(&kind.at(&format!("/{name}")));
            said.say("name", Ok(format!("{problem:?}")));
        }
        said.say(
            "name inside",
            Ok(format!(
                "{:?}",
                self.provider.name_problem(&kind.at("/box/A_"))
            )),
        );

        said.say("schema", Ok(format!("{:?}", self.connector.schema())));
        said.say("title", Ok(self.connector.schema().title.get()));
        said.say("checks", Ok(format!("{:?}", self.connector.checks())));
        for endpoint in [
            "",
            "https://abc.r2.cloudflarestorage.com/box",
            "http://127.0.0.1:1",
        ] {
            let form = ConnectionForm {
                values: &texts(&[("endpoint", endpoint), ("region", "us-east-1")]),
                edited: &BTreeSet::new(),
                changed: Some("endpoint"),
                settled: true,
            };
            said.say("react", Ok(format!("{:?}", self.connector.react(&form))));
        }
    }

    /// What it refuses without a request to anybody.
    async fn refusals(&self, said: &mut Said) {
        let kind = self.kind;
        let provider = &self.provider;
        let cancel = CancelToken::new;
        let sink = || ProgressSink::channel().0;
        let (a, b) = (kind.at("/box/a"), kind.at("/box/b"));
        let account = kind.at("");
        let other = Location::new(kind.id, "/other/box/a");
        let nobody = Location::new(kind.id, "/nobody");
        let root = Location::new(kind.id, "/");
        said.say("accounts", self.list(&root, Depth::default()).await);
        said.say("account", provider.stat(&account).await.map(named));
        said.say("nobody", provider.stat(&nobody).await.map(named));
        said.say("nobody's", self.list(&nobody, Depth::default()).await);
        said.say("nobody's all", self.list(&nobody, Depth::Unlimited).await);
        said.say("rename", provider.rename(&a, &b).await.map(named));
        said.say(
            "link",
            provider.link(&a, &b, LinkKind::Symbolic).await.map(named),
        );
        said.say(
            "trash",
            provider.remove(&a, RemoveMode::Trash).await.map(done),
        );
        let gone = provider.remove(&account, RemoveMode::Permanent).await;
        said.say("remove", gone.map(done));
        said.say("folder", provider.create_dir(&account).await.map(named));
        said.say(
            "read",
            self.read(&kind.at("/box"), 0).await.map(|_| String::new()),
        );
        said.say(
            "write",
            self.write(&kind.at("/box"), true, b"x", true)
                .await
                .map(done),
        );
        for to in [&account, &other] {
            let opts = CopyOptions::default();
            let copied = provider.copy(&a, to, opts, sink(), cancel()).await;
            said.say("copy", copied.map(done));
        }
        said.say(
            "transfer",
            self.send(&[a], &account, TransferMode::Copy).await,
        );
    }
}

/// Everything the plugins say that takes no store: what each place offers
/// and why it does not offer the rest, which names it takes, its dialogue,
/// and its own words for what an object store cannot do.
#[test]
fn a_store_says_the_same_of_itself_as_without_the_interface() {
    for kind in [S3, AZURE, GCS] {
        // Nobody listens there: a connection that is refused at once.
        let [there, here] = kind.both("http://127.0.0.1:1").map(|store| {
            let mut said = Said::default();
            store.about(&mut said);
            runtime::block_on(async {
                store.refusals(&mut said).await;
                let at = kind.at("/box/a");
                said.say("lost", store.provider.stat(&at).await.map(named));
                said.say("lost folder", store.list(&at, Depth::default()).await);
                said.say("lost all", store.list(&at, Depth::Unlimited).await);
                said.say("lost file", store.read(&at, 0).await.map(|_| String::new()));
                let cancel = CancelToken::new();
                let connected = store.connector.connect(NAME).await;
                said.say("connect", connected.map(done));
                let who = [("endpoint", "http://127.0.0.1:1"), kind.who];
                said.say("test", Ok(store.test(&who, &cancel).await));
                cancel.cancel();
                let wrong = [("endpoint", "http://[")];
                said.say("test", Ok(store.test(&wrong, &CancelToken::new()).await));
                said.say(
                    "cancelled",
                    Ok(store
                        .test(&who, &cancel)
                        .await
                        .replace(char::is_numeric, "")),
                );
            });
            said
        });
        assert_eq!(there.0, here.0, "{}", kind.id.0);
        there.has("watch", kind.watch);
        there.has("lost", "(unreachable)");
        there.has("connect", "(unreachable)");
        there.has("account", "Dir");
        there.has("nobody", "NotFound");
        there.has("test", "Failed");
        // The rules for a container's name are Azure's.
        let refused = there
            .0
            .iter()
            .filter(|said| said.starts_with("name: Some("));
        assert_eq!(refused.count(), if kind.id == AZURE.id { 6 } else { 0 });
    }
}

/// The address of the real store of `kind`, or `None` with a note.
fn real(kind: Kind) -> Option<String> {
    let endpoint = std::env::var(kind.store).ok();
    if endpoint.is_none() {
        eprintln!(
            "{} is not set: no store to test against; skipped",
            kind.store
        );
        assert!(
            std::env::var_os("RICK_REQUIRE_CONTAINERS").is_none(),
            "RICK_REQUIRE_CONTAINERS is set but {} is not",
            kind.store
        );
    }
    endpoint
}

/// Everything a store does, from the connection to the last bucket, and
/// what is said to it. The buckets `a` and `b` are made and removed.
#[allow(clippy::too_many_lines)]
async fn whole_round(store: &Store, endpoint: &str, a: &str, b: &str) -> Said {
    let (kind, provider) = (store.kind, &store.provider);
    let mut said = Said::default();
    let at = |rest: String| kind.at(&format!("/{rest}"));
    let (cancel, sink) = (CancelToken::new, || ProgressSink::channel().0);
    let open = || store.connector.is_connected(NAME);
    let bytes: Vec<u8> = (0..20 * 1024 * 1024_u32).map(|i| (i % 253) as u8).collect();

    assert!(!open());
    let who = [("endpoint", endpoint), kind.who];
    said.say("test", Ok(store.test(&who, &cancel()).await));
    let typed = [who[0], who[1], (kind.secret.0, "d3Jvbmc=")];
    said.say("wrong secret", Ok(store.test(&typed, &cancel()).await));
    assert!(!open(), "a test opens nothing");
    said.say("connect", store.connector.connect(NAME).await.map(done));
    assert!(open());
    assert_eq!(store.told.load(Ordering::SeqCst), 1);

    for bucket in [a, a, b] {
        let made = provider.create_dir(&at(bucket.into())).await;
        said.say("bucket", made.map(|e| format!("{:?} {:?}", e.name, e.kind)));
    }
    said.say(
        "bad name",
        provider
            .create_dir(&at("No_Such--Name".into()))
            .await
            .map(named),
    );
    let photos = at(format!("{a}/photos"));
    said.say("folder", provider.create_dir(&photos).await.map(named));
    said.say("again", provider.create_dir(&photos).await.map(named));

    // In parts, at once, and empty.
    let big = at(format!("{a}/photos/big file.bin"));
    let small = at(format!("{a}/notes ü+%.txt"));
    let empty = at(format!("{a}/photos/.empty"));
    said.say(
        "big",
        store.write(&big, false, &bytes, true).await.map(done),
    );
    said.say(
        "taken",
        store.write(&big, false, b"x", true).await.map(done),
    );
    said.say(
        "small",
        store.write(&small, true, b"hallo", true).await.map(done),
    );
    said.say(
        "over",
        store.write(&small, true, b"hello", true).await.map(done),
    );
    said.say(
        "empty",
        store.write(&empty, false, b"", true).await.map(done),
    );
    for at in [&big, &small, &empty, &photos] {
        said.say("stat", provider.stat(at).await.map(named));
    }
    said.say(
        "missing",
        provider.stat(&at(format!("{a}/no"))).await.map(named),
    );
    for from in [0, 3, 20 * 1024 * 1024 - 5, 20 * 1024 * 1024] {
        let whole = store.read(&big, from).await.map(|read| {
            let rest = &bytes[usize::try_from(from).unwrap_or(0)..];
            format!("{} {}", read.len(), read == rest)
        });
        said.say("read", whole);
    }
    let missing = store.read(&at(format!("{a}/no")), 0).await;
    said.say("read nothing", missing.map(|_| String::new()));

    // Given up in the middle: there is no object.
    let partial = at(format!("{a}/photos/partial"));
    let part = &bytes[..17 * 1024 * 1024];
    said.say(
        "dropped",
        store.write(&partial, false, part, false).await.map(done),
    );
    tokio::time::sleep(Duration::from_millis(500)).await;
    said.say("partial", provider.stat(&partial).await.map(named));

    // Within the bucket and into the other one, on the service.
    let copy = at(format!("{b}/copy"));
    for overwrite in [false, false, true] {
        let opts = CopyOptions { overwrite };
        let copied = provider.copy(&big, &copy, opts, sink(), cancel()).await;
        said.say("copy", copied.map(done));
    }
    let archive = at(format!("{a}/archive"));
    said.say("folder", provider.create_dir(&archive).await.map(named));
    let items = [photos.clone(), small.clone()];
    said.say(
        "move",
        store.send(&items, &archive, TransferMode::Move).await,
    );
    let all = [archive.clone()];
    let other = at(b.into());
    said.say(
        "copy all",
        store.send(&all, &other, TransferMode::Copy).await,
    );
    said.say(
        "send nothing",
        store.send(&[small], &other, TransferMode::Move).await,
    );
    for bucket in [a, b] {
        let bucket = at(bucket.into());
        said.say("holds", store.list(&bucket, Depth::default()).await);
        said.say("holds all", store.list(&bucket, Depth::Unlimited).await);
    }
    let moved = at(format!("{b}/archive/photos/big file.bin"));
    let there = store
        .read(&moved, 0)
        .await
        .map(|read| (read == bytes).to_string());
    said.say("moved", there);

    let gone = [at(format!("{b}/copy")), archive, at(a.into()), at(b.into())];
    for at in &gone {
        said.say(
            "remove",
            provider.remove(at, RemoveMode::Permanent).await.map(done),
        );
        said.say("removed", provider.stat(at).await.map(named));
    }
    store.connector.disconnect(NAME);
    assert!(!open());
    assert_eq!(store.told.load(Ordering::SeqCst), 2);
    // Whoever looks into it opens it again.
    said.say(
        "no bucket",
        store.list(&at(a.into()), Depth::default()).await,
    );
    assert!(open());
    assert_eq!(store.told.load(Ordering::SeqCst), 3);
    said
}

fn against_a_store(kind: Kind) {
    let Some(endpoint) = real(kind) else { return };
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |t| t.as_millis());
    let (a, b) = (
        format!("rick-iface-a-{stamp}"),
        format!("rick-iface-b-{stamp}"),
    );
    let round = |store: &Store| runtime::block_on(whole_round(store, &endpoint, &a, &b));
    let [there, here] = kind.both(&endpoint);
    let (there, here) = (round(&there), round(&here));
    assert_eq!(there.0, here.0, "{}", kind.id.0);
    for (what, answer) in [
        ("test", "good: true"),
        ("connect", "done"),
        ("big", "done"),
        ("taken", "AlreadyExists"),
        ("bucket", "AlreadyExists"),
        ("missing", "NotFound"),
        ("read", "20971520 true"),
        ("dropped", "done"),
        ("partial", "NotFound"),
        ("copy", "done"),
        ("move", "Bytes { done: 20971525, total: Some(20971525) }"),
        (
            "copy all",
            "Bytes { done: 20971525, total: Some(20971525) }",
        ),
        ("holds all", "notes ü+%.txt"),
        ("moved", "true"),
        ("remove", "done"),
    ] {
        there.has(what, answer);
    }
}

#[test]
fn an_s3_store_does_the_same_as_without_the_interface() {
    against_a_store(S3);
}

#[test]
fn a_blob_store_does_the_same_as_without_the_interface() {
    against_a_store(AZURE);
}

#[test]
fn a_google_store_does_the_same_as_without_the_interface() {
    against_a_store(GCS);
}

/// A request to a [`Service`].
struct Request {
    /// The method and the target: `GET /box/a?x=y`.
    line: String,
    /// The header lines, as sent.
    headers: String,
}

/// What a [`Service`] answers: the status, more header lines, and the body.
type Answer = (u16, String, String);

/// A stand-in for a store: every request gets what a closure says to it.
struct Service {
    endpoint: String,
    seen: Arc<Mutex<Vec<String>>>,
}

impl Service {
    fn start(answer: impl Fn(&Request) -> Answer + Send + Sync + 'static) -> Self {
        Self::over(|stream| stream, "http://127.0.0.1", answer)
    }

    /// The same behind what `wrap` makes of a connection.
    fn over<S: Read + Write>(
        wrap: impl Fn(std::net::TcpStream) -> S + Send + Sync + 'static,
        host: &str,
        answer: impl Fn(&Request) -> Answer + Send + Sync + 'static,
    ) -> Self {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap_or_else(|e| panic!("{e}"));
        let port = listener.local_addr().map_or(0, |at| at.port());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let served = Arc::new((wrap, answer, Arc::clone(&seen)));
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let served = Arc::clone(&served);
                std::thread::spawn(move || {
                    let (wrap, answer, seen) = &*served;
                    // One that hangs up in the middle of a request is a test's
                    // doing.
                    let _ = serve(wrap(stream), answer, seen);
                });
            }
        });
        Self {
            endpoint: format!("{host}:{port}"),
            seen,
        }
    }

    fn seen(&self) -> Vec<String> {
        self.seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Waits for a request whose line holds `text`.
    #[track_caller]
    fn sees(&self, text: &str) {
        let until = Instant::now() + Duration::from_secs(20);
        while !self.seen().iter().any(|line| line.contains(text)) {
            assert!(Instant::now() < until, "no {text}: {:#?}", self.seen());
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

/// Answers one request on `stream`, body and all.
fn serve(
    stream: impl Read + Write,
    answer: &impl Fn(&Request) -> Answer,
    seen: &Mutex<Vec<String>>,
) -> std::io::Result<()> {
    let mut stream = BufReader::new(stream);
    let (mut line, mut headers) = (String::new(), String::new());
    stream.read_line(&mut line)?;
    while stream.read_line(&mut headers)? > 2 {}
    let length = headers.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        let length = name.eq_ignore_ascii_case("content-length");
        length.then(|| value.trim().parse().ok())?
    });
    std::io::copy(
        &mut (&mut stream).take(length.unwrap_or(0)),
        &mut std::io::sink(),
    )?;
    let line = line.trim_end().trim_end_matches(" HTTP/1.1").to_owned();
    if line.is_empty() {
        return Ok(());
    }
    let request = Request { line, headers };
    let (status, more, body) = answer(&request);
    seen.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(request.line);
    let length = if more.to_lowercase().contains("content-length") {
        String::new()
    } else {
        format!("content-length: {}\r\n", body.len())
    };
    let stream = stream.get_mut();
    write!(
        stream,
        "HTTP/1.1 {status} X\r\n{more}{length}connection: close\r\n\r\n{body}"
    )?;
    stream.flush()
}

fn answer(status: u16, more: &str, body: &str) -> Answer {
    (status, more.to_owned(), body.to_owned())
}

/// An upload in parts that is given up: the service is told, so that it
/// keeps none of them.
#[test]
fn an_upload_that_is_dropped_is_given_up_at_the_service() {
    let bytes = vec![7; 17 * 1024 * 1024];
    let s3 = |request: &Request| match &request.line {
        line if line.starts_with("POST ") => answer(200, "", "<R><UploadId>u1</UploadId></R>"),
        line if line.starts_with("PUT ") => answer(200, "etag: \"e\"\r\n", ""),
        line if line.starts_with("DELETE ") => answer(204, "", ""),
        _ => answer(404, "", ""),
    };
    let gcs = |request: &Request| match &request.line {
        line if line.starts_with("POST ") => answer(200, "location: /session/1\r\n", ""),
        line if line.starts_with("PUT ") => answer(308, "", ""),
        line if line.starts_with("DELETE ") => answer(204, "", ""),
        _ => answer(404, "", ""),
    };
    let azure = |request: &Request| match &request.line {
        line if line.starts_with("PUT ") => answer(201, "", ""),
        _ => answer(404, "", ""),
    };
    for ships in [true, false] {
        for (kind, service, told, finished) in [
            (
                S3,
                Service::start(s3),
                "DELETE /box/a?uploadId=u1",
                "POST /box/a?uploadId",
            ),
            (
                GCS,
                Service::start(gcs),
                "DELETE /session/1",
                "no such call",
            ),
            // Azure forgets blocks nobody made a blob of.
            (
                AZURE,
                Service::start(azure),
                "comp=block&",
                "comp=blocklist",
            ),
        ] {
            let store = kind.with(ships, &service.endpoint, kind.secret.1);
            let at = kind.at("/box/a");
            ok(runtime::block_on(store.write(&at, false, &bytes, false)));
            service.sees(told);
            std::thread::sleep(Duration::from_millis(100));
            let seen = service.seen();
            assert!(
                !seen.iter().any(|line| line.contains(finished)),
                "{seen:#?}"
            );
        }
    }
}

/// Copies one object that takes the service several looks or steps, and
/// gives what was said of it on the way. With `give_up` it is cancelled at
/// the first word of how far it is.
fn slow_copy(kind: Kind, ships: bool, service: &Service, give_up: bool) -> (Vec<u64>, Said) {
    let store = kind.with(ships, &service.endpoint, kind.secret.1);
    let (sink, mut told) = ProgressSink::channel();
    let cancel = CancelToken::new();
    let items = [kind.at("/box/a")];
    let to = kind.at("/other");
    let mut said = Said::default();
    let seen = runtime::block_on(async {
        let provider = &store.provider;
        let mut sent = provider.transfer(&items, &to, TransferMode::Move, sink, cancel.clone());
        let mut seen = Vec::new();
        let mut note = |progress: Progress| {
            if let Progress::Bytes { done, total } = progress {
                assert_eq!(total, Some(100));
                if done > 0 && seen.last() != Some(&done) {
                    seen.push(done);
                    if give_up {
                        cancel.cancel();
                    }
                }
            }
        };
        let result = loop {
            tokio::select! {
                result = &mut sent => break result,
                Ok(()) = told.changed() => note(told.borrow_and_update().clone()),
            }
        };
        note(told.borrow_and_update().clone());
        said.say("moved", result.map(done));
        seen
    });
    (seen, said)
}

#[test]
fn a_copy_on_the_service_says_how_far_it_is_and_can_be_cancelled() {
    // Azure copies by itself and is asked how far it is.
    let azure = |ends: bool| {
        let looks = AtomicUsize::new(0);
        Service::start(move |request| {
            let line = &request.line;
            let state = |status: &str, done: u32| {
                format!(
                    "content-length: 100\r\nx-ms-copy-id: c1\r\nx-ms-copy-status: {status}\r\nx-ms-copy-progress: {done}/100\r\n"
                )
            };
            if line.contains("comp=copy") {
                answer(204, "", "")
            } else if line.starts_with("PUT ") {
                assert!(request.headers.to_lowercase().contains("x-ms-copy-source"));
                answer(202, "x-ms-copy-id: c1\r\nx-ms-copy-status: pending\r\n", "")
            } else if line.starts_with("DELETE ") {
                answer(202, "", "")
            } else if line.contains("/other/") {
                match looks.fetch_add(1, Ordering::SeqCst) {
                    0 | 1 => answer(200, &state("pending", 40), ""),
                    _ if ends => answer(200, &state("success", 100), ""),
                    _ => answer(200, &state("pending", 40), ""),
                }
            } else {
                answer(200, "content-length: 100\r\n", "")
            }
        })
    };
    // Google does a piece for each request.
    let gcs = |ends: bool| {
        Service::start(move |request| {
            let line = &request.line;
            let step = |done: bool, written: u32| {
                format!(
                    r#"{{"done":{done},"totalBytesRewritten":"{written}","objectSize":"100","rewriteToken":"t"}}"#
                )
            };
            if line.contains("/rewriteTo/") {
                let second = line.contains("rewriteToken=t");
                if second {
                    // Time for what was said to arrive.
                    std::thread::sleep(Duration::from_millis(300));
                }
                let done = second && ends;
                answer(200, "", &step(done, if done { 100 } else { 40 }))
            } else if line.starts_with("DELETE ") {
                answer(204, "", "")
            } else {
                answer(200, "", r#"{"name":"a","size":"100"}"#)
            }
        })
    };
    for ships in [true, false] {
        for (kind, service) in [(AZURE, azure(true)), (GCS, gcs(true))] {
            let (seen, said) = slow_copy(kind, ships, &service, false);
            said.has("moved", "done");
            assert_eq!(seen, [40, 100], "{} {ships}", kind.id.0);
            // Moved, so what was copied goes at its old place.
            let gone = service
                .seen()
                .into_iter()
                .filter(|line| line.starts_with("DELETE "));
            assert_eq!(gone.count(), 1);
        }
        for (kind, service, told) in [
            (AZURE, azure(false), Some("comp=copy&copyid=c1")),
            (GCS, gcs(false), None),
        ] {
            let (seen, said) = slow_copy(kind, ships, &service, true);
            said.has("moved", "Cancelled");
            assert_eq!(seen, [40], "{} {ships}", kind.id.0);
            if let Some(told) = told {
                service.sees(told);
            }
            // The half of it goes, and what was to be moved stays.
            let gone: Vec<_> = service
                .seen()
                .into_iter()
                .filter(|l| l.starts_with("DELETE "))
                .collect();
            assert!(gone.len() == 1 && gone[0].contains("other"), "{gone:?}");
        }
    }
}

/// A pipe with a name at `path`: whoever opens it to read waits until
/// somebody writes, and reads until that one is done.
#[cfg(unix)]
fn pipe(path: &Path) {
    let made = std::process::Command::new("mkfifo").arg(path).status();
    assert!(
        made.is_ok_and(|status| status.success()),
        "{}",
        path.display()
    );
}

/// Writes `text` into the pipe at `path` once somebody reads it and the
/// closure it gives was called: `true` to the receiver when they do.
#[cfg(unix)]
fn slow_file(path: &Path, text: String) -> (mpsc::Receiver<()>, mpsc::Sender<()>) {
    let (reads, is_read) = mpsc::channel();
    let (go_on, wait) = mpsc::channel::<()>();
    let path = path.to_owned();
    std::thread::spawn(move || {
        let file = std::fs::File::create(&path);
        let mut file = file.unwrap_or_else(|e| panic!("{e}"));
        let _ = reads.send(());
        let _ = wait.recv();
        // More than one may have read, and be gone.
        let _ = file.write_all(text.as_bytes());
    });
    (is_read, go_on)
}

/// Whether `store` answers while something in it waits for a file: a
/// plugin has one thread, and nothing may hold it.
#[cfg(unix)]
fn still_answers(store: &Store) {
    let account = store.kind.at("");
    let stat = store.provider.stat(&account);
    let answer =
        runtime::block_on(async { tokio::time::timeout(Duration::from_secs(10), stat).await });
    ok(answer.unwrap_or_else(|_| panic!("{} stands still", store.kind.id.0)));
}

/// The JSON of a service account whose token comes from `endpoint`.
fn account_json(endpoint: &str) -> String {
    serde_json::json!({
        "client_email": "rick@test",
        "private_key": GCS_KEY,
        "token_uri": format!("{endpoint}/token"),
    })
    .to_string()
}

#[cfg(unix)]
#[test]
fn a_key_file_that_takes_its_time_holds_nothing_up() {
    let service = Service::start(|request| match &request.line {
        line if line.starts_with("POST /token") => {
            answer(200, "", r#"{"access_token":"t","expires_in":3600}"#)
        }
        _ if request.headers.contains("Bearer t") => answer(200, "", "{}"),
        _ => answer(401, "", ""),
    });
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    for (n, tested) in [true, false].into_iter().enumerate() {
        let path = dir.path().join(format!("{n}.json"));
        pipe(&path);
        let (is_read, go_on) = slow_file(&path, account_json(&service.endpoint));
        let key = path.display().to_string();
        let store = Arc::new(GCS.with(true, &service.endpoint, &key));
        let (work, endpoint) = (Arc::clone(&store), service.endpoint.clone());
        let work = runtime::handle().spawn(async move {
            if tested {
                let values = [("endpoint", &*endpoint), GCS.who];
                work.test(&values, &CancelToken::new()).await
            } else {
                ok(work.connector.connect(NAME).await);
                "good: true".to_owned()
            }
        });
        let read = is_read.recv_timeout(Duration::from_secs(20));
        read.unwrap_or_else(|e| panic!("nobody reads the key: {e}"));
        still_answers(&store);
        let _ = go_on.send(());
        let said = runtime::block_on(work).unwrap_or_else(|e| panic!("{e}"));
        assert!(said.contains("good: true"), "{said}");
    }
}

/// The certificates of the test's own authority.
const AUTHORITY: &str = include_str!("../fixtures/tls/ca.pem");

/// The system's certificates are read for each connection, on Linux from
/// files.
#[cfg(target_os = "linux")]
#[test]
fn certificates_that_take_their_time_hold_nothing_up() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let path = dir.path().join("certificates.pem");
    std::fs::write(&path, AUTHORITY).unwrap_or_else(|e| panic!("{e}"));
    let name = "boundary_cloud::certificates_that_take_their_time_hold_nothing_up";
    if !tests::alone_with(name, &[("SSL_CERT_FILE", &path)]) {
        return;
    }
    let path = std::env::var_os("SSL_CERT_FILE").unwrap_or_default();
    // The build of the plugins reads the certificates too, so they are slow
    // only from here on.
    let stores =
        [S3, AZURE, GCS].map(|kind| Arc::new(kind.with(true, "http://127.0.0.1:1", kind.secret.1)));
    std::fs::remove_file(&path).unwrap_or_else(|e| panic!("{e}"));
    pipe(Path::new(&path));
    for store in stores {
        let (is_read, go_on) = slow_file(Path::new(&path), AUTHORITY.to_owned());
        let work = Arc::clone(&store);
        let work = runtime::handle().spawn(async move { work.connector.connect(NAME).await });
        let read = is_read.recv_timeout(Duration::from_secs(20));
        read.unwrap_or_else(|e| panic!("nobody reads the certificates: {e}"));
        still_answers(&store);
        let _ = go_on.send(());
        let connected = runtime::block_on(work).unwrap_or_else(|e| panic!("{e}"));
        assert!(connected.is_err_and(|error| error.is_unreachable()));
    }
}

/// What each of the three answers to a listing of its account that has
/// nothing in it.
fn empty(request: &Request) -> Answer {
    if request.line.contains("/storage/v1/") {
        answer(200, "", "{}")
    } else {
        answer(200, "", "<Empty/>")
    }
}

/// Connects with each of the three, as it ships and as it is linked here,
/// and gives what they say, which is the same.
fn connects(endpoint: &str) -> Vec<String> {
    let mut all = Vec::new();
    for kind in [S3, AZURE, GCS] {
        let [there, here] = kind.both(endpoint).map(|store| {
            let connected = runtime::block_on(store.connector.connect(NAME));
            let mut said = Said::default();
            said.say(kind.id.0, connected.map(done));
            said.0.remove(0)
        });
        assert_eq!(there, here);
        all.push(there);
    }
    all
}

/// TLS with the certificates of the system. Each plugin brings its own
/// rustls and says itself what it computes with: nothing of Rick's is in it.
#[cfg(target_os = "linux")]
#[test]
fn a_store_behind_tls_is_trusted_by_the_system_s_certificates() {
    use rustls::pki_types::pem::PemObject as _;
    use rustls::pki_types::{CertificateDer, PrivateKeyDer};

    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let path = dir.path().join("certificates.pem");
    std::fs::write(&path, AUTHORITY).unwrap_or_else(|e| panic!("{e}"));
    let name = "boundary_cloud::a_store_behind_tls_is_trusted_by_the_system_s_certificates";
    if !tests::alone_with(name, &[("SSL_CERT_FILE", &path)]) {
        return;
    }
    let certificate =
        CertificateDer::from_pem_slice(include_bytes!("../fixtures/tls/localhost.pem"));
    let key = PrivateKeyDer::from_pem_slice(include_bytes!("../fixtures/tls/localhost.key"));
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .and_then(|config| {
            let certificate = certificate.unwrap_or_else(|e| panic!("{e}"));
            let key = key.unwrap_or_else(|e| panic!("{e}"));
            config
                .with_no_client_auth()
                .with_single_cert(vec![certificate], key)
        });
    let config = Arc::new(config.unwrap_or_else(|e| panic!("{e}")));
    let tls = move |stream| {
        let connection = rustls::ServerConnection::new(Arc::clone(&config));
        rustls::StreamOwned::new(connection.unwrap_or_else(|e| panic!("{e}")), stream)
    };
    let service = Service::over(tls, "https://localhost", empty);

    // Alone in the process, before the same code linked here has said what
    // rustls computes with.
    let none = || rustls::crypto::CryptoProvider::get_default().is_none();
    for kind in [S3, AZURE, GCS] {
        assert!(none());
        let store = kind.with(true, &service.endpoint, kind.secret.1);
        ok(runtime::block_on(store.connector.connect(NAME)));
        assert!(none(), "{} says so for the whole process", kind.id.0);
    }
    assert_eq!(
        connects(&service.endpoint),
        ["s3: done", "azure: done", "gcs: done"]
    );
    // The certificate is for another name than this.
    let elsewhere = service.endpoint.replace("localhost", "127.0.0.1");
    for said in connects(&elsewhere) {
        assert!(said.contains("certificate"), "{said}");
    }
}

/// The proxy of the environment is asked, but for what it is not for.
#[test]
fn a_store_is_reached_through_the_proxy_of_the_environment() {
    let proxy = Service::start(empty);
    let name = "boundary_cloud::a_store_is_reached_through_the_proxy_of_the_environment";
    let at = Path::new(&proxy.endpoint);
    let not_for = Path::new("127.0.0.1");
    let variables = [
        ("HTTP_PROXY", at),
        ("http_proxy", at),
        ("NO_PROXY", not_for),
        ("no_proxy", not_for),
    ];
    if tests::alone_with(name, &variables) {
        // There is no such name: only the proxy can answer for it.
        let through = connects("http://store.invalid");
        assert_eq!(through, ["s3: done", "azure: done", "gcs: done"]);
        let direct = Service::start(empty);
        assert_eq!(connects(&direct.endpoint), through);
        assert_eq!(direct.seen().len(), 6);
        return;
    }
    let seen = proxy.seen();
    assert_eq!(seen.len(), 6, "{seen:#?}");
    assert!(
        seen.iter()
            .all(|line| line.starts_with("GET http://store.invalid/")),
        "{seen:#?}"
    );
}
