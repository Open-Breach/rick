//! When the source and the target of a copy or move are not two things.

use ext::{Provider, platform};
use std::path::PathBuf;
use std::sync::Arc;

use types::{Entry, EntryKind, Error, Location};

use crate::Mounts;

/// Why an entry cannot be copied or moved to a target: the two overlap.
/// [`copy`](crate::copy) and [`move_entry`](crate::move_entry) return it
/// inside an `Error::Io`, where [`Overlap::of`] finds it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Overlap {
    /// The target is the source, under the same name or another one: a
    /// folder reached through a link, or a hard link.
    Same,
    /// The target lies in the folder that is copied or moved.
    TargetInSource,
    /// The source lies in the target, which would be removed to make place.
    SourceInTarget,
}

impl std::fmt::Display for Overlap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Same => "the source and the target are the same",
            Self::TargetInSource => "the target lies in the folder itself",
            Self::SourceInTarget => "the source lies in the folder it would replace",
        })
    }
}

impl std::error::Error for Overlap {}

impl From<Overlap> for Error {
    fn from(overlap: Overlap) -> Self {
        Self::Io(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            overlap,
        ))
    }
}

impl Overlap {
    /// The overlap `error` stands for, if it stands for one.
    #[must_use]
    pub fn of(error: &Error) -> Option<Self> {
        match error {
            Error::Io(io) => io.get_ref()?.downcast_ref().copied(),
            _ => None,
        }
    }
}

/// How putting `source`, the entry at `from`, to `to` would overlap;
/// `None` when the two are apart. Without `replace` a target that exists is
/// left to the operation, which refuses it.
///
/// Entries are compared by [`EntryId`](types::EntryId), folders of the
/// local file system by what they are, so a path through a link does not
/// hide what it leads to.
///
/// # Errors
///
/// `Error::Unsupported` when no provider is mounted for `to`; the error of
/// examining `to`, except that it is missing.
pub async fn overlap(
    mounts: &Mounts,
    from: &Location,
    source: &Entry,
    to: &Location,
    replace: bool,
) -> Result<Option<Overlap>, Error> {
    if from == to {
        return Ok(Some(Overlap::Same));
    }
    let provider = mounts.resolve(to)?;
    let is_dir = source.kind == EntryKind::Dir;
    if replace {
        let target = match provider.stat(to).await {
            Ok(target) => Some(target),
            Err(Error::NotFound) => None,
            Err(e) => return Err(e),
        };
        if let Some(target) = target {
            // Some providers give what has no identity the key 0.
            if target.id == source.id && target.id.key != 0 {
                return Ok(Some(Overlap::Same));
            }
            // Two folders merge: nothing is removed to make place.
            if target.kind == EntryKind::Dir && !is_dir && within(mounts, from, to).await {
                return Ok(Some(Overlap::SourceInTarget));
            }
        }
    }
    if is_dir && within(mounts, to, from).await {
        return Ok(Some(Overlap::TargetInSource));
    }
    Ok(None)
}

/// Whether `loc` is the folder `dir` or lies below it.
async fn within(mounts: &Mounts, loc: &Location, dir: &Location) -> bool {
    let path = |loc: &Location| -> Option<PathBuf> {
        let provider: Arc<dyn Provider> = mounts.resolve(loc).ok()?;
        provider.local_path(loc)
    };
    if let (Some(inner), Some(outer)) = (path(loc), path(dir)) {
        let found = runtime::handle()
            .spawn_blocking(move || platform::fs::is_within(&inner, &outer))
            .await;
        if let Ok(Ok(found)) = found {
            return found;
        }
    }
    loc.provider == dir.provider && loc.path.is_inside(&dir.path)
}
