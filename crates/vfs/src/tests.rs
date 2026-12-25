//! Tests against an in-memory provider, so two providers can be mounted.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Cursor;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll};

use ext::{
    Capabilities, ChangeStream, CopyOptions, EntryStream, LinkKind, ListOptions, Provider,
    ReadHandle, RemoveMode, WriteHandle, WriteOptions, async_trait, platform,
};
use futures::{StreamExt, stream};
use runtime::{PauseGate, ProgressSink};
use tokio::io::AsyncWrite;
use types::{
    Attrs, CancelToken, Entry, EntryId, EntryKind, Error, Location, Progress, ProviderId, VPath,
};

use super::{Failures, LeftOut, Mounts, Transfer, Verdict, copy, move_entry};

#[derive(Clone, Debug, PartialEq, Eq)]
enum Node {
    File(Vec<u8>),
    Dir,
    /// A socket, a pipe or a device.
    Special,
}

type Tree = Arc<Mutex<BTreeMap<Vec<u8>, Node>>>;

fn lock(tree: &Tree) -> MutexGuard<'_, BTreeMap<Vec<u8>, Node>> {
    tree.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A provider over a map from path bytes to nodes, with `/` separators.
struct Memory {
    id: ProviderId,
    tree: Tree,
    native_copies: AtomicUsize,
    /// Paths that can be neither listed, read, copied nor removed.
    denied: Mutex<BTreeSet<String>>,
    /// Paths that are not removed, while what is beside them is.
    kept: Mutex<BTreeSet<String>>,
    /// The folder of this machine its entries are said to be in.
    disk: Mutex<Option<PathBuf>>,
    /// Paths of which a rename says once that it failed when it is done.
    unsure: Mutex<BTreeSet<String>>,
}

impl Memory {
    fn new(id: &'static str) -> Arc<Self> {
        let mut tree = BTreeMap::new();
        tree.insert(b"/".to_vec(), Node::Dir);
        Arc::new(Self {
            id: ProviderId(id),
            tree: Arc::new(Mutex::new(tree)),
            native_copies: AtomicUsize::new(0),
            denied: Mutex::default(),
            kept: Mutex::default(),
            disk: Mutex::default(),
            unsure: Mutex::default(),
        })
    }

    fn denied(&self) -> MutexGuard<'_, BTreeSet<String>> {
        self.denied.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn kept(&self) -> MutexGuard<'_, BTreeSet<String>> {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn allows(&self, loc: &Location) -> Result<(), Error> {
        if self.denied().contains(&loc.path.to_string()) {
            return Err(Error::PermissionDenied);
        }
        Ok(())
    }

    /// The paths below `/`.
    fn paths(&self) -> Vec<String> {
        lock(&self.tree)
            .keys()
            .skip(1)
            .map(|path| String::from_utf8_lossy(path).into_owned())
            .collect()
    }

    fn put(&self, path: &str, node: Node) {
        lock(&self.tree).insert(path.as_bytes().to_vec(), node);
    }

    fn get(&self, path: &str) -> Option<Node> {
        lock(&self.tree).get(path.as_bytes()).cloned()
    }

    fn entry(&self, path: &[u8], node: &Node) -> Entry {
        let vpath = VPath::from_bytes(path.to_vec());
        Entry {
            id: EntryId::new(self.id, u128::from(fxhash(path))),
            name: String::from_utf8_lossy(vpath.file_name().unwrap_or(b"/")).into_owned(),
            kind: match node {
                Node::File(_) => EntryKind::File,
                Node::Dir => EntryKind::Dir,
                Node::Special => EntryKind::Other,
            },
            size: match node {
                Node::File(bytes) => Some(bytes.len() as u64),
                Node::Dir | Node::Special => None,
            },
            path: vpath,
            created: None,
            modified: None,
            accessed: None,
            attrs: Attrs::empty(),
            mime: None,
        }
    }
}

fn fxhash(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xCBF2_9CE4_8422_2325u64, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01B3)
    })
}

fn parent_of(path: &[u8]) -> &[u8] {
    match path.iter().rposition(|&b| b == b'/') {
        Some(0) | None => b"/",
        Some(i) => &path[..i],
    }
}

/// Collects writes and stores the file when shut down.
struct MemoryWriter {
    tree: Tree,
    path: Vec<u8>,
    buffer: Vec<u8>,
}

impl AsyncWrite for MemoryWriter {
    fn poll_write(
        mut self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        self.buffer.extend_from_slice(buf);
        Poll::Ready(Ok(buf.len()))
    }
    fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        let bytes = std::mem::take(&mut self.buffer);
        lock(&self.tree).insert(self.path.clone(), Node::File(bytes));
        Poll::Ready(Ok(()))
    }
}

#[async_trait]
impl Provider for Memory {
    fn id(&self) -> ProviderId {
        self.id
    }

    fn capabilities(&self, _loc: &Location) -> Capabilities {
        Capabilities::WRITE | Capabilities::RENAME
    }

    fn local_path(&self, loc: &Location) -> Option<PathBuf> {
        let disk = self.disk.lock().unwrap_or_else(PoisonError::into_inner);
        let path = loc.path.to_string();
        Some(disk.as_ref()?.join(path.trim_start_matches('/')))
    }

