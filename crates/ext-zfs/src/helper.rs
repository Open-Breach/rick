//! `rick-zfs`, the privileged helper: the one program the plugin runs as
//! the administrator, through the platform's prompt, when ZFS refuses a
//! snapshot change for lack of permission. Rick itself never runs as root.
//!
//! The helper takes the `zfs` arguments of exactly one change and checks
//! them against the three forms the plugin sends before it runs anything:
//!
//! - `snapshot [-r] <dataset>@<name>`
//! - `rename <dataset>@<old> <dataset>@<new>`, both of one dataset
//! - `destroy <dataset>@<name>`
//! - `set <property>=<value>… <dataset>` and `inherit <property> <dataset>`
//!   for the properties of the editor ([`crate::edit::EDITABLE`]), each
//!   value checked as the editor checks it
//!
//! Every snapshot command needs a snapshot's full name (`@` present), so
//! the helper can never destroy or rename a dataset; the property commands
//! take a dataset without `@`. Nothing may start with `-`, so no further
//! option reaches `zfs`. It runs `zfs` from the system's own
//! directories, never from the caller's `PATH`, in the C locale, with
//! its output passed through and its exit code returned.
//!
//! Rick ships the helper and the plugin comes by itself, so its command line
//! is a contract between the two and only grows. It is written down in
//! `rick-zfs.txt` in this crate ([`COMMAND_LINE`]), which the tests hold
//! the code to.
//!
//! Under `pkexec`, the polkit action [`POLKIT_ACTION`] applies when the
//! policy file `org.openbreach.rick.zfs.policy` is installed system-wide
//! and names the helper's path; otherwise `pkexec` asks under its generic
//! action, as for `rick-perms` (#156).

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::parse::check_name;

/// The helper's command line as it was promised, `rick-zfs.txt`: a line is
/// never changed and never removed.
pub const COMMAND_LINE: &str = include_str!("../rick-zfs.txt");

/// What [`COMMAND_LINE`] says of `of`, the first word of its lines.
pub fn promised(of: &str) -> impl Iterator<Item = &'static str> {
    COMMAND_LINE
        .lines()
        .filter_map(move |line| line.strip_prefix(of)?.strip_prefix(' '))
}

/// The helper's file name.
pub const HELPER_NAME: &str = "rick-zfs";

/// The environment variable that names the helper, for packagers who keep
/// it elsewhere than beside the binary.
pub const HELPER_ENV: &str = "RICK_ZFS_HELPER";

/// The polkit action the helper runs under where its policy is installed.
pub const POLKIT_ACTION: &str = "org.openbreach.rick.zfs";

/// Where `zfs` may be, in this order. The caller's `PATH` is not used.
const ZFS_PATHS: [&str; 4] = ["/usr/sbin/zfs", "/sbin/zfs", "/usr/bin/zfs", "/bin/zfs"];

/// Exit code for arguments the helper refuses, as `sysexits.h`'s
/// `EX_USAGE`.
pub const EXIT_REFUSED: i32 = 64;

/// Exit code when `zfs` is not found or does not start.
pub const EXIT_NO_ZFS: i32 = 69;

/// Why the helper refused its arguments.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    /// Not one of `snapshot`, `rename` and `destroy`, or the wrong number
    /// of arguments for it.
    #[error(
        "rick-zfs runs only: snapshot [-r] DATASET@NAME, rename DATASET@OLD DATASET@NEW, destroy DATASET@NAME, set PROPERTY=VALUE… DATASET, inherit PROPERTY DATASET"
    )]
    Usage,
    /// An argument that is not a snapshot's full name.
    #[error("not a snapshot name: {0}")]
    NotSnapshot(String),
    /// A rename between two datasets.
    #[error("a snapshot is renamed within its dataset only")]
    OtherDataset,
    /// Not a dataset's name.
    #[error("not a dataset name: {0}")]
    NotDataset(String),
    /// A property the editor does not offer, or a value it would not send.
    #[error("not an editable property or value: {0}")]
    Property(String),
}

