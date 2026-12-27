//! Bulk rename, as a plugin: a pattern, find and replace, a case change,
//! a live preview with clash detection, one undoable job.
//!
//! The action shows a form ([`ext::Form`]) whose preview is computed by
//! [`plan()`] from the selected entries as the rules are typed; a problem in
//! any row keeps the form from being confirmed. The renames then run as
//! one job, through temporary names where two entries swap their names or a
//! name changes only its case, and come back the same way on undo. Neither
//! replaces an entry that has taken one of the names meanwhile: whatever
//! goes wrong, the job puts every name back and says why.
//!
//! The crate builds as a `cdylib` the plugin host loads from
//! `plugins/action-rename/` and as an `rlib` for the binary's opt-in
//! `action-rename` feature and the tests.

// `deny`, not `forbid`: the entry point's `#[no_mangle]` carries its own
// allowance (QUESTIONS.md 82).
#![deny(unsafe_code)]

pub mod plan;

use ext::i18n::label;
use ext::t;
use std::collections::HashMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::SystemTime;

use ext::{
    API_VERSION, Action, ActionCtx, ActionGroup, ActionId, ActionOutcome, ActionRole, Availability,
    Capabilities, Extension, Field, Form, JobRunner, Key, Manifest, MenuPlace, Modifiers,
    Platforms, Points, PreviewRow, Registry, Shortcut, Text, UiHost, UndoCommand, Values, Version,
};
use sys::fs::rename_no_replace;
use types::{Entry, Error, ExtId, Location, Progress, ProviderId};

pub use plan::{Case, Folder, Planned, Rules, plan};

/// The extension id.
pub const ID: ExtId = ExtId("action-rename");

/// The action id.
pub const BULK: ActionId = ActionId("rename.bulk");

/// The extension: one action.
#[derive(Debug)]
pub struct RenameExtension {
    manifest: Manifest,
}

impl Default for RenameExtension {
    fn default() -> Self {
        Self::new()
    }
}

impl RenameExtension {
    /// The extension, with the crate's version in its manifest.
    #[must_use]
    pub fn new() -> Self {
        Self {
            manifest: Manifest {
                id: ID,
                name: "Bulk rename",
                description: "Renames many files at once: a pattern with name, extension, counter and date, find and replace with regular expressions and case changes, with a live preview. One undo takes it all back.",
                icon: "PENCIL_SIMPLE",
                version: Version::parse(env!("CARGO_PKG_VERSION"))
                    .unwrap_or_else(|_| Version::new(0, 0, 0)),
                api_version: API_VERSION,
                requires: Capabilities::RENAME,
                points: Points::ACTION,
                platforms: Platforms::ALL,
                previews: &[],
                markers: &[],
                permissions: &[ext::permission::FILESYSTEM],
                connections: &[],
                commands: &[],
            },
        }
    }
}

impl Extension for RenameExtension {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn register(&self, reg: &mut Registry) -> Result<(), Error> {
        reg.translations(&[
            ("en", include_str!("../locales/en.ftl")),
            ("de", include_str!("../locales/de.ftl")),
        ]);
        reg.action(Arc::new(BulkRename));
        Ok(())
    }
}

#[cfg(not(feature = "boundary"))]
ext::plugin!(|| Arc::new(RenameExtension::new()) as Arc<dyn Extension>);
#[cfg(feature = "boundary")]
plugin_sdk::plugin!(|| Arc::new(RenameExtension::new()) as Arc<dyn Extension>);

/// The OS path of a local location.
fn local_path(loc: &Location) -> Option<PathBuf> {
    (loc.provider == ProviderId("local"))
        .then(|| sys::paths::to_path(&loc.path).ok())
        .flatten()
}

/// The rules the form's values describe.
fn rules_of(values: &Values) -> Rules {
    Rules {
        pattern: values.text("pattern").to_owned(),
        find: values.text("find").to_owned(),
        replace: values.text("replace").to_owned(),
        regex: values.check("regex"),
        case: Case::from_index(values.choice("case")),
        start: values.text("start").trim().parse().unwrap_or(1),
    }
}