    fn list(&self, loc: &Location, _opts: ListOptions, _cancel: CancelToken) -> EntryStream {
        if let Err(error) = self.allows(loc) {
            return stream::iter(vec![Err(error)]).boxed();
        }
        let parent = loc.path.as_bytes().to_vec();
        let children: Vec<Entry> = lock(&self.tree)
            .iter()
            .filter(|(path, _)| {
                path.as_slice() != parent.as_slice() && parent_of(path) == parent.as_slice()
            })
            .map(|(path, node)| self.entry(path, node))
            .collect();
        // Two batches, to exercise batch handling.
        let (a, b) = children.split_at(children.len() / 2);
        stream::iter(vec![Ok(a.to_vec()), Ok(b.to_vec())]).boxed()
    }

    async fn stat(&self, loc: &Location) -> Result<Entry, Error> {
        let path = loc.path.as_bytes();
        lock(&self.tree)
            .get(path)
            .map(|node| self.entry(path, node))
            .ok_or(Error::NotFound)
    }

    async fn open_read(&self, loc: &Location) -> Result<ReadHandle, Error> {
        self.allows(loc)?;
        match lock(&self.tree).get(loc.path.as_bytes()) {
            Some(Node::File(bytes)) => Ok(Box::new(Cursor::new(bytes.clone()))),
            Some(Node::Dir | Node::Special) => Err(Error::Unsupported("cannot read it")),
            None => Err(Error::NotFound),
        }
    }

    async fn open_write(&self, loc: &Location, opts: WriteOptions) -> Result<WriteHandle, Error> {
        let path = loc.path.as_bytes().to_vec();
        let tree = lock(&self.tree);
        if !opts.overwrite && tree.contains_key(&path) {
            return Err(Error::Io(std::io::ErrorKind::AlreadyExists.into()));
        }
        if !tree.contains_key(parent_of(&path)) {
            return Err(Error::NotFound);
        }
        drop(tree);
        Ok(Box::new(MemoryWriter {
            tree: Arc::clone(&self.tree),
            path,
            buffer: Vec::new(),
        }))
    }

    async fn create_dir(&self, loc: &Location) -> Result<Entry, Error> {
        let path = loc.path.as_bytes().to_vec();
        let mut tree = lock(&self.tree);
        if tree.contains_key(&path) {
            return Err(Error::Io(std::io::ErrorKind::AlreadyExists.into()));
        }
        tree.insert(path.clone(), Node::Dir);
        drop(tree);
        Ok(self.entry(&path, &Node::Dir))
    }

    /// Takes what is in a folder along, and replaces nothing.
    async fn rename(&self, from: &Location, to: &Location) -> Result<Entry, Error> {
        let (from, to) = (from.path.as_bytes(), to.path.as_bytes());
        let mut tree = lock(&self.tree);
        if tree.contains_key(to) {
            return Err(Error::Io(std::io::ErrorKind::AlreadyExists.into()));
        }
        let node = tree.get(from).cloned().ok_or(Error::NotFound)?;
        *tree = std::mem::take(&mut *tree)
            .into_iter()
            .map(|(path, node)| match path.strip_prefix(from) {
                Some(rest) if rest.is_empty() || rest[0] == b'/' => ([to, rest].concat(), node),
                _ => (path, node),
            })
            .collect();
        drop(tree);
        let mut unsure = self.unsure.lock().unwrap_or_else(PoisonError::into_inner);
        if unsure.remove(&*String::from_utf8_lossy(from)) {
            return Err(Error::Io(std::io::ErrorKind::TimedOut.into()));
        }
        Ok(self.entry(to, &node))
    }

    async fn remove(&self, loc: &Location, _mode: RemoveMode) -> Result<(), Error> {
        self.allows(loc)?;
        let prefix = loc.path.as_bytes().to_vec();
        let below = |path: &[u8], dir: &[u8]| {
            path == dir || (path.starts_with(dir) && path.get(dir.len()) == Some(&b'/'))
        };
        let kept: Vec<Vec<u8>> = self.kept().iter().map(|p| p.clone().into_bytes()).collect();
        let mut tree = lock(&self.tree);
        let before = tree.len();
        tree.retain(|path, _| !below(path, &prefix) || kept.iter().any(|kept| below(kept, path)));
        if tree.keys().any(|path| below(path, &prefix)) {
            // As `rm -rf`, which goes on after what it cannot remove.
            return Err(Error::PermissionDenied);
        }
        if tree.len() == before {
            return Err(Error::NotFound);
        }
        Ok(())
    }

    async fn link(
        &self,
        _target: &Location,
        _at: &Location,
        _kind: LinkKind,
    ) -> Result<Entry, Error> {
        Err(Error::Unsupported("no links in memory"))
    }

