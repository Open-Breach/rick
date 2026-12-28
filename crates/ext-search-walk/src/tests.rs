use std::fs;
use std::path::Path;
use std::time::{Duration, Instant, SystemTime};

use ext::{Filter, Query, QueryKind, Registry, SearchHit, SearchIndex, SearchScope};
use futures::StreamExt;
use types::{CancelToken, Error, Location, ProviderId};

use super::*;

fn nested(root: &Path, levels: usize) {
    let mut dir = root.to_path_buf();
    for level in 0..levels {
        dir.push(format!("level{level}"));
        fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
        fs::write(dir.join(format!("foo{level}.txt")), b"x").unwrap_or_else(|e| panic!("{e}"));
        fs::write(dir.join(format!("bar{level}.txt")), b"x").unwrap_or_else(|e| panic!("{e}"));
    }
    fs::create_dir_all(root.join("node_modules")).unwrap_or_else(|e| panic!("{e}"));
    fs::write(root.join("node_modules/foo-ignored.js"), b"x").unwrap_or_else(|e| panic!("{e}"));
    fs::write(root.join(".foo-hidden"), b"x").unwrap_or_else(|e| panic!("{e}"));
}

fn loc(path: &Path) -> Location {
    Location::new(PROVIDER_ID, sys::paths::from_path(path))
}

/// A name query under `root` with the pane's hidden toggle off and the
/// default ignore list.
fn query(root: &Path, text: &str) -> Query {
    Query {
        text: text.into(),
        root: Some(loc(root)),
        kind: QueryKind::Name,
        filters: vec![
            Filter::NoHidden,
            Filter::SkipNames(vec!["node_modules".into()]),
        ],
    }
}

/// Every hit of the query, and when the first batch arrived.
fn collect(q: &Query) -> (Option<Duration>, Vec<SearchHit>) {
    let started = Instant::now();
    ext::runtime::block_on(async {
        let mut stream = WalkIndex.query(q, CancelToken::new());
        let mut first_at = None;
        let mut found = Vec::new();
        while let Some(batch) = stream.next().await {
            first_at.get_or_insert_with(|| started.elapsed());
            found.extend(batch.unwrap_or_else(|e| panic!("{e}")));
        }
        (first_at, found)
    })
}

/// Two names of one file (hard links) are two hits: a list keeps one entry
/// for each id.
#[test]
fn each_name_of_a_file_is_a_hit_of_its_own() {
    if sys::fs::HAS_WINDOWS_LINKS {
        // Windows does not say that a file has other names.
        return;
    }
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let at = |name: &str| dir.path().join(name);
    fs::write(at("foo.txt"), b"x").unwrap_or_else(|e| panic!("{e}"));
    fs::create_dir(at("sub")).unwrap_or_else(|e| panic!("{e}"));
    fs::hard_link(at("foo.txt"), at("sub/foo.txt")).unwrap_or_else(|e| panic!("{e}"));
    let (_, found) = collect(&query(dir.path(), "foo"));
    let [one, other] = &found[..] else {
        panic!("{found:?}");
    };
    assert_ne!(one.entry.id, other.entry.id);
}

#[test]
fn matches_stream_with_their_full_path_and_the_ignore_list_holds() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    nested(dir.path(), 20);
    let root = loc(dir.path());
    let (first_at, found) = collect(&query(dir.path(), "FOO"));
    assert_eq!(found.len(), 20, "{found:?}");
    assert!(found.iter().all(|h| h.entry.name.starts_with("foo")));
    assert!(found.iter().all(|h| h.snippet.is_none()));
    assert!(
        found
            .iter()
            .all(|h| h.entry.path.as_bytes().starts_with(root.path.as_bytes()))
    );
    let deepest = found
        .iter()
        .find(|h| h.entry.name == "foo19.txt")
        .unwrap_or_else(|| panic!("deepest"));
    assert!(deepest.entry.path.to_string_lossy().contains("level19"));
    assert_eq!(deepest.entry.id.provider, PROVIDER_ID);
    assert!(
        first_at.is_some_and(|t| t < Duration::from_millis(100)),
        "first batch after {first_at:?}"
    );

    // Hidden on (no `NoHidden` filter), the dot-file joins; an empty text
    // matches nothing.
    let mut with_hidden = query(dir.path(), "foo");
    with_hidden.filters.retain(|f| *f != Filter::NoHidden);
    assert_eq!(collect(&with_hidden).1.len(), 21);
    let none = ext::runtime::block_on(async {
        WalkIndex
            .query(&query(dir.path(), ""), CancelToken::new())
            .next()
            .await
    });
    assert!(none.is_none());
}

