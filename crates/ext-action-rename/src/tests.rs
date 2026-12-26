use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use ext::{
    ActionCtx, ActionOutcome, Availability, Invocation, Level, PaneId, Provider, Registry, UiHost,
};
use platform::Fake;
use runtime::JobRunner;
use types::{Entry, Location};

use super::*;

#[derive(Default)]
struct Scripted {
    form: Mutex<Option<Vec<(&'static str, ext::Value)>>>,
    /// The preview rows the last form computed for the values given.
    rows: Mutex<Vec<PreviewRow>>,
}

impl UiHost for Scripted {
    fn notify(&self, _: Level, _: &str) {}
    fn confirm(&self, _: &str, _: &str) -> bool {
        true
    }
    fn prompt(&self, _: &str, default: &str) -> Option<String> {
        Some(default.to_owned())
    }
    fn show(&self, _: &str, _: &str) {}
    fn form(&self, form: ext::Form) -> Option<ext::Values> {
        let overrides = self
            .form
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()?;
        let mut values = form.defaults();
        for (key, value) in overrides {
            values.set(key, value);
        }
        *self.rows.lock().unwrap_or_else(PoisonError::into_inner) = form.preview_rows(&values);
        Some(values)
    }
}

fn loc(path: &Path) -> Location {
    Location::new(vfs_local::PROVIDER_ID, sys::paths::from_path(path))
}

fn entries(paths: &[PathBuf]) -> Vec<Entry> {
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let provider = vfs_local::LocalProvider::new(fake);
    runtime::block_on(async {
        let mut out = Vec::new();
        for path in paths {
            out.push(
                provider
                    .stat(&loc(path))
                    .await
                    .unwrap_or_else(|e| panic!("{}: {e}", path.display())),
            );
        }
        out
    })
}

fn ctx(folder: &Path, selection: &[PathBuf]) -> ActionCtx {
    ActionCtx {
        pane: PaneId(1),
        location: loc(folder),
        selection: entries(selection),
        invoked_from: Invocation::Shortcut,
        other: None,
    }
}

fn settle(jobs: &JobRunner) {
    let deadline = Instant::now() + Duration::from_mins(1);
    while !jobs.running().is_empty() {
        assert!(Instant::now() < deadline, "jobs still running");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("{e}"))
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn a_thousand_files_rename_by_number_as_one_undo() {
    ext::i18n::add_bundled("en", include_str!("../locales/en.ftl"));
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let paths: Vec<PathBuf> = (0..1000)
        .map(|i| {
            let path = dir.path().join(format!("shot {i}.jpg"));
            fs::write(&path, i.to_string()).unwrap_or_else(|e| panic!("{e}"));
            path
        })
        .collect();
    let before = names(dir.path());
    let ui = Scripted {
        form: Mutex::new(Some(vec![(
            "pattern",
            ext::Value::Text("holiday_{n}{ext}".into()),
        )])),
        rows: Mutex::new(Vec::new()),
    };
    let jobs = JobRunner::new();
    let c = ctx(dir.path(), &paths);
    assert_eq!(BulkRename.availability(&c), Availability::Enabled);
    let outcome = BulkRename
        .run(c, &jobs, &ui)
        .unwrap_or_else(|e| panic!("{e}"));
    settle(&jobs);
    let ActionOutcome::Undoable(command) = outcome else {
        panic!("not undoable: {outcome:?}");
    };
    assert_eq!(command.label(), "Rename 1000 entries");
    let rows = ui
        .rows
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    assert_eq!(rows.len(), 1000);
    assert!(rows.iter().all(|r| r.problem.is_none()));
    let after = names(dir.path());
    assert_eq!(after.len(), 1000);
    assert!(
        after.contains(&"holiday_0001.jpg".to_owned()),
        "{:?}",
        &after[..3]
    );
    assert!(after.contains(&"holiday_1000.jpg".to_owned()));
    // The first selected entry became number one and kept its contents.
    assert_eq!(
        fs::read_to_string(dir.path().join("holiday_0001.jpg"))
            .ok()
            .as_deref(),
        Some("0")
    );

    command.undo(&jobs).unwrap_or_else(|e| panic!("{e}"));
    settle(&jobs);
    assert_eq!(names(dir.path()), before, "one undo brings every name back");
    command.redo(&jobs).unwrap_or_else(|e| panic!("{e}"));
    settle(&jobs);
    assert_eq!(names(dir.path()), after);
}

#[test]
fn swaps_work_and_clashes_refuse_the_rename() {
    ext::i18n::add_bundled("en", include_str!("../locales/en.ftl"));
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let a = dir.path().join("a.txt");
    let b = dir.path().join("b.txt");
    fs::write(&a, "A").unwrap_or_else(|e| panic!("{e}"));
    fs::write(&b, "B").unwrap_or_else(|e| panic!("{e}"));
    fs::write(dir.path().join("c.txt"), "C").unwrap_or_else(|e| panic!("{e}"));
    let jobs = JobRunner::new();
    // a → b and b → a at once.
    let ui = Scripted {
        form: Mutex::new(Some(vec![
            ("find", ext::Value::Text("^([ab])".into())),
            ("replace", ext::Value::Text("${1}x".into())),
            ("regex", ext::Value::Check(true)),
        ])),
        rows: Mutex::new(Vec::new()),
    };
    let outcome = BulkRename
        .run(ctx(dir.path(), &[a.clone(), b.clone()]), &jobs, &ui)
        .unwrap_or_else(|e| panic!("{e}"));
    settle(&jobs);
    assert!(matches!(outcome, ActionOutcome::Undoable(_)));
    assert_eq!(
        fs::read_to_string(dir.path().join("ax.txt"))
            .ok()
            .as_deref(),
        Some("A")
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("bx.txt"))
            .ok()
            .as_deref(),
        Some("B")
    );
    // Swap them: ax ↔ bx through a pattern that numbers them in reverse.
    let ax = dir.path().join("ax.txt");
    let bx = dir.path().join("bx.txt");
    let ui = Scripted {
        form: Mutex::new(Some(vec![
            ("pattern", ext::Value::Text("{n}{ext}".into())),
            ("start", ext::Value::Text("1".into())),
        ])),
        rows: Mutex::new(Vec::new()),
    };
    BulkRename
        .run(ctx(dir.path(), &[bx.clone(), ax.clone()]), &jobs, &ui)
        .unwrap_or_else(|e| panic!("{e}"));
    settle(&jobs);
    assert_eq!(
        fs::read_to_string(dir.path().join("1.txt")).ok().as_deref(),
        Some("B")
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("2.txt")).ok().as_deref(),
        Some("A")
    );
    let one = dir.path().join("1.txt");
    let two = dir.path().join("2.txt");
    let ui = Scripted {
        form: Mutex::new(Some(vec![("pattern", ext::Value::Text("{n}{ext}".into()))])),
        rows: Mutex::new(Vec::new()),
    };
    // 2 → 1 and 1 → 2: a swap.
    BulkRename
        .run(ctx(dir.path(), &[two, one]), &jobs, &ui)
        .unwrap_or_else(|e| panic!("{e}"));
    settle(&jobs);
    assert_eq!(
        fs::read_to_string(dir.path().join("1.txt")).ok().as_deref(),
        Some("A")
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("2.txt")).ok().as_deref(),
        Some("B")
    );

    // A clash with c.txt is refused, and the preview says so.
    let ui = Scripted {
        form: Mutex::new(Some(vec![("pattern", ext::Value::Text("c{ext}".into()))])),
        rows: Mutex::new(Vec::new()),
    };
    let result = BulkRename.run(ctx(dir.path(), &[dir.path().join("1.txt")]), &jobs, &ui);
    assert!(result.is_err(), "{result:?}");
    let rows = ui
        .rows
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    assert_eq!(
        rows[0].problem.as_deref(),
        Some("another entry has this name")
    );
    assert!(dir.path().join("1.txt").is_file(), "nothing renamed");
    // A dismissed form does nothing.
    let ui = Scripted::default();
    let outcome = BulkRename
        .run(ctx(dir.path(), &[dir.path().join("1.txt")]), &jobs, &ui)
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(matches!(outcome, ActionOutcome::Done));
}

