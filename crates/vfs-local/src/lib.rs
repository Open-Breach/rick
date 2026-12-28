//! The local filesystem as a [`Provider`].
//!
//! [`LocalProvider`] serves locations whose provider id is [`PROVIDER_ID`]
//! and whose path is the OS path in [`VPath`] bytes. Listings come from the
//! platform's bulk directory reader in batches of [`BATCH`] entries on the
//! blocking pool, so the first batch of a 200 000-entry directory arrives
//! before the walk finishes. Copies take the native fast path through
//! [`platform::fs::copy_file`]. Trash goes through the platform's [`Trash`].
//! Change notification comes from the `notify` crate, translated into
//! [`FsChange`](ext::FsChange) with stable entry ids. The subtree search of
//! 0.1 moved to the `ext-search-walk` plugin in 0.2 (issue 22).
//!
//! Entry ids are the device and inode on Unix and the volume serial and file
//! id on Windows, so a renamed entry keeps its id.

#![forbid(unsafe_code)]

mod list;
mod watch;
mod write;

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ext::{
    Capabilities, ChangeStream, CopyOptions, EntryStream, LinkKind, ListOptions, Provider,
    ReadHandle, RemoveMode, WriteHandle, WriteOptions, async_trait,
};
use platform::Trash;
use platform::fs::{RawEntry, RawKind};
use runtime::ProgressSink;
use types::{CancelToken, Entry, EntryId, EntryKind, Error, Location, Progress, ProviderId, VPath};

/// The id of every local location.
pub const PROVIDER_ID: ProviderId = ProviderId("local");

/// Entries per listing batch.
pub const BATCH: usize = 1024;

/// The local filesystem.
pub struct LocalProvider {
    trash: Arc<dyn Trash>,
}

impl LocalProvider {
    /// A provider that trashes through `trash`.
    #[must_use]
    pub fn new(trash: Arc<dyn Trash>) -> Self {
        Self { trash }
    }

    /// A provider that trashes through the platform the binary runs on.
    #[must_use]
    pub fn native() -> Self {
        Self::new(Arc::new(platform::Native::new()))
    }
}

impl fmt::Debug for LocalProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("LocalProvider")
    }
}

/// The OS path of a local location.
pub(crate) fn path_of(loc: &Location) -> Result<PathBuf, Error> {
    if loc.provider != PROVIDER_ID {
        return Err(Error::Unsupported("location belongs to another provider"));
    }
    platform::paths::to_path(&loc.path)
}

/// Builds the entry for `raw`, listed in `dir` whose location path is
/// `dir_vpath`: with an id of its own if the file has other names. Symbolic
/// links are read to fill their target.
pub(crate) fn entry_from_raw(dir: &Path, dir_vpath: &VPath, raw: RawEntry) -> Entry {
    let path = dir_vpath.join(raw.name.as_encoded_bytes());
    let id = raw.id_at(path.as_bytes());
    let RawEntry {
        name,
        kind,
        size,
        created,
        modified,
        accessed,
        attrs,
        ..
    } = raw;
    let kind = match kind {
        RawKind::File => EntryKind::File,
        RawKind::Dir => EntryKind::Dir,
        RawKind::Other => EntryKind::Other,
        RawKind::Symlink => {
            let full = dir.join(&name);
            EntryKind::Symlink {
                target: std::fs::read_link(&full)
                    .map_or_default(|target| platform::paths::from_path(&target)),
                broken: std::fs::metadata(&full).is_err(),
            }
        }
    };
    Entry {
        id: EntryId::new(PROVIDER_ID, id),
        path,
        name: name.to_string_lossy().into_owned(),
        kind,
        size,
        created,
        modified,
        accessed,
        attrs,
        mime: None,
    }
}

/// The entry at `path`, named by the location path `vpath`, without going
/// through a provider: what the application uses to bring persisted paths
/// (the Recent list) back as entries with current ids and times.
///
/// # Errors
///
/// The I/O error from examining the path.
pub fn entry_at(path: &Path, vpath: &VPath) -> io::Result<Entry> {
    Ok(entry_of(path, vpath, platform::fs::stat(path)?))
}

