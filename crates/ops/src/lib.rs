//! The file operations of version 0.1 as [`Action`](ext::Action)s.
//!
//! [`Core`] is the built-in [`Extension`] that registers them: copy, cut and
//! paste, duplicate, move to trash, delete permanently, rename, new file, new
//! folder, copy path, open with the system default, open in the system file
//! manager, open containing folder, pin to side panel and unpin; and, since
//! 0.2, Open with… (the platform's applications for the type or any
//! program, remembered per type in `core.toml`), Paste as link and Create
//! link… (a symbolic link, or a junction or a `.lnk` shortcut where the
//! provider offers them), Select by pattern (a glob or a regular
//! expression, replacing or adding to the selection), Compute hash…
//! (MD5, SHA-1, SHA-256 and BLAKE3 of the selected files in one read each,
//! for the Hash dialogue; [`hash`]) and Mount (a disk image handed to the
//! OS's own mount mechanism through [`platform::Mount`], shown only on the
//! formats this OS mounts; the mounted image is a removable volume whose
//! Eject unmounts it). Navigation,
//! selection and view commands are `Command`s the application handles
//! directly, as is a drag and drop's [`transfer`], which is not an action
//! but runs the same jobs. Restore and Empty trash belong to the trash
//! provider plugin, `ext-vfs-trash`, which serves the Trash view.
//!
//! An action's availability follows the provider's capabilities at the
//! pane's location: Paste, Duplicate and Rename need `WRITE`, Move to trash
//! needs `TRASH`, so a read-only archive or the Trash view hides them
//! instead of failing. New folder, New file and Download… follow
//! `CREATE_DIR`, `CREATE_FILE` and `DOWNLOAD` (SPEC.md, *Capabilities
//! decide what is offered*): where a location that takes writes, or a
//! remote one, lacks the capability, the action is `Disabled` with the
//! provider's reason, which the context menu shows greyed with the reason
//! as its tooltip — *Files live inside a container* at the root of an
//! Azure account — so nothing is offered that then fails.
//!
//! Every operation that touches the filesystem runs as a job on the
//! [`JobRunner`](runtime::JobRunner) the action receives, so `run` returns at
//! once. Reversible operations (move, rename, trash, restore, new file, new
//! folder) return [`ActionOutcome::Undoable`](ext::ActionOutcome::Undoable)
//! with a command whose `undo` and `redo` spawn the reverse and forward jobs;
//! copies and permanent deletes are not undoable, as the spec says, and
//! return [`ActionOutcome::Started`](ext::ActionOutcome::Started). An undo
//! reverses what its job really did, not what was planned: a move moves
//! back the items it moved, a new file or folder goes only while it is
//! empty, and none of them replaces what has a name by now. A step whose
//! job did nothing says so ([`did_nothing`]), and the application passes on
//! to the one before it.
//!
//! No operation puts an entry onto itself. A paste into the folder the
//! items are in already is a duplicate or, after Cut, nothing at all.
//!
//! A copy or move that would land on an existing name asks through
//! [`Conflicts`] — skip, overwrite, rename, apply to all, cancel — and waits
//! for the answer; the application owns the queue and the UI shows the
//! dialogue. Copy, move and duplicate jobs go through the [`Scheduler`]:
//! two that share a source or destination volume run one after the other,
//! jobs on disjoint volumes run in parallel, and a queued job is shown as
//! *Waiting* for the one it waits for.
//!
//! Copy and Cut write to the system's clipboard and Paste reads it
//! (specs/system-integration.md §5): the native list other file managers
//! know, with Rick's own type beside it, which names the entries of every
//! provider. Reading waits for the program that owns the clipboard, so the
//! application does it off its thread with a [`ClipboardReader`] and hands
//! the files over before it runs the action.
//!
//! In the virtual locations (`rick://trash` and the other views of
//! `vfs-rick`) the actions that would write to the location, or operate on
//! trash entries as if they were files, are hidden; the trash actions are
//! available there and nowhere else.

#![forbid(unsafe_code)]

mod clipboard;
mod conflict;
mod containing;
mod core_toml;
mod create;
mod desktop;
mod download;
mod edit;
mod failed;
pub mod hash;
mod link;
mod mount;
mod moving;
mod open;
mod open_with;
pub mod perms;
mod pin;
mod place;
mod remove;
mod schedule;
mod select;
mod track;
mod transfer;

use ext::t;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ext::{
    API_VERSION, ActionCtx, Availability, Capabilities, Extension, Manifest, Platforms, Points,
    Registry, Version,
};
use platform::Platform;
use types::{Entry, EntryKind, Error, ExtId, Location};
use vfs::Mounts;

use crate::place::unsupported;

