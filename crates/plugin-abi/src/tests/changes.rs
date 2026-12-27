//! What changes something at a provider, across the boundary: that it is
//! done, how it fails, and what is left when nobody waits for it any more.

use std::collections::BTreeMap;
use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};

use ext::{
    ChangeStream, CopyOptions, FsChange, LinkKind, ProgressSink, ReadHandle, RemoveMode,
    TransferMode, WriteHandle, WriteOptions,
};
use tokio::io::{AsyncWrite, AsyncWriteExt as _, DuplexStream};
use tokio::sync::mpsc::UnboundedReceiver;

use super::*;

/// What the desk saw, in order.
#[derive(Default)]
struct Seen {
    files: Mutex<BTreeMap<String, Vec<u8>>>,
    said: Mutex<Vec<String>>,
    /// How many changes were taken from a watch.
    taken: AtomicUsize,
}

impl Seen {
    fn say(&self, what: impl Into<String>) {
        self.said.lock().unwrap().push(what.into());
    }
    fn said(&self) -> Vec<String> {
        self.said.lock().unwrap().clone()
    }
    fn file(&self, at: &str) -> Option<Vec<u8>> {
        self.files.lock().unwrap().get(at).cloned()
    }
}

/// A provider that is written to.
#[derive(Default)]
struct Desk {
    seen: Arc<Seen>,
    /// What `/slow` is written to: the test reads the other end.
    slow: Mutex<Option<DuplexStream>>,
    /// What a watch says.
    changes: Mutex<Option<UnboundedReceiver<FsChange>>>,
}

/// A file that is there once it was shut down, and holds a little at a time.
struct Sheet {
    seen: Arc<Seen>,
    at: String,
    bytes: Vec<u8>,
    finished: bool,
}

impl AsyncWrite for Sheet {
    fn poll_write(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        if self.at == "/full" && self.bytes.len() > 100_000 {
            let full = io::Error::new(io::ErrorKind::StorageFull, "no room on the desk");
            return Poll::Ready(Err(full));
        }
        let some = &bytes[..bytes.len().min(70_000)];
        self.bytes.extend_from_slice(some);
        Poll::Ready(Ok(some.len()))
    }
    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.seen.say(format!("flushed {}", self.bytes.len()));
        Poll::Ready(Ok(()))
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.finished = true;
        if self.at == "/late" {
            let taken = io::Error::new(io::ErrorKind::AlreadyExists, "somebody was faster");
            return Poll::Ready(Err(taken));
        }
        let bytes = std::mem::take(&mut self.bytes);
        let at = self.at.clone();
        self.seen.files.lock().unwrap().insert(at, bytes);
        Poll::Ready(Ok(()))
    }
}

impl Drop for Sheet {
    fn drop(&mut self) {
        if !self.finished {
            self.seen.say(format!("gave up {}", self.at));
        }
    }
}

const ALL: Capabilities = Capabilities::all();

