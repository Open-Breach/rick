//! The ZFS section of the info panel.

use std::sync::Arc;
use std::time::Duration;

use ext::{DecorateCtx, Decorator, JobRunner};
use runtime::JobEvent;
use types::{CancelToken, Location};

use super::*;
use crate::actions::local;
use crate::decorator::ZfsDecorator;
use crate::props::{PROPERTIES, get_args};
use crate::zfs::Output;

fn script_properties(fx: &Fixture) {
    let args = get_args(&PROPERTIES, "tank/home");
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    fx.zfs.on(
        &args,
        Output::ok(
            "guid\t2701085171283325975\t-\ncompression\tzstd\tinherited from tank\nencryption\toff\tdefault\nkeystatus\t-\t-\n",
        ),
    );
}

fn decorate(decorator: &ZfsDecorator, at: Location, entries: &[types::Entry]) {
    let (jobs, mut events) = JobRunner::with_events();
    let ctx = DecorateCtx::new(at, CancelToken::new(), jobs, |_| {});
    assert!(
        decorator.decorate(entries, &ctx).is_empty(),
        "no decorations"
    );
    runtime::block_on(async {
        loop {
            match tokio::time::timeout(Duration::from_secs(30), events.recv()).await {
                Ok(Some(JobEvent::Finished { result, .. })) => {
                    assert!(result.is_ok(), "{result:?}");
                    return;
                }
                Ok(Some(_)) => {}
                other => panic!("no read: {other:?}"),
            }
        }
    });
}

#[test]
fn the_section_shows_the_dataset_its_snapshots_and_properties() {
    let fx = Fixture::new();
    script_properties(&fx);
    let decorator = ZfsDecorator::new(Arc::clone(&fx.datasets));
    let folder = local(&fx.home().join("ann/docs"));
    assert!(decorator.applies_to(&folder));
    assert_eq!(decorator.columns().len(), 0);
    let file = live_entry(&fx.home().join("ann/docs/report.txt"));

    // Before the read: the dataset and a loading row.
    let before = decorator
        .panel(&file)
        .unwrap_or_else(|| panic!("no section"));
    assert_eq!(before.title, "ZFS");
    assert_eq!(
        before.rows[0],
        ("Dataset".to_owned(), "tank/home".to_owned())
    );
    assert_eq!(before.rows[1].0, "Loading…");

    decorate(&decorator, folder, std::slice::from_ref(&file));
    // The same read found the newest snapshot holding the folder, which
    // *Browse snapshots* asks for without reading.
    assert_eq!(
        fx.datasets
            .cached_holding("tank/home", std::path::Path::new("ann/docs")),
        Some(Some("b".to_owned()))
    );
    let after = decorator
        .panel(&file)
        .unwrap_or_else(|| panic!("no section"));
    let row = |label: &str| {
        after
            .rows
            .iter()
            .find(|(l, _)| l == label)
            .map(|(_, v)| v.clone())
    };
    assert_eq!(row("Dataset").as_deref(), Some("tank/home"));
    assert_eq!(row("Snapshots").as_deref(), Some("2"));
    assert!(
        row("Newest snapshot").is_some_and(|v| v.starts_with("b (")),
        "{after:?}"
    );
    assert_eq!(row("guid").as_deref(), Some("2701085171283325975"));
    assert_eq!(
        row("compression · inherited from tank").as_deref(),
        Some("zstd")
    );
    assert_eq!(row("encryption · default").as_deref(), Some("off"));
    assert!(!after.rows.iter().any(|(l, _)| l.starts_with("keystatus")));
    // The order of the fixed list.
    let labels: Vec<&str> = after.rows.iter().map(|(l, _)| l.as_str()).collect();
    let guid = labels.iter().position(|l| *l == "guid");
    let compression = labels.iter().position(|l| l.starts_with("compression"));
    assert!(guid < compression, "{labels:?}");
}

