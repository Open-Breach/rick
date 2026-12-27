//! What is in the trash, across the boundary.

use std::time::SystemTime;

use ext::TrashedItem;
use types::VPath;

use crate::args::{Args, Fault, Pack, missing};

impl Pack<'_> {
    /// Something in the trash, as a
    /// [`TRASHED_ITEM`](crate::contract::TRASHED_ITEM).
    pub fn trashed(&mut self, item: &TrashedItem) {
        self.path("original", VPath::from_os_str(item.original.as_os_str()));
        self.path("trashed", VPath::from_os_str(item.trashed.as_os_str()));
        self.time("deleted_at", item.deleted_at);
    }
}

impl Args<'_> {
    /// Something in the trash. One whose time no clock can hold was thrown
    /// away long ago.
    ///
    /// # Errors
    ///
    /// [`Fault::Bad`] when it does not say where it was or lies.
    pub fn trashed(&self) -> Result<TrashedItem, Fault> {
        let path = |name| self.system_path(name).ok_or_else(|| missing(name));
        Ok(TrashedItem {
            original: path("original")?,
            trashed: path("trashed")?,
            deleted_at: self.time("deleted_at").unwrap_or(SystemTime::UNIX_EPOCH),
        })
    }
}
