//! Where things are put: whether an item is in the target folder already,
//! whether the folder lies in the item, and the sentences for what is
//! refused.

use std::collections::{HashMap, HashSet};

use ext::t;
use futures::StreamExt as _;
use types::{Entry, EntryKind, Error, ExtId, Location, ProviderId, VPath};
use vfs::{Mounts, Overlap};
use vfs_local::PROVIDER_ID as LOCAL;

use crate::conflict::name_of;
use crate::edit::parent;

/// The extension id of the core operations, which [`refusal`]s carry.
pub(crate) const CORE: ExtId = ExtId("core");

/// An error that is a sentence for the user, shown as it is by [`said`].
pub(crate) fn refusal(sentence: String) -> Error {
    Error::Extension {
        ext: CORE,
        source: sentence.into(),
    }
}

/// Whether `error` is a [`refusal`].
pub(crate) fn is_refusal(error: &Error) -> bool {
    matches!(error, Error::Extension { ext, .. } if *ext == CORE)
}

/// What `error` says to the user: a sentence of an operation, of an
/// extension or of the platform as it was written, without the id of the
/// extension or the kind of the error before it; any other error in its
/// own words.
#[must_use]
pub fn said(error: &Error) -> String {
    match error {
        Error::Extension { source, .. } => source.to_string(),
        Error::Unsupported(what) => (*what).to_owned(),
        other => other.to_string(),
    }
}

/// Whether `error` says that the target's name is taken.
pub(crate) fn is_taken(error: &Error) -> bool {
    matches!(error, Error::Io(io) if io.kind() == std::io::ErrorKind::AlreadyExists)
}

/// `error` with the sentence for a name that is taken at `at`.
pub(crate) fn taken(error: Error, at: &Location) -> Error {
    if is_taken(&error) {
        refusal(t!("ops-name-taken", name = name_of(at)))
    } else {
        error
    }
}

/// `error` with the sentence for `from` and its target overlapping.
pub(crate) fn overlapping(error: Error, from: &Location) -> Error {
    let name = name_of(from);
    match Overlap::of(&error) {
        Some(Overlap::Same) => refusal(t!("ops-same-item", name = name)),
        Some(Overlap::TargetInSource) => refusal(t!("ops-into-itself", name = name)),
        Some(Overlap::SourceInTarget) => refusal(t!("ops-replaces-its-folder", name = name)),
        None => error,
    }
}

/// Where an item is, seen from the folder it is to be put into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Place {
    /// Somewhere else: it can be brought.
    Elsewhere,
    /// In the folder already.
    Here,
    /// Around it: it is the folder, or holds it.
    Around,
}

/// The folder a paste or a drop puts items into, examined once. Folders of
/// the local file system are compared by what they are, so one reached
/// through a link is known; elsewhere by their paths. Making one and asking
/// it both look at the file system, for every item, and block as long as
/// that takes: never on the application's thread.
pub(crate) struct Destination<'a> {
    mounts: &'a Mounts,
    dir: &'a Location,
    /// The folder's id and those of the folders above it; empty where only
    /// paths can be compared.
    above: Vec<u128>,
    /// The folders asked about, and whether each is this one.
    homes: HashMap<VPath, bool>,
}

impl<'a> Destination<'a> {
    pub(crate) fn new(mounts: &'a Mounts, dir: &'a Location) -> Self {
        let above = local(mounts, dir)
            .and_then(|path| platform::fs::folders_above(&path).ok())
            .unwrap_or_default();
        Self {
            mounts,
            dir,
            above,
            homes: HashMap::new(),
        }
    }

    /// Where `item` is.
    pub(crate) fn place_of(&mut self, item: &Location) -> Place {
        if self.is_in(item) {
            Place::Around
        } else if self.holds(item) {
            Place::Here
        } else {
            Place::Elsewhere
        }
    }

    /// Whether `item` is in the folder already.
    fn holds(&mut self, item: &Location) -> bool {
        if item.provider != self.dir.provider {
            return false;
        }
        let home = parent(&item.path);
        if home == self.dir.path {
            return true;
        }
        let Some(here) = self.above.first() else {
            return false;
        };
        if let Some(known) = self.homes.get(&home) {
            return *known;
        }
        let same = local(self.mounts, &Location::new(item.provider, home.clone()))
            .and_then(|path| platform::fs::folders_above(&path).ok())
            .is_some_and(|above| above.first() == Some(here));
        self.homes.insert(home, same);
        same
    }

    /// Whether the folder is `item` or lies in it.
    fn is_in(&self, item: &Location) -> bool {
        if item.provider != self.dir.provider {
            return false;
        }
        if self.above.is_empty() {
            return self.dir.path.is_inside(&item.path);
        }
        local(self.mounts, item)
            .and_then(|path| platform::fs::stat(&path).ok())
            .is_some_and(|entry| {
                entry.kind == platform::fs::RawKind::Dir && self.above.contains(&entry.id)
            })
    }
}