    async fn copy(
        &self,
        from: &Location,
        to: &Location,
        opts: CopyOptions,
        progress: ProgressSink,
        cancel: CancelToken,
    ) -> Result<(), Error> {
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        self.allows(from)?;
        self.native_copies.fetch_add(1, Ordering::Relaxed);
        let mut tree = lock(&self.tree);
        let node = tree
            .get(from.path.as_bytes())
            .cloned()
            .ok_or(Error::NotFound)?;
        if !opts.overwrite && tree.contains_key(to.path.as_bytes()) {
            return Err(Error::Io(std::io::ErrorKind::AlreadyExists.into()));
        }
        let size = match &node {
            Node::File(b) => b.len() as u64,
            Node::Dir | Node::Special => 0,
        };
        tree.insert(to.path.as_bytes().to_vec(), node);
        progress.report(Progress::Bytes {
            done: size,
            total: Some(size),
        });
        Ok(())
    }

    fn watch(&self, _loc: &Location) -> Result<ChangeStream, Error> {
        Err(Error::Unsupported("no watching in memory"))
    }
}

fn loc(id: &'static str, path: &str) -> Location {
    Location::new(ProviderId(id), path)
}

fn tree_with_files(id: &'static str) -> Arc<Memory> {
    let p = Memory::new(id);
    p.put("/src", Node::Dir);
    p.put("/src/a.txt", Node::File(b"alpha".to_vec()));
    p.put("/src/sub", Node::Dir);
    p.put("/src/sub/b.bin", Node::File(vec![7u8; 3_000_000]));
    p.put("/src/sub/empty", Node::Dir);
    p
}

#[test]
fn mounts_route_by_provider_id() {
    let mounts = Mounts::new();
    let a = Memory::new("a");
    mounts.mount(a.clone());
    assert!(mounts.provider(ProviderId("a")).is_some());
    assert!(mounts.resolve(&loc("a", "/")).is_ok());
    assert!(matches!(
        mounts.resolve(&loc("b", "/")),
        Err(Error::Unsupported(_))
    ));
    assert_eq!(mounts.ids(), [ProviderId("a")]);
    assert!(format!("{mounts:?}").contains("ids"));

    let mut registry = ext::Registry::new();
    registry.provider(Memory::new("c"));
    assert_eq!(Mounts::from_registry(&registry).ids(), [ProviderId("c")]);
}

#[test]
fn cross_provider_copy_streams_a_whole_tree_with_progress() {
    let (a, b) = (tree_with_files("a"), Memory::new("b"));
    let mounts = Mounts::new();
    mounts.mount(a.clone());
    mounts.mount(b.clone());
    let (sink, rx) = ProgressSink::channel();

    runtime::block_on(copy(
        &mounts,
        &loc("a", "/src"),
        &loc("b", "/dst"),
        CopyOptions::default(),
        sink,
        CancelToken::new(),
        &PauseGate::open(),
    ))
    .unwrap_or_else(|e| panic!("{e}"));

    assert_eq!(b.get("/dst"), Some(Node::Dir));
    assert_eq!(b.get("/dst/a.txt"), Some(Node::File(b"alpha".to_vec())));
    assert_eq!(
        b.get("/dst/sub/b.bin"),
        Some(Node::File(vec![7u8; 3_000_000]))
    );
    assert_eq!(b.get("/dst/sub/empty"), Some(Node::Dir));
    assert_eq!(a.native_copies.load(Ordering::Relaxed), 0);
    assert_eq!(
        *rx.borrow(),
        Progress::Bytes {
            done: 3_000_005,
            total: Some(3_000_005)
        }
    );
}

#[test]
fn same_provider_copy_uses_the_native_path() {
    let a = tree_with_files("a");
    let mounts = Mounts::new();
    mounts.mount(a.clone());
    let (sink, rx) = ProgressSink::channel();
    runtime::block_on(copy(
        &mounts,
        &loc("a", "/src"),
        &loc("a", "/copy"),
        CopyOptions::default(),
        sink,
        CancelToken::new(),
        &PauseGate::open(),
    ))
    .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(a.native_copies.load(Ordering::Relaxed), 2);
    assert_eq!(
        a.get("/copy/sub/b.bin"),
        Some(Node::File(vec![7u8; 3_000_000]))
    );
    assert_eq!(
        *rx.borrow(),
        Progress::Bytes {
            done: 3_000_005,
            total: Some(3_000_005)
        }
    );
}

#[test]
fn existing_targets_need_overwrite() {
    let (a, b) = (tree_with_files("a"), Memory::new("b"));
    b.put("/dst", Node::Dir);
    b.put("/dst/a.txt", Node::File(b"old".to_vec()));
    let mounts = Mounts::new();
    mounts.mount(a.clone());
    mounts.mount(b.clone());

    let refused = runtime::block_on(copy(
        &mounts,
        &loc("a", "/src"),
        &loc("b", "/dst"),
        CopyOptions::default(),
        ProgressSink::channel().0,
        CancelToken::new(),
        &PauseGate::open(),
    ));
    assert!(matches!(refused, Err(Error::Io(e)) if e.kind() == std::io::ErrorKind::AlreadyExists));

    runtime::block_on(copy(
        &mounts,
        &loc("a", "/src"),
        &loc("b", "/dst"),
        CopyOptions { overwrite: true },
        ProgressSink::channel().0,
        CancelToken::new(),
        &PauseGate::open(),
    ))
    .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(b.get("/dst/a.txt"), Some(Node::File(b"alpha".to_vec())));
}