#[ext::async_trait]
impl Provider for Desk {
    fn id(&self) -> ProviderId {
        ProviderId("shelf")
    }
    fn capabilities(&self, _: &Location) -> Capabilities {
        ALL
    }
    fn name_problem(&self, at: &Location) -> Option<String> {
        (at.path.as_bytes() == b"/A").then(|| "no capitals".to_owned())
    }
    fn list(&self, _: &Location, _: ListOptions, _: CancelToken) -> ext::EntryStream {
        futures::stream::empty().boxed()
    }
    async fn stat(&self, _: &Location) -> Result<Entry, Error> {
        Err(Error::NotFound)
    }
    async fn open_read(&self, _: &Location) -> Result<ReadHandle, Error> {
        Err(Error::NotFound)
    }
    async fn open_write(&self, at: &Location, opts: WriteOptions) -> Result<WriteHandle, Error> {
        let at = at.path.to_string_lossy().to_string();
        if at == "/slow" {
            let slow = self.slow.lock().unwrap().take();
            return Ok(Box::new(slow.unwrap()));
        }
        if !opts.overwrite && self.seen.file(&at).is_some() {
            let taken = io::Error::new(io::ErrorKind::AlreadyExists, "it is taken");
            return Err(Error::Io(taken));
        }
        Ok(Box::new(Sheet {
            seen: Arc::clone(&self.seen),
            at,
            bytes: Vec::new(),
            finished: false,
        }))
    }
    async fn create_dir(&self, at: &Location) -> Result<Entry, Error> {
        self.seen
            .say(format!("folder {}", at.path.to_string_lossy()));
        Ok(Entry {
            kind: EntryKind::Dir,
            ..entry("folder")
        })
    }
    async fn rename(&self, from: &Location, to: &Location) -> Result<Entry, Error> {
        let (from, to) = (from.path.to_string_lossy(), to.path.to_string_lossy());
        self.seen.say(format!("{from} is {to}"));
        Ok(entry("renamed"))
    }
    async fn remove(&self, at: &Location, mode: RemoveMode) -> Result<(), Error> {
        self.seen
            .say(format!("{mode:?} {}", at.path.to_string_lossy()));
        match mode {
            RemoveMode::Trash => Ok(()),
            RemoveMode::Permanent => Err(Error::PermissionDenied),
        }
    }
    async fn link(&self, target: &Location, at: &Location, kind: LinkKind) -> Result<Entry, Error> {
        if kind == LinkKind::Hard {
            return Err(Error::Unsupported("no hard links on a desk"));
        }
        let (target, at) = (target.path.to_string_lossy(), at.path.to_string_lossy());
        self.seen.say(format!("{kind:?} {at} to {target}"));
        Ok(entry("link"))
    }
    async fn copy(
        &self,
        from: &Location,
        to: &Location,
        opts: CopyOptions,
        progress: ProgressSink,
        cancel: CancelToken,
    ) -> Result<(), Error> {
        let (from, to) = (from.path.to_string_lossy(), to.path.to_string_lossy());
        let bytes = |done| Progress::Bytes {
            done,
            total: Some(9),
        };
        progress.report(bytes(3));
        if from == "/endless" {
            cancel.cancelled().await;
            // Cleaning up takes a while, and is waited for.
            tokio::time::sleep(Duration::from_millis(20)).await;
            self.seen.say("cleaned up");
            return Err(Error::Cancelled);
        }
        self.seen
            .say(format!("copy {from} to {to} {}", opts.overwrite));
        progress.report(bytes(9));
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
            return Err(Error::Unsupported("a desk only moves"));
        }
        let items: Vec<_> = items
            .iter()
            .map(|i| i.path.to_string_lossy().to_string())
            .collect();
        self.seen.say(format!(
            "{} to {}",
            items.join(" "),
            to.path.to_string_lossy()
        ));
        progress.report(Progress::Items {
            done: 2,
            total: Some(2),
        });
        Ok(())
    }
    fn watch(&self, at: &Location) -> Result<ChangeStream, Error> {
        if at.path.as_bytes() == b"/still" {
            return Err(Error::Unsupported("nothing moves here"));
        }
        let changes = self.changes.lock().unwrap().take().unwrap();
        let ends = Arc::clone(&self.seen);
        struct Told(Arc<Seen>);
        impl Drop for Told {
            fn drop(&mut self) {
                self.0.say("the watch is over");
            }
        }
        let state = (changes, Told(ends));
        let next = |(mut changes, told): (UnboundedReceiver<_>, Told)| async move {
            let change = changes.recv().await?;
            told.0.taken.fetch_add(1, SeqCst);
            Some((change, (changes, told)))
        };
        Ok(futures::stream::unfold(state, next).boxed())
    }
}

/// A desk, asked across, and what it saw.
fn desk(desk: Desk) -> (Proxy, Arc<Seen>) {
    let seen = Arc::clone(&desk.seen);
    let (host, ..) = sides(Arc::new(Served(Arc::new(desk))));
    let proxy = Proxy::new(ProviderId("shelf"), host.other_side());
    (proxy, seen)
}

const NEW: WriteOptions = WriteOptions { overwrite: false };
const OVER: WriteOptions = WriteOptions { overwrite: true };

fn kind_of<T>(result: Result<T, Error>) -> (io::ErrorKind, String) {
    match result.err() {
        Some(Error::Io(error)) => (error.kind(), error.to_string()),
        other => panic!("{other:?}"),
    }
}

/// A sink, and what was last said through it.
fn sink() -> (ProgressSink, impl Fn() -> Progress) {
    let (sink, told) = ProgressSink::channel();
    (sink, move || told.borrow().clone())
}

