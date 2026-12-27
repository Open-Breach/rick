//! What an action may ask and lead to beyond a job, one action for each: a
//! form with every kind of field, a step to undo, a comparison, a question
//! about a name that is taken, and a form that comes later.
//!
//! What crosses is public, so that a test can hold it against what arrives.

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use ext::{
    ActionOutcome, Compare, Continuation, Diff, Field, FolderDiff, FolderRow, Form, FormLater,
    Header, HeaderIcon, JobKind, JobRunner, JobTitle, Level, PreviewRow, RowStatus, Side, Text,
    UiHost, UndoCommand, Values, View,
};
use types::{ConflictDetails, ConflictSide, Error, Location, Progress};

use crate::stand_in::PROVIDER;

/// The form `probe.form` shows.
#[must_use]
pub fn form() -> Form {
    let two = || vec!["one".to_owned(), "two".to_owned()];
    Form::new("Probe", "Go")
        .header(Header::new(HeaderIcon::Glyph("PENCIL_SIMPLE")).pill("New"))
        .note("a note")
        .field(Field::section(Some("Section".into()), true))
        .field(Field::text("name", Text("probe-column"), "Ada", "who").warning("Type it."))
        .field(Field::integer("number", "Number", 3, 1, 9))
        .field(Field::check("check", "Check", true))
        .field(Field::choice("choice", "Choice", two(), 1))
        .field(Field::segmented("segmented", "Segmented", two(), 0))
        .field(Field::secret("secret", "Secret"))
        .field(Field::folder("folder", "Folder", "/n/1"))
        .field(Field::file(
            "file",
            "File",
            "",
            vec![("Probes", &["probe"])],
        ))
        .field(Field::preview_here())
        .preview(Arc::new(rows))
}

/// Its preview: the name and all values, or why it cannot be.
#[must_use]
pub fn rows(values: &Values) -> Vec<PreviewRow> {
    let name = values.text("name");
    vec![PreviewRow {
        from: name.to_owned(),
        to: format!("{values:?}"),
        problem: name.contains('/').then(|| "a separator".to_owned()),
        overridable: false,
    }]
}

/// Shows it and says what the user made of it.
pub(crate) fn ask(ui: &dyn UiHost) -> ActionOutcome {
    if let Some(values) = ui.form(form()) {
        ui.notify(Level::Info, &format!("{values:?}"));
    }
    ActionOutcome::Done
}

/// A step whose two directions are a job each.
struct Step;

impl Step {
    fn start(jobs: &JobRunner, name: &str) {
        jobs.spawn_named(name, |_| async { Ok::<_, Error>(()) });
    }
}

impl UndoCommand for Step {
    fn undo(&self, jobs: &JobRunner) -> Result<(), Error> {
        Self::start(jobs, "Probe: undo");
        Ok(())
    }

    fn redo(&self, jobs: &JobRunner) -> Result<(), Error> {
        Self::start(jobs, "Probe: redo");
        Err(Error::PermissionDenied)
    }

    fn label(&self) -> String {
        "Probe a step".to_owned()
    }
}

pub(crate) fn undoable() -> ActionOutcome {
    ActionOutcome::Undoable(Box::new(Step))
}

/// What `probe.compare` finds.
#[must_use]
pub fn found() -> Diff {
    let at = |path: &str| Location::new(PROVIDER, path);
    let side = |path: &str| Side {
        location: at(path),
        is_dir: false,
        size: Some(7),
        modified: Some(SystemTime::UNIX_EPOCH + Duration::from_millis(1500)),
    };
    let row = |n: u64| FolderRow {
        name: format!("file {n}"),
        status: RowStatus::Changed,
        left: Some(side(&format!("/a/file {n}"))),
        right: n.is_multiple_of(2).then(|| side(&format!("/b/file {n}"))),
    };
    Diff::Folders(FolderDiff {
        left: at("/a"),
        right: at("/b"),
        rows: (0..3000).map(row).collect(),
    })
}

/// Opens a comparison and fills it from a job.
pub(crate) fn compare(jobs: &JobRunner) -> ActionOutcome {
    let compare = Compare::pending("Probe", "a", "b");
    let result = Arc::clone(&compare);
    jobs.spawn_named("Probe: compare", |_| async move {
        tokio::time::sleep(Duration::from_millis(50)).await;
        result.finish(Ok(found()));
        Ok::<_, Error>(())
    });
    ActionOutcome::View(View::Compare(compare))
}

/// The conflict number `n` that `probe.clash` asks about.
#[must_use]
pub fn conflict(n: u64) -> (Location, Location, ConflictDetails) {
    let at = |path: String| Location::new(PROVIDER, path.as_str());
    let details = ConflictDetails {
        existing: ConflictSide {
            is_dir: true,
            size: None,
            modified: None,
        },
        incoming: ConflictSide {
            is_dir: false,
            size: Some(n),
            modified: Some(SystemTime::UNIX_EPOCH + Duration::from_nanos(1_000_000_007)),
        },
        proposed: Some(format!("name ({n})")),
        position: Some((n, 2)),
        remaining: 2 - n,
    };
    (at(format!("/from/{n}")), at(format!("/to/{n}")), details)
}

/// Asks about two names at once and says what came back.
pub(crate) fn clash(jobs: &JobRunner) -> ActionOutcome {
    let title = JobTitle::new("Probe: clash", JobKind::Copy);
    let job = jobs.spawn_named(title, |ctx| async move {
        let ask = |n| {
            let ctx = &ctx;
            async move {
                let (source, target, details) = conflict(n);
                ctx.conflicts.ask(ctx, &source, &target, details).await
            }
        };
        let answers = tokio::join!(ask(1), ask(2));
        ctx.progress
            .report(Progress::Message(format!("{answers:?}")));
        Ok::<_, Error>(())
    });
    ActionOutcome::Started(job.id)
}

/// Asks with the form once a job has looked at something, and then leads to
/// a step.
pub(crate) fn later(jobs: &JobRunner) -> ActionOutcome {
    let (arrived, later) = FormLater::channel();
    jobs.spawn_named("Probe: later", |_| async move {
        tokio::time::sleep(Duration::from_millis(50)).await;
        let rest = Continuation::new("Probe later", |values| match values {
            Some(values) if values.check("check") => Ok(undoable()),
            Some(_) => Err(Error::PermissionDenied),
            None => Ok(ActionOutcome::Done),
        });
        let _ = arrived.send((form(), rest));
        Ok::<_, Error>(())
    });
    ActionOutcome::Later(later)
}