#[test]
fn the_extension_registers_the_action() {
    let mut registry = Registry::new();
    registry
        .load(&RenameExtension::new())
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(registry.actions().len(), 1);
    assert_eq!(registry.actions()[0].id(), BULK);
    assert!(registry.actions()[0].default_shortcut().is_some());
}

/// The preview is computed on every key, so it does not read the folder
/// again: it says what stood there when the form was shown. The renames
/// look again.
#[test]
fn the_preview_reads_the_folder_once() {
    let dir = holding(&["a.txt", "b.txt"]);
    let entries = entries(&[dir.path().join("a.txt")]);
    let folder = Folder::read(dir.path());
    let mut values = Values::default();
    values.set("pattern", ext::Value::Text("b{ext}".to_owned()));
    fs::remove_file(dir.path().join("b.txt")).unwrap_or_else(|e| panic!("{e}"));
    let problem = |folder: &Folder| preview(&entries, folder, &values)[0].problem.clone();
    assert!(problem(&folder).is_some());
    assert_eq!(problem(&Folder::read(dir.path())), None);
}

/// The names are looked at when the form is shown; what another program
/// saves under one of them since is not replaced. All or nothing: the
/// entries keep, or get back, the names they had. Undo likewise, and undo
/// of a rename that never happened moves nothing.
#[test]
fn a_name_that_is_taken_meanwhile_is_not_replaced() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let write = |name: &str, text: &str| {
        fs::write(dir.path().join(name), text).unwrap_or_else(|e| panic!("{e}"));
    };
    let read = |name: &str| fs::read_to_string(dir.path().join(name)).ok();
    let command = |pairs: &[(&str, &str)]| RenameCommand {
        folder: dir.path().to_path_buf(),
        pairs: pairs
            .iter()
            .map(|(from, to)| ((*from).to_owned(), (*to).to_owned()))
            .collect(),
        label: "Rename 2 entries".to_owned(),
        renamed: Arc::default(),
    };
    let jobs = JobRunner::new();
    let run = |step: &dyn Fn(&JobRunner) -> Result<(), Error>| {
        step(&jobs).unwrap_or_else(|e| panic!("{e}"));
        settle(&jobs);
    };
    write("a", "A");
    write("b", "B");
    write("taken", "theirs");

    // b's new name is taken: a, which had its own already, goes back.
    let refused = command(&[("a", "x"), ("b", "taken")]);
    run(&|jobs| refused.redo(jobs));
    assert_eq!(names(dir.path()), ["a", "b", "taken"]);
    assert_eq!(read("taken").as_deref(), Some("theirs"));
    // Its undo has nothing to put back, though `taken` is there.
    fs::remove_file(dir.path().join("b")).unwrap_or_else(|e| panic!("{e}"));
    run(&|jobs| refused.undo(jobs));
    assert_eq!(names(dir.path()), ["a", "taken"]);
    assert_eq!(read("taken").as_deref(), Some("theirs"));

    write("b", "B");
    let done = command(&[("a", "x"), ("b", "y")]);
    run(&|jobs| done.redo(jobs));
    write("a", "a newer a");
    run(&|jobs| done.undo(jobs));
    assert_eq!(names(dir.path()), ["a", "taken", "x", "y"]);
    assert_eq!(read("a").as_deref(), Some("a newer a"));
    assert_eq!(read("x").as_deref(), Some("A"));
    assert_eq!(read("y").as_deref(), Some("B"));
    // Out of the way, the undo that was refused can be had after all.
    fs::remove_file(dir.path().join("a")).unwrap_or_else(|e| panic!("{e}"));
    run(&|jobs| done.undo(jobs));
    assert_eq!(names(dir.path()), ["a", "b", "taken"]);
    assert_eq!(read("a").as_deref(), Some("A"));
}