#[test]
fn a_written_file_is_there_when_it_is_finished_and_not_before() {
    let (proxy, seen) = desk(Desk::default());
    let at = shelf_at("/a");
    let bytes: Vec<u8> = (0..5_000_003_u32).map(|n| (n % 251) as u8).collect();
    ext::runtime::block_on(async {
        let mut writer = proxy.open_write(&at, NEW).await.unwrap();
        // A few at a time, and then more than one call takes.
        for piece in bytes[..1000].chunks(7) {
            writer.write_all(piece).await.unwrap();
        }
        writer.flush().await.unwrap();
        writer.flush().await.unwrap();
        assert_eq!(seen.said(), ["flushed 1000"], "once for what was written");
        writer.write_all(&bytes[1000..]).await.unwrap();
        assert_eq!(seen.file("/a"), None);
        writer.shutdown().await.unwrap();
        assert_eq!(seen.file("/a"), Some(bytes));
        writer.shutdown().await.unwrap();
        writer.flush().await.unwrap();
        assert!(writer.write(b"more").await.is_err());
        drop(writer);

        // An empty file is one too.
        let mut empty = proxy.open_write(&shelf_at("/0"), NEW).await.unwrap();
        empty.shutdown().await.unwrap();
        assert_eq!(seen.file("/0"), Some(Vec::new()));

        // What is taken stays, and its kind is what Rick asks by.
        let (kind, text) = kind_of(proxy.open_write(&at, NEW).await);
        assert_eq!(kind, io::ErrorKind::AlreadyExists);
        assert_eq!(text, "it is taken");
        let mut over = proxy.open_write(&at, OVER).await.unwrap();
        over.write_all(b"new").await.unwrap();
        over.shutdown().await.unwrap();
        assert_eq!(seen.file("/a").as_deref(), Some(&b"new"[..]));
        assert_eq!(seen.said().len(), 1, "nothing was given up");
    });
}

#[test]
fn a_file_that_is_not_finished_is_given_up() {
    let (proxy, seen) = desk(Desk::default());
    ext::runtime::block_on(async {
        let mut writer = proxy.open_write(&shelf_at("/a"), NEW).await.unwrap();
        writer.write_all(b"half").await.unwrap();
        writer.flush().await.unwrap();
        drop(writer);
    });
    eventually("it is given up", || {
        seen.said() == ["flushed 4", "gave up /a"]
    });
    assert_eq!(seen.file("/a"), None);
}

#[test]
fn a_write_that_failed_says_why_and_leaves_no_file() {
    let (proxy, seen) = desk(Desk::default());
    ext::runtime::block_on(async {
        let mut writer = proxy.open_write(&shelf_at("/full"), NEW).await.unwrap();
        let mut result = Ok(());
        for _ in 0..100 {
            result = writer.write_all(&vec![1; 50_000]).await;
            if result.is_err() {
                break;
            }
        }
        let error = result.unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::StorageFull);
        assert_eq!(error.to_string(), "no room on the desk");
        // No later call may make a file of what arrived.
        assert!(writer.shutdown().await.is_err());
        assert!(writer.write_all(b"x").await.is_err());
        drop(writer);

        // The last word is the one of the end.
        let mut late = proxy.open_write(&shelf_at("/late"), NEW).await.unwrap();
        late.write_all(b"x").await.unwrap();
        let error = late.shutdown().await.unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(error.to_string(), "somebody was faster");
    });
    eventually("it is given up", || seen.said() == ["gave up /full"]);
    assert_eq!(seen.file("/full"), None);
}

#[test]
fn a_writer_waits_for_the_other_side() {
    const MIB: usize = 1024 * 1024;
    let (ours, mut theirs) = tokio::io::duplex(MIB);
    let (proxy, _) = desk(Desk {
        slow: Mutex::new(Some(ours)),
        ..Desk::default()
    });
    ext::runtime::block_on(async {
        let mut writer = proxy.open_write(&shelf_at("/slow"), NEW).await.unwrap();
        let bytes = vec![7; MIB];
        let mut taken = 0;
        while tokio::time::timeout(Duration::from_millis(200), writer.write_all(&bytes))
            .await
            .is_ok()
        {
            taken += 1;
            assert!(taken < 10, "nobody waits");
        }
        // One lies over there, one is on its way and one is held.
        assert_eq!(taken, 3);
        let read = tokio::spawn(async move {
            let mut all = Vec::new();
            theirs.read_to_end(&mut all).await.unwrap();
            all.len()
        });
        writer.write_all(&bytes).await.unwrap();
        writer.shutdown().await.unwrap();
        assert_eq!(read.await.unwrap(), 4 * MIB);
    });
}

