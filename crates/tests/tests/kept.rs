//! Every new Rick loads and uses the plugins of earlier ones
//! (specs/plugin-boundary.md §8, issue 394).
//!
//! `.github/kept-plugins.txt` names them and
//! `.github/scripts/kept-plugins.sh` lays them out, a folder for each line;
//! nothing here touches them. CI does that in tier 2, on every platform:
//!
//! ```text
//! RICK_KEPT_PLUGINS="$(.github/scripts/kept-plugins.sh)" \
//!     cargo test -p tests --test main -- kept::
//! ```
//!
//! A plugin that loads has its manifest read and what it registers taken.
//! Then one of each kind does its work: a previewer shows a file, a provider
//! lists and reads a folder, a search index finds something, a decorator
//! marks a row and an action runs. What they give is compared with the
//! file, not with the plugin of today, which may say more.

use std::collections::BTreeSet;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ext::{Extension, Frame, ListOptions, Query, QueryKind};
use futures::StreamExt as _;
use platform::Fake;
use plugins_native::{Host, PluginStatus};
use tests::local;
use types::{CancelToken, Location, ProviderId};

use crate::boundary::{REQUEST, compiler, install_library, library, load, preview, registry};

fn ok<T, E: std::fmt::Display>(result: Result<T, E>) -> T {
    result.unwrap_or_else(|e| panic!("{e}"))
}

/// The list of the plugins that are kept: protocol, kind and which.
fn listed() -> Vec<(u32, String, String)> {
    let list = include_str!("../../../.github/kept-plugins.txt").lines();
    let lines = list.filter(|line| !line.is_empty() && !line.starts_with('#'));
    lines
        .map(|line| {
            let mut words = line.split(' ').map(str::to_owned);
            let mut next = || words.next().unwrap_or_else(|| panic!("{line}"));
            (ok(next().parse()), next(), next())
        })
        .collect()
}

#[test]
fn a_plugin_of_every_protocol_that_is_served_is_kept() {
    use plugin_abi::contract::{PROTOCOL, PROTOCOL_MIN};
    let kept: BTreeSet<u32> = listed().into_iter().map(|line| line.0).collect();
    // The newest may be in no commit yet.
    let served: BTreeSet<u32> = (PROTOCOL_MIN..PROTOCOL).collect();
    assert!(kept.is_superset(&served), "{kept:?}");
    assert!(kept.iter().all(|p| (PROTOCOL_MIN..=PROTOCOL).contains(p)));
}

#[test]
fn the_plugins_of_earlier_ricks_load_and_work() {
    let Some(sets) = std::env::var_os("RICK_KEPT_PLUGINS").map(PathBuf::from) else {
        eprintln!("RICK_KEPT_PLUGINS is not set; the check is not run here");
        return;
    };
    let mut used = BTreeSet::new();
    for (protocol, kind, which) in listed() {
        let set = sets.join(format!("{protocol}-{which}"));
        let built = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let mut folder = set.clone();
        if kind == "commit" {
            for library in ok(fs::read_dir(&set)) {
                install_library(built.path(), &ok(library).path());
            }
            folder = built.path().to_owned();
        }
        let host = load(&folder);
        for plugin in host.plugins() {
            assert_eq!(
                plugin.status,
                PluginStatus::Loaded,
                "{which}: {}",
                plugin.id
            );
        }
        for plugin in host.loaded() {
            let (spoken, _) = plugin.protocols();
            let id = plugin.manifest().id.0;
            assert!(spoken <= protocol, "{which}: {id}");
            println!("{which}: {id} loaded");
            match id {
                "preview-hex" => shows(&host),
                "vfs-archive" => lists_and_reads(&host),
                "search-walk" => finds(&host),
                "git" => marks_and_runs(&host, plugin.clone()),
                _ => continue,
            }
            println!("{which}: {id} used");
            used.insert(id);
        }
    }
    let all = ["git", "preview-hex", "search-walk", "vfs-archive"];
    assert_eq!(used, BTreeSet::from(all));
}

/// Of the plugins that are built from a commit, one is from another
/// compiler: that is what the C interface is for.
#[test]
fn a_kept_plugin_is_of_another_compiler() {
    let Some(sets) = std::env::var_os("RICK_KEPT_PLUGINS").map(PathBuf::from) else {
        return;
    };
    let ours = compiler(library("ext_preview_hex"));
    let of = |(protocol, _, which): (u32, String, String)| {
        let files = ok(fs::read_dir(sets.join(format!("{protocol}-{which}"))));
        files.map(|file| ok(file).path()).collect::<Vec<_>>()
    };
    let mut libraries = listed()
        .into_iter()
        .filter(|line| line.1 == "commit")
        .flat_map(of);
    assert!(libraries.any(|library| compiler(&library) != ours));
}

/// The previewer shows the bytes of a file.
fn shows(host: &Host) {
    let registry = registry(host, "preview-hex");
    let dir = ok(tempfile::tempdir());
    let file = dir.path().join("file");
    ok(fs::write(&file, "kept plugin"));
    let mut doc = ok(runtime::block_on(preview(
        &*registry.previewers()[0],
        &file,
    )));
    let Frame::Text(frame) = ok(doc.render(0, REQUEST)) else {
        panic!("no text");
    };
    assert!(frame.text.contains("6b 65 70 74"), "{}", frame.text);
    let rows: usize = doc.sections().iter().map(|s| s.rows.len()).sum();
    assert!(rows > 0, "no information");
    let missing = runtime::block_on(preview(&*registry.previewers()[0], &dir.path().join("no")));
    assert!(matches!(missing, Err(types::Error::NotFound)));
}