#[test]
fn a_cancelled_copy_stops_and_says_so() {
    let (a, b) = (tree_with_files("a"), Memory::new("b"));
    let mounts = Mounts::new();
    mounts.mount(a.clone());
    mounts.mount(b.clone());
    let cancel = CancelToken::new();
    cancel.cancel();
    let result = runtime::block_on(copy(
        &mounts,
        &loc("a", "/src"),
        &loc("b", "/dst"),
        CopyOptions::default(),
        ProgressSink::channel().0,
        cancel,
        &PauseGate::open(),
    ));
    assert!(matches!(result, Err(Error::Cancelled)), "{result:?}");
    assert_eq!(b.get("/dst/a.txt"), None);
}

#[test]
fn move_renames_within_a_provider_and_copies_across() {
    let (a, b) = (tree_with_files("a"), Memory::new("b"));
    let mounts = Mounts::new();
    mounts.mount(a.clone());
    mounts.mount(b.clone());

    runtime::block_on(move_entry(
        &mounts,
        &loc("a", "/src/a.txt"),
        &loc("a", "/renamed.txt"),
        CopyOptions::default(),
        ProgressSink::channel().0,
        CancelToken::new(),
        &PauseGate::open(),
    ))
    .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(a.get("/src/a.txt"), None);
    assert_eq!(a.get("/renamed.txt"), Some(Node::File(b"alpha".to_vec())));

    runtime::block_on(move_entry(
        &mounts,
        &loc("a", "/src"),
        &loc("b", "/moved"),
        CopyOptions::default(),
        ProgressSink::channel().0,
        CancelToken::new(),
        &PauseGate::open(),
    ))
    .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(a.get("/src"), None);
    assert_eq!(a.get("/src/sub/b.bin"), None);
    assert_eq!(
        b.get("/moved/sub/b.bin"),
        Some(Node::File(vec![7u8; 3_000_000]))
    );
}

/// The guard of both operations, on a provider that would do as it is told:
/// onto itself, into itself and over the folder that holds the source.
#[test]
fn an_entry_is_not_put_onto_itself_into_itself_or_over_its_folder() {
    use super::Overlap;
    for overwrite in [false, true] {
        let a = tree_with_files("a");
        a.put("/src/sub/sub", Node::File(b"inner".to_vec()));
        let mounts = Mounts::new();
        mounts.mount(a.clone());
        let before = lock(&a.tree).clone();
        let mut cases = vec![
            ("/src/a.txt", "/src/a.txt", Overlap::Same),
            ("/src", "/src", Overlap::Same),
            ("/src", "/src/src", Overlap::TargetInSource),
            ("/src", "/src/sub/deeper", Overlap::TargetInSource),
        ];
        if overwrite {
            cases.push(("/src/sub/sub", "/src/sub", Overlap::SourceInTarget));
        }
        for (from, to, expected) in cases {
            let (from, to) = (loc("a", from), loc("a", to));
            let opts = CopyOptions { overwrite };
            let results = runtime::block_on(async {
                let sink = || ProgressSink::channel().0;
                let (token, gate) = (CancelToken::new(), PauseGate::open());
                [
                    copy(&mounts, &from, &to, opts, sink(), token.clone(), &gate).await,
                    move_entry(&mounts, &from, &to, opts, sink(), token, &gate).await,
                ]
            });
            for result in results {
                assert_eq!(
                    result.err().as_ref().and_then(Overlap::of),
                    Some(expected),
                    "{from:?} to {to:?}"
                );
            }
            assert_eq!(*lock(&a.tree), before, "{from:?} to {to:?}");
        }
    }
}

/// Answers with what it was given, then with Skip, and writes down what it
/// was asked and told.
#[derive(Default)]
struct Answers {
    /// Called before each answer, with how many there were.
    before: Option<Box<dyn Fn(usize) + Send + Sync>>,
    verdicts: Vec<Verdict>,
    asked: Mutex<Vec<String>>,
    left: Mutex<Vec<(String, LeftOut)>>,
}

impl Answers {
    fn asked(&self) -> MutexGuard<'_, Vec<String>> {
        self.asked.lock().unwrap_or_else(PoisonError::into_inner)
    }
    fn left(&self) -> MutexGuard<'_, Vec<(String, LeftOut)>> {
        self.left.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[async_trait]
impl Failures for Answers {
    async fn failed(&self, item: &Location, error: Error) -> Result<Verdict, Error> {
        assert!(!matches!(error, Error::Cancelled));
        let count = self.asked().len();
        self.asked().push(item.path.to_string());
        if let Some(before) = &self.before {
            before(count);
        }
        Ok(self.verdicts.get(count).copied().unwrap_or(Verdict::Skip))
    }
    fn left_out(&self, item: &Location, why: LeftOut) -> Result<(), Error> {
        self.left().push((item.path.to_string(), why));
        Ok(())
    }
}

/// Copies or moves `/src` of `a` to `/dst` of the provider `to`.
fn bring(
    mounts: &Mounts,
    moving: bool,
    to: &'static str,
    overwrite: bool,
    failures: &Answers,
) -> Result<Vec<String>, Error> {
    let gate = PauseGate::open();
    let transfer = Transfer {
        mounts,
        opts: CopyOptions { overwrite },
        progress: ProgressSink::channel().0,
        cancel: CancelToken::new(),
        pause: &gate,
        failures,
    };
    let (from, to) = (loc("a", "/src"), loc(to, "/dst"));
    runtime::block_on(async {
        if moving {
            let moved = transfer.move_entry(&from, &to).await?;
            assert!(moved.ended.is_none());
            Ok(moved
                .parts
                .iter()
                .map(|(from, _)| from.path.to_string())
                .collect())
        } else {
            transfer.copy(&from, &to).await.map(|()| Vec::new())
        }
    })
}