#[test]
fn a_write_that_is_cancelled_cannot_be_finished() {
    let (ours, mut theirs) = tokio::io::duplex(10);
    let served = Desk {
        slow: Mutex::new(Some(ours)),
        ..Desk::default()
    };
    let (host, ..) = sides(Arc::new(Served(Arc::new(served))));
    ext::runtime::block_on(async {
        let at = shelf_at("/slow");
        let fill = |args: &mut Pack<'_>| {
            args.own_location("at", at.clone());
            args.bool("overwrite", true);
        };
        let open = &contract::PROVIDER_OPEN_WRITE;
        let desk = host.other_side();
        let writer = desk.ask(open, fill, |mut end| end.object("writer"));
        let writer = writer.await.unwrap();
        let bytes = |args: &mut Pack<'_>| args.buffer("bytes", vec![1; 100].into());
        let write = writer.ask(&contract::WRITER_WRITE, bytes, |_| Ok(()));
        let wait = Duration::from_millis(50);
        assert!(tokio::time::timeout(wait, write).await.is_err());
        // Ten of the hundred bytes are there: that is no file.
        let end = writer.ask(&contract::WRITER_FINISH, |_| {}, |_| Ok(()));
        assert!(matches!(end.await, Err(Fault::Failed(Error::Io(_)))));
        let mut there = Vec::new();
        theirs.read_to_end(&mut there).await.unwrap();
        assert_eq!(there.len(), 10);
    });
}

#[test]
fn what_changes_an_entry_is_done_and_errors_say_what_they_are() {
    let (proxy, seen) = desk(Desk::default());
    let (a, b) = (shelf_at("/a"), shelf_at("/b"));
    assert_eq!(proxy.capabilities(&a), ALL - Capabilities::PERMISSIONS);
    assert_eq!(proxy.name_problem(&a), None);
    let problem = proxy.name_problem(&shelf_at("/A"));
    assert_eq!(problem.as_deref(), Some("no capitals"));
    ext::runtime::block_on(async {
        let made = proxy.create_dir(&a).await.unwrap();
        assert_eq!((made.kind, made.name.as_str()), (EntryKind::Dir, "folder"));
        assert_eq!(proxy.rename(&a, &b).await.unwrap(), entry("renamed"));
        proxy.remove(&a, RemoveMode::Trash).await.unwrap();
        let refused = proxy.remove(&a, RemoveMode::Permanent).await;
        assert!(matches!(refused, Err(Error::PermissionDenied)));
        for kind in [LinkKind::Symbolic, LinkKind::Junction, LinkKind::Shortcut] {
            assert_eq!(proxy.link(&a, &b, kind).await.unwrap(), entry("link"));
        }
        let hard = proxy.link(&a, &b, LinkKind::Hard).await;
        assert!(matches!(
            hard,
            Err(Error::Unsupported("no hard links on a desk"))
        ));
        assert_eq!(
            seen.said(),
            [
                "folder /a",
                "/a is /b",
                "Trash /a",
                "Permanent /a",
                "Symbolic /b to /a",
                "Junction /b to /a",
                "Shortcut /b to /a",
            ]
        );
    });
}

