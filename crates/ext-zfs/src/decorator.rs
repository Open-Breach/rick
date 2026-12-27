//! The *ZFS* section of the info panel: the dataset an entry lies in, its
//! snapshot count, the newest snapshot, then the dataset's properties with
//! where each value comes from. No columns, no badges.
//!
//! `panel` must answer at once, so it shows what was last read, and has what
//! is missing or stale read in the background; a panel asked for before that
//! arrives shows the dataset and a *Loading…* row. `decorate`, for the
//! folder shown, starts the same read as a job, which also finds the newest
//! snapshot that holds the folder: *Browse snapshots* needs it. Whoever
//! keeps a panel is told when it is another one: once something was read
//! that was not known, and when Rick changed the dataset
//! ([`Datasets::on_change`]).
//!
//! The decorator also offers the time slider's timeline: for a live folder
//! inside a dataset and for a folder inside one of its snapshots, one point
//! per snapshot at the same relative folder, from the snapshot list the
//! dataset cache keeps for 30 seconds.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::SystemTime;

use ext::{ColumnDef, DecorateCtx, Decoration, Decorator, PanelSection, TimePoint, Timeline, t};
use types::{Entry, EntryId, ExtId, Location};

use crate::actions::{local, local_path};
use crate::datasets::Datasets;
use crate::parse::FileSystem;
use crate::provider::{Target, snapshot_location, target};

/// The source's name on the time slider.
const SOURCE: &str = "ZFS";

/// The panel section and the reads behind it.
#[derive(Debug)]
pub struct ZfsDecorator {
    datasets: Arc<Datasets>,
    /// Folders (dataset, path below the mount point) whose read is under
    /// way; one read serves every batch.
    reading: Arc<Mutex<HashSet<(String, PathBuf)>>>,
}

/// A date in local time, as the panel shows it.
fn date(at: SystemTime) -> String {
    jiff::Zoned::try_from(at)
        .ok()
        .and_then(|at| jiff::fmt::strtime::format("%Y-%m-%d %H:%M", &at).ok())
        .unwrap_or_default()
}

impl ZfsDecorator {
    /// The decorator over the shared dataset cache.
    #[must_use]
    pub fn new(datasets: Arc<Datasets>) -> Self {
        Self {
            datasets,
            reading: Arc::default(),
        }
    }

    /// The dataset of a live location.
    fn dataset_of(&self, loc: &Location) -> Option<String> {
        let path = local_path(loc)?;
        let fs = self.datasets.known()?.dataset_of(&path)?;
        Some(fs.name.clone())
    }

    /// The dataset a live folder lies in, and the folder below its mount
    /// point.
    fn folder_of(&self, loc: &Location) -> Option<(FileSystem, PathBuf)> {
        let path = local_path(loc)?;
        let fs = self.datasets.known()?.dataset_of(&path)?;
        let rel = path.strip_prefix(&fs.mountpoint).unwrap_or(Path::new(""));
        Some((fs.clone(), rel.to_path_buf()))
    }

    /// Starts reading the snapshot list and properties of the dataset and
    /// the newest snapshot holding `rel`, unless all are known and fresh or
    /// a read of this folder is under way.
    fn refresh(&self, fs: FileSystem, rel: PathBuf, ctx: &DecorateCtx) {
        let dataset = fs.name.clone();
        if self.datasets.cached(&dataset).is_some()
            && self.datasets.cached_properties(&dataset).is_some()
            && self.datasets.holding_is_current(&dataset, &rel)
        {
            return;
        }
        let key = (dataset.clone(), rel.clone());
        if !self
            .reading
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key.clone())
        {
            return;
        }
        let datasets = Arc::clone(&self.datasets);
        let reading = Arc::clone(&self.reading);
        ctx.jobs.spawn_named(
            t!("zfs-reading", dataset = dataset.clone()),
            move |_job| async move {
                let result = ext::blocking(move || {
                    datasets.snapshots(&fs.name)?;
                    datasets.newest_holding(&fs, &rel)?;
                    datasets.properties(&fs.name).map(|_| ())
                })
                .await;
                reading
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .remove(&key);
                if let Err(error) = &result {
                    tracing::debug!(%dataset, %error, "ZFS info not read");
                }
                result
            },
        );
    }
}

