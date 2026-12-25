//! What Copy and Cut put on the system's clipboard and what Paste finds
//! there (specs/system-integration.md §5).
//!
//! The clipboard is the system's alone; Rick keeps no list of its own.
//! Reading it waits for the program that owns it, so the application reads
//! it off its thread with a [`ClipboardReader`] and hands what it found to
//! the paste ([`ClipboardReader::hand_over`]), which takes it from there.

use std::path::{Component, Path};
use std::sync::{Arc, PoisonError};

use ext::ActionId;
use platform::{ClipboardEntry, ClipboardFiles};
use types::{Attrs, Entry, EntryId, EntryKind, Error, Location};
use vfs_local::PROVIDER_ID as LOCAL;

use crate::place::{Destination, Place, outermost};
use crate::{State, file_name, local_path, location_of};

/// *Paste*.
pub(crate) const PASTE: ActionId = ActionId("core.paste");
/// *Paste as link*.
pub(crate) const PASTE_LINK: ActionId = ActionId("core.paste_link");

/// Whether Paste copies or moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipMode {
    /// Paste copies; the clipboard keeps its items.
    Copy,
    /// Paste moves; the clipboard is emptied afterwards.
    Cut,
}

/// The files a paste found on the clipboard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Clipboard {
    /// The entries, with their locations; for Paste without those that lie
    /// in another one. They are made from the paths on
    /// the clipboard: only the location, the name and the kind are known.
    pub items: Vec<Entry>,
    /// Copy or move.
    pub mode: ClipMode,
    /// Where each item is, seen from the folder Paste puts them into, found
    /// out with the reading; empty for *Paste as link*, which does not ask.
    pub(crate) places: Vec<Place>,
}

/// Reads the clipboard for the pasting actions, on any thread.
#[derive(Clone)]
pub struct ClipboardReader(pub(crate) Arc<State>);

impl std::fmt::Debug for ClipboardReader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClipboardReader").finish_non_exhaustive()
    }
}

impl ClipboardReader {
    /// Whether `action` pastes, and so needs [`read`](Self::read) first.
    #[must_use]
    pub fn feeds(action: ActionId) -> bool {
        action == PASTE || action == PASTE_LINK
    }

    /// The files on the clipboard for `action` in the folder `into`, `None`
    /// when there are none. For Paste, files that were cut are taken: the
    /// clipboard is emptied, if it still holds what Rick put there, unless
    /// the paste will move nothing. Blocks for as long as the owner of the
    /// clipboard takes, up to some seconds, and then the file systems the
    /// items are on, which are asked about each.
    ///
    /// # Errors
    ///
    /// The clipboard's error, or `Error::Unsupported` for an entry that
    /// names no location of this Rick.
    pub fn read(&self, action: ActionId, into: &Location) -> Result<Option<Clipboard>, Error> {
        self.0.read_clipboard(action, into)
    }

    /// Gives what [`read`](Self::read) found to the next paste that runs.
    pub fn hand_over(&self, clipboard: Clipboard) {
        *self.0.clipboard() = Some(clipboard);
    }
}

/// Whether a paste moves any of the items at `places`: one is elsewhere,
/// and none is the folder pasted into or holds it, for which the paste is
/// refused.
fn brings(places: &[Place]) -> bool {
    places.contains(&Place::Elsewhere) && !places.contains(&Place::Around)
}

impl State {
    /// Writes `items` to the system's clipboard in every format it takes.
    pub(crate) fn write_clipboard(&self, items: &[Entry], mode: ClipMode) -> Result<(), Error> {
        let mut files = ClipboardFiles {
            cut: mode == ClipMode::Cut,
            ..ClipboardFiles::default()
        };
        let mut lines = Vec::with_capacity(items.len());
        for item in items {
            let loc = location_of(item);
            // A file inside an archive or on a server has no path here:
            // other programs see it as a line of text only.
            if let Ok(path) = self.os_path(&loc) {
                lines.push(path.display().to_string());
                files.paths.push(path);
            } else {
                lines.push(loc.path.to_string_lossy().into_owned());
            }
            files.entries.push(ClipboardEntry {
                provider: loc.provider.0.to_owned(),
                path: loc.path,
            });
        }
        files.text = lines.join("\n");
        self.platform.set_files(&files)
    }

