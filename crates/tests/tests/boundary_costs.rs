//! What the C interface costs (specs/plugin-boundary.md §10, issue 392):
//! the measurements of the gate, with the probe in the place of the plugins
//! that have not moved.
//!
//! Each timing is of what Rick calls, so of the adapter and the SDK with
//! the interface between them. What the same code takes when it is asked
//! directly is printed beside it.

use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use ext::{
    Action, ActionOutcome, Console, DecorateCtx, Decorator, Frame, JobRunner, ListOptions,
    PreviewDoc, Provider, RenderRequest, View, WriteOptions,
};
use futures::StreamExt as _;
use plugin_abi::contract::BATCH;
use plugin_probe::drawer::{self, Drawer};
use plugin_probe::stand_in::{Badges, Film, Folders, Grid, Many, entry};
use plugins_native::MANIFEST_FILE;
use tests::bench::{median, note, record, runs};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use types::{CancelToken, Entry, Location};

use crate::boundary::{User, action, at, ctx, host, library, preview, registry};
use crate::plugins::shared_library_of;
use crate::startup::{install_the_default_set, run};

/// How often a call that takes microseconds is made for one sample.
const CALLS: usize = 101;

/// The median time of many calls of `call`. What `before` does and the
/// `check` of what comes back are not timed.
fn time<T>(before: impl Fn(), mut call: impl FnMut() -> T, check: impl Fn(T)) -> Duration {
    let times: Vec<_> = (0..CALLS)
        .map(|_| {
            before();
            let started = Instant::now();
            let answer = call();
            let took = started.elapsed();
            check(answer);
            took
        })
        .collect();
    median(&times)
}

/// Lists 200,000 entries: the time to the first batch and to the end.
fn list(provider: &dyn Provider) -> [Duration; 2] {
    const COUNT: usize = 200_000;
    let started = Instant::now();
    let mut stream = provider.list(
        &at(&format!("/n/{COUNT}")),
        ListOptions::default(),
        CancelToken::new(),
    );
    runtime::block_on(async {
        let mut batches = Vec::new();
        let mut first = None;
        while let Some(batch) = stream.next().await {
            first.get_or_insert_with(|| started.elapsed());
            batches.push(batch.unwrap_or_else(|e| panic!("{e}")));
        }
        let all = started.elapsed();
        assert_eq!(batches.iter().map(Vec::len).sum::<usize>(), COUNT);
        [first.unwrap_or(all), all]
    })
}

#[test]
#[ignore = "timing; run with --ignored in release"]
fn a_large_folder_of_a_plugin() {
    let (_dir, host) = host();
    let registry = registry(&host, "probe");
    let (mut firsts, mut more) = (Vec::new(), Vec::new());
    for _ in 0..runs() {
        let [first, all] = list(&*registry.providers()[0]);
        let [direct_first, direct] = list(&Folders);
        println!(
            "200k entries: first {first:?}, all {all:?}; directly {direct_first:?}, {direct:?}"
        );
        firsts.push(first);
        more.push(all.saturating_sub(direct));
    }
    record("boundary-listing-first", &firsts);
    record("boundary-listing", &more);
}

/// Writes 1 GiB to `provider`, which throws it away, and reads as much from
/// it, a MiB at a time, as Rick copies files.
fn bytes(provider: &dyn Provider) -> [Duration; 2] {
    const MIB: usize = 1024 * 1024;
    const COUNT: usize = 1024;
    let lies_at = |path: &str| Location::new(drawer::PROVIDER, path);
    let mut buffer = vec![1; MIB];
    runtime::block_on(async {
        let nowhere = lies_at(drawer::NOWHERE);
        let started = Instant::now();
        let writer = provider.open_write(&nowhere, WriteOptions::default());
        let mut writer = writer.await.unwrap_or_else(|e| panic!("{e}"));
        for _ in 0..COUNT {
            let written = writer.write_all(&buffer).await;
            written.unwrap_or_else(|e| panic!("{e}"));
        }
        writer.shutdown().await.unwrap_or_else(|e| panic!("{e}"));
        let written = started.elapsed();

        let zeros = lies_at(&format!("/zeros/{}", MIB * COUNT));
        let started = Instant::now();
        let reader = provider.open_read(&zeros).await;
        let mut reader = reader.unwrap_or_else(|e| panic!("{e}"));
        let mut all = 0;
        loop {
            let read = reader.read(&mut buffer).await;
            match read.unwrap_or_else(|e| panic!("{e}")) {
                0 => break,
                read => all += read,
            }
        }
        assert_eq!(all, MIB * COUNT);
        [written, started.elapsed()]
    })
}

