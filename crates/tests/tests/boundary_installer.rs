//! The installer behind the C interface (specs/plugin-boundary.md): its
//! forms, commands, view and rows are what the same installer shows when it
//! is compiled in, on the same machine. That it installs, updates, runs and
//! uninstalls as it ships is in `installer`, which runs its tests with both.

use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use ext::{
    ActionCtx, ActionId, ActionOutcome, CliCtx, CliOutcome, DecorateCtx, Depth, Extension, Form,
    FormLater, HeaderIcon, Invocation, JobRunner, Level, ListOptions, PaneId, Registry, UiHost,
    Values,
};
use ext_installer::InstallerExtension;
use ext_installer::fixtures::{AppImageFixture, Fixture};
use futures::StreamExt as _;
use platform::{ConfigDir as _, Fake};
use tests::local;
use types::{CancelToken, Entry, Error, Location};

use crate::installer::shipped_on;

/// A user who says yes and takes a form as it comes.
#[derive(Default)]
struct Agrees(Mutex<Vec<Form>>);

impl UiHost for Agrees {
    fn notify(&self, _: Level, _: &str) {}
    fn confirm(&self, _: &str, _: &str) -> bool {
        true
    }
    fn prompt(&self, _: &str, default: &str) -> Option<String> {
        Some(default.to_owned())
    }
    fn show(&self, title: &str, text: &str) {
        panic!("{title}: {text}");
    }
    fn form(&self, form: Form) -> Option<Values> {
        let values = form.defaults();
        let mut forms = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        forms.push(form);
        Some(values)
    }
}

/// One of the two installers, with what its jobs run on.
struct Side {
    registry: Registry,
    jobs: JobRunner,
    ui: Agrees,
}

impl Side {
    fn new(fake: &Arc<Fake>, installer: &dyn Extension) -> Self {
        let mut registry = Registry::with_host(platform::lend(fake.clone()));
        registry.load(installer).unwrap_or_else(|e| panic!("{e}"));
        Self {
            registry,
            jobs: JobRunner::new(),
            ui: Agrees::default(),
        }
    }

    /// The installer compiled in, and the one that ships.
    fn both(fake: &Arc<Fake>) -> [Self; 2] {
        [
            Self::new(fake, &InstallerExtension::new()),
            Self::new(fake, &*shipped_on(fake)),
        ]
    }

    fn run(&self, id: &'static str, ctx: ActionCtx) -> Result<ActionOutcome, Error> {
        let mut actions = self.registry.actions().iter();
        let action = actions.find(|action| action.id() == ActionId(id));
        action
            .unwrap_or_else(|| panic!("no {id}"))
            .run(ctx, &self.jobs, &self.ui)
    }

    fn command(&self, name: &str, cwd: &Path, args: &[&str]) -> Result<CliOutcome, Error> {
        let mut commands = self.registry.commands().iter();
        let command = commands.find(|command| command.name() == name);
        let ctx = CliCtx {
            args: args.iter().map(|&arg| arg.to_owned()).collect(),
            cwd: cwd.to_owned(),
            pane: PaneId(1),
            location: local(cwd),
        };
        command
            .unwrap_or_else(|| panic!("no {name}"))
            .run(ctx, &self.jobs, &self.ui)
    }

