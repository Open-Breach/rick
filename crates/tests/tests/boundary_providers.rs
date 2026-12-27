//! What a provider behind the C interface changes (issue 393): files
//! written, renamed, linked and watched through a loaded library, the way
//! Rick asks for them.

use std::sync::Arc;
use std::time::Duration;

use ext::{
    CopyOptions, FsChange, LinkKind, ListOptions, ProgressSink, Provider, RemoveMode, TransferMode,
    WriteOptions,
};
use futures::StreamExt as _;
use platform::Fake;
use plugin_probe::drawer::{Drawer, PROVIDER};
use runtime::PauseGate;
use tests::local;
use tokio::io::AsyncWriteExt as _;
use types::{CancelToken, Entry, Error, Location, Progress};
use vfs::Mounts;
use vfs_local::LocalProvider;

use crate::boundary::{host, registry};

fn lies_at(path: &str) -> Location {
    Location::new(PROVIDER, path)
}

/// The drawer of the probe, as the host has it.
fn drawer(host: &plugins_native::Host) -> Arc<dyn Provider> {
    let registry = registry(host, "probe");
    let there = registry.providers().iter().find(|p| p.id() == PROVIDER);
    Arc::clone(there.unwrap_or_else(|| panic!("no drawer")))
}

fn ok<T>(result: Result<T, Error>) -> T {
    result.unwrap_or_else(|e| panic!("{e}"))
}

async fn write(provider: &dyn Provider, path: &str, bytes: &[u8]) -> Result<(), Error> {
    let opts = WriteOptions::default();
    let mut writer = provider.open_write(&lies_at(path), opts).await?;
    writer.write_all(bytes).await.map_err(Error::from_io)?;
    writer.shutdown().await.map_err(Error::from_io)
}

async fn listed(provider: &dyn Provider) -> Vec<Entry> {
    let opts = ListOptions::default();
    let batches = provider.list(&lies_at("/"), opts, CancelToken::new());
    batches
        .flat_map(|b| futures::stream::iter(ok(b)))
        .collect()
        .await
}

/// Everything that changes something, and what is said to it.
async fn in_turn(provider: &dyn Provider) -> Vec<String> {
    let mut said = Vec::new();
    let mut say = |what: &str, result: Result<String, Error>| {
        // The kind counts and not only the words.
        let result = match result {
            Err(Error::Io(error)) => format!("{:?}: {error}", error.kind()),
            Err(error) => error.to_string(),
            Ok(done) => done,
        };
        said.push(format!("{what}: {result}"));
    };
    let entry = |entry: Entry| format!("{entry:?}");
    let done = |()| "done".to_owned();
    let (a, b, dir) = (lies_at("/a"), lies_at("/b"), lies_at("/dir"));
    let sink = || ProgressSink::channel().0;
    let cancel = CancelToken::new;

    say(
        "capabilities",
        Ok(format!("{:?}", provider.capabilities(&a))),
    );
    let long = lies_at("/a name that is too long for it");
    for at in [&a, &long] {
        say("name", Ok(format!("{:?}", provider.name_problem(at))));
    }
    say("write", write(provider, "/a", b"bytes").await.map(done));
    say("again", write(provider, "/a", b"other").await.map(done));
    say("late", write(provider, "/late", b"x").await.map(done));
    say("folder", provider.create_dir(&dir).await.map(entry));
    say("again", provider.create_dir(&dir).await.map(entry));
    say("rename", provider.rename(&a, &b).await.map(entry));
    say("missing", provider.rename(&a, &b).await.map(entry));
    let kinds = [
        LinkKind::Symbolic,
        LinkKind::Hard,
        LinkKind::Junction,
        LinkKind::Shortcut,
    ];
    for kind in kinds {
        let link = provider.link(&b, &lies_at("/link"), kind).await;
        say("link", link.map(entry));
    }
    let link = lies_at("/link");
    for overwrite in [false, true] {
        let opts = CopyOptions { overwrite };
        let copied = provider.copy(&b, &link, opts, sink(), cancel());
        say("copy", copied.await.map(done));
    }
    for mode in [TransferMode::Copy, TransferMode::Move] {
        let items = [b.clone(), link.clone()];
        let there = provider.transfer(&items, &dir, mode, sink(), cancel());
        say("transfer", there.await.map(done));
    }
    let link = lies_at("/dir/link");
    for mode in [RemoveMode::Trash, RemoveMode::Permanent] {
        let gone = provider.remove(&link, mode);
        say("remove", gone.await.map(done));
    }
    say("left", Ok(format!("{:?}", listed(provider).await)));
    let still = provider.watch(&dir).map(|_| "watched".to_owned());
    say("watch", still);
    said
}

