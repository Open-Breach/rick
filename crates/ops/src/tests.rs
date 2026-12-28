use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use ext::{
    Action, ActionCtx, ActionId, ActionOutcome, Availability, Extension, Invocation, Level, PaneId,
    Registry, UiHost,
};
use platform::{ConfigDir as _, Fake, Trash as _};
use runtime::JobRunner;
use types::{Entry, Location};
use vfs::Mounts;
use vfs_local::LocalProvider;

use super::{ClipMode, Conflicts, Core, PinStore, Scheduler, TransferKind};

/// A host whose answers the test scripts.
#[derive(Default)]
struct Scripted {
    confirm: Mutex<bool>,
    prompt: Mutex<Option<String>>,
    notices: Mutex<Vec<(Level, String)>>,
    /// Values laid over a form's defaults; `None` dismisses the form.
    form: Mutex<Option<Vec<(&'static str, ext::Value)>>>,
}

impl Scripted {
    fn answer_form(&self, values: Vec<(&'static str, ext::Value)>) {
        *self.form.lock().unwrap_or_else(PoisonError::into_inner) = Some(values);
    }
}

impl UiHost for Scripted {
    fn notify(&self, level: Level, text: &str) {
        self.notices
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((level, text.to_owned()));
    }
    fn confirm(&self, _title: &str, _text: &str) -> bool {
        *self.confirm.lock().unwrap_or_else(PoisonError::into_inner)
    }
    fn prompt(&self, _title: &str, _default: &str) -> Option<String> {
        self.prompt
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
    fn show(&self, _title: &str, _text: &str) {}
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
        Some(values)
    }
}

/// A pinned list in memory.
#[derive(Default)]
struct Pins(Mutex<Vec<Location>>);

impl PinStore for Pins {
    fn pinned(&self) -> Vec<Location> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
    fn pin(&self, items: Vec<Location>, at: Option<usize>) {
        let mut pinned = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let mut index = at.map_or(pinned.len(), |at| at.min(pinned.len()));
        for item in items {
            if !pinned.contains(&item) {
                pinned.insert(index, item);
                index += 1;
            }
        }
    }
    fn unpin(&self, item: &Location) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|p| p != item);
    }
}

struct Harness {
    dir: tempfile::TempDir,
    fake: Arc<Fake>,
    pins: Arc<Pins>,
    conflicts: Arc<Conflicts>,
    scheduler: Arc<Scheduler>,
    mounts: Arc<Mounts>,
    registry: Registry,
    core_clipboard: Arc<dyn Fn() -> Option<super::Clipboard> + Send + Sync>,
    reader: super::ClipboardReader,
    jobs: JobRunner,
    ui: Scripted,
}

/// Loads the English of what the jobs are called and of the names proposed
/// for new files, once, for a test that reads one. The rest stays away: the tests read a message by its
/// key.
pub(crate) fn job_names() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let english = include_str!("../../../locales/en.ftl").lines();
        let names: Vec<&str> = english
            .filter(|line| line.starts_with("job-") || line.starts_with("name-"))
            .collect();
        ext::i18n::add_bundled("en", &names.join("\n"));
    });
}

fn harness() -> Harness {
    job_names();
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mounts = Arc::new(Mounts::new());
    mounts.mount(Arc::new(LocalProvider::new(fake.clone())));
    let pins = Arc::new(Pins::default());
    let conflicts = Conflicts::new();
    let scheduler = Scheduler::new();
    let core = Arc::new(Core::new(
        Arc::clone(&mounts),
        fake.clone(),
        pins.clone(),
        Arc::clone(&conflicts),
        Arc::clone(&scheduler),
    ));
    let mut registry = Registry::new();
    registry.load(&*core).unwrap_or_else(|e| panic!("{e}"));
    let clip = core.clipboard_reader();
    let anywhere = tests_local(dir.path());
    Harness {
        dir,
        fake,
        pins,
        conflicts,
        scheduler,
        mounts,
        registry,
        reader: clip.clone(),
        core_clipboard: Arc::new(move || {
            // For a link nothing is taken off the clipboard.
            clip.read(ActionId("core.paste_link"), &anywhere)
                .unwrap_or_else(|e| panic!("{e}"))
        }),
        jobs: JobRunner::new(),
        ui: Scripted {
            form: Mutex::new(Some(Vec::new())),
            ..Scripted::default()
        },
    }
}

impl Harness {
    fn action(&self, id: &'static str) -> Arc<dyn Action> {
        self.registry
            .actions()
            .iter()
            .find(|a| a.id() == ActionId(id))
            .cloned()
            .unwrap_or_else(|| panic!("no action {id}"))
    }

    fn entries(&self, paths: &[&Path]) -> Vec<Entry> {
        let provider = self
            .mounts
            .provider(vfs_local::PROVIDER_ID)
            .unwrap_or_else(|| panic!("local"));
        runtime::block_on(async {
            let mut out = Vec::new();
            for path in paths {
                out.push(
                    provider
                        .stat(&tests_local(path))
                        .await
                        .unwrap_or_else(|e| panic!("{e}")),
                );
            }
            out
        })
    }

    fn ctx(&self, location: &Path, selection: &[&Path]) -> ActionCtx {
        ActionCtx {
            pane: PaneId(1),
            location: tests_local(location),
            selection: self.entries(selection),
            invoked_from: Invocation::Palette,
            other: None,
        }
    }

    fn run(&self, id: &'static str, ctx: ActionCtx) -> ActionOutcome {
        let action = self.action(id);
        assert_eq!(action.availability(&ctx), Availability::Enabled, "{id}");
        let outcome = action
            .run(ctx, &self.jobs, &self.ui)
            .unwrap_or_else(|e| panic!("{id}: {e}"));
        // The rest of an action that asks first, as the application runs it.
        let outcome = match outcome {
            ActionOutcome::Later(mut later) => match later.try_take() {
                ext::FormLaterState::Ready(form, then) => self
                    .ui
                    .form_later(PaneId(1), form, then)
                    .unwrap_or_else(|| panic!("{id}: the host blocks"))
                    .unwrap_or_else(|e| panic!("{id}: {e}")),
                _ => ActionOutcome::Later(later),
            },
            outcome => outcome,
        };
        self.settle();
        outcome
    }

    /// Waits for every job the runner knows to finish.
    fn settle(&self) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !self.jobs.running().is_empty() {
            assert!(
                Instant::now() < deadline,
                "jobs still running: {:?}",
                self.jobs.running()
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

fn tests_local(path: &Path) -> Location {
    Location::new(vfs_local::PROVIDER_ID, platform::paths::from_path(path))
}

fn write(path: &Path, content: &str) {
    fs::write(path, content).unwrap_or_else(|e| panic!("{e}"));
}

#[test]
fn copy_then_paste_copies_and_keeps_the_clipboard() {
    let h = harness();
    let (src, dst) = (h.dir.path().join("src"), h.dir.path().join("dst"));
    fs::create_dir_all(&src).unwrap_or_else(|e| panic!("{e}"));
    fs::create_dir_all(&dst).unwrap_or_else(|e| panic!("{e}"));
    write(&src.join("a.txt"), "A");
    fs::create_dir(src.join("sub")).unwrap_or_else(|e| panic!("{e}"));
    write(&src.join("sub/b.txt"), "B");

    let paste = h.action("core.paste");
    assert!(matches!(
        paste.availability(&h.ctx(&dst, &[])),
        Availability::Disabled(_)
    ));

    let outcome = h.run(
        "core.copy",
        h.ctx(&src, &[&src.join("a.txt"), &src.join("sub")]),
    );
    assert!(matches!(outcome, ActionOutcome::Done));
    assert_eq!((h.core_clipboard)().map(|c| c.mode), Some(ClipMode::Copy));

    let outcome = h.run("core.paste", h.ctx(&dst, &[]));
    assert!(matches!(outcome, ActionOutcome::Started(_)), "{outcome:?}");
    assert_eq!(
        fs::read_to_string(dst.join("a.txt")).ok().as_deref(),
        Some("A")
    );
    assert_eq!(
        fs::read_to_string(dst.join("sub/b.txt")).ok().as_deref(),
        Some("B")
    );
    assert!(src.join("a.txt").exists(), "a copy leaves the source");
    assert!((h.core_clipboard)().is_some(), "copy keeps the clipboard");
}

#[test]
fn cut_then_paste_moves_and_undoes() {
    let h = harness();
    let (src, dst) = (h.dir.path().join("src"), h.dir.path().join("dst"));
    fs::create_dir_all(&src).unwrap_or_else(|e| panic!("{e}"));
    fs::create_dir_all(&dst).unwrap_or_else(|e| panic!("{e}"));
    write(&src.join("a.txt"), "A");

    h.run("core.cut", h.ctx(&src, &[&src.join("a.txt")]));
    let outcome = h.run("core.paste", h.ctx(&dst, &[]));
    let ActionOutcome::Undoable(command) = outcome else {
        panic!("{outcome:?}");
    };
    assert!(!src.join("a.txt").exists());
    assert!(dst.join("a.txt").exists());
    assert!(
        (h.core_clipboard)().is_none(),
        "cut empties the clipboard after paste"
    );
    assert_eq!(command.label(), "Move a.txt");

    command.undo(&h.jobs).unwrap_or_else(|e| panic!("{e}"));
    h.settle();
    assert!(src.join("a.txt").exists());
    assert!(!dst.join("a.txt").exists());

    command.redo(&h.jobs).unwrap_or_else(|e| panic!("{e}"));
    h.settle();
    assert!(dst.join("a.txt").exists());
}

#[test]
fn rename_and_undo() {
    let h = harness();
    let dir = h.dir.path().join("d");
    fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
    write(&dir.join("old.txt"), "x");
    write(&dir.join("other.txt"), "y");

    let rename = h.action("core.rename");
    assert!(matches!(
        rename.availability(&h.ctx(&dir, &[&dir.join("old.txt"), &dir.join("other.txt")])),
        Availability::Disabled(_)
    ));
    *h.ui.prompt.lock().unwrap_or_else(PoisonError::into_inner) = Some("new.txt".into());
    let outcome = h.run("core.rename", h.ctx(&dir, &[&dir.join("old.txt")]));
    let ActionOutcome::Undoable(command) = outcome else {
        panic!("{outcome:?}");
    };
    assert!(dir.join("new.txt").exists());
    assert!(!dir.join("old.txt").exists());
    command.undo(&h.jobs).unwrap_or_else(|e| panic!("{e}"));
    h.settle();
    assert!(dir.join("old.txt").exists());

    *h.ui.prompt.lock().unwrap_or_else(PoisonError::into_inner) = None;
    assert!(matches!(
        h.run("core.rename", h.ctx(&dir, &[&dir.join("old.txt")])),
        ActionOutcome::Done
    ));
}

#[test]
fn trash_and_undo_restore() {
    let h = harness();
    let dir = h.dir.path().join("d");
    fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
    write(&dir.join("gone.txt"), "x");
    write(&dir.join("too.txt"), "y");

    let outcome = h.run(
        "core.trash",
        h.ctx(&dir, &[&dir.join("gone.txt"), &dir.join("too.txt")]),
    );
    let ActionOutcome::Undoable(command) = outcome else {
        panic!("{outcome:?}");
    };
    assert!(!dir.join("gone.txt").exists());
    assert_eq!(h.fake.list().map(|l| l.len()).ok(), Some(2));
    assert_eq!(command.label(), "Move to trash 2 items");

    command.undo(&h.jobs).unwrap_or_else(|e| panic!("{e}"));
    h.settle();
    assert_eq!(
        fs::read_to_string(dir.join("gone.txt")).ok().as_deref(),
        Some("x")
    );
    assert_eq!(
        fs::read_to_string(dir.join("too.txt")).ok().as_deref(),
        Some("y")
    );
    assert_eq!(h.fake.list().map(|l| l.len()).ok(), Some(0));
}

#[test]
fn delete_asks_first() {
    let h = harness();
    let dir = h.dir.path().join("d");
    fs::create_dir_all(dir.join("folder")).unwrap_or_else(|e| panic!("{e}"));
    write(&dir.join("folder/inner.txt"), "x");

    assert!(matches!(
        h.run("core.delete", h.ctx(&dir, &[&dir.join("folder")])),
        ActionOutcome::Done
    ));
    assert!(dir.join("folder").exists());

    *h.ui.confirm.lock().unwrap_or_else(PoisonError::into_inner) = true;
    assert!(matches!(
        h.run("core.delete", h.ctx(&dir, &[&dir.join("folder")])),
        ActionOutcome::Started(_)
    ));
    assert!(!dir.join("folder").exists());
}

#[test]
fn new_file_and_folder_then_undo() {
    let h = harness();
    let dir = h.dir.path().join("d");
    fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));

    *h.ui.prompt.lock().unwrap_or_else(PoisonError::into_inner) = Some("notes.txt".into());
    let ActionOutcome::Undoable(file) = h.run("core.new_file", h.ctx(&dir, &[])) else {
        panic!("new file")
    };
    assert_eq!(fs::read(dir.join("notes.txt")).ok(), Some(Vec::new()));

    *h.ui.prompt.lock().unwrap_or_else(PoisonError::into_inner) = Some("Stuff".into());
    let ActionOutcome::Undoable(folder) = h.run("core.new_folder", h.ctx(&dir, &[])) else {
        panic!("new folder")
    };
    assert!(dir.join("Stuff").is_dir());

    file.undo(&h.jobs).unwrap_or_else(|e| panic!("{e}"));
    folder.undo(&h.jobs).unwrap_or_else(|e| panic!("{e}"));
    h.settle();
    assert!(!dir.join("notes.txt").exists());
    assert!(!dir.join("Stuff").exists());
}

#[test]
fn duplicate_picks_free_names() {
    let h = harness();
    let dir = h.dir.path().join("d");
    fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
    write(&dir.join("a.txt"), "A");
    h.run("core.duplicate", h.ctx(&dir, &[&dir.join("a.txt")]));
    h.run("core.duplicate", h.ctx(&dir, &[&dir.join("a.txt")]));
    assert_eq!(
        fs::read_to_string(dir.join("a (copy).txt")).ok().as_deref(),
        Some("A")
    );
    assert_eq!(
        fs::read_to_string(dir.join("a (copy 2).txt"))
            .ok()
            .as_deref(),
        Some("A")
    );
}

#[test]
fn copy_path_open_and_reveal_go_to_the_platform() {
    let h = harness();
    let dir = h.dir.path().join("d");
    fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
    write(&dir.join("a.txt"), "A");
    write(&dir.join("b.txt"), "B");
    let both = [dir.join("a.txt"), dir.join("b.txt")];
    let refs: Vec<&Path> = both.iter().map(Path::new).collect();

    // Copy name: the names, one per line.
    h.run("core.copy_name", h.ctx(&dir, &refs));
    assert_eq!(h.fake.clipboard_text().unwrap_or_default(), "a.txt\nb.txt");
    // Copy path: the folders, duplicates removed; the location itself when
    // nothing is selected.
    h.run("core.copy_path", h.ctx(&dir, &refs));
    assert_eq!(
        h.fake.clipboard_text().unwrap_or_default(),
        dir.display().to_string()
    );
    h.run("core.copy_path", h.ctx(&dir, &[]));
    assert_eq!(
        h.fake.clipboard_text().unwrap_or_default(),
        dir.display().to_string()
    );
    // Copy path and name: the full paths.
    h.run("core.copy_path_and_name", h.ctx(&dir, &refs));
    assert_eq!(
        h.fake.clipboard_text().unwrap_or_default(),
        format!("{}\n{}", both[0].display(), both[1].display())
    );
    assert_eq!(
        h.action("core.copy_name").availability(&h.ctx(&dir, &[])),
        Availability::Disabled(ext::t!("reason-select-something-first"))
    );

    h.run("core.open_default", h.ctx(&dir, &refs));
    assert_eq!(h.fake.opened().len(), 2);
    h.run("core.reveal", h.ctx(&dir, &refs));
    assert_eq!(h.fake.revealed(), [dir.join("a.txt")]);
    h.run("core.reveal", h.ctx(&dir, &[]));
    assert_eq!(
        h.fake.opened().len(),
        3,
        "without a selection the location opens"
    );
    assert_eq!(h.fake.opened()[2], dir);
}

/// Set as desktop background (SPEC.md, under Functions): offered for
/// exactly one selected image file of the local file system in a format
/// the desktop takes, and for nothing on a desktop that takes none. It
/// hands the desktop the file where it lies, and what the desktop answers
/// is the action's error.
#[test]
fn set_as_desktop_background_is_for_one_image_the_desktop_takes() {
    let h = harness();
    let dir = h.dir.path().join("pictures");
    fs::create_dir_all(dir.join("album.jpg")).unwrap_or_else(|e| panic!("{e}"));
    for name in [
        "lake.jpg",
        "Hill.JPEG",
        "tree.png",
        "scan.tiff",
        "notes.txt",
    ] {
        write(&dir.join(name), "x");
    }
    let action = h.action("core.set_desktop_background");
    let shows = |names: &[&str]| {
        let paths: Vec<std::path::PathBuf> = names.iter().map(|name| dir.join(name)).collect();
        let paths: Vec<&Path> = paths.iter().map(std::path::PathBuf::as_path).collect();
        action.availability(&h.ctx(&dir, &paths))
    };
    // The desktop of the tests takes JPEG and PNG.
    assert_eq!(shows(&["lake.jpg"]), Availability::Enabled);
    assert_eq!(shows(&["Hill.JPEG"]), Availability::Enabled, "by any case");
    assert_eq!(shows(&["tree.png"]), Availability::Enabled);
    assert_eq!(shows(&["scan.tiff"]), Availability::Hidden, "not taken");
    assert_eq!(shows(&["notes.txt"]), Availability::Hidden);
    assert_eq!(shows(&["album.jpg"]), Availability::Hidden, "a folder");
    assert_eq!(shows(&["lake.jpg", "tree.png"]), Availability::Hidden);
    assert_eq!(shows(&[]), Availability::Hidden);
    // A file that is not on the local file system.
    let mut elsewhere = h.ctx(&dir, &[&dir.join("lake.jpg")]);
    for entry in &mut elsewhere.selection {
        entry.id.provider = types::ProviderId("mem");
    }
    assert_eq!(action.availability(&elsewhere), Availability::Hidden);

    // It points the desktop at the file where it lies.
    let lake = dir.join("lake.jpg");
    h.run("core.set_desktop_background", h.ctx(&dir, &[&lake]));
    assert_eq!(h.fake.desktop_backgrounds(), std::slice::from_ref(&lake));

    // What the desktop answers is the action's error.
    h.fake.set_background_refusal(Some("the desktop said no"));
    let refused = action.run(h.ctx(&dir, &[&lake]), &h.jobs, &h.ui);
    assert!(
        matches!(&refused, Err(error) if error.to_string().contains("the desktop said no")),
        "the refusal is the error"
    );
    assert_eq!(h.fake.desktop_backgrounds(), std::slice::from_ref(&lake));

    // A desktop Rick cannot set takes no format: nothing is offered.
    h.fake.set_background_formats(&[]);
    assert_eq!(shows(&["lake.jpg"]), Availability::Hidden);
    assert_eq!(shows(&["tree.png"]), Availability::Hidden);
}

#[test]
fn mount_shows_on_the_images_this_platform_mounts_and_goes_through_it() {
    use platform::{ImageFormat, Volumes as _};

    let h = harness();
    let dir = h.dir.path().join("images");
    fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
    for name in [
        "disc.iso",
        "disk.vhdx",
        "disk.dmg",
        "disk.qcow2",
        "notes.txt",
    ] {
        write(&dir.join(name), "x");
    }
    let mount = h.action("core.mount");
    let shows = |name: &str| mount.availability(&h.ctx(&dir, &[&dir.join(name)]));
    // As Linux: ISO yes, VHDX and DMG no, QCOW2 never.
    h.fake.set_mountable(&[ImageFormat::Iso, ImageFormat::Img]);
    assert_eq!(shows("disc.iso"), Availability::Enabled);
    assert_eq!(shows("disk.vhdx"), Availability::Hidden);
    assert_eq!(shows("disk.dmg"), Availability::Hidden);
    assert_eq!(shows("disk.qcow2"), Availability::Hidden);
    assert_eq!(shows("notes.txt"), Availability::Hidden);
    // As Windows: ISO, VHD and VHDX.
    h.fake
        .set_mountable(&[ImageFormat::Iso, ImageFormat::Vhd, ImageFormat::Vhdx]);
    assert_eq!(shows("disc.iso"), Availability::Enabled);
    assert_eq!(shows("disk.vhdx"), Availability::Enabled);
    assert_eq!(shows("disk.dmg"), Availability::Hidden);
    assert_eq!(shows("disk.qcow2"), Availability::Hidden);
    // As macOS: DMG, ISO and raw images.
    h.fake
        .set_mountable(&[ImageFormat::Dmg, ImageFormat::Iso, ImageFormat::Img]);
    assert_eq!(shows("disc.iso"), Availability::Enabled);
    assert_eq!(shows("disk.dmg"), Availability::Enabled);
    assert_eq!(shows("disk.vhdx"), Availability::Hidden);
    assert_eq!(shows("disk.qcow2"), Availability::Hidden);
    // A mixed selection, the empty selection and a folder hide it.
    assert_eq!(
        mount.availability(&h.ctx(&dir, &[&dir.join("disc.iso"), &dir.join("notes.txt")])),
        Availability::Hidden
    );
    assert_eq!(mount.availability(&h.ctx(&dir, &[])), Availability::Hidden);
    assert_eq!(
        mount.availability(&h.ctx(&dir, &[&dir])),
        Availability::Hidden
    );
    assert_eq!(
        mount.availability(&ActionCtx {
            pane: PaneId(1),
            location: vfs_rick::trash_location(),
            selection: h.entries(&[&dir.join("disc.iso")]),
            invoked_from: Invocation::ContextMenu,
            other: None,
        }),
        Availability::Hidden,
        "in the trash"
    );
    // Running it mounts through the platform: a job, then a volume.
    let outcome = h.run("core.mount", h.ctx(&dir, &[&dir.join("disc.iso")]));
    assert!(matches!(outcome, ActionOutcome::Started(_)), "{outcome:?}");
    assert_eq!(h.fake.mounted(), [dir.join("disc.iso")]);
    let volumes = h.fake.volumes().unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(volumes.len(), 1);
    assert_eq!(volumes[0].name, "disc");
    assert!(volumes[0].is_removable(), "Eject applies to it");
    h.fake.eject(&volumes[0]).unwrap_or_else(|e| panic!("{e}"));
    assert!(h.fake.volumes().is_ok_and(|v| v.is_empty()));
}

#[test]
fn an_office_document_is_told_by_its_extension() {
    for name in ["a.docx", "B.XLSM", "deck.potx", "v1.2.odt", "drawing.odg"] {
        assert!(super::is_office_document(name), "{name}");
    }
    // The old binary formats are no zip; an archive is no document.
    for name in ["a.doc", "a.zip", "docx", "a.docx.zip", "a."] {
        assert!(!super::is_office_document(name), "{name}");
    }
}

#[test]
fn every_action_has_an_id_label_and_core_group() {
    let h = harness();
    assert_eq!(h.registry.actions().len(), 28);
    // The application has the texts of the labels, not this crate.
    let english = include_str!("../../../locales/en.ftl");
    for action in h.registry.actions() {
        assert!(action.id().0.starts_with("core."), "{}", action.id().0);
        let text = format!("\n{} = ", action.label().key());
        assert!(english.contains(&text), "no English for{text}");
        assert_eq!(action.group(), ext::ActionGroup::Core);
        // Pin, Unpin, Open containing folder, Compute hash, Mount, Set as
        // desktop background and Browse contents have no shortcut in the
        // spec's tables; New file lost Mod+N to New window (QUESTIONS.md 66).
        let unbound = matches!(
            action.id().0,
            "core.pin"
                | "core.unpin"
                | "core.new_file"
                | "core.open_containing"
                | "core.open_containing_tab"
                | "core.create_link"
                | "core.hash"
                | "core.mount"
                | "core.download"
                | "core.set_desktop_background"
                | "core.browse_contents"
        );
        assert_eq!(
            action.default_shortcut().is_some(),
            !unbound,
            "{}",
            action.id().0
        );
    }
    for always in ["core.new_file", "core.new_folder", "core.reveal"] {
        assert_eq!(
            h.action(always).availability(&h.ctx(h.dir.path(), &[])),
            Availability::Enabled,
            "{always}"
        );
    }
    let core = Core::new(
        Arc::clone(&h.mounts),
        h.fake.clone(),
        h.pins.clone(),
        Arc::clone(&h.conflicts),
        Arc::clone(&h.scheduler),
    );
    assert_eq!(core.manifest().id, types::ExtId("core"));
    assert!(format!("{core:?}").contains("core"));
}

#[test]
fn pin_and_unpin_flip_and_undo() {
    let h = harness();
    let (file, folder) = (h.dir.path().join("a.txt"), h.dir.path().join("sub"));
    write(&file, "A");
    fs::create_dir(&folder).unwrap_or_else(|e| panic!("{e}"));
    let ctx = h.ctx(h.dir.path(), &[&file, &folder]);
    assert_eq!(
        h.action("core.unpin").availability(&ctx),
        Availability::Hidden,
        "nothing pinned yet"
    );

    let outcome = h.run("core.pin", ctx.clone());
    let ActionOutcome::Undoable(pin) = outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(pin.label(), "Pin 2 items");
    assert_eq!(
        h.pins.pinned(),
        [tests_local(&file), tests_local(&folder)],
        "both pinned, at the end, in order"
    );
    assert_eq!(
        h.action("core.pin").availability(&ctx),
        Availability::Hidden
    );
    assert_eq!(
        h.action("core.unpin").availability(&ctx),
        Availability::Enabled,
        "the label flips once everything is pinned"
    );
    // A mixed selection offers Pin again.
    let mixed = h.ctx(h.dir.path(), &[&file]);
    write(&h.dir.path().join("b.txt"), "B");
    let mixed_ctx = h.ctx(h.dir.path(), &[&file, &h.dir.path().join("b.txt")]);
    assert_eq!(
        h.action("core.pin").availability(&mixed_ctx),
        Availability::Enabled
    );
    assert_eq!(
        h.action("core.unpin").availability(&mixed_ctx),
        Availability::Hidden
    );

    pin.undo(&h.jobs).unwrap_or_else(|e| panic!("{e}"));
    assert!(h.pins.pinned().is_empty(), "undo removes what pin added");
    pin.redo(&h.jobs).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(h.pins.pinned().len(), 2);

    let outcome = h.run("core.unpin", mixed);
    let ActionOutcome::Undoable(unpin) = outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(unpin.label(), "Unpin a.txt");
    assert_eq!(h.pins.pinned(), [tests_local(&folder)]);
    unpin.undo(&h.jobs).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        h.pins.pinned(),
        [tests_local(&file), tests_local(&folder)],
        "undo puts it back at its old index"
    );
}