/// The preview rows for `entries` under the form's values.
fn preview(entries: &[Entry], folder: &Folder, values: &Values) -> Vec<PreviewRow> {
    let rules = rules_of(values);
    match plan(entries, &rules, folder) {
        Ok(planned) => planned
            .into_iter()
            .map(|p| PreviewRow {
                from: p.entry.name.clone(),
                to: p.to,
                problem: p.problem,
                overridable: false,
            })
            .collect(),
        Err(error) => {
            let problem = t!("rename-bad-pattern", error = error);
            entries
                .iter()
                .map(|e| PreviewRow {
                    from: e.name.clone(),
                    to: e.name.clone(),
                    problem: Some(problem.clone()),
                    overridable: false,
                })
                .collect()
        }
    }
}

/// Renames the selection by a pattern.
pub struct BulkRename;

impl Action for BulkRename {
    fn id(&self) -> ActionId {
        BULK
    }
    fn label(&self) -> Text {
        Text("rename-bulk-rename")
    }
    fn group(&self) -> ActionGroup {
        ActionGroup::Core
    }
    fn icon(&self) -> &'static str {
        "PENCIL_SIMPLE"
    }
    fn menu_place(&self) -> Option<MenuPlace> {
        Some(MenuPlace::Change)
    }

    fn role(&self) -> Option<ActionRole> {
        Some(ActionRole::RenameSeveral)
    }
    fn default_shortcut(&self) -> Option<Shortcut> {
        Some(Shortcut {
            modifiers: Modifiers::MOD,
            key: Key::F(2),
        })
    }
    fn availability(&self, ctx: &ActionCtx) -> Availability {
        if local_path(&ctx.location).is_none()
            || !ctx
                .selection
                .iter()
                .all(|e| e.id.provider == ProviderId("local"))
        {
            return Availability::Hidden;
        }
        if ctx.selection.is_empty() {
            Availability::Disabled(t!("rename-select-the-entries-to-rename-first"))
        } else {
            Availability::Enabled
        }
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
        let folder = local_path(&ctx.location)
            .ok_or_else(|| Error::Unsupported(label(t!("rename-local-only"))))?;
        let entries = ctx.selection.clone();
        let preview_entries = entries.clone();
        // As it is now: read on every key, a large folder would hold the
        // typing up. The names are looked at again before the renames.
        let now = Folder::read(&folder);
        let form = Form::new(
            t!("rename-entries", count = entries.len()),
            t!("rename-rename"),
        )
        .field(Field::text(
            "pattern",
            t!("rename-pattern"),
            "{name}{ext}",
            "{name}, {ext}, {n}, {n:4}, {date}",
        ))
        .field(Field::text(
            "find",
            t!("rename-find"),
            "",
            t!("rename-find-hint"),
        ))
        .field(Field::text(
            "replace",
            t!("rename-replace-with"),
            "",
            t!("rename-replace-hint"),
        ))
        .field(Field::check(
            "regex",
            t!("rename-find-is-a-regular-expression"),
            false,
        ))
        .field(Field::choice(
            "case",
            t!("rename-case"),
            Case::ALL.iter().map(|case| case.label()).collect(),
            0,
        ))
        .field(Field::text(
            "start",
            t!("rename-numbering-starts-at"),
            "1",
            "",
        ))
        .preview(Arc::new(move |values: &Values| {
            preview(&preview_entries, &now, values)
        }));
        let Some(values) = ui.form(form) else {
            return Ok(ActionOutcome::Done);
        };
        let rules = rules_of(&values);
        let planned =
            plan(&entries, &rules, &Folder::read(&folder)).map_err(|e| Error::Extension {
                ext: ID,
                source: e.into(),
            })?;
        if let Some(problem) = planned.iter().find_map(|p| p.problem.clone()) {
            return Err(Error::Extension {
                ext: ID,
                source: problem.into(),
            });
        }
        let pairs: Vec<(String, String)> = planned
            .into_iter()
            .filter(|p| !p.unchanged())
            .map(|p| (p.entry.name, p.to))
            .collect();
        if pairs.is_empty() {
            return Ok(ActionOutcome::Done);
        }
        let command = RenameCommand {
            label: t!("rename-entries", count = pairs.len()),
            folder,
            pairs,
            renamed: Arc::default(),
        };
        command.redo(jobs)?;
        Ok(ActionOutcome::Undoable(Box::new(command)))
    }
}