#[test]
fn an_entry_outside_a_dataset_has_no_section() {
    let fx = Fixture::new();
    let decorator = ZfsDecorator::new(Arc::clone(&fx.datasets));
    let outside = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let file = outside.path().join("x.txt");
    write(&file, "x");
    assert!(decorator.panel(&live_entry(&file)).is_none());
    assert!(!decorator.applies_to(&local(outside.path())));
    // Snapshot entries are the provider's, not live: no section either.
    let provider = fx.provider();
    let snap = zfs_entry(
        &provider,
        &crate::provider::snapshot_location("tank/home", "b", std::path::Path::new("ann/old.txt")),
    );
    assert!(decorator.panel(&snap).is_none());
}

#[test]
fn without_zfs_nothing_appears() {
    let datasets = Arc::new(crate::datasets::Datasets::new(Arc::new(
        crate::zfs::ScriptedZfs::missing(),
    )));
    let _ = datasets.filesystems();
    let decorator = ZfsDecorator::new(datasets);
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    write(&dir.path().join("x"), "x");
    assert!(!decorator.applies_to(&local(dir.path())));
    assert!(
        decorator
            .panel(&live_entry(&dir.path().join("x")))
            .is_none()
    );
}

/// What a user of the decorator hears and asks, as Rick does.
struct Follows {
    decorator: ZfsDecorator,
    told: Arc<std::sync::atomic::AtomicUsize>,
}

impl Follows {
    fn new(datasets: &Arc<Datasets>) -> Self {
        let decorator = ZfsDecorator::new(Arc::clone(datasets));
        let told = Arc::<std::sync::atomic::AtomicUsize>::default();
        let count = Arc::clone(&told);
        decorator.on_change(Arc::new(move || {
            count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }));
        Self { decorator, told }
    }

    fn told(&self) -> usize {
        self.told.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn rows(&self, entry: &Entry) -> Vec<(String, String)> {
        let panel = self.decorator.panel(entry);
        panel.unwrap_or_else(|| panic!("no section")).rows
    }

    /// The panel's rows once `done` holds for them, asked for only when it
    /// was told that they changed: whoever keeps a panel does the same.
    fn rows_when(
        &self,
        entry: &Entry,
        done: impl Fn(&[(String, String)]) -> bool,
    ) -> Vec<(String, String)> {
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        let (mut told, mut rows) = (self.told(), self.rows(entry));
        while !done(&rows) {
            assert!(std::time::Instant::now() < deadline, "{rows:?}");
            std::thread::sleep(Duration::from_millis(5));
            if self.told() != told {
                told = self.told();
                rows = self.rows(entry);
            }
        }
        rows
    }
}

fn row<'a>(rows: &'a [(String, String)], label: &str) -> Option<&'a str> {
    let found = rows.iter().find(|(l, _)| l == label);
    found.map(|(_, value)| value.as_str())
}

/// A `zfs` that takes its time, as one does whose pool has gone to sleep.
#[derive(Debug)]
struct Slow(Arc<ScriptedZfs>);

const NAP: Duration = Duration::from_millis(400);

impl crate::zfs::Zfs for Slow {
    fn run(&self, args: &[String]) -> Result<Output, types::Error> {
        std::thread::sleep(NAP);
        self.0.run(args)
    }

    fn program(&self) -> Option<PathBuf> {
        self.0.program()
    }
}

