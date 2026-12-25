//! Paste as link (Mod+Shift+V) and Create link…: a link to each clipboard
//! item, or to each selected item in a chosen folder. A symbolic link
//! everywhere; where the provider offers them (Windows) a choice between a
//! symbolic link, a directory junction and a `.lnk` shortcut. Undo removes
//! the links.

use ext::t;
use std::collections::HashSet;
use std::sync::Arc;

use ext::{
    Action, ActionCtx, ActionGroup, ActionId, ActionOutcome, Availability, Capabilities,
    Continuation, Field, Form, FormLater, Key, LinkKind, Modifiers, Shortcut, UiHost, UndoCommand,
};
use runtime::JobRunner;
use types::{Entry, EntryKind, Error, Location, Progress};
use vfs::Mounts;

use crate::conflict::name_of;
use crate::moving::Seen;
use crate::place::{is_refusal, refusal};
use crate::track::{Track, nothing, whole};
use crate::{State, describe, file_name, inside, is_trash, location_of, needs_entries};

/// The link kinds a provider offers, in the order the choice lists them.
fn kinds_for(caps: Capabilities) -> Vec<LinkKind> {
    let mut kinds = Vec::new();
    if caps.contains(Capabilities::SYMLINK) {
        kinds.push(LinkKind::Symbolic);
    }
    if caps.contains(Capabilities::JUNCTION) {
        kinds.push(LinkKind::Junction);
    }
    if caps.contains(Capabilities::SHORTCUT) {
        kinds.push(LinkKind::Shortcut);
    }
    kinds
}

/// The question which kind of link to make, of the `kinds` on offer.
fn kind_form(kinds: &[LinkKind], title: &str) -> Form {
    Form::new(title, "Create").field(Field::choice(
        "kind",
        "Kind of link",
        kinds.iter().map(|k| k.label()).collect(),
        0,
    ))
}

/// The name a link to `entry` takes in its folder: the entry's name, with
/// `.lnk` for a shortcut.
fn link_name(entry: &Entry, kind: LinkKind) -> Vec<u8> {
    let mut name = file_name(entry);
    if kind == LinkKind::Shortcut {
        name.extend_from_slice(b".lnk");
    }
    name
}

/// Plans one link per item into `folder`, under a free name each.
fn plan(
    mounts: &Mounts,
    items: &[Entry],
    folder: &Location,
    kind: LinkKind,
) -> Result<Vec<(Location, Location)>, Error> {
    let provider = mounts.resolve(folder)?;
    let mut places = HashSet::new();
    let mut links = Vec::with_capacity(items.len());
    let naming = async {
        for item in items {
            if kind == LinkKind::Junction && item.kind != EntryKind::Dir {
                return Err(Error::Unsupported("a junction points to a folder"));
            }
            let name = String::from_utf8_lossy(&link_name(item, kind)).into_owned();
            let mut at = inside(folder, name.as_bytes());
            let mut n = 1;
            // Two items of one name come from two folders.
            while places.contains(&at) || provider.stat(&at).await.is_ok() {
                n += 1;
                if n > 9_999 {
                    return Err(Error::Unsupported("too many links with that name"));
                }
                at = inside(folder, types::numbered_name(&name, n).as_bytes());
            }
            places.insert(at.clone());
            links.push((location_of(item), at));
        }
        Ok(())
    };
    // A paste runs when the clipboard was read, and the caller may be
    // inside the runtime then, where blocking on it is refused.
    std::thread::scope(|scope| scope.spawn(|| runtime::block_on(naming)).join())
        .unwrap_or(Err(Error::Unsupported("the links could not be named")))?;
    Ok(links)
}

/// Creates links forward, removes them back: those it created, and only as
/// long as they are the links it created.
struct LinkCommand {
    mounts: Arc<Mounts>,
    /// (target, link) pairs.
    links: Vec<(Location, Location)>,
    kind: LinkKind,
    label: String,
    /// The links that are there, by this command, with their places.
    made: Track<Vec<(Location, Entry)>>,
}

/// Whether `now` is the link that was `made`.
fn is_that_link(made: &Entry, now: &Entry) -> bool {
    match (&made.kind, &now.kind) {
        (EntryKind::Symlink { target: a, .. }, EntryKind::Symlink { target: b, .. }) => a == b,
        // A shortcut is a file.
        _ => Seen::of(made).is(now),
    }
}