/// Checks `args` against the three forms the helper runs.
///
/// # Errors
///
/// The [`Refusal`] that names what is wrong.
pub fn check(args: &[String]) -> Result<(), Refusal> {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        ["snapshot", "-r", full] | ["snapshot" | "destroy", full] => snapshot(full).map(|_| ()),
        ["inherit", property, dataset] => {
            self::dataset(dataset)?;
            if crate::edit::EDITABLE.contains(property) {
                Ok(())
            } else {
                Err(Refusal::Property((*property).to_owned()))
            }
        }
        ["set", assignments @ .., dataset] if !assignments.is_empty() => {
            self::dataset(dataset)?;
            for assignment in assignments {
                let ok = assignment.split_once('=').is_some_and(|(p, v)| {
                    crate::edit::EDITABLE.contains(&p) && crate::edit::value_ok(p, v)
                });
                if !ok {
                    return Err(Refusal::Property((*assignment).to_owned()));
                }
            }
            Ok(())
        }
        ["rename", old, new] => {
            let (from, _) = snapshot(old)?;
            let (to, _) = snapshot(new)?;
            if from == to {
                Ok(())
            } else {
                Err(Refusal::OtherDataset)
            }
        }
        _ => Err(Refusal::Usage),
    }
}

/// Splits a snapshot's full name into dataset and name, checking both.
fn snapshot(full: &str) -> Result<(&str, &str), Refusal> {
    let bad = || Refusal::NotSnapshot(full.to_owned());
    let (dataset, name) = full.split_once('@').ok_or_else(bad)?;
    if !dataset_ok(dataset) || name.contains('@') || check_name(dataset, name).is_err() {
        return Err(bad());
    }
    Ok((dataset, name))
}

/// Checks a dataset's name for the property commands.
fn dataset(name: &str) -> Result<(), Refusal> {
    if dataset_ok(name) {
        Ok(())
    } else {
        Err(Refusal::NotDataset(name.to_owned()))
    }
}

/// Whether `dataset` is a dataset name: components of letters, digits,
/// spaces and `_ - . :`, the characters ZFS allows, separated by `/`, the
/// first not starting with `-`.
fn dataset_ok(dataset: &str) -> bool {
    !dataset.starts_with('-')
        && dataset.split('/').all(|part| {
            !part.is_empty()
                && part
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ':' | ' '))
        })
}

/// The first `zfs` of the system's directories.
#[must_use]
pub fn system_zfs() -> Option<PathBuf> {
    ZFS_PATHS.iter().map(PathBuf::from).find(|p| p.is_file())
}

/// The helper's entry point: checks `args`, runs `zfs` with them and
/// returns the exit code for the process. Refused arguments and a missing
/// `zfs` are reported on standard error.
#[must_use]
pub fn main(args: &[String]) -> i32 {
    if let Err(refusal) = check(args) {
        say(&refusal.to_string());
        return EXIT_REFUSED;
    }
    let Some(zfs) = system_zfs() else {
        say("zfs is not installed in /usr/sbin, /sbin, /usr/bin or /bin");
        return EXIT_NO_ZFS;
    };
    run(&zfs, args)
}

/// Runs `zfs` with `args`, its output passed through.
fn run(zfs: &Path, args: &[String]) -> i32 {
    match command(zfs, args).status() {
        Ok(status) => status.code().unwrap_or(1),
        Err(error) => {
            say(&format!("{}: {error}", zfs.display()));
            EXIT_NO_ZFS
        }
    }
}

/// `zfs` with `args`, in an environment that has nothing of the caller's.
fn command(zfs: &Path, args: &[String]) -> Command {
    let mut command = Command::new(zfs);
    command
        .args(args)
        .env_clear()
        .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
        .env("LC_ALL", "C");
    command
}

/// Writes one line to standard error, where `zfs` writes its messages.
fn say(text: &str) {
    use std::io::Write as _;
    let _ = writeln!(std::io::stderr(), "rick-zfs: {text}");
}

/// Where the helper is: [`HELPER_ENV`] when set, else `rick-zfs` beside
/// the running binary, or one directory up from it, where a test binary
/// in `target/<profile>/deps` finds the one `cargo` built. `None` when
/// there is none, and then a refused change is not offered elevated. The
/// running binary is Rick, also for a plugin that is loaded from elsewhere.
#[must_use]
pub fn path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os(HELPER_ENV).filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(path)).filter(|p| p.is_file());
    }
    beside(&std::env::current_exe().ok()?)
}

