//! Issue 338: text Rick puts on the system clipboard can be pasted by
//! another client of the same session after the call returned, under X11
//! and under Wayland, with no clipboard manager running. And text another
//! client copied is read by Rick.
//!
//! Each case runs in a process of its own, because the clipboard Rick
//! keeps is made once per process and picks its route from the
//! environment then: the X11 case without `WAYLAND_DISPLAY`, the Wayland
//! case with it (a compositor with the data-control protocol, sway
//! headless in tier 2). A case runs where its display, and its command
//! line client (`xclip`, `wl-paste`/`wl-copy`), are there; elsewhere it
//! skips with a note, unless `RICK_REQUIRE_SYSTEM_CLIPBOARD` is set, as
//! tier 2 sets it.

#![cfg(target_os = "linux")]

use std::process::{Command, Stdio};
use std::time::Duration;

use platform::{Clipboard as _, Native};

/// Names the case the second process runs.
const MARK: &str = "RICK_TEST_SYSTEM_CLIPBOARD";
/// Turns a skip into a failure.
const REQUIRE: &str = "RICK_REQUIRE_SYSTEM_CLIPBOARD";

/// Whether `program` can be started.
fn has(program: &str) -> bool {
    Command::new(program)
        .arg("-h")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok()
}

/// Skips the case, or fails it where tier 2 asks for it.
fn skip(why: &str) {
    assert!(std::env::var_os(REQUIRE).is_none(), "{why}");
    eprintln!("system_clipboard: skipped, {why}");
}

/// In the run of the whole binary: starts it again for the case `name`
/// with `wayland` deciding whether `WAYLAND_DISPLAY` stays, passes a
/// failure on and says `false`. In that second process: `true`.
fn in_own_process(name: &str, wayland: bool) -> bool {
    if std::env::var(MARK).is_ok_and(|case| case == name) {
        return true;
    }
    let exe = std::env::current_exe().unwrap_or_else(|e| panic!("{e}"));
    let mut command = Command::new(&exe);
    command
        .args([name, "--exact", "--nocapture"])
        .env(MARK, name);
    if !wayland {
        command.env_remove("WAYLAND_DISPLAY");
    }
    let output = command
        .output()
        .unwrap_or_else(|e| panic!("{}: {e}", exe.display()));
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success() && stdout.contains("test result: ok. 1 passed;"),
        "{name} in a process of its own ({}):\n{stdout}\n{stderr}",
        output.status
    );
    false
}

/// What `program args` writes, given at most five seconds.
fn output_of(program: &str, args: &[&str]) -> String {
    let output = Command::new("timeout")
        .arg("5")
        .arg(program)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .unwrap_or_else(|e| panic!("{program}: {e}"));
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// Rick sets the text, the call returns, a moment passes, and another
/// client reads it; then another client copies, and Rick reads that.
fn round_trip(read: &[&str], write: &mut Command, route: &str) {
    let rick = Native::new();
    let text = format!("Rick's text over {route}, process {}", std::process::id());
    rick.set_text(&text)
        .unwrap_or_else(|e| panic!("set_text over {route}: {e}"));
    // A dropped owner would have given its selection up by now.
    std::thread::sleep(Duration::from_millis(300));
    let (program, args) = read.split_first().unwrap_or_else(|| panic!("a reader"));
    assert_eq!(
        output_of(program, args),
        text,
        "{program} reads what Rick copied over {route}"
    );
    // And the way back, for the paths that read text (the hash dialogue's
    // Verify field, a form field that takes the clipboard's value).
    let theirs = format!("their text over {route}");
    let mut child = write
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap_or_else(|e| panic!("{e}"));
    if let Some(mut stdin) = child.stdin.take() {
        use std::io::Write as _;
        stdin
            .write_all(theirs.as_bytes())
            .unwrap_or_else(|e| panic!("{e}"));
    }
    let _ = child.wait();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        rick.text()
            .unwrap_or_else(|e| panic!("text over {route}: {e}")),
        Some(theirs),
        "Rick reads what another client copied over {route}"
    );
}

#[test]
fn text_round_trips_with_another_client_over_x11() {
    const NAME: &str = "system_clipboard::text_round_trips_with_another_client_over_x11";
    if std::env::var_os("DISPLAY").is_none() {
        return skip("no X display");
    }
    if !has("xclip") {
        return skip("no xclip");
    }
    if !in_own_process(NAME, false) {
        return;
    }
    round_trip(
        &["xclip", "-o", "-selection", "clipboard"],
        Command::new("xclip").args(["-i", "-selection", "clipboard", "-loops", "1"]),
        "X11",
    );
}

#[test]
fn text_round_trips_with_another_client_over_wayland() {
    const NAME: &str = "system_clipboard::text_round_trips_with_another_client_over_wayland";
    if std::env::var_os("WAYLAND_DISPLAY").is_none() {
        return skip("no Wayland display");
    }
    if !has("wl-paste") || !has("wl-copy") {
        return skip("no wl-clipboard");
    }
    if !in_own_process(NAME, true) {
        return;
    }
    round_trip(
        &["wl-paste", "-n"],
        Command::new("wl-copy").arg("-o"),
        "Wayland",
    );
}