#[test]
fn a_cancelled_search_ends_its_stream_and_a_missing_root_is_not_found() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    nested(dir.path(), 5);
    let cancel = CancelToken::new();
    cancel.cancel();
    let next = ext::runtime::block_on(async {
        WalkIndex
            .query(&query(dir.path(), "foo"), cancel)
            .next()
            .await
    });
    assert!(next.is_none());
    let missing = query(Path::new("/definitely/not/here"), "x");
    assert!(matches!(
        ext::runtime::block_on(async {
            WalkIndex.query(&missing, CancelToken::new()).next().await
        }),
        Some(Err(Error::NotFound))
    ));
}

#[test]
fn a_query_without_a_root_or_elsewhere_is_refused() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let first = |q: &Query| {
        ext::runtime::block_on(async { WalkIndex.query(q, CancelToken::new()).next().await })
    };
    let mut no_root = query(dir.path(), "x");
    no_root.root = None;
    assert!(matches!(first(&no_root), Some(Err(Error::Unsupported(_)))));
    let mut elsewhere = query(dir.path(), "x");
    elsewhere.root = Some(Location::new(ProviderId("archive"), "/a.zip"));
    assert!(matches!(
        first(&elsewhere),
        Some(Err(Error::Unsupported(_)))
    ));
}

#[test]
fn a_contents_query_finds_the_text_in_text_files_and_each_file_once() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let deep = dir.path().join("contracts").join("2026");
    fs::create_dir_all(&deep).unwrap_or_else(|e| panic!("{e}"));
    fs::create_dir_all(dir.path().join("node_modules")).unwrap_or_else(|e| panic!("{e}"));
    let write = |name: &str, bytes: &[u8]| {
        fs::write(dir.path().join(name), bytes).unwrap_or_else(|e| panic!("{e}"));
    };
    write(
        "contracts/2026/office.txt",
        b"The Notice Period is...\nnotice period",
    );
    write("notice period.txt", b"nothing of the kind");
    write("program.bin", b"\0\0notice period");
    write("empty.txt", b"");
    write("node_modules/skipped.txt", b"notice period");
    write(".hidden.txt", b"notice period");
    let huge = fs::File::create(dir.path().join("huge.txt")).unwrap_or_else(|e| panic!("{e}"));
    std::io::Write::write_all(&mut &huge, b"notice period").unwrap_or_else(|e| panic!("{e}"));
    huge.set_len(contents::MAX_SIZE + 1)
        .unwrap_or_else(|e| panic!("{e}"));

    let names = |kind: QueryKind, filters: Vec<Filter>| {
        let mut q = query(dir.path(), "notice PERIOD");
        q.kind = kind;
        q.filters.extend(filters);
        let mut names: Vec<String> = collect(&q).1.into_iter().map(|h| h.entry.name).collect();
        names.sort();
        names
    };
    assert_eq!(names(QueryKind::Content, Vec::new()), ["office.txt"]);
    assert_eq!(names(QueryKind::Name, Vec::new()), ["notice period.txt"]);
    assert_eq!(
        names(QueryKind::Both, Vec::new()),
        ["notice period.txt", "office.txt"]
    );
    assert_eq!(
        names(QueryKind::Content, vec![Filter::Extension("md".into())]),
        [] as [&str; 0]
    );

    let mut q = query(dir.path(), "notice period");
    q.kind = QueryKind::Content;
    let hit = collect(&q).1.remove(0).entry;
    assert_eq!(
        hit.path,
        loc(&deep.join("office.txt")).path,
        "its full path"
    );
}

