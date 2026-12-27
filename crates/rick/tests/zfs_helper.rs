//! The built `rick-zfs` keeps what `crates/ext-zfs/rick-zfs.txt` promises a
//! plugin: how it answers what it refuses, and that it knows every command
//! written down there.

use std::process::{Command, Output};

use ext_zfs::helper::{EXIT_NO_ZFS, EXIT_REFUSED, promised, system_zfs};

fn helper(args: &[&str]) -> Output {
    let output = Command::new(env!("CARGO_BIN_EXE_rick-zfs"))
        .args(args)
        .output();
    output.unwrap_or_else(|e| panic!("{e}"))
}

/// Why it did not run `zfs`: one line on standard error.
fn says_why(output: &Output) -> bool {
    let said = String::from_utf8_lossy(&output.stderr);
    let begins = promised("error").all(|begin| said.starts_with(begin));
    begins && said.lines().count() == 1 && output.stdout.is_empty()
}

#[test]
fn what_it_refuses_ends_as_promised() {
    for args in [
        &[][..],
        &["rollback", "tank/home@a"],
        &["destroy", "tank/home"],
        &["destroy", "-r", "tank/home@a"],
        &["set", "mountpoint=/x", "tank/home"],
    ] {
        let output = helper(args);
        assert_eq!(output.status.code(), Some(EXIT_REFUSED), "{args:?}");
        assert!(says_why(&output), "{args:?}: {output:?}");
    }
}

/// Without a `zfs` on the machine a command that is taken ends with that,
/// and one that is not with the refusal.
#[test]
fn it_takes_every_command_that_was_promised() {
    if system_zfs().is_some() {
        eprintln!("this machine has zfs, which the commands would reach; skipping");
        return;
    }
    let mut taken = 0;
    for line in promised("takes") {
        let output = helper(&line.split(" | ").collect::<Vec<_>>());
        assert_eq!(output.status.code(), Some(EXIT_NO_ZFS), "{line}");
        assert!(says_why(&output), "{line}: {output:?}");
        taken += 1;
    }
    assert!(taken > 0);
}
