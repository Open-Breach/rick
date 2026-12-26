//! Providers across the boundary.
//!
//! [`Served`] answers for a provider of this side, and [`Proxy`] is one of
//! the other side as a [`Provider`]. The host serves the provider of a file
//! that is previewed, and a plugin its own; the calls are the same.
//!
//! Protocol 1 has what is needed to look and to read. What changes
//! something, and watching, a proxy answers with *unsupported*, and it
//! leaves those capabilities out.

use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll, ready};

use ext::{
    Buffer, Capabilities, ChangeStream, CopyOptions, EntryStream, LinkKind, ListOptions,
    ProgressSink, Provider, ReadHandle, RemoveMode, SourceProperties, WriteHandle, WriteOptions,
    async_trait,
};
use futures::StreamExt as _;
use tokio::io::{AsyncRead, AsyncReadExt as _, ReadBuf};
use tokio::sync::Mutex;
use types::{CancelToken, Entry, Error, Location, ProviderId, VPath};

use crate::args::{Args, Fault, Pack, bad};
use crate::contract::{
    BATCH, Call, PROVIDER_CAPABILITIES, PROVIDER_LIST, PROVIDER_LOCAL_PATH, PROVIDER_OPEN_READ,
    PROVIDER_REASON, PROVIDER_SOURCE, PROVIDER_STAT, READER_READ,
};
use crate::link::{Object, Remote, Started};

/// The most bytes one read answers with.
const MOST: usize = 1024 * 1024;
/// The fewest a proxy asks for, so that small reads do not each make a
/// call.
const LEAST: usize = 8 * 1024;

/// What a proxy can do nothing with.
const NOT_YET: Capabilities = Capabilities::WRITE
    .union(Capabilities::TRASH)
    .union(Capabilities::RENAME)
    .union(Capabilities::SYMLINK)
    .union(Capabilities::REFLINK)
    .union(Capabilities::WATCH)
    .union(Capabilities::PERMISSIONS)
    .union(Capabilities::NATIVE_TRANSFER)
    .union(Capabilities::JUNCTION)
    .union(Capabilities::SHORTCUT)
    .union(Capabilities::CREATE_DIR)
    .union(Capabilities::CREATE_FILE);

/// Answers for a provider of this side.
pub struct Served(pub Arc<dyn Provider>);

impl Object for Served {
    fn call(
        &self,
        call: &'static Call,
        args: Args<'_>,
        answer: &mut Pack<'_>,
    ) -> Result<(), Fault> {
        let at = args.location("at")?;
        if call.name == PROVIDER_CAPABILITIES.name {
            answer.uint("capabilities", self.0.capabilities(at).bits().into());
        } else if call.name == PROVIDER_REASON.name {
            let asked = capabilities_of(args.uint("capability"));
            match self.0.unavailable_reason(at, asked) {
                Some(text) => answer.text("text", text),
                None => answer.nothing("text"),
            }
        } else if call.name == PROVIDER_LOCAL_PATH.name {
            match self.0.local_path(at) {
                Some(path) => answer.path("path", VPath::from_os_str(path.as_os_str())),
                None => answer.nothing("path"),
            }
        } else if call.name == PROVIDER_SOURCE.name {
            let source = self.0.source_properties(at);
            match source.preview_cap {
                Some(cap) => answer.uint("preview_cap", cap),
                None => answer.nothing("preview_cap"),
            }
            answer.bool("preview_always", source.preview_always);
        } else {
            return Err(Fault::UnknownCall);
        }
        Ok(())
    }

    fn start(
        &self,
        call: &'static Call,
        args: Args<'_>,
        _: &mut Pack<'_>,
        started: Started,
    ) -> Result<(), Fault> {
        let at = args.location("at")?.clone();
        let provider = Arc::clone(&self.0);
        if call.name == PROVIDER_LIST.name {
            let options = ListOptions {
                hidden: args.bool("hidden"),
                system: args.bool("system"),
                depth: args.named("depth")?,
            };
            let cancel = started.cancel().clone();
            let entries = move || pieces(provider.list(&at, options, cancel));
            started.stream_with(entries, |item, entries| {
                item.own_entries("entries", entries);
            });
        } else if call.name == PROVIDER_STAT.name {
            let work = async move { provider.stat(&at).await };
            started.answer_with(work, |end, entry| end.own_entries("entry", vec![entry]));
        } else if call.name == PROVIDER_OPEN_READ.name {
            let offset = args.uint("offset").unwrap_or(0);
            let work = async move {
                match offset {
                    0 => provider.open_read(&at).await,
                    offset => provider.open_read_at(&at, offset).await,
                }
            };
            started.answer_with(work, |end, reader| {
                end.object("reader", Arc::new(ServedReader::new(reader)));
            });
        } else {
            return Err(Fault::UnknownCall);
        }
        Ok(())
    }
}

