//! Subcommands of the command line behind the C interface
//! (specs/plugin-boundary.md §5): what a command of the probe is told and
//! leads to is what the same command is told and leads to at home, and its
//! errors are the caller's.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use app::{App, Config, Event};
use ext::{
    ActionOutcome, CliCommand, CliCtx, CliOutcome, CommandSpec, Extension, JobRunner, PaneId, View,
};
use platform::{ConfigDir as _, Fake, Volume, VolumeKind};
use plugin_probe::commands::{self, COMMANDS, Probe, USAGE};
use plugin_probe::stand_in::entry;
use plugins_native::{Host, Options, Source};
use tests::local;
use types::Error;
use ui_egui::EguiHost;

use crate::boundary::{Fills, at, host, registry};

/// The probe on the machine `fake`.
fn on(fake: &Arc<Fake>) -> (tempfile::TempDir, Host) {
    let (dir, _) = host();
    let host = Host::load(&Options {
        dirs: vec![(Source::BesideBinary, dir.path().to_owned())],
        platform: Some(fake.clone()),
        ..Options::default()
    });
    (dir, host)
}

fn fake() -> Arc<Fake> {
    let fake = Fake::new().unwrap_or_else(|e| panic!("{e}"));
    let volume = |name: &str, free| Volume {
        name: name.to_owned(),
        mount_point: PathBuf::from(format!("/run/{name}")),
        kind: VolumeKind::Fixed,
        fs_type: "fuse.app".to_owned(),
        device: None,
        total: None,
        free,
        read_only: true,
        system: false,
    };
    fake.add_volume(volume(".mount_app", None));
    fake.add_volume(volume("disc", Some(0)));
    Arc::new(fake)
}

fn ctx(args: &[&str]) -> CliCtx {
    CliCtx {
        args: args.iter().map(|&arg| arg.to_owned()).collect(),
        cwd: std::env::temp_dir().join("ä folder"),
        pane: PaneId(7),
        location: at("/n/3"),
    }
}

#[test]
fn a_command_of_a_plugin_leads_to_what_it_leads_to_without_the_interface() {
    let fake = fake();
    let (_dir, host) = on(&fake);
    let registry = registry(&host, "probe");
    let there = &registry.commands()[0];
    let here = Probe(platform::lend(fake.clone()));
    assert_eq!(there.name(), here.name());

    let jobs = JobRunner::new();
    let user = Fills::new(Some(|_| {}));
    let run = |command: &dyn CliCommand, args: &[&str]| command.run(ctx(args), &jobs, &user);
    for args in [
        &["says"][..],
        &["says", "", "--flag", "zwei Wörter", "a\nb"],
        &["nothing"],
        &["machine"],
        &["denied"],
        &["fails"],
        &["what"],
        &[],
    ] {
        match (run(&**there, args), run(&here, args)) {
            (Ok(CliOutcome::Text(there)), Ok(CliOutcome::Text(here))) => {
                assert_eq!(there, here, "{args:?}");
            }
            (Err(there), Err(here)) => {
                assert_eq!(there.to_string(), here.to_string(), "{args:?}");
                let kind = std::mem::discriminant::<Error>;
                assert_eq!(kind(&there), kind(&here), "{args:?}");
            }
            other => panic!("{args:?}: {other:?}"),
        }
    }
    let outcome = |args: &[&str]| match run(&**there, args) {
        Ok(CliOutcome::Outcome(outcome)) => outcome,
        other => panic!("{args:?}: {other:?}"),
    };

    assert!(matches!(outcome(&["starts"]), ActionOutcome::Done));
    let program = PathBuf::from("probe");
    assert_eq!(
        fake.ran(),
        [(program, commands::started().to_vec(), ctx(&[]).cwd)]
    );
    assert!(matches!(outcome(&["asks"]), ActionOutcome::Done));
    assert!(matches!(outcome(&["goes"]), ActionOutcome::Navigate(to) if to == at("/n/7")));
    match outcome(&["select"]) {
        ActionOutcome::Select(selector) => {
            assert!(!selector.replace);
            let wanted = (0..5).map(|n| (selector.matches)(&entry(n)));
            assert_eq!(wanted.collect::<Vec<_>>(), [true, false, true, false, true]);
        }
        other => panic!("{other:?}"),
    }
    match outcome(&["job"]) {
        ActionOutcome::Started(id) => {
            assert_eq!(jobs.running(), [id]);
            assert!(jobs.cancel(id));
        }
        other => panic!("{other:?}"),
    }
    assert!(matches!(
        outcome(&["view"]),
        ActionOutcome::View(View::Compare(_))
    ));
    let ActionOutcome::Later(later) = outcome(&["form"]) else {
        panic!("no form");
    };
    let arrived = runtime::block_on(async {
        tokio::time::timeout(Duration::from_secs(10), later.wait()).await
    });
    let (form, then) = arrived.ok().flatten().unwrap_or_else(|| panic!("no form"));
    let done = then.run(user.fill(&form));
    assert!(matches!(done, Ok(ActionOutcome::Undoable(_))), "{done:?}");
}

/// A panic in a command is the caller's error, too; the process keeps that
/// the plugin failed.
#[test]
fn the_command_line_reaches_a_command_of_a_plugin() {
    if !tests::alone("boundary_commands::the_command_line_reaches_a_command_of_a_plugin") {
        return;
    }
    let fake = fake();
    let (_dir, host) = on(&fake);
    let declared: Vec<CommandSpec> = host
        .loaded()
        .iter()
        .flat_map(|plugin| plugin.manifest().commands)
        .copied()
        .collect();
    assert!(declared.contains(&COMMANDS[0]), "{declared:?}");
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let extensions: Vec<Arc<dyn Extension>> = host.extensions();
    let mut app = App::new(Config {
        platform: fake.clone(),
        ui: Arc::new(EguiHost::new()),
        extensions,
        config_dir: Some(fake.config_dir()),
        start: Some(local(home.path())),
    });
    let mut events: Vec<Event> = Vec::new();
    let mut rick = |what: &str| {
        let args = vec![what.to_owned()];
        let answer = app.run_cli("probe", args, home.path().to_owned(), &mut events);
        let answer = answer.unwrap_or_else(|| panic!("no such command"));
        let pane = app.model().focused;
        let (_, tab) = app
            .model()
            .active_tab(pane)
            .unwrap_or_else(|| panic!("no tab"));
        (answer, tab.location.clone())
    };
    let (told, _) = rick("says");
    let told = told.ok().flatten().unwrap_or_default();
    let cwd = format!("{:?}", home.path());
    assert!(told.contains(&cwd), "{told}");
    // Nothing to say is no text, but an answer.
    assert_eq!(rick("nothing").0.ok(), Some(Some(String::new())));
    let (gone, to) = rick("goes");
    assert_eq!(gone.ok(), Some(None));
    assert_eq!(to, at("/n/7"));
    let (refused, _) = rick("what");
    let refused = refused.err().map(|error| error.to_string());
    assert_eq!(refused, Some(USAGE.to_string()));
    let (failed, _) = rick("panics");
    let failed = failed.err().map(|error| error.to_string());
    assert!(
        failed.as_deref().is_some_and(|text| text.contains("panic")),
        "{failed:?}"
    );
}