/// The hits come while the walk goes on, and a cancel ends it.
#[test]
fn a_contents_query_streams_and_stops_when_cancelled() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    for i in 0..2000 {
        fs::write(dir.path().join(format!("{i}.txt")), "a needle here")
            .unwrap_or_else(|e| panic!("{e}"));
    }
    let mut q = query(dir.path(), "needle");
    q.kind = QueryKind::Content;
    let cancel = CancelToken::new();
    ext::runtime::block_on(async {
        let mut stream = WalkIndex.query(&q, cancel.clone());
        let first = stream.next().await;
        assert!(matches!(first, Some(Ok(batch)) if !batch.is_empty()));
        cancel.cancel();
        assert!(stream.next().await.is_none(), "cancelled");
    });
    assert_eq!(collect(&q).1.len(), 2000);
}

#[test]
fn the_other_filters_narrow_what_the_walk_reports() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    fs::write(dir.path().join("a-small.txt"), b"x").unwrap_or_else(|e| panic!("{e}"));
    fs::write(dir.path().join("a-large.txt"), vec![0; 4096]).unwrap_or_else(|e| panic!("{e}"));
    fs::write(dir.path().join("a-other.md"), b"xx").unwrap_or_else(|e| panic!("{e}"));
    let names = |filters: Vec<Filter>| {
        let mut q = query(dir.path(), "a-");
        q.filters = filters;
        let mut names: Vec<String> = collect(&q).1.into_iter().map(|h| h.entry.name).collect();
        names.sort();
        names
    };
    assert_eq!(
        names(Vec::new()),
        ["a-large.txt", "a-other.md", "a-small.txt"]
    );
    assert_eq!(
        names(vec![Filter::Extension("TXT".into())]),
        ["a-large.txt", "a-small.txt"]
    );
    assert_eq!(names(vec![Filter::MinSize(100)]), ["a-large.txt"]);
    assert_eq!(
        names(vec![Filter::MaxSize(2)]),
        ["a-other.md", "a-small.txt"]
    );
    assert_eq!(
        names(vec![Filter::ModifiedAfter(SystemTime::UNIX_EPOCH)]).len(),
        3
    );
    assert_eq!(
        names(vec![Filter::ModifiedBefore(SystemTime::UNIX_EPOCH)]),
        Vec::<String>::new()
    );
    assert_eq!(
        names(vec![
            Filter::Extension("txt".into()),
            Filter::MinSize(100),
            Filter::MaxSize(2)
        ]),
        [] as [&str; 0],
        "all filters must hold"
    );
}

#[test]
fn the_extension_registers_one_index_scoped_under_the_local_root() {
    let mut registry = Registry::new();
    registry
        .load(&WalkExtension::new())
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(registry.extensions(), &[ID]);
    assert_eq!(registry.points(), ext::Points::SEARCH_INDEX);
    let index = &registry.search_indexes()[0];
    assert_eq!(index.id(), ID);
    assert_eq!(index.availability(), ext::Availability::Enabled);
    let scope = index.scope();
    assert_eq!(
        scope,
        SearchScope::Under(Location::new(PROVIDER_ID, types::VPath::new()))
    );
    // The scope covers any local location and no other provider's.
    assert!(scope.covers(&Location::new(PROVIDER_ID, "/home/me")));
    assert!(scope.covers(&Location::new(PROVIDER_ID, "C:\\Users\\me")));
    assert!(!scope.covers(&Location::new(ProviderId("archive"), "/a.zip")));
    assert!(SearchScope::Everywhere.covers(&Location::new(ProviderId("archive"), "/a.zip")));
    let under_home = SearchScope::Under(Location::new(PROVIDER_ID, "/home/me"));
    assert!(under_home.covers(&Location::new(PROVIDER_ID, "/home/me/docs")));
    assert!(!under_home.covers(&Location::new(PROVIDER_ID, "/home/meow")));
    assert!(!under_home.covers(&Location::new(PROVIDER_ID, "/tmp")));
}
