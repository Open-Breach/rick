//! What an operation may not take or remove, and the sentences for it.

use ext::t;
use futures::StreamExt as _;
use types::{Entry, EntryKind, Error, ExtId, Location};
use vfs::{Mounts, Overlap};

use crate::conflict::name_of;

/// The extension id of the core operations, which [`refusal`]s carry.
pub(crate) const CORE: ExtId = ExtId("core");

/// An error that is a sentence for the user, shown as it is by [`said`].
pub(crate) fn refusal(sentence: String) -> Error {
    Error::Extension {
        ext: CORE,
        source: sentence.into(),
    }
}

/// What `error` says to the user: a sentence of the core operations as it
/// was written, any other error in its own words.
#[must_use]
pub fn said(error: &Error) -> String {
    match error {
        Error::Extension { ext, source } if *ext == CORE => source.to_string(),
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
