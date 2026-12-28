//! The SSH plugin as it ships, behind the C interface (issue 393), against
//! the SSH server in the test process: what a host is asked for, how Rick
//! logs in and the console, each compared with the plugin linked in or run
//! with both. The acceptance tests in `ssh.rs` run through the application.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use ext::{
    ActionOutcome, Capabilities, Connection, Connector, Console, CopyOptions, JobRunner, LinkKind,
    ListOptions, ProgressSink, Prompts, Provider, Registry, RemoveMode, SettingsStore,
    TransferMode, Value, View, WriteOptions,
};
use ext_ssh::fake_sshd::{self, FakeSshd, Options};
use ext_ssh::known_hosts::{self, Verdict};
use ext_ssh::{PROVIDER_ID, location};
use futures::StreamExt as _;
use platform::{ConfigDir as _, Fake, Secrets as _};
use tests::bench::{note, runs};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use types::{Answer, CancelToken, Entry, Error, ExtId, Location, Question, QuestionKind};

use crate::boundary::{User, action, ctx};
use crate::ssh::{Plugin, linked_in, shipped, shipped_with, unix_shell_or_skip};

/// How long something may take that takes no time.
const SOON: Duration = Duration::from_secs(30);

fn ok<T>(result: Result<T, Error>) -> T {
    result.unwrap_or_else(|e| panic!("{e}"))
}

fn io<T>(result: std::io::Result<T>) -> T {
    result.unwrap_or_else(|e| panic!("{e}"))
}