/// Removes the link that was `made` at `at`; anything else there stays.
async fn remove_link(mounts: &Mounts, at: &Location, made: &Entry) -> Result<(), Error> {
    let provider = mounts.resolve(at)?;
    match provider.stat(at).await {
        Ok(now) if is_that_link(made, &now) => {}
        Ok(_) => return Err(refusal(t!("ops-undo-other-link", name = name_of(at)))),
        Err(Error::NotFound) => return Ok(()),
        Err(error) => return Err(error),
    }
    match provider.remove(at, ext::RemoveMode::Permanent).await {
        Err(Error::NotFound) => Ok(()),
        result => result,
    }
}

impl UndoCommand for LinkCommand {
    fn undo(&self, jobs: &JobRunner) -> Result<(), Error> {
        if self.made.idle() && self.made.state().is_empty() {
            return Err(nothing());
        }
        let (mounts, made) = (Arc::clone(&self.mounts), self.made.clone());
        jobs.spawn_named(format!("Undo {}", self.label), move |job| {
            whole(async move {
                let _turn = made.turn().await;
                let links = made.state().clone();
                let total = links.len() as u64;
                let mut failed = None;
                for (done, (at, link)) in links.iter().enumerate() {
                    job.progress.report(Progress::Items {
                        done: done as u64,
                        total: Some(total),
                    });
                    if job.cancel.is_cancelled() {
                        return Err(Error::Cancelled);
                    }
                    let result = remove_link(&mounts, at, link).await;
                    // What is no longer the link is none of this step's.
                    if result.as_ref().map_or_else(is_refusal, |()| true) {
                        made.state().retain(|(kept, _)| kept != at);
                    }
                    if let Err(error) = result {
                        failed.get_or_insert(error);
                    }
                }
                failed.map_or(Ok(()), Err)
            })
        });
        Ok(())
    }

    fn redo(&self, jobs: &JobRunner) -> Result<(), Error> {
        let mounts = Arc::clone(&self.mounts);
        let (links, kind, made) = (self.links.clone(), self.kind, self.made.clone());
        jobs.spawn_named(self.label.clone(), move |job| {
            whole(async move {
                let _turn = made.turn().await;
                let total = links.len() as u64;
                for (done, (target, at)) in links.iter().enumerate() {
                    job.progress.report(Progress::Items {
                        done: done as u64,
                        total: Some(total),
                    });
                    if job.cancel.is_cancelled() {
                        return Err(Error::Cancelled);
                    }
                    // After an undo that was refused some are there still.
                    if made.state().iter().any(|(there, _)| there == at) {
                        continue;
                    }
                    let link = mounts.resolve(at)?.link(target, at, kind).await?;
                    made.state().push((at.clone(), link));
                }
                job.progress.report(Progress::Items {
                    done: total,
                    total: Some(total),
                });
                Ok(())
            })
        });
        Ok(())
    }

    fn label(&self) -> String {
        self.label.clone()
    }
}

/// Builds and starts the command for links of `kind` to `items` in
/// `folder`.
fn link_items(
    state: &State,
    jobs: &JobRunner,
    items: &[Entry],
    folder: &Location,
    kind: LinkKind,
) -> Result<ActionOutcome, Error> {
    let links = plan(&state.mounts, items, folder, kind)?;
    let command = LinkCommand {
        mounts: Arc::clone(&state.mounts),
        label: format!("Link {} into {}", describe(items), name_of(folder)),
        links,
        kind,
        made: Track::default(),
    };
    command.redo(jobs)?;
    Ok(ActionOutcome::Undoable(Box::new(command)))
}

/// Links to the clipboard's items in the current folder.
pub(crate) struct PasteAsLink(pub(crate) Arc<State>);