/// The entry for `raw`, which is at `path`, with the id of its file: what
/// works on two paths tells by it whether they are one file.
fn entry_of(path: &Path, vpath: &VPath, raw: RawEntry) -> Entry {
    let parent = path.parent().unwrap_or(path);
    let id = EntryId::new(PROVIDER_ID, raw.id);
    let mut entry = entry_from_raw(parent, &VPath::new(), raw);
    entry.id = id;
    entry.path = vpath.clone();
    entry
}

/// The entry that was just made at `path`. One that `look` cannot see is
/// taken away again: what is reported as failed is not to be there.
fn made(
    path: &Path,
    vpath: &VPath,
    look: &dyn Fn(&Path) -> io::Result<RawEntry>,
    take_away: fn(&Path) -> io::Result<()>,
) -> io::Result<Entry> {
    let entry = look(path).map(|raw| entry_of(path, vpath, raw));
    entry.inspect_err(|_| {
        if let Err(error) = take_away(path) {
            tracing::warn!(%error, path = %path.display(), "a new entry was not taken away");
        }
    })
}

/// Renames `from` to `to`, a free name. Once that is done it is not reported
/// as failed: an entry that `look` cannot see at its new place is what it was
/// at the old one.
fn renamed(
    from: &Path,
    to: &Path,
    vpath: &VPath,
    look: &dyn Fn(&Path) -> io::Result<RawEntry>,
) -> io::Result<Entry> {
    let before = look(from)?;
    platform::fs::rename_no_replace(from, to)?;
    let raw = look(to).unwrap_or_else(|_| RawEntry {
        name: to.file_name().unwrap_or_default().to_owned(),
        ..before
    });
    Ok(entry_of(to, vpath, raw))
}

/// Runs a blocking filesystem call on the runtime's blocking pool.
async fn blocking<T, F>(work: F) -> Result<T, Error>
where
    T: Send + 'static,
    F: FnOnce() -> io::Result<T> + Send + 'static,
{
    runtime::handle()
        .spawn_blocking(work)
        .await
        .map_err(|join| Error::Io(io::Error::other(join)))?
        .map_err(Error::from_io)
}

/// What `platform::fs::copy_file` ended with. The kinds it uses itself mean
/// something else from the system: a call that a signal interrupted, and a
/// name the target's file system does not take for one.
fn copy_error(error: io::Error) -> Error {
    match error.kind() {
        _ if error.raw_os_error().is_some() => Error::from_io(error),
        io::ErrorKind::Interrupted => Error::Cancelled,
        io::ErrorKind::InvalidInput => Error::Unsupported("copy directories through vfs::copy"),
        _ => Error::from_io(error),
    }
}

#[async_trait]
impl Provider for LocalProvider {
    fn id(&self) -> ProviderId {
        PROVIDER_ID
    }

    /// Everything a local filesystem offers; directory junctions and `.lnk`
    /// shortcuts where the platform has them (Windows).
    fn capabilities(&self, _loc: &Location) -> Capabilities {
        let mut caps = Capabilities::WRITE
            | Capabilities::CREATE_DIR
            | Capabilities::CREATE_FILE
            | Capabilities::TRASH
            | Capabilities::RENAME
            | Capabilities::SYMLINK
            | Capabilities::REFLINK
            | Capabilities::WATCH
            | Capabilities::SEEK
            | Capabilities::PERMISSIONS;
        if platform::fs::HAS_WINDOWS_LINKS {
            caps |= Capabilities::JUNCTION | Capabilities::SHORTCUT;
        }
        caps
    }

    /// Its own path.
    fn local_path(&self, loc: &Location) -> Option<PathBuf> {
        path_of(loc).ok()
    }

    fn list(&self, loc: &Location, opts: ListOptions, cancel: CancelToken) -> EntryStream {
        list::stream(loc, opts, cancel)
    }

    async fn stat(&self, loc: &Location) -> Result<Entry, Error> {
        let path = path_of(loc)?;
        let vpath = loc.path.clone();
        blocking(move || entry_at(&path, &vpath)).await
    }

