//! Rename, New file and New folder.

use ext::t;
use std::sync::Arc;

use ext::{
    Action, ActionCtx, ActionGroup, ActionId, ActionOutcome, Availability, Capabilities, Key,
    Modifiers, Shortcut, Text, UiHost, UndoCommand, WriteOptions,
};
use runtime::JobRunner;
use tokio::io::AsyncWriteExt;
use types::{EntryKind, Error, Location};
use vfs::Mounts;

use crate::edit::parent;
use crate::place::{remove_empty, taken};
use crate::track::{Track, nothing, whole};
use crate::{State, inside, location_of};

/// Renames the one selected entry.
pub(crate) struct Rename(pub(crate) Arc<State>);

impl Action for Rename {
    fn id(&self) -> ActionId {
        ActionId("core.rename")
    }
    fn label(&self) -> Text {
        Text("action-rename")
    }
    fn group(&self) -> ActionGroup {
        ActionGroup::Core
    }
    fn default_shortcut(&self) -> Option<Shortcut> {
        Some(Shortcut {
            modifiers: Modifiers::empty(),
            key: Key::F(2),
        })
    }
    fn availability(&self, ctx: &ActionCtx) -> Availability {
        match self.0.needs(&ctx.location, Capabilities::WRITE) {
            Availability::Enabled => {}
            hidden => return hidden,
        }
        match ctx.selection.len() {
            1 => Availability::Enabled,
            0 => Availability::Disabled(t!("reason-select-an-entry-first")),
            _ => Availability::Disabled(t!("reason-select-one-entry-to-rename")),
        }
    }
    fn run(
        &self,
        ctx: ActionCtx,
        jobs: &JobRunner,
        ui: &dyn UiHost,
    ) -> Result<ActionOutcome, Error> {
        let Some(entry) = ctx.selection.first() else {
            return Ok(ActionOutcome::Done);
        };
        let Some(new_name) = ui.prompt(&t!("action-rename"), &entry.name) else {
            return Ok(ActionOutcome::Done);
        };
        if new_name.is_empty() || new_name == entry.name {
            return Ok(ActionOutcome::Done);
        }
        let from = location_of(entry);
        let dir = Location::new(from.provider, parent(&from.path));
        let command = RenameCommand {
            mounts: Arc::clone(&self.0.mounts),
            to: inside(&dir, new_name.as_bytes()),
            label: t!(
                "job-rename",
                name = entry.name.as_str(),
                new = new_name.as_str(),
            ),
            from,
            renamed: Track::new(false),
        };
        command.redo(jobs)?;
        Ok(ActionOutcome::Undoable(Box::new(command)))
    }
}

/// Renames an entry; undo gives it its old name back. Neither replaces an
/// entry that has the name.
struct RenameCommand {
    mounts: Arc<Mounts>,
    from: Location,
    to: Location,
    label: String,
    /// Whether the entry has its new name.
    renamed: Track<bool>,
}

impl RenameCommand {
    /// Spawns the job that brings the entry to its new name, or `back`.
    fn spawn(&self, jobs: &JobRunner, name: String, back: bool) {
        let (mut from, mut to) = (self.from.clone(), self.to.clone());
        if back {
            std::mem::swap(&mut from, &mut to);
        }
        let (mounts, renamed) = (Arc::clone(&self.mounts), self.renamed.clone());
        jobs.spawn_named(name, move |_job| {
            whole(async move {
                let _turn = renamed.turn().await;
                if *renamed.state() != back {
                    return Ok(());
                }
                let result = mounts.resolve(&from)?.rename(&from, &to).await;
                result.map_err(|e| taken(e, &to))?;
                *renamed.state() = !back;
                Ok(())
            })
        });
    }
}

impl UndoCommand for RenameCommand {
    fn undo(&self, jobs: &JobRunner) -> Result<(), Error> {
        if self.renamed.idle() && !*self.renamed.state() {
            return Err(nothing());
        }
        self.spawn(jobs, t!("job-undo", step = self.label.as_str()), true);
        Ok(())
    }

    fn redo(&self, jobs: &JobRunner) -> Result<(), Error> {
        // After an undo that was refused the entry still has its new name.
        if !(self.renamed.idle() && *self.renamed.state()) {
            self.spawn(jobs, self.label.clone(), false);
        }
        Ok(())
    }

    fn label(&self) -> String {
        self.label.clone()
    }
}

/// What New file and New folder create.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Created {
    File,
    Folder,
}

/// Creates an empty entry; undo removes it while it is empty.
struct CreateCommand {
    mounts: Arc<Mounts>,
    at: Location,
    kind: Created,
    label: String,
    /// Whether the entry was created, by this command.
    created: Track<bool>,
}