/// A listing in batches of no more than [`BATCH`].
fn pieces(entries: EntryStream) -> EntryStream {
    let split = |batch: Result<Vec<Entry>, Error>| {
        let pieces = match batch {
            Ok(mut rest) => {
                let mut pieces = Vec::with_capacity(rest.len() / BATCH + 1);
                while rest.len() > BATCH {
                    let after = rest.split_off(BATCH);
                    pieces.push(Ok(std::mem::replace(&mut rest, after)));
                }
                pieces.push(Ok(rest));
                pieces
            }
            Err(error) => vec![Err(error)],
        };
        futures::stream::iter(pieces)
    };
    entries.flat_map(split).boxed()
}

/// An open file of this side.
struct ServedReader(Arc<Mutex<ReadHandle>>);

impl ServedReader {
    fn new(reader: ReadHandle) -> Self {
        Self(Arc::new(Mutex::new(reader)))
    }
}

impl Object for ServedReader {
    fn call(&self, _: &'static Call, _: Args<'_>, _: &mut Pack<'_>) -> Result<(), Fault> {
        Err(Fault::UnknownCall)
    }

    fn start(
        &self,
        call: &'static Call,
        args: Args<'_>,
        _: &mut Pack<'_>,
        started: Started,
    ) -> Result<(), Fault> {
        if call.name != READER_READ.name {
            return Err(Fault::UnknownCall);
        }
        let max = args.uint("max").unwrap_or(0).min(MOST as u64);
        let reader = Arc::clone(&self.0);
        let work = async move {
            let mut reader = reader.lock().await;
            let mut bytes = Vec::with_capacity(usize::try_from(max).unwrap_or(MOST));
            let mut part = (&mut *reader).take(max);
            part.read_buf(&mut bytes).await.map_err(Error::Io)?;
            Ok(bytes)
        };
        started.answer_with(work, |end, bytes| end.buffer("bytes", bytes.into()));
        Ok(())
    }
}

/// A provider of the other side.
pub struct Proxy {
    id: ProviderId,
    remote: Remote,
    cancel: CancelToken,
}

/// What `work` gives, or that it was cancelled.
async fn unless<T>(
    cancel: &CancelToken,
    work: impl Future<Output = Result<T, Fault>>,
) -> Result<T, Fault> {
    tokio::select! {
        biased;
        () = cancel.cancelled() => Err(Fault::Failed(Error::Cancelled)),
        result = work => result,
    }
}

impl Proxy {
    /// The provider behind `remote`, whose locations carry `id`.
    #[must_use]
    pub fn new(id: ProviderId, remote: Remote) -> Self {
        Self::until(id, remote, CancelToken::new())
    }

    /// The same, for work that ends with `cancel`: what is waited for then
    /// is not answered any more, so that nobody waits for good on a server
    /// that says nothing.
    #[must_use]
    pub fn until(id: ProviderId, remote: Remote, cancel: CancelToken) -> Self {
        Self { id, remote, cancel }
    }

    async fn wanted<T>(&self, work: impl Future<Output = Result<T, Fault>>) -> Result<T, Error> {
        unless(&self.cancel, work).await.map_err(Error::from)
    }

    /// Asks something that is answered at once. Without an answer it is
    /// what a provider says that does not mention it.
    fn ask<'a, T: Default>(
        &self,
        call: &'static Call,
        fill: impl FnOnce(&mut Pack<'a>),
        read: impl FnOnce(Args<'_>) -> T,
    ) -> T {
        let answer = self.remote.call(call, fill, |answer| Ok(read(answer)));
        answer.unwrap_or_else(|fault| {
            tracing::warn!(provider = self.id.0, call = call.name, %fault, "no answer");
            T::default()
        })
    }
}

/// The capabilities behind `bits`, as they cross.
#[must_use]
pub fn capabilities_of(bits: Option<u64>) -> Capabilities {
    // Those of a newer side say nothing here.
    let bits = bits.unwrap_or(0) & u64::from(u32::MAX);
    Capabilities::from_bits_truncate(u32::try_from(bits).unwrap_or(0))
}

const READ_ONLY: Error = Error::Unsupported("this provider can only be read");

#[async_trait]
impl Provider for Proxy {
    fn id(&self) -> ProviderId {
        self.id
    }

    fn capabilities(&self, loc: &Location) -> Capabilities {
        let read = |answer: Args<'_>| capabilities_of(answer.uint("capabilities"));
        let all = self.ask(
            &PROVIDER_CAPABILITIES,
            |args| args.location("at", loc),
            read,
        );
        all.difference(NOT_YET)
    }

    fn unavailable_reason(&self, loc: &Location, capability: Capabilities) -> Option<String> {
        self.ask(
            &PROVIDER_REASON,
            |args| {
                args.location("at", loc);
                args.uint("capability", capability.bits().into());
            },
            |answer| answer.text("text").map(str::to_owned),
        )
    }

    fn local_path(&self, loc: &Location) -> Option<PathBuf> {
        let read = |answer: Args<'_>| answer.path("path");
        let path = self.ask(&PROVIDER_LOCAL_PATH, |args| args.location("at", loc), read);
        sys::paths::to_path(&path?).ok()
    }

