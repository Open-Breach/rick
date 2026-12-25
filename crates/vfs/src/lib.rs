//! The virtual filesystem: which provider owns a location, and the
//! operations that span providers.
//!
//! [`Mounts`] maps a [`ProviderId`] to its [`Provider`]; a [`Location`]
//! carries the id, so routing is a lookup. A [`Transfer`], whose
//! [`copy`](Transfer::copy) and [`move_entry`](Transfer::move_entry) are
//! what `ops` runs, uses the provider's own fast path within one provider
//! (`Provider::copy`, `Provider::rename`); across providers, or when a
//! rename crosses devices, it streams through `open_read` and `open_write`,
//! walking directories with `list` and `create_dir`, reporting bytes and
//! stopping within one buffer of cancellation. What it replaces stays until
//! the new entry is complete, and what is to become of an item that fails is
//! asked through [`Failures`].
//!
//! Neither lets an entry stand in its own way: what is copied or moved onto
//! itself, into itself, or over the folder that holds it is refused as an
//! [`Overlap`] before anything is written or removed.

#![forbid(unsafe_code)]

mod overlap;
mod transfer;

use std::collections::HashMap;
use std::fs::File;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock, Weak};

use ext::{CopyOptions, Provider, Registry};
use runtime::{PauseGate, ProgressSink};
use types::{CancelToken, Error, Location, ProviderId};

pub use overlap::{Overlap, overlap};
pub use transfer::{Arrived, Failures, LeftOut, Moved, Stop, Transfer, Verdict, relocate};

/// The provider table.
#[derive(Default)]
pub struct Mounts {
    providers: RwLock<HashMap<ProviderId, Arc<dyn Provider>>>,
    /// How often a disk has said that it lost something it had taken. It says
    /// so once, to the first who waits for it, and what others wait for may
    /// be lost with it.
    lost: AtomicU64,
    /// The disks that what is being moved was written to, held open since
    /// before that.
    disks: Mutex<HashMap<u64, Weak<File>>>,
}

impl Mounts {
    /// An empty table.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// A table holding every provider the registry collected.
    #[must_use]
    pub fn from_registry(registry: &Registry) -> Self {
        let mounts = Self::new();
        mounts.absorb(registry);
        mounts
    }

    /// Mounts every provider the registry collected.
    pub fn absorb(&self, registry: &Registry) {
        for provider in registry.providers() {
            self.mount(Arc::clone(provider));
        }
    }

    fn table(&self) -> std::sync::RwLockReadGuard<'_, HashMap<ProviderId, Arc<dyn Provider>>> {
        // The map holds plain handles; a panic elsewhere cannot corrupt it.
        self.providers
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Adds a provider under its own id, replacing one with the same id.
    pub fn mount(&self, provider: Arc<dyn Provider>) {
        self.providers
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(provider.id(), provider);
    }

    fn lost(&self) -> u64 {
        self.lost.load(Ordering::SeqCst)
    }

    /// Notes that waiting for a disk ended with `error`, unless what was
    /// waited for is not there or not for this user.
    fn note_lost(&self, error: Error) -> Error {
        if !matches!(error, Error::NotFound | Error::PermissionDenied) {
            self.lost.fetch_add(1, Ordering::SeqCst);
        }
        error
    }

    /// Shares the disk `id`, just opened, among all that write to it at one
    /// time: what the first of them had open hears of every error since.
    fn share_disk(&self, id: u64, disk: File) -> Arc<File> {
        let mut disks = self.disks.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(open) = disks.get(&id).and_then(Weak::upgrade) {
            return open;
        }
        let disk = Arc::new(disk);
        disks.insert(id, Arc::downgrade(&disk));
        disk
    }

    /// The provider with this id, if mounted.
    #[must_use]
    pub fn provider(&self, id: ProviderId) -> Option<Arc<dyn Provider>> {
        self.table().get(&id).cloned()
    }

    /// The provider that owns `loc`.
    ///
    /// # Errors
    ///
    /// `Error::Unsupported` when no provider with the location's id is
    /// mounted.
    pub fn resolve(&self, loc: &Location) -> Result<Arc<dyn Provider>, Error> {
        self.provider(loc.provider)
            .ok_or(Error::Unsupported("no provider mounted for this location"))
    }

    /// Ids of the mounted providers, in no particular order.
    #[must_use]
    pub fn ids(&self) -> Vec<ProviderId> {
        self.table().keys().copied().collect()
    }
}

impl std::fmt::Debug for Mounts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Mounts").field("ids", &self.ids()).finish()
    }
}

/// [`Transfer::copy`] that ends at the first item that fails.
///
/// # Errors
///
/// As for [`Transfer::copy`]; `Error::Unsupported` for a special file.
pub async fn copy(
    mounts: &Mounts,
    from: &Location,
    to: &Location,
    opts: CopyOptions,
    progress: ProgressSink,
    cancel: CancelToken,
    pause: &PauseGate,
) -> Result<(), Error> {
    Transfer {
        mounts,
        opts,
        progress,
        cancel,
        pause,
        failures: &Stop,
    }
    .copy(from, to)
    .await
}

/// [`Transfer::move_entry`] that ends at the first item that fails.
///
/// # Errors
///
/// As for [`Transfer::move_entry`]; `Error::Unsupported` for a special file
/// that would have to be copied.
pub async fn move_entry(
    mounts: &Mounts,
    from: &Location,
    to: &Location,
    opts: CopyOptions,
    progress: ProgressSink,
    cancel: CancelToken,
    pause: &PauseGate,
) -> Result<(), Error> {
    let transfer = Transfer {
        mounts,
        opts,
        progress,
        cancel,
        pause,
        failures: &Stop,
    };
    match transfer.move_entry(from, to).await?.ended {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests;