pub use clipboard::{ClipMode, Clipboard, ClipboardReader};
pub use conflict::{ConflictWaker, Conflicts};
pub use open::{OpenSettings, is_office_document, split_command};
pub use open_with::FILE as OPEN_WITH_FILE;
pub use perms::{Applied, PermissionRequest, PermissionsCommand, Recursion};
pub use pin::{PinStore, pin_command, unpin_command};
pub use schedule::{Lease, ScheduleWaker, Scheduler, VolumeKey, volume_key, volume_keys};
pub use select::{Matcher, matcher};
pub use track::did_nothing;
pub use transfer::{TransferKind, needs_look, to_bring, transfer};

/// Whether the context's location is a virtual one: a view or an overview
/// of `vfs-rick`, which no file operation can write to.
#[must_use]
pub fn is_virtual(ctx: &ActionCtx) -> bool {
    ctx.location.provider == vfs_rick::PROVIDER_ID
}

/// Whether the context stands for the Trash view, whose entries are
/// trashed items rather than files to operate on.
#[must_use]
pub fn is_trash(ctx: &ActionCtx) -> bool {
    vfs_rick::is_trash(&ctx.location)
}

/// Enabled with a selection, disabled without one, hidden in the Trash
/// view, whose entries are not files to operate on.
fn needs_entries(ctx: &ActionCtx) -> Availability {
    if is_trash(ctx) {
        Availability::Hidden
    } else if ctx.selection.is_empty() {
        Availability::Disabled(t!("reason-select-something-first"))
    } else {
        Availability::Enabled
    }
}

/// The built-in extension holding the core operations.
pub struct Core {
    manifest: Manifest,
    state: Arc<State>,
}

/// What every action shares.
struct State {
    mounts: Arc<Mounts>,
    platform: Arc<dyn Platform>,
    pins: Arc<dyn PinStore>,
    conflicts: Arc<Conflicts>,
    scheduler: Arc<Scheduler>,
    // Actions run on the app thread one at a time; the lock is for the
    // `Send + Sync` bound, not for contention.
    /// What a [`ClipboardReader`] read for the paste about to run.
    clipboard: Mutex<Option<Clipboard>>,
    /// Held while the system's clipboard is read, and emptied after a cut.
    reading: Mutex<()>,
    /// The settings the open actions read; without them the defaults.
    open_settings: Option<Arc<dyn OpenSettings>>,
}

impl State {
    fn clipboard(&self) -> MutexGuard<'_, Option<Clipboard>> {
        self.clipboard
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// What the provider can do at `loc`; nothing when none is mounted.
    fn capabilities(&self, loc: &Location) -> Capabilities {
        self.mounts
            .resolve(loc)
            .map_or_default(|p| p.capabilities(loc))
    }

    /// The OS path of `loc` to hand to the system: a local location's
    /// own, or the one its provider names ([`ext::Provider::local_path`]),
    /// as a file in a ZFS snapshot has.
    fn os_path(&self, loc: &Location) -> Result<PathBuf, Error> {
        if loc.provider == vfs_local::PROVIDER_ID {
            return local_path(loc);
        }
        self.mounts
            .resolve(loc)
            .ok()
            .and_then(|p| p.local_path(loc))
            .ok_or_else(|| unsupported(t!("ops-only-local")))
    }

    /// Whether `entry` is a file the system can open: one with an OS path.
    fn has_os_path(&self, entry: &Entry) -> bool {
        entry.kind != EntryKind::Dir && self.os_path(&location_of(entry)).is_ok()
    }

    /// `Hidden` unless the provider at `loc` offers `needed`.
    fn needs(&self, loc: &Location, needed: Capabilities) -> Availability {
        if self.capabilities(loc).contains(needed) {
            Availability::Enabled
        } else {
            Availability::Hidden
        }
    }

    /// Whether `loc` offers what `needed` names, one of the capabilities
    /// that decide what is offered: `Enabled` with it; without it
    /// `Disabled` with the provider's reason, or the kernel's own sentence,
    /// where the location takes writes or is remote, and `Hidden` in a
    /// read-only view (an archive, the Trash), whose menu never had the
    /// entry.
    fn offers(&self, loc: &Location, needed: Capabilities) -> Availability {
        let Ok(provider) = self.mounts.resolve(loc) else {
            return Availability::Hidden;
        };
        let caps = provider.capabilities(loc);
        if caps.contains(needed) {
            Availability::Enabled
        } else if caps.intersects(Capabilities::WRITE | Capabilities::REMOTE) {
            Availability::Disabled(
                provider
                    .unavailable_reason(loc, needed)
                    .unwrap_or_else(|| t!("reason-not-available-here")),
            )
        } else {
            Availability::Hidden
        }
    }
}

