use std::fs;
use std::path::Path;
use std::sync::Arc;

use ext::{Availability, Filter, Query, QueryKind, Registry, SearchHit, SearchIndex, SearchScope};
use futures::StreamExt;
use types::{CancelToken, Error, Location};

use super::service::{Command, Fake, Process, Service};
use super::*;

/// A name query, with a root when `root` is given.
fn query(text: &str, root: Option<&Path>) -> Query {
    Query {
        text: text.into(),
        root: root.map(|r| Location::new(hits::PROVIDER_ID, sys::paths::from_path(r))),
        kind: QueryKind::Name,
        filters: Vec::new(),
    }
}

/// Every hit the index streams for `q`, or the first error.
fn collect(index: &TrackerIndex, q: &Query) -> Result<Vec<SearchHit>, Error> {
    ext::runtime::block_on(async {
        let mut stream = index.query(q, CancelToken::new());
        let mut found = Vec::new();
        while let Some(batch) = stream.next().await {
            found.extend(batch?);
        }
        Ok(found)
    })
}

/// The last command that was a query, not a probe: the probe loop runs
/// beside the tests and records its own commands whenever it fires.
fn last_query(fake: &Fake) -> Command {
    fake.commands()
        .into_iter()
        .rev()
        .find(|c| !backend::tests::is_probe(c))
        .unwrap_or_else(|| panic!("no query command"))
}

/// An index over a fake that reports the service present.
fn present() -> (Arc<Fake>, TrackerIndex) {
    let fake = Fake::new();
    backend::tests::make_present(&fake);
    let index = TrackerIndex::new(Arc::clone(&fake) as Arc<dyn Service>);
    assert!(ext::runtime::block_on(index.probe()));
    (fake, index)
}