impl UndoCommand for CreateCommand {
    fn undo(&self, jobs: &JobRunner) -> Result<(), Error> {
        if self.created.idle() && !*self.created.state() {
            return Err(nothing());
        }
        let (mounts, at) = (Arc::clone(&self.mounts), self.at.clone());
        let created = self.created.clone();
        let kind = match self.kind {
            Created::File => EntryKind::File,
            Created::Folder => EntryKind::Dir,
        };
        jobs.spawn_named(t!("job-undo", step = self.label.as_str()), move |_job| {
            whole(async move {
                let _turn = created.turn().await;
                if !*created.state() {
                    return Ok(());
                }
                let result = remove_empty(&mounts, &at, kind).await;
                if matches!(result, Ok(()) | Err(Error::NotFound)) {
                    *created.state() = false;
                }
                result
            })
        });
        Ok(())
    }

    fn redo(&self, jobs: &JobRunner) -> Result<(), Error> {
        // After an undo that was refused the entry is still there.
        if self.created.idle() && *self.created.state() {
            return Ok(());
        }
        let (mounts, at, kind) = (Arc::clone(&self.mounts), self.at.clone(), self.kind);
        let created = self.created.clone();
        jobs.spawn_named(self.label.clone(), move |_job| {
            whole(async move {
                let _turn = created.turn().await;
                if *created.state() {
                    return Ok(());
                }
                let provider = mounts.resolve(&at)?;
                match kind {
                    Created::Folder => {
                        provider.create_dir(&at).await?;
                    }
                    Created::File => {
                        let mut writer = provider
                            .open_write(&at, WriteOptions { overwrite: false })
                            .await?;
                        writer.shutdown().await.map_err(Error::from_io)?;
                    }
                }
                *created.state() = true;
                Ok(())
            })
        });
        Ok(())
    }

    fn label(&self) -> String {
        self.label.clone()
    }
}

fn create(
    state: &State,
    ctx: &ActionCtx,
    ui: &dyn UiHost,
    jobs: &JobRunner,
    kind: Created,
) -> Result<ActionOutcome, Error> {
    // The suggested name is one on the disk, the same in every language.
    let (title, suggested) = match kind {
        Created::File => (t!("action-new-file"), "New file.txt"),
        Created::Folder => (t!("action-new-folder"), "New folder"),
    };
    let Some(name) = ui.prompt(&title, suggested) else {
        return Ok(ActionOutcome::Done);
    };
    if name.is_empty() {
        return Ok(ActionOutcome::Done);
    }
    let at = inside(&ctx.location, name.as_bytes());
    // A folder's name is checked against the provider's own rules before
    // any request goes out: a container's, at the root of an account.
    if kind == Created::Folder
        && let Some(problem) = state.mounts.resolve(&at)?.name_problem(&at)
    {
        ui.notify(ext::Level::Warning, &problem);
        return Ok(ActionOutcome::Done);
    }
    let command = CreateCommand {
        mounts: Arc::clone(&state.mounts),
        at,
        kind,
        label: match kind {
            Created::File => t!("job-new-file", name = name.as_str()),
            Created::Folder => t!("job-new-folder", name = name.as_str()),
        },
        created: Track::new(false),
    };
    command.redo(jobs)?;
    Ok(ActionOutcome::Undoable(Box::new(command)))
}

/// Creates an empty file in the current location.
pub(crate) struct NewFile(pub(crate) Arc<State>);

impl Action for NewFile {
    fn id(&self) -> ActionId {
        ActionId("core.new_file")
    }
    fn label(&self) -> Text {
        Text("action-new-file")
    }
    fn group(&self) -> ActionGroup {
        ActionGroup::Core
    }
    // Mod+N opens a new window (SPEC.md "Windows"; QUESTIONS.md 66), so New
    // file has no default binding until the spec names one.
    fn default_shortcut(&self) -> Option<Shortcut> {
        None
    }
    fn availability(&self, ctx: &ActionCtx) -> Availability {
        self.0.offers(&ctx.location, Capabilities::CREATE_FILE)
    }
    fn run(
        &self,
        ctx: ActionCtx,
        jobs: &JobRunner,
        ui: &dyn UiHost,
    ) -> Result<ActionOutcome, Error> {
        create(&self.0, &ctx, ui, jobs, Created::File)
    }
}

/// Creates a folder in the current location.
pub(crate) struct NewFolder(pub(crate) Arc<State>);

impl Action for NewFolder {
    fn id(&self) -> ActionId {
        ActionId("core.new_folder")
    }
    fn label(&self) -> Text {
        Text("action-new-folder")
    }
    fn group(&self) -> ActionGroup {
        ActionGroup::Core
    }
    fn default_shortcut(&self) -> Option<Shortcut> {
        Some(Shortcut {
            modifiers: Modifiers::MOD | Modifiers::SHIFT,
            key: Key::Char('n'),
        })
    }
    fn availability(&self, ctx: &ActionCtx) -> Availability {
        self.0.offers(&ctx.location, Capabilities::CREATE_DIR)
    }
    fn run(
        &self,
        ctx: ActionCtx,
        jobs: &JobRunner,
        ui: &dyn UiHost,
    ) -> Result<ActionOutcome, Error> {
        create(&self.0, &ctx, ui, jobs, Created::Folder)
    }
}
