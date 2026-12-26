use std::sync::Arc;
use std::time::{Duration, Instant};

use ext::{
    ActionCtx, ActionOutcome, Availability, Invocation, Level, PaneId, Registry, UiHost, View,
};
use platform::Fake;
use runtime::JobRunner;
use types::Location;

use super::*;

struct Headless;

impl UiHost for Headless {
    fn notify(&self, _: Level, _: &str) {}
    fn confirm(&self, _: &str, _: &str) -> bool {
        true
    }
    fn prompt(&self, _: &str, default: &str) -> Option<String> {
        Some(default.to_owned())
    }
    fn show(&self, _: &str, _: &str) {}
    fn form(&self, form: ext::Form) -> Option<ext::Values> {
        Some(form.defaults())
    }
}

fn ctx(dir: &std::path::Path) -> ActionCtx {
    ActionCtx {
        pane: PaneId(1),
        location: Location::new(types::ProviderId("local"), sys::paths::from_path(dir)),
        selection: Vec::new(),
        invoked_from: Invocation::Shortcut,
        other: None,
    }
}

/// Steps until `done` holds or the limit passes.
fn wait_for(limit: Duration, mut done: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + limit;
    while Instant::now() < deadline {
        if done() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    done()
}

/// The command that prints the working directory in the default shell.
fn pwd_command() -> &'static [u8] {
    if std::env::consts::OS == "windows" {
        b"cd\r\n"
    } else {
        b"pwd\n"
    }
}

#[test]
fn the_console_opens_at_the_location_and_runs_pwd() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let dir = std::fs::canonicalize(dir.path()).unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut registry = Registry::with_host(platform::lend(fake.clone()));
    registry
        .load(&TerminalExtension::new())
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(registry.settings_schemas().len(), 1);
    let action = Arc::clone(&registry.actions()[0]);
    assert_eq!(action.id(), CONSOLE);
    assert_eq!(action.availability(&ctx(&dir)), Availability::Enabled);
    let outcome = action
        .run(ctx(&dir), &JobRunner::new(), &Headless)
        .unwrap_or_else(|e| panic!("{e}"));
    let ActionOutcome::View(View::Console(console)) = outcome else {
        panic!("not a console: {outcome:?}");
    };
    assert_eq!(console.exit_status(), None);
    console.resize(100, 30);
    let wanted = dir.display().to_string();
    console.write(pwd_command());
    let shown = wait_for(Duration::from_secs(20), || {
        let screen = console.screen(0);
        let text: String = screen.cells.iter().map(|c| c.ch).collect();
        text.contains(&wanted)
    });
    let screen = console.screen(0);
    let text: String = screen
        .cells
        .chunks(usize::from(screen.cols))
        .map(|row| {
            row.iter()
                .map(|c| c.ch)
                .collect::<String>()
                .trim_end()
                .to_owned()
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(shown, "the working directory did not appear:\n{text}");
    assert_eq!(screen.cols, 100);
    assert_eq!(screen.rows, 30);
    assert_ne!(console.title(), "");
    // Leaving the shell ends the session.
    console.write(b"exit\r\n");
    assert!(
        wait_for(Duration::from_secs(20), || console.exit_status().is_some()),
        "the shell did not exit"
    );
}

/// The shell's OSC 7 is the console's working directory, decoded: a
/// shell that reports it (bash or zsh with vte.sh, fish) reports the
/// folder it was moved to at its next prompt, and one that does not gets
/// the same sequence typed in for it; the session answers the
/// foreground-job question (or says it cannot) without a panic.
#[test]
fn osc_7_from_the_shell_is_the_consoles_working_directory() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let dir = dir.path().canonicalize().unwrap_or_else(|e| panic!("{e}"));
    let sub = dir.join("sub dir");
    std::fs::create_dir(&sub).unwrap_or_else(|e| panic!("{e}"));
    let session = Session::spawn(&dir, 80, 24).unwrap_or_else(|e| panic!("{e}"));
    let console: &dyn ext::Console = &*session;
    let _ = console.foreground_job();
    if std::env::consts::OS == "windows" {
        // No printf with escapes in cmd; the decoding is tested in `ext`.
        return;
    }
    // Into the folder, then the report a shell without vte.sh would not
    // send by itself; a shell that does sends the same at its prompt.
    let uri = sys::paths::file_uri(&sub);
    let encoded = &uri["file://".len()..];
    console.write(format!("cd '{}'\r", sub.display()).as_bytes());
    // `%s` takes the path, so printf never reads its percent escapes.
    console.write(format!("printf '\\033]7;file://somehost%s\\033\\\\' '{encoded}'\r").as_bytes());
    assert!(
        wait_for(Duration::from_secs(10), || console.cwd().as_deref()
            == Some(sub.as_path())),
        "cwd {:?}, screen:\n{}",
        console.cwd(),
        session.text()
    );
}

/// Settings whose only value is the system's terminal.
struct System;

impl ext::SettingsStore for System {
    fn get(&self, ext: ExtId, key: &str) -> Option<ext::Value> {
        ((ext, key) == (ID, CONSOLE_SETTING)).then_some(ext::Value::Choice(1))
    }
    fn set(&self, _: ExtId, _: &str, _: ext::Value) -> Result<(), Error> {
        Ok(())
    }
}

#[test]
fn the_setting_sends_the_console_to_the_system_terminal() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let fake = Arc::new(Fake::new().unwrap_or_else(|e| panic!("{e}")));
    let mut registry =
        Registry::with_host(platform::lend(fake.clone())).with_settings_store(Arc::new(System));
    registry
        .load(&TerminalExtension::new())
        .unwrap_or_else(|e| panic!("{e}"));
    let action = Arc::clone(&registry.actions()[0]);
    let outcome = action
        .run(ctx(dir.path()), &JobRunner::new(), &Headless)
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(matches!(outcome, ActionOutcome::Done));
    let opened = fake.terminals();
    assert_eq!(opened.len(), 1);
    assert_eq!(opened[0].0, dir.path());
    assert_eq!(opened[0].1, None);
    // A location of another provider offers no console.
    let elsewhere = ActionCtx {
        location: Location::new(types::ProviderId("mem"), "/x"),
        ..ctx(dir.path())
    };
    assert_eq!(action.availability(&elsewhere), Availability::Hidden);
}