#[test]
fn a_copy_says_how_far_it_is_and_cleans_up_when_it_is_cancelled() {
    let (proxy, seen) = desk(Desk::default());
    let (a, b) = (shelf_at("/a"), shelf_at("/b"));
    let options = CopyOptions { overwrite: true };
    ext::runtime::block_on(async {
        let (progress, last) = sink();
        let copied = proxy.copy(&a, &b, options, progress, CancelToken::new());
        copied.await.unwrap();
        // The last word is out before the end.
        let all = Progress::Bytes {
            done: 9,
            total: Some(9),
        };
        assert_eq!(last(), all);
        assert_eq!(seen.said(), ["copy /a to /b true"]);

        // Cancelled: it is over when it says so, and what it said until
        // then arrived.
        let (progress, last) = sink();
        let cancel = CancelToken::new();
        let endless = shelf_at("/endless");
        let copied = proxy.copy(&endless, &b, options, progress, cancel.clone());
        let end = async {
            let begun = Progress::Bytes {
                done: 3,
                total: Some(9),
            };
            while last() != begun {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
            cancel.cancel();
        };
        let (copied, ()) = tokio::join!(copied, end);
        assert!(matches!(copied, Err(Error::Cancelled)));
        assert_eq!(seen.said().last().unwrap(), "cleaned up");

        // Nobody waits any more: it cleans up all the same.
        let (progress, _) = sink();
        let copied = proxy.copy(&endless, &b, options, progress, CancelToken::new());
        let wait = Duration::from_millis(20);
        assert!(tokio::time::timeout(wait, copied).await.is_err());
    });
    eventually("it cleans up again", || seen.said().len() == 3);
}

#[test]
fn what_was_cancelled_before_it_began_is_not_asked_for() {
    let (proxy, seen) = desk(Desk::default());
    let (a, b) = (shelf_at("/a"), shelf_at("/b"));
    let cancel = CancelToken::new();
    cancel.cancel();
    ext::runtime::block_on(async {
        let options = CopyOptions::default();
        let copied = proxy.copy(&a, &b, options, sink().0, cancel.clone());
        assert!(matches!(copied.await, Err(Error::Cancelled)));
        let items = [a.clone()];
        let moved = proxy.transfer(&items, &b, TransferMode::Move, sink().0, cancel);
        assert!(matches!(moved.await, Err(Error::Cancelled)));
    });
    assert!(seen.said().is_empty(), "{:?}", seen.said());
}

#[test]
fn a_transfer_is_done_there_or_left_to_rick() {
    let (proxy, seen) = desk(Desk::default());
    let items = [shelf_at("/a"), shelf_at("/b")];
    let to = shelf_at("/to");
    ext::runtime::block_on(async {
        let (progress, last) = sink();
        let transfer = |mode, progress| {
            let cancel = CancelToken::new();
            proxy.transfer(&items, &to, mode, progress, cancel)
        };
        transfer(TransferMode::Move, progress).await.unwrap();
        assert_eq!(seen.said(), ["/a /b to /to"]);
        let all = Progress::Items {
            done: 2,
            total: Some(2),
        };
        assert_eq!(last(), all);
        let copied = transfer(TransferMode::Copy, sink().0).await;
        assert!(matches!(
            copied,
            Err(Error::Unsupported("a desk only moves"))
        ));
    });
}

/// A desk that is watched, with what sends its changes.
fn watched() -> (
    Proxy,
    Arc<Seen>,
    tokio::sync::mpsc::UnboundedSender<FsChange>,
) {
    let (tell, changes) = tokio::sync::mpsc::unbounded_channel();
    let (proxy, seen) = desk(Desk {
        changes: Mutex::new(Some(changes)),
        ..Desk::default()
    });
    (proxy, seen, tell)
}

#[test]
fn a_watch_says_what_happened_until_nobody_listens() {
    let (proxy, seen, tell) = watched();
    let still = proxy.watch(&shelf_at("/still"));
    assert!(matches!(
        still.err(),
        Some(Error::Unsupported("nothing moves here"))
    ));
    let all = [
        FsChange::Created(entries()[2].clone()),
        FsChange::Removed(EntryId::new(ProviderId("shelf"), u128::MAX - 1)),
        FsChange::Modified(entry("a")),
        FsChange::Renamed {
            from: EntryId::new(ProviderId("other"), 0),
            to: entry("b"),
        },
        FsChange::Rescan,
    ];
    let mut changes = proxy.watch(&shelf_at("/")).unwrap();
    ext::runtime::block_on(async {
        for change in &all {
            tell.send(change.clone()).unwrap();
            assert_eq!(changes.next().await.as_ref(), Some(change));
        }
    });
    drop(changes);
    eventually("it is over", || seen.said() == ["the watch is over"]);

    // One that ends over there ends here.
    let (proxy, _, tell) = watched();
    let mut changes = proxy.watch(&shelf_at("/")).unwrap();
    tell.send(FsChange::Rescan).unwrap();
    drop(tell);
    ext::runtime::block_on(async {
        assert_eq!(changes.next().await, Some(FsChange::Rescan));
        assert_eq!(changes.next().await, None);
    });
}

#[test]
fn a_watch_nobody_reads_has_the_folder_listed_again() {
    let (proxy, seen, tell) = watched();
    let mut changes = proxy.watch(&shelf_at("/")).unwrap();
    let removed = |n: u128| FsChange::Removed(EntryId::new(ProviderId("shelf"), n));
    for n in 0..5000 {
        tell.send(removed(n)).unwrap();
    }
    eventually("all were taken", || seen.taken.load(SeqCst) == 5000);
    ext::runtime::block_on(async {
        for n in 0..1025 {
            assert_eq!(changes.next().await, Some(removed(n)));
        }
        // One stands for the rest, and then it goes on.
        assert_eq!(changes.next().await, Some(FsChange::Rescan));
        tell.send(removed(7)).unwrap();
        assert_eq!(changes.next().await, Some(removed(7)));
    });
}

/// `link` as a side of protocol 1 shows it.
fn older(link: &Link) -> *const RickPeer {
    // SAFETY: a copy of a table that lives for good.
    let mut table = unsafe { *link.table() };
    table.protocol = 1;
    Box::leak(Box::new(table))
}

#[test]
fn a_side_of_protocol_1_has_a_provider_that_can_only_be_read() {
    const READ: Capabilities = Capabilities::SEEK
        .union(Capabilities::REMOTE)
        .union(Capabilities::SEARCH_SUBTREE)
        .union(Capabilities::DOWNLOAD);
    let side = |root: Arc<dyn Object>| Link::new(Box::new(Told::default()), |_| root);
    let served = || Arc::new(Served(Arc::new(Desk::default())));
    let at = shelf_at("/a");
    let capabilities = |link: &Arc<Link>| {
        let fill = |args: &mut Pack<'_>| args.own_location("at", at.clone());
        let read = |answer: Args<'_>| Ok(answer.uint("capabilities"));
        let call = &contract::PROVIDER_CAPABILITIES;
        link.other_side().call(call, fill, read).unwrap()
    };

    // Rick's own provider, asked by an older plugin: whatever that makes of
    // what it is told, it is told no more than it can ask for.
    let (host, plugin) = (side(served()), side(nothing()));
    // SAFETY: the tables of two links live for good, and a copy as well.
    unsafe {
        plugin.meet(host.table()).unwrap();
        host.meet(older(&plugin)).unwrap();
    }
    assert_eq!(capabilities(&plugin), Some(READ.bits().into()));

    // The provider of an older plugin, asked by Rick.
    let (host, plugin) = (side(nothing()), side(served()));
    // SAFETY: as above.
    unsafe {
        plugin.meet(host.table()).unwrap();
        host.meet(older(&plugin)).unwrap();
    }
    let proxy = Proxy::new(ProviderId("shelf"), host.other_side());
    assert_eq!(proxy.capabilities(&at), READ);
    assert_eq!(proxy.name_problem(&shelf_at("/A")), None);
    ext::runtime::block_on(async {
        let only_read = |error: Option<Error>| {
            let text = error.unwrap().to_string();
            assert_eq!(text, "unsupported: this provider can only be read");
        };
        only_read(proxy.open_write(&at, NEW).await.err());
        only_read(proxy.create_dir(&at).await.err());
        only_read(proxy.rename(&at, &at).await.err());
        only_read(proxy.remove(&at, RemoveMode::Trash).await.err());
        only_read(proxy.link(&at, &at, LinkKind::Symbolic).await.err());
        let cancel = CancelToken::new();
        let options = CopyOptions::default();
        let copied = proxy.copy(&at, &at, options, sink().0, cancel.clone());
        only_read(copied.await.err());
        let (items, mode) = ([at.clone()], TransferMode::Move);
        let there = proxy.transfer(&items, &at, mode, sink().0, cancel);
        assert!(matches!(there.await, Err(Error::Unsupported(_))));
    });
    assert!(matches!(
        proxy.watch(&at).err(),
        Some(Error::Unsupported("this provider does not watch"))
    ));
}

/// Gives a little at a time, waits once in between, and then fails.
struct Drips(u32);

impl tokio::io::AsyncRead for Drips {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        self.0 += 1;
        match self.0 {
            10 => {
                cx.waker().wake_by_ref();
                Poll::Pending
            }
            1..=20 => {
                buf.put_slice(&[1; 100]);
                Poll::Ready(Ok(()))
            }
            21 => Poll::Ready(Err(io::ErrorKind::ConnectionReset.into())),
            _ => Poll::Ready(Ok(())),
        }
    }
}