/// The provider lists the folder of an archive and reads a file in it.
fn lists_and_reads(host: &Host) {
    let registry = registry(host, "vfs-archive");
    let provider = &registry.providers()[0];
    let dir = ok(tempfile::tempdir());
    let archive = dir.path().join("made.zip");
    let mut zip = zip::ZipWriter::new(ok(fs::File::create(&archive)));
    ok(zip.start_file("folder/kept.txt", zip::write::SimpleFileOptions::default()));
    ok(zip.write_all(b"kept plugin"));
    ok(zip.finish());

    let root = platform::paths::from_path(&archive);
    let within = |inner: &str| Location::new(ProviderId::ARCHIVE, root.join(inner.as_bytes()));
    let list = |at: &Location| {
        let batches = provider.list(at, ListOptions::default(), CancelToken::new());
        let batches = runtime::block_on(batches.collect::<Vec<_>>());
        let entries = batches.into_iter().flat_map(ok);
        entries.map(|e| (e.name, e.size)).collect::<Vec<_>>()
    };
    assert_eq!(
        list(&Location::new(ProviderId::ARCHIVE, root.clone()))[0].0,
        "folder"
    );
    assert_eq!(list(&within("folder")), [("kept.txt".to_owned(), Some(11))]);
    let file = within("folder/kept.txt");
    let cancel = CancelToken::new();
    let read = ext::read_bytes(&**provider, &file, None, &cancel);
    assert_eq!(ok(runtime::block_on(read)), b"kept plugin");
}

/// The index finds a file by its name.
fn finds(host: &Host) {
    let registry = registry(host, "search-walk");
    let dir = ok(tempfile::tempdir());
    ok(fs::create_dir(dir.path().join("folder")));
    ok(fs::write(dir.path().join("folder/kept.txt"), "kept plugin"));
    let query = Query {
        text: "kept".to_owned(),
        root: Some(local(dir.path())),
        kind: QueryKind::Name,
        filters: Vec::new(),
    };
    let batches = registry.search_indexes()[0].query(&query, CancelToken::new());
    let batches = runtime::block_on(batches.collect::<Vec<_>>());
    let hits = batches.into_iter().flat_map(ok);
    let names: Vec<String> = hits.map(|hit| hit.entry.name).collect();
    assert_eq!(names, ["kept.txt"]);
}

/// The decorator marks a changed file, and the action commits it, in a
/// window of Rick.
fn marks_and_runs(host: &Host, plugin: Arc<dyn Extension>) {
    let registry = registry(host, "git");
    let columns = registry.decorators()[0].columns();
    let ids: Vec<&str> = columns.iter().map(|column| column.id.0).collect();
    assert_eq!(ids, [ext_git::STATUS_COLUMN.0]);
    let ids: BTreeSet<&str> = registry.actions().iter().map(|a| a.id().0).collect();
    assert!(ids.contains("git.commit"), "{ids:?}");
    let dir = ok(tempfile::tempdir());
    let kept: &Path = &dir.path().join("kept.txt");
    ok(fs::write(kept, "one\n"));
    crate::git::init_repo(dir.path());
    ok(fs::write(kept, "two\n"));
    let fake = Arc::new(ok(Fake::new()));
    let mut window = crate::git::Driver::with(dir.path(), &fake, plugin);
    assert_eq!(window.status_text("kept.txt").as_deref(), Some("Modified"));
    window.commit(&["kept.txt"], "second");
    assert_eq!(window.status_text("kept.txt").as_deref(), Some(""));
    let log = crate::git::git(dir.path(), &["log", "--format=%s"]);
    assert_eq!(log.lines().next(), Some("second"));
}

/// The Linux package of a plugin asks for the first Rick that speaks the
/// oldest protocol the plugin does, or any later one. A plugin says that
/// protocol in its manifest, `PROTOCOL_MIN` where it says none, so the
/// release's call has to follow.
#[test]
fn the_linux_packages_ask_for_the_first_rick_of_the_plugins_protocol() {
    // A line for each new protocol: the release of Rick that brought it.
    let first = [(1, "0.7.0"), (2, "0.7.0")];
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let read = |path: &str| ok(fs::read_to_string(root.join(path)));
    let number = |text: &str, before: &str| -> Option<u32> {
        let (_, after) = text.split_once(before)?;
        let end = after.find(|c: char| !c.is_ascii_digit())?;
        after[..end].parse().ok()
    };
    let contract = read("crates/plugin-abi/src/contract.rs");
    let oldest = number(&contract, "const PROTOCOL_MIN: u32 = ")
        .unwrap_or_else(|| panic!("contract.rs has no PROTOCOL_MIN"));

    let workflow = read(".github/workflows/release.yml");
    let (_, list) = workflow
        .split_once("      plugins: |\n")
        .unwrap_or_else(|| panic!("release.yml has no list of plugin packages"));
    let end = list.find("\n        ]\n").map_or(list.len(), |at| at + 10);
    let list: Vec<serde_json::Value> = ok(serde_json::from_str(&list[..end]));
    assert!(!list.is_empty(), "release.yml names no plugin package");
    for plugin in &list {
        let id = plugin["id"].as_str().unwrap_or_default();
        let source = read(&format!("crates/ext-{id}/src/lib.rs"));
        let protocol = number(&source, "protocol_min = ").unwrap_or(oldest);
        let rick = first
            .iter()
            .find_map(|(of, rick)| (*of == protocol).then_some(*rick));
        assert!(
            rick.is_some(),
            "no release is named for protocol {protocol}"
        );
        assert_eq!(plugin["app-min"].as_str(), rick, "app-min of {id}");
    }
}