/// One file and one folder that cannot be read, and a socket, do not keep
/// the rest from arriving; a move leaves exactly them behind, with the
/// folders they are in.
#[test]
fn what_fails_is_left_out_and_the_rest_arrives() {
    for moving in [false, true] {
        let (a, b) = (tree_with_files("a"), Memory::new("b"));
        a.put("/src/sub/socket", Node::Special);
        a.put("/src/closed", Node::Dir);
        a.put("/src/closed/x", Node::File(b"x".to_vec()));
        a.put("/src/whole", Node::Dir);
        a.put("/src/whole/y", Node::File(b"y".to_vec()));
        a.denied()
            .extend(["/src/a.txt".to_owned(), "/src/closed".to_owned()]);
        let mounts = Mounts::new();
        mounts.mount(a.clone());
        mounts.mount(b.clone());
        let failures = Answers::default();
        let moved = bring(&mounts, moving, "b", false, &failures).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(*failures.asked(), ["/src/closed", "/src/a.txt"]);
        assert_eq!(
            *failures.left(),
            [("/src/sub/socket".to_owned(), LeftOut::Special)]
        );
        assert_eq!(
            b.paths(),
            [
                "/dst",
                "/dst/sub",
                "/dst/sub/b.bin",
                "/dst/sub/empty",
                "/dst/whole",
                "/dst/whole/y"
            ]
        );
        if moving {
            assert_eq!(moved, ["/src/sub/empty", "/src/whole", "/src/sub/b.bin"]);
            assert_eq!(
                a.paths(),
                [
                    "/src",
                    "/src/a.txt",
                    "/src/closed",
                    "/src/closed/x",
                    "/src/sub",
                    "/src/sub/socket"
                ]
            );
        }
    }
}

/// A provider that removes only a part of a folder it is told to remove, as
/// an SSH host does: what has gone was moved, and what has not was not.
#[test]
fn what_a_removal_leaves_is_not_said_to_have_moved() {
    let (a, b) = (tree_with_files("a"), Memory::new("b"));
    a.kept().insert("/src/sub/b.bin".to_owned());
    let mounts = Mounts::new();
    mounts.mount(a.clone());
    mounts.mount(b.clone());
    let failures = Answers::default();
    let moved = bring(&mounts, true, "b", false, &failures).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(*failures.asked(), ["/src"]);
    assert_eq!(a.paths(), ["/src", "/src/sub", "/src/sub/b.bin"]);
    assert_eq!(moved, ["/src/sub/empty", "/src/a.txt"]);
}

/// Several copies are waited for at once: one that does not reach the disk
/// is asked about by itself and keeps its source, the others go.
#[test]
fn a_copy_that_is_not_on_the_disk_keeps_its_source() {
    let (a, b) = (tree_with_files("a"), Memory::new("b"));
    b.put("/gone", Node::Dir);
    // Which has a README.md and no folder of the other name.
    let disk = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    *b.disk.lock().unwrap_or_else(PoisonError::into_inner) = Some(disk);
    let mounts = Mounts::new();
    mounts.mount(a.clone());
    mounts.mount(b.clone());
    let (gate, failures) = (PauseGate::open(), Answers::default());
    let transfer = Transfer {
        mounts: &mounts,
        opts: CopyOptions::default(),
        progress: ProgressSink::channel().0,
        cancel: CancelToken::new(),
        pause: &gate,
        failures: &failures,
    };
    let reached = runtime::block_on(async {
        let mut arrived = Vec::new();
        for (from, to) in [("/src/sub", "/gone/sub"), ("/src/a.txt", "/README.md")] {
            let (from, to) = (loc("a", from), loc("b", to));
            assert!(matches!(transfer.rename_entry(&from, &to).await, Ok(false)));
            arrived.push(transfer.bring(&from, &to).await?);
        }
        let mut refs: Vec<_> = arrived.iter_mut().collect();
        let reached = transfer.reached_the_disk(&mut refs).await;
        let reached: Result<Vec<bool>, Error> = reached.into_iter().collect();
        let file = arrived.pop().unwrap_or_else(|| panic!("two were brought"));
        assert!(transfer.let_go(file).await.ended.is_none());
        reached
    });
    assert_eq!(
        reached.unwrap_or_else(|e| panic!("{e}")),
        [false, true],
        "the folder's copy is nowhere on the disk"
    );
    assert_eq!(*failures.asked(), ["/src/sub"]);
    assert_eq!(a.get("/src/a.txt"), None);
    assert!(a.get("/src/sub/b.bin").is_some());
}