/// The helper beside the binary `exe`, or one directory up from it.
fn beside(exe: &Path) -> Option<PathBuf> {
    let dirs = exe.ancestors().skip(1).take(2);
    dirs.map(|dir| dir.join(HELPER_NAME)).find(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(s: &[&str]) -> Vec<String> {
        s.iter().map(|a| (*a).to_owned()).collect()
    }

    /// The polkit prompt names everything the helper may do: snapshots
    /// and the property editor's changes, in English and German.
    #[test]
    fn the_polkit_action_names_snapshots_and_properties() {
        let policy = include_str!("../../../packaging/linux/org.openbreach.rick.zfs.policy");
        assert!(policy.contains(&format!("<action id=\"{POLKIT_ACTION}\">")));
        let texts: Vec<&str> = policy
            .lines()
            .map(str::trim)
            .filter(|l| l.starts_with("<description") || l.starts_with("<message"))
            .collect();
        assert_eq!(texts.len(), 4, "{texts:?}");
        for text in texts {
            let lower = text.to_lowercase();
            assert!(lower.contains("snapshot"), "{text}");
            assert!(
                lower.contains("propert") || lower.contains("eigenschaft"),
                "the prompt does not name property changes: {text}"
            );
        }
    }

    /// `rick-zfs.txt` is the promise to every plugin that is out there: what
    /// it says is what the helper does. When this fails, the code has to
    /// change and not the list.
    #[test]
    fn the_command_line_keeps_what_was_promised() {
        let all = |of| promised(of).collect::<Vec<_>>();
        assert_eq!(all("file"), [HELPER_NAME]);
        assert_eq!(all("variable"), [HELPER_ENV]);
        assert_eq!(all("action"), [POLKIT_ACTION]);
        let exits = [
            format!("{EXIT_REFUSED} refused"),
            format!("{EXIT_NO_ZFS} no zfs"),
        ];
        assert_eq!(all("exit"), exits);
        assert_eq!(all("property"), crate::edit::EDITABLE);
        let taken = all("takes");
        for line in &taken {
            let args = args(&line.split(" | ").collect::<Vec<_>>());
            assert_eq!(check(&args), Ok(()), "{line}");
        }
        // Every line says something, so none is lost to a slip.
        let known = [
            "file", "variable", "action", "exit", "error", "property", "takes",
        ];
        for line in COMMAND_LINE.lines() {
            let word = line.split(' ').next().unwrap_or_default();
            assert!(["", "#"].contains(&word) || known.contains(&word), "{line}");
        }
        // And what the plugin has to send is among it.
        for command in ["snapshot", "rename", "destroy", "set", "inherit"] {
            let starts = format!("{command} | ");
            assert!(taken.iter().any(|line| line.starts_with(&starts)));
        }
        for property in crate::edit::EDITABLE {
            let inherit = format!("inherit | {property} | ");
            assert!(taken.iter().any(|line| line.starts_with(&inherit)));
            for value in crate::edit::standard(property).unwrap_or(&["none"]) {
                let set = format!("set | {property}={value} | ");
                assert!(taken.iter().any(|line| line.starts_with(&set)), "{set}");
            }
        }
    }

    /// What `zfs` gets and what comes back is part of it: its arguments as
    /// they are, nothing of the caller's environment, the C locale whose
    /// messages the plugin reads, and its output and exit code.
    #[cfg(unix)]
    #[test]
    fn zfs_gets_the_arguments_as_they_are_and_answers_for_itself() {
        let script = "printf '%s\\n' \"$@\" \"$LC_ALL\" \"$HOME\"; echo oops >&2; exit 3";
        let given = args(&["-c", script, "zfs", "destroy", "tank/my data@a b"]);
        let output = command(Path::new("/bin/sh"), &given).output();
        let output = output.unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(output.stdout, b"destroy\ntank/my data@a b\nC\n\n");
        assert_eq!(output.stderr, b"oops\n");
        assert_eq!(output.status.code(), Some(3));
        let ends = run(Path::new("/bin/sh"), &args(&["-c", "exit 3"]));
        assert_eq!(ends, 3);
        assert_eq!(run(Path::new("/nowhere/zfs"), &[]), EXIT_NO_ZFS);
    }

    /// Rick is what runs, wherever the plugin's own file lies.
    #[test]
    fn the_helper_is_found_beside_the_running_binary() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let deps = dir.path().join("deps");
        std::fs::create_dir(&deps).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(beside(&dir.path().join("rick")), None);
        let helper = dir.path().join(HELPER_NAME);
        std::fs::write(&helper, "").unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(beside(&dir.path().join("rick")), Some(helper.clone()));
        assert_eq!(beside(&deps.join("main-0123")), Some(helper));
    }

    #[test]
    fn the_three_forms_pass() {
        for ok in [
            &["snapshot", "tank/home@rick-2026-11-10-120000"][..],
            &["snapshot", "-r", "tank/home@weekly"],
            &["rename", "tank/home@a", "tank/home@b c"],
            &["destroy", "rpool/rick-test@eins"],
            &["destroy", "tank@x"],
        ] {
            assert_eq!(check(&args(ok)), Ok(()), "{ok:?}");
        }
    }

    /// ZFS allows a space in a dataset's name as in a snapshot's, so the
    /// helper takes such a dataset for every command; the arguments reach
    /// `zfs` as they are, without a shell.
    #[test]
    fn a_dataset_with_a_space_in_its_name_passes() {
        for ok in [
            &["snapshot", "tank/my data@rick-2026-11-14-120000"][..],
            &["destroy", "tank/my data@before update"],
            &["rename", "tank/my data@a", "tank/my data@b"],
            &["set", "compression=lz4", "tank/my data"],
            &["inherit", "compression", "tank/my data"],
        ] {
            assert_eq!(check(&args(ok)), Ok(()), "{ok:?}");
        }
        assert!(check(&args(&["destroy", "tank/my data"])).is_err());
        assert!(check(&args(&["set", "compression=lz4", "-tank/my data"])).is_err());
    }

    #[test]
    fn a_dataset_without_a_snapshot_is_refused() {
        for bad in [
            &["destroy", "tank/home"][..],
            &["destroy", "tank/home@"],
            &["destroy", "@x"],
            &["snapshot", "tank/home"],
            &["rename", "tank/home@a", "tank/other"],
            &["destroy", "tank/home@a@b"],
        ] {
            assert!(
                matches!(check(&args(bad)), Err(Refusal::NotSnapshot(_))),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn options_and_other_commands_are_refused() {
        for bad in [
            &[][..],
            &["destroy"],
            &["destroy", "-r", "tank/home@a"],
            &["destroy", "-R", "tank/home@a"],
            &["destroy", "tank/home@a", "tank/home@b"],
            &["snapshot", "-o", "x=y", "tank/home@a"],
            &["rollback", "tank/home@a"],
            &["list"],
        ] {
            assert_eq!(check(&args(bad)), Err(Refusal::Usage), "{bad:?}");
        }
        for bad in [
            &["destroy", "-tank/home@a"][..],
            &["destroy", "tank//home@a"],
            &["destroy", "tank/home/@a"],
            &["destroy", "tank/ho;me@a"],
            &["snapshot", "tank/home@a/b"],
        ] {
            assert!(
                matches!(check(&args(bad)), Err(Refusal::NotSnapshot(_))),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn the_property_commands_pass_for_the_editable_properties() {
        for ok in [
            &["set", "compression=zstd", "tank/home"][..],
            &[
                "set",
                "compression=zstd-3",
                "quota=53687091200",
                "atime=off",
                "tank/home",
            ],
            &["set", "quota=none", "refquota=50G", "tank/home"],
            &["set", "recordsize=1M", "copies=2", "tank"],
            &["inherit", "atime", "tank/home"],
        ] {
            assert_eq!(check(&args(ok)), Ok(()), "{ok:?}");
        }
    }

    #[test]
    fn other_properties_and_values_are_refused() {
        for bad in [
            &["set", "mountpoint=/x", "tank/home"][..],
            &["set", "readonly=on", "tank/home"],
            &["set", "compression=zstd", "dedup=on", "tank/home"],
            &["set", "copies=4", "tank/home"],
            &["set", "atime=maybe", "tank/home"],
            &["set", "quota=fifty", "tank/home"],
            &["set", "compression=-o", "tank/home"],
            &["set", "compression", "tank/home"],
            &["inherit", "mountpoint", "tank/home"],
        ] {
            assert!(
                matches!(check(&args(bad)), Err(Refusal::Property(_))),
                "{bad:?}"
            );
        }
        for bad in [
            &["set", "compression=zstd", "tank/home@a"][..],
            &["inherit", "atime", "-r"],
            &["set", "atime=on", "tank//home"],
        ] {
            assert!(
                matches!(check(&args(bad)), Err(Refusal::NotDataset(_))),
                "{bad:?}"
            );
        }
        assert_eq!(check(&args(&["set", "tank/home"])), Err(Refusal::Usage));
        assert_eq!(
            check(&args(&["inherit", "-r", "atime", "tank/home"])),
            Err(Refusal::Usage)
        );
    }

    #[test]
    fn a_rename_stays_in_its_dataset() {
        assert_eq!(
            check(&args(&["rename", "tank/home@a", "tank/other@a"])),
            Err(Refusal::OtherDataset)
        );
    }

    #[test]
    fn refused_arguments_never_reach_zfs() {
        assert_eq!(main(&args(&["destroy", "tank/home"])), EXIT_REFUSED);
        assert_eq!(main(&args(&["rollback", "tank/home@a"])), EXIT_REFUSED);
    }
}