impl Decorator for ZfsDecorator {
    fn id(&self) -> ExtId {
        crate::ID
    }

    fn applies_to(&self, loc: &Location) -> bool {
        self.dataset_of(loc).is_some() || matches!(target(loc), Ok(Target::Snapshot { .. }))
    }

    fn on_change(&self, tell: Arc<dyn Fn() + Send + Sync>) {
        self.datasets.on_change(tell);
    }

    fn columns(&self) -> &[ColumnDef] {
        &[]
    }

    fn reads_entries(&self) -> bool {
        false
    }

    fn decorate(&self, _entries: &[Entry], ctx: &DecorateCtx) -> Vec<(EntryId, Decoration)> {
        if let Some((fs, rel)) = self.folder_of(&ctx.location) {
            self.refresh(fs, rel, ctx);
        }
        Vec::new()
    }

    fn panel(&self, entry: &Entry) -> Option<PanelSection> {
        let path: PathBuf = sys::paths::to_path(&entry.path).ok()?;
        if entry.id.provider.0 != "local" {
            return None;
        }
        let fs = self.datasets.known()?.dataset_of(&path)?;
        let mut rows = vec![(t!("zfs-dataset"), fs.name.clone())];
        let Some((snapshots, properties)) = self.datasets.last_read(&fs.name) else {
            rows.push((t!("zfs-loading"), String::new()));
            return Some(PanelSection {
                title: t!("zfs-zfs"),
                rows,
            });
        };
        rows.push((t!("zfs-snapshots"), snapshots.len().to_string()));
        if let Some(newest) = snapshots.last() {
            rows.push((
                t!("zfs-newest-snapshot"),
                format!("{} ({})", newest.name, date(newest.created)),
            ));
        }
        for property in properties.iter() {
            let source = property.source.text();
            let label = if source.is_empty() {
                property.name.clone()
            } else {
                format!("{} · {source}", property.name)
            };
            rows.push((label, property.shown()));
        }
        Some(PanelSection {
            title: t!("zfs-zfs"),
            rows,
        })
    }

    fn invalidates_on(&self, _loc: &Location) -> Vec<Location> {
        Vec::new()
    }

    fn invalidate(&self, _loc: &Location) {}

    fn offers_timelines(&self) -> bool {
        true
    }

    fn timeline(&self, loc: &Location) -> Option<Timeline> {
        let (dataset, rel, live) = match target(loc) {
            Ok(Target::Snapshot { dataset, rel, .. }) => {
                let mountpoint = &self.datasets.named(&dataset)?.mountpoint;
                // `join` of an empty path would end it with a separator.
                let live = if rel.as_os_str().is_empty() {
                    local(mountpoint)
                } else {
                    local(&mountpoint.join(&rel))
                };
                (dataset, rel, live)
            }
            Ok(_) => return None,
            Err(_) => {
                let (fs, rel) = self.datasets.split(&local_path(loc)?)?;
                (fs.name.clone(), rel, loc.clone())
            }
        };
        let mut snapshots = match self.datasets.snapshots(&dataset) {
            Ok(snapshots) => snapshots,
            Err(error) => {
                tracing::debug!(%dataset, %error, "no ZFS timeline");
                return None;
            }
        };
        // Newest first as the cache gives them; oldest first for the
        // slider. Reversed rather than sorted: ZFS lists by creation, and
        // two snapshots of the same second keep the order they were taken.
        snapshots.reverse();
        let points: Vec<TimePoint> = snapshots
            .iter()
            .map(|s| TimePoint {
                time: s.created,
                label: s.name.clone(),
                source: SOURCE.to_owned(),
                location: snapshot_location(&dataset, &s.name, &rel),
            })
            .collect();
        (!points.is_empty()).then_some(Timeline { live, points })
    }
}