/// A disk that could not write out what it had taken says so once, and has
/// forgotten it: what is tried again is copied again, not only waited for.
#[test]
fn what_a_disk_lost_is_copied_again() {
    let (a, b) = (tree_with_files("a"), Memory::new("b"));
    b.put("/new", Node::Dir);
    let disk = std::env::temp_dir().join(format!("rick-vfs-lost-{}", std::process::id()));
    *b.disk.lock().unwrap_or_else(PoisonError::into_inner) = Some(disk.clone());
    let mounts = Mounts::new();
    mounts.mount(a.clone());
    mounts.mount(b.clone());
    let (copy, there) = (b.clone(), disk.clone());
    let failures = Answers {
        // The folder it can be waited for in is there from now on.
        before: Some(Box::new(move |_| {
            copy.put("/new/src/sub/b.bin", Node::File(vec![0; 3_000_000]));
            std::fs::create_dir_all(there.join("new/src")).unwrap_or_else(|e| panic!("{e}"));
        })),
        verdicts: vec![Verdict::Retry],
        ..Answers::default()
    };
    let gate = PauseGate::open();
    let transfer = Transfer {
        mounts: &mounts,
        opts: CopyOptions::default(),
        progress: ProgressSink::channel().0,
        cancel: CancelToken::new(),
        pause: &gate,
        failures: &failures,
    };
    let moved = runtime::block_on(transfer.move_entry(&loc("a", "/src"), &loc("b", "/new/src")));
    let _ = std::fs::remove_dir_all(&disk);
    let moved = moved.unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(*failures.asked(), ["/src"]);
    assert_eq!(moved.parts.len(), 1);
    assert_eq!(a.get("/src"), None);
    assert_eq!(
        b.get("/new/src/sub/b.bin"),
        Some(Node::File(vec![7u8; 3_000_000]))
    );
}

/// A disk is held open from before the first file is written to it until the
/// source goes, since only then it tells of every error it has meanwhile,
/// whoever else was told before.
#[test]
fn a_disk_is_open_before_something_is_written_to_it() {
    let (a, b) = (tree_with_files("a"), Memory::new("b"));
    a.denied().insert("/src/a.txt".to_owned());
    let disk = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let told_there = platform::fs::open_disk(&disk).is_some();
    *b.disk.lock().unwrap_or_else(PoisonError::into_inner) = Some(disk);
    let mounts = Arc::new(Mounts::new());
    mounts.mount(a.clone());
    mounts.mount(b.clone());
    let open = |mounts: &Mounts| {
        let disks = mounts.disks.lock();
        let disks = disks.unwrap_or_else(PoisonError::into_inner);
        disks.values().map(std::sync::Weak::strong_count).sum()
    };
    let (seen, table) = (Arc::new(AtomicUsize::new(0)), Arc::clone(&mounts));
    let saw = Arc::clone(&seen);
    let failures = Answers {
        // About the first file, when no other is there yet.
        before: Some(Box::new(move |_| {
            saw.fetch_add(open(&table), Ordering::Relaxed);
        })),
        ..Answers::default()
    };
    let result = bring(&mounts, false, "b", false, &failures);
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(seen.load(Ordering::Relaxed), 0, "a copy waits for nothing");
    let gate = PauseGate::open();
    let transfer = Transfer {
        mounts: &mounts,
        opts: CopyOptions::default(),
        progress: ProgressSink::channel().0,
        cancel: CancelToken::new(),
        pause: &gate,
        failures: &failures,
    };
    let (from, to) = (loc("a", "/src"), loc("b", "/again"));
    let first = runtime::block_on(transfer.bring(&from, &to));
    assert_eq!(seen.load(Ordering::Relaxed), usize::from(told_there));
    let second = runtime::block_on(transfer.bring(&from, &loc("b", "/third")));
    assert!(first.is_ok() && second.is_ok());
    // The second has the same one.
    assert_eq!(open(&mounts), 2 * usize::from(told_there));
    drop((first, second));
    assert_eq!(open(&mounts), 0);
}

/// The disk says to one of two who wait that it lost something: what the
/// other waits for may be lost as well.
#[cfg(unix)]
#[test]
fn what_a_disk_lost_may_be_what_others_wait_for() {
    let (a, b) = (tree_with_files("a"), Memory::new("b"));
    // Nothing can be waited for in what is a file on the disk.
    b.put("/README.md", Node::Dir);
    b.put("/README.md/in", Node::Dir);
    let disk = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    *b.disk.lock().unwrap_or_else(PoisonError::into_inner) = Some(disk);
    let mounts = Mounts::new();
    mounts.mount(a.clone());
    mounts.mount(b.clone());
    let (gate, failures) = (PauseGate::open(), Answers::default());
    let transfer = Transfer {
        mounts: &mounts,
        opts: CopyOptions::default(),
        progress: ProgressSink::channel().0,
        cancel: CancelToken::new(),
        pause: &gate,
        failures: &failures,
    };
    let reached = runtime::block_on(async {
        let (from, to) = (loc("a", "/src/a.txt"), loc("b", "/first"));
        let mut first = transfer.bring(&from, &to).await?;
        let (from, to) = (loc("a", "/src/sub"), loc("b", "/README.md/in/sub"));
        let mut other = transfer.bring(&from, &to).await?;
        let mut reached = transfer.reached_the_disk(&mut [&mut other]).await;
        reached.extend(transfer.reached_the_disk(&mut [&mut first]).await);
        reached.into_iter().collect::<Result<Vec<bool>, Error>>()
    });
    assert_eq!(reached.unwrap_or_else(|e| panic!("{e}")), [false, false]);
    assert_eq!(*failures.asked(), ["/src/sub", "/src/a.txt"]);
}