    async fn open_read(&self, loc: &Location) -> Result<ReadHandle, Error> {
        let path = path_of(loc)?;
        let file = tokio::fs::File::open(path).await.map_err(Error::from_io)?;
        Ok(Box::new(file))
    }

    /// The file is under its name once the writer is shut down: until then
    /// one it replaces is as it was, and a writer dropped before leaves
    /// nothing.
    async fn open_write(&self, loc: &Location, opts: WriteOptions) -> Result<WriteHandle, Error> {
        let path = path_of(loc)?;
        let writer = blocking(move || write::Writer::create(&path, opts.overwrite)).await?;
        Ok(Box::new(writer))
    }

    async fn create_dir(&self, loc: &Location) -> Result<Entry, Error> {
        let (path, vpath) = (path_of(loc)?, loc.path.clone());
        blocking(move || {
            std::fs::create_dir(&path)?;
            let take_away = platform::fs::remove_empty_dir;
            made(&path, &vpath, &platform::fs::stat, take_away)
        })
        .await
    }

    async fn rename(&self, from: &Location, to: &Location) -> Result<Entry, Error> {
        let (from_path, to_path) = (path_of(from)?, path_of(to)?);
        let vpath = to.path.clone();
        blocking(move || renamed(&from_path, &to_path, &vpath, &platform::fs::stat)).await
    }

    async fn remove(&self, loc: &Location, mode: RemoveMode) -> Result<(), Error> {
        let path = path_of(loc)?;
        match mode {
            RemoveMode::Permanent => {
                blocking(move || {
                    if std::fs::symlink_metadata(&path)?.is_dir() {
                        std::fs::remove_dir_all(&path)
                    } else {
                        platform::fs::remove_file_or_link(&path)
                    }
                })
                .await
            }
            RemoveMode::Trash => {
                let trash = Arc::clone(&self.trash);
                runtime::handle()
                    .spawn_blocking(move || trash.trash(&path).map(drop))
                    .await
                    .map_err(|join| Error::Io(io::Error::other(join)))?
            }
        }
    }

    async fn link(&self, target: &Location, at: &Location, kind: LinkKind) -> Result<Entry, Error> {
        let (target_path, at_path) = (path_of(target)?, path_of(at)?);
        let vpath = at.path.clone();
        blocking(move || {
            match kind {
                LinkKind::Symbolic => platform::fs::symlink(&target_path, &at_path),
                LinkKind::Hard => std::fs::hard_link(&target_path, &at_path),
                LinkKind::Junction => platform::fs::junction(&target_path, &at_path),
                LinkKind::Shortcut => platform::shortcut(&target_path, &at_path),
            }?;
            let take_away = platform::fs::remove_file_or_link;
            made(&at_path, &vpath, &platform::fs::stat, take_away)
        })
        .await
    }

    /// Copies one regular file with the native fast path; directories are
    /// walked by `vfs::copy`, which calls this once per file.
    async fn copy(
        &self,
        from: &Location,
        to: &Location,
        opts: CopyOptions,
        progress: ProgressSink,
        cancel: CancelToken,
    ) -> Result<(), Error> {
        let (from_path, to_path) = (path_of(from)?, path_of(to)?);
        let outcome = runtime::handle()
            .spawn_blocking(move || {
                let span = tracing::info_span!("vfs_local.copy", from = %from_path.display());
                let _enter = span.enter();
                platform::fs::copy_file(&from_path, &to_path, opts.overwrite, &mut |done, total| {
                    progress.report(Progress::Bytes {
                        done,
                        total: Some(total),
                    });
                    !cancel.is_cancelled()
                })
            })
            .await
            .map_err(|join| Error::Io(io::Error::other(join)))?;
        match outcome {
            Ok(method) => {
                tracing::debug!(?method, "copied");
                Ok(())
            }
            Err(e) => Err(copy_error(e)),
        }
    }

    fn watch(&self, loc: &Location) -> Result<ChangeStream, Error> {
        watch::stream(loc)
    }
}

#[cfg(test)]
mod tests;