#[test]
fn a_provider_of_a_plugin_changes_what_it_changes_without_the_interface() {
    let (_dir, host) = host();
    let there = drawer(&host);
    runtime::block_on(async {
        let here = in_turn(&Drawer::default()).await;
        assert_eq!(in_turn(&*there).await, here);
        // Not all of them the same for being refused.
        assert!(
            here.iter()
                .any(|said| said.starts_with("again: AlreadyExists"))
        );
        assert!(here.contains(&"transfer: done".to_owned()));
    });
}

#[test]
fn rick_copies_into_a_plugin_and_out_of_it() {
    let (_dir, host) = host();
    let there = drawer(&host);
    let mounts = Mounts::new();
    mounts.mount(Arc::clone(&there));
    let fake = Fake::new().unwrap_or_else(|e| panic!("{e}"));
    mounts.mount(Arc::new(LocalProvider::new(Arc::new(fake))));
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let bytes: Vec<u8> = (0..5_000_000_u32).map(|n| (n % 253) as u8).collect();
    let (from, back) = (dir.path().join("a"), dir.path().join("b"));
    std::fs::write(&from, &bytes).unwrap_or_else(|e| panic!("{e}"));

    let copy = async |from: &Location, to: &Location| {
        let (progress, told) = ProgressSink::channel();
        let opts = CopyOptions::default();
        let (cancel, pause) = (CancelToken::new(), PauseGate::open());
        vfs::copy(&mounts, from, to, opts, progress, cancel, &pause).await?;
        let last = told.borrow().clone();
        Ok::<_, Error>(last)
    };
    runtime::block_on(async {
        let all = |bytes| Progress::Bytes {
            done: bytes,
            total: Some(bytes),
        };
        let at = lies_at("/a");
        assert_eq!(ok(copy(&local(&from), &at).await), all(5_000_000));
        assert_eq!(ok(there.stat(&at).await).size, Some(5_000_000));
        // Within the plugin, with what it says of itself, and out again.
        let within = lies_at("/b");
        assert_eq!(ok(copy(&at, &within).await), all(5_000_000));
        ok(copy(&within, &local(&back)).await);
        let read = std::fs::read(&back).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(read, bytes);

        // Nothing is left of what could not be finished.
        let before = listed(&*there).await;
        let late = copy(&local(&from), &lies_at("/late")).await;
        match late {
            Err(Error::Io(error)) => assert_eq!(error.kind(), std::io::ErrorKind::StorageFull),
            other => panic!("{other:?}"),
        }
        assert_eq!(listed(&*there).await, before);
    });
}

#[test]
fn a_copy_of_a_plugin_is_cancelled_and_a_folder_of_one_is_watched() {
    let (_dir, host) = host();
    let there = drawer(&host);
    runtime::block_on(async {
        let mut changes = ok(there.watch(&lies_at("/")));
        ok(write(&*there, "/a", b"x").await);
        let new = ok(there.stat(&lies_at("/a")).await);
        assert_eq!(changes.next().await, Some(FsChange::Created(new)));
        ok(there.remove(&lies_at("/a"), RemoveMode::Permanent).await);
        assert!(matches!(changes.next().await, Some(FsChange::Removed(_))));

        let (progress, mut told) = ProgressSink::channel();
        let cancel = CancelToken::new();
        let (from, to) = (lies_at("/endless"), lies_at("/b"));
        let opts = CopyOptions::default();
        let copied = there.copy(&from, &to, opts, progress, cancel.clone());
        let stop = async {
            let told = told.changed().await;
            told.unwrap_or_else(|e| panic!("{e}"));
            cancel.cancel();
        };
        let limit = Duration::from_secs(10);
        let both = tokio::time::timeout(limit, async { tokio::join!(copied, stop) });
        let (copied, ()) = both.await.unwrap_or_else(|e| panic!("{e}"));
        assert!(matches!(copied, Err(Error::Cancelled)), "{copied:?}");
        assert!(
            there.stat(&lies_at("/cleaned")).await.is_ok(),
            "it cleaned up"
        );
    });
}