/// The pairs renamed in `dir`, the steps taken on the way, as names, and
/// how it ended.
fn stepped(
    dir: &Path,
    pairs: &[(&str, &str)],
    cancel: &types::CancelToken,
) -> (Vec<(String, String)>, Result<(), Error>) {
    let pairs: Vec<(String, String)> = pairs
        .iter()
        .map(|(from, to)| ((*from).to_owned(), (*to).to_owned()))
        .collect();
    let mut steps = Steps {
        folder: dir,
        taken: Vec::new(),
    };
    let (sink, _progress) = ext::ProgressSink::channel();
    let result = steps.rename(&pairs, &sink, cancel);
    let name = |path: &Path| {
        path.file_name()
            .map_or_default(|n| n.to_string_lossy().into_owned())
    };
    let taken = steps
        .taken
        .iter()
        .map(|(from, to)| (name(from), name(to)))
        .collect();
    (taken, result)
}

fn holding(files: &[&str]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    for file in files {
        fs::write(dir.path().join(file), file).unwrap_or_else(|e| panic!("{e}"));
    }
    dir
}

/// Every file in `dir` with what it holds, which is the name it began with.
fn held(dir: &Path) -> Vec<(String, String)> {
    names(dir)
        .into_iter()
        .map(|name| {
            let text = fs::read_to_string(dir.join(&name)).unwrap_or_default();
            (name, text)
        })
        .collect()
}