impl Action for PasteAsLink {
    fn id(&self) -> ActionId {
        crate::clipboard::PASTE_LINK
    }
    fn label(&self) -> String {
        t!("action-paste-as-link")
    }
    fn group(&self) -> ActionGroup {
        ActionGroup::Core
    }
    fn default_shortcut(&self) -> Option<Shortcut> {
        Some(Shortcut {
            modifiers: Modifiers::MOD | Modifiers::SHIFT,
            key: Key::Char('v'),
        })
    }
    fn availability(&self, ctx: &ActionCtx) -> Availability {
        if crate::is_virtual(ctx) {
            return Availability::Hidden;
        }
        if kinds_for(self.0.capabilities(&ctx.location)).is_empty() {
            return Availability::Hidden;
        }
        if self.0.platform.holds_files() {
            Availability::Enabled
        } else {
            Availability::Disabled(t!("reason-nothing-to-paste"))
        }
    }
    fn run(
        &self,
        ctx: ActionCtx,
        jobs: &JobRunner,
        _ui: &dyn UiHost,
    ) -> Result<ActionOutcome, Error> {
        let Some(clipboard) = self.0.take_clipboard(self.id(), &ctx.location)? else {
            return Ok(ActionOutcome::Done);
        };
        let kinds = kinds_for(self.0.capabilities(&ctx.location));
        let (items, folder) = (clipboard.items, ctx.location);
        if let [kind] = kinds[..] {
            return link_items(&self.0, jobs, &items, &folder, kind);
        }
        // Asked as a form of its own, not by running the action again with
        // the answer: the clipboard was read for this run.
        let title = "Paste as link";
        let (sender, later) = FormLater::channel();
        let form = kind_form(&kinds, title);
        let (state, jobs) = (Arc::clone(&self.0), jobs.clone());
        let then = Continuation::new(title, move |values| {
            let kind = values.and_then(|values| kinds.get(values.choice("kind")).copied());
            match kind {
                Some(kind) => link_items(&state, &jobs, &items, &folder, kind),
                None => Ok(ActionOutcome::Done),
            }
        });
        // The receiver is right here.
        let _ = sender.send((form, then));
        Ok(ActionOutcome::Later(later))
    }
}

/// Links to the selection in a chosen folder.
pub(crate) struct CreateLink(pub(crate) Arc<State>);

impl Action for CreateLink {
    fn id(&self) -> ActionId {
        ActionId("core.create_link")
    }
    fn label(&self) -> String {
        t!("action-create-link")
    }
    fn group(&self) -> ActionGroup {
        ActionGroup::Core
    }
    fn default_shortcut(&self) -> Option<Shortcut> {
        None
    }
    fn availability(&self, ctx: &ActionCtx) -> Availability {
        if is_trash(ctx) || crate::is_virtual(ctx) {
            return Availability::Hidden;
        }
        if kinds_for(self.0.capabilities(&ctx.location)).is_empty() {
            return Availability::Hidden;
        }
        needs_entries(ctx)
    }
    fn run(
        &self,
        ctx: ActionCtx,
        jobs: &JobRunner,
        ui: &dyn UiHost,
    ) -> Result<ActionOutcome, Error> {
        if ctx.selection.is_empty() {
            return Ok(ActionOutcome::Done);
        }
        let kinds = kinds_for(self.0.capabilities(&ctx.location));
        let current = crate::local_path(&ctx.location).map_or_default(|p| p.display().to_string());
        let mut form = Form::new(
            format!("Create link to {}", describe(&ctx.selection)),
            "Create",
        )
        .field(Field::folder("folder", "Create the link in", current));
        if kinds.len() > 1 {
            form = form.field(Field::choice(
                "kind",
                "Kind of link",
                kinds.iter().map(|k| k.label()).collect(),
                0,
            ));
        }
        let Some(values) = ui.form(form) else {
            return Ok(ActionOutcome::Done);
        };
        let folder_text = values.text("folder").trim().to_owned();
        if folder_text.is_empty() {
            return Err(Error::Unsupported("name the folder for the link"));
        }
        let folder = Location::new(
            ctx.location.provider,
            platform::paths::from_path(std::path::Path::new(&folder_text)),
        );
        let kind = kinds
            .get(if kinds.len() > 1 {
                values.choice("kind")
            } else {
                0
            })
            .copied()
            .ok_or(Error::Unsupported("this location takes no links"))?;
        let links = plan(&self.0.mounts, &ctx.selection, &folder, kind)?;
        let command = LinkCommand {
            mounts: Arc::clone(&self.0.mounts),
            label: format!(
                "Link {} into {}",
                describe(&ctx.selection),
                name_of(&folder)
            ),
            links,
            kind,
            made: Track::default(),
        };
        command.redo(jobs)?;
        Ok(ActionOutcome::Undoable(Box::new(command)))
    }
}