/// The user interface asks all of this; what is not known is read in the
/// background and told, and nobody waits for `zfs`.
#[test]
fn nothing_waits_for_zfs_and_what_was_read_is_told() {
    let fx = Fixture::new();
    script_properties(&fx);
    let datasets = Arc::new(Datasets::new(Arc::new(Slow(fx.zfs.clone()))));
    let follows = Follows::new(&datasets);
    let folder = local(&fx.home().join("ann/docs"));
    let file = live_entry(&fx.home().join("ann/docs/report.txt"));
    let extension = crate::ZfsExtension::with_datasets(Arc::clone(&datasets));
    let mut registry = ext::Registry::new();
    registry.load(&extension).unwrap_or_else(|e| panic!("{e}"));
    let inside = crate::provider::snapshot_location("tank/home", "b", Path::new("ann/docs"));

    let started = std::time::Instant::now();
    assert!(!follows.decorator.applies_to(&folder));
    assert!(follows.decorator.panel(&file).is_none());
    for at in [&folder, &inside] {
        for action in registry.actions() {
            let _ = action.availability(&ctx(at.clone(), vec![file.clone()]));
        }
        for provider in registry.providers() {
            assert_eq!(provider.local_path(at), None);
            drop(provider.list(at, ListOptions::default(), CancelToken::new()));
        }
    }
    assert!(started.elapsed() < NAP, "it waited");
    assert_eq!(follows.told(), 0);

    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    while follows.told() == 0 {
        assert!(std::time::Instant::now() < deadline, "nothing was told");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(follows.decorator.applies_to(&folder));
    let rows = follows.rows(&file);
    assert_eq!(rows[1].0, "Loading…");
    let rows = follows.rows_when(&file, |rows| row(rows, "guid").is_some());
    assert_eq!(row(&rows, "Snapshots"), Some("2"));
    let list = fx.zfs.calls().into_iter().filter(|call| *call == fs_args());
    assert_eq!(list.count(), 2, "the fixture's and one more");
}

/// Rick's own change of a dataset, by whichever of its actions, is told when
/// its job is done, and the section reads for itself what is new.
#[test]
fn the_section_follows_a_change_of_the_dataset() {
    let fx = Fixture::new();
    script_properties(&fx);
    let follows = Follows::new(&fx.datasets);
    let file = live_entry(&fx.home().join("ann/docs/report.txt"));
    let count = |n| move |rows: &[(String, String)]| row(rows, "Snapshots") == Some(n);
    follows.rows_when(&file, count("2"));

    fx.zfs.on(&["snapshot", "tank/home@c"], Output::ok(""));
    on_snapshots(
        &fx.zfs,
        "tank/home",
        "tank/home@a\t100\t10\ntank/home@b\t200\t20\ntank/home@c\t300\t0\n",
    );
    let create = vec!["snapshot".to_owned(), "tank/home@c".to_owned()];
    let batch = crate::manage::Batch::new("tank/home".to_owned(), vec![create]);
    let told = follows.told();
    let _ = crate::manage::run_first(&fx.datasets, &batch);
    assert!(follows.told() > told);
    let rows = follows.rows_when(&file, count("3"));
    let newest = row(&rows, "Newest snapshot");
    assert!(newest.is_some_and(|v| v.starts_with("c (")), "{rows:?}");
}

/// What was read stays in the section when its time is up, till it was read
/// again; reading the same again is not told.
#[test]
fn the_section_keeps_what_it_shows_while_it_is_read_again() {
    let fx = Fixture::new();
    script_properties(&fx);
    let datasets = Datasets::with_ttl(fx.zfs.clone(), Duration::ZERO);
    let datasets = Arc::new(datasets);
    let _ = datasets.filesystems();
    let follows = Follows::new(&datasets);
    let file = live_entry(&fx.home().join("ann/docs/report.txt"));
    let rows = follows.rows_when(&file, |rows| row(rows, "guid").is_some());
    let told = follows.told();
    assert!(datasets.cached("tank/home").is_none(), "its time is up");
    let reads = || fx.zfs.calls().len();
    let before = reads();
    assert_eq!(follows.rows(&file), rows);
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    while reads() < before + 2 {
        assert!(std::time::Instant::now() < deadline, "it is not read again");
        std::thread::sleep(Duration::from_millis(5));
    }
    let _ = datasets.properties("tank/home");
    assert_eq!(follows.told(), told, "nothing changed");
}

/// The time slider's timeline (spec requirement "ZFS timeline").
mod timeline {
    use std::path::Path;

    use super::*;
    use crate::parse;
    use crate::provider::snapshot_location;

    #[test]
    fn a_live_folder_has_one_point_per_snapshot() {
        let fx = Fixture::new();
        let decorator = ZfsDecorator::new(Arc::clone(&fx.datasets));
        assert!(decorator.offers_timelines());
        let folder = local(&fx.home().join("ann/docs"));
        let timeline = decorator
            .timeline(&folder)
            .unwrap_or_else(|| panic!("no timeline"));
        assert_eq!(timeline.live, folder);
        let points: Vec<(&str, &str, Location)> = timeline
            .points
            .iter()
            .map(|p| (p.label.as_str(), p.source.as_str(), p.location.clone()))
            .collect();
        let rel = Path::new("ann/docs");
        assert_eq!(
            points,
            [
                ("a", "ZFS", snapshot_location("tank/home", "a", rel)),
                ("b", "ZFS", snapshot_location("tank/home", "b", rel)),
            ],
            "oldest first"
        );
        assert!(timeline.points[0].time < timeline.points[1].time);
        assert_eq!(timeline.point_at(&folder), None, "the live folder is Now");
    }

    #[test]
    fn inside_a_snapshot_the_timeline_is_the_live_folders() {
        let fx = Fixture::new();
        let decorator = ZfsDecorator::new(Arc::clone(&fx.datasets));
        let inside = snapshot_location("tank/home", "a", Path::new("ann/docs"));
        assert!(decorator.applies_to(&inside));
        let from_inside = decorator
            .timeline(&inside)
            .unwrap_or_else(|| panic!("no timeline"));
        let live = decorator
            .timeline(&local(&fx.home().join("ann/docs")))
            .unwrap_or_else(|| panic!("no timeline"));
        assert_eq!(from_inside, live);
        assert_eq!(from_inside.point_at(&inside), Some(0), "the pane is at a");
    }

    #[test]
    fn snapshots_of_the_same_second_keep_zfs_order() {
        let fx = Fixture::new();
        // ZFS lists by creation; two taken in one second come in the order
        // they were taken.
        on_snapshots(
            &fx.zfs,
            "tank/home",
            "tank/home@a\t100\t10\ntank/home@b\t100\t20\n",
        );
        let decorator = ZfsDecorator::new(Arc::clone(&fx.datasets));
        let timeline = decorator
            .timeline(&local(&fx.home()))
            .unwrap_or_else(|| panic!("no timeline"));
        let labels: Vec<&str> = timeline.points.iter().map(|p| p.label.as_str()).collect();
        assert_eq!(labels, ["a", "b"], "a was taken first");
    }

    #[test]
    fn a_snapshots_root_leads_back_to_the_mount_point() {
        let fx = Fixture::new();
        let decorator = ZfsDecorator::new(Arc::clone(&fx.datasets));
        let root = snapshot_location("tank/home", "b", Path::new(""));
        let timeline = decorator
            .timeline(&root)
            .unwrap_or_else(|| panic!("no timeline"));
        assert_eq!(timeline.live, local(&fx.home()), "no trailing separator");
        assert_eq!(timeline.point_at(&root), Some(1));
    }

    #[test]
    fn a_dataset_without_snapshots_offers_none() {
        let fx = Fixture::new();
        let decorator = ZfsDecorator::new(Arc::clone(&fx.datasets));
        let in_tank = local(fx.dir.path());
        assert!(decorator.applies_to(&in_tank));
        assert_eq!(decorator.timeline(&in_tank), None);
        let elsewhere = local(Path::new("/nowhere/at/all"));
        assert_eq!(decorator.timeline(&elsewhere), None);
    }

    #[test]
    fn three_folders_of_a_dataset_read_the_list_once() {
        let fx = Fixture::new();
        let decorator = ZfsDecorator::new(Arc::clone(&fx.datasets));
        for rel in ["", "ann", "ann/docs"] {
            assert!(decorator.timeline(&local(&fx.home().join(rel))).is_some());
        }
        let list = parse::list_snapshots_args("tank/home");
        let reads = fx.zfs.calls().iter().filter(|call| **call == list).count();
        assert_eq!(reads, 1);
    }
}