#[test]
#[ignore = "timing; run with --ignored in release"]
fn a_large_file_written_to_a_plugin_and_read_from_it() {
    let (_dir, host) = host();
    let registry = registry(&host, "probe");
    let mut there = registry.providers().iter();
    let there = there.find(|p| p.id() == drawer::PROVIDER);
    let there = there.unwrap_or_else(|| panic!("no drawer"));
    let (mut writes, mut reads) = (Vec::new(), Vec::new());
    for _ in 0..runs() {
        let [write, read] = bytes(&**there);
        let [direct_write, direct_read] = bytes(&Drawer::default());
        println!(
            "1 GiB: written {write:?}, directly {direct_write:?}; \
             read {read:?}, directly {direct_read:?}"
        );
        writes.push(write.saturating_sub(direct_write));
        reads.push(read.saturating_sub(direct_read));
    }
    note("boundary-write", &writes);
    note("boundary-read", &reads);
}

#[test]
#[ignore = "timing; run with --ignored in release"]
fn the_menu_of_a_plugin_for_a_large_selection() {
    let (_dir, host) = host();
    let registry = registry(&host, "probe");
    let there: Vec<_> = registry
        .actions()
        .iter()
        .filter(|a| a.id().0.starts_with("probe.many."))
        .cloned()
        .collect();
    let here: Vec<Arc<dyn Action>> = Many::all().map(|a| Arc::new(a) as _).collect();
    let ctx = ctx(10_000);
    let ask = |actions: &[Arc<dyn Action>]| {
        let check = |answers: Vec<_>| assert_eq!(answers.len(), 100);
        time(|| (), || ext::availabilities(actions, &ctx), check)
    };
    let samples: Vec<_> = (0..runs()).map(|_| ask(&there)).collect();
    println!(
        "100 actions, 10,000 selected: {samples:?}; directly {:?}",
        ask(&here)
    );
    record("boundary-menu", &samples);
}

#[test]
#[ignore = "timing; run with --ignored in release"]
fn a_piece_of_entries_decorated_by_a_plugin() {
    let (_dir, host) = host();
    let registry = registry(&host, "probe");
    let there = &registry.decorators()[0];
    let decorate = |decorator: &dyn Decorator, entries: &[Entry]| {
        let later = Arc::new(Mutex::new(0));
        let published = Arc::clone(&later);
        let ctx = DecorateCtx::new(at("/"), CancelToken::new(), JobRunner::new(), move |some| {
            *later.lock().unwrap_or_else(PoisonError::into_inner) += some.len();
        });
        let started = Instant::now();
        let now = decorator.decorate(entries, &ctx);
        let took = started.elapsed();
        assert_eq!(now.len(), entries.len());
        // Let the job of this one end before the next is timed.
        let deadline = Instant::now() + Duration::from_secs(30);
        while *published.lock().unwrap_or_else(PoisonError::into_inner) < entries.len() / 2 {
            assert!(Instant::now() < deadline, "not all decorated");
            std::thread::sleep(Duration::from_micros(100));
        }
        took
    };
    let entries: Vec<Entry> = (0..200_000).map(entry).collect();
    let piece = |decorator: &dyn Decorator| {
        let times: Vec<_> = (0..CALLS)
            .map(|_| decorate(decorator, &entries[..BATCH]))
            .collect();
        median(&times)
    };
    let samples: Vec<_> = (0..runs()).map(|_| piece(&**there)).collect();
    println!(
        "{BATCH} entries: {samples:?}; directly {:?}",
        piece(&Badges)
    );
    // What the application does today when a listing is sorted or decorated
    // again: every entry in one call.
    println!(
        "200,000 entries: {:?}; directly {:?}",
        decorate(&**there, &entries),
        decorate(&Badges, &entries)
    );
    record("boundary-decorate", &samples);
}