    fn source_properties(&self, loc: &Location) -> SourceProperties {
        self.ask(
            &PROVIDER_SOURCE,
            |args| args.location("at", loc),
            |answer| SourceProperties {
                preview_cap: answer.uint("preview_cap"),
                preview_always: answer.bool("preview_always"),
            },
        )
    }

    fn list(&self, loc: &Location, opts: ListOptions, cancel: CancelToken) -> EntryStream {
        let batches = self.remote.stream(
            &PROVIDER_LIST,
            |args| {
                args.location("at", loc);
                args.bool("hidden", opts.hidden);
                args.bool("system", opts.system);
                args.named("depth", opts.depth);
            },
            |item| item.entries("entries"),
        );
        match batches {
            Ok(batches) => batches
                .map(|batch| batch.map_err(Error::from))
                .take_until(cancel.cancelled())
                .take_until(self.cancel.cancelled())
                .boxed(),
            Err(fault) => futures::stream::iter([Err(fault.into())]).boxed(),
        }
    }

    async fn stat(&self, loc: &Location) -> Result<Entry, Error> {
        let entry = self.remote.ask(
            &PROVIDER_STAT,
            |args| args.location("at", loc),
            |end| end.entry("entry"),
        );
        self.wanted(entry).await
    }

    async fn open_read(&self, loc: &Location) -> Result<ReadHandle, Error> {
        self.open_read_at(loc, 0).await
    }

    async fn open_read_at(&self, loc: &Location, offset: u64) -> Result<ReadHandle, Error> {
        let reader = self.remote.ask(
            &PROVIDER_OPEN_READ,
            |args| {
                args.location("at", loc);
                args.uint("offset", offset);
            },
            |mut end| end.object("reader"),
        );
        Ok(Box::new(Reader {
            remote: self.wanted(reader).await?,
            cancel: self.cancel.clone(),
            next: Next::Read(Buffer::default(), 0),
        }))
    }

    async fn open_write(&self, _: &Location, _: WriteOptions) -> Result<WriteHandle, Error> {
        Err(READ_ONLY)
    }

    async fn create_dir(&self, _: &Location) -> Result<Entry, Error> {
        Err(READ_ONLY)
    }

    async fn rename(&self, _: &Location, _: &Location) -> Result<Entry, Error> {
        Err(READ_ONLY)
    }

    async fn remove(&self, _: &Location, _: RemoveMode) -> Result<(), Error> {
        Err(READ_ONLY)
    }

    async fn link(&self, _: &Location, _: &Location, _: LinkKind) -> Result<Entry, Error> {
        Err(READ_ONLY)
    }

    async fn copy(
        &self,
        _: &Location,
        _: &Location,
        _: CopyOptions,
        _: ProgressSink,
        _: CancelToken,
    ) -> Result<(), Error> {
        Err(READ_ONLY)
    }

    fn watch(&self, _: &Location) -> Result<ChangeStream, Error> {
        Err(Error::Unsupported("this provider does not watch"))
    }
}

type Reading = Pin<Box<dyn Future<Output = Result<Buffer, Fault>> + Send>>;

/// What an open file of the other side does next.
enum Next {
    /// Hand out the bytes from here on.
    Read(Buffer, usize),
    /// Wait for more.
    Wait(Reading),
}

/// An open file of the other side.
struct Reader {
    remote: Remote,
    cancel: CancelToken,
    next: Next,
}

impl AsyncRead for Reader {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        if buf.remaining() == 0 {
            return Poll::Ready(Ok(()));
        }
        loop {
            match &mut self.next {
                Next::Read(bytes, from) if *from < bytes.len() => {
                    let part = &bytes[*from..];
                    let part = &part[..part.len().min(buf.remaining())];
                    buf.put_slice(part);
                    *from += part.len();
                    return Poll::Ready(Ok(()));
                }
                Next::Read(..) => {
                    let max = buf.remaining().clamp(LEAST, MOST);
                    let (remote, cancel) = (self.remote.clone(), self.cancel.clone());
                    self.next = Next::Wait(Box::pin(async move {
                        let fill = |args: &mut Pack<'_>| args.uint("max", max as u64);
                        let read = |mut end: Args<'_>| end.buffer("bytes");
                        let bytes = remote.ask(&READER_READ, fill, read);
                        let bytes = unless(&cancel, bytes).await?;
                        if bytes.len() > max {
                            return Err(bad("more bytes than were asked for"));
                        }
                        Ok(bytes)
                    }));
                }
                Next::Wait(reading) => {
                    let bytes = ready!(reading.as_mut().poll(cx));
                    self.next = Next::Read(Buffer::default(), 0);
                    let bytes = bytes.map_err(|fault| match Error::from(fault) {
                        Error::Io(error) => error,
                        other => std::io::Error::other(other),
                    })?;
                    if bytes.is_empty() {
                        return Poll::Ready(Ok(()));
                    }
                    self.next = Next::Read(bytes, 0);
                }
            }
        }
    }
}