#[test]
fn a_read_takes_what_is_there_and_tells_an_error_after_it() {
    struct Gutter;
    #[ext::async_trait]
    impl Provider for Gutter {
        fn id(&self) -> ProviderId {
            ProviderId("shelf")
        }
        fn capabilities(&self, _: &Location) -> Capabilities {
            Capabilities::empty()
        }
        fn list(&self, _: &Location, _: ListOptions, _: CancelToken) -> ext::EntryStream {
            futures::stream::empty().boxed()
        }
        async fn stat(&self, _: &Location) -> Result<Entry, Error> {
            Err(Error::NotFound)
        }
        async fn open_read(&self, _: &Location) -> Result<ReadHandle, Error> {
            Ok(Box::new(Drips(0)))
        }
        async fn open_write(&self, _: &Location, _: WriteOptions) -> Result<WriteHandle, Error> {
            Err(Error::NotFound)
        }
        async fn create_dir(&self, _: &Location) -> Result<Entry, Error> {
            Err(Error::NotFound)
        }
        async fn rename(&self, _: &Location, _: &Location) -> Result<Entry, Error> {
            Err(Error::NotFound)
        }
        async fn remove(&self, _: &Location, _: RemoveMode) -> Result<(), Error> {
            Err(Error::NotFound)
        }
        async fn link(&self, _: &Location, _: &Location, _: LinkKind) -> Result<Entry, Error> {
            Err(Error::NotFound)
        }
        async fn copy(
            &self,
            _: &Location,
            _: &Location,
            _: CopyOptions,
            _: ProgressSink,
            _: CancelToken,
        ) -> Result<(), Error> {
            Err(Error::NotFound)
        }
        fn watch(&self, _: &Location) -> Result<ChangeStream, Error> {
            Err(Error::NotFound)
        }
    }
    let (host, ..) = sides(Arc::new(Served(Arc::new(Gutter))));
    let proxy = Proxy::new(ProviderId("shelf"), host.other_side());
    ext::runtime::block_on(async {
        let mut reader = proxy.open_read(&shelf_at("/")).await.unwrap();
        let mut bytes = [0; 5000];
        // All that is there before it waits, and no more is waited for.
        assert_eq!(reader.read(&mut bytes).await.unwrap(), 900);
        assert_eq!(reader.read(&mut bytes).await.unwrap(), 1000);
        let error = reader.read(&mut bytes).await.unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::ConnectionReset);
        assert_eq!(reader.read(&mut bytes).await.unwrap(), 0);
    });
}