#[test]
#[ignore = "timing; run with --ignored in release"]
fn a_terminal_of_a_plugin_redrawn() {
    let (_dir, host) = host();
    let registry = registry(&host, "probe");
    let open = action(&registry, "probe.console");
    let outcome = open.run(ctx(0), &JobRunner::new(), &User::default());
    let Ok(ActionOutcome::View(View::Console(there))) = outcome else {
        panic!("{outcome:?}");
    };
    let draw = |console: &dyn Console| {
        // Something is printed before every frame: a screen that did not
        // change is not asked for again.
        let print = || console.write(b"x");
        let ask = || {
            let (_, status) = (console.generation(), console.exit_status());
            (status, console.screen(0))
        };
        time(print, ask, |(_, screen)| {
            assert_eq!(screen.cells.len(), 200 * 50);
        })
    };
    let samples: Vec<_> = (0..runs()).map(|_| draw(&*there)).collect();
    println!(
        "200 x 50 cells: {samples:?}; directly {:?}",
        draw(&Grid::default())
    );
    record("boundary-console", &samples);
}

#[test]
#[ignore = "timing; run with --ignored in release"]
fn a_video_frame_of_a_plugin() {
    let (_dir, host) = host();
    let registry = registry(&host, "probe");
    let there = runtime::block_on(preview(&*registry.previewers()[1], Path::new("/x.film")));
    let mut there = there.unwrap_or_else(|e| panic!("{e}"));
    let request = RenderRequest {
        width: 1920,
        height: 1080,
        scale: 1.0,
        dark: false,
    };
    let draw = |doc: &mut dyn PreviewDoc| {
        let check = |frame| {
            let Ok(Frame::Rgba { data, .. }) = frame else {
                panic!("{frame:?}");
            };
            assert_eq!((data.len(), data[data.len() - 1]), (1920 * 1080 * 4, 127));
        };
        time(|| (), || doc.render(0, request), check)
    };
    let samples: Vec<_> = (0..runs()).map(|_| draw(&mut *there)).collect();
    println!(
        "1920 x 1080: {samples:?}; directly {:?}",
        draw(&mut Film::default())
    );
    record("boundary-video", &samples);
}

/// Installs `count` copies of the probe `library`, each with an id of its
/// own written over the one it was built with. Returns the ids.
fn install_probes(plugins: &Path, library: &Path, count: usize) -> Vec<String> {
    let bytes = std::fs::read(library).unwrap_or_else(|e| panic!("{e}"));
    let mark = format!("{}probe ", plugin_probe::OWN_ID_MARK);
    let found: Vec<usize> = bytes
        .windows(mark.len())
        .enumerate()
        .filter_map(|(at, w)| (w == mark.as_bytes()).then_some(at))
        .collect();
    assert_eq!(found.len(), 1, "{}", library.display());
    let own = found[0] + plugin_probe::OWN_ID_MARK.len();
    // Made from the first copy and the same for all but the id.
    let mut manifest: Option<String> = None;
    let first = "probe-01";
    (1..=count)
        .map(|n| {
            let id = format!("probe-{n:02}");
            let dir = plugins.join(&id);
            let mut bytes = bytes.clone();
            bytes[own..own + id.len()].copy_from_slice(id.as_bytes());
            let file = dir.join(library.file_name().unwrap_or_default());
            std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
            std::fs::write(&file, bytes).unwrap_or_else(|e| panic!("{e}"));
            if std::env::consts::OS == "macos" {
                // The system runs no library whose signature is of other
                // bytes.
                let signed = std::process::Command::new("codesign")
                    .args(["--force", "--sign", "-"])
                    .arg(&file)
                    .status();
                assert!(signed.is_ok_and(|status| status.success()));
            }
            let path = dir.join(MANIFEST_FILE);
            let manifest = manifest.get_or_insert_with(|| {
                let toml = plugins_native::describe(&file).unwrap_or_else(|e| panic!("{e}"));
                assert_eq!(toml.id, first);
                toml.write(&path).unwrap_or_else(|e| panic!("{e}"));
                std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{e}"))
            });
            std::fs::write(&path, manifest.replace(first, &id)).unwrap_or_else(|e| panic!("{e}"));
            id
        })
        .collect()
}

