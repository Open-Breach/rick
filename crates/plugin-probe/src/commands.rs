//! A subcommand of the command line that leads to whatever a command may
//! lead to. What it answers is public, so that a test can hold it against
//! what arrives.

use std::ffi::OsString;
use std::path::Path;
use std::sync::Arc;

use ext::{
    ActionOutcome, CliCommand, CliCtx, CliOutcome, CommandSpec, Host, JobRunner, Selector, UiHost,
};
use types::{Error, Location};

use crate::leads_to;
use crate::stand_in::PROVIDER;

/// What the manifest declares.
pub const COMMANDS: &[CommandSpec] = &[CommandSpec {
    name: "probe",
    help: "Do what a command may do",
}];

/// What it answers wrong arguments with.
pub const USAGE: Error = Error::Unsupported("usage: rick probe <what>");

/// Does what its first argument says, with what Rick lends.
pub struct Probe(pub Arc<dyn Host>);

/// All it is told, as `rick probe says …` answers it.
#[must_use]
pub fn says(ctx: &CliCtx) -> String {
    format!("{ctx:?}")
}

/// What `rick probe machine` answers: the user's folder and the volumes.
#[must_use]
pub fn machine(host: &dyn Host) -> String {
    format!("{:?} {:?}", host.home_dir().ok(), host.volumes().ok())
}

/// The arguments `rick probe starts` starts a program with.
#[must_use]
pub fn started() -> [OsString; 2] {
    ["--flag".into(), "a file".into()]
}

/// Whether `rick probe select` wants a row: every other file.
#[must_use]
pub fn wants(name: &str) -> bool {
    name.ends_with(['0', '2', '4', '6', '8'])
}

impl CliCommand for Probe {
    fn name(&self) -> &'static str {
        COMMANDS[0].name
    }

    fn run(&self, ctx: CliCtx, jobs: &JobRunner, ui: &dyn UiHost) -> Result<CliOutcome, Error> {
        let what = ctx.args.first().ok_or(USAGE)?;
        Ok(CliOutcome::Outcome(match what.as_str() {
            "says" => return Ok(CliOutcome::Text(says(&ctx))),
            "nothing" => return Ok(CliOutcome::Text(String::new())),
            "machine" => return Ok(CliOutcome::Text(machine(&*self.0))),
            "starts" => {
                self.0
                    .run_detached(Path::new("probe"), &started(), &ctx.cwd)?;
                ActionOutcome::Done
            }
            "asks" => leads_to::ask(ui),
            "job" => leads_to::clash(jobs),
            "form" => leads_to::later(jobs),
            "view" => leads_to::compare(jobs),
            "goes" => ActionOutcome::Navigate(Location::new(PROVIDER, "/n/7")),
            "select" => ActionOutcome::Select(Selector {
                matches: Arc::new(|entry| wants(&entry.name.replace(".txt", ""))),
                replace: false,
            }),
            "denied" => return Err(Error::PermissionDenied),
            "fails" => {
                return Err(Error::Extension {
                    ext: crate::ID,
                    source: "it went wrong".into(),
                });
            }
            "panics" => panic!("the probe panics in a command"),
            _ => return Err(USAGE),
        }))
    }
}