fn lock<T>(of: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    of.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A Rick with the plugin: its desktop, what it registered and what it
/// asked.
struct World {
    fake: Arc<Fake>,
    registry: Registry,
    asked: Arc<Mutex<Vec<Question>>>,
}

impl World {
    /// Whose user answers every question with `answers`.
    fn new(plugin: Plugin, answers: impl Fn(&Question) -> Answer + Send + Sync + 'static) -> Self {
        let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
        io(std::fs::create_dir_all(fake.home_dir().join(".ssh")));
        let prompts = Prompts::new();
        let asked: Arc<Mutex<Vec<Question>>> = Arc::default();
        let notes = Arc::clone(&asked);
        prompts.answer_with(move |question| {
            lock(&notes).push(question.clone());
            answers(question)
        });
        let plugin = plugin(&fake, &prompts);
        let mut registry =
            Registry::with_host(platform::lend(fake.clone())).with_prompts(Arc::clone(&prompts));
        registry.load(&*plugin).unwrap_or_else(|e| panic!("{e}"));
        Self {
            fake,
            registry,
            asked,
        }
    }

    fn provider(&self) -> &dyn Provider {
        &*self.registry.providers()[0]
    }

    fn connector(&self) -> &dyn Connector {
        &*self.registry.connectors()[0]
    }

    fn remember(&self, alias: &str, field: &str, secret: &str) {
        let key = ext::secret_key(PROVIDER_ID, alias, field);
        ok(self.fake.store_secret(&key, secret));
    }

    fn known_hosts(&self) -> std::path::PathBuf {
        self.fake.home_dir().join(".ssh").join("known_hosts")
    }

    /// The titles of the questions since the last look.
    fn asked(&self) -> Vec<String> {
        let asked = std::mem::take(&mut *lock(&self.asked));
        asked.into_iter().map(|question| question.title).collect()
    }

    async fn names(&self, at: &Location) -> Result<Vec<String>, Error> {
        let mut names: Vec<_> = listed(self.provider(), at, true).await?;
        names.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(names.into_iter().map(|entry| entry.name).collect())
    }
}

async fn listed(provider: &dyn Provider, at: &Location, hidden: bool) -> Result<Vec<Entry>, Error> {
    let opts = ListOptions {
        hidden,
        ..ListOptions::default()
    };
    let mut batches = provider.list(at, opts, CancelToken::new());
    let mut entries = Vec::new();
    while let Some(batch) = batches.next().await {
        entries.extend(batch?);
    }
    Ok(entries)
}

/// A Rick host of `alias` on the loopback `port`, with `fields` on top.
fn host(alias: &str, port: u16, fields: &[(&str, &str)]) -> Connection {
    let port = port.to_string();
    let own = [("host", "127.0.0.1"), ("port", &port), ("user", "rick")];
    let all = own.iter().chain(fields);
    Connection {
        name: alias.into(),
        settings: all
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect::<BTreeMap<_, _>>(),
    }
}

fn at(alias: &str, path: impl AsRef<Path>) -> Location {
    location(alias, path.as_ref().to_string_lossy().as_bytes())
}

async fn server(home: &Path, seed: u8) -> FakeSshd {
    let options = Options {
        home: home.to_owned(),
        ..Options::default()
    };
    io(FakeSshd::start(options, seed).await)
}

/// Trusts and saves every new host; types no secret.
fn trusts(question: &Question) -> Answer {
    match question.title.as_str() {
        "Unknown host key" => Answer::Choice(0),
        _ => Answer::Cancelled,
    }
}

async fn put(
    provider: &dyn Provider,
    to: &Location,
    overwrite: bool,
    bytes: &[u8],
) -> Result<(), Error> {
    let opts = WriteOptions { overwrite };
    let mut writer = provider.open_write(to, opts).await?;
    writer.write_all(bytes).await.map_err(Error::from_io)?;
    writer.shutdown().await.map_err(Error::from_io)
}

async fn get(provider: &dyn Provider, from: &Location, offset: u64) -> Result<Vec<u8>, Error> {
    let mut reader = provider.open_read_at(from, offset).await?;
    let mut bytes = Vec::new();
    let read = reader.read_to_end(&mut bytes).await;
    read.map_err(Error::Io)?;
    Ok(bytes)
}

/// Whether an upload that was not finished left something in `dir`.
fn half_made(dir: &Path) -> bool {
    let names = io(std::fs::read_dir(dir)).filter_map(Result::ok);
    names
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .any(|name| name.starts_with(".rick-upload"))
}

/// Waits until `done`.
async fn until(what: &str, mut done: impl FnMut() -> bool) {
    let started = Instant::now();
    while !done() {
        assert!(started.elapsed() < SOON, "not yet: {what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// Everything a host is asked for, one after the other, and what is said
/// to it. What names the folder of the test is left out of it.
#[allow(clippy::too_many_lines)] // one list
async fn in_turn(plugin: Plugin) -> Vec<String> {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let home = home.path();
    io(std::fs::write(home.join("plain.txt"), b"hello"));
    io(std::fs::write(home.join("new\nline it's.txt"), b"lined"));
    io(std::fs::write(home.join(".hidden"), b"shh"));
    io(std::fs::create_dir(home.join("folder")));
    let world = World::new(plugin, trusts);
    let provider = world.provider();
    for alias in ["box", "other"] {
        world.remember(alias, "password", "rickpass");
    }
    let config = world.fake.home_dir().join(".ssh").join("config");
    io(std::fs::write(
        config,
        "Host nas\n  HostName 192.0.2.1\nHost *.example.com\n  User ops\n",
    ));
    let sshd = server(home, 31).await;
    let gone = "/no/such/folder/a";
    world.connector().update(vec![
        host("box", sshd.port, &[("preview_size_cap_mib", "2")]),
        host("other", sshd.port, &[("preview_always", "true")]),
    ]);

    let mut said = Vec::new();
    let mask = home.to_string_lossy().into_owned();
    let mut say = |what: &str, result: Result<String, Error>| {
        // The kind counts and not only the words.
        let result = match result {
            Err(Error::Io(error)) => format!("{:?}: {error}", error.kind()),
            Err(error) => {
                format!("{error:?}").chars().take(12).collect::<String>() + &format!(" {error}")
            }
            Ok(done) => done,
        };
        said.push(format!("{what}: {result}").replace(&mask, "~"));
    };
    let entry = |entry: Entry| {
        let when = entry.modified.is_some();
        let Entry {
            name,
            path,
            kind,
            size,
            attrs,
            ..
        } = entry;
        // The size of a link is that of the path of the test's folder.
        let size = size.filter(|_| kind == types::EntryKind::File);
        format!("{name:?} {path} {kind:?} {size:?} {attrs:?} {when}")
    };
    let entries = |mut all: Vec<Entry>| {
        all.sort_by(|a, b| a.path.as_bytes().cmp(b.path.as_bytes()));
        all.into_iter().map(entry).collect::<Vec<_>>().join("; ")
    };
    let done = |()| "done".to_owned();
    let sink = || ProgressSink::channel().0;
    let cancel = CancelToken::new;
    let root = Location::new(PROVIDER_ID, "/");
    let (top, plain) = (at("box", ""), at("box", home.join("plain.txt")));
    let (folder, new) = (at("box", home.join("folder")), at("box", home.join("new")));

    // The hosts, whose files nobody has read yet.
    say("hosts", listed(provider, &root, false).await.map(entries));
    say("root", provider.stat(&root).await.map(entry));
    say("nas", provider.stat(&at("nas", "")).await.map(entry));
    say(
        "nobody",
        provider.stat(&at("nobody", "/x")).await.map(entry),
    );
    for at in [&root, &plain] {
        say("can", Ok(format!("{:?}", provider.capabilities(at))));
        for capability in [Capabilities::SEARCH_SUBTREE, Capabilities::CREATE_DIR] {
            let reason = provider.unavailable_reason(at, capability);
            say("cannot", Ok(format!("{reason:?}")));
        }
        say("name", Ok(format!("{:?}", provider.name_problem(at))));
        say("path", Ok(format!("{:?}", provider.local_path(at))));
        let watched = provider.watch(at).map(|_| "watched".to_owned());
        say("watch", watched);
    }
    for at in [&plain, &at("other", "/x"), &at("nas", "/x"), &root] {
        let source = provider.source_properties(at);
        say(
            "source",
            Ok(format!(
                "{:?} {}",
                source.preview_cap, source.preview_always
            )),
        );
    }

    // Looking and reading.
    for hidden in [false, true] {
        say("list", listed(provider, &top, hidden).await.map(entries));
    }
    say(
        "list",
        listed(provider, &at("box", gone), true).await.map(entries),
    );
    say("stat", provider.stat(&plain).await.map(entry));
    say("stat", provider.stat(&at("box", gone)).await.map(entry));
    for offset in [0, 3, 5, 99] {
        let bytes = get(provider, &plain, offset).await;
        say("read", bytes.map(|bytes| format!("{bytes:?}")));
    }
    let odd = at("box", home.join("new\nline it's.txt"));
    say(
        "read",
        get(provider, &odd, 0).await.map(|b| format!("{b:?}")),
    );
    for at in [&at("box", gone), &folder] {
        say("read", get(provider, at, 0).await.map(|b| format!("{b:?}")));
    }

    // Writing.
    let large = vec![b'x'; 3_000_000];
    say("write", put(provider, &new, false, &large).await.map(done));
    say(
        "whole",
        Ok((get(provider, &new, 0).await.ok() == Some(large)).to_string()),
    );
    say("again", put(provider, &new, false, b"y").await.map(done));
    say("over", put(provider, &new, true, b"").await.map(done));
    say("empty", provider.stat(&new).await.map(entry));
    say("folder", put(provider, &folder, true, b"y").await.map(done));
    say(
        "nowhere",
        put(provider, &at("box", gone), false, b"y").await.map(done),
    );

    // Folders, names and links.
    let sub = at("box", home.join("folder/sub dir"));
    say("mkdir", provider.create_dir(&sub).await.map(entry));
    say("again", provider.create_dir(&sub).await.map(entry));
    let renamed = at("box", home.join("folder/renamed"));
    say("rename", provider.rename(&new, &renamed).await.map(entry));
    say("missing", provider.rename(&new, &renamed).await.map(entry));
    say("taken", provider.rename(&plain, &renamed).await.map(entry));
    let away = at("other", home.join("away"));
    say("away", provider.rename(&plain, &away).await.map(entry));
    let link = at("box", home.join("folder/link"));
    for kind in [LinkKind::Symbolic, LinkKind::Hard, LinkKind::Junction] {
        say("link", provider.link(&plain, &link, kind).await.map(entry));
    }

    // Copies and moves on the host, and between two.
    for overwrite in [false, true] {
        let opts = CopyOptions { overwrite };
        let copied = provider.copy(&plain, &renamed, opts, sink(), cancel());
        say("copy", copied.await.map(done));
    }
    let opts = CopyOptions::default();
    let copied = provider.copy(&plain, &away, opts, sink(), cancel());
    say("across", copied.await.map(done));
    let items = [plain.clone(), renamed.clone()];
    for mode in [TransferMode::Copy, TransferMode::Move] {
        let there = provider.transfer(&items, &sub, mode, sink(), cancel());
        say("transfer", there.await.map(done));
    }
    let there = provider.transfer(&items[..1], &away, TransferMode::Move, sink(), cancel());
    say("away", there.await.map(done));
    let stopped = cancel();
    stopped.cancel();
    let there = provider.transfer(&items, &sub, TransferMode::Move, sink(), stopped);
    say("cancelled", there.await.map(done));

    // Removing.
    for mode in [
        RemoveMode::Trash,
        RemoveMode::Permanent,
        RemoveMode::Permanent,
    ] {
        say("remove", provider.remove(&link, mode).await.map(done));
    }
    let whole = Location::new(PROVIDER_ID, "/box//");
    say("left", listed(provider, &sub, true).await.map(entries));
    say("left", listed(provider, &folder, true).await.map(entries));
    say("home", listed(provider, &whole, true).await.map(entries));
    say("asked", Ok(format!("{:?}", world.asked())));
    said
}

#[test]
fn a_host_is_browsed_and_changed_as_without_the_interface() {
    if !unix_shell_or_skip() {
        return;
    }
    runtime::block_on(async {
        let here = in_turn(linked_in).await;
        assert_eq!(in_turn(shipped).await, here);
        // Not all of them the same for being refused.
        for expected in [
            "whole: true",
            "transfer: done",
            "across: done",
            "remove: done",
        ] {
            assert!(here.contains(&expected.to_owned()), "{expected}: {here:#?}");
        }
    });
}

/// A name that is no text goes there and back as it is.
#[test]
fn a_name_of_a_host_that_is_no_text_is_read_and_written() {
    if !unix_shell_or_skip() {
        return;
    }
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    // `printf` of the host makes it: the file systems of macOS refuse one.
    let make = std::process::Command::new("sh")
        .args(["-c", "printf raw > \"$(printf 'not\\377utf8')\""])
        .current_dir(home.path())
        .status();
    if !make.is_ok_and(|status| status.success()) {
        eprintln!("no name that is no text on this file system");
        return;
    }
    let world = World::new(shipped, trusts);
    world.remember("box", "password", "rickpass");
    runtime::block_on(async {
        let sshd = server(home.path(), 32).await;
        world.connector().update(vec![host("box", sshd.port, &[])]);
        let there = ok(listed(world.provider(), &at("box", ""), false).await);
        assert_eq!(there.len(), 1);
        assert!(there[0].path.as_bytes().ends_with(b"/not\xffutf8"));
        let raw = Location::new(PROVIDER_ID, there[0].path.clone());
        assert_eq!(ok(get(world.provider(), &raw, 0).await), b"raw");
        ok(world.provider().remove(&raw, RemoveMode::Permanent).await);
        assert_eq!(io(std::fs::read_dir(home.path())).count(), 0);
    });
}

/// The questions about a host's key, with what each answer leads to.
#[test]
fn the_shipped_plugin_trusts_no_host_key_silently() {
    if !unix_shell_or_skip() {
        return;
    }
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    runtime::block_on(async {
        let sshd = server(home.path(), 33).await;
        let on_file = |world: &World, key| {
            let file = world.known_hosts();
            io(known_hosts::check(&file, "127.0.0.1", sshd.port, key))
        };
        // Answers the questions with these titles, and dismisses the rest.
        let world = |answers: &'static [(&'static str, usize)]| {
            let world = World::new(shipped, move |question| {
                let known = answers.iter().find(|(title, _)| *title == question.title);
                known.map_or(Answer::Cancelled, |(_, choice)| Answer::Choice(*choice))
            });
            world.remember("box", "password", "rickpass");
            world.connector().update(vec![host("box", sshd.port, &[])]);
            world
        };
        let connect = async |world: &World| {
            let opened = world.connector().connect("box").await;
            assert_eq!(world.connector().is_connected("box"), opened.is_ok());
            opened.err().map_or_default(|error| error.to_string())
        };
        let (unknown, changed) = ("Unknown host key", "Host key changed");
        let replace = "Replace the saved host key?";

        // Dismissed, once, and saved.
        let refuses = world(&[]);
        let said = connect(&refuses).await;
        assert!(said.contains("not trusted"), "{said}");
        assert_eq!(refuses.asked(), [unknown]);
        let once = world(&[("Unknown host key", 1)]);
        assert_eq!(connect(&once).await, "");
        assert!(!refuses.known_hosts().exists() && !once.known_hosts().exists());
        let saves = world(&[("Unknown host key", 0)]);
        assert_eq!(connect(&saves).await, "");
        assert_eq!(on_file(&saves, &sshd.host_key), Verdict::Known);

        // Another key is on file: dismissed, once, and replaced, which is
        // asked about twice.
        let other = fake_sshd::test_key(99).public_key().clone();
        let with_other = |answers| {
            let world = world(answers);
            let file = world.known_hosts();
            io(known_hosts::append(&file, "127.0.0.1", sshd.port, &other));
            world
        };
        let refuses = with_other(&[]);
        let said = connect(&refuses).await;
        assert!(said.contains("changed"), "{said}");
        let question = lock(&refuses.asked)[0].clone();
        assert!(question.warning && question.text.contains("WARNING"));
        assert!(matches!(
            question.kind,
            QuestionKind::Choice { default: 0, .. }
        ));
        let once = with_other(&[("Host key changed", 1)]);
        assert_eq!(connect(&once).await, "");
        assert_eq!(on_file(&once, &other), Verdict::Known);
        let unsure = with_other(&[("Host key changed", 2)]);
        assert_ne!(connect(&unsure).await, "");
        assert_eq!(unsure.asked(), [changed, replace]);
        assert_eq!(on_file(&unsure, &other), Verdict::Known);
        let replaces = with_other(&[("Host key changed", 2), ("Replace the saved host key?", 1)]);
        assert_eq!(connect(&replaces).await, "");
        assert_eq!(replaces.asked(), [changed, replace]);
        assert_eq!(on_file(&replaces, &sshd.host_key), Verdict::Known);

        // One that is revoked, and one nobody can be asked about.
        let revoked = world(&[("Unknown host key", 0)]);
        let key = sshd.host_key.to_openssh();
        let key = key.unwrap_or_else(|e| panic!("{e}"));
        let line = format!("@revoked [127.0.0.1]:{} {key}\n", sshd.port);
        io(std::fs::write(revoked.known_hosts(), line));
        assert!(connect(&revoked).await.contains("revoked"));
        assert_eq!(revoked.asked(), [""; 0]);
        let alone = World::new(
            |fake, _| {
                shipped_with(plugins_native::Options {
                    platform: Some(fake.clone()),
                    ..plugins_native::Options::default()
                })
            },
            trusts,
        );
        alone.connector().update(vec![host("box", sshd.port, &[])]);
        let said = connect(&alone).await;
        assert!(said.contains("nobody can be asked"), "{said}");
    });
}

/// Agent, identity files, passphrases, keyboard-interactive and passwords,
/// with what is kept in the keychain.
#[test]
#[allow(clippy::too_many_lines)] // one way after the other
fn the_shipped_plugin_logs_in_with_all_it_has() {
    if !unix_shell_or_skip() {
        return;
    }
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let start = async |authorized: Vec<_>, password: Option<&str>, interactive, seed| {
        let options = Options {
            home: home.path().to_owned(),
            password: password.map(str::to_owned),
            authorized,
            keyboard_interactive: interactive,
            ..Options::default()
        };
        io(FakeSshd::start(options, seed).await)
    };
    // Trusts the host, and types `secret`, to be kept if that is offered.
    let types = |secret: &'static str| {
        World::new(shipped, move |question| match question.kind {
            QuestionKind::Choice { .. } => trusts(question),
            QuestionKind::Secret { remember } => Answer::Secret {
                secret: secret.to_owned(),
                remember: remember.unwrap_or(false),
            },
        })
    };
    let unknown = "Unknown host key";
    runtime::block_on(async {
        let identity = fake_sshd::test_key(34);
        let locked = fake_sshd::encrypted_key();
        let keys = vec![identity.public_key().clone(), locked.public_key().clone()];
        let by_key = start(keys, None, false, 35).await;

        // The agent the configuration names for the host.
        let world = types("");
        let ssh = world.fake.home_dir().join(".ssh");
        let socket = world.fake.home_dir().join("agent.sock");
        if io(fake_sshd::agent(&socket, &identity).await) {
            let config = format!(
                "Host agentbox\n  HostName 127.0.0.1\n  Port {}\n  User rick\n  IdentityAgent {}\n",
                by_key.port,
                socket.display()
            );
            io(std::fs::write(ssh.join("config"), config));
            ok(world.connector().connect("agentbox").await);
            assert!(world.connector().is_connected("agentbox"));
        }

        // A default identity file, and one of the host that is locked.
        let world = types("");
        let file = world.fake.home_dir().join(".ssh").join("id_ed25519");
        io(fake_sshd::write_identity(&file, &identity));
        world
            .connector()
            .update(vec![host("box", by_key.port, &[])]);
        ok(world.connector().connect("box").await);
        assert_eq!(world.asked(), [unknown]);

        let world = types(fake_sshd::ENCRYPTED_KEY_PASSPHRASE);
        let file = world.fake.home_dir().join(".ssh").join("id_locked");
        io(std::fs::write(&file, fake_sshd::ENCRYPTED_KEY));
        let file = file.to_string_lossy();
        let fields = [("identity_file", &*file), ("remember_password", "true")];
        world
            .connector()
            .update(vec![host("box", by_key.port, &fields)]);
        ok(world.connector().connect("box").await);
        assert_eq!(
            world.asked(),
            [unknown.to_owned(), format!("Passphrase for {file}")]
        );
        let kept = |world: &World, what: &str| world.fake.secrets().get(what).cloned();
        assert_eq!(
            kept(&world, "ssh/box/passphrase").as_deref(),
            Some(fake_sshd::ENCRYPTED_KEY_PASSPHRASE)
        );
        world.connector().disconnect("box");
        ok(world.connector().connect("box").await);
        assert_eq!(world.asked(), [""; 0], "the keychain answered");

        // A password, asked for in both ways.
        for interactive in [true, false] {
            let by_password = start(Vec::new(), Some("rickpass"), interactive, 36).await;
            let world = types("rickpass");
            let fields = [("remember_password", "true")];
            let list = || vec![host("box", by_password.port, &fields)];
            world.connector().update(list());
            ok(world.connector().connect("box").await);
            assert_eq!(world.asked().len(), 2);
            assert_eq!(
                kept(&world, "ssh/box/password").as_deref(),
                Some("rickpass")
            );
            world.connector().disconnect("box");
            ok(world.connector().connect("box").await);
            assert_eq!(world.asked(), [""; 0], "the keychain answered");

            // A wrong one is asked for again, and in the end refused.
            let world = types("wrong");
            world.connector().update(list());
            let refused = world.connector().connect("box").await;
            let refused = refused.err().map_or_default(|e| e.to_string());
            assert!(
                refused.contains("refused every authentication"),
                "{refused}"
            );
            assert!(world.asked().len() > 3);
            if !interactive {
                assert_eq!(kept(&world, "ssh/box/password"), None);
            }
            // One the user does not type is no error to speak of.
            let world = World::new(shipped, trusts);
            world.connector().update(list());
            let left = world.connector().connect("box").await;
            assert!(matches!(left, Err(Error::Cancelled)), "{left:?}");
        }
    });
}

/// A chain of jump hosts, each asked about, and one that goes away.
#[test]
fn the_shipped_plugin_reaches_a_host_through_others() {
    if !unix_shell_or_skip() {
        return;
    }
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    io(std::fs::write(home.path().join("a"), b"behind"));
    let world = World::new(shipped, trusts);
    for alias in ["bastion", "hop", "target", "behind"] {
        world.remember(alias, "password", "rickpass");
    }
    runtime::block_on(async {
        let bastion = server(home.path(), 37).await;
        let hop = server(home.path(), 38).await;
        let target = server(home.path(), 39).await;
        world.connector().update(vec![
            host("bastion", bastion.port, &[]),
            host("hop", hop.port, &[("jump", "bastion")]),
            host("target", target.port, &[("jump", "bastion, hop")]),
            host("behind", 1, &[("jump", "bastion")]),
        ]);
        assert_eq!(ok(world.names(&at("target", "")).await), ["a"]);
        assert_eq!(world.asked(), ["Unknown host key"; 3]);
        let file = at("target", home.path().join("a"));
        assert_eq!(ok(get(world.provider(), &file, 0).await), b"behind");
        for sshd in [&bastion, &hop, &target] {
            assert_eq!(sshd.connections.load(Ordering::Relaxed), 1);
        }
        for alias in ["bastion", "hop", "target"] {
            assert!(world.connector().is_connected(alias), "{alias}");
        }
        let error = world.names(&at("behind", "")).await;
        let error = error.err().map_or_default(|e| e.to_string());
        assert!(error.contains("bastion"), "the hop is named: {error}");
    });
}

/// Rick's settings as the test sets them.
#[derive(Default)]
struct Holds(Mutex<BTreeMap<String, Value>>);

impl SettingsStore for Holds {
    fn get(&self, _: ExtId, key: &str) -> Option<Value> {
        lock(&self.0).get(key).cloned()
    }
    fn set(&self, _: ExtId, key: &str, value: Value) -> Result<(), Error> {
        lock(&self.0).insert(key.to_owned(), value);
        Ok(())
    }
}

/// Whether a host is connected, as Rick hears of it: opened by a listing,
/// closed by the user, by the network and for being idle, and open again
/// with the next thing it is asked.
#[test]
fn the_shipped_plugin_says_when_a_host_was_connected_and_connects_again() {
    static STORE: std::sync::LazyLock<Arc<Holds>> = std::sync::LazyLock::new(Arc::default);
    if !unix_shell_or_skip() {
        return;
    }
    let set = |key: &str, value| ok(STORE.set(ExtId("ssh"), key, value));
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    io(std::fs::write(home.path().join("a"), b"x"));
    let world = World::new(
        |fake, prompts| {
            shipped_with(plugins_native::Options {
                platform: Some(fake.clone()),
                prompts: Some(Arc::clone(prompts)),
                settings: Some(STORE.clone()),
                ..plugins_native::Options::default()
            })
        },
        trusts,
    );
    world.remember("box", "password", "rickpass");
    let config = world.fake.home_dir().join(".ssh").join("config");
    io(std::fs::write(config, "Host nas\n  HostName 192.0.2.1\n"));
    let (tell, mut told) = tokio::sync::mpsc::unbounded_channel();
    world.connector().on_change(Arc::new(move || {
        let _ = tell.send(());
    }));
    runtime::block_on(async {
        let sshd = server(home.path(), 40).await;
        // The network between them, which can go away.
        let network = io(tokio::net::TcpListener::bind(("127.0.0.1", 0)).await);
        let port = network.local_addr().map_or(0, |at| at.port());
        let to = sshd.port;
        let (cut, mut gone) = tokio::sync::mpsc::channel::<()>(1);
        runtime::handle().spawn(async move {
            while let Ok((mut near, _)) = network.accept().await {
                let mut far = io(tokio::net::TcpStream::connect(("127.0.0.1", to)).await);
                tokio::select! {
                    _ = tokio::io::copy_bidirectional(&mut near, &mut far) => {}
                    _ = gone.recv() => {}
                }
            }
        });
        world.connector().update(vec![host("box", port, &[])]);
        let mut becomes = async |open: bool| {
            let heard = async {
                while world.connector().is_connected("box") != open {
                    told.recv().await;
                }
            };
            let heard = tokio::time::timeout(Duration::from_secs(60), heard).await;
            heard.unwrap_or_else(|_| panic!("nobody said that it is {open}"));
        };
        let top = at("box", "");
        assert!(!world.connector().is_connected("box"));
        assert_eq!(ok(world.names(&top).await), ["a"]);
        becomes(true).await;
        world.connector().disconnect("box");
        becomes(false).await;
        assert_eq!(ok(world.names(&top).await), ["a"]);
        becomes(true).await;

        // A download the network goes away under, and the next listing.
        let endless = at("box", "/dev/zero");
        let mut reader = ok(world.provider().open_read(&endless).await);
        let mut some = [0; 1000];
        io(reader.read_exact(&mut some).await);
        cut.send(()).await.unwrap_or_else(|e| panic!("{e}"));
        becomes(false).await;
        let mut nowhere = tokio::io::sink();
        let rest = tokio::io::copy(&mut reader, &mut nowhere).await;
        let rest = rest.err().map(Error::from_io);
        let lost = rest.as_ref().is_some_and(Error::is_unreachable);
        assert!(lost, "no whole file: {rest:?}");
        assert_eq!(ok(world.names(&top).await), ["a"]);
        becomes(true).await;
        assert_eq!(world.asked(), ["Unknown host key"], "once and no more");

        // The settings, each as it is now: the plugin looks for idle
        // connections every quarter of a minute.
        let root = Location::new(PROVIDER_ID, "/");
        assert_eq!(ok(world.names(&root).await), ["box", "nas"]);
        set("preview_size_cap_mib", Value::Integer(7));
        set("read_openssh_config", Value::Check(false));
        set("idle_timeout_minutes", Value::Integer(0));
        let source = world.provider().source_properties(&top);
        assert_eq!(source.preview_cap, Some(7 * 1024 * 1024));
        assert_eq!(ok(world.names(&root).await), ["box"]);
        becomes(false).await;
        assert_eq!(ok(world.names(&top).await), ["a"]);
    });
}

/// What the user types reaches the shell on the host, and the terminal of
/// the desktop gets the command.
#[test]
fn a_console_on_a_host_of_the_shipped_plugin() {
    if !unix_shell_or_skip() {
        return;
    }
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let folder = home.path().join("it's here");
    io(std::fs::create_dir(&folder));
    let world = World::new(shipped, trusts);
    world.remember("box", "password", "rickpass");
    runtime::block_on(async {
        let sshd = server(home.path(), 41).await;
        world.connector().update(vec![host("box", sshd.port, &[])]);
        let run = |id: &str| {
            let here = ext::ActionCtx {
                location: at("box", &folder),
                ..ctx(0)
            };
            let open = action(&world.registry, id);
            assert_eq!(open.availability(&here), ext::Availability::Enabled);
            ok(open.run(here, &JobRunner::new(), &User::default()))
        };
        let ActionOutcome::View(View::Console(console)) = run("ssh.console") else {
            panic!("no console");
        };
        let woken = Arc::new(tokio::sync::Notify::new());
        let wake = Arc::clone(&woken);
        console.set_waker(Arc::new(move || wake.notify_one()));
        // Looks at it again whenever it says that it changed.
        let shows = async |console: &dyn Console, what: &dyn Fn(&str) -> bool| {
            let looked = async {
                loop {
                    let screen = console.screen(0);
                    let text: String = screen.cells.iter().map(|cell| cell.ch).collect();
                    if what(&text) {
                        break;
                    }
                    woken.notified().await;
                }
            };
            let shown = tokio::time::timeout(SOON, looked).await;
            shown.unwrap_or_else(|_| panic!("{:?}", console.screen(0)));
        };
        assert!(console.title().starts_with("box: "), "{}", console.title());
        console.write(b"basename \"$PWD\"; echo $((6 * 7))\n");
        shows(&*console, &|text| {
            text.contains("it's here") && text.contains("42")
        })
        .await;
        assert_eq!(console.exit_status(), None);
        console.resize(100, 30);
        assert_eq!((console.screen(0).cols, console.screen(0).rows), (100, 30));
        console.write(b"exit 3\n");
        shows(&*console, &|_| console.exit_status().is_some()).await;
        assert_eq!(console.exit_status(), Some(3));

        // One that is closed ends its shell; the host stays connected.
        let ActionOutcome::View(View::Console(console)) = run("ssh.console") else {
            panic!("no console");
        };
        console.set_waker(Arc::new(|| {}));
        // It waits for its next line.
        console.write(b"echo $$ > pid\n");
        let file = folder.join("pid");
        let pid = || std::fs::read_to_string(&file).unwrap_or_default();
        until("a shell", || pid().ends_with('\n')).await;
        let lives = || {
            let asks = std::process::Command::new("sh")
                .args(["-c", &format!("kill -0 {}", pid().trim())])
                .output();
            io(asks).status.success()
        };
        assert!(lives());
        drop(console);
        until("the shell has ended", || !lives()).await;
        assert!(world.connector().is_connected("box"));

        assert!(matches!(run("ssh.terminal"), ActionOutcome::Done));
        let terminals = world.fake.terminals();
        let command = terminals[0].1.clone().unwrap_or_default();
        let port = sshd.port.to_string();
        assert_eq!(command[..5], ["ssh", "-p", &port, "rick@127.0.0.1", "-t"]);
        assert!(command[5].starts_with("cd '"), "{command:?}");
    });
}

/// Many at once, more than one connection has channels for, with some that
/// are given up in the middle. Nothing half made is left on the host.
#[test]
fn many_transfers_of_the_shipped_plugin_at_once_and_some_given_up() {
    const MANY: usize = 24;
    if !unix_shell_or_skip() {
        return;
    }
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let world = World::new(shipped, trusts);
    world.remember("box", "password", "rickpass");
    runtime::block_on(async {
        let sshd = server(home.path(), 42).await;
        world.connector().update(vec![host("box", sshd.port, &[])]);
        let provider = world.provider();
        let one = async |n: usize| {
            let bytes: Vec<u8> = (0..=250).cycle().skip(n).take(500_000).collect();
            let file = at("box", home.path().join(format!("file {n}")));
            if n.is_multiple_of(4) {
                let opts = WriteOptions::default();
                let mut writer = ok(provider.open_write(&file, opts).await);
                io(writer.write_all(&bytes).await);
                drop(writer);
                return;
            }
            ok(put(provider, &file, false, &bytes).await);
            if n % 4 == 1 {
                let mut reader = ok(provider.open_read(&file).await);
                io(reader.read_exact(&mut [0; 100]).await);
                return;
            }
            assert!(ok(get(provider, &file, 0).await) == bytes, "file {n}");
        };
        let all = futures::future::join_all((0..MANY).map(one));
        let all = tokio::time::timeout(Duration::from_mins(3), all).await;
        all.unwrap_or_else(|_| panic!("they wait for each other"));
        let connections = sshd.connections.load(Ordering::Relaxed);
        assert!(connections > 1, "a second one for the eleventh channel");
        until("nothing half made", || !half_made(home.path())).await;
        let whole = ok(world.names(&at("box", "")).await).len();
        assert_eq!(whole, MANY - MANY / 4);
        assert_eq!(world.asked(), ["Unknown host key"]);

        // A reader that waits for good is given up, and does not hold up a
        // copy on the host.
        io(std::fs::create_dir(home.path().join("from")));
        io(std::fs::create_dir(home.path().join("to")));
        let endless = home.path().join("from").join("pipe");
        let made = std::process::Command::new("mkfifo").arg(&endless).status();
        assert!(io(made).success());
        let items = [at("box", &endless)];
        let to = at("box", home.path().join("to"));
        // `cp -a` makes a pipe anew; a reader of one waits for good.
        let mut reader = ok(provider.open_read(&items[0]).await);
        let waits = tokio::time::timeout(Duration::from_millis(300), reader.read_u8()).await;
        assert!(waits.is_err(), "nobody writes");
        drop(reader);
        let copied = provider.transfer(
            &items,
            &to,
            TransferMode::Copy,
            ProgressSink::channel().0,
            CancelToken::new(),
        );
        ok(tokio::time::timeout(SOON, copied)
            .await
            .unwrap_or_else(|_| panic!("it waits")));
        assert_eq!(ok(world.names(&to).await), ["pipe"]);
    });
}

/// The plugin has one thread for all it waits for. A `known_hosts` that
/// does not answer, as one on a network that hangs, holds up nobody but the
/// host that is being connected.
#[test]
fn a_file_that_hangs_holds_up_no_other_host_of_the_shipped_plugin() {
    if !unix_shell_or_skip() {
        return;
    }
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    io(std::fs::write(home.path().join("a"), b"x"));
    // Trusted once, so that the file is only read.
    let world = World::new(shipped, |question| match question.title.as_str() {
        "Unknown host key" => Answer::Choice(1),
        _ => Answer::Cancelled,
    });
    for alias in ["open", "opens"] {
        world.remember(alias, "password", "rickpass");
    }
    runtime::block_on(async {
        let sshd = server(home.path(), 43).await;
        let hosts = ["open", "opens"].map(|alias| host(alias, sshd.port, &[]));
        world.connector().update(hosts.to_vec());
        assert_eq!(ok(world.names(&at("open", "")).await), ["a"]);

        let pipe = world.known_hosts();
        let made = std::process::Command::new("mkfifo").arg(&pipe).status();
        assert!(io(made).success());
        let connects = world.connector().connect("opens");
        let others = async {
            until("the second host is met", || {
                sshd.connections.load(Ordering::Relaxed) == 2
            })
            .await;
            tokio::time::sleep(Duration::from_millis(300)).await;
            let top = at("open", "");
            let names = tokio::time::timeout(SOON, world.names(&top)).await;
            // Whoever reads the file goes on, whatever came of that.
            let written = runtime::blocking(move || std::fs::write(pipe, b"")).await;
            io(written.unwrap_or_else(|e| panic!("{e}")));
            names.unwrap_or_else(|_| panic!("the other host waits for the file"))
        };
        let (connected, names) = tokio::join!(connects, others);
        assert_eq!(ok(names), ["a"]);
        ok(connected);
    });
}

/// What the hosts of a plugin take: as many bytes up, down, down in eight
/// files at once and down from four hosts at once, 400 questions of which
/// eight are asked at a time, and one question while the bytes come from
/// four hosts, the longest of them. All but the first of a host, which
/// connects.
async fn takes(plugin: Plugin) -> [Duration; 6] {
    const HOSTS: [&str; 4] = ["one", "two", "three", "four"];
    const MIB: usize = 1024 * 1024;
    let all = if cfg!(debug_assertions) { 64 } else { 512 };
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let world = World::new(plugin, trusts);
    let provider = world.provider();
    let (mut servers, mut hosts) = (Vec::new(), Vec::new());
    for (alias, seed) in HOSTS.into_iter().zip(60..) {
        let sshd = server(home.path(), seed).await;
        world.remember(alias, "password", "rickpass");
        hosts.push(host(alias, sshd.port, &[]));
        servers.push(sshd);
    }
    world.connector().update(hosts);
    for alias in HOSTS {
        ok(world.connector().connect(alias).await);
    }
    let file = |alias, name: &str| at(alias, home.path().join(name));
    let upload = async |name: &str, mib: usize| {
        let buffer = vec![7; MIB];
        let opts = WriteOptions::default();
        let mut writer = ok(provider.open_write(&file("one", name), opts).await);
        for _ in 0..mib {
            io(writer.write_all(&buffer).await);
        }
        io(writer.shutdown().await);
    };
    let download = async |alias, name: &str, mib: usize| {
        let mut reader = ok(provider.open_read(&file(alias, name)).await);
        let (mut buffer, mut read) = (vec![0; MIB], 0);
        loop {
            match io(reader.read(&mut buffer).await) {
                0 => break,
                some => read += some,
            }
        }
        assert_eq!(read, mib * MIB);
    };
    let from_four = async || {
        let four = HOSTS.map(|alias| download(alias, "quarter", all / 4));
        futures::future::join_all(four).await;
    };
    upload("eighth", all / 8).await;
    upload("quarter", all / 4).await;

    let mut took = Vec::new();
    let started = Instant::now();
    upload("all", all).await;
    took.push(started.elapsed());
    let started = Instant::now();
    download("one", "all", all).await;
    took.push(started.elapsed());
    let started = Instant::now();
    let eight = (0..8).map(|_| download("one", "eighth", all / 8));
    futures::future::join_all(eight).await;
    took.push(started.elapsed());
    let started = Instant::now();
    from_four().await;
    took.push(started.elapsed());

    let (asked, from) = (file("one", "all"), file("four", "all"));
    let started = Instant::now();
    let questions = futures::stream::iter(0..400).map(|_| provider.stat(&asked));
    let answers: Vec<_> = questions.buffer_unordered(8).collect().await;
    took.push(started.elapsed());
    assert!(answers.iter().all(Result::is_ok));
    let mut longest = Duration::ZERO;
    let mut busy = std::pin::pin!(from_four());
    loop {
        let started = Instant::now();
        let mut question = provider.stat(&from);
        tokio::select! {
            () = &mut busy => break,
            answer = &mut question => {
                ok(answer);
                longest = longest.max(started.elapsed());
            }
        }
    }
    took.push(longest);
    took.try_into().unwrap_or_else(|_| panic!("six"))
}

/// One thread does all that the shipped plugin waits for and encrypts.
/// What that costs is told and not judged: no target is set for it.
#[test]
#[ignore = "timing; run with --ignored in release"]
fn transfers_of_the_shipped_plugin_beside_those_without_the_interface() {
    const WHAT: [&str; 6] = [
        "upload",
        "download",
        "eight-files",
        "four-hosts",
        "questions",
        "question-meanwhile",
    ];
    if !unix_shell_or_skip() {
        return;
    }
    let of = |plugin| (0..runs()).map(move |_| runtime::block_on(takes(plugin)));
    for (kind, runs) in [
        ("linked", of(linked_in).collect::<Vec<_>>()),
        ("shipped", of(shipped).collect()),
    ] {
        for (n, what) in WHAT.into_iter().enumerate() {
            let samples: Vec<_> = runs.iter().map(|run| run[n]).collect();
            note(&format!("ssh-{what}-{kind}"), &samples);
        }
    }
}