/// What came into the source, or changed in it, while it was copied stays.
#[test]
fn a_move_leaves_what_came_meanwhile() {
    let (a, b) = (tree_with_files("a"), Memory::new("b"));
    a.denied().insert("/src/a.txt".to_owned());
    let mounts = Mounts::new();
    mounts.mount(a.clone());
    mounts.mount(b.clone());
    let source = a.clone();
    let failures = Answers {
        // While the job waits for the answer.
        before: Some(Box::new(move |_| {
            source.denied().clear();
            source.put("/src/sub/empty/new", Node::File(b"new".to_vec()));
            source.put("/src/sub/b.bin", Node::File(b"changed".to_vec()));
        })),
        verdicts: vec![Verdict::Retry],
        ..Answers::default()
    };
    let moved = bring(&mounts, true, "b", false, &failures).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(moved, ["/src/a.txt"]);
    assert_eq!(
        a.paths(),
        [
            "/src",
            "/src/sub",
            "/src/sub/b.bin",
            "/src/sub/empty",
            "/src/sub/empty/new"
        ]
    );
    let left: Vec<String> = failures
        .left()
        .iter()
        .map(|(path, _)| path.clone())
        .collect();
    assert_eq!(left, ["/src/sub/empty/new", "/src/sub/b.bin"]);
}

/// While the removal of a source is asked about, somebody works on: what is
/// saved in the old place then, and what loses its copy, stays there, of the
/// item that was asked about and of those after it, tried again or not.
#[test]
fn what_changes_while_a_removal_is_asked_about_stays() {
    let disk = std::env::temp_dir().join("rick-nothing-is-here");
    for (on_disk, verdict) in [
        (true, Verdict::Retry),
        (true, Verdict::Skip),
        (false, Verdict::Retry),
    ] {
        let (a, b) = (tree_with_files("a"), Memory::new("b"));
        a.put("/src/sub/c", Node::File(b"c".to_vec()));
        a.put("/src/sub/d", Node::File(b"d".to_vec()));
        if on_disk {
            *a.disk.lock().unwrap_or_else(PoisonError::into_inner) = Some(disk.clone());
        }
        let mounts = Mounts::new();
        mounts.mount(a.clone());
        mounts.mount(b.clone());
        let (source, target) = (a.clone(), b.clone());
        let failures = Answers {
            before: Some(Box::new(move |_| {
                source.denied().clear();
                source.put("/src/sub/b.bin", Node::File(b"saved".to_vec()));
                source.put("/src/sub/c", Node::File(b"saved".to_vec()));
                lock(&target.tree).remove(&b"/dst/sub/d"[..]);
            })),
            verdicts: vec![verdict],
            ..Answers::default()
        };
        let gate = PauseGate::open();
        let transfer = Transfer {
            mounts: &mounts,
            opts: CopyOptions::default(),
            progress: ProgressSink::channel().0,
            cancel: CancelToken::new(),
            pause: &gate,
            failures: &failures,
        };
        let moved = runtime::block_on(async {
            let arrived = transfer.bring(&loc("a", "/src"), &loc("b", "/dst")).await;
            // Files go one by one on a disk; another provider removes the
            // whole of what it can list.
            let stuck = if on_disk { "/src/sub/b.bin" } else { "/src" };
            a.denied().insert(stuck.to_owned());
            transfer
                .let_go(arrived.unwrap_or_else(|e| panic!("{e}")))
                .await
        });
        assert!(moved.ended.is_none());
        assert_eq!(failures.asked().len(), 1, "{on_disk} {verdict:?}");
        let saved = Some(Node::File(b"saved".to_vec()));
        assert_eq!(a.get("/src/sub/b.bin"), saved, "{on_disk} {verdict:?}");
        assert_eq!(a.get("/src/sub/c"), saved, "{on_disk} {verdict:?}");
        assert!(a.get("/src/sub/d").is_some(), "{on_disk} {verdict:?}");
        assert_eq!(a.get("/src/a.txt"), None, "{on_disk} {verdict:?}");
    }
}

/// A second try that works leaves nothing out.
#[test]
fn an_item_can_be_tried_again() {
    let (a, b) = (tree_with_files("a"), Memory::new("b"));
    a.denied().insert("/src/a.txt".to_owned());
    let mounts = Mounts::new();
    mounts.mount(a.clone());
    mounts.mount(b.clone());
    let freed = a.clone();
    let failures = Answers {
        before: Some(Box::new(move |count| {
            if count == 1 {
                freed.denied().clear();
            }
        })),
        verdicts: vec![Verdict::Retry; 2],
        ..Answers::default()
    };
    let moved = bring(&mounts, true, "b", false, &failures).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(*failures.asked(), ["/src/a.txt"; 2]);
    assert_eq!(moved, ["/src"]);
    assert_eq!(b.get("/dst/a.txt"), Some(Node::File(b"alpha".to_vec())));
    assert_eq!(a.paths(), [] as [&str; 0]);
}