#[test]
fn pin_command_inserts_at_a_position_and_skips_what_is_pinned() {
    let h = harness();
    let pins: Arc<dyn PinStore> = h.pins.clone();
    let a = tests_local(&h.dir.path().join("a"));
    let b = tests_local(&h.dir.path().join("b"));
    let c = tests_local(&h.dir.path().join("c"));
    super::pin_command(Arc::clone(&pins), vec![a.clone(), b.clone()], None)
        .redo(&h.jobs)
        .unwrap_or_else(|e| panic!("{e}"));
    let command = super::pin_command(Arc::clone(&pins), vec![c.clone(), a.clone()], Some(1));
    command.redo(&h.jobs).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(h.pins.pinned(), [a.clone(), c.clone(), b.clone()]);
    assert_eq!(command.label(), "Pin c", "only what was not pinned counts");
    command.undo(&h.jobs).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(h.pins.pinned(), [a.clone(), b.clone()], "a stays pinned");
    let unpin = super::unpin_command(Arc::clone(&pins), a.clone());
    unpin.redo(&h.jobs).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(h.pins.pinned(), std::slice::from_ref(&b));
    unpin.undo(&h.jobs).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(h.pins.pinned(), [a, b]);
}

#[test]
fn transfer_moves_with_undo_and_copies_without() {
    let h = harness();
    let (src, dst) = (h.dir.path().join("src"), h.dir.path().join("dst"));
    fs::create_dir_all(src.join("folder")).unwrap_or_else(|e| panic!("{e}"));
    fs::create_dir_all(&dst).unwrap_or_else(|e| panic!("{e}"));
    write(&src.join("a.txt"), "A");
    write(&src.join("folder/inner.txt"), "I");

    let outcome = super::transfer(
        &h.jobs,
        Arc::clone(&h.mounts),
        Arc::clone(&h.conflicts),
        Arc::clone(&h.scheduler),
        &[
            tests_local(&src.join("a.txt")),
            tests_local(&src.join("folder")),
        ],
        &tests_local(&dst),
        TransferKind::Move,
    )
    .unwrap_or_else(|e| panic!("{e}"));
    h.settle();
    let ActionOutcome::Undoable(command) = outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(command.label(), "Move 2 items to dst");
    assert!(!src.join("a.txt").exists());
    assert_eq!(fs::read_to_string(dst.join("a.txt")).ok(), Some("A".into()));
    assert!(dst.join("folder/inner.txt").exists());
    command.undo(&h.jobs).unwrap_or_else(|e| panic!("{e}"));
    h.settle();
    assert!(src.join("a.txt").exists());
    assert!(src.join("folder/inner.txt").exists());
    assert!(!dst.join("a.txt").exists());

    let outcome = super::transfer(
        &h.jobs,
        Arc::clone(&h.mounts),
        Arc::clone(&h.conflicts),
        Arc::clone(&h.scheduler),
        &[tests_local(&src.join("a.txt"))],
        &tests_local(&dst),
        TransferKind::Copy,
    )
    .unwrap_or_else(|e| panic!("{e}"));
    h.settle();
    assert!(matches!(outcome, ActionOutcome::Started(_)), "{outcome:?}");
    assert!(src.join("a.txt").exists(), "a copy leaves the source");
    assert_eq!(fs::read_to_string(dst.join("a.txt")).ok(), Some("A".into()));

    assert!(matches!(
        super::transfer(
            &h.jobs,
            Arc::clone(&h.mounts),
            Arc::clone(&h.conflicts),
            Arc::clone(&h.scheduler),
            &[],
            &tests_local(&dst),
            TransferKind::Copy,
        ),
        Err(types::Error::Unsupported("ops-nothing-to-transfer"))
    ));
}