/// Waits for the answer of the loop's first probe, which starts with the
/// index. Until it is in, a probe the test asks for runs beside it, and
/// the two record their answers as they come back: one from before the
/// test changed the service can then land after the test's own. Rick has
/// the loop alone and no second prober. Once the first answer is in, the
/// loop asks again [`PROBE_EVERY`] later, long after the test.
fn after_the_first_probe(index: &TrackerIndex) {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !index.state().probed() {
        assert!(
            std::time::Instant::now() < until,
            "the loop's first probe did not answer"
        );
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

#[test]
fn the_probe_decides_availability_and_follows_the_service() {
    let fake = Fake::new();
    // The indexer is installed and not running.
    backend::tests::make_absent(&fake);
    let index = TrackerIndex::new(Arc::clone(&fake) as Arc<dyn Service>);
    after_the_first_probe(&index);
    assert!(!ext::runtime::block_on(index.probe()));
    assert!(matches!(index.availability(), Availability::Disabled(_)));
    assert!(index.state().probed());
    assert!(!index.state().missing());
    backend::tests::make_present(&fake);
    assert!(ext::runtime::block_on(index.probe()));
    assert_eq!(index.availability(), Availability::Enabled);
    backend::tests::make_absent(&fake);
    assert!(!ext::runtime::block_on(index.probe()));
    assert!(matches!(index.availability(), Availability::Disabled(_)));
    assert_eq!(index.scope(), SearchScope::Everywhere);
    assert_eq!(index.id(), ID);
}

/// Rick asks once and again when the index says so: it says so when a probe
/// has another answer, and only then.
#[test]
fn a_change_of_the_service_is_told_once() {
    let fake = Fake::new();
    backend::tests::make_absent(&fake);
    let index = TrackerIndex::new(Arc::clone(&fake) as Arc<dyn Service>);
    after_the_first_probe(&index);
    let told = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = Arc::clone(&told);
    index.on_change(Arc::new(move || {
        count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }));
    let probed = || {
        ext::runtime::block_on(index.probe());
        told.load(std::sync::atomic::Ordering::SeqCst)
    };
    assert_eq!(probed(), 0, "still not there");
    backend::tests::make_present(&fake);
    assert_eq!((probed(), probed()), (1, 1));
    backend::tests::make_absent(&fake);
    assert_eq!((probed(), probed()), (2, 2));
}

/// Issue 149: on a machine with neither `localsearch` nor `tracker3` the
/// connector disables itself at start, with its reason; it is looked for
/// once, the bus is never asked, and nothing is ever queried.
#[test]
fn with_neither_tool_the_connector_disables_itself_quietly() {
    ext::i18n::add_bundled("en", include_str!("../locales/en.ftl"));
    let fake = Fake::new();
    let index = TrackerIndex::new(Arc::clone(&fake) as Arc<dyn Service>);
    assert!(!ext::runtime::block_on(index.probe()));
    assert!(index.state().missing());
    assert_eq!(
        index.availability(),
        Availability::Disabled("Neither localsearch nor tracker3 was found".to_owned())
    );
    // A later probe looks for nothing again, and asks the bus nothing.
    let looked = fake.commands().len();
    assert!(!ext::runtime::block_on(index.probe()));
    assert_eq!(fake.commands().len(), looked);
    assert!(
        fake.commands()
            .iter()
            .all(|command| command.args == ["--version"]),
        "{:?}",
        fake.commands()
    );
}

/// Probes that overlap look for the tools once between them: the loop's
/// first probe runs beside the ones that are asked for, and each of them
/// would otherwise find nothing looked up yet and look for itself.
#[test]
fn probes_that_overlap_look_for_the_tools_once() {
    let fake = Fake::new();
    let index = TrackerIndex::new(Arc::clone(&fake) as Arc<dyn Service>);
    let answers = ext::runtime::block_on(futures::future::join_all((0..8).map(|_| index.probe())));
    assert!(answers.iter().all(|available| !available));
    assert!(index.state().missing());
    assert_eq!(fake.commands().len(), 2, "{:?}", fake.commands());
}

/// With `localsearch` installed the bus is asked for its new name
/// and the query goes through `tinysparql`.
#[test]
fn with_localsearch_the_query_goes_through_tinysparql() {
    let fake = Fake::new();
    fake.answers("localsearch", Ok("LocalSearch 3.8.2\n"));
    fake.answers("tinysparql", Ok("TinySPARQL 3.8.2\n"));
    fake.answers("gdbus", Ok("(true,)\n"));
    let index = TrackerIndex::new(Arc::clone(&fake) as Arc<dyn Service>);
    assert!(ext::runtime::block_on(index.probe()));
    assert_eq!(index.availability(), Availability::Enabled);
    assert_eq!(index.state().tools(), backend::Tools::LocalSearch);
    fake.prints(&backend::tests::noise());
    assert_eq!(
        collect(&index, &query("notes", None))
            .map(|hits| hits.len())
            .ok(),
        Some(0)
    );
    let command = last_query(&fake);
    assert_eq!(command.program, "tinysparql");
    assert_eq!(
        command.args[..2],
        ["query", "--dbus-service=org.freedesktop.LocalSearch3"]
    );
}

/// The tool prints `/`-rooted paths, which a Windows path cannot stand in
/// for; the connector never runs there, so the tests on files of this
/// machine say so and stop.
fn rooted_paths_or_skip() -> bool {
    if std::env::consts::OS == "windows" {
        eprintln!("Windows paths are not `/`-rooted; the hits on disk are not checked here");
        return false;
    }
    true
}

#[test]
fn a_query_runs_the_tool_and_streams_the_hits_that_are_on_disk() {
    if !rooted_paths_or_skip() {
        return;
    }
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let root = dir.path();
    fs::create_dir_all(root.join("sub/.hidden")).unwrap_or_else(|e| panic!("{e}"));
    fs::create_dir_all(root.join("node_modules")).unwrap_or_else(|e| panic!("{e}"));
    for name in [
        "foo.txt",
        "sub/foo-deep.md",
        "sub/.hidden/foo-hidden.txt",
        "node_modules/foo-dep.js",
    ] {
        fs::write(root.join(name), b"hello").unwrap_or_else(|e| panic!("{e}"));
    }
    let (fake, index) = present();
    let paths = [
        root.join("foo.txt"),
        root.join("sub/foo-deep.md"),
        root.join("sub/.hidden/foo-hidden.txt"),
        root.join("node_modules/foo-dep.js"),
        root.join("gone/foo-gone.txt"),
    ];
    fake.prints(&backend::tests::output_for(&paths));

    let hits = collect(&index, &query("foo", None)).unwrap_or_else(|e| panic!("{e}"));
    let mut names: Vec<&str> = hits.iter().map(|h| h.entry.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(
        names,
        ["foo-deep.md", "foo-dep.js", "foo-hidden.txt", "foo.txt"],
        "every path on disk, the gone one skipped"
    );
    let deep = hits
        .iter()
        .find(|h| h.entry.name == "foo-deep.md")
        .unwrap_or_else(|| panic!("deep"));
    assert_eq!(
        deep.entry.path,
        sys::paths::from_path(&root.join("sub/foo-deep.md"))
    );
    assert_eq!(deep.entry.id.provider, hits::PROVIDER_ID);
    assert_eq!(deep.entry.size, Some(5));
    assert!(hits.iter().all(|h| h.snippet.is_none()));

    // The command the tool was run with, as the backend builds it.
    backend::tests::check_name_command(&last_query(&fake), "foo", None);

    // A root narrows the hits to its subtree; the backend passes it on.
    fake.prints(&backend::tests::output_for(&paths));
    let under =
        collect(&index, &query("foo", Some(&root.join("sub")))).unwrap_or_else(|e| panic!("{e}"));
    let mut names: Vec<&str> = under.iter().map(|h| h.entry.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, ["foo-deep.md", "foo-hidden.txt"]);
    backend::tests::check_name_command(&last_query(&fake), "foo", Some(&root.join("sub")));

    // The filters narrow what the tool found; the hidden and skipped
    // names count below the root (the temporary directory is a dot-dir).
    fake.prints(&backend::tests::output_for(&paths));
    let mut filtered = query("foo", Some(root));
    filtered.filters = vec![
        Filter::NoHidden,
        Filter::SkipNames(vec!["node_modules".into()]),
    ];
    let hits = collect(&index, &filtered).unwrap_or_else(|e| panic!("{e}"));
    let mut names: Vec<&str> = hits.iter().map(|h| h.entry.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, ["foo-deep.md", "foo.txt"]);
    fake.prints(&backend::tests::output_for(&paths));
    let mut by_ext = query("foo", Some(root));
    by_ext.filters = vec![Filter::Extension("MD".into()), Filter::MinSize(1)];
    let hits = collect(&index, &by_ext).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].entry.name, "foo-deep.md");

    // Content and both: the backend's other two shapes.
    for kind in [QueryKind::Content, QueryKind::Both] {
        fake.prints(&[]);
        let mut q = query("foo bar", None);
        q.kind = kind;
        assert_eq!(
            collect(&index, &q).unwrap_or_else(|e| panic!("{e}")),
            Vec::<SearchHit>::new()
        );
        backend::tests::check_kind_command(&last_query(&fake), "foo bar", kind);
    }
}

#[test]
fn a_failing_tool_yields_one_error_and_noise_lines_are_ignored() {
    let (fake, index) = present();
    fake.fails("the service went away");
    let error = collect(&index, &query("foo", None))
        .err()
        .unwrap_or_else(|| panic!("no error"));
    assert!(
        matches!(&error, Error::Extension { ext, .. } if *ext == ID),
        "{error}"
    );
    assert!(
        error.to_string().contains("the service went away"),
        "{error}"
    );

    // What the tool prints besides paths is not a hit.
    fake.prints(&backend::tests::noise());
    assert_eq!(
        collect(&index, &query("foo", None)).unwrap_or_else(|e| panic!("{e}")),
        Vec::<SearchHit>::new()
    );

    // An empty text is still a command, answered by the tool.
    fake.prints(&[]);
    assert_eq!(
        collect(&index, &query("", None)).unwrap_or_else(|e| panic!("{e}")),
        Vec::<SearchHit>::new()
    );
}

#[test]
fn the_hits_stop_at_the_cap() {
    if !rooted_paths_or_skip() {
        return;
    }
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let paths: Vec<std::path::PathBuf> = (0..MAX_HITS + 20)
        .map(|i| {
            let path = dir.path().join(format!("foo-{i:04}.txt"));
            fs::write(&path, b"x").unwrap_or_else(|e| panic!("{e}"));
            path
        })
        .collect();
    let (fake, index) = present();
    fake.prints(&backend::tests::output_for(&paths));
    let hits = collect(&index, &query("foo", None)).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(hits.len(), MAX_HITS);
}

#[test]
fn the_process_service_runs_a_real_command_and_streams_its_lines() {
    // The test binary itself lists its tests, one per line, on every OS.
    let exe = std::env::current_exe().unwrap_or_else(|e| panic!("{e}"));
    let exe = exe.to_string_lossy().into_owned();
    let command = Command::new(&exe, &["--list"]);
    let output = Process.output(&command).unwrap_or_else(|e| panic!("{e}"));
    assert!(
        output.contains("the_process_service_runs_a_real_command"),
        "{output}"
    );
    let lines: Vec<String> = ext::runtime::block_on(async {
        let mut stream = Process.stream(command, CancelToken::new());
        let mut lines = Vec::new();
        while let Some(batch) = stream.next().await {
            lines.extend(batch.unwrap_or_else(|e| panic!("{e}")));
        }
        lines
    });
    assert!(
        lines
            .iter()
            .any(|l| l.contains("the_process_service_runs_a_real_command")),
        "{lines:?}"
    );

    // A program that is not there: `output` says so, `stream` yields the
    // one error.
    let missing = Command::new("rick-no-such-tool-here", &[]);
    assert!(Process.output(&missing).is_err());
    let first =
        ext::runtime::block_on(async { Process.stream(missing, CancelToken::new()).next().await });
    assert!(
        matches!(first, Some(Err(Error::Extension { .. }))),
        "{first:?}"
    );

    // A cancelled stream ends.
    let cancel = CancelToken::new();
    cancel.cancel();
    let none = ext::runtime::block_on(async {
        Process
            .stream(Command::new(&exe, &["--list"]), cancel)
            .next()
            .await
    });
    assert!(none.is_none());
}

#[test]
fn the_extension_registers_one_index_for_its_platforms() {
    let mut registry = Registry::new();
    registry
        .load(&TrackerExtension::new())
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(registry.extensions(), &[ID]);
    assert_eq!(registry.points(), ext::Points::SEARCH_INDEX);
    assert_eq!(registry.manifests()[0].platforms, Platforms::LINUX);
    assert_eq!(registry.manifests()[0].name, "Tracker");
    let index = &registry.search_indexes()[0];
    assert_eq!(index.scope(), SearchScope::Everywhere);
    assert_eq!(index.id(), ID);
}