#[test]
fn what_is_in_the_trash_crosses_whole() {
    let item = |name: &str, deleted_at| ext::TrashedItem {
        original: format!("/home/ü/{name}").into(),
        trashed: format!("/trash/files/{name}").into(),
        deleted_at,
    };
    let time = SystemTime::UNIX_EPOCH + Duration::new(1_700_000_000, 123_456_700);
    let all = vec![item("a", time), item("b", SystemTime::UNIX_EPOCH)];
    let given = all.clone();
    let (host, ..) = sides(calls(move |_, _, answer| {
        answer.records("items", &given, Pack::trashed);
        Ok(())
    }));
    let list = &contract::DESKTOP_LIST_TRASH;
    let read = host.other_side().call(
        list,
        |_| {},
        |mut answer| {
            let items = answer.records("items").into_iter();
            items
                .map(|item| item.trashed())
                .collect::<Result<Vec<_>, _>>()
        },
    );
    assert_eq!(read.unwrap(), all);
}

#[test]
fn a_section_of_the_info_panel_crosses_whole() {
    let row = |name: &str, value: &str| (name.to_owned(), value.to_owned());
    let section = ext::PanelSection {
        title: "Trash".to_owned(),
        rows: vec![row("From", "/home/ü"), row("", "")],
    };
    let given = section.clone();
    let (host, ..) = sides(calls(move |_, _, answer| {
        answer.panel("panel", given.clone());
        Ok(())
    }));
    let of = [entry("a")];
    let read = host.other_side().call(
        &contract::DECORATOR_PANEL,
        |args| args.entries("entry", &of),
        |mut answer| answer.panel("panel"),
    );
    assert_eq!(read.unwrap(), section);
}