/// A temporary name is for a swap and for a change of case. An entry whose
/// new name another one still has waits for it.
#[test]
fn only_a_swap_and_a_change_of_case_take_a_temporary_name() {
    let is_temporary = |name: &str| name.starts_with(".rick-rename-");
    let cases: [(&[(&str, &str)], usize); 6] = [
        (&[("a", "x"), ("b", "y")], 0),
        // Every number goes up by one.
        (&[("1", "2"), ("2", "3"), ("3", "4")], 0),
        (&[("3", "4"), ("1", "2"), ("2", "3")], 0),
        (&[("a", "b"), ("b", "a")], 1),
        (
            &[
                ("0", "a"),
                ("a", "b"),
                ("b", "c"),
                ("c", "a2"),
                ("d", "e"),
                ("e", "d"),
            ],
            1,
        ),
        (&[("a", "A"), ("b", "c")], 1),
    ];
    for (pairs, parked) in cases {
        let from: Vec<&str> = pairs.iter().map(|(from, _)| *from).collect();
        let dir = holding(&from);
        let (taken, result) = stepped(dir.path(), pairs, &types::CancelToken::new());
        result.unwrap_or_else(|e| panic!("{pairs:?}: {e}"));
        let temporary = taken.iter().filter(|(_, to)| is_temporary(to)).count();
        assert_eq!(temporary, parked, "{pairs:?}: {taken:?}");
        let mut expected: Vec<(String, String)> = pairs
            .iter()
            .map(|(from, to)| ((*to).to_owned(), (*from).to_owned()))
            .collect();
        expected.sort();
        assert_eq!(held(dir.path()), expected, "{pairs:?}");
    }
}

/// A name the file system refuses, in the middle of a swap and of a line of
/// entries that wait for each other: every file has its old name again, and
/// the next bulk rename finds nothing in its way.
#[test]
fn an_error_puts_every_name_back() {
    let dir = holding(&["a", "b", "c", "d", "e"]);
    let before = held(dir.path());
    let long = "x".repeat(400);
    let pair = |from: &str, to: &str| (from.to_owned(), to.to_owned());
    let pairs = [
        pair("a", "b"),
        pair("b", "a"),
        pair("c", "d"),
        pair("d", "f"),
        pair("e", &long),
    ];
    let (sink, _progress) = ext::ProgressSink::channel();
    let go = types::CancelToken::new();
    let error = rename_all(dir.path(), &pairs, &sink, &go);
    assert!(error.is_err());
    assert_eq!(held(dir.path()), before);
    // Also what was on a temporary name when the job was cancelled.
    let (taken, result) = stepped(dir.path(), &[("a", "b"), ("b", "a")], &go);
    assert!(result.is_ok() && taken.len() == 3, "{taken:?}");
    let steps = Steps {
        folder: dir.path(),
        taken: taken
            .iter()
            .map(|(from, to)| (dir.path().join(from), dir.path().join(to)))
            .collect(),
    };
    assert_eq!(steps.take_back(), Vec::<String>::new());
    assert_eq!(held(dir.path()), before);
    let cancelled = types::CancelToken::new();
    cancelled.cancel();
    assert!(matches!(
        rename_all(dir.path(), &pairs, &sink, &cancelled),
        Err(Error::Cancelled)
    ));
    assert_eq!(held(dir.path()), before);
}

/// An entry whose old name another program has taken meanwhile keeps the
/// name it got to, and the error says which that is.
#[test]
fn a_name_that_cannot_be_put_back_is_told() {
    let dir = holding(&["b", "a"]);
    let steps = Steps {
        folder: dir.path(),
        taken: vec![(dir.path().join("a"), dir.path().join("b"))],
    };
    assert_eq!(steps.take_back(), ["a → b"]);
    assert_eq!(names(dir.path()), ["a", "b"]);
}

/// A file an earlier run of Rick left under a temporary name is neither
/// replaced nor in the way.
#[test]
fn a_leftover_temporary_name_is_not_in_the_way() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let left = format!(".rick-rename-{}-0", std::process::id());
    for name in ["a", "b", &left] {
        fs::write(dir.path().join(name), name).unwrap_or_else(|e| panic!("{e}"));
    }
    let swap = RenameCommand {
        folder: dir.path().to_path_buf(),
        pairs: vec![("a".into(), "b".into()), ("b".into(), "a".into())],
        label: "Rename 2 entries".to_owned(),
        renamed: Arc::default(),
    };
    let jobs = JobRunner::new();
    swap.redo(&jobs).unwrap_or_else(|e| panic!("{e}"));
    settle(&jobs);
    for (name, text) in [("a", "b"), ("b", "a"), (&left, &left)] {
        let held = fs::read_to_string(dir.path().join(name)).ok();
        assert_eq!(held.as_deref(), Some(text), "{name}");
    }
}