    /// What the paste that runs now works on: what was handed over, or,
    /// where nobody read the clipboard before, what is on it.
    pub(crate) fn take_clipboard(
        &self,
        action: ActionId,
        into: &Location,
    ) -> Result<Option<Clipboard>, Error> {
        let handed = self.clipboard().take();
        match handed {
            Some(clipboard) => Ok(Some(clipboard)),
            None => self.read_clipboard(action, into),
        }
    }

    fn read_clipboard(
        &self,
        action: ActionId,
        into: &Location,
    ) -> Result<Option<Clipboard>, Error> {
        // One at a time: of two pastes in quick succession only the first
        // finds the files that were cut.
        let _one = self.reading.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(files) = self.platform.files()? else {
            return Ok(None);
        };
        let locations = self.locations(&files)?;
        if locations.is_empty() {
            return Ok(None);
        }
        let items = runtime::block_on(async {
            let mut items = Vec::with_capacity(locations.len());
            for loc in locations {
                items.push(self.entry_at(loc, action == PASTE_LINK).await?);
            }
            Ok::<_, Error>(items)
        })?;
        let items = if action == PASTE {
            outermost(items, location_of)
        } else {
            items
        };
        let mode = if files.cut {
            ClipMode::Cut
        } else {
            ClipMode::Copy
        };
        let places = if action == PASTE {
            let mut destination = Destination::new(&self.mounts, into);
            let locations = items.iter().map(location_of);
            locations.map(|item| destination.place_of(&item)).collect()
        } else {
            Vec::new()
        };
        if mode == ClipMode::Cut
            && brings(&places)
            && let Err(error) = self.clear_if_still(&files)
        {
            tracing::warn!(%error, "the clipboard was not cleared after a cut");
        }
        Ok(Some(Clipboard {
            items,
            mode,
            places,
        }))
    }

    /// Empties the clipboard of `read`. Looking at every item took a while,
    /// and what the user copied in Rick meanwhile stays.
    fn clear_if_still(&self, read: &ClipboardFiles) -> Result<(), Error> {
        if self.platform.files()?.as_ref() == Some(read) {
            self.platform.clear_files()?;
        }
        Ok(())
    }

    /// The locations `files` name. Another program may have written them:
    /// a provider is one that is mounted, never a new name, and a local
    /// path starts at a root.
    fn locations(&self, files: &ClipboardFiles) -> Result<Vec<Location>, Error> {
        let mounted = self.mounts.ids();
        let named = files.entries.iter().map(|entry| -> Result<_, Error> {
            let provider =
                mounted
                    .iter()
                    .find(|id| id.0 == entry.provider)
                    .ok_or(Error::Unsupported(
                        "the clipboard names an unknown location",
                    ))?;
            Ok(Location::new(*provider, entry.path.clone()))
        });
        let native = files
            .paths
            .iter()
            .map(|path| Ok(Location::new(LOCAL, platform::paths::from_path(path))));
        named
            .chain(native)
            .map(|loc| {
                let loc = loc?;
                if loc.provider == LOCAL && !local_path(&loc)?.is_absolute() {
                    return Err(Error::Unsupported("the clipboard names a relative path"));
                }
                Ok(loc)
            })
            .collect()
    }

    /// An entry for `loc`, whose name is one a file can be pasted under.
    /// The kind is looked up for local files, and everywhere when a link
    /// is to be made, which depends on it; a copy finds it out itself.
    async fn entry_at(&self, loc: Location, for_link: bool) -> Result<Entry, Error> {
        let mut entry = Entry {
            id: EntryId::new(loc.provider, 0),
            name: String::new(),
            path: loc.path.clone(),
            kind: EntryKind::Other,
            size: None,
            created: None,
            modified: None,
            accessed: None,
            attrs: Attrs::default(),
            mime: None,
        };
        let name = file_name(&entry);
        // `..`, a drive's root and a name with a drive in it would land
        // outside the folder that is pasted into.
        let path = platform::paths::to_path(&types::VPath::from_bytes(name.clone()))?;
        let mut parts = Path::new(&path).components();
        if !matches!(
            (parts.next(), parts.next()),
            (Some(Component::Normal(_)), None)
        ) {
            return Err(Error::Unsupported("the clipboard names no file or folder"));
        }
        entry.name = String::from_utf8_lossy(&name).into_owned();
        if (for_link || loc.provider == LOCAL)
            && let Ok(found) = self.mounts.resolve(&loc)?.stat(&loc).await
        {
            entry.kind = found.kind;
        }
        Ok(entry)
    }
}