/// A folder takes the place of a file only when it is complete; until then,
/// and when it never is, the file is there and nothing else.
#[test]
fn a_folder_replaces_a_file_only_when_it_is_complete() {
    for (from_b, moving) in [(false, false), (false, true), (true, false), (true, true)] {
        let (a, b) = (tree_with_files("a"), Memory::new("b"));
        let (dst, id) = if from_b { (&b, "b") } else { (&a, "a") };
        dst.put("/dst", Node::File(b"old".to_vec()));
        a.denied().insert("/src/a.txt".to_owned());
        let mounts = Mounts::new();
        mounts.mount(a.clone());
        mounts.mount(b.clone());
        if from_b || !moving {
            let source = a.paths();
            let result = runtime::block_on(copy(
                &mounts,
                &loc("a", "/src"),
                &loc(id, "/dst"),
                CopyOptions { overwrite: true },
                ProgressSink::channel().0,
                CancelToken::new(),
                &PauseGate::open(),
            ));
            assert!(matches!(result, Err(Error::PermissionDenied)), "{result:?}");
            assert_eq!(dst.get("/dst"), Some(Node::File(b"old".to_vec())));
            assert_eq!(a.paths(), source);
            if from_b {
                assert_eq!(b.paths(), ["/dst"]);
            }
        }
        a.denied().clear();
        bring(&mounts, moving, id, true, &Answers::default()).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(dst.get("/dst/a.txt"), Some(Node::File(b"alpha".to_vec())));
        assert!(!dst.paths().iter().any(|path| path.contains(".rick-")));
        assert_eq!(a.get("/src").is_none(), moving);
    }
}

/// What is to be replaced gets its name back when the provider says that it
/// could not be put aside, though it was.
#[test]
fn what_was_put_aside_comes_back() {
    let (a, b) = (tree_with_files("a"), Memory::new("b"));
    b.put("/dst", Node::File(b"old".to_vec()));
    let mut unsure = b.unsure.lock().unwrap_or_else(PoisonError::into_inner);
    unsure.insert("/dst".to_owned());
    drop(unsure);
    let mounts = Mounts::new();
    mounts.mount(a.clone());
    mounts.mount(b.clone());
    let failures = Answers::default();
    let result = bring(&mounts, true, "b", true, &failures);
    assert!(matches!(result, Err(Error::Io(_))), "{result:?}");
    assert_eq!(b.paths(), ["/dst"]);
    assert_eq!(b.get("/dst"), Some(Node::File(b"old".to_vec())));
    assert!(a.get("/src/sub/b.bin").is_some());
    assert_eq!(*failures.left(), []);
}

/// In a merge a file does not remove the folder that has its name, nor a
/// folder the file; it is left out, and a move leaves it.
#[test]
fn a_merge_leaves_out_what_is_of_another_kind() {
    let (a, b) = (tree_with_files("a"), Memory::new("b"));
    b.put("/dst", Node::Dir);
    b.put("/dst/a.txt", Node::Dir);
    b.put("/dst/a.txt/kept", Node::File(b"kept".to_vec()));
    b.put("/dst/sub", Node::File(b"kept".to_vec()));
    a.put("/src/c.txt", Node::File(b"c".to_vec()));
    let mounts = Mounts::new();
    mounts.mount(a.clone());
    mounts.mount(b.clone());
    let failures = Answers::default();
    let moved = bring(&mounts, true, "b", true, &failures).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        *failures.left(),
        [
            ("/src/sub".to_owned(), LeftOut::Mismatch),
            ("/src/a.txt".to_owned(), LeftOut::Mismatch)
        ]
    );
    assert_eq!(moved, ["/src/c.txt"]);
    assert!(a.get("/src/sub/b.bin").is_some() && a.get("/src/a.txt").is_some());
    assert_eq!(b.get("/dst/sub"), Some(Node::File(b"kept".to_vec())));
    assert!(b.get("/dst/a.txt/kept").is_some());
}

#[test]
fn relocate_swaps_the_prefix() {
    use super::transfer::relocate;
    assert_eq!(
        relocate(&"/src/x/y".into(), &"/src".into(), &"/dst".into()).to_string(),
        "/dst/x/y"
    );
    assert_eq!(
        relocate(&"/src".into(), &"/src".into(), &"/dst".into()).to_string(),
        "/dst"
    );
    assert_eq!(
        relocate(&"/elsewhere/z".into(), &"/src".into(), &"/dst".into()).to_string(),
        "/dst/z"
    );
    for (path, from, to, expected) in [
        // A server does not know a backslash as a separator.
        (r"C:\src\x\y", r"C:\src", "/dst", "/dst/x/y"),
        (r"C:\src\x\y", r"C:\src", r"D:\dst", r"D:\dst\x\y"),
        ("/src/x/y", "/src", r"D:\dst", r"D:\dst\x\y"),
        // Where a slash separates, a backslash belongs to the name.
        (r"/src/x/y\z", "/src", "/dst", r"/dst/x/y\z"),
        (r"/src/\x", "/src", "/dst", r"/dst/\x"),
    ] {
        assert_eq!(
            relocate(&path.into(), &from.into(), &to.into()).to_string(),
            expected
        );
    }
}