impl Core {
    /// The core operations over `mounts`, trashing and opening through
    /// `platform`, pinning into `pins`, asking about name conflicts through
    /// `conflicts`, queueing copies and moves per volume through
    /// `scheduler`.
    #[must_use]
    pub fn new(
        mounts: Arc<Mounts>,
        platform: Arc<dyn Platform>,
        pins: Arc<dyn PinStore>,
        conflicts: Arc<Conflicts>,
        scheduler: Arc<Scheduler>,
    ) -> Self {
        Self {
            manifest: Manifest {
                id: ExtId("core"),
                name: "Core operations",
                description: "Rick's own file operations.",
                icon: "",
                version: Version::new(0, 1, 0),
                api_version: API_VERSION,
                requires: Capabilities::WRITE,
                points: Points::ACTION,
                platforms: Platforms::ALL,
                previews: &[],
                markers: &[],
                permissions: &[],
                connections: &[],
                commands: &[],
            },
            state: Arc::new(State {
                mounts,
                platform,
                pins,
                conflicts,
                scheduler,
                clipboard: Mutex::new(None),
                reading: Mutex::new(()),
                open_settings: None,
            }),
        }
    }

    /// The same operations reading `settings` for what the user chose
    /// about opening files: the editor of *Open in editor*.
    #[must_use]
    pub fn with_open_settings(mut self, settings: Arc<dyn OpenSettings>) -> Self {
        if let Some(state) = Arc::get_mut(&mut self.state) {
            state.open_settings = Some(settings);
        }
        self
    }

    /// The reader that fetches the clipboard for Paste and Paste as link,
    /// off the thread the actions run on.
    #[must_use]
    pub fn clipboard_reader(&self) -> ClipboardReader {
        ClipboardReader(Arc::clone(&self.state))
    }
}

impl std::fmt::Debug for Core {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Core")
            .field("manifest", &self.manifest)
            .finish_non_exhaustive()
    }
}

impl Extension for Core {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn register(&self, reg: &mut Registry) -> Result<(), Error> {
        let s = &self.state;
        reg.action(Arc::new(edit::Copy(Arc::clone(s))));
        reg.action(Arc::new(edit::Cut(Arc::clone(s))));
        reg.action(Arc::new(edit::Paste(Arc::clone(s))));
        reg.action(Arc::new(edit::Duplicate(Arc::clone(s))));
        reg.action(Arc::new(remove::Trash(Arc::clone(s))));
        reg.action(Arc::new(remove::Delete(Arc::clone(s))));
        reg.action(Arc::new(create::Rename(Arc::clone(s))));
        reg.action(Arc::new(create::NewFile(Arc::clone(s))));
        reg.action(Arc::new(create::NewFolder(Arc::clone(s))));
        reg.action(Arc::new(open::CopyName(Arc::clone(s))));
        reg.action(Arc::new(open::CopyPath(Arc::clone(s))));
        reg.action(Arc::new(open::CopyPathAndName(Arc::clone(s))));
        reg.action(Arc::new(open::OpenDefault(Arc::clone(s))));
        reg.action(Arc::new(open::OpenInEditor(Arc::clone(s))));
        reg.action(Arc::new(open::BrowseContents(Arc::clone(s))));
        reg.action(Arc::new(desktop::SetDesktopBackground(Arc::clone(s))));
        reg.action(Arc::new(download::Download(Arc::clone(s))));
        reg.action(Arc::new(open::Reveal(Arc::clone(s))));
        reg.action(Arc::new(containing::OpenContaining));
        reg.action(Arc::new(containing::OpenContainingInTab));
        reg.action(Arc::new(pin::Pin(Arc::clone(s))));
        reg.action(Arc::new(pin::Unpin(Arc::clone(s))));
        reg.action(Arc::new(open_with::OpenWith(Arc::clone(s))));
        reg.action(Arc::new(link::PasteAsLink(Arc::clone(s))));
        reg.action(Arc::new(link::CreateLink(Arc::clone(s))));
        reg.action(Arc::new(select::SelectByPattern));
        reg.action(Arc::new(hash::Hash(Arc::clone(s))));
        reg.action(Arc::new(mount::MountImage(Arc::clone(s))));
        Ok(())
    }
}

/// The location of an entry.
fn location_of(entry: &Entry) -> Location {
    Location::new(entry.id.provider, entry.path.clone())
}

/// The last path component of an entry, falling back to its display name.
fn file_name(entry: &Entry) -> Vec<u8> {
    entry
        .path
        .file_name()
        .map_or_else(|| entry.name.as_bytes().to_vec(), <[u8]>::to_vec)
}

/// `name` inside `dir`.
fn inside(dir: &Location, name: &[u8]) -> Location {
    Location::new(dir.provider, dir.path.join(name))
}

/// The OS path of a local location; other providers have none.
fn local_path(loc: &Location) -> Result<PathBuf, Error> {
    if loc.provider != vfs_local::PROVIDER_ID {
        return Err(unsupported(t!("ops-only-local")));
    }
    platform::paths::to_path(&loc.path)
}

/// "3 items" or the one entry's name.
fn describe(entries: &[Entry]) -> String {
    match entries {
        [one] => one.name.clone(),
        many => t!("job-items", count = many.len()),
    }
}

#[cfg(test)]
mod tests;