/// The probes behind the interface and the ones that are not, as many as
/// `count`, in `plugins`.
fn both_kinds(
    plugins: &Path,
    count: usize,
) -> [(&'static str, std::path::PathBuf, Vec<String>); 2] {
    let old = shared_library_of("plugin_probe");
    [("old", old.as_path()), ("new", library("plugin_probe"))].map(|(kind, library)| {
        let dir = plugins.join(kind);
        let ids = install_probes(&dir, library, count);
        (kind, dir, ids)
    })
}

/// The measured starts load what they say, of both kinds, in every mode.
#[test]
fn a_start_with_many_probes_loads_them_all() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    for (_, plugins, ids) in both_kinds(dir.path(), 2) {
        for mode in [None, Some("late")] {
            // Which plugins are there is checked in it.
            let (times, _) = run(&plugins, dir.path(), dir.path(), &ids, mode);
            assert!(times[1] > Duration::ZERO);
        }
    }
}

/// A start with as many probes as the default set has plugins, of the old
/// kind and the new, loaded before the window and beside it; then what they
/// hold in memory, what an idle one takes of the processor, and the size of
/// the files.
#[test]
#[ignore = "timing; run with --ignored in release"]
fn starts_with_as_many_probes_as_the_default_set_has_plugins() {
    let fixture = tests::fixture::generate(100, 3).unwrap_or_else(|e| panic!("{e}"));
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let count = install_the_default_set(&dir.path().join("default")).len();
    let none = dir.path().join("none");
    let run =
        |plugins: &Path, ids: &[String], mode| run(plugins, fixture.root(), dir.path(), ids, mode);
    let kinds = both_kinds(dir.path(), count);
    let (memory_without, cpu) = run(&none, &[], Some("idle")).1.unwrap_or_default();
    println!("MEASURED no plugins: {cpu:?} of processor time in 5 s of doing nothing");
    for (kind, plugins, ids) in &kinds {
        // The system looks at a new library once.
        let (first, _) = run(plugins, ids, None);
        println!("{count} probes, {kind} kind, the first start: {first:?}");
        let (mut before, mut shown, mut all) = (Vec::new(), Vec::new(), Vec::new());
        for _ in 0..runs() {
            let (times, _) = run(plugins, ids, None);
            println!("{count} probes, {kind} kind, before the window: {times:?}");
            before.push(times.iter().sum());
            let (times, _) = run(plugins, ids, Some("late"));
            println!("{count} probes, {kind} kind, beside the window: {times:?}");
            shown.push(times[0]);
            all.push(times[1]);
        }
        note(&format!("probes-{kind}"), &before);
        note(&format!("probes-{kind}-late-window"), &shown);
        note(&format!("probes-{kind}-late-all"), &all);

        let (memory, cpu) = run(plugins, ids, Some("idle")).1.unwrap_or_default();
        let each = memory.saturating_sub(memory_without) / count as u64;
        println!(
            "MEASURED {count} probes, {kind} kind: {} KB of memory each ({memory} bytes with \
             them, {memory_without} without), {cpu:?} of processor time in 5 s of doing nothing",
            each / 1024
        );
    }
    let size = |path: &Path| std::fs::metadata(path).map_or(0, |m| m.len());
    let stems = ["ext_preview_hex", "plugin_probe"];
    let old = stems.map(|stem| size(&shared_library_of(stem)));
    let new = stems.map(|stem| size(library(stem)));
    println!("MEASURED size of the files, hex and probe: old kind {old:?}, new kind {new:?} bytes");
}
