//! Files in memory, behind the C interface, that can be written, renamed,
//! linked and watched: what stands in for the providers that change
//! something.

use std::collections::BTreeMap;
use std::hash::{BuildHasher as _, BuildHasherDefault, DefaultHasher};
use std::io;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll};

use ext::{
    Capabilities, ChangeStream, CopyOptions, EntryStream, FsChange, LinkKind, ListOptions,
    ProgressSink, Provider, ReadHandle, RemoveMode, TransferMode, WriteHandle, WriteOptions,
    async_trait,
};
use futures::StreamExt as _;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite};
use types::{Attrs, CancelToken, Entry, EntryId, EntryKind, Error, Location, Progress, ProviderId};

/// The id of its locations.
pub const PROVIDER: ProviderId = ProviderId("drawer");

/// What is written here is thrown away.
pub const NOWHERE: &str = "/nowhere";

/// A folder of files of zeros that are as long as their names say.
const ZEROS: &str = "/zeros/";

/// What lies in the drawer, by path; a folder has no bytes.
type Lies = BTreeMap<String, Option<Vec<u8>>>;

#[derive(Default)]
struct Inner {
    lies: Mutex<Lies>,
    watchers: Mutex<Vec<UnboundedSender<FsChange>>>,
}

fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The files. `/late` cannot be finished; a copy of `/endless` says how far
/// it is and goes on until it is cancelled, and leaves `/cleaned` then.
#[derive(Default)]
pub struct Drawer(Arc<Inner>);

fn path(at: &Location) -> String {
    at.path.to_string_lossy().into_owned()
}

fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(parent, _)| parent)
}

fn taken() -> Error {
    let kind = io::ErrorKind::AlreadyExists;
    Error::Io(io::Error::new(kind, "the drawer has one of that name"))
}

/// The entry at `path`, of a file with `size` bytes or a folder.
fn entry(path: &str, size: Option<u64>) -> Entry {
    let key = BuildHasherDefault::<DefaultHasher>::default().hash_one(path);
    let name = path.rsplit('/').next().unwrap_or_default();
    Entry {
        id: EntryId::new(PROVIDER, key.into()),
        name: name.to_owned(),
        path: path.into(),
        kind: if size.is_some() {
            EntryKind::File
        } else {
            EntryKind::Dir
        },
        size,
        created: None,
        modified: None,
        accessed: None,
        attrs: Attrs::empty(),
        mime: None,
    }
}

fn entry_of(path: &str, bytes: Option<&Vec<u8>>) -> Entry {
    entry(path, bytes.map(|bytes| bytes.len() as u64))
}

impl Inner {
    fn say(&self, change: &FsChange) {
        lock(&self.watchers).retain(|tell| tell.unbounded_send(change.clone()).is_ok());
    }

    /// Puts something new there.
    fn put(&self, path: &str, bytes: Option<Vec<u8>>, overwrite: bool) -> Result<Entry, Error> {
        let mut lies = lock(&self.lies);
        if !overwrite && lies.contains_key(path) {
            return Err(taken());
        }
        let entry = entry_of(path, bytes.as_ref());
        lies.insert(path.to_owned(), bytes);
        drop(lies);
        self.say(&FsChange::Created(entry.clone()));
        Ok(entry)
    }

    fn get(&self, path: &str) -> Result<Option<Vec<u8>>, Error> {
        lock(&self.lies).get(path).cloned().ok_or(Error::NotFound)
    }
}

#[async_trait]
impl Provider for Drawer {
    fn id(&self) -> ProviderId {
        PROVIDER
    }

    fn capabilities(&self, _: &Location) -> Capabilities {
        Capabilities::WRITE
            | Capabilities::RENAME
            | Capabilities::SYMLINK
            | Capabilities::REFLINK
            | Capabilities::WATCH
            | Capabilities::NATIVE_TRANSFER
            | Capabilities::CREATE_DIR
            | Capabilities::CREATE_FILE
    }

    fn name_problem(&self, at: &Location) -> Option<String> {
        let long = path(at).rsplit('/').next().is_some_and(|n| n.len() > 20);
        long.then(|| "The label of a drawer has 20 letters".to_owned())
    }

    fn list(&self, at: &Location, _: ListOptions, _: CancelToken) -> EntryStream {
        let root = path(at);
        let entries: Vec<_> = lock(&self.0.lies)
            .iter()
            .filter(|(path, _)| parent(path) == root.trim_end_matches('/'))
            .map(|(path, bytes)| entry_of(path, bytes.as_ref()))
            .collect();
        futures::stream::iter([Ok(entries)]).boxed()
    }

    async fn stat(&self, at: &Location) -> Result<Entry, Error> {
        let path = path(at);
        if path == "/" {
            return Ok(entry("/", None));
        }
        Ok(entry_of(&path, self.0.get(&path)?.as_ref()))
    }

    async fn open_read(&self, at: &Location) -> Result<ReadHandle, Error> {
        let path = path(at);
        if let Some(size) = path.strip_prefix(ZEROS).and_then(|n| n.parse().ok()) {
            return Ok(Box::new(Zeros.take(size)));
        }
        let bytes = self.0.get(&path)?;
        let bytes = bytes.ok_or(Error::Unsupported("a folder has no bytes"))?;
        Ok(Box::new(io::Cursor::new(bytes)))
    }