/// Renames in `folder`: (old name, new name) pairs forward, the reverse
/// back.
struct RenameCommand {
    folder: PathBuf,
    pairs: Vec<(String, String)>,
    label: String,
    /// Whether the entries have their new names; locked by the job that is
    /// at it.
    renamed: Arc<Mutex<bool>>,
}

impl RenameCommand {
    /// Spawns the job that gives the entries their new names, or, with
    /// `back`, their old ones.
    fn spawn(&self, jobs: &JobRunner, name: String, back: bool) {
        let folder = self.folder.clone();
        let renamed = Arc::clone(&self.renamed);
        let mut pairs = self.pairs.clone();
        if back {
            for (from, to) in &mut pairs {
                std::mem::swap(from, to);
            }
        }
        jobs.spawn_named(name, move |job| async move {
            ext::blocking(move || {
                // A flag; a panic elsewhere leaves it usable.
                let mut renamed = renamed.lock().unwrap_or_else(PoisonError::into_inner);
                if *renamed != back {
                    // The step before was refused: the names are these.
                    return Ok(());
                }
                rename_all(&folder, &pairs, &job.progress, &job.cancel)?;
                *renamed = !back;
                Ok(())
            })
            .await
        });
    }
}

/// Renames every pair in `folder`, all of them or none: when one cannot be
/// renamed, its new name being taken included, or the job is cancelled,
/// every step is taken back and the entries have their old names. Nothing
/// is ever replaced. Blocking.
fn rename_all(
    folder: &Path,
    pairs: &[(String, String)],
    progress: &ext::ProgressSink,
    cancel: &types::CancelToken,
) -> Result<(), Error> {
    let mut steps = Steps {
        folder,
        taken: Vec::new(),
    };
    let Err(error) = steps.rename(pairs, progress, cancel) else {
        return Ok(());
    };
    let mut stuck = steps.take_back();
    if stuck.is_empty() {
        return Err(error);
    }
    stuck.truncate(3);
    Err(refusal(t!("rename-not-put-back", names = stuck.join(", "))))
}

/// An error in the user's words.
fn refusal(sentence: String) -> Error {
    Error::Extension {
        ext: ID,
        source: sentence.into(),
    }
}

/// The renames of one job, each noted once it is done.
struct Steps<'a> {
    folder: &'a Path,
    taken: Vec<(PathBuf, PathBuf)>,
}