/// Answers the first open conflict with `answer` once a job asks. A job may
/// have to wait first until what it moved is on the disk, and a busy disk
/// takes its time.
fn answer_conflict(h: &Harness, answer: types::ConflictAnswer) -> types::Conflict {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let fresh = h.conflicts.take_new();
        if let Some(conflict) = fresh.into_iter().next() {
            assert!(h.conflicts.is_waiting(conflict.id));
            assert!(h.conflicts.answer(conflict.id, answer));
            return conflict;
        }
        assert!(Instant::now() < deadline, "no conflict was asked");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// A source folder with `a.txt`, `b.txt` and `sub/inner.txt`, and a target
/// folder that already holds `a.txt`, `b.txt` and `sub/other.txt`.
fn conflicting_tree(h: &Harness) -> (std::path::PathBuf, std::path::PathBuf) {
    let (src, dst) = (h.dir.path().join("src"), h.dir.path().join("dst"));
    fs::create_dir_all(src.join("sub")).unwrap_or_else(|e| panic!("{e}"));
    fs::create_dir_all(dst.join("sub")).unwrap_or_else(|e| panic!("{e}"));
    write(&src.join("a.txt"), "new a");
    write(&src.join("b.txt"), "new b");
    write(&src.join("sub/inner.txt"), "inner");
    write(&dst.join("a.txt"), "old a");
    write(&dst.join("b.txt"), "old b");
    write(&dst.join("sub/other.txt"), "other");
    (src, dst)
}

fn paste_all(h: &Harness, src: &Path, dst: &Path) -> ActionOutcome {
    let ctx = h.ctx(
        src,
        &[&src.join("a.txt"), &src.join("b.txt"), &src.join("sub")],
    );
    h.run("core.copy", ctx);
    let action = h.action("core.paste");
    action
        .run(h.ctx(dst, &[]), &h.jobs, &h.ui)
        .unwrap_or_else(|e| panic!("{e}"))
}

#[test]
fn a_paste_over_existing_names_asks_and_skip_leaves_the_target_alone() {
    let h = harness();
    let (src, dst) = conflicting_tree(&h);
    let outcome = paste_all(&h, &src, &dst);
    let ActionOutcome::Started(id) = outcome else {
        panic!("{outcome:?}");
    };
    let first = answer_conflict(&h, types::ConflictAnswer::once(types::Resolution::Skip));
    assert_eq!(first.job, id);
    // Both sides are there to compare: a file meets a file.
    assert!(!first.existing.is_dir && !first.incoming.is_dir);
    assert_eq!(first.existing.size, Some(5), "old a");
    assert_eq!(first.incoming.size, Some(5), "new a");
    assert!(first.existing.modified.is_some() && first.incoming.modified.is_some());
    assert_eq!(first.proposed, "a (2).txt");
    // The job counted its conflicts before it brought anything.
    assert_eq!(first.position, Some((1, 3)));
    assert_eq!(first.remaining, 2);
    let second = answer_conflict(&h, types::ConflictAnswer::once(types::Resolution::Skip));
    assert_eq!(second.proposed, "b (2).txt");
    assert_eq!(second.position, Some((2, 3)));
    let third = answer_conflict(&h, types::ConflictAnswer::once(types::Resolution::Skip));
    assert!(third.between_folders());
    assert_eq!(third.existing.size, None, "a folder's size is not counted");
    assert_eq!(third.position, Some((3, 3)));
    assert_eq!(third.remaining, 0);
    h.settle();
    assert_eq!(
        fs::read_to_string(dst.join("a.txt")).ok(),
        Some("old a".into())
    );
    assert_eq!(
        fs::read_to_string(dst.join("b.txt")).ok(),
        Some("old b".into())
    );
    assert!(!dst.join("sub/inner.txt").exists());
    assert_eq!(h.conflicts.take_new().len(), 0, "no new conflict");
}

#[test]
fn overwrite_replaces_files_and_merges_folders() {
    let h = harness();
    let (src, dst) = conflicting_tree(&h);
    paste_all(&h, &src, &dst);
    answer_conflict(
        &h,
        types::ConflictAnswer::for_all(types::Resolution::Overwrite),
    );
    h.settle();
    assert_eq!(
        fs::read_to_string(dst.join("a.txt")).ok(),
        Some("new a".into())
    );
    assert_eq!(
        fs::read_to_string(dst.join("b.txt")).ok(),
        Some("new b".into())
    );
    assert!(dst.join("sub/inner.txt").exists(), "merged in");
    assert!(
        dst.join("sub/other.txt").exists(),
        "merge keeps what was there"
    );
    assert!(src.join("a.txt").exists(), "a copy leaves the source");
}

#[test]
fn keep_both_lands_under_the_first_free_number_and_leaves_the_existing_file() {
    let h = harness();
    let (src, dst) = conflicting_tree(&h);
    // `a (2).txt` is taken too: the first free number is 3.
    write(&dst.join("a (2).txt"), "an earlier copy");
    let ctx = h.ctx(&src, &[&src.join("a.txt")]);
    h.run("core.copy", ctx);
    h.action("core.paste")
        .run(h.ctx(&dst, &[]), &h.jobs, &h.ui)
        .unwrap_or_else(|e| panic!("{e}"));
    let asked = h.conflicts.take_new();
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut asked = asked;
    while asked.is_empty() {
        assert!(Instant::now() < deadline, "no conflict was asked");
        std::thread::sleep(Duration::from_millis(5));
        asked = h.conflicts.take_new();
    }
    let conflict = asked.remove(0);
    assert_eq!(conflict.proposed, "a (3).txt");
    // One conflict: no "n of m", nothing remaining.
    assert_eq!(conflict.position, Some((1, 1)));
    assert_eq!(conflict.remaining, 0);
    // Keep both is the proposed name.
    assert!(h.conflicts.answer(
        conflict.id,
        types::ConflictAnswer::once(types::Resolution::Rename(conflict.proposed.clone())),
    ));
    h.settle();
    assert_eq!(
        fs::read_to_string(dst.join("a (3).txt")).ok(),
        Some("new a".into())
    );
    assert_eq!(
        fs::read_to_string(dst.join("a.txt")).ok(),
        Some("old a".into()),
        "the existing file is untouched"
    );
    assert_eq!(
        fs::read_to_string(dst.join("a (2).txt")).ok(),
        Some("an earlier copy".into())
    );
}

#[test]
fn keep_both_for_the_remaining_numbers_the_files_and_still_asks_about_two_folders() {
    let h = harness();
    let (src, dst) = conflicting_tree(&h);
    paste_all(&h, &src, &dst);
    answer_conflict(
        &h,
        types::ConflictAnswer::once(types::Resolution::Rename("fresh.txt".into())),
    );
    answer_conflict(
        &h,
        types::ConflictAnswer::for_all(types::Resolution::Rename(String::new())),
    );
    // Keeping both does not answer for a folder that meets a folder.
    let folders = answer_conflict(
        &h,
        types::ConflictAnswer::once(types::Resolution::Overwrite),
    );
    assert!(folders.between_folders());
    assert_eq!(folders.position, Some((3, 3)));
    h.settle();
    assert_eq!(
        fs::read_to_string(dst.join("fresh.txt")).ok(),
        Some("new a".into())
    );
    assert_eq!(
        fs::read_to_string(dst.join("a.txt")).ok(),
        Some("old a".into())
    );
    assert_eq!(
        fs::read_to_string(dst.join("b (2).txt")).ok(),
        Some("new b".into())
    );
    assert!(dst.join("sub/inner.txt").exists(), "the folders merged");
    assert!(!dst.join("sub (2)").exists(), "a folder is not kept twice");
    assert!(dst.join("sub/other.txt").exists());
}

#[test]
fn cancel_leaves_everything_untouched_and_ends_the_job_cancelled() {
    let h = harness();
    let (src, dst) = conflicting_tree(&h);
    let (jobs, mut events) = JobRunner::with_events();
    let ctx = h.ctx(
        src.as_path(),
        &[&src.join("a.txt"), &src.join("b.txt"), &src.join("sub")],
    );
    h.run("core.copy", ctx);
    h.action("core.paste")
        .run(h.ctx(&dst, &[]), &jobs, &h.ui)
        .unwrap_or_else(|e| panic!("{e}"));
    answer_conflict(&h, types::ConflictAnswer::once(types::Resolution::Cancel));
    let deadline = Instant::now() + Duration::from_secs(5);
    while !jobs.running().is_empty() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
    let mut finished = None;
    while let Ok(event) = events.try_recv() {
        if let runtime::JobEvent::Finished { result, .. } = event {
            finished = Some(result);
        }
    }
    assert!(
        matches!(finished, Some(Err(types::Error::Cancelled))),
        "{finished:?}"
    );
    assert_eq!(
        fs::read_to_string(dst.join("a.txt")).ok(),
        Some("old a".into())
    );
    assert_eq!(
        fs::read_to_string(dst.join("b.txt")).ok(),
        Some("old b".into())
    );
    assert!(!dst.join("sub/inner.txt").exists());
}

#[test]
fn a_move_that_overwrites_merges_and_its_undo_moves_back() {
    let h = harness();
    let (src, dst) = conflicting_tree(&h);
    let ctx = h.ctx(src.as_path(), &[&src.join("a.txt"), &src.join("sub")]);
    h.run("core.cut", ctx);
    let outcome = h
        .action("core.paste")
        .run(h.ctx(&dst, &[]), &h.jobs, &h.ui)
        .unwrap_or_else(|e| panic!("{e}"));
    let ActionOutcome::Undoable(command) = outcome else {
        panic!("{outcome:?}");
    };
    answer_conflict(
        &h,
        types::ConflictAnswer::for_all(types::Resolution::Overwrite),
    );
    h.settle();
    assert_eq!(
        fs::read_to_string(dst.join("a.txt")).ok(),
        Some("new a".into())
    );
    assert!(!src.join("a.txt").exists(), "moved");
    assert!(!src.join("sub").exists(), "the folder was merged away");
    assert!(dst.join("sub/inner.txt").exists());
    assert!(dst.join("sub/other.txt").exists());
    command.undo(&h.jobs).unwrap_or_else(|e| panic!("{e}"));
    h.settle();
    assert_eq!(
        fs::read_to_string(src.join("a.txt")).ok(),
        Some("new a".into())
    );
    assert!(src.join("sub/inner.txt").exists());
    assert!(!dst.join("a.txt").exists());
}

#[test]
fn open_containing_folder_is_available_away_from_the_selection_folder() {
    let h = harness();
    let dir = h.dir.path().join("d");
    fs::create_dir_all(dir.join("sub")).unwrap_or_else(|e| panic!("{e}"));
    write(&dir.join("sub/deep.txt"), "x");
    write(&dir.join("here.txt"), "y");
    let action = h.action("core.open_containing");
    assert!(matches!(
        action.availability(&h.ctx(&dir, &[])),
        Availability::Disabled(_)
    ));
    assert!(matches!(
        action.availability(&h.ctx(&dir, &[&dir.join("here.txt")])),
        Availability::Disabled(_)
    ));
    assert_eq!(
        action.availability(&h.ctx(&dir, &[&dir.join("sub/deep.txt")])),
        Availability::Enabled
    );
    assert_eq!(
        h.action("core.open_containing_tab")
            .availability(&h.ctx(&dir, &[&dir.join("sub/deep.txt")])),
        Availability::Enabled
    );
    assert!(matches!(
        h.run(
            "core.open_containing",
            h.ctx(&dir, &[&dir.join("sub/deep.txt")])
        ),
        ActionOutcome::Done
    ));
}

/// In the Trash view the file actions are hidden and Delete permanently
/// stays (the trash plugin's own actions join it there); in another virtual
/// location the writing actions are hidden and the rest work on the real
/// entries listed there.
#[test]
fn virtual_locations_hide_the_actions_that_do_not_apply() {
    let h = harness();
    let dir = h.dir.path().join("d");
    fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
    write(&dir.join("one.txt"), "1");
    let entries = h.entries(&[&dir.join("one.txt")]);
    let trash_ctx = ActionCtx {
        pane: PaneId(1),
        location: vfs_rick::trash_location(),
        selection: entries.clone(),
        invoked_from: Invocation::ContextMenu,
        other: None,
    };
    for hidden in [
        "core.copy",
        "core.cut",
        "core.paste",
        "core.duplicate",
        "core.rename",
        "core.trash",
        "core.new_file",
        "core.new_folder",
        "core.copy_path",
        "core.reveal",
        "core.open_default",
        "core.pin",
        "core.unpin",
    ] {
        assert_eq!(
            h.action(hidden).availability(&trash_ctx),
            Availability::Hidden,
            "{hidden} in the trash"
        );
    }
    assert_eq!(
        h.action("core.delete").availability(&trash_ctx),
        Availability::Enabled,
        "Delete permanently goes through the view's own remove"
    );
    let favorites_ctx = ActionCtx {
        pane: PaneId(1),
        location: vfs_rick::Virtual::Favorites.location(),
        selection: entries,
        invoked_from: Invocation::ContextMenu,
        other: None,
    };
    for hidden in [
        "core.paste",
        "core.rename",
        "core.new_file",
        "core.new_folder",
    ] {
        assert_eq!(
            h.action(hidden).availability(&favorites_ctx),
            Availability::Hidden,
            "{hidden} in Favorites"
        );
    }
    for shown in [
        "core.copy",
        "core.open_default",
        "core.copy_path",
        "core.pin",
        "core.trash",
    ] {
        assert_eq!(
            h.action(shown).availability(&favorites_ctx),
            Availability::Enabled,
            "{shown} in Favorites"
        );
    }
    assert!(super::is_virtual(&favorites_ctx));
    assert!(!super::is_trash(&favorites_ctx));
}

/// An in-memory provider with `NATIVE_TRANSFER`: files by path, a
/// `transfer` that moves or copies the keys itself and records the call,
/// and an `open_read` that counts the bytes handed out, so a test can
/// prove a transfer streamed nothing. Copies answer `Unsupported` when
/// `copies` is off, as an SFTP server would.
mod native {
    use std::collections::{BTreeMap, BTreeSet};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

    use ext::{
        Capabilities, ChangeStream, CopyOptions, EntryStream, LinkKind, ListOptions, Provider,
        ReadHandle, RemoveMode, TransferMode, WriteHandle, WriteOptions, async_trait,
    };
    use futures::StreamExt as _;
    use futures::stream;
    use runtime::ProgressSink;
    use tokio::io::AsyncReadExt as _;
    use types::{
        Attrs, CancelToken, Entry, EntryId, EntryKind, Error, Location, Progress, ProviderId, VPath,
    };

    pub(super) const ID: ProviderId = ProviderId("store");

    /// A store shaped like an object store's account: its root takes
    /// folders (containers) and no file, and a new folder's name there has
    /// lowercase letters only.
    pub(super) struct Native {
        files: Mutex<BTreeMap<String, Vec<u8>>>,
        /// Every `create_dir` call, by path.
        pub(super) made: Mutex<Vec<String>>,
        copies: bool,
        /// Bytes handed out through `open_read`.
        pub(super) read_bytes: Arc<AtomicU64>,
        /// Every `transfer` call: the mode, the items, the target folder.
        pub(super) transfers: Mutex<Vec<(TransferMode, Vec<String>, String)>>,
        /// Files that are refused: reading one breaks off half way, and it
        /// is neither transferred nor removed.
        pub(super) refused: Mutex<BTreeSet<String>>,
        /// Files that are not removed.
        kept: Mutex<BTreeSet<String>>,
        /// Called with the path of each file that is written.
        written: Mutex<Option<Written>>,
        /// Called with the path of each file that is read.
        read: Mutex<Option<Written>>,
        /// A file whose name somebody else takes when it is transferred, and
        /// what they put there.
        taken: Mutex<Option<(String, Vec<u8>)>>,
    }

    type Written = Box<dyn Fn(&str) + Send>;

    fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
        m.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn key(loc: &Location) -> String {
        loc.path.to_string_lossy().trim_end_matches('/').to_owned()
    }

    fn taken() -> Error {
        Error::Io(std::io::ErrorKind::AlreadyExists.into())
    }

    impl Native {
        pub(super) fn new(copies: bool, files: &[(&str, &[u8])]) -> Arc<Self> {
            Arc::new(Self {
                files: Mutex::new(
                    files
                        .iter()
                        .map(|(p, b)| ((*p).to_owned(), b.to_vec()))
                        .collect(),
                ),
                made: Mutex::new(Vec::new()),
                copies,
                read_bytes: Arc::new(AtomicU64::new(0)),
                transfers: Mutex::new(Vec::new()),
                refused: Mutex::default(),
                kept: Mutex::default(),
                written: Mutex::default(),
                read: Mutex::default(),
                taken: Mutex::default(),
            })
        }

        /// Has somebody put `bytes` where `path` is transferred to.
        pub(super) fn take_name_of(&self, path: &str, bytes: &[u8]) {
            *lock(&self.taken) = Some((path.to_owned(), bytes.to_vec()));
        }

        pub(super) fn size(&self, path: &str) -> Option<usize> {
            lock(&self.files).get(path).map(Vec::len)
        }

        /// Calls `then` with the path of each file that is written.
        pub(super) fn when_written(&self, then: impl Fn(&str) + Send + 'static) {
            *lock(&self.written) = Some(Box::new(then));
        }

        /// Calls `then` with the path of each file that is read.
        pub(super) fn when_read(&self, then: impl Fn(&str) + Send + 'static) {
            *lock(&self.read) = Some(Box::new(then));
        }

        /// Refuses these files, and no others.
        pub(super) fn refuse(&self, paths: &[&str]) {
            *lock(&self.refused) = paths.iter().map(|p| (*p).to_owned()).collect();
        }

        /// Refuses to remove this file, which can be read.
        pub(super) fn refuse_removal(&self, path: &str) {
            lock(&self.kept).insert(path.to_owned());
        }

        fn check(&self, path: &str) -> Result<(), Error> {
            if lock(&self.refused).contains(path) {
                return Err(Error::PermissionDenied);
            }
            Ok(())
        }

        pub(super) fn paths(&self) -> Vec<String> {
            lock(&self.files).keys().cloned().collect()
        }

        pub(super) fn entry(path: &str, size: Option<u64>) -> Entry {
            Entry {
                id: EntryId::new(ID, u128::from(path.len() as u64)),
                name: path.rsplit('/').next().unwrap_or(path).to_owned(),
                path: VPath::from(path),
                kind: if size.is_some() {
                    EntryKind::File
                } else {
                    EntryKind::Dir
                },
                size,
                created: None,
                modified: None,
                accessed: None,
                attrs: Attrs::empty(),
                mime: None,
            }
        }
    }

    /// A reader that has nothing but an error.
    struct Refused;

    impl tokio::io::AsyncRead for Refused {
        fn poll_read(
            self: std::pin::Pin<&mut Self>,
            _cx: &mut std::task::Context<'_>,
            _buf: &mut tokio::io::ReadBuf<'_>,
        ) -> std::task::Poll<std::io::Result<()>> {
            std::task::Poll::Ready(Err(std::io::ErrorKind::PermissionDenied.into()))
        }
    }

    /// A reader that adds what it hands out to the provider's count.
    struct Counted {
        inner: std::io::Cursor<Vec<u8>>,
        count: Arc<AtomicU64>,
    }

    impl tokio::io::AsyncRead for Counted {
        fn poll_read(
            mut self: std::pin::Pin<&mut Self>,
            _cx: &mut std::task::Context<'_>,
            buf: &mut tokio::io::ReadBuf<'_>,
        ) -> std::task::Poll<std::io::Result<()>> {
            let n = std::io::Read::read(&mut self.inner, buf.initialize_unfilled())?;
            buf.advance(n);
            self.count.fetch_add(n as u64, Ordering::SeqCst);
            std::task::Poll::Ready(Ok(()))
        }
    }

    #[async_trait]
    impl Provider for Native {
        fn id(&self) -> ProviderId {
            ID
        }
        fn capabilities(&self, loc: &Location) -> Capabilities {
            let caps = Capabilities::WRITE
                | Capabilities::NATIVE_TRANSFER
                | Capabilities::REMOTE
                | Capabilities::CREATE_DIR
                | Capabilities::DOWNLOAD;
            if key(loc) == "/links" {
                // As a Windows drive: a choice of links.
                caps | Capabilities::SYMLINK | Capabilities::SHORTCUT
            } else if key(loc).is_empty() {
                caps
            } else {
                caps | Capabilities::CREATE_FILE
            }
        }
        fn unavailable_reason(&self, loc: &Location, capability: Capabilities) -> Option<String> {
            (key(loc).is_empty() && capability.contains(Capabilities::CREATE_FILE))
                .then(|| "Files live inside a container".to_owned())
        }
        fn name_problem(&self, loc: &Location) -> Option<String> {
            let path = key(loc);
            let (parent, name) = path.rsplit_once('/')?;
            (parent.is_empty() && !name.chars().all(|c| c.is_ascii_lowercase()))
                .then(|| "A container name has lowercase letters only".to_owned())
        }
        fn list(&self, loc: &Location, _opts: ListOptions, _cancel: CancelToken) -> EntryStream {
            let dir = key(loc);
            let prefix = format!("{dir}/");
            let files = lock(&self.files);
            let mut entries: Vec<Entry> = files
                .iter()
                .filter(|(p, _)| p.rsplit_once('/').is_some_and(|(parent, _)| parent == dir))
                .map(|(p, b)| Self::entry(p, Some(b.len() as u64)))
                .collect();
            // The folders directly below: the prefixes files share.
            let mut folders: Vec<String> = files
                .keys()
                .filter_map(|p| p.strip_prefix(&prefix))
                .filter_map(|rest| rest.split_once('/'))
                .map(|(folder, _)| format!("{prefix}{folder}"))
                .collect();
            folders.dedup();
            entries.extend(folders.iter().map(|p| Self::entry(p, None)));
            stream::once(async move { Ok(entries) }).boxed()
        }
        async fn stat(&self, loc: &Location) -> Result<Entry, Error> {
            let path = key(loc);
            let files = lock(&self.files);
            if let Some(bytes) = files.get(&path) {
                return Ok(Self::entry(&path, Some(bytes.len() as u64)));
            }
            let prefix = format!("{path}/");
            if path.is_empty() || files.keys().any(|k| k.starts_with(&prefix)) {
                return Ok(Self::entry(&path, None));
            }
            Err(Error::NotFound)
        }
        async fn open_read(&self, loc: &Location) -> Result<ReadHandle, Error> {
            if let Some(then) = &*lock(&self.read) {
                then(&key(loc));
            }
            let bytes = lock(&self.files)
                .get(&key(loc))
                .cloned()
                .ok_or(Error::NotFound)?;
            if self.check(&key(loc)).is_err() {
                let half = std::io::Cursor::new(bytes[..bytes.len() / 2].to_vec());
                return Ok(Box::new(half.chain(Refused)));
            }
            Ok(Box::new(Counted {
                inner: std::io::Cursor::new(bytes),
                count: Arc::clone(&self.read_bytes),
            }))
        }
        async fn open_write(
            &self,
            loc: &Location,
            _opts: WriteOptions,
        ) -> Result<WriteHandle, Error> {
            lock(&self.files).insert(key(loc), Vec::new());
            if let Some(then) = &*lock(&self.written) {
                then(&key(loc));
            }
            Ok(Box::new(tokio::io::sink()))
        }
        async fn create_dir(&self, loc: &Location) -> Result<Entry, Error> {
            lock(&self.made).push(key(loc));
            Ok(Self::entry(&key(loc), None))
        }
        async fn rename(&self, _from: &Location, _to: &Location) -> Result<Entry, Error> {
            Err(Error::Unsupported("no rename in the store"))
        }
        async fn remove(&self, loc: &Location, _mode: RemoveMode) -> Result<(), Error> {
            let path = key(loc);
            self.check(&path)?;
            if lock(&self.kept).contains(&path) {
                return Err(Error::PermissionDenied);
            }
            let prefix = format!("{path}/");
            lock(&self.files).retain(|k, _| *k != path && !k.starts_with(&prefix));
            Ok(())
        }
        async fn link(&self, _t: &Location, _at: &Location, _k: LinkKind) -> Result<Entry, Error> {
            Err(Error::Unsupported("no links in the store"))
        }
        async fn copy(
            &self,
            from: &Location,
            to: &Location,
            opts: CopyOptions,
            progress: ProgressSink,
            _cancel: CancelToken,
        ) -> Result<(), Error> {
            self.check(&key(from))?;
            if !opts.overwrite && lock(&self.files).contains_key(&key(to)) {
                return Err(taken());
            }
            let bytes = lock(&self.files)
                .get(&key(from))
                .cloned()
                .ok_or(Error::NotFound)?;
            let total = bytes.len() as u64;
            lock(&self.files).insert(key(to), bytes);
            progress.report(Progress::Bytes {
                done: total,
                total: Some(total),
            });
            Ok(())
        }
        async fn transfer(
            &self,
            items: &[Location],
            to: &Location,
            mode: TransferMode,
            _progress: ProgressSink,
            _cancel: CancelToken,
        ) -> Result<(), Error> {
            if mode == TransferMode::Copy && !self.copies {
                return Err(Error::Unsupported("the store cannot copy by itself"));
            }
            lock(&self.transfers).push((mode, items.iter().map(key).collect(), key(to)));
            let dir = key(to);
            let mut files = lock(&self.files);
            for item in items {
                let from = key(item);
                self.check(&from)?;
                let name = from.rsplit('/').next().unwrap_or(&from).to_owned();
                if let Some((path, bytes)) = &*lock(&self.taken)
                    && *path == from
                {
                    files.insert(format!("{dir}/{name}"), bytes.clone());
                    return Err(taken());
                }
                let moved: Vec<(String, Vec<u8>)> = files
                    .iter()
                    .filter(|(k, _)| **k == from || k.starts_with(&format!("{from}/")))
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect();
                for (k, v) in moved {
                    let rest = &k[from.len()..];
                    files.insert(format!("{dir}/{name}{rest}"), v);
                    if mode == TransferMode::Move {
                        files.remove(&k);
                    }
                }
            }
            Ok(())
        }
        fn watch(&self, _loc: &Location) -> Result<ChangeStream, Error> {
            Err(Error::Unsupported("no watches in the store"))
        }
    }
}

/// Acceptance (issue 21): a move or copy within one provider instance
/// with `NATIVE_TRANSFER` goes through the provider's `transfer`, in one
/// call per target folder, and streams nothing through `open_read`; the
/// undo of the move goes back the same way.
#[test]
fn a_transfer_within_a_native_provider_streams_nothing() {
    let h = harness();
    let store = native::Native::new(
        true,
        &[
            ("/bucket/a.bin", &[1u8; 4096][..]),
            ("/bucket/tree/inner.bin", &[2u8; 2048][..]),
            ("/other/.keep", b""),
        ],
    );
    h.mounts.mount(Arc::clone(&store) as Arc<dyn ext::Provider>);
    let loc = |path: &str| Location::new(native::ID, path);

    let outcome = super::transfer(
        &h.jobs,
        Arc::clone(&h.mounts),
        Arc::clone(&h.conflicts),
        Arc::clone(&h.scheduler),
        &[loc("/bucket/a.bin"), loc("/bucket/tree")],
        &loc("/other"),
        TransferKind::Move,
    )
    .unwrap_or_else(|e| panic!("{e}"));
    h.settle();
    let ActionOutcome::Undoable(command) = outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(
        store.paths(),
        ["/other/.keep", "/other/a.bin", "/other/tree/inner.bin"]
    );
    {
        let transfers = store
            .transfers
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        assert_eq!(
            *transfers,
            [(
                ext::TransferMode::Move,
                vec!["/bucket/a.bin".to_owned(), "/bucket/tree".to_owned()],
                "/other".to_owned()
            )],
            "one call for the whole selection"
        );
    }
    assert_eq!(
        store.read_bytes.load(std::sync::atomic::Ordering::SeqCst),
        0,
        "nothing streamed through the machine"
    );

    // The undo moves back natively too: the items of one target folder
    // in one call.
    command.undo(&h.jobs).unwrap_or_else(|e| panic!("{e}"));
    h.settle();
    assert_eq!(
        store.paths(),
        ["/bucket/a.bin", "/bucket/tree/inner.bin", "/other/.keep"]
    );
    assert_eq!(
        store
            .transfers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len(),
        2
    );
    assert_eq!(
        store.read_bytes.load(std::sync::atomic::Ordering::SeqCst),
        0
    );

    // A copy goes the same way.
    let outcome = super::transfer(
        &h.jobs,
        Arc::clone(&h.mounts),
        Arc::clone(&h.conflicts),
        Arc::clone(&h.scheduler),
        &[loc("/bucket/a.bin")],
        &loc("/other"),
        TransferKind::Copy,
    )
    .unwrap_or_else(|e| panic!("{e}"));
    h.settle();
    assert!(matches!(outcome, ActionOutcome::Started(_)), "{outcome:?}");
    assert!(store.paths().contains(&"/other/a.bin".to_owned()));
    assert!(store.paths().contains(&"/bucket/a.bin".to_owned()));
    assert_eq!(
        store.read_bytes.load(std::sync::atomic::Ordering::SeqCst),
        0
    );
}

/// A provider that answers `Unsupported` for a mode (an SFTP server
/// renames but cannot copy) gets the kernel's path for it; a transfer to
/// another provider is never native.
#[test]
fn a_mode_the_provider_cannot_transfer_falls_back_to_the_kernel() {
    let h = harness();
    let store = native::Native::new(false, &[("/bucket/a.bin", &[7u8; 1024][..])]);
    h.mounts.mount(Arc::clone(&store) as Arc<dyn ext::Provider>);
    let loc = |path: &str| Location::new(native::ID, path);
    super::transfer(
        &h.jobs,
        Arc::clone(&h.mounts),
        Arc::clone(&h.conflicts),
        Arc::clone(&h.scheduler),
        &[loc("/bucket/a.bin")],
        &loc("/other"),
        TransferKind::Copy,
    )
    .unwrap_or_else(|e| panic!("{e}"));
    h.settle();
    assert_eq!(store.paths(), ["/bucket/a.bin", "/other/a.bin"]);
    assert!(
        store
            .transfers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_empty(),
        "the refused call is not recorded as a transfer"
    );

    // Into the local disk: the streamed path, every byte read.
    let dst = h.dir.path().join("down");
    fs::create_dir_all(&dst).unwrap_or_else(|e| panic!("{e}"));
    super::transfer(
        &h.jobs,
        Arc::clone(&h.mounts),
        Arc::clone(&h.conflicts),
        Arc::clone(&h.scheduler),
        &[loc("/bucket/a.bin")],
        &tests_local(&dst),
        TransferKind::Copy,
    )
    .unwrap_or_else(|e| panic!("{e}"));
    h.settle();
    assert_eq!(
        fs::read(dst.join("a.bin")).map(|b| b.len()).ok(),
        Some(1024)
    );
    assert_eq!(
        store.read_bytes.load(std::sync::atomic::Ordering::SeqCst),
        1024
    );
}
#[test]
fn open_with_lists_the_platforms_applications_and_remembers_the_choice() {
    let h = harness();
    let dir = h.dir.path().join("docs");
    fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
    write(&dir.join("a.txt"), "A");
    let action = h.action("core.open_with");
    assert!(matches!(
        action.availability(&h.ctx(&dir, &[])),
        Availability::Disabled(_)
    ));
    // The second fake application, remembered for .txt files.
    h.ui.answer_form(vec![
        ("app", ext::Value::Choice(1)),
        ("remember", ext::Value::Check(true)),
    ]);
    h.run("core.open_with", h.ctx(&dir, &[&dir.join("a.txt")]));
    let opened = h.fake.opened_with();
    assert_eq!(opened.len(), 1);
    assert_eq!(opened[0].0, dir.join("a.txt"));
    assert_eq!(opened[0].1.id, platform::FAKE_APPLICATIONS[1].1);
    let file = h.fake.config_dir().join(super::OPEN_WITH_FILE);
    let text = fs::read_to_string(&file).unwrap_or_default();
    assert!(text.contains("txt = \"fake-viewer\""), "{text}");

    // Another program, typed.
    h.ui.answer_form(vec![
        ("app", ext::Value::Choice(9)),
        ("command", ext::Value::Text("/opt/tool/view --fast".into())),
    ]);
    h.run("core.open_with", h.ctx(&dir, &[&dir.join("a.txt")]));
    let opened = h.fake.opened_with();
    assert_eq!(opened.len(), 2);
    assert_eq!(opened[1].1.id, "/opt/tool/view --fast");
    assert_eq!(opened[1].1.name, "view");
}

#[test]
fn paste_as_link_makes_symlinks_and_undo_removes_them() {
    let h = harness();
    let (src, dst) = (h.dir.path().join("src"), h.dir.path().join("dst"));
    fs::create_dir_all(&src).unwrap_or_else(|e| panic!("{e}"));
    fs::create_dir_all(&dst).unwrap_or_else(|e| panic!("{e}"));
    write(&src.join("a.txt"), "A");
    fs::create_dir(src.join("sub")).unwrap_or_else(|e| panic!("{e}"));
    let paste_link = h.action("core.paste_link");
    assert!(matches!(
        paste_link.availability(&h.ctx(&dst, &[])),
        Availability::Disabled(_)
    ));
    h.run(
        "core.copy",
        h.ctx(&src, &[&src.join("a.txt"), &src.join("sub")]),
    );
    let outcome = h.run("core.paste_link", h.ctx(&dst, &[]));
    let ActionOutcome::Undoable(command) = outcome else {
        panic!("not undoable: {outcome:?}");
    };
    let link = dst.join("a.txt");
    let meta = fs::symlink_metadata(&link).unwrap_or_else(|e| panic!("{e}"));
    assert!(meta.file_type().is_symlink(), "a symlink was pasted");
    assert_eq!(fs::read_link(&link).ok(), Some(src.join("a.txt")));
    assert_eq!(fs::read_to_string(&link).ok().as_deref(), Some("A"));
    assert!(fs::symlink_metadata(dst.join("sub")).is_ok_and(|m| m.file_type().is_symlink()));
    assert!(src.join("a.txt").is_file(), "the source stays");

    // A second paste takes a numbered name.
    h.run("core.paste_link", h.ctx(&dst, &[]));
    assert!(fs::symlink_metadata(dst.join("a (2).txt")).is_ok());

    command.undo(&h.jobs).unwrap_or_else(|e| panic!("{e}"));
    h.settle();
    assert!(
        fs::symlink_metadata(&link).is_err(),
        "undo removed the link"
    );
    assert!(fs::symlink_metadata(dst.join("sub")).is_err());
    assert!(src.join("a.txt").is_file(), "undo leaves the source");
    command.redo(&h.jobs).unwrap_or_else(|e| panic!("{e}"));
    h.settle();
    assert!(fs::symlink_metadata(&link).is_ok());

    // Create link… into a chosen folder.
    let elsewhere = h.dir.path().join("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap_or_else(|e| panic!("{e}"));
    h.ui.answer_form(vec![(
        "folder",
        ext::Value::Text(elsewhere.display().to_string()),
    )]);
    let outcome = h.run("core.create_link", h.ctx(&src, &[&src.join("a.txt")]));
    assert!(matches!(outcome, ActionOutcome::Undoable(_)));
    assert_eq!(
        fs::read_link(elsewhere.join("a.txt")).ok(),
        Some(src.join("a.txt"))
    );
}

/// Two items of one name, from two folders, each get a link.
#[test]
fn paste_as_link_gives_items_of_one_name_a_number() {
    let h = harness();
    let dst = h.dir.path().join("dst");
    mkdir(&dst);
    let items = ["1", "2"].map(|dir| h.dir.path().join(dir).join("x.txt"));
    for item in &items {
        mkdir(item.parent().unwrap_or(item));
        write(item, "x");
    }
    h.run("core.copy", h.ctx(h.dir.path(), &[&items[0], &items[1]]));
    h.run("core.paste_link", h.ctx(&dst, &[]));
    let links = ["x.txt", "x (2).txt"].map(|name| fs::read_link(dst.join(name)).ok());
    assert_eq!(links, items.map(Some));
}

/// The undo of links removes the links it made and nothing else: what has
/// the place of one by then stays, with what is in it, and so does what was
/// there all along where no link could be made.
#[test]
fn undo_of_links_removes_nothing_but_the_links() {
    let h = harness();
    let (src, dst) = (h.dir.path().join("src"), h.dir.path().join("dst"));
    mkdir(&src);
    mkdir(&dst);
    for name in ["a", "b"] {
        write(&src.join(name), name);
    }
    h.run("core.copy", h.ctx(&src, &[&src.join("a"), &src.join("b")]));
    let outcome = h.run("core.paste_link", h.ctx(&dst, &[]));
    let ActionOutcome::Undoable(command) = outcome else {
        panic!("not undoable: {outcome:?}");
    };
    fs::remove_file(dst.join("a")).unwrap_or_else(|e| panic!("{e}"));
    mkdir(&dst.join("a"));
    write(&dst.join("a/work"), "work");
    let result = last_result(&h, |jobs| command.undo(jobs));
    assert_eq!(read(&dst.join("a/work")).as_deref(), Some("work"));
    assert!(fs::symlink_metadata(dst.join("b")).is_err(), "b was a link");
    assert!(
        matches!(&result, Some(Err(error)) if super::place::is_refusal(error)),
        "{result:?}"
    );

    // Done again it stops at what is in the way, and that is not its own.
    let result = last_result(&h, |jobs| command.redo(jobs));
    assert!(matches!(result, Some(Err(_))), "{result:?}");
    let result = last_result(&h, |jobs| command.undo(jobs));
    assert!(matches!(result, Some(Ok(())) | None), "{result:?}");
    assert_eq!(read(&dst.join("a/work")).as_deref(), Some("work"));
}

#[test]
fn select_by_pattern_matches_globs_and_regular_expressions() {
    let h = harness();
    let dir = h.dir.path().join("docs");
    fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
    for name in ["report.pdf", "notes.TXT", "draft.txt", "Image.png"] {
        write(&dir.join(name), "x");
    }
    let all: Vec<_> = ["report.pdf", "notes.TXT", "draft.txt", "Image.png"]
        .iter()
        .map(|n| dir.join(n))
        .collect();
    let refs: Vec<&Path> = all.iter().map(PathBuf::as_path).collect();
    let entries = h.entries(&refs);
    let names = |selector: &ext::Selector| -> Vec<String> {
        entries
            .iter()
            .filter(|e| (selector.matches)(e))
            .map(|e| e.name.clone())
            .collect()
    };

    h.ui.answer_form(vec![("pattern", ext::Value::Text("*.txt".into()))]);
    let outcome = h.run("core.select_pattern", h.ctx(&dir, &[]));
    let ActionOutcome::Select(selector) = outcome else {
        panic!("not a selection: {outcome:?}");
    };
    assert!(selector.replace);
    assert_eq!(names(&selector), ["notes.TXT", "draft.txt"]);

    h.ui.answer_form(vec![
        ("pattern", ext::Value::Text("^[a-z]+\\.(pdf|png)$".into())),
        ("kind", ext::Value::Choice(1)),
        ("mode", ext::Value::Choice(1)),
    ]);
    let outcome = h.run("core.select_pattern", h.ctx(&dir, &[]));
    let ActionOutcome::Select(selector) = outcome else {
        panic!("not a selection: {outcome:?}");
    };
    assert!(!selector.replace);
    assert_eq!(names(&selector), ["report.pdf"]);

    // A pattern that does not parse is reported, not applied.
    h.ui.answer_form(vec![
        ("pattern", ext::Value::Text("(".into())),
        ("kind", ext::Value::Choice(1)),
    ]);
    let action = h.action("core.select_pattern");
    assert!(action.run(h.ctx(&dir, &[]), &h.jobs, &h.ui).is_err());
    // An empty pattern does nothing.
    h.ui.answer_form(vec![("pattern", ext::Value::Text("  ".into()))]);
    assert!(matches!(
        h.run("core.select_pattern", h.ctx(&dir, &[])),
        ActionOutcome::Done
    ));
}

/// A context at a location of the store, with these entries selected.
fn store_ctx(path: &str, selection: Vec<Entry>) -> ActionCtx {
    ActionCtx {
        pane: PaneId(1),
        location: Location::new(native::ID, path),
        selection,
        invoked_from: Invocation::ContextMenu,
        other: None,
    }
}

/// Issue 149, *Capabilities decide what is offered*: New folder and New
/// file follow `CREATE_DIR` and `CREATE_FILE` at the location, not
/// `WRITE`. At an account's root a folder can be made and a file cannot,
/// and New file says why instead of running and failing.
#[test]
fn new_file_is_disabled_with_the_providers_reason_where_only_a_folder_can_be_made() {
    let h = harness();
    let store = native::Native::new(true, &[("/photos/a.jpg", &b"x"[..])]);
    h.mounts.mount(Arc::clone(&store) as Arc<dyn ext::Provider>);
    let new_folder = h.action("core.new_folder");
    let new_file = h.action("core.new_file");

    assert_eq!(
        new_folder.availability(&store_ctx("/", Vec::new())),
        Availability::Enabled
    );
    assert_eq!(
        new_file.availability(&store_ctx("/", Vec::new())),
        Availability::Disabled("Files live inside a container".to_owned())
    );
    for inside in ["/photos", "/photos/2026/may"] {
        assert_eq!(
            new_folder.availability(&store_ctx(inside, Vec::new())),
            Availability::Enabled,
            "{inside}"
        );
        assert_eq!(
            new_file.availability(&store_ctx(inside, Vec::new())),
            Availability::Enabled,
            "{inside}"
        );
    }
    // The local file system takes both; a read-only view offers neither
    // and hides them, as before.
    let dir = h.dir.path().to_path_buf();
    assert_eq!(
        new_file.availability(&h.ctx(&dir, &[])),
        Availability::Enabled
    );
    let trash = ActionCtx {
        location: vfs_rick::trash_location(),
        ..store_ctx("/", Vec::new())
    };
    assert_eq!(new_folder.availability(&trash), Availability::Hidden);
    assert_eq!(new_file.availability(&trash), Availability::Hidden);
}

/// Issue 149: a new folder's name is checked against the provider's own
/// rules before any request goes out. *New folder* at an account's root
/// with a name no container can have asks the provider for nothing and
/// says which rule it breaks.
#[test]
fn a_folder_name_the_provider_refuses_sends_no_request() {
    let h = harness();
    let store = native::Native::new(true, &[("/photos/a.jpg", &b"x"[..])]);
    h.mounts.mount(Arc::clone(&store) as Arc<dyn ext::Provider>);
    let answer = |name: &str| {
        *h.ui.prompt.lock().unwrap_or_else(PoisonError::into_inner) = Some(name.to_owned());
    };
    let made = || {
        store
            .made
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    };

    answer("New folder");
    let outcome = h.run("core.new_folder", store_ctx("/", Vec::new()));
    assert!(matches!(outcome, ActionOutcome::Done), "{outcome:?}");
    assert_eq!(made(), Vec::<String>::new(), "nothing was asked for");
    let notices =
        h.ui.notices
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
    assert_eq!(
        notices,
        [(
            Level::Warning,
            "A container name has lowercase letters only".to_owned()
        )]
    );

    // A name the rules take is created, and the default name is fine
    // inside a container, at any depth.
    answer("archive");
    let outcome = h.run("core.new_folder", store_ctx("/", Vec::new()));
    assert!(matches!(outcome, ActionOutcome::Undoable(_)), "{outcome:?}");
    answer("New folder");
    h.run("core.new_folder", store_ctx("/photos/2026", Vec::new()));
    assert_eq!(made(), ["/archive", "/photos/2026/New folder"]);
}

/// Issue 149, *Remote files*: Enter on a remote file — the Open action —
/// hands nothing to the system. It starts a job that leaves the file in
/// the Downloads folder, and a folder in the selection is not brought
/// along.
#[test]
fn opening_a_remote_file_downloads_it_and_opens_nothing() {
    let h = harness();
    let downloads = h.fake.home_dir().join("Downloads");
    fs::create_dir_all(&downloads).unwrap_or_else(|e| panic!("{e}"));
    let store = native::Native::new(
        true,
        &[
            ("/photos/a.jpg", &b"jpeg"[..]),
            ("/photos/raw/b.dng", &b"dng"[..]),
        ],
    );
    h.mounts.mount(Arc::clone(&store) as Arc<dyn ext::Provider>);

    let selection = vec![
        native::Native::entry("/photos/a.jpg", Some(4)),
        native::Native::entry("/photos/raw", None),
    ];
    let outcome = h.run("core.open_default", store_ctx("/photos", selection));
    assert!(matches!(outcome, ActionOutcome::Started(_)), "{outcome:?}");
    assert_eq!(
        fs::read(downloads.join("a.jpg")).unwrap_or_else(|e| panic!("{e}")),
        b"jpeg"
    );
    assert!(!downloads.join("raw").exists(), "Open brings files only");
    assert_eq!(h.fake.opened(), Vec::<PathBuf>::new(), "nothing is opened");

    // Without a Downloads folder the home takes it.
    fs::remove_dir_all(&downloads).unwrap_or_else(|e| panic!("{e}"));
    let selection = vec![native::Native::entry("/photos/a.jpg", Some(4))];
    h.run("core.open_default", store_ctx("/photos", selection));
    assert!(h.fake.home_dir().join("a.jpg").is_file());
}

/// Issue 149, *Download…*: the action is in the menu on remote locations
/// only, asks for the target folder first, Downloads being the
/// suggestion, and brings the whole selection down, folders with
/// everything beneath them.
#[test]
fn download_asks_for_the_folder_and_brings_files_and_folders_down() {
    let h = harness();
    let downloads = h.fake.home_dir().join("Downloads");
    fs::create_dir_all(&downloads).unwrap_or_else(|e| panic!("{e}"));
    let store = native::Native::new(
        true,
        &[
            ("/photos/a.jpg", &b"jpeg"[..]),
            ("/photos/b.jpg", &b"jpeg2"[..]),
            ("/photos/raw/c.dng", &b"dng"[..]),
        ],
    );
    h.mounts.mount(Arc::clone(&store) as Arc<dyn ext::Provider>);
    let download = h.action("core.download");
    let selection = || {
        vec![
            native::Native::entry("/photos/a.jpg", Some(4)),
            native::Native::entry("/photos/b.jpg", Some(5)),
            native::Native::entry("/photos/raw", None),
        ]
    };

    // Not on a local folder; on a remote one, with something selected.
    let dir = h.dir.path().to_path_buf();
    assert_eq!(
        download.availability(&h.ctx(&dir, &[])),
        Availability::Hidden
    );
    assert!(matches!(
        download.availability(&store_ctx("/photos", Vec::new())),
        Availability::Disabled(_)
    ));

    // Dismissing the question downloads nothing.
    let outcome = h.run("core.download", store_ctx("/photos", selection()));
    assert!(matches!(outcome, ActionOutcome::Done), "{outcome:?}");
    assert_eq!(fs::read_dir(&downloads).map(Iterator::count).ok(), Some(0));

    let target = h.dir.path().join("taken down");
    fs::create_dir_all(&target).unwrap_or_else(|e| panic!("{e}"));
    *h.ui.prompt.lock().unwrap_or_else(PoisonError::into_inner) =
        Some(target.to_string_lossy().into_owned());
    let outcome = h.run("core.download", store_ctx("/photos", selection()));
    assert!(matches!(outcome, ActionOutcome::Started(_)), "{outcome:?}");
    let read = |name: &str| fs::read(target.join(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
    assert_eq!(read("a.jpg"), b"jpeg");
    assert_eq!(read("b.jpg"), b"jpeg2");
    assert_eq!(read("raw/c.dng"), b"dng");
    assert_eq!(h.fake.opened(), Vec::<PathBuf>::new(), "nothing is opened");
    // The store keeps what was downloaded: it is a copy.
    assert_eq!(
        store.paths(),
        ["/photos/a.jpg", "/photos/b.jpg", "/photos/raw/c.dng"]
    );
}

/// A folder selected together with something in it, as in the tree view,
/// brings that along once, with the folder.
#[test]
fn a_download_brings_what_lies_in_a_selected_folder_once() {
    let h = harness();
    let store = native::Native::new(true, &[("/photos/raw/c.dng", &b"dng"[..])]);
    h.mounts.mount(Arc::clone(&store) as Arc<dyn ext::Provider>);
    let target = h.dir.path().join("taken down");
    fs::create_dir_all(&target).unwrap_or_else(|e| panic!("{e}"));
    *h.ui.prompt.lock().unwrap_or_else(PoisonError::into_inner) =
        Some(target.to_string_lossy().into_owned());
    let selection = vec![
        native::Native::entry("/photos/raw", None),
        native::Native::entry("/photos/raw/c.dng", Some(3)),
    ];
    let outcome = h.run("core.download", store_ctx("/photos", selection));
    assert!(matches!(outcome, ActionOutcome::Started(_)), "{outcome:?}");
    assert_eq!(
        fs::read(target.join("raw/c.dng")).ok().as_deref(),
        Some(&b"dng"[..])
    );
    assert!(!target.join("c.dng").exists(), "it came with its folder");
}

/// Issue 149: the editor's command is split at spaces outside double
/// quotes, and the quotes are dropped.
#[test]
fn an_editor_command_is_split_at_spaces_outside_double_quotes() {
    let split = crate::split_command;
    assert_eq!(split("code"), ["code"]);
    assert_eq!(split("  code   --wait  "), ["code", "--wait"]);
    assert_eq!(
        split(r#""C:\Program Files\Editor\edit.exe" --wait"#),
        [r"C:\Program Files\Editor\edit.exe", "--wait"]
    );
    assert_eq!(
        split(r#"code --user-data-dir="/tmp/my code" -n"#),
        ["code", "--user-data-dir=/tmp/my code", "-n"]
    );
    // An empty argument stays one; nothing at all is no command.
    assert_eq!(split(r#"edit "" x"#), ["edit", "", "x"]);
    assert_eq!(split(""), [] as [&str; 0]);
    assert_eq!(split("   "), [] as [&str; 0]);
}

/// `path`'s text, `None` when it is not there.
fn read(path: &Path) -> Option<String> {
    fs::read_to_string(path).ok()
}

fn mkdir(path: &Path) {
    fs::create_dir_all(path).unwrap_or_else(|e| panic!("{e}"));
}

/// Pastes into `location` and waits for the job.
fn paste(h: &Harness, location: &Path) -> ActionOutcome {
    h.run("core.paste", h.ctx(location, &[]))
}

/// Cuts `items` of `src`, pastes them into `dst`, answers one conflict per
/// answer, and returns the undo step.
fn cut_and_paste(
    h: &Harness,
    src: &Path,
    items: &[&Path],
    dst: &Path,
    answers: Vec<types::ConflictAnswer>,
) -> Box<dyn ext::UndoCommand> {
    h.run("core.cut", h.ctx(src, items));
    let outcome = h
        .action("core.paste")
        .run(h.ctx(dst, &[]), &h.jobs, &h.ui)
        .unwrap_or_else(|e| panic!("{e}"));
    for answer in answers {
        answer_conflict(h, answer);
    }
    h.settle();
    let ActionOutcome::Undoable(command) = outcome else {
        panic!("{outcome:?}");
    };
    command
}

/// Runs `undo`, or `redo`, and returns how the job ended; `None` when the
/// step had nothing to do.
fn last_result(
    h: &Harness,
    step: impl Fn(&JobRunner) -> Result<(), types::Error>,
) -> Option<Result<(), types::Error>> {
    let (jobs, mut events) = JobRunner::with_events();
    if step(&jobs).is_err() {
        return None;
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    while !jobs.running().is_empty() {
        assert!(Instant::now() < deadline, "the job still runs");
        assert!(h.conflicts.take_new().is_empty(), "the job asks");
        std::thread::sleep(Duration::from_millis(5));
    }
    let mut last = None;
    while let Ok(event) = events.try_recv() {
        if let runtime::JobEvent::Finished { result, .. } = event {
            last = Some(result);
        }
    }
    last
}

fn once(resolution: types::Resolution) -> types::ConflictAnswer {
    types::ConflictAnswer::once(resolution)
}

/// Copy and Paste in the folder the items are in: each arrives as
/// Duplicate would name it, and nothing is asked.
#[test]
fn a_copy_pasted_where_it_came_from_is_a_duplicate() {
    let h = harness();
    let dir = h.dir.path().join("d");
    mkdir(&dir.join("sub"));
    write(&dir.join("a.txt"), "precious");
    write(&dir.join("sub/b.txt"), "inner");
    h.run(
        "core.copy",
        h.ctx(&dir, &[&dir.join("a.txt"), &dir.join("sub")]),
    );
    paste(&h, &dir);
    paste(&h, &dir);
    assert!(h.conflicts.take_new().is_empty(), "nothing is asked");
    for (path, text) in [
        ("a.txt", "precious"),
        ("a (copy).txt", "precious"),
        ("a (copy 2).txt", "precious"),
        ("sub/b.txt", "inner"),
        ("sub (copy)/b.txt", "inner"),
        ("sub (copy 2)/b.txt", "inner"),
    ] {
        assert_eq!(read(&dir.join(path)).as_deref(), Some(text), "{path}");
    }
}

/// Cut and Paste in the folder the items are in does nothing, and the
/// clipboard still holds the cut for the folder the user meant.
#[test]
fn a_cut_pasted_where_it_came_from_does_nothing_and_stays_cut() {
    let h = harness();
    let (dir, other) = (h.dir.path().join("d"), h.dir.path().join("other"));
    mkdir(&dir.join("sub"));
    mkdir(&other);
    write(&dir.join("a.txt"), "precious");
    write(&dir.join("sub/b.txt"), "inner");
    h.run(
        "core.cut",
        h.ctx(&dir, &[&dir.join("a.txt"), &dir.join("sub")]),
    );
    let outcome = paste(&h, &dir);
    assert!(matches!(outcome, ActionOutcome::Done), "{outcome:?}");
    assert_eq!(read(&dir.join("a.txt")).as_deref(), Some("precious"));
    assert_eq!(read(&dir.join("sub/b.txt")).as_deref(), Some("inner"));
    assert_eq!(
        (h.core_clipboard)().map(|c| (c.mode, c.items.len())),
        Some((ClipMode::Cut, 2))
    );
    paste(&h, &other);
    assert_eq!(read(&other.join("a.txt")).as_deref(), Some("precious"));
    assert_eq!(read(&other.join("sub/b.txt")).as_deref(), Some("inner"));
    assert!((h.core_clipboard)().is_none());
}

/// The folder is told by what it is, not by its path: reached through a
/// link to it, it is the same folder, for a paste and for a drop.
#[test]
fn a_folder_reached_through_a_link_is_the_same_folder() {
    let h = harness();
    let (dir, link) = (h.dir.path().join("d"), h.dir.path().join("link"));
    mkdir(&dir);
    write(&dir.join("a.txt"), "precious");
    if platform::fs::symlink(&dir, &link).is_err() {
        return; // Windows without developer mode has no links.
    }
    h.run("core.cut", h.ctx(&dir, &[&dir.join("a.txt")]));
    let outcome = paste(&h, &link);
    assert!(matches!(outcome, ActionOutcome::Done), "{outcome:?}");
    h.run("core.copy", h.ctx(&dir, &[&dir.join("a.txt")]));
    paste(&h, &link);
    let dropped = vec![tests_local(&dir.join("a.txt"))];
    let brought = super::to_bring(&h.mounts, dropped, &tests_local(&link));
    assert_eq!(brought, [], "a drop brings nothing");
    h.settle();
    assert!(h.conflicts.take_new().is_empty(), "nothing is asked");
    assert_eq!(read(&dir.join("a.txt")).as_deref(), Some("precious"));
    assert_eq!(read(&dir.join("a (copy).txt")).as_deref(), Some("precious"));
    assert_eq!(fs::read_dir(&dir).map(Iterator::count).ok(), Some(2));
}

/// Where the items are is found out with the reading of the clipboard,
/// which happens off the application's thread, and not again by the paste,
/// which runs on it: one look at a file on a share that does not answer
/// would hold the window up. Here the link that shows the folder to lie in
/// the item is gone by the time the paste runs.
#[test]
fn a_paste_looks_at_no_file_system_once_the_clipboard_is_read() {
    let h = harness();
    let (dir, link) = (h.dir.path().join("d"), h.dir.path().join("link"));
    mkdir(&dir.join("sub"));
    if platform::fs::symlink(&dir.join("sub"), &link).is_err() {
        return; // Windows without developer mode has no links.
    }
    h.run("core.copy", h.ctx(h.dir.path(), &[&dir]));
    let reader = h.reader.clone();
    let found = reader
        .read(ActionId("core.paste"), &tests_local(&link))
        .unwrap_or_else(|e| panic!("{e}"))
        .unwrap_or_else(|| panic!("nothing on the clipboard"));
    platform::fs::remove_file_or_link(&link).unwrap_or_else(|e| panic!("{e}"));
    reader.hand_over(found);
    let pasted = h
        .action("core.paste")
        .run(h.ctx(&link, &[]), &h.jobs, &h.ui);
    assert!(
        matches!(&pasted, Err(error) if super::place::is_refusal(error)),
        "a folder is not pasted into itself: {pasted:?}"
    );
}

/// Two names of one file, in two folders: *Replace* cannot replace the
/// file with itself, so it is refused and both names keep the content.
#[test]
fn replacing_a_file_with_another_name_of_itself_is_refused() {
    for id in ["core.copy", "core.cut"] {
        let h = harness();
        let (src, dst) = (h.dir.path().join("src"), h.dir.path().join("dst"));
        mkdir(&src);
        mkdir(&dst);
        write(&src.join("a.txt"), "precious");
        fs::hard_link(src.join("a.txt"), dst.join("a.txt")).unwrap_or_else(|e| panic!("{e}"));
        h.run(id, h.ctx(&src, &[&src.join("a.txt")]));
        h.action("core.paste")
            .run(h.ctx(&dst, &[]), &h.jobs, &h.ui)
            .unwrap_or_else(|e| panic!("{e}"));
        answer_conflict(&h, once(types::Resolution::Overwrite));
        h.settle();
        assert_eq!(
            read(&src.join("a.txt")).as_deref(),
            Some("precious"),
            "{id}"
        );
        assert_eq!(
            read(&dst.join("a.txt")).as_deref(),
            Some("precious"),
            "{id}"
        );
    }
}

/// `foo/foo`, a file, moved up over the folder `foo` that holds it:
/// *Replace* would remove the folder, and the file with it.
#[test]
fn a_file_does_not_replace_the_folder_that_holds_it() {
    for id in ["core.copy", "core.cut"] {
        let h = harness();
        let dir = h.dir.path().join("d");
        mkdir(&dir.join("foo"));
        write(&dir.join("foo/foo"), "precious");
        h.run(id, h.ctx(&dir.join("foo"), &[&dir.join("foo/foo")]));
        h.action("core.paste")
            .run(h.ctx(&dir, &[]), &h.jobs, &h.ui)
            .unwrap_or_else(|e| panic!("{e}"));
        answer_conflict(&h, once(types::Resolution::Overwrite));
        h.settle();
        assert_eq!(
            read(&dir.join("foo/foo")).as_deref(),
            Some("precious"),
            "{id}"
        );
    }
}

/// A folder pasted into itself, or below itself, is refused with a
/// sentence, and the clipboard keeps it.
#[test]
fn a_folder_is_not_pasted_into_itself() {
    for id in ["core.copy", "core.cut"] {
        let h = harness();
        let dir = h.dir.path().join("d");
        mkdir(&dir.join("sub"));
        write(&dir.join("a.txt"), "precious");
        h.run(id, h.ctx(h.dir.path(), &[&dir]));
        for location in [dir.clone(), dir.join("sub")] {
            let refused = h
                .action("core.paste")
                .run(h.ctx(&location, &[]), &h.jobs, &h.ui);
            h.settle();
            assert!(refused.is_err(), "{id}: {refused:?}");
            assert!((h.core_clipboard)().is_some(), "{id}");
        }
        assert_eq!(read(&dir.join("a.txt")).as_deref(), Some("precious"));
        assert_eq!(
            fs::read_dir(&dir).map(Iterator::count).ok(),
            Some(2),
            "{id}"
        );
        assert_eq!(
            fs::read_dir(dir.join("sub")).map(Iterator::count).ok(),
            Some(0)
        );
    }
}

/// Undo of New folder and New file takes away what was created, and only
/// that: once something is in it, it stays, and the job says why.
#[test]
fn undo_of_new_removes_nothing_that_has_content() {
    let h = harness();
    let dir = h.dir.path().join("d");
    mkdir(&dir);
    *h.ui.prompt.lock().unwrap_or_else(PoisonError::into_inner) = Some("Project".into());
    let ActionOutcome::Undoable(folder) = h.run("core.new_folder", h.ctx(&dir, &[])) else {
        panic!("new folder")
    };
    *h.ui.prompt.lock().unwrap_or_else(PoisonError::into_inner) = Some("notes.txt".into());
    let ActionOutcome::Undoable(file) = h.run("core.new_file", h.ctx(&dir, &[])) else {
        panic!("new file")
    };
    mkdir(&dir.join("Project/sub"));
    write(&dir.join("Project/.hidden"), "thesis");
    write(&dir.join("notes.txt"), "an hour of work");

    for command in [&folder, &file] {
        let result = last_result(&h, |jobs| command.undo(jobs));
        assert!(matches!(result, Some(Err(_))), "{result:?}");
    }
    assert!(dir.join("Project/sub").is_dir());
    assert_eq!(
        read(&dir.join("Project/.hidden")).as_deref(),
        Some("thesis")
    );
    assert_eq!(
        read(&dir.join("notes.txt")).as_deref(),
        Some("an hour of work")
    );
}

/// A New folder that failed, because the name was taken, made nothing: its
/// undo does not take away the folder that was there.
#[test]
fn undo_of_a_new_folder_that_failed_leaves_the_one_that_was_there() {
    let h = harness();
    let dir = h.dir.path().join("d");
    mkdir(&dir.join("theirs"));
    *h.ui.prompt.lock().unwrap_or_else(PoisonError::into_inner) = Some("theirs".into());
    let ActionOutcome::Undoable(command) = h.run("core.new_folder", h.ctx(&dir, &[])) else {
        panic!("new folder")
    };
    let _ = last_result(&h, |jobs| command.undo(jobs));
    assert!(dir.join("theirs").is_dir());
}

/// A rename lands on a free name or not at all, and so does its undo.
#[test]
fn a_rename_and_its_undo_never_replace_another_entry() {
    let h = harness();
    let dir = h.dir.path().join("d");
    mkdir(&dir);
    write(&dir.join("a.txt"), "A");
    write(&dir.join("taken.txt"), "theirs");

    *h.ui.prompt.lock().unwrap_or_else(PoisonError::into_inner) = Some("taken.txt".into());
    let ActionOutcome::Undoable(refused) = h.run("core.rename", h.ctx(&dir, &[&dir.join("a.txt")]))
    else {
        panic!("rename")
    };
    assert_eq!(read(&dir.join("a.txt")).as_deref(), Some("A"));
    assert_eq!(read(&dir.join("taken.txt")).as_deref(), Some("theirs"));
    // It renamed nothing, so its undo has nothing to put back: `taken.txt`
    // stays under its name once `a.txt` is out of the way.
    fs::remove_file(dir.join("a.txt")).unwrap_or_else(|e| panic!("{e}"));
    let _ = last_result(&h, |jobs| refused.undo(jobs));
    assert_eq!(read(&dir.join("taken.txt")).as_deref(), Some("theirs"));

    write(&dir.join("a.txt"), "A");
    *h.ui.prompt.lock().unwrap_or_else(PoisonError::into_inner) = Some("b.txt".into());
    let ActionOutcome::Undoable(command) = h.run("core.rename", h.ctx(&dir, &[&dir.join("a.txt")]))
    else {
        panic!("rename")
    };
    write(&dir.join("a.txt"), "a newer a.txt");
    let result = last_result(&h, |jobs| command.undo(jobs));
    assert!(matches!(result, Some(Err(_))), "{result:?}");
    assert_eq!(read(&dir.join("a.txt")).as_deref(), Some("a newer a.txt"));
    assert_eq!(read(&dir.join("b.txt")).as_deref(), Some("A"));
}

/// *Keep both*, then undo and redo: the file that was moved goes back, the
/// one that was there never stirs.
#[test]
fn undo_after_keep_both_moves_the_file_that_was_moved() {
    let h = harness();
    let (src, dst) = (h.dir.path().join("src"), h.dir.path().join("dst"));
    mkdir(&src);
    mkdir(&dst);
    write(&src.join("a.txt"), "mine");
    write(&dst.join("a.txt"), "theirs");
    let command = cut_and_paste(
        &h,
        &src,
        &[&src.join("a.txt")],
        &dst,
        vec![once(types::Resolution::Rename("a (2).txt".into()))],
    );
    assert_eq!(read(&dst.join("a (2).txt")).as_deref(), Some("mine"));

    let result = last_result(&h, |jobs| command.undo(jobs));
    assert!(matches!(result, Some(Ok(()))), "{result:?}");
    assert_eq!(read(&src.join("a.txt")).as_deref(), Some("mine"));
    assert_eq!(read(&dst.join("a.txt")).as_deref(), Some("theirs"));
    assert!(!dst.join("a (2).txt").exists());

    let result = last_result(&h, |jobs| command.redo(jobs));
    assert!(matches!(result, Some(Ok(()))), "{result:?}");
    assert_eq!(read(&dst.join("a (2).txt")).as_deref(), Some("mine"));
    assert_eq!(read(&dst.join("a.txt")).as_deref(), Some("theirs"));
}

/// *Skip* moved nothing: there is nothing to undo, and nothing is asked.
#[test]
fn a_move_that_brought_nothing_has_nothing_to_undo() {
    let h = harness();
    let (src, dst) = (h.dir.path().join("src"), h.dir.path().join("dst"));
    mkdir(&src);
    mkdir(&dst);
    write(&src.join("a.txt"), "mine");
    write(&dst.join("a.txt"), "theirs");
    for answer in [types::Resolution::Skip, types::Resolution::Cancel] {
        let command = cut_and_paste(&h, &src, &[&src.join("a.txt")], &dst, vec![once(answer)]);
        let result = last_result(&h, |jobs| command.undo(jobs));
        assert!(result.is_none(), "{result:?}");
        assert_eq!(read(&src.join("a.txt")).as_deref(), Some("mine"));
        assert_eq!(read(&dst.join("a.txt")).as_deref(), Some("theirs"));
    }
}

/// Cancelled at the second item: the undo brings back the first, and
/// leaves the pair that was never moved alone.
#[test]
fn undo_of_a_cancelled_move_reverses_the_finished_part() {
    let h = harness();
    let (src, dst) = (h.dir.path().join("src"), h.dir.path().join("dst"));
    mkdir(&src);
    mkdir(&dst);
    write(&src.join("a.txt"), "a");
    write(&src.join("b.txt"), "b");
    write(&src.join("c.txt"), "c");
    write(&dst.join("b.txt"), "theirs");
    let command = cut_and_paste(
        &h,
        &src,
        &[&src.join("a.txt"), &src.join("b.txt"), &src.join("c.txt")],
        &dst,
        vec![once(types::Resolution::Cancel)],
    );
    assert_eq!(read(&dst.join("a.txt")).as_deref(), Some("a"));
    let result = last_result(&h, |jobs| command.undo(jobs));
    assert!(matches!(result, Some(Ok(()))), "{result:?}");
    for (name, text) in [("a.txt", "a"), ("b.txt", "b"), ("c.txt", "c")] {
        assert_eq!(read(&src.join(name)).as_deref(), Some(text));
    }
    assert_eq!(read(&dst.join("b.txt")).as_deref(), Some("theirs"));
    assert_eq!(fs::read_dir(&dst).map(Iterator::count).ok(), Some(1));
}

/// A merge is undone file by file: what it brought goes back, what was in
/// the folder before, or came since, stays. The redo merges again.
#[test]
fn undo_of_a_merge_takes_back_what_the_merge_brought() {
    let h = harness();
    let (src, dst) = (h.dir.path().join("src"), h.dir.path().join("dst"));
    mkdir(&src.join("p/both"));
    mkdir(&src.join("p/new"));
    mkdir(&dst.join("p/both"));
    write(&src.join("p/mine.txt"), "mine");
    write(&src.join("p/same.txt"), "my version");
    write(&src.join("p/both/deep.txt"), "deep");
    write(&src.join("p/new/n.txt"), "n");
    write(&dst.join("p/theirs.txt"), "theirs");
    write(&dst.join("p/same.txt"), "their version");
    write(&dst.join("p/both/resident.txt"), "resident");
    let command = cut_and_paste(
        &h,
        &src,
        &[&src.join("p")],
        &dst,
        vec![once(types::Resolution::Overwrite)],
    );
    let merged = |context: &str| {
        assert!(!src.join("p").exists(), "{context}");
        for (path, text) in [
            ("p/mine.txt", "mine"),
            ("p/same.txt", "my version"),
            ("p/both/deep.txt", "deep"),
            ("p/both/resident.txt", "resident"),
            ("p/new/n.txt", "n"),
            ("p/theirs.txt", "theirs"),
        ] {
            assert_eq!(
                read(&dst.join(path)).as_deref(),
                Some(text),
                "{context}: {path}"
            );
        }
    };
    merged("the merge");
    write(&dst.join("p/later.txt"), "later");

    let result = last_result(&h, |jobs| command.undo(jobs));
    assert!(matches!(result, Some(Ok(()))), "{result:?}");
    for (path, text) in [
        ("p/mine.txt", "mine"),
        ("p/same.txt", "my version"),
        ("p/both/deep.txt", "deep"),
        ("p/new/n.txt", "n"),
    ] {
        assert_eq!(read(&src.join(path)).as_deref(), Some(text), "{path}");
        assert!(!dst.join(path).exists(), "{path} left the target");
    }
    assert!(!src.join("p/theirs.txt").exists(), "not the merge's");
    assert!(!src.join("p/both/resident.txt").exists());
    assert_eq!(read(&dst.join("p/theirs.txt")).as_deref(), Some("theirs"));
    assert_eq!(read(&dst.join("p/later.txt")).as_deref(), Some("later"));
    assert_eq!(
        read(&dst.join("p/both/resident.txt")).as_deref(),
        Some("resident")
    );

    let result = last_result(&h, |jobs| command.redo(jobs));
    assert!(matches!(result, Some(Ok(()))), "{result:?}");
    merged("the redo");
}

/// The folder that a merge emptied and removed was closed to others: so is
/// the one that the undo makes.
#[cfg(unix)]
#[test]
fn undo_of_a_merge_keeps_a_private_folder_private() {
    let h = harness();
    let (src, dst) = (h.dir.path().join("src"), h.dir.path().join("dst"));
    mkdir(&src.join("p"));
    mkdir(&dst.join("p"));
    write(&src.join("p/mine"), "mine");
    platform::fs::set_unix_mode(&src.join("p"), 0o700).unwrap_or_else(|e| panic!("{e}"));
    let command = cut_and_paste(
        &h,
        &src,
        &[&src.join("p")],
        &dst,
        vec![once(types::Resolution::Overwrite)],
    );
    assert!(!src.join("p").exists());
    let result = last_result(&h, |jobs| command.undo(jobs));
    assert!(matches!(result, Some(Ok(()))), "{result:?}");
    assert_eq!(read(&src.join("p/mine")).as_deref(), Some("mine"));
    let mode = platform::fs::unix_mode(&src.join("p")).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(mode.map(|mode| mode & 0o777), Some(0o700));
}

/// An undo puts an item back only where its place is free, moves only the
/// item it moved, and says what it left; the others still go back.
#[test]
fn undo_of_a_move_replaces_nothing_and_moves_nothing_else() {
    let h = harness();
    let (src, dst) = (h.dir.path().join("src"), h.dir.path().join("dst"));
    mkdir(&src);
    mkdir(&dst);
    for name in ["a.txt", "b.txt", "c.txt", "d.txt"] {
        write(&src.join(name), name);
    }
    let items = ["a.txt", "b.txt", "c.txt", "d.txt"].map(|n| src.join(n));
    let items: Vec<&Path> = items.iter().map(PathBuf::as_path).collect();
    let command = cut_and_paste(&h, &src, &items, &dst, Vec::new());
    // a: its old place is taken. b: another file has its new place.
    // c: it is gone. d: edited where it is, still the same file.
    write(&src.join("a.txt"), "a newer a.txt");
    fs::remove_file(dst.join("b.txt")).unwrap_or_else(|e| panic!("{e}"));
    write(&dst.join("b.txt"), "somebody else's b");
    fs::remove_file(dst.join("c.txt")).unwrap_or_else(|e| panic!("{e}"));
    write(&dst.join("d.txt"), "d, edited");

    let result = last_result(&h, |jobs| command.undo(jobs));
    let Some(Err(error)) = result else {
        panic!("{result:?}");
    };
    // The sentence for the first item, and that there are two more.
    assert_eq!(ext::said(&error), "ops-undo-and-more");
    assert_eq!(read(&src.join("a.txt")).as_deref(), Some("a newer a.txt"));
    assert_eq!(read(&dst.join("a.txt")).as_deref(), Some("a.txt"));
    assert_eq!(
        read(&dst.join("b.txt")).as_deref(),
        Some("somebody else's b")
    );
    assert!(!src.join("b.txt").exists());
    assert!(!src.join("c.txt").exists());
    assert_eq!(read(&src.join("d.txt")).as_deref(), Some("d, edited"));
}

/// A merge that meets a file where the other folder has a folder stops
/// there, replaces neither, and is undone as far as it came.
#[test]
fn a_merge_that_stops_half_way_is_undone_as_far_as_it_came() {
    let h = harness();
    let (src, dst) = (h.dir.path().join("src"), h.dir.path().join("dst"));
    mkdir(&src.join("p/x"));
    mkdir(&dst.join("p"));
    write(&src.join("p/x/inner.txt"), "inner");
    write(&src.join("p/mine.txt"), "mine");
    write(&dst.join("p/x"), "their file");
    let command = cut_and_paste(
        &h,
        &src,
        &[&src.join("p")],
        &dst,
        vec![once(types::Resolution::Overwrite)],
    );
    assert_eq!(read(&dst.join("p/x")).as_deref(), Some("their file"));
    let _ = last_result(&h, |jobs| command.undo(jobs));
    assert_eq!(read(&src.join("p/x/inner.txt")).as_deref(), Some("inner"));
    assert_eq!(read(&src.join("p/mine.txt")).as_deref(), Some("mine"));
    assert_eq!(read(&dst.join("p/x")).as_deref(), Some("their file"));
    assert!(!dst.join("p/mine.txt").exists());
}

/// Runs a transfer of the store's files `names` into `to`, answering each
/// question in turn; the questions, how the job ended, and the undo.
fn bring_from_store(
    h: &Harness,
    names: &[&str],
    to: &Location,
    kind: TransferKind,
    answers: Vec<types::ConflictAnswer>,
) -> (
    Vec<types::Conflict>,
    Result<(), types::Error>,
    ActionOutcome,
) {
    let sources: Vec<Location> = names
        .iter()
        .map(|name| Location::new(native::ID, format!("/bucket/{name}").as_str()))
        .collect();
    let (jobs, mut events) = JobRunner::with_events();
    let outcome = super::transfer(
        &jobs,
        Arc::clone(&h.mounts),
        Arc::clone(&h.conflicts),
        Arc::clone(&h.scheduler),
        &sources,
        to,
        kind,
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let asked = answers.into_iter().map(|a| answer_conflict(h, a)).collect();
    (asked, finished(h, &mut events), outcome)
}

fn store_with(h: &Harness, files: &[(&str, &[u8])]) -> Arc<native::Native> {
    let store = native::Native::new(true, files);
    h.mounts.mount(store.clone());
    store
}

/// Moves `from`, a folder of this machine, into the store, answering each
/// question in turn; how the job ended, and the undo.
fn move_into_store(
    h: &Harness,
    from: &Path,
    answers: Vec<types::ConflictAnswer>,
) -> (
    Vec<types::Conflict>,
    Result<(), types::Error>,
    ActionOutcome,
) {
    let (jobs, mut events) = JobRunner::with_events();
    let outcome = super::transfer(
        &jobs,
        Arc::clone(&h.mounts),
        Arc::clone(&h.conflicts),
        Arc::clone(&h.scheduler),
        &[tests_local(from)],
        &Location::new(native::ID, "/bucket"),
        TransferKind::Move,
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let asked = answers.into_iter().map(|a| answer_conflict(h, a)).collect();
    (asked, finished(h, &mut events), outcome)
}

/// How the one job behind `events` ends, which asks nothing more.
fn finished(
    h: &Harness,
    events: &mut tokio::sync::mpsc::UnboundedReceiver<runtime::JobEvent>,
) -> Result<(), types::Error> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        assert!(Instant::now() < deadline, "the job still runs");
        assert!(h.conflicts.take_new().is_empty(), "the job asks again");
        match events.try_recv() {
            Ok(runtime::JobEvent::Finished { result, .. }) => return result,
            Ok(_) => {}
            Err(_) => std::thread::sleep(Duration::from_millis(5)),
        }
    }
}

/// What the job says at its end; the key of the sentence, since the tests
/// of this crate load no language.
fn sentence(result: &Result<(), types::Error>) -> String {
    result.as_ref().err().map(ext::said).unwrap_or_default()
}

/// One file of several cannot be read: the job names it with its path and
/// the reason, the others arrive whatever comes before or after it, and the
/// end of the job says what was left out. A move leaves it where it was.
#[test]
fn an_item_that_fails_is_asked_about_and_the_others_arrive() {
    for kind in [TransferKind::Copy, TransferKind::Move] {
        let h = harness();
        let files: &[(&str, &[u8])] = &[
            ("/bucket/a", b"aa"),
            ("/bucket/b", b"bb"),
            ("/bucket/c", b"cc"),
        ];
        let store = store_with(&h, files);
        store.refuse(&["/bucket/b"]);
        let to = tests_local(h.dir.path());
        let (asked, result, _) = bring_from_store(
            &h,
            &["a", "b", "c"],
            &to,
            kind,
            vec![types::FailedAnswer::Skip.into()],
        );
        assert_eq!(asked[0].source.path.to_string(), "/bucket/b");
        let failure = asked[0].failure.clone().unwrap_or_else(|| panic!("none"));
        let step = match kind {
            TransferKind::Copy => types::FailedStep::Copy,
            TransferKind::Move => types::FailedStep::Move,
        };
        assert_eq!(failure.step, step);
        assert_eq!(failure.reason, "ops-reason-permission");
        assert_eq!(sentence(&result), "ops-left-out");
        let left = match kind {
            TransferKind::Copy => vec!["/bucket/a", "/bucket/b", "/bucket/c"],
            TransferKind::Move => vec!["/bucket/b"],
        };
        assert_eq!(store.paths(), left);
        assert_eq!(read(&h.dir.path().join("a")).as_deref(), Some("aa"));
        assert_eq!(read(&h.dir.path().join("c")).as_deref(), Some("cc"));
        assert_eq!(
            fs::read_dir(h.dir.path()).map(Iterator::count).ok(),
            Some(2)
        );
    }
}

/// Skip all asks once; Cancel ends the job, and what has arrived stays.
#[test]
fn skip_all_asks_once_and_cancel_ends_the_job() {
    let h = harness();
    let files: &[(&str, &[u8])] = &[
        ("/bucket/a", b"aa"),
        ("/bucket/dir/b", b"bb"),
        ("/bucket/dir/c", b"cc"),
        ("/bucket/dir/d", b"dd"),
        ("/bucket/e", b"ee"),
        ("/bucket/f", b"ff"),
    ];
    let store = store_with(&h, files);
    store.refuse(&[
        "/bucket/dir/b",
        "/bucket/dir/c",
        "/bucket/dir/d",
        "/bucket/e",
    ]);
    let run = |into: &str, answer: types::FailedAnswer| {
        let dir = h.dir.path().join(into);
        mkdir(&dir);
        let (asked, result, _) = bring_from_store(
            &h,
            &["a", "dir", "e", "f"],
            &tests_local(&dir),
            TransferKind::Copy,
            vec![answer.into()],
        );
        assert_eq!(asked[0].source.path.to_string(), "/bucket/dir/b");
        (dir, result)
    };
    let (dir, result) = run("all", types::FailedAnswer::SkipAll);
    assert_eq!(sentence(&result), "ops-left-out");
    assert_eq!(read(&dir.join("f")).as_deref(), Some("ff"));

    let (dir, result) = run("cancel", types::FailedAnswer::Cancel);
    assert!(matches!(result, Err(types::Error::Cancelled)), "{result:?}");
    assert_eq!(read(&dir.join("a")).as_deref(), Some("aa"));
    assert!(!dir.join("f").exists());
}

/// Retry brings the item when the reason is gone, and nothing was left out.
#[test]
fn an_item_that_failed_can_be_tried_again() {
    let h = harness();
    let store = store_with(&h, &[("/bucket/a", b"aa")]);
    store.refuse(&["/bucket/a"]);
    let freed = Arc::clone(&store);
    let conflicts = Arc::clone(&h.conflicts);
    let deadline = Instant::now() + Duration::from_secs(10);
    let answers = std::thread::spawn(move || {
        for refused in [true, false] {
            let conflict = loop {
                if let Some(conflict) = conflicts.take_new().pop() {
                    break conflict;
                }
                assert!(Instant::now() < deadline, "nothing was asked");
                std::thread::sleep(Duration::from_millis(1));
            };
            if !refused {
                freed.refuse(&[]);
            }
            conflicts.answer(conflict.id, types::FailedAnswer::Retry.into());
        }
    });
    let action = h.action("core.paste");
    h.run(
        "core.copy",
        store_ctx("/bucket", vec![native::Native::entry("/bucket/a", Some(2))]),
    );
    action
        .run(h.ctx(h.dir.path(), &[]), &h.jobs, &h.ui)
        .unwrap_or_else(|e| panic!("{e}"));
    answers.join().unwrap_or_else(|_| panic!("no questions"));
    h.settle();
    assert_eq!(read(&h.dir.path().join("a")).as_deref(), Some("aa"));
}

/// What a copy or a move was to replace is there when it fails: a file, and
/// the file whose place a folder was to take, which used to go first.
#[test]
fn a_replacement_that_fails_leaves_what_was_there() {
    for kind in [TransferKind::Copy, TransferKind::Move] {
        for name in ["file", "folder"] {
            let h = harness();
            let files: &[(&str, &[u8])] =
                &[("/bucket/file", b"new file"), ("/bucket/folder/x", b"xx")];
            let store = store_with(&h, files);
            store.refuse(&["/bucket/file", "/bucket/folder/x"]);
            let old = h.dir.path().join(name);
            write(&old, "the old one");
            let (_, result, _) = bring_from_store(
                &h,
                &[name],
                &tests_local(h.dir.path()),
                kind,
                vec![
                    once(types::Resolution::Overwrite),
                    types::FailedAnswer::Cancel.into(),
                ],
            );
            assert!(matches!(result, Err(types::Error::Cancelled)), "{result:?}");
            // The job ends at once, and clears up behind itself.
            let deadline = Instant::now() + Duration::from_secs(5);
            while fs::read_dir(h.dir.path()).map(Iterator::count).ok() != Some(1) {
                assert!(Instant::now() < deadline, "something was left beside it");
                std::thread::sleep(Duration::from_millis(5));
            }
            assert_eq!(
                read(&old).as_deref(),
                Some("the old one"),
                "{kind:?} {name}"
            );
            assert_eq!(store.paths(), ["/bucket/file", "/bucket/folder/x"]);
        }
    }
}

/// The hidden copy of a folder that nobody may write to is cleared away like
/// any other when it does not get to its end.
#[cfg(unix)]
#[test]
fn a_half_copy_of_a_read_only_folder_is_cleared_away() {
    let h = harness();
    let (src, dst) = (h.dir.path().join("src"), h.dir.path().join("dst"));
    mkdir(&src.join("d/in"));
    mkdir(&dst);
    write(&src.join("d/in/x"), "x");
    write(&src.join("d/unread"), "secret");
    write(&dst.join("d"), "the old one");
    let mode = |name: &str, mode| {
        platform::fs::set_unix_mode(&src.join(name), mode).unwrap_or_else(|e| panic!("{e}"));
    };
    mode("d/unread", 0);
    let holds = fs::read(src.join("d/unread")).is_err();
    mode("d/in", 0o555);
    mode("d", 0o555);
    h.run("core.copy", h.ctx(&src, &[&src.join("d")]));
    let action = h.action("core.paste");
    action
        .run(h.ctx(&dst, &[]), &h.jobs, &h.ui)
        .unwrap_or_else(|e| panic!("{e}"));
    answer_conflict(&h, once(types::Resolution::Overwrite));
    if holds {
        answer_conflict(&h, types::FailedAnswer::Cancel.into());
    }
    // The job ends at once, and clears up behind itself.
    let there = || fs::read_dir(&dst).map(Iterator::count).ok();
    let deadline = Instant::now() + Duration::from_secs(5);
    while there() != Some(1) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    h.settle();
    let left = there();
    for name in ["d", "d/in"] {
        mode(name, 0o755);
    }
    if !holds {
        eprintln!("permissions do not hold this user; nothing is tested");
        return;
    }
    assert_eq!(left, Some(1), "something was left beside it");
    assert_eq!(read(&dst.join("d")).as_deref(), Some("the old one"));
}

/// A provider that stops in the middle of a transfer of its own: what it
/// had brought stays brought, the item it stopped at is asked about, and
/// the ones after it follow. The undo takes back what was moved.
#[test]
fn a_native_transfer_goes_on_after_the_item_it_stopped_at() {
    for kind in [TransferKind::Copy, TransferKind::Move] {
        let h = harness();
        let files: &[(&str, &[u8])] = &[
            ("/bucket/a", b"aa"),
            ("/bucket/b", b"bb"),
            ("/bucket/c", b"cc"),
            ("/bucket/to/old", b"old"),
        ];
        let store = store_with(&h, files);
        store.refuse(&["/bucket/b"]);
        let (asked, result, outcome) = bring_from_store(
            &h,
            &["a", "b", "c"],
            &Location::new(native::ID, "/bucket/to"),
            kind,
            vec![types::FailedAnswer::Skip.into()],
        );
        assert_eq!(asked[0].source.path.to_string(), "/bucket/b");
        assert_eq!(sentence(&result), "ops-left-out");
        let there = |path: &str| store.paths().iter().any(|p| p == path);
        assert!(there("/bucket/to/a") && there("/bucket/to/c") && !there("/bucket/to/b"));
        assert!(there("/bucket/b"));
        let ActionOutcome::Undoable(command) = outcome else {
            continue;
        };
        assert!(!there("/bucket/a") && !there("/bucket/c"));
        store.refuse(&[]);
        let result = last_result(&h, |jobs| command.undo(jobs));
        assert!(matches!(result, Some(Ok(()))), "{result:?}");
        assert_eq!(
            store.paths(),
            ["/bucket/a", "/bucket/b", "/bucket/c", "/bucket/to/old"]
        );
    }
}

/// A folder of which something stays behind is undone part by part.
#[test]
fn undo_of_a_folder_that_moved_in_part_takes_the_part_back() {
    let h = harness();
    let files: &[(&str, &[u8])] = &[("/bucket/f/a", b"aa"), ("/bucket/f/b", b"bb")];
    let store = store_with(&h, files);
    store.refuse(&["/bucket/f/b"]);
    let (_, result, outcome) = bring_from_store(
        &h,
        &["f"],
        &tests_local(h.dir.path()),
        TransferKind::Move,
        vec![types::FailedAnswer::Skip.into()],
    );
    assert_eq!(sentence(&result), "ops-left-out");
    assert_eq!(store.paths(), ["/bucket/f/b"]);
    assert_eq!(read(&h.dir.path().join("f/a")).as_deref(), Some("aa"));
    let ActionOutcome::Undoable(command) = outcome else {
        panic!("{outcome:?}");
    };
    let result = last_result(&h, |jobs| command.undo(jobs));
    assert!(matches!(result, Some(Ok(()))), "{result:?}");
    assert_eq!(store.paths(), ["/bucket/f/a", "/bucket/f/b"]);
    assert!(!h.dir.path().join("f/a").exists());
}

/// A merge that meets a file where the other folder has a folder leaves
/// that one out and moves the rest.
#[test]
fn a_merge_goes_on_after_what_it_cannot_merge() {
    let h = harness();
    let (src, dst) = (h.dir.path().join("src"), h.dir.path().join("dst"));
    for (path, content) in [
        ("src/p/b/inner", "inner"),
        ("src/p/a", "a"),
        ("src/p/c", "c"),
        ("dst/p/b", "their file"),
    ] {
        let path = h.dir.path().join(path);
        path.parent().into_iter().for_each(mkdir);
        write(&path, content);
    }
    cut_and_paste(
        &h,
        &src,
        &[&src.join("p")],
        &dst,
        vec![once(types::Resolution::Overwrite)],
    );
    assert_eq!(read(&dst.join("p/a")).as_deref(), Some("a"));
    assert_eq!(read(&dst.join("p/c")).as_deref(), Some("c"));
    assert_eq!(read(&dst.join("p/b")).as_deref(), Some("their file"));
    assert_eq!(read(&src.join("p/b/inner")).as_deref(), Some("inner"));
    assert!(!src.join("p/a").exists() && !src.join("p/c").exists());
}

/// A backslash is an ordinary character of a name here, as an archive made
/// on Windows leaves them: names that are alike after it are two names, for
/// a merge that moves, its undo, and a merge that copies a link over a file.
#[cfg(unix)]
#[test]
fn a_merge_keeps_names_with_a_backslash_whole() {
    let h = harness();
    let (src, dst) = (h.dir.path().join("src"), h.dir.path().join("dst"));
    mkdir(&src.join("p"));
    mkdir(&dst.join("p"));
    write(&src.join("p/one\\readme"), "one");
    write(&src.join("p/two\\readme"), "two");
    write(&dst.join("p/two\\readme"), "old two");
    write(&dst.join("p/readme"), "theirs");
    let command = cut_and_paste(
        &h,
        &src,
        &[&src.join("p")],
        &dst,
        vec![once(types::Resolution::Overwrite)],
    );
    assert_eq!(read(&dst.join("p/readme")).as_deref(), Some("theirs"));
    assert_eq!(read(&dst.join("p/one\\readme")).as_deref(), Some("one"));
    assert_eq!(read(&dst.join("p/two\\readme")).as_deref(), Some("two"));
    let result = last_result(&h, |jobs| command.undo(jobs));
    assert!(matches!(result, Some(Ok(()))), "{result:?}");
    assert_eq!(read(&src.join("p/one\\readme")).as_deref(), Some("one"));
    assert_eq!(read(&src.join("p/two\\readme")).as_deref(), Some("two"));

    write(&dst.join("p/a\\link"), "a file");
    platform::fs::symlink(Path::new("readme"), &src.join("p/a\\link"))
        .unwrap_or_else(|e| panic!("{e}"));
    h.run("core.copy", h.ctx(&src, &[&src.join("p")]));
    h.action("core.paste")
        .run(h.ctx(&dst, &[]), &h.jobs, &h.ui)
        .unwrap_or_else(|e| panic!("{e}"));
    answer_conflict(&h, once(types::Resolution::Overwrite));
    h.settle();
    assert!(h.conflicts.take_new().is_empty(), "nothing fails");
    assert_eq!(
        fs::read_link(dst.join("p/a\\link")).ok().as_deref(),
        Some(Path::new("readme"))
    );
}

/// The same in a store that transfers by itself.
#[test]
fn a_native_merge_keeps_names_with_a_backslash_whole() {
    let h = harness();
    let store = store_with(
        &h,
        &[
            ("/bucket/p/one\\readme", b"one"),
            ("/bucket/q/p/readme", b"theirs"),
        ],
    );
    let to = Location::new(native::ID, "/bucket/q");
    let answers = vec![once(types::Resolution::Overwrite)];
    let (_, result, _) = bring_from_store(&h, &["p"], &to, TransferKind::Move, answers);
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(
        store.paths(),
        ["/bucket/q/p/one\\readme", "/bucket/q/p/readme"]
    );
}

/// Deleting for good goes on after an item that cannot be deleted.
#[test]
fn a_delete_asks_about_what_it_cannot_delete() {
    let h = harness();
    let files: &[(&str, &[u8])] = &[
        ("/bucket/a", b"aa"),
        ("/bucket/b", b"bb"),
        ("/bucket/c", b"cc"),
    ];
    let store = store_with(&h, files);
    store.refuse(&["/bucket/a"]);
    *h.ui.confirm.lock().unwrap_or_else(PoisonError::into_inner) = true;
    let entries = ["/bucket/a", "/bucket/b"].map(|p| native::Native::entry(p, Some(2)));
    let outcome =
        h.action("core.delete")
            .run(store_ctx("/bucket", entries.to_vec()), &h.jobs, &h.ui);
    assert!(outcome.is_ok(), "{outcome:?}");
    let asked = answer_conflict(&h, types::FailedAnswer::Skip.into());
    assert_eq!(asked.source.path.to_string(), "/bucket/a");
    assert_eq!(
        asked.failure.map(|f| f.step),
        Some(types::FailedStep::Delete)
    );
    h.settle();
    assert_eq!(store.paths(), ["/bucket/a", "/bucket/c"]);
}

/// A socket has no content to copy: the folder it is in arrives without it.
#[cfg(unix)]
#[test]
fn a_folder_with_a_socket_in_it_arrives_without_the_socket() {
    let h = harness();
    let (src, dst) = (h.dir.path().join("src"), h.dir.path().join("dst"));
    mkdir(&src.join("app"));
    mkdir(&dst);
    write(&src.join("app/data"), "data");
    let _socket = std::os::unix::net::UnixListener::bind(src.join("app/run.sock"))
        .unwrap_or_else(|e| panic!("{e}"));
    h.run("core.copy", h.ctx(&src, &[&src.join("app")]));
    h.action("core.paste")
        .run(h.ctx(&dst, &[]), &h.jobs, &h.ui)
        .unwrap_or_else(|e| panic!("{e}"));
    h.settle();
    assert!(h.conflicts.take_new().is_empty(), "nobody is asked");
    assert_eq!(read(&dst.join("app/data")).as_deref(), Some("data"));
    assert!(!dst.join("app/run.sock").exists());
}

/// A move across providers that is cancelled when a part of the source
/// cannot be removed: the parts that were moved before are on record, and
/// the undo takes them back.
#[test]
fn undo_after_a_cancel_while_the_source_is_removed_takes_back_what_was_moved() {
    let h = harness();
    let files: &[(&str, &[u8])] = &[
        ("/bucket/f/a", b"aa"),
        ("/bucket/f/b", b"bb"),
        ("/bucket/f/c", b"cc"),
    ];
    let store = store_with(&h, files);
    store.refuse(&["/bucket/f/a"]);
    // `a` cannot be read, so the folder goes part by part.
    store.refuse_removal("/bucket/f/c");
    let (asked, result, outcome) = bring_from_store(
        &h,
        &["f"],
        &tests_local(h.dir.path()),
        TransferKind::Move,
        vec![
            types::FailedAnswer::Skip.into(),
            types::FailedAnswer::Cancel.into(),
        ],
    );
    assert_eq!(asked[1].source.path.to_string(), "/bucket/f/c");
    assert!(matches!(result, Err(types::Error::Cancelled)), "{result:?}");
    assert_eq!(store.paths(), ["/bucket/f/a", "/bucket/f/c"]);
    let ActionOutcome::Undoable(command) = outcome else {
        panic!("{outcome:?}");
    };
    let result = last_result(&h, |jobs| command.undo(jobs));
    assert!(matches!(result, Some(Ok(()))), "{result:?}");
    assert_eq!(store.paths(), ["/bucket/f/a", "/bucket/f/b", "/bucket/f/c"]);
}

/// A move that has to copy removes from its source what it has copied and
/// nothing else: a file that came into a folder meanwhile stays, and so does
/// one that was written to after it was read.
#[test]
fn what_comes_or_changes_during_a_move_stays() {
    let h = harness();
    let store = store_with(&h, &[("/bucket/old", b"old")]);
    let proj = h.dir.path().join("proj");
    mkdir(&proj.join("sub/deep"));
    write(&proj.join("a"), "a");
    write(&proj.join("sub/b"), "b");
    write(&proj.join("sub/deep/c"), "c");
    let source = proj.clone();
    store.when_written(move |path| {
        if path == "/bucket/proj/sub/deep/c" {
            write(&source.join("sub/new"), "new work");
            write(&source.join("a"), "a, and more of it");
        }
    });
    let (_, result, outcome) = move_into_store(&h, &proj, Vec::new());
    assert_eq!(read(&proj.join("sub/new")).as_deref(), Some("new work"));
    assert_eq!(read(&proj.join("a")).as_deref(), Some("a, and more of it"));
    assert_eq!(sentence(&result), "ops-left-out");
    assert!(!proj.join("sub/deep").exists() && !proj.join("sub/b").exists());
    // The undo takes back what was moved, and only that.
    let ActionOutcome::Undoable(command) = outcome else {
        panic!("{outcome:?}");
    };
    let result = last_result(&h, |jobs| command.undo(jobs));
    assert!(matches!(result, Some(Ok(()))), "{result:?}");
    assert!(proj.join("sub/deep/c").exists() && proj.join("sub/b").exists());
    assert_eq!(read(&proj.join("a")).as_deref(), Some("a, and more of it"));
}

/// A folder of which something cannot be removed after the copy: the job
/// names that and nothing else, and what has gone from the source is on
/// record for the undo.
#[cfg(unix)]
#[test]
fn a_move_whose_source_cannot_all_be_removed_names_what_stays() {
    let h = harness();
    let _store = store_with(&h, &[("/bucket/old", b"old")]);
    let proj = h.dir.path().join("proj");
    mkdir(&proj.join("a"));
    mkdir(&proj.join("locked"));
    for path in ["a/x", "locked/f", "top"] {
        write(&proj.join(path), path);
    }
    let mode = |mode| {
        platform::fs::set_unix_mode(&proj.join("locked"), mode).unwrap_or_else(|e| panic!("{e}"));
    };
    mode(0o555);
    if fs::write(proj.join("locked/probe"), "").is_ok() {
        eprintln!("permissions do not hold this user; nothing is tested");
        return;
    }
    let (asked, result, outcome) =
        move_into_store(&h, &proj, vec![types::FailedAnswer::Skip.into()]);
    let named = proj.join("locked/f").display().to_string();
    assert_eq!(asked[0].source.path.to_string(), named);
    assert_eq!(sentence(&result), "ops-left-out");
    assert!(proj.join("locked/f").exists());
    assert!(!proj.join("a").exists() && !proj.join("top").exists());
    let ActionOutcome::Undoable(command) = outcome else {
        panic!("{outcome:?}");
    };
    let result = last_result(&h, |jobs| command.undo(jobs));
    mode(0o755);
    assert!(matches!(result, Some(Ok(()))), "{result:?}");
    assert!(proj.join("a/x").exists() && proj.join("top").exists());
}

/// A folder and a file that were moved, and then moved on in a way that
/// leaves another entry when it is undone: merged into a folder, and to
/// another provider. Both steps can be undone, and done and undone again;
/// what somebody else puts at that place meanwhile is no part of it.
#[test]
fn a_move_is_undone_after_the_move_that_followed_it() {
    let undo = |h: &Harness, command: &dyn ext::UndoCommand| {
        let result = last_result(h, |jobs| command.undo(jobs));
        assert!(matches!(result, Some(Ok(()))), "{result:?}");
    };
    let h = harness();
    let _store = store_with(&h, &[("/bucket/old", b"old")]);
    let at = |path: &str| h.dir.path().join(path);
    for folder in ["1/d", "1/e", "2", "3/d"] {
        mkdir(&at(folder));
    }
    for file in ["1/d/f", "1/e/x", "1/g", "3/d/there"] {
        write(&at(file), file);
    }
    let items = [at("1/d"), at("1/e"), at("1/g")];
    let items: Vec<&Path> = items.iter().map(AsRef::as_ref).collect();
    let first = cut_and_paste(&h, &at("1"), &items, &at("2"), Vec::new());
    let second = cut_and_paste(
        &h,
        &at("2"),
        &[&at("2/d")],
        &at("3"),
        vec![once(types::Resolution::Overwrite)],
    );
    let mut third = Vec::new();
    for name in ["2/e", "2/g"] {
        // The store keeps neither times nor content, which would tell that
        // it is the same.
        let (_, result, outcome) = move_into_store(&h, &at(name), Vec::new());
        assert!(result.is_ok(), "{result:?}");
        let ActionOutcome::Undoable(command) = outcome else {
            panic!("{outcome:?}");
        };
        third.push(command);
    }
    for command in &third {
        undo(&h, &**command);
    }
    for _ in 0..2 {
        undo(&h, &*second);
        assert!(at("2/d/f").exists() && !at("3/d/f").exists());
        let result = last_result(&h, |jobs| second.redo(jobs));
        assert!(matches!(result, Some(Ok(()))), "{result:?}");
        assert!(!at("2/d").exists() && at("3/d/f").exists());
    }
    undo(&h, &*second);
    undo(&h, &*first);
    assert!(at("1/d/f").exists() && at("1/e/x").exists() && at("1/g").exists());
    assert_eq!(fs::read_dir(at("2")).map(Iterator::count).ok(), Some(0));
}

/// A folder somebody made where one was that a later step had taken away is
/// not the one the step before had moved.
#[test]
fn a_folder_of_somebody_else_is_not_the_one_that_was_moved() {
    let h = harness();
    let at = |path: &str| h.dir.path().join(path);
    for folder in ["1/d", "2", "3/d"] {
        mkdir(&at(folder));
    }
    write(&at("1/d/f"), "f");
    let first = cut_and_paste(&h, &at("1"), &[&at("1/d")], &at("2"), Vec::new());
    let merge = vec![once(types::Resolution::Overwrite)];
    let second = cut_and_paste(&h, &at("2"), &[&at("2/d")], &at("3"), merge);
    mkdir(&at("2/d"));
    write(&at("2/d/other"), "other");
    let result = last_result(&h, |jobs| second.undo(jobs));
    assert!(matches!(result, Some(Ok(()))), "{result:?}");
    let result = last_result(&h, |jobs| first.undo(jobs)).unwrap_or(Ok(()));
    assert_eq!(sentence(&result), "ops-undo-other-item");
    assert!(at("2/d/other").exists() && at("2/d/f").exists());
}

/// What is at `path` of the store whenever one of its files is read.
fn seen_when_read(
    h: &Harness,
    store: &native::Native,
    path: &'static str,
) -> Arc<Mutex<Vec<bool>>> {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (mounts, saw) = (Arc::clone(&h.mounts), Arc::clone(&seen));
    store.when_read(move |_| {
        let loc = Location::new(native::ID, path);
        let there = mounts.resolve(&loc).is_ok_and(|store| {
            let stat = async { store.stat(&loc).await.is_ok() };
            futures::executor::block_on(stat)
        });
        let mut saw = saw.lock().unwrap_or_else(PoisonError::into_inner);
        saw.push(there);
    });
    seen
}

/// Emptying a disk's cache may take as long for one file as for many, so
/// what is moved to another disk waits for it together: no source goes
/// before the others are copied. That holds for items that replace others
/// and for a merge through several folders as well, and for the undo.
#[test]
fn a_move_to_another_disk_waits_for_it_once_for_many_items() {
    let h = harness();
    let files: &[(&str, &[u8])] = &[
        ("/bucket/a", b"aa"),
        ("/bucket/b", b"bb"),
        ("/bucket/p/x/1", b"11"),
        ("/bucket/p/y/2", b"22"),
    ];
    let store = store_with(&h, files);
    let seen = seen_when_read(&h, &store, "/bucket/b");
    let dst = h.dir.path().join("dst");
    mkdir(&dst.join("p/x"));
    mkdir(&dst.join("p/y"));
    write(&dst.join("b"), "old");
    write(&dst.join("p/x/1"), "old");
    let all = types::ConflictAnswer::for_all(types::Resolution::Overwrite);
    let names = ["a", "b", "p"];
    let (_, result, outcome) = bring_from_store(
        &h,
        &names,
        &tests_local(&dst),
        TransferKind::Move,
        vec![all],
    );
    assert!(result.is_ok(), "{result:?}");
    let seen = seen.lock().unwrap_or_else(PoisonError::into_inner).clone();
    assert_eq!(seen, [true; 4], "one source went before all were copied");
    assert_eq!(store.paths(), [] as [&str; 0]);
    for (name, text) in [("a", "aa"), ("b", "bb"), ("p/x/1", "11"), ("p/y/2", "22")] {
        assert_eq!(read(&dst.join(name)).as_deref(), Some(text));
    }

    let ActionOutcome::Undoable(command) = outcome else {
        panic!("{outcome:?}");
    };
    let gone = Arc::new(Mutex::new(Vec::new()));
    let (last, saw) = (dst.join("p/y/2"), Arc::clone(&gone));
    store.when_written(move |_| {
        let mut saw = saw.lock().unwrap_or_else(PoisonError::into_inner);
        saw.push(!last.exists());
    });
    let undone = last_result(&h, |jobs| command.undo(jobs));
    assert!(matches!(undone, Some(Ok(()))), "{undone:?}");
    assert_eq!(store.paths(), files.iter().map(|f| f.0).collect::<Vec<_>>());
    let gone = gone.lock().unwrap_or_else(PoisonError::into_inner).clone();
    assert_eq!(gone, [false; 4], "one source went before all were copied");
    assert!(dst.join("p/x").exists() && !dst.join("p/x/1").exists());

    // And again, which finds nothing in the way any more.
    let seen = seen_when_read(&h, &store, "/bucket/b");
    let redone = last_result(&h, |jobs| command.redo(jobs));
    assert!(matches!(redone, Some(Ok(()))), "{redone:?}");
    let seen = seen.lock().unwrap_or_else(PoisonError::into_inner).clone();
    assert_eq!(seen, [true; 4]);
    assert_eq!(store.paths(), [] as [&str; 0]);
    assert!(dst.join("p/y/2").exists());
}

/// Cancelled while the third of four files is copied: the two that had
/// arrived are moved, whatever they waited for, and are on record.
#[test]
fn what_has_arrived_is_moved_when_the_job_is_cancelled() {
    let h = harness();
    let files: &[(&str, &[u8])] = &[
        ("/bucket/a", b"aa"),
        ("/bucket/b", b"bb"),
        ("/bucket/c", b"cc"),
        ("/bucket/d", b"dd"),
    ];
    let store = store_with(&h, files);
    let (jobs, _events) = JobRunner::with_events();
    let runner = jobs.clone();
    store.when_read(move |path| {
        if path == "/bucket/c" {
            runner.running().into_iter().for_each(|id| {
                runner.cancel(id);
            });
        }
    });
    let sources: Vec<Location> = files
        .iter()
        .map(|(path, _)| Location::new(native::ID, *path))
        .collect();
    let dst = h.dir.path().join("dst");
    mkdir(&dst);
    let outcome = super::transfer(
        &jobs,
        Arc::clone(&h.mounts),
        Arc::clone(&h.conflicts),
        Arc::clone(&h.scheduler),
        &sources,
        &tests_local(&dst),
        TransferKind::Move,
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let deadline = Instant::now() + Duration::from_secs(10);
    while store.paths() != ["/bucket/c", "/bucket/d"] {
        assert!(Instant::now() < deadline, "{:?}", store.paths());
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(read(&dst.join("b")).as_deref(), Some("bb"));
    assert!(!dst.join("d").exists());
    let ActionOutcome::Undoable(command) = outcome else {
        panic!("{outcome:?}");
    };
    let result = last_result(&h, |jobs| command.undo(jobs));
    assert!(matches!(result, Some(Ok(()))), "{result:?}");
    assert_eq!(store.paths(), files.iter().map(|f| f.0).collect::<Vec<_>>());
}

/// What was copied to be moved may be removed at the new place while the job
/// asks about another item, and before the old place is cleared: it stays
/// there then, whatever the answer.
#[test]
fn what_is_removed_at_the_new_place_meanwhile_stays_at_the_old() {
    for answer in [types::FailedAnswer::Skip, types::FailedAnswer::Cancel] {
        let h = harness();
        let files: &[(&str, &[u8])] = &[
            ("/bucket/a", b"aa"),
            ("/bucket/d/kept", b"kept"),
            ("/bucket/d/sub/x", b"xx"),
            ("/bucket/e", b"ee"),
            ("/bucket/f", b"ff"),
        ];
        let store = store_with(&h, files);
        store.refuse(&["/bucket/f"]);
        let dst = h.dir.path().join("dst");
        mkdir(&dst);
        let (jobs, mut events) = JobRunner::with_events();
        let sources = ["a", "d", "e", "f"].map(|n| format!("/bucket/{n}"));
        let sources = sources.map(|path| Location::new(native::ID, path.as_str()));
        let outcome = super::transfer(
            &jobs,
            Arc::clone(&h.mounts),
            Arc::clone(&h.conflicts),
            Arc::clone(&h.scheduler),
            &sources,
            &tests_local(&dst),
            TransferKind::Move,
        )
        .unwrap_or_else(|e| panic!("{e}"));
        let question = loop {
            if let Some(question) = h.conflicts.take_new().pop() {
                break question;
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        fs::remove_file(dst.join("a")).unwrap_or_else(|e| panic!("{e}"));
        fs::remove_dir_all(dst.join("d/sub")).unwrap_or_else(|e| panic!("{e}"));
        h.conflicts.answer(question.id, answer.into());
        let _ = finished(&h, &mut events);
        // A cancelled job names nothing more, and ends the folder there.
        let left: &[&str] = match answer {
            types::FailedAnswer::Skip => &["/bucket/a", "/bucket/d/sub/x", "/bucket/f"],
            _ => &[
                "/bucket/a",
                "/bucket/d/kept",
                "/bucket/d/sub/x",
                "/bucket/f",
            ],
        };
        let deadline = Instant::now() + Duration::from_secs(10);
        while store.paths() != left && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(store.paths(), left, "{answer:?}");
        assert_eq!(read(&dst.join("d/kept")).as_deref(), Some("kept"));
        assert_eq!(read(&dst.join("e")).as_deref(), Some("ee"));
        let ActionOutcome::Undoable(command) = outcome else {
            panic!("{outcome:?}");
        };
        let undone = last_result(&h, |jobs| command.undo(jobs));
        assert!(matches!(undone, Some(Ok(()))), "{undone:?}");
        assert_eq!(store.paths(), files.iter().map(|f| f.0).collect::<Vec<_>>());
    }
}

/// A file that replaces the folder another item was merged into, with one
/// answer for all: the merge is done before, as on one disk, and nothing is
/// asked about.
#[test]
fn a_file_replaces_a_folder_that_was_just_merged_into() {
    let h = harness();
    let store = store_with(&h, &[("/bucket/1/x/f", b"f"), ("/bucket/2/x", b"file")]);
    let dst = h.dir.path().join("dst");
    mkdir(&dst.join("x"));
    let all = types::ConflictAnswer::for_all(types::Resolution::Overwrite);
    let names = ["1/x", "2/x"];
    let to = tests_local(&dst);
    let (_, result, _) = bring_from_store(&h, &names, &to, TransferKind::Move, vec![all]);
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(read(&dst.join("x")).as_deref(), Some("file"));
    assert_eq!(store.paths(), [] as [&str; 0]);
}

/// An undo that is cancelled while it copies a folder back leaves no half of
/// it at the old place, where the next undo would take it for somebody
/// else's.
#[test]
fn a_cancelled_undo_can_be_done_again() {
    let h = harness();
    let store = store_with(&h, &[("/bucket/old", b"old")]);
    let proj = h.dir.path().join("proj");
    mkdir(&proj.join("sub"));
    write(&proj.join("a"), "a");
    write(&proj.join("sub/b"), "b");
    let (_, result, outcome) = move_into_store(&h, &proj, Vec::new());
    assert!(result.is_ok(), "{result:?}");
    let ActionOutcome::Undoable(command) = outcome else {
        panic!("{outcome:?}");
    };
    let (jobs, _events) = JobRunner::with_events();
    let runner = jobs.clone();
    let read_files = Arc::new(Mutex::new(0));
    let count = Arc::clone(&read_files);
    store.when_read(move |_| {
        let mut count = count.lock().unwrap_or_else(PoisonError::into_inner);
        *count += 1;
        if *count == 2 {
            runner.running().into_iter().for_each(|id| {
                runner.cancel(id);
            });
        }
    });
    command.undo(&jobs).unwrap_or_else(|e| panic!("{e}"));
    while !jobs.running().is_empty() {
        std::thread::sleep(Duration::from_millis(5));
    }
    // The next one waits until the first is out of the way.
    let undone = last_result(&h, |jobs| command.undo(jobs));
    assert!(matches!(undone, Some(Ok(()))), "{undone:?}");
    let read_files = *read_files.lock().unwrap_or_else(PoisonError::into_inner);
    assert_eq!(read_files, 4, "two before the cancel, and all again");
    assert!(proj.join("a").exists() && proj.join("sub/b").exists());
    assert_eq!(
        fs::read_dir(h.dir.path()).map(Iterator::count).ok(),
        Some(1)
    );
    assert_eq!(store.paths(), ["/bucket/old"]);
}

/// Two folders of one name merged into a third, from another disk and with
/// one answer: the second one finds what the first one brought, as it does on
/// one disk, and the undo gives neither a file of the other.
#[test]
fn two_folders_of_one_name_merge_into_one() {
    let h = harness();
    let files: &[(&str, &[u8])] = &[
        ("/bucket/1/d/f", b"f of 1"),
        ("/bucket/1/d/sub/1", b"1"),
        ("/bucket/2/d/f", b"f of 2"),
        ("/bucket/2/d/sub/2", b"2"),
    ];
    let store = store_with(&h, files);
    let dst = h.dir.path().join("dst");
    mkdir(&dst.join("d"));
    let all = types::ConflictAnswer::for_all(types::Resolution::Overwrite);
    let (_, result, outcome) = bring_from_store(
        &h,
        &["1/d", "2/d"],
        &tests_local(&dst),
        TransferKind::Move,
        vec![all],
    );
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(store.paths(), [] as [&str; 0]);
    for (name, text) in [("d/f", "f of 2"), ("d/sub/1", "1"), ("d/sub/2", "2")] {
        assert_eq!(read(&dst.join(name)).as_deref(), Some(text));
    }
    let ActionOutcome::Undoable(command) = outcome else {
        panic!("{outcome:?}");
    };
    let undone = last_result(&h, |jobs| command.undo(jobs));
    let undone = undone.unwrap_or_else(|| panic!("nothing to undo"));
    assert_eq!(sentence(&undone), "ops-undo-gone");
    let back = ["/bucket/1/d/sub/1", "/bucket/2/d/f", "/bucket/2/d/sub/2"];
    assert_eq!(store.paths(), back);
    let redone = last_result(&h, |jobs| command.redo(jobs));
    assert!(matches!(redone, Some(Ok(()))), "{redone:?}");
    assert_eq!(store.paths(), [] as [&str; 0]);
    assert!(dst.join("d/sub/1").exists() && dst.join("d/sub/2").exists());
}

/// A folder and what is in it, as Select all in a list with an expanded
/// folder selects them: they arrive as the folder, once, and nothing is left
/// after the undo.
#[test]
fn a_folder_selected_with_what_is_in_it_arrives_once() {
    for kind in [TransferKind::Copy, TransferKind::Move] {
        let h = harness();
        let files: &[(&str, &[u8])] = &[("/bucket/d/x", b"x"), ("/bucket/f", b"f")];
        let store = store_with(&h, files);
        let dst = h.dir.path().join("dst");
        mkdir(&dst);
        let names = ["d", "d/x", "f"];
        let (_, result, outcome) =
            bring_from_store(&h, &names, &tests_local(&dst), kind, Vec::new());
        assert!(result.is_ok(), "{result:?}");
        assert!(dst.join("d/x").exists() && dst.join("f").exists());
        assert!(!dst.join("x").exists(), "{kind:?}");
        if let ActionOutcome::Undoable(command) = outcome {
            let undone = last_result(&h, |jobs| command.undo(jobs));
            assert!(matches!(undone, Some(Ok(()))), "{undone:?}");
            assert_eq!(store.paths(), ["/bucket/d/x", "/bucket/f"]);
            assert_eq!(fs::read_dir(&dst).map(Iterator::count).ok(), Some(0));
        }
    }
    // Cut and pasted where the folder is already: what is in it stays there.
    let h = harness();
    let d = h.dir.path().join("d");
    mkdir(&d);
    write(&d.join("x"), "x");
    h.run("core.cut", h.ctx(h.dir.path(), &[&d, &d.join("x")]));
    assert!(matches!(paste(&h, h.dir.path()), ActionOutcome::Done));
    assert!(d.join("x").exists() && !h.dir.path().join("x").exists());
}

/// *Keep both* for all of several items of one name: each gets a number of
/// its own, also while the one before is still on its way.
#[test]
fn keep_both_for_items_on_their_way_gives_each_a_number() {
    let h = harness();
    let files: &[(&str, &[u8])] = &[
        ("/bucket/1/a", b"11"),
        ("/bucket/2/a", b"22"),
        ("/bucket/3/a", b"33"),
        ("/bucket/d/x", b"xx"),
    ];
    let store = store_with(&h, files);
    let dst = h.dir.path().join("dst");
    mkdir(&dst.join("d"));
    write(&dst.join("a"), "theirs");
    let all = types::ConflictAnswer::for_all(types::Resolution::Rename("a (2)".to_owned()));
    let (asked, result, _) = bring_from_store(
        &h,
        &["1/a", "2/a", "3/a", "d"],
        &tests_local(&dst),
        TransferKind::Move,
        vec![all, once(types::Resolution::Overwrite)],
    );
    assert!(result.is_ok(), "{result:?}");
    // Two folders are asked about; each item before them counts once.
    let position = asked[1].position;
    assert_eq!(position, Some((4, 4)));
    assert_eq!(store.paths(), [] as [&str; 0]);
    for (name, text) in [
        ("a", "theirs"),
        ("a (2)", "11"),
        ("a (3)", "22"),
        ("a (4)", "33"),
    ] {
        assert_eq!(read(&dst.join(name)).as_deref(), Some(text));
    }
}

/// Two items of one name from two folders, for one folder of a provider
/// that transfers by itself: the second one asks, as it does everywhere
/// else, and does not replace the first.
#[test]
fn two_items_of_one_name_in_a_native_transfer_ask() {
    let files: &[(&str, &[u8])] = &[
        ("/bucket/a/x", b"from a"),
        ("/bucket/b/X", b"from b"),
        ("/bucket/b/x", b"from b"),
        ("/bucket/to/old", b"old"),
    ];
    for kind in [TransferKind::Copy, TransferKind::Move] {
        let run = |second: &str, answers| {
            let h = harness();
            let store = store_with(&h, files);
            let to = Location::new(native::ID, "/bucket/to");
            let (_, result, _) = bring_from_store(&h, &["a/x", second], &to, kind, answers);
            assert!(result.is_ok(), "{result:?}");
            let calls = store
                .transfers
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            calls
                .iter()
                .map(|(_, items, _)| items.join(" "))
                .collect::<Vec<_>>()
        };
        let asked = run("b/x", vec![once(types::Resolution::Skip)]);
        assert_eq!(asked, ["/bucket/a/x"]);
        // Some hosts take these for one name, so the second waits until the
        // first is there.
        assert_eq!(run("b/X", Vec::new()), ["/bucket/a/x", "/bucket/b/X"]);
    }
}

/// A name that somebody else takes while a native copy runs is not the half
/// of a copy: it is not replaced.
#[test]
fn a_native_copy_does_not_replace_a_name_taken_meanwhile() {
    let h = harness();
    let files: &[(&str, &[u8])] = &[
        ("/bucket/a", b"aa"),
        ("/bucket/b", b"bb"),
        ("/bucket/to/old", b"old"),
    ];
    let store = store_with(&h, files);
    store.take_name_of("/bucket/b", b"somebody's");
    let to = Location::new(native::ID, "/bucket/to");
    let (_, result, _) = bring_from_store(&h, &["a", "b"], &to, TransferKind::Copy, Vec::new());
    assert_eq!(sentence(&result), "ops-left-out");
    assert_eq!(store.size("/bucket/to/a"), Some(2));
    assert_eq!(store.size("/bucket/to/b"), Some(10));
}

/// The bytes the clipboard has under `name`, as text.
fn on_clipboard(h: &Harness, name: &str) -> Option<String> {
    let formats = h.fake.clipboard_formats();
    let (_, bytes) = formats.into_iter().find(|(n, _)| n == name)?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

#[test]
fn copy_and_cut_write_the_native_list_and_rick_s_own_type() {
    let h = harness();
    let dir = h.dir.path().join("d");
    fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
    let file = dir.join("a b.txt");
    write(&file, "A");
    let uri = platform::paths::file_uri(&file);

    h.run("core.cut", h.ctx(&dir, &[&file]));
    assert_eq!(
        on_clipboard(&h, "x-special/gnome-copied-files"),
        Some(format!("cut\n{uri}"))
    );
    assert_eq!(
        on_clipboard(&h, "text/uri-list"),
        Some(format!("{uri}\r\n"))
    );
    let own = on_clipboard(&h, "application/x-rick-entries").unwrap_or_default();
    assert!(own.contains(r#""mode":"cut""#), "{own}");
    assert_eq!(h.fake.clipboard_text(), Some(file.display().to_string()));

    h.run("core.copy", h.ctx(&dir, &[&file]));
    assert_eq!(
        on_clipboard(&h, "x-special/gnome-copied-files"),
        Some(format!("copy\n{uri}"))
    );
}

#[test]
fn items_without_a_path_here_go_out_as_text_and_come_back_as_themselves() {
    let h = harness();
    let store = native::Native::new(true, &[("/in/a.txt", b"A"), ("/out/x", b"x")]);
    h.mounts.mount(store.clone());
    let at = |path: &str, selection| ActionCtx {
        pane: PaneId(1),
        location: Location::new(native::ID, path),
        selection,
        invoked_from: Invocation::Palette,
        other: None,
    };
    let item = native::Native::entry("/in/a.txt", Some(1));
    h.run("core.cut", at("/in", vec![item]));
    assert_eq!(on_clipboard(&h, "text/uri-list"), None);
    assert_eq!(h.fake.clipboard_text().as_deref(), Some("/in/a.txt"));

    h.run("core.paste", at("/out", Vec::new()));
    assert_eq!(store.paths(), ["/out/a.txt", "/out/x"]);
    assert!(h.fake.clipboard_formats().is_empty(), "cleared after a cut");
}

#[test]
fn only_rick_s_own_cut_is_cleared_after_the_paste() {
    let h = harness();
    let (src, dst) = (h.dir.path().join("src"), h.dir.path().join("dst"));
    fs::create_dir_all(&src).unwrap_or_else(|e| panic!("{e}"));
    fs::create_dir_all(&dst).unwrap_or_else(|e| panic!("{e}"));
    write(&src.join("a.txt"), "A");
    let list = format!("cut\n{}", platform::paths::file_uri(&src.join("a.txt")));
    h.fake
        .copy_elsewhere(&[("x-special/gnome-copied-files", list.as_bytes())]);
    h.run("core.paste", h.ctx(&dst, &[]));
    assert!(dst.join("a.txt").exists());
    assert!(!src.join("a.txt").exists());
    assert_eq!(
        on_clipboard(&h, "x-special/gnome-copied-files"),
        Some(list),
        "what another program put there is its own"
    );
}

/// Copied while a paste of cut files is still looking at them: the paste
/// goes on with those, and what was copied stays on the clipboard.
#[test]
fn what_is_copied_while_a_cut_is_read_stays_on_the_clipboard() {
    let h = harness();
    let (src, dst) = (h.dir.path().join("src"), h.dir.path().join("dst"));
    mkdir(&src);
    mkdir(&dst);
    write(&src.join("a.txt"), "A");
    write(&src.join("b.txt"), "B");
    h.run("core.cut", h.ctx(&src, &[&src.join("a.txt")]));
    h.fake.copy_after_reading(platform::ClipboardFiles {
        paths: vec![src.join("b.txt")],
        ..platform::ClipboardFiles::default()
    });
    h.run("core.paste", h.ctx(&dst, &[]));
    assert!(dst.join("a.txt").exists() && !src.join("a.txt").exists());
    let held = (h.core_clipboard)().map(|c| c.items[0].name.clone());
    assert_eq!(held.as_deref(), Some("b.txt"));
}

#[test]
fn entries_from_the_clipboard_name_mounted_providers_and_plain_names_only() {
    let h = harness();
    let dst = h.dir.path().join("dst");
    fs::create_dir_all(&dst).unwrap_or_else(|e| panic!("{e}"));
    let paste = h.action("core.paste");
    for (provider, path) in [
        ("no-such-provider", "/a"),
        ("local", "relative/a"),
        ("local", "/"),
        ("local", "/tmp/.."),
        ("local", "/tmp/."),
    ] {
        let document = format!(
            r#"{{"version":1,"mode":"cut","entries":[{{"provider":"{provider}","path":"{path}"}}]}}"#
        );
        h.fake
            .copy_elsewhere(&[("application/x-rick-entries", document.as_bytes())]);
        let result = paste.run(h.ctx(&dst, &[]), &h.jobs, &h.ui);
        assert!(
            matches!(result, Err(types::Error::Unsupported(_))),
            "{provider} {path}: {result:?}"
        );
        assert_eq!(h.jobs.running(), []);
        assert!(!h.fake.clipboard_formats().is_empty(), "left alone");
    }
}

/// Where there is a choice of links the question is a form of its own: a
/// shell that asks by running the action again would find the clipboard's
/// files gone.
#[test]
fn paste_as_link_asks_for_the_kind_and_goes_on_with_the_files_it_read() {
    let h = harness();
    h.mounts
        .mount(native::Native::new(true, &[("/links/x", b"x")]));
    let file = h.dir.path().join("a.txt");
    write(&file, "A");
    h.run("core.copy", h.ctx(h.dir.path(), &[&file]));
    let ctx = ActionCtx {
        pane: PaneId(1),
        location: Location::new(native::ID, "/links"),
        selection: Vec::new(),
        invoked_from: Invocation::Palette,
        other: None,
    };
    let outcome = h
        .action("core.paste_link")
        .run(ctx, &h.jobs, &h.ui)
        .unwrap_or_else(|e| panic!("{e}"));
    let ActionOutcome::Later(mut later) = outcome else {
        panic!("not asked: {outcome:?}");
    };
    let ext::FormLaterState::Ready(form, then) = later.try_take() else {
        panic!("no form");
    };
    // Something else is copied while the form is open.
    h.fake.copy_elsewhere(&[]);
    let mut values = form.defaults();
    values.set("kind", ext::Value::Choice(1));
    let outcome = then.run(Some(values));
    let Ok(ActionOutcome::Undoable(command)) = outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(command.label(), "Link a.txt into links");
    h.settle();
}