    /// Waits for the jobs to end.
    fn settle(&self) {
        runtime::block_on(async {
            for _ in 0..3000 {
                if self.jobs.running().is_empty() {
                    return;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
            panic!("the jobs did not end");
        });
    }

    fn list(&self, at: &Location) -> Vec<Entry> {
        let options = ListOptions {
            hidden: false,
            system: false,
            depth: Depth::One,
        };
        let view = &self.registry.views()[0].1;
        runtime::block_on(async {
            let batches = view
                .list(at, options, CancelToken::new())
                .collect::<Vec<_>>();
            let batches = batches.await.into_iter();
            batches
                .flat_map(|batch| batch.unwrap_or_else(|e| panic!("{e}")))
                .collect()
        })
    }
}

/// The form a job opens, and what goes on with it.
fn arrives(later: FormLater) -> (Form, ext::Continuation) {
    let arrived = runtime::block_on(later.wait());
    arrived.unwrap_or_else(|| panic!("no form"))
}

/// All a user sees of a form: the fields, the header with its picture, and
/// the preview for what it opens with.
fn seen(form: &Form) -> String {
    let rows = form.preview_rows(&form.defaults());
    assert!(!rows.is_empty(), "a summary");
    format!("{form:#?}\n{rows:#?}")
}

fn selected(folder: &Path, name: &str) -> ActionCtx {
    let provider = vfs_local::LocalProvider::new(machine());
    let at = local(&folder.join(name));
    let entry = runtime::block_on(ext::Provider::stat(&provider, &at));
    ActionCtx {
        pane: PaneId(1),
        location: local(folder),
        selection: vec![entry.unwrap_or_else(|e| panic!("{name}: {e}"))],
        invoked_from: Invocation::ContextMenu,
        other: None,
    }
}

fn in_view(selection: Vec<Entry>) -> ActionCtx {
    ActionCtx {
        pane: PaneId(1),
        location: ext_installer::location(),
        selection,
        invoked_from: Invocation::ContextMenu,
        other: None,
    }
}

/// A folder with every archive of the fixtures and an AppImage.
fn downloads() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    ext_installer::fixtures::write_all(dir.path()).unwrap_or_else(|e| panic!("{e}"));
    let image = AppImageFixture::Entry.write(dir.path());
    image.unwrap_or_else(|e| panic!("{e}"));
    dir
}

fn machine() -> Arc<Fake> {
    Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")))
}

#[test]
fn the_install_form_is_the_one_without_the_interface() {
    if !ext_installer::supported() {
        return;
    }
    let dir = downloads();
    let both = Side::both(&machine());
    let mut pictures = 0;
    for name in [
        Fixture::GuiWithDesktop.file_name(),
        Fixture::GuiNoDesktop.file_name(),
        Fixture::Toolchain.file_name(),
        Fixture::WrongArch.file_name(),
        AppImageFixture::Entry.file_name(),
    ] {
        let [here, there] = [&both[0], &both[1]].map(|side| {
            match side.run("installer.install", selected(dir.path(), name)) {
                Ok(ActionOutcome::Later(later)) => arrives(later),
                other => panic!("{name}: {other:?}"),
            }
        });
        assert_eq!(seen(&here.0), seen(&there.0), "{name}");
        assert_eq!(here.1.label(), there.1.label(), "{name}");
        let header = there.0.header.as_ref();
        if let Some(HeaderIcon::Image { bytes, .. }) = header.map(|header| &header.icon) {
            assert!(!bytes.is_empty());
            pictures += 1;
        }
        // Closed: nothing is installed.
        for (_, then) in [here, there] {
            let outcome = then.run(None);
            assert!(matches!(outcome, Ok(ActionOutcome::Done)), "{outcome:?}");
        }
    }
    assert!(pictures > 0, "a picture of the application crosses");
}

#[test]
fn the_commands_of_the_installer_do_and_refuse_what_they_do_without_the_interface() {
    if !ext_installer::supported() {
        return;
    }
    let dir = downloads();
    let fake = machine();
    let both = Side::both(&fake);
    let names = |side: &Side| -> Vec<_> {
        let commands = side.registry.commands().iter();
        commands.map(|command| command.name()).collect()
    };
    assert_eq!(names(&both[0]), names(&both[1]));
    std::fs::write(dir.path().join("notes.txt"), "text").unwrap_or_else(|e| panic!("{e}"));
    for (command, args) in [
        ("install", &[][..]),
        ("install", &["gone.tar.gz"]),
        ("install", &["notes.txt"]),
        ("install-rick", &["."]),
        ("install-rick", &[".", "1.0"]),
    ] {
        let [here, there] = [&both[0], &both[1]].map(|side| {
            let refused = side.command(command, dir.path(), args).err();
            refused.unwrap_or_else(|| panic!("{command} {args:?}"))
        });
        assert_eq!(here.to_string(), there.to_string(), "{command} {args:?}");
    }

    // With an archive, named as in the caller's folder, the form opens.
    let archive = Fixture::WrongArch.file_name();
    for args in [&[archive][..], &["--force-arch", archive]] {
        let [here, there] =
            [&both[0], &both[1]].map(|side| match side.command("install", dir.path(), args) {
                Ok(CliOutcome::Outcome(ActionOutcome::Later(later))) => arrives(later).0,
                other => panic!("{args:?}: {other:?}"),
            });
        assert_eq!(seen(&here), seen(&there), "{args:?}");
    }

    // What the integration dialogue runs: a job, without a form.
    let unpacked = dir.path().join("unpacked");
    std::fs::create_dir(&unpacked).unwrap_or_else(|e| panic!("{e}"));
    let elf = ext_installer::fixtures::tiny_elf(ext_installer::fixtures::this_machine(), &[]);
    let main = unpacked.join("rick");
    std::fs::write(&main, elf).unwrap_or_else(|e| panic!("{e}"));
    platform::fs::set_unix_mode(&main, 0o755).unwrap_or_else(|e| panic!("{e}"));
    let there = &both[1];
    let started = there.command("install-rick", dir.path(), &["unpacked", "9.9.9"]);
    assert!(
        matches!(started, Ok(CliOutcome::Outcome(ActionOutcome::Started(_)))),
        "{started:?}"
    );
    there.settle();
    let current = fake.home_dir().join(".local/opt/rick/current");
    let version = std::fs::read_link(current);
    assert_eq!(version.ok().as_deref(), Some(Path::new("9.9.9")));
}

/// Installs the fixture with the plugin that ships, and leaves half an
/// install beside it; gives the rows both sides list.
fn installed(fake: &Arc<Fake>, dir: &Path, both: &[Side; 2]) -> Vec<Entry> {
    let there = &both[1];
    let archive = Fixture::GuiWithDesktop.file_name();
    let later = match there.run("installer.install", selected(dir, archive)) {
        Ok(ActionOutcome::Later(later)) => later,
        other => panic!("{other:?}"),
    };
    let (form, then) = arrives(later);
    let outcome = then.run(Some(form.defaults()));
    assert!(
        matches!(outcome, Ok(ActionOutcome::Started(_))),
        "{outcome:?}"
    );
    there.settle();
    let opt = fake.home_dir().join(".local/opt");
    let orphan = opt.join("ghost/.staging-9.9/bin");
    std::fs::create_dir_all(orphan).unwrap_or_else(|e| panic!("{e}"));
    let [here, listed] = [&both[0], &both[1]].map(|side| side.list(&ext_installer::location()));
    assert_eq!(listed.len(), 2, "{listed:?}");
    assert_eq!(here, listed);
    listed
}

#[test]
fn the_view_of_the_installed_apps_is_the_one_without_the_interface() {
    if !ext_installer::supported() {
        return;
    }
    let (dir, fake) = (downloads(), machine());
    let both = Side::both(&fake);
    let rows = installed(&fake, dir.path(), &both);
    let cells = [&both[0], &both[1]].map(|side| {
        let decorator = &side.registry.decorators()[0];
        assert!(decorator.applies_to(&ext_installer::location()));
        assert!(!decorator.applies_to(&local(dir.path())));
        let ctx = DecorateCtx::new(
            ext_installer::location(),
            CancelToken::new(),
            side.jobs.clone(),
            |later| panic!("{later:?}"),
        );
        format!(
            "{:?} {:?}",
            decorator.columns(),
            decorator.decorate(&rows, &ctx)
        )
    });
    assert_eq!(cells[0], cells[1]);
    assert!(cells[1].contains("1.5.0"), "{}", cells[1]);

    // Into an application, down to its files.
    let app = rows.iter().find(|row| row.name == "Fixture GUI");
    let app = app.unwrap_or_else(|| panic!("{rows:?}"));
    let inside = Location::new(ext_installer::location().provider, app.path.clone());
    let [here, there] = [&both[0], &both[1]].map(|side| side.list(&inside));
    assert!(there.iter().any(|row| row.name == "current"), "{there:?}");
    assert_eq!(here, there);

    // The orphaned folder goes in a job.
    let there = &both[1];
    let orphan = rows.iter().find(|row| row.name.starts_with("ghost"));
    let orphan = orphan.unwrap_or_else(|| panic!("{rows:?}")).clone();
    let removed = there.run("installer.remove_staging", in_view(vec![orphan]));
    assert!(
        matches!(removed, Ok(ActionOutcome::Started(_))),
        "{removed:?}"
    );
    there.settle();
    assert_eq!(there.list(&ext_installer::location()).len(), 1);
    let folder = there.run("installer.open_folder", in_view(vec![app.clone()]));
    assert!(
        matches!(folder, Ok(ActionOutcome::Navigate(_))),
        "{folder:?}"
    );
}

/// The section of the info panel for an installed application.
#[test]
fn the_info_panel_of_an_installed_app_is_the_one_without_the_interface() {
    if !ext_installer::supported() {
        return;
    }
    let (dir, fake) = (downloads(), machine());
    let both = Side::both(&fake);
    let rows = installed(&fake, dir.path(), &both);
    let sections = || {
        rows.iter().map(|row| {
            let [here, there] = [&both[0], &both[1]].map(|side| {
                let section = side.registry.decorators()[0].panel(row);
                section.map(|section| format!("{section:?}"))
            });
            assert_eq!(here, there, "{}", row.name);
            there
        })
    };
    let before: Vec<_> = sections().collect();

    // Its version goes, and the next listing finds that out: the same row
    // has another state, which the host must not have kept.
    let opt = fake.home_dir().join(".local/opt");
    let apps = std::fs::read_dir(opt).unwrap_or_else(|e| panic!("{e}"));
    let mut links = apps.flatten().map(|app| app.path().join("current"));
    let link = links.find(|link| link.is_symlink());
    let link = link.unwrap_or_else(|| panic!("no version in use"));
    std::fs::remove_file(link).unwrap_or_else(|e| panic!("{e}"));
    for side in &both {
        side.list(&ext_installer::location());
    }
    assert_ne!(before, sections().collect::<Vec<_>>());
}