impl Steps<'_> {
    /// Gives every entry its new name directly where it is free. One whose
    /// new name another entry of the set still has waits for that entry,
    /// and where they wait for each other, and for a name that changes only
    /// its case, an entry takes a temporary name first.
    fn rename(
        &mut self,
        pairs: &[(String, String)],
        progress: &ext::ProgressSink,
        cancel: &types::CancelToken,
    ) -> Result<(), Error> {
        // Names that differ in case are one name to some file systems.
        let fold = |name: &str| name.to_lowercase();
        // The entries that still have their old name, by that name.
        let mut holders: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, (from, _)) in pairs.iter().enumerate() {
            holders.entry(fold(from)).or_default().push(i);
        }
        // Where the entries on a temporary name are, and which entries wait
        // for the next one in the line.
        let mut parked: HashMap<usize, PathBuf> = HashMap::new();
        let mut waits = vec![false; pairs.len()];
        let mut renamed = 0u64;
        for start in 0..pairs.len() {
            let mut line = vec![start];
            while let Some(&i) = line.last() {
                let (from, to) = &pairs[i];
                let held = holders
                    .get(&fold(from))
                    .is_some_and(|holders| holders.contains(&i));
                if !held && !parked.contains_key(&i) {
                    // Renamed while another entry was waiting for it.
                    line.pop();
                    continue;
                }
                if cancel.is_cancelled() {
                    return Err(Error::Cancelled);
                }
                waits[i] = true;
                let in_the_way = holders.get(&fold(to)).and_then(|holders| {
                    // Itself last: only a change of case is in its own way.
                    let other = holders.iter().copied().find(|other| *other != i);
                    other.or_else(|| holders.first().copied())
                });
                let place = match in_the_way {
                    Some(other) if other != i && !waits[other] => {
                        line.push(other);
                        continue;
                    }
                    Some(other) => {
                        let at = self.park(&pairs[other].0, other)?;
                        parked.insert(other, at);
                        other
                    }
                    None => {
                        let at = parked.remove(&i);
                        self.name(at.unwrap_or_else(|| self.folder.join(from)), to)?;
                        line.pop();
                        waits[i] = false;
                        renamed += 1;
                        progress.report(Progress::Items {
                            done: renamed,
                            total: Some(pairs.len() as u64),
                        });
                        i
                    }
                };
                if let Some(holders) = holders.get_mut(&fold(&pairs[place].0)) {
                    holders.retain(|holder| *holder != place);
                }
            }
        }
        Ok(())
    }

    /// Gives the entry `from` a temporary name nothing has.
    fn park(&mut self, from: &str, index: usize) -> Result<PathBuf, Error> {
        let from = self.folder.join(from);
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let stamp = std::process::id();
        for attempt in 0..100u32 {
            let at = self
                .folder
                .join(format!(".rick-rename-{stamp}-{now:x}-{index}-{attempt}"));
            match rename_no_replace(&from, &at) {
                Ok(()) => {
                    self.taken.push((from, at.clone()));
                    return Ok(at);
                }
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
                Err(error) => return Err(Error::from_io(error)),
            }
        }
        Err(Error::from_io(ErrorKind::AlreadyExists.into()))
    }

    /// Gives the entry at `from` its new name.
    fn name(&mut self, from: PathBuf, to: &str) -> Result<(), Error> {
        let at = self.folder.join(to);
        rename_no_replace(&from, &at).map_err(|error| match error.kind() {
            ErrorKind::AlreadyExists => refusal(t!("rename-name-taken", name = to)),
            ErrorKind::InvalidFilename => refusal(t!("rename-name-refused", name = to)),
            _ => Error::from_io(error),
        })?;
        self.taken.push((from, at));
        Ok(())
    }

    /// Takes every step back, the last one first, and answers the entries
    /// that could not have their name back, with the name each has now.
    fn take_back(self) -> Vec<String> {
        let mut stuck = Vec::new();
        for (from, to) in self.taken.iter().rev() {
            // One that was not there for the step after is not there now.
            if let Err(error) = rename_no_replace(to, from)
                && std::fs::symlink_metadata(to).is_ok()
            {
                tracing::warn!(%error, from = %from.display(), now = %to.display(), "name not put back");
                let name = |path: &Path| {
                    path.file_name()
                        .map_or_default(|name| name.to_string_lossy().into_owned())
                };
                stuck.push(format!("{} → {}", name(from), name(to)));
            }
        }
        stuck
    }
}

impl UndoCommand for RenameCommand {
    fn undo(&self, jobs: &JobRunner) -> Result<(), Error> {
        self.spawn(jobs, t!("rename-undo", step = self.label.as_str()), true);
        Ok(())
    }

    fn redo(&self, jobs: &JobRunner) -> Result<(), Error> {
        self.spawn(jobs, self.label.clone(), false);
        Ok(())
    }

    fn label(&self) -> String {
        self.label.clone()
    }
}

#[cfg(test)]
mod tests;