/// `items` without those that lie in another one of them, which brings them:
/// selecting everything in a list with an expanded folder selects the folder
/// and what is in it.
pub(crate) fn outermost<T>(items: Vec<T>, place: impl Fn(&T) -> Location) -> Vec<T> {
    let mut places: HashMap<ProviderId, HashSet<Vec<u8>>> = HashMap::new();
    for item in &items {
        let place = place(item);
        let path = place.path.as_bytes();
        let path = path.strip_suffix(b"/").unwrap_or(path).to_vec();
        places.entry(place.provider).or_default().insert(path);
    }
    let lies_in_another = |item: &T| {
        let place = place(item);
        let path = place.path.as_bytes();
        // Only a path of a Windows drive has backslashes between its names.
        let backslash = place.provider == LOCAL && !path.starts_with(b"/");
        let ends = path.iter().enumerate().skip(1);
        let mut folders = ends
            .filter(|&(end, b)| end + 1 < path.len() && (*b == b'/' || backslash && *b == b'\\'))
            .map(|(end, _)| &path[..end]);
        let others = places.get(&place.provider);
        others.is_some_and(|others| folders.any(|folder| others.contains(folder)))
    };
    let inner: Vec<bool> = items.iter().map(lies_in_another).collect();
    let kept = items.into_iter().zip(inner).filter(|(_, inner)| !inner);
    kept.map(|(item, _)| item).collect()
}

pub(crate) fn local(mounts: &Mounts, loc: &Location) -> Option<std::path::PathBuf> {
    mounts.resolve(loc).ok()?.local_path(loc)
}

/// Removes the folder, or the file, at `loc` if there is nothing in it.
///
/// # Errors
///
/// The sentence for one that is not empty, which stays; `NotFound` when it
/// is gone; otherwise the provider's error.
pub(crate) async fn remove_empty(
    mounts: &Mounts,
    loc: &Location,
    kind: EntryKind,
) -> Result<(), Error> {
    let refused = || refusal(t!("ops-undo-not-empty", name = name_of(loc)));
    let folder = kind == EntryKind::Dir;
    if let Ok(path) = crate::local_path(loc) {
        let removed = runtime::handle()
            .spawn_blocking(move || {
                if folder {
                    platform::fs::remove_empty_dir(&path)
                } else {
                    platform::fs::remove_empty_file(&path)
                }
            })
            .await
            .map_err(|join| Error::Io(std::io::Error::other(join)))?;
        return match removed {
            Err(e) if e.kind() == std::io::ErrorKind::DirectoryNotEmpty => Err(refused()),
            other => other.map_err(Error::from_io),
        };
    }
    // Another provider has no call that removes only what is empty: look,
    // then remove.
    let provider = mounts.resolve(loc)?;
    let entry = provider.stat(loc).await?;
    let empty = if folder {
        entry.kind == EntryKind::Dir && children(&*provider, loc).await?.is_empty()
    } else {
        entry.kind == EntryKind::File && entry.size == Some(0)
    };
    if !empty {
        return Err(refused());
    }
    provider.remove(loc, ext::RemoveMode::Permanent).await
}

/// Everything directly in `dir`, hidden entries included.
pub(crate) async fn children(
    provider: &dyn ext::Provider,
    dir: &Location,
) -> Result<Vec<Entry>, Error> {
    let mut batches = provider.list(
        dir,
        ext::ListOptions {
            hidden: true,
            system: true,
            depth: ext::Depth::One,
        },
        types::CancelToken::new(),
    );
    let mut all = Vec::new();
    while let Some(batch) = batches.next().await {
        all.extend(batch?);
    }
    Ok(all)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_lies_in_another_item_goes_with_it() {
        let left = |provider, paths: &[&str]| {
            let items = paths.iter().map(|p| Location::new(provider, *p)).collect();
            let left = outermost(items, Location::clone).into_iter();
            left.map(|item| item.path.to_string()).collect::<Vec<_>>()
        };
        let items = [
            "/a/d/x",
            "/a/d",
            "/a/d.txt",
            "/a/d\\x",
            "/a/d/sub/y",
            "/b/x",
        ];
        assert_eq!(left(LOCAL, &items), ["/a/d", "/a/d.txt", "/a/d\\x", "/b/x"]);
        let items = ["C:\\d", "C:\\d\\x", "C:\\dx"];
        assert_eq!(left(LOCAL, &items), ["C:\\d", "C:\\dx"]);
        let items = ["bucket/d/", "bucket/d/x", "bucket/d\\x"];
        let left = left(ProviderId("store"), &items);
        assert_eq!(left, ["bucket/d/", "bucket/d\\x"]);
    }

    #[test]
    fn a_sentence_is_said_without_the_id_or_the_kind_before_it() {
        let left_out = Error::Extension {
            ext: ExtId("action-compress"),
            source: "Everything was extracted but one entry".into(),
        };
        assert_eq!(said(&left_out), "Everything was extracted but one entry");
        let share = Error::Unsupported("the system cannot connect to this kind of share");
        assert_eq!(
            said(&share),
            "the system cannot connect to this kind of share"
        );
        assert_eq!(said(&refusal("no".to_owned())), "no");
        assert_eq!(said(&Error::NotFound), "not found");
    }
}