    async fn open_write(&self, at: &Location, opts: WriteOptions) -> Result<WriteHandle, Error> {
        let path = path(at);
        if path == NOWHERE {
            return Ok(Box::new(tokio::io::sink()));
        }
        if !opts.overwrite && lock(&self.0.lies).contains_key(&path) {
            return Err(taken());
        }
        Ok(Box::new(Sheet {
            drawer: Arc::clone(&self.0),
            path,
            bytes: Vec::new(),
            overwrite: opts.overwrite,
        }))
    }

    async fn create_dir(&self, at: &Location) -> Result<Entry, Error> {
        self.0.put(&path(at), None, false)
    }

    async fn rename(&self, from: &Location, to: &Location) -> Result<Entry, Error> {
        let (from, to) = (path(from), path(to));
        let mut lies = lock(&self.0.lies);
        if lies.contains_key(&to) {
            return Err(taken());
        }
        let bytes = lies.remove(&from).ok_or(Error::NotFound)?;
        let now = entry_of(&to, bytes.as_ref());
        lies.insert(to, bytes);
        drop(lies);
        self.0.say(&FsChange::Renamed {
            from: entry(&from, None).id,
            to: now.clone(),
        });
        Ok(now)
    }

    async fn remove(&self, at: &Location, mode: RemoveMode) -> Result<(), Error> {
        if mode == RemoveMode::Trash {
            return Err(Error::Unsupported("a drawer has no trash"));
        }
        let path = path(at);
        lock(&self.0.lies).remove(&path).ok_or(Error::NotFound)?;
        self.0.say(&FsChange::Removed(entry(&path, None).id));
        Ok(())
    }

    async fn link(&self, target: &Location, at: &Location, kind: LinkKind) -> Result<Entry, Error> {
        if kind != LinkKind::Hard {
            return Err(Error::Unsupported("only hard links lie in a drawer"));
        }
        let bytes = self.0.get(&path(target))?;
        self.0.put(&path(at), bytes, false)
    }

    async fn copy(
        &self,
        from: &Location,
        to: &Location,
        opts: CopyOptions,
        progress: ProgressSink,
        cancel: CancelToken,
    ) -> Result<(), Error> {
        let from = path(from);
        if from == "/endless" {
            progress.report(Progress::Bytes {
                done: 1,
                total: None,
            });
            cancel.cancelled().await;
            self.0.put("/cleaned", None, true)?;
            return Err(Error::Cancelled);
        }
        let bytes = self.0.get(&from)?;
        let done = bytes.as_ref().map_or(0, |bytes| bytes.len() as u64);
        self.0.put(&path(to), bytes, opts.overwrite)?;
        progress.report(Progress::Bytes {
            done,
            total: Some(done),
        });
        Ok(())
    }

    async fn transfer(
        &self,
        items: &[Location],
        to: &Location,
        mode: TransferMode,
        progress: ProgressSink,
        _: CancelToken,
    ) -> Result<(), Error> {
        if mode == TransferMode::Copy {
            return Err(Error::Unsupported("a drawer copies one by one"));
        }
        for (done, item) in (1..).zip(items) {
            let name = path(item).rsplit('/').next().unwrap_or("").to_owned();
            self.rename(item, &Location::new(PROVIDER, to.path.join(name)))
                .await?;
            progress.report(Progress::Items {
                done,
                total: Some(items.len() as u64),
            });
        }
        Ok(())
    }

    fn watch(&self, at: &Location) -> Result<ChangeStream, Error> {
        if path(at) != "/" {
            return Err(Error::Unsupported("only the drawer is watched"));
        }
        let (tell, changes) = unbounded();
        lock(&self.0.watchers).push(tell);
        Ok(changes.boxed())
    }
}

/// A file that is in the drawer once it is finished.
struct Sheet {
    drawer: Arc<Inner>,
    path: String,
    bytes: Vec<u8>,
    overwrite: bool,
}

impl AsyncWrite for Sheet {
    fn poll_write(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        self.bytes.extend_from_slice(bytes);
        Poll::Ready(Ok(bytes.len()))
    }

    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        if self.path == "/late" {
            let kind = io::ErrorKind::StorageFull;
            return Poll::Ready(Err(io::Error::new(kind, "the drawer does not close")));
        }
        let bytes = std::mem::take(&mut self.bytes);
        let put = self.drawer.put(&self.path, Some(bytes), self.overwrite);
        Poll::Ready(match put {
            Ok(_) => Ok(()),
            Err(Error::Io(error)) => Err(error),
            Err(other) => Err(io::Error::other(other)),
        })
    }
}

/// Zeros without an end.
struct Zeros;

impl AsyncRead for Zeros {
    fn poll_read(
        self: Pin<&mut Self>,
        _: &mut Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        static SOME: [u8; 64 * 1024] = [0; 64 * 1024];
        while buf.remaining() > 0 {
            buf.put_slice(&SOME[..buf.remaining().min(SOME.len())]);
        }
        Poll::Ready(Ok(()))
    }
}
