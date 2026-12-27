//! The ZFS plugin behind the C interface (specs/plugin-boundary.md): what it
//! shows is what the same plugin shows when it is compiled in, and its
//! actions do the same, with the library as it ships.
//!
//! There is no pool here. The plugin runs the `zfs` it finds on the `PATH`,
//! so the tests run in a process of their own with a script of that name: it
//! keeps the snapshots and properties of two datasets in files, and refuses a
//! change like ZFS does for a user without rights until it is run by the
//! helper `rick-zfs`, for which another script stands in.

#![cfg(unix)]

use std::fmt::Debug;
use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use app::{App, Command, Config, Event};
use ext::{
    ActionId, Availability, CopyOptions, Decorator, Depth, Extension, Form, Invocation, LinkKind,
    ListOptions, ProgressSink, Provider, Registry, RemoveMode, UiHost, Value, Values, WriteOptions,
};
use ext_zfs::{ZfsExtension, dataset_location, helper, snapshot_location, versions_location};
use futures::StreamExt as _;
use model::{PaneId, SelectionChange};
use platform::{ConfigDir as _, Fake};
use tests::local;
use tokio::io::AsyncReadExt as _;
use types::{CancelToken, Entry, Error, Location, ProviderId};

use crate::boundary::shipped_on;

/// Names the folder of the stand-ins, in the environment of the process
/// that has them on its `PATH`, and of the scripts.
const POOL: &str = "RICK_TEST_POOL";

/// Answers what the plugin asks `zfs`, and makes the changes it is told to
/// when it may.
const ZFS: &str = r#"#!/bin/sh
d=$RICK_TEST_POOL
for last in "$@"; do :; done
# In one write, since the background reads at the same time.
echo "$(printf '%s|' "$@")" >> "$d/calls"
home=$d/pool/home
sort_of() { echo "$d/get-$(echo "$1" | tr / _)"; }
case "$1 $6 $7" in
"list -t filesystem") printf 'tank\t%s\tyes\ntank/home\t%s\tyes\n' "$d/pool" "$home"; exit;;
list*) grep "^$last@" "$d/snapshots"; exit 0;;
get*) cat "$(sort_of "$last")"; exit;;
esac
if [ -z "$RICK_TEST_ADMIN" ] && [ -e "$d/denied" ]; then
  echo "cannot $1 '$last': permission denied" >&2; exit 1
fi
name=${last#*@}
case "$1" in
snapshot)
  if grep -q "^$last	" "$d/snapshots"; then
    echo "cannot create snapshot '$last': dataset already exists" >&2; exit 1
  fi
  mkdir "$home/.zfs/snapshot/$name" && cp -Rp "$home/notes" "$home/.zfs/snapshot/$name/notes"
  printf '%s\t1790900000\t0\n' "$last" >> "$d/snapshots";;
rename)
  mv "$home/.zfs/snapshot/${2#*@}" "$home/.zfs/snapshot/$name"
  sed "s|^$2	|$last	|" "$d/snapshots" > "$d/new" && mv "$d/new" "$d/snapshots";;
destroy)
  rm -r "$home/.zfs/snapshot/$name"
  grep -v "^$last	" "$d/snapshots" > "$d/new"; mv "$d/new" "$d/snapshots";;
set)
  shift
  while [ $# -gt 1 ]; do
    sed "s|^${1%%=*}	.*|${1%%=*}	${1#*=}	local|" "$(sort_of "$last")" > "$d/new"
    mv "$d/new" "$(sort_of "$last")"; shift
  done;;
inherit)
  sed "s|^$2	.*|$2	on	inherited from tank|" "$(sort_of "$last")" > "$d/new"
  mv "$d/new" "$(sort_of "$last")";;
esac
"#;

/// Runs the same as the one who may.
const HELPER: &str = "#!/bin/sh\nRICK_TEST_ADMIN=1 exec zfs \"$@\"\n";

const PROPERTIES: &str = "guid\t2701085171283325975\t-\ntype\tfilesystem\t-\nused\t2048\t-\nreferenced\t1024\t-\nquota\t0\tdefault\nrefquota\t0\tdefault\ncompression\tzstd-3\tlocal\nrecordsize\t131072\tdefault\ncopies\t1\tdefault\natime\toff\tlocal\nrelatime\ton\tinherited from tank\nkeystatus\t-\t-\n";

fn ok<T, E: std::fmt::Display>(result: Result<T, E>) -> T {
    result.unwrap_or_else(|e| panic!("{e}"))
}

fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Runs `test` in a process of its own that finds the stand-ins; `name` is
/// the test that calls this.
fn with_stand_ins(name: &str, test: impl FnOnce(&Path)) {
    if !ext_zfs::supported() {
        eprintln!("the ZFS plugin is Linux only; skipping");
        return;
    }
    if let Some(dir) = std::env::var_os(POOL).map(PathBuf::from) {
        assert!(tests::alone(name));
        test(&dir);
        return;
    }
    let dir = ok(tempfile::tempdir());
    let bin = dir.path().join("bin");
    ok(fs::create_dir(&bin));
    let helper = dir.path().join(helper::HELPER_NAME);
    // Of `pkexec` only whether it is there matters: the prompt is the
    // desktop's, for which Rick's stand-in answers.
    for (script, text) in [
        (bin.join("zfs"), ZFS),
        (bin.join("pkexec"), "#!/bin/sh\nexit 1\n"),
        (helper.clone(), HELPER),
    ] {
        ok(fs::write(&script, text));
        ok(fs::set_permissions(
            &script,
            fs::Permissions::from_mode(0o755),
        ));
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    let path = [bin].into_iter().chain(std::env::split_paths(&path));
    let path = ok(std::env::join_paths(path));
    let variables = [
        ("PATH", Path::new(&path)),
        (POOL, dir.path()),
        (helper::HELPER_ENV, &helper),
    ];
    assert!(!tests::alone_with(name, &variables));
}

/// The pool as it is at the beginning: `tank/home` with the snapshots `a`
/// and `b`, which hold `notes/report.txt` in two versions, and `b` a file
/// that is not there any more. No change is allowed without the helper.
fn fresh(dir: &Path) -> PathBuf {
    let home = dir.join("pool/home");
    let _ = fs::remove_dir_all(dir.join("pool"));
    for (folder, text) in [
        ("notes", "live, and the longest"),
        (".zfs/snapshot/a/notes", "old"),
        (".zfs/snapshot/b/notes", "newer"),
    ] {
        ok(fs::create_dir_all(home.join(folder)));
        ok(fs::write(home.join(folder).join("report.txt"), text));
    }
    let gone = home.join(".zfs/snapshot/b/notes/gone.txt");
    ok(fs::write(gone, "only in b"));
    let snapshots = "tank/home@a\t1790870000\t10\ntank/home@b\t1790877375\t4096\n";
    for (file, text) in [
        ("snapshots", snapshots),
        ("get-tank", PROPERTIES),
        ("get-tank_home", PROPERTIES),
        ("denied", ""),
        ("calls", ""),
    ] {
        ok(fs::write(dir.join(file), text));
    }
    home
}

/// How the changes of the pool were asked for, reads left out.
fn changes(dir: &Path) -> Vec<String> {
    let calls = ok(fs::read_to_string(dir.join("calls")));
    let changes = calls.lines().filter(|call| {
        let read = ["list|", "get|"];
        !read.iter().any(|read| call.starts_with(read))
    });
    changes.map(str::to_owned).collect()
}

/// The plugin compiled in, and the one that ships, on the desktop `fake`.
fn both(fake: &Arc<Fake>) -> [Arc<dyn Extension>; 2] {
    let shipped = shipped_on("ext_zfs", Some(Arc::clone(fake)));
    [
        Arc::new(ZfsExtension::new()),
        shipped.unwrap_or_else(|| panic!("not for this platform")),
    ]
}

/// Waits till `get` gives something.
fn until<T>(what: &str, mut get: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(got) = get() {
            return got;
        }
        assert!(Instant::now() < deadline, "{what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The entry with only whether it says when it was last read: the plugin
/// that looks first changes that for the other.
fn unread(entry: Entry) -> Entry {
    let accessed = entry.accessed.map(|_| SystemTime::UNIX_EPOCH);
    Entry { accessed, ..entry }
}

/// The folder's entries, or why there are none.
fn listed(provider: &dyn Provider, at: &Location) -> String {
    let options = ListOptions {
        hidden: true,
        system: true,
        depth: Depth::One,
    };
    let batches = runtime::block_on(
        provider
            .list(at, options, CancelToken::new())
            .collect::<Vec<_>>(),
    );
    let mut entries = Vec::new();
    for batch in batches {
        match batch {
            Ok(batch) => entries.extend(batch.into_iter().map(unread)),
            Err(error) => return said(Err::<(), _>(error)),
        }
    }
    entries.sort_by(|a: &Entry, b| a.path.cmp(&b.path));
    format!("{entries:#?}")
}

/// An answer as it can be compared: an error by its kind and its words.
fn said<T: Debug>(answer: Result<T, Error>) -> String {
    match answer {
        Ok(answer) => format!("{answer:?}"),
        Err(error) => {
            let kind = match &error {
                Error::Unsupported(_) => "unsupported",
                Error::NotFound => "not found",
                Error::Io(_) => "i/o",
                Error::Extension { .. } => "extension",
                _ => "other",
            };
            format!("{kind}: {error}")
        }
    }
}

/// Everything the plugin's provider answers.
fn what_it_provides(provider: &dyn Provider, home: &Path) -> Vec<String> {
    let inside = |rel: &str| snapshot_location("tank/home", "b", Path::new(rel));
    let places = [
        Location::new(ProviderId("zfs"), "/"),
        dataset_location("tank/home"),
        dataset_location("tank/nope"),
        inside(""),
        inside("notes"),
        inside("notes/report.txt"),
        inside("notes/nope"),
        snapshot_location("tank/home", "nope", Path::new("")),
        versions_location(&home.join("notes/report.txt")),
        versions_location(Path::new("/elsewhere/report.txt")),
        Location::new(ProviderId("zfs"), "/@b"),
    ];
    let mut answers = vec![format!("{:?}", provider.id())];
    for at in &places {
        answers.push(format!("{:?}", provider.capabilities(at)));
        answers.push(listed(provider, at));
        answers.push(format!("{:?}", provider.local_path(at)));
        answers.push(said(runtime::block_on(provider.stat(at)).map(unread)));
        answers.push(said(runtime::block_on(async {
            let mut file = provider.open_read(at).await?;
            let mut text = String::new();
            file.read_to_string(&mut text)
                .await
                .map_err(Error::from_io)?;
            Ok(text)
        })));
        answers.push(said(provider.watch(at).map(drop)));
        let to = inside("notes/new");
        answers.push(said(runtime::block_on(async {
            let options = WriteOptions::default();
            provider.open_write(at, options).await.map(drop)
        })));
        answers.push(said(runtime::block_on(provider.create_dir(&to))));
        answers.push(said(runtime::block_on(provider.rename(at, &to))));
        answers.push(said(runtime::block_on(
            provider.remove(at, RemoveMode::Permanent),
        )));
        answers.push(said(runtime::block_on(provider.link(
            at,
            &to,
            LinkKind::Symbolic,
        ))));
        answers.push(said(runtime::block_on(provider.copy(
            at,
            &to,
            CopyOptions::default(),
            ProgressSink::channel().0,
            CancelToken::new(),
        ))));
    }
    answers
}

/// What its decorator answers, once it has read what it needs.
fn what_it_shows(decorator: &dyn Decorator, home: &Path) -> Vec<String> {
    let folder = local(&home.join("notes"));
    let inside = snapshot_location("tank/home", "a", Path::new("notes"));
    let mut answers = vec![format!(
        "{:?} {:?} {} {}",
        decorator.id(),
        decorator.columns(),
        decorator.reads_entries(),
        decorator.offers_timelines()
    )];
    until("the datasets", || {
        decorator.applies_to(&folder).then_some(())
    });
    let file = live(&home.join("notes/report.txt"));
    let panel = until("the section", || {
        let panel = decorator.panel(&file)?;
        (panel.rows.len() > 2).then_some(panel)
    });
    answers.push(format!("{panel:#?}"));
    for at in [
        &folder,
        &inside,
        &local(home),
        &local(Path::new("/")),
        &dataset_location("tank/home"),
    ] {
        answers.push(decorator.applies_to(at).to_string());
        answers.push(format!("{:?}", decorator.invalidates_on(at)));
        answers.push(format!("{:#?}", decorator.timeline(at)));
    }
    let elsewhere = live(Path::new("/"));
    answers.push(format!("{:?}", decorator.panel(&elsewhere)));
    answers
}

/// The entry of a file of this machine.
fn live(path: &Path) -> Entry {
    let fake = Arc::new(ok(Fake::new()));
    let provider = vfs_local::LocalProvider::new(fake);
    ok(runtime::block_on(provider.stat(&local(path))))
}

/// Every answer of the shipped plugin against the one compiled in.
#[test]
fn the_shipped_plugin_shows_what_the_compiled_one_does() {
    const NAME: &str = "boundary_zfs::the_shipped_plugin_shows_what_the_compiled_one_does";
    with_stand_ins(NAME, |dir| {
        let home = fresh(dir);
        let fake = Arc::new(ok(Fake::new()));
        let [compiled, shipped] = both(&fake).map(|plugin| {
            let mut registry = Registry::with_host(platform::lend(fake.clone()));
            ok(registry.load(&*plugin));
            let mut answers = what_it_shows(&*registry.decorators()[0], &home);
            answers.extend(what_it_provides(&*registry.providers()[0], &home));
            for action in registry.actions() {
                answers.push(format!(
                    "{:?} {:?} {:?} {:?}",
                    action.id(),
                    action.label().get(),
                    action.group(),
                    action.default_shortcut()
                ));
            }
            assert_eq!(registry.decorators().len(), 1);
            assert_eq!(registry.providers().len(), 1);
            assert_eq!(registry.actions().len(), 8);
            answers
        });
        assert_eq!(shipped.len(), compiled.len());
        for (shipped, compiled) in shipped.iter().zip(&compiled) {
            assert_eq!(shipped, compiled);
        }
        // They did say something.
        let all = compiled.join("\n");
        for part in [
            "2701085171283325975",
            "gone.txt",
            "\"newer\"",
            "unsupported: ",
            "not found: ",
            "snapshots are read-only",
            "snapshots do not change",
        ] {
            assert!(all.contains(part), "{part} is not in {all}");
        }
    });
}

/// A user who confirms everything but what the test says, and fills a form
/// with what it says.
#[derive(Default)]
struct User {
    /// What is in the title of a question that is not confirmed.
    declines: Mutex<Option<&'static str>>,
    fills: Mutex<Vec<(&'static str, Value)>>,
    /// Every question and form that was shown, with what a form's preview
    /// said of the values it was confirmed with.
    seen: Mutex<Vec<String>>,
}

impl User {
    fn confirms(&self, title: &str) -> bool {
        !lock(&self.declines).is_some_and(|part| title.contains(part))
    }
}

impl UiHost for User {
    fn notify(&self, _: ext::Level, text: &str) {
        lock(&self.seen).push(text.to_owned());
    }
    fn confirm(&self, title: &str, text: &str) -> bool {
        lock(&self.seen).push(format!("{title}: {text}"));
        self.confirms(title)
    }
    fn prompt(&self, _: &str, _: &str) -> Option<String> {
        None
    }
    fn show(&self, title: &str, text: &str) {
        panic!("{title}: {text}");
    }
    fn form(&self, form: Form) -> Option<Values> {
        let mut values = form.defaults();
        for (key, value) in lock(&self.fills).drain(..) {
            values.set(key, value);
        }
        let mut seen = lock(&self.seen);
        // The name a snapshot is offered has the time in it.
        let shown = format!("{form:#?}\n{:#?}", form.preview_rows(&values));
        let lines = shown.lines().filter(|line| !line.contains("rick-20"));
        seen.push(lines.collect::<Vec<_>>().join("\n"));
        self.confirms(&form.title).then_some(values)
    }
}

struct Driver {
    app: App,
    fake: Arc<Fake>,
    user: Arc<User>,
    events: Vec<Event>,
    pane: PaneId,
}

impl Driver {
    fn new(fake: Arc<Fake>, plugin: Arc<dyn Extension>, start: &Path) -> Self {
        let user = Arc::new(User::default());
        let app = App::new(Config {
            platform: fake.clone(),
            ui: user.clone(),
            extensions: vec![plugin],
            config_dir: Some(fake.config_dir()),
            start: Some(local(start)),
        });
        let pane = app.model().focused;
        let mut driver = Self {
            app,
            fake,
            user,
            events: Vec::new(),
            pane,
        };
        driver.settle();
        driver
    }

    fn settle(&mut self) {
        let deadline = Instant::now() + Duration::from_mins(1);
        runtime::block_on(async {
            loop {
                let wait = Duration::from_millis(200);
                let next = tokio::time::timeout(wait, self.app.tick(&mut self.events));
                if next.await.is_err() && !self.app.is_busy() {
                    return;
                }
                assert!(Instant::now() < deadline, "did not settle");
            }
        });
    }

    fn step(&mut self, command: Command) {
        self.app.handle(command, &mut self.events);
        self.settle();
    }

    fn location(&self) -> Location {
        let tab = self.app.model().active_tab(self.pane);
        let (_, tab) = tab.unwrap_or_else(|| panic!("no tab"));
        tab.location.clone()
    }

    fn go(&mut self, to: Location) {
        let pane = self.pane;
        self.step(Command::Navigate { pane, to });
    }

    fn entry(&self, name: &str) -> Entry {
        let tab = self.app.model().active_tab(self.pane);
        let mut entries = tab.iter().flat_map(|(_, tab)| tab.listing.entries());
        let entry = entries.find(|entry| entry.name == name);
        entry.unwrap_or_else(|| panic!("no {name}")).clone()
    }

    fn select(&mut self, names: &[&str]) {
        let ids = names.iter().map(|name| self.entry(name).id).collect();
        let (pane, change) = (self.pane, SelectionChange::Set(ids));
        self.step(Command::Select { pane, change });
    }

    /// What the menu says of each action of the plugin.
    fn menu(&self) -> Vec<(&'static str, Availability)> {
        let ctx = self.app.action_ctx(self.pane, Invocation::ContextMenu);
        let ctx = ctx.unwrap_or_else(|| panic!("no context"));
        let actions = self.app.registry().actions().iter();
        let ours = actions.filter(|action| action.id().0.starts_with("zfs."));
        ours.map(|action| (action.id().0, action.availability(&ctx)))
            .collect()
    }

    /// Runs one with the selection `names`, and says how its jobs ended and
    /// what Rick had to say.
    fn run(&mut self, action: &'static str, names: &[&str]) -> Vec<String> {
        self.select(names);
        let available = self.menu();
        let found = available.iter().find(|(id, _)| *id == action);
        assert_eq!(
            found.map(|(_, a)| a),
            Some(&Availability::Enabled),
            "{action}"
        );
        let ctx = self.app.action_ctx(self.pane, Invocation::ContextMenu);
        self.events.clear();
        self.step(Command::Run {
            action: ActionId(action),
            ctx: ctx.unwrap_or_else(|| panic!("no context")),
        });
        let told = self.events.iter().filter_map(|event| match event {
            Event::JobDone { result, .. } => Some(match result {
                Ok(()) => "done".to_owned(),
                Err(error) => error.to_string(),
            }),
            Event::Notify { text, .. } => Some(text.clone()),
            _ => None,
        });
        told.collect()
    }

    /// The row `label` of the info panel's section for `path`, once it is
    /// `value`. The adapter keeps the section until the plugin says that it
    /// changed, so a change that is not told is never seen here.
    fn row_becomes(&self, path: &Path, label: &str, value: &str) {
        let entry = live(path);
        let decorator = &self.app.registry().decorators()[0];
        until(&format!("{label} {value}"), || {
            let rows = decorator.panel(&entry)?.rows;
            let row = rows.iter().find(|(name, _)| name.starts_with(label));
            row.filter(|(_, now)| now.starts_with(value)).map(drop)
        });
    }
}

/// Every action of the group through the app, with the questions, forms,
/// jobs and the changes of the pool that come of it.
fn runs_every_action(dir: &Path, fake: Arc<Fake>, plugin: Arc<dyn Extension>) -> Vec<String> {
    let home = fresh(dir);
    fake.set_elevate_runs(true);
    let before = fake.elevated().len();
    let notes = home.join("notes");
    let report = notes.join("report.txt");
    let mut d = Driver::new(fake, plugin, &notes);
    let mut told = Vec::new();
    d.row_becomes(&report, "Snapshots", "2");
    told.push(format!("{:?}", d.menu()));

    // Refused, and then run by the helper, which the section follows.
    let name = |name: &str| ("name", Value::Text(name.to_owned()));
    lock(&d.user.fills).push(name("c d"));
    told.extend(d.run("zfs.create", &[]));
    d.row_becomes(&report, "Snapshots", "3");
    d.row_becomes(&report, "Newest snapshot", "c d (");
    assert!(home.join(".zfs/snapshot/c d/notes/report.txt").exists());

    // A name that is taken, also for the helper.
    lock(&d.user.fills).push(name("a"));
    told.extend(d.run("zfs.create", &[]));

    // With rights of their own nobody is asked.
    ok(fs::remove_file(dir.join("denied")));
    d.go(dataset_location("tank/home"));
    told.push(format!("{:?}", d.menu()));
    lock(&d.user.fills).push(name("e"));
    told.extend(d.run("zfs.rename", &["c d"]));
    d.row_becomes(&report, "Newest snapshot", "e (");
    let pane = d.pane;
    d.step(Command::Refresh(pane));
    told.extend(d.run("zfs.destroy", &["e"]));
    d.row_becomes(&report, "Snapshots", "2");

    // The answer *no* changes nothing.
    *lock(&d.user.declines) = Some("Destroy");
    told.extend(d.run("zfs.destroy", &["a"]));
    assert!(home.join(".zfs/snapshot/a").exists());
    ok(fs::write(dir.join("denied"), ""));
    *lock(&d.user.declines) = None;

    // The property editor, by the helper from the first refusal on.
    d.go(local(&notes));
    lock(&d.user.fills).extend([
        ("compression", Value::Choice(3)),
        ("atime", Value::Choice(0)),
        ("quota", Value::Text("50G".to_owned())),
    ]);
    told.extend(d.run("zfs.properties", &[]));
    d.row_becomes(&report, "quota", "50.0 GiB");
    d.row_becomes(&report, "compression · local", "lz4");
    d.row_becomes(&report, "atime · inherited from tank", "on");

    // Into the newest snapshot, a file of it back, and out again.
    told.extend(d.run("zfs.browse", &[]));
    assert_eq!(
        d.location(),
        snapshot_location("tank/home", "b", Path::new("notes"))
    );
    told.push(format!("{:?}", d.menu()));
    told.extend(d.run("zfs.restore", &["gone.txt", "report.txt"]));
    assert_eq!(ok(fs::read_to_string(notes.join("gone.txt"))), "only in b");
    assert_eq!(ok(fs::read_to_string(&report)), "newer");
    told.extend(d.run("zfs.live", &[]));
    assert_eq!(d.location(), local(&notes));
    told.extend(d.run("zfs.versions", &["report.txt"]));
    assert_eq!(d.location(), versions_location(&report));
    let versions = d.app.model().active_tab(d.pane);
    let versions = versions.iter().flat_map(|(_, tab)| tab.listing.entries());
    told.extend(versions.map(|entry| entry.name.clone()));

    // What the user saw, what the helper was called with, which is in its
    // command line, and what reached `zfs`.
    told.extend(lock(&d.user.seen).drain(..));
    let elevated = d.fake.elevated().split_off(before);
    assert_eq!(elevated.len(), 4, "two snapshots, set and inherit");
    for (program, args) in elevated {
        assert_eq!(program, dir.join(helper::HELPER_NAME));
        let args: Vec<String> = args
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert_eq!(helper::check(&args), Ok(()), "{args:?}");
        told.push(args.join("|"));
    }
    told.extend(changes(dir));
    told
}

#[test]
fn every_action_of_the_shipped_plugin_does_what_the_compiled_ones_do() {
    const NAME: &str =
        "boundary_zfs::every_action_of_the_shipped_plugin_does_what_the_compiled_ones_do";
    with_stand_ins(NAME, |dir| {
        let [compiled, shipped] = [0, 1].map(|which| {
            let fake = Arc::new(ok(Fake::new()));
            let plugin = Arc::clone(&both(&fake)[which]);
            runs_every_action(dir, fake, plugin)
        });
        assert_eq!(shipped, compiled);
        let all = compiled.join("\n");
        // The same, and right.
        for part in [
            "snapshot|tank/home@c d|",
            "rename|tank/home@c d|tank/home@e|",
            "destroy|tank/home@e|",
            "set|compression=lz4|quota=53687091200|tank/home|",
            "inherit|atime|tank/home|",
            "c d",
        ] {
            assert!(all.contains(part), "{part} is not in {all}");
        }
        assert!(!all.contains("destroy|tank/home@a|"), "{all}");
    });
}

/// Who does not want to be the administrator is told that permission was
/// denied, and nothing was run or changed.
#[test]
fn a_declined_question_of_the_shipped_plugin_changes_nothing() {
    const NAME: &str = "boundary_zfs::a_declined_question_of_the_shipped_plugin_changes_nothing";
    with_stand_ins(NAME, |dir| {
        let home = fresh(dir);
        let fake = Arc::new(ok(Fake::new()));
        let [_, shipped] = both(&fake);
        let mut d = Driver::new(fake, shipped, &home.join("notes"));
        d.row_becomes(&home, "Snapshots", "2");
        *lock(&d.user.declines) = Some("administrator");
        lock(&d.user.fills).push(("name", Value::Text("x".to_owned())));
        let told = d.run("zfs.create", &[]);
        assert!(
            told.iter().any(|text| text.contains("Permission denied")),
            "{told:?}"
        );
        assert_eq!(d.fake.elevated(), []);
        assert_eq!(changes(dir), ["snapshot|tank/home@x|"]);
        d.row_becomes(&home, "Snapshots", "2");
    });
}
